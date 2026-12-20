use super::*;

const PAGE: usize = 64;

pub(super) fn artboards(doc: &Document) -> Vec<Value> {
    doc.boards()
        .take(100)
        .map(|(n, _)| json!([n.id, n.name, n.x, n.y, n.width, n.height]))
        .collect()
}

// A page sorted by ID can split a navigation group across many pages. Give the
// model current parent IDs for targeted inspection, including on a fresh resume.
pub(super) fn add_labels(doc: &Document, context: &mut Value) {
    if doc.nodes().len() <= PAGE {
        return;
    }
    let boards = doc.boards().take(4).count();
    for (board, _) in doc.boards().take(boards) {
        let labels: Vec<_> = doc
            .rendered(Some(&board.id))
            .filter_map(|node| {
                let Content::Text { text, .. } = &node.content else {
                    return None;
                };
                let label = text.trim();
                if label.is_empty() || label.len() > 96 || label.contains(['\n', '\r']) {
                    return None;
                }
                Some(json!([node.parent, node.id, label]))
            })
            .take(64 / boards)
            .collect();
        if !labels.is_empty() {
            context["board_label_samples"][&board.id] = json!(labels);
        }
    }
}

use design_api::{Detail, Field, NodeType, Search, Tree};
use std::{
    collections::VecDeque,
    hash::{DefaultHasher, Hash, Hasher},
};

pub(super) fn page(
    doc: &Document,
    scope: (&str, Value),
    limit: Option<usize>,
    cursor: Option<&str>,
    items: impl Iterator<Item = Value>,
) -> Result<Value> {
    let limit = limit.unwrap_or(PAGE);
    ensure!(
        (1..=design_api::MAX_PAGE).contains(&limit),
        "limit must be 1-128"
    );
    let mut hash = DefaultHasher::new();
    scope.hash(&mut hash);
    let prefix = format!("{}-{:x}-", doc.revision(), hash.finish());
    let invalid = || {
        design_api::InputError::invalid(
            format!("{}.cursor", scope.0),
            "cursor for this revision and query, or omit to restart",
            "invalid or stale cursor",
        )
    };
    let start = match cursor {
        None => 0,
        Some(c) => c
            .strip_prefix(&prefix)
            .and_then(|n| n.parse::<usize>().ok())
            .ok_or_else(invalid)?,
    };
    let mut rows = Vec::new();
    let mut bytes = 0;
    let mut next = None;
    for row in items.skip(start).take(limit + 1) {
        bytes += serde_json::to_vec(&row)?.len();
        if rows.len() == limit || bytes > 256 * 1024 {
            ensure!(!rows.is_empty(), "item too large; request fewer fields");
            next = Some(format!("{prefix}{}", start + rows.len()));
            break;
        }
        rows.push(row);
    }
    ensure!(start == 0 || !rows.is_empty(), invalid());
    Ok(json!({"items":rows,"next_cursor":next,"truncated":next.is_some()}))
}

fn kind(n: &Node) -> NodeType {
    match n.content {
        Content::Artboard => NodeType::Artboard,
        Content::Group => NodeType::Group,
        Content::Frame => NodeType::Frame,
        Content::Component => NodeType::Component,
        Content::Instance { .. } => NodeType::Instance,
        Content::Text { .. } => NodeType::Text,
        Content::Rectangle => NodeType::Rectangle,
        Content::Ellipse => NodeType::Ellipse,
        Content::Path { .. } => NodeType::Path,
        Content::Image { .. } => NodeType::Image,
    }
}
fn text(n: &Node) -> Option<&str> {
    if let Content::Text { text, .. } = &n.content {
        Some(text)
    } else {
        None
    }
}
fn component(n: &Node) -> Option<&str> {
    if let Content::Instance { component, .. } = &n.content {
        Some(component)
    } else {
        None
    }
}
fn geometry(e: &Editor, n: &Node) -> Value {
    json!({"local_xywh":[n.x,n.y,n.width,n.height],"z":n.z,"world_xywh":e.scene.focus(std::slice::from_ref(&n.id))})
}
fn item(e: &Editor, n: &Node, fields: &[Field]) -> Value {
    let mut value = json!({"id":n.id,"virtual":!e.doc.nodes().contains_key(&n.id)});
    for field in fields {
        match field {
            Field::Id => (),
            Field::Name => value["name"] = json!(n.name),
            Field::Type => value["type"] = json!(kind(n)),
            Field::Parent => value["parent"] = json!(n.parent),
            Field::Text => value["text"] = json!(text(n)),
            Field::Geometry => value["geometry"] = geometry(e, n),
            Field::Styles => value["styles"] = json!(n.styles),
            Field::Component => value["component"] = json!(component(n)),
            Field::Fill => value["fill"] = json!(n.fill),
        }
    }
    value
}

fn walk<'a>(
    doc: &'a Document,
    tool: &str,
    root: Option<&str>,
    expand: bool,
    max: usize,
) -> Result<impl Iterator<Item = (&'a Node, usize)> + use<'a>> {
    let root = if let Some(id) = root {
        ensure!(
            expand || !id.contains('/'),
            design_api::InputError::invalid(
                format!("{tool}.expand_instances"),
                "true for virtual IDs",
                "false"
            )
        );
        Some(doc.resolved(id).ok_or_else(|| {
            design_api::InputError::invalid(
                format!("{tool}.root"),
                "existing root ID",
                "missing ID",
            )
        })?)
    } else {
        None
    };
    let mut children: HashMap<Option<&str>, Vec<&Node>> = HashMap::new();
    for n in doc.rendered(None).filter(|n| expand || !n.id.contains('/')) {
        children.entry(n.parent.as_deref()).or_default().push(n);
    }
    for group in children.values_mut() {
        group.sort_by_key(|n| (n.z, &n.id));
    }
    let roots = if let Some(node) = root {
        vec![node]
    } else {
        children.remove(&None).unwrap_or_default()
    };
    let mut queue: VecDeque<_> = roots.into_iter().map(|n| (n, 0)).collect();
    Ok(std::iter::from_fn(move || {
        let (n, depth) = queue.pop_front()?;
        if depth < max
            && let Some(group) = children.remove(&Some(&n.id))
        {
            queue.extend(group.into_iter().map(|child| (child, depth + 1)));
        }
        Some((n, depth))
    }))
}

pub(super) fn tree(e: &Editor, mut q: Tree) -> Result<Value> {
    let cursor = q.cursor.take();
    let limit = q.limit.take();
    let mut fields = vec![Field::Name, Field::Type, Field::Parent];
    if q.include_text {
        fields.push(Field::Text);
    }
    if q.include_geometry {
        fields.push(Field::Geometry);
    }
    let rows = walk(
        &e.doc,
        "get_tree",
        q.root.as_deref(),
        q.expand_instances,
        q.depth.unwrap_or(2),
    )?
    .map(|(n, depth)| {
        let mut v = item(e, n, &fields);
        v["depth"] = json!(depth);
        v
    });
    page(
        &e.doc,
        ("get_tree", json!(q)),
        limit,
        cursor.as_deref(),
        rows,
    )
}

pub(super) fn search(e: &Editor, mut q: Search) -> Result<Value> {
    let cursor = q.cursor.take();
    let limit = q.limit.take();
    if let Some(area) = q.region {
        preview::validate_region("search_nodes", area)?;
    }
    let needle = q.query.as_deref().unwrap_or_default().to_lowercase();
    if q.fields.is_empty() {
        q.fields = vec![Field::Name, Field::Type, Field::Parent, Field::Text];
    }
    let rows = walk(
        &e.doc,
        "search_nodes",
        q.root.as_deref(),
        q.expand_instances,
        usize::MAX,
    )?
    .filter(|(n, _)| {
        (q.types.is_empty() || q.types.contains(&kind(n)))
            && q.component
                .as_deref()
                .is_none_or(|c| component(n) == Some(c))
            && q.style.as_ref().is_none_or(|s| {
                let styles = &e.doc.nodes().get(&n.id).unwrap_or(n).styles;
                styles.color_from.as_ref() == Some(s) || styles.text_from.as_ref() == Some(s)
            })
            && (needle.is_empty()
                || [n.id.as_str(), &n.name, text(n).unwrap_or_default()]
                    .iter()
                    .any(|s| s.to_lowercase().contains(&needle)))
            && q.region.is_none_or(|[x, y, w, h]| {
                e.scene
                    .focus(std::slice::from_ref(&n.id))
                    .is_some_and(|[a, b, c, d]| x < a + c && a < x + w && y < b + d && b < y + h)
            })
    })
    .map(|(n, _)| item(e, n, &q.fields));
    page(
        &e.doc,
        ("search_nodes", json!(q)),
        limit,
        cursor.as_deref(),
        rows,
    )
}

pub(super) fn details(e: &Editor, n: &Node, mut full: Value, include: &[Detail]) -> Value {
    full["virtual"] = json!(!e.doc.nodes().contains_key(&n.id));
    if include.is_empty() {
        return full;
    }
    let mut out = json!({"id":n.id,"virtual":full["virtual"]});
    for detail in include {
        match detail {
            Detail::Source => out["source"] = full["source"].clone(),
            Detail::Geometry => out["geometry"] = geometry(e, n),
            Detail::Appearance => {
                out["appearance"] =
                    json!({"fill":n.fill,"radius":n.radius,"appearance":n.appearance})
            }
            Detail::Layout => out["layout"] = json!(n.layout),
            Detail::Children => (),
            Detail::Typography => {
                if let Content::Text {
                    text,
                    size,
                    bold,
                    typography,
                } = &n.content
                {
                    out["typography"] =
                        json!({"text":text,"size":size,"bold":bold,"style":typography});
                }
            }
            Detail::References => {
                out["references"] = json!({"parent":n.parent,"styles":full["source"]["styles"],"component":component(n),"asset":full["rendered"]["content"]["asset"]})
            }
            Detail::Metrics => {
                out["text_metrics"] = full["text_metrics"].clone();
                out["image_metrics"] = full["image_metrics"].clone();
            }
            Detail::Issues => {
                let m = &full["text_metrics"];
                out["issues"] = json!({"overflow":m["overflow"],"covered_by":m["covered_by"],"low_contrast":m["contrast"]["low"]});
            }
        }
    }
    out
}

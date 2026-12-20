use super::*;
use design_core::{Appearance, Typography};

// Only the automatic sample is abbreviated. Selected nodes and inspect remain exact.
pub(super) fn sample(nodes: &[&Node], total: usize) -> Value {
    if total <= 64 {
        return json!(nodes);
    }
    Value::Array(nodes.iter().map(|n| compact(n)).collect())
}

fn compact(n: &Node) -> Value {
    let content = match &n.content {
        Content::Path { .. } => json!({"kind":"path","path_omitted":true}),
        Content::Text {
            text,
            size,
            bold,
            typography,
        } => {
            let mut content = json!({"kind":"text","size":size,"text":text});
            if *bold {
                content["bold"] = json!(true);
            }
            if *typography != Typography::default() {
                content["typography"] = json!(typography);
            }
            content
        }
        _ => json!(n.content),
    };
    let mut summary = json!({"id":n.id,"parent":n.parent,"x":n.x,"y":n.y,"width":n.width,
        "height":n.height,"fill":n.fill,"z":n.z,"content":content});
    if n.name != n.id {
        summary["name"] = json!(n.name);
    }
    if n.radius != 0. {
        summary["radius"] = json!(n.radius);
    }
    if n.appearance != Appearance::default() {
        summary["appearance"] = json!(n.appearance);
    }
    if n.layout != Default::default() {
        summary["layout"] = json!(n.layout);
    }
    if n.styles != Default::default() {
        summary["styles"] = json!(n.styles);
    }
    summary
}

impl Run {
    pub(super) fn summarize(&mut self, e: &Editor, context: &mut Value, result: &Value) {
        if e.scene.board_count() > 1 {
            context["matching_text_boards"] = self
                .matching_text
                .get_or_insert_with(|| matching_text(&e.doc))
                .clone();
        }
        if e.doc.nodes().len() > 64 {
            structure(&e.doc, context);
        }
        if result.is_null() || result.get("next_cursor").is_some() {
            query::add_labels(&e.doc, context);
        }
    }
}

// Compare actual rendered text, not board names or IDs. Identical text can be
// intentional (e.g. themes), so this is evidence, not a completion check.
pub(super) fn matching_text(doc: &Document) -> Value {
    let mut groups = std::collections::BTreeMap::<Vec<&str>, Vec<&str>>::new();
    for (board, _) in doc.boards().take(100) {
        let mut labels: Vec<_> = doc
            .rendered(Some(&board.id))
            .filter_map(|node| match &node.content {
                Content::Text { text, .. } if !text.trim().is_empty() => Some(text.as_str()),
                _ => None,
            })
            .collect();
        if !labels.is_empty() {
            labels.sort_unstable();
            groups.entry(labels).or_default().push(&board.id);
        }
    }
    json!(
        groups
            .into_values()
            .filter(|ids| ids.len() > 1)
            .collect::<Vec<_>>()
    )
}

// Give the author enough structure to reuse a board without rediscovering
// its origin and first-level containers. Samples are not an inventory.
pub(super) fn structure(doc: &Document, context: &mut Value) {
    let mut components = Vec::new();
    let mut regions = Vec::new();
    let mut per_board = HashMap::new();
    for node in doc.nodes().values() {
        if matches!(node.content, Content::Component) && components.len() < 16 {
            components.push(json!([node.id, node.name]));
        }
        if regions.len() == 32
            || !matches!(
                node.content,
                Content::Frame | Content::Group | Content::Instance { .. } | Content::Component
            )
        {
            continue;
        }
        let Some(parent) = node.parent.as_ref().and_then(|id| doc.nodes().get(id)) else {
            continue;
        };
        if !matches!(parent.content, Content::Artboard) {
            continue;
        }
        let count = per_board.entry(&parent.id).or_insert(0);
        if *count < 8 {
            let resolved = doc.resolved(&node.id).unwrap_or(node);
            regions.push(json!([
                parent.id,
                node.id,
                node.name,
                resolved.x,
                resolved.y,
                resolved.width,
                resolved.height
            ]));
            *count += 1;
        }
    }
    context["component_samples"] = json!(components);
    context["board_region_samples"] = json!(regions);
}

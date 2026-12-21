use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use design_api::read::{Asset, Page, Read};

use std::collections::BTreeMap;
type Published<'a> = BTreeMap<&'a str, &'a Node>;

fn published<'a>(doc: &'a Document, board: Option<&'a str>) -> Published<'a> {
    doc.rendered(board).map(|n| (n.id.as_str(), n)).collect()
}

impl Scope {
    fn snapshot(&self, store: &Store, rev: u64) -> Result<Document> {
        ensure!(
            rev >= self.start && rev <= store.revision(&self.design)?,
            "revision_unavailable: call get_design again and use the returned revision for every page"
        );
        let doc = store.load(&self.design, rev)?;
        if let Some(root) = &self.board {
            ensure!(
                doc.nodes()
                    .get(root)
                    .is_some_and(|n| matches!(n.content, Content::Artboard)),
                "granted artboard unavailable"
            );
        }
        Ok(doc)
    }

    fn board<'a>(&'a self, doc: &'a Document, requested: Option<&str>) -> Result<Option<&'a str>> {
        let Some(key) = requested else {
            return Ok(self.board.as_deref());
        };
        let mut boards = doc
            .boards()
            .map(|(n, _)| n)
            .filter(|n| self.board.as_ref().is_none_or(|id| &n.id == id));
        if let Some(node) = doc.nodes().get(key).filter(|n| {
            matches!(n.content, Content::Artboard)
                && self.board.as_ref().is_none_or(|id| &n.id == id)
        }) {
            return Ok(Some(&node.id));
        }
        let first = boards
            .find(|n| n.name == key)
            .context("artboard unavailable: use an artboard ID returned by get_design")?;
        ensure!(
            !boards.any(|n| n.name == key),
            "ambiguous artboard name: use its ID from get_design"
        );
        Ok(Some(&first.id))
    }

    pub(super) fn answer(&self, store: &Store, read: Read) -> Result<Value> {
        let (id, revision) = match &read {
            Read::List(args) => return Ok(text(self.list(store, args)?)),
            Read::SearchIcons(args) => {
                let limit = args.limit.unwrap_or(16);
                ensure!(
                    (1..=design_api::MAX_PAGE).contains(&limit),
                    "limit must be 1-128"
                );
                if args.source == Some(design_api::IconSource::Iconify) {
                    ensure!(self.iconify.enabled, "Iconify 搜索未启用，请先在设置中开启");
                    let result = crate::iconify::search(
                        &self.iconify.endpoint,
                        args.query.as_deref().unwrap_or_default(),
                        limit,
                    )?;
                    return Ok(text(
                        json!({"items":result.icons,"source":"iconify","truncated":result.total > limit}),
                    ));
                }
                let (items, total) = design_api::search_icons(args.query.as_deref(), limit);
                return Ok(text(
                    json!({"items":items,"source":"local","truncated":total > limit}),
                ));
            }
            Read::Design(a) => (a.design_id.as_deref(), a.revision),
            Read::Nodes(a) | Read::Styles(a) | Read::Components(a) => {
                (Some(a.design_id.as_str()), Some(a.revision))
            }
            Read::Preview(a) => (Some(a.design_id.as_str()), Some(a.revision)),
            Read::Asset(a) => (Some(a.design_id.as_str()), Some(a.revision)),
            Read::Changes(a) => (Some(a.design_id.as_str()), Some(a.revision)),
        };
        let (scope, latest) = self.select(store, id)?;
        scope.read_at(store, &read, revision.unwrap_or(latest))
    }

    fn read_at(&self, store: &Store, read: &Read, revision: u64) -> Result<Value> {
        let board = match read {
            Read::Preview(a) => a.artboard.as_deref(),
            Read::Nodes(a) | Read::Styles(a) | Read::Components(a) => a.artboard.as_deref(),
            _ => None,
        };
        let source = self.snapshot(store, revision)?;
        let root = self.board(&source, board)?;
        if let Read::Preview(a) = read {
            return preview(store, &source, root, a.region);
        }
        let doc = published(&source, root);
        let payload = match read {
            Read::Design(a) => summary(&doc, a.offset),
            Read::Nodes(a) => page(&doc, a, Some, |n| Ok(json!(n)))?,
            Read::Styles(a) => {
                let mut fonts = graphics::TextMeasurer::default();
                page(&doc, a, Some, |n| style(n, &source, &mut fonts))?
            }
            Read::Components(a) => page(&doc, a, component, Ok)?,
            Read::Asset(a) => return asset(store, &doc, a),
            Read::Preview(_) => unreachable!(),
            Read::Changes(a) => {
                ensure!(a.since <= revision, "invalid range");
                let old = self.snapshot(store, a.since)?;
                changes(&doc, &published(&old, self.board.as_deref()), a.offset)
            }
            Read::List(_) => unreachable!(),
            Read::SearchIcons(_) => unreachable!(),
        };
        Ok(text(
            json!({"design_id":self.design,"revision":revision,"data":payload}),
        ))
    }
}

fn summary(doc: &Published<'_>, offset: usize) -> Value {
    let mut iter = doc.values().filter(|n| n.parent.is_none()).skip(offset);
    let boards: Vec<_> = iter.by_ref().take(128)
        .map(|n| json!({"id":n.id,"name":n.name,"x":n.x,"y":n.y,"width":n.width,"height":n.height,"fill":n.fill}))
        .collect();
    let next = iter.next().map(|_| offset + boards.len());
    let layout_profiles: Vec<_> = doc
        .values()
        .filter(|node| node.parent.is_none() && matches!(node.content, Content::Artboard))
        .take(128)
        .map(|board| {
            json!({"id":board.id,"profile":design_api::layout_profile(board.width, board.height)})
        })
        .collect();
    json!({"artboards":boards,"count":doc.len(),"format":1,"next_offset":next,
        "layout_profiles":layout_profiles,
        "web_guidance":design_api::read::WEB_LAYOUT,
        "next":"Use the returned design_id and revision for get_nodes, get_styles and get_preview. Pass a board ID as artboard, not design_id or ids."})
}

fn page<'a, T>(
    doc: &Published<'a>,
    a: &Page,
    select: impl Fn(&'a Node) -> Option<T>,
    mut project: impl FnMut(T) -> Result<Value>,
) -> Result<Value> {
    let ids: std::collections::HashSet<_> = a.ids.iter().map(String::as_str).collect();
    for (i, id) in a.ids.iter().enumerate() {
        ensure!(
            doc.contains_key(id.as_str()),
            "ids[{i}] is unavailable. Omit ids to read all nodes or pass artboard to read one board."
        );
    }
    let nodes = doc
        .values()
        .filter(|n| ids.is_empty() || ids.contains(n.id.as_str()))
        .copied()
        .filter_map(select)
        .skip(a.offset);
    let mut items = Vec::new();
    let mut bytes = 0;
    let mut next = None;
    for node in nodes.take(65) {
        if items.len() == 64 {
            next = Some(a.offset + items.len());
            break;
        }
        let item = project(node)?;
        bytes += serde_json::to_vec(&item)?.len();
        if bytes > 256 * 1024 && !items.is_empty() {
            next = Some(a.offset + items.len());
            break;
        }
        items.push(item);
    }
    Ok(json!({"items":items,"next_offset":next}))
}

fn component(n: &Node) -> Option<Value> {
    match &n.content {
        Content::Component => {
            Some(json!({"id":n.id,"name":n.name,"kind":"component","layout":n.layout}))
        }
        Content::Instance {
            component,
            overrides,
        } => Some(
            json!({"id":n.id,"name":n.name,"kind":"instance","component":component,"overrides":overrides}),
        ),
        _ => None,
    }
}

fn style(n: &Node, doc: &Document, fonts: &mut graphics::TextMeasurer) -> Result<Value> {
    let mut value = json!({"id":n.id,"fill":n.fill,"radius":n.radius,"appearance":n.appearance,"tokens":n.styles,"layout":n.layout});
    if let Content::Text {
        size,
        bold,
        typography,
        ..
    } = &n.content
    {
        let metrics = fonts.local_metrics(doc, &n.id)?;
        value["text"] = json!({"size":size,"bold":bold,"typography":typography,"metrics":crate::text_layout(&metrics)});
    }
    Ok(value)
}

fn changes(doc: &Published<'_>, old: &Published<'_>, offset: usize) -> Value {
    let mut iter = old
        .keys()
        .filter(|id| !doc.contains_key(*id))
        .map(|id| json!({"removed":id}))
        .chain(
            doc.values()
                .filter(|n| old.get(n.id.as_str()) != Some(n))
                .map(|n| json!({"changed":n.id})),
        )
        .skip(offset);
    let items: Vec<_> = iter.by_ref().take(256).collect();
    let next = iter.next().map(|_| offset + 256);
    json!({"items":items,"next_offset":next})
}

fn text(value: Value) -> Value {
    json!({"content":[{"type":"text","text":value.to_string()}],"structuredContent":value})
}

fn png_asset(a: &Asset, bytes: &[u8]) -> Result<Value> {
    if a.offset.is_none() && bytes.len() < 8 * 1024 * 1024 {
        return Ok(
            json!({"content":[{"type":"image","mimeType":"image/png","data":STANDARD.encode(bytes)}]}),
        );
    }
    let offset = a.offset.unwrap_or_default();
    ensure!(offset < bytes.len(), "invalid asset offset");
    let end = (offset + 1536 * 1024).min(bytes.len());
    Ok(text(json!({
        "design_id":a.design_id,"revision":a.revision,"id":a.id,
        "mimeType":"image/png","encoding":"base64","total_bytes":bytes.len(),
        "offset":offset,"next_offset":(end < bytes.len()).then_some(end),
        "data":STANDARD.encode(&bytes[offset..end])
    })))
}

fn asset(store: &Store, doc: &Published<'_>, a: &Asset) -> Result<Value> {
    let id = a.id.as_str();
    for n in doc.values() {
        if let Content::Image { asset, .. } = &n.content
            && asset == id
        {
            return png_asset(a, &store.asset(asset)?);
        }
    }
    let n = doc.get(id).copied().context("asset unavailable")?;
    ensure!(
        matches!(n.content, Content::Path { .. }),
        "asset unavailable"
    );
    ensure!(
        a.offset.is_none(),
        "offset is only supported for PNG assets"
    );
    let mut artboard = n.clone();
    artboard.content = Content::Artboard;
    artboard.styles = Default::default();
    artboard.layout = Default::default();
    artboard.appearance = Default::default();
    artboard.radius = 0.;
    artboard.parent = None;
    artboard.id = format!("asset_{}", Uuid::new_v4());
    artboard.fill = "#00000000".into();
    let mut vector = n.clone();
    vector.parent = Some(artboard.id.clone());
    vector.id = "vector".into();
    vector.styles = Default::default();
    vector.layout = Default::default();
    vector.x = 0.;
    vector.y = 0.;
    let mut one = Document::default();
    one.apply(
        0,
        &Edit {
            put: vec![artboard, vector],
            remove: vec![],
        },
    )?;
    Ok(text(
        json!({"id":id,"mimeType":"image/svg+xml","svg":String::from_utf8(Scene::new(&one)?.svg())?}),
    ))
}

fn preview(
    store: &Store,
    doc: &Document,
    board: Option<&str>,
    region: Option<[f32; 4]>,
) -> Result<Value> {
    ensure!(!doc.nodes().is_empty(), "empty design");
    let scene = Scene::for_board(doc, board, |id| store.asset(id))?;
    let data = STANDARD.encode(if let Some(area) = region {
        scene.crop(area, 1920)?
    } else {
        scene.png(1920)?
    });
    Ok(json!({"content":[{"type":"image","mimeType":"image/png","data":data}]}))
}

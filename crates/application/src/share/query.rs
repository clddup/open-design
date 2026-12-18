use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use design_api::read::{Asset, Page, Read};

use std::collections::BTreeMap;
type Published<'a> = BTreeMap<&'a str, &'a Node>;

fn published<'a>(doc: &'a Document, board: Option<&'a str>) -> Published<'a> {
    doc.rendered(board).map(|n| (n.id.as_str(), n)).collect()
}

impl Scope {
    fn snapshot(&self, store: &Store, rev: u64, board: Option<&str>) -> Result<Document> {
        ensure!(
            rev >= self.start && rev <= store.revision(&self.design)?,
            "revision_unavailable: call get_design again"
        );
        let doc = store.load(&self.design, rev)?;
        if let (Some(requested), Some(granted)) = (board, &self.board) {
            ensure!(requested == granted, "outside grant");
        }
        let Some(root) = board.or(self.board.as_deref()) else {
            return Ok(doc);
        };
        ensure!(
            doc.nodes()
                .get(root)
                .is_some_and(|n| matches!(n.content, Content::Artboard)),
            "artboard unavailable"
        );
        Ok(doc)
    }

    pub(super) fn answer(&self, store: &Store, read: Read) -> Result<Value> {
        let latest = store.revision(&self.design)?;
        let (id, revision) = match &read {
            Read::List(_) => {
                return Ok(text(
                    json!({"designs":[{"design_id":self.design,"revision":latest,"artboard":self.board}]}),
                ));
            }
            Read::Design(a) => (&a.design_id, a.revision.unwrap_or(latest)),
            Read::Nodes(a) | Read::Styles(a) | Read::Components(a) => (&a.design_id, a.revision),
            Read::Preview(a) => (&a.design_id, a.revision),
            Read::Asset(a) => (&a.design_id, a.revision),
            Read::Changes(a) => (&a.design_id, a.revision),
        };
        ensure!(id == &self.design, "outside grant");
        let board = if let Read::Preview(a) = &read {
            a.artboard.as_deref()
        } else {
            None
        };
        let source = self.snapshot(store, revision, board)?;
        let root = board.or(self.board.as_deref());
        if let Read::Preview(a) = &read {
            return preview(store, &source, root, a.region);
        }
        let doc = published(&source, root);
        let payload = match &read {
            Read::Design(_) => summary(&doc),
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
                let old = self.snapshot(store, a.since, None)?;
                changes(&doc, &published(&old, self.board.as_deref()), a.offset)
            }
            Read::List(_) => unreachable!(),
        };
        Ok(text(
            json!({"design_id":self.design,"revision":revision,"data":payload}),
        ))
    }
}

fn summary(doc: &Published<'_>) -> Value {
    let boards: Vec<_> = doc
        .values()
        .filter(|n| n.parent.is_none())
        .take(128)
        .map(|n| json!({"id":n.id,"name":n.name,"width":n.width,"height":n.height}))
        .collect();
    json!({"artboards":boards,"count":doc.len(),"format":1})
}

fn page<'a, T>(
    doc: &Published<'a>,
    a: &Page,
    select: impl Fn(&'a Node) -> Option<T>,
    project: impl FnMut(T) -> Result<Value>,
) -> Result<Value> {
    ensure!(
        a.ids.len() <= 64 && a.ids.iter().all(|id| doc.contains_key(id.as_str())),
        "invalid node selection"
    );
    let mut nodes = doc
        .values()
        .filter(|n| a.ids.is_empty() || a.ids.contains(&n.id))
        .copied()
        .filter_map(select)
        .skip(a.offset);
    let items = nodes
        .by_ref()
        .take(64)
        .map(project)
        .collect::<Result<Vec<_>>>()?;
    let next = nodes.next().map(|_| a.offset + 64);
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

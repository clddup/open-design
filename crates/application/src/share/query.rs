use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use design_api::read::{Page, Read};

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
        let nodes = doc
            .subtree(root)
            .into_iter()
            .map(|id| (id.clone(), doc.nodes()[&id].clone()))
            .collect();
        Document::restore(rev, nodes)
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
        let doc = self.snapshot(store, revision, board)?;
        let payload = match read {
            Read::Design(_) => summary(&doc),
            Read::Nodes(a) => page(&doc, &a, |n| Some(json!(n)))?,
            Read::Styles(a) => page(&doc, &a, |n| Some(style(n)))?,
            Read::Components(a) => page(&doc, &a, |_| None)?,
            Read::Asset(a) => return asset(store, &doc, &a.id),
            Read::Preview(a) => return preview(store, &doc, a.region),
            Read::Changes(a) => {
                ensure!(a.since <= revision, "invalid range");
                let old = self.snapshot(store, a.since, None)?;
                changes(&doc, &old, a.offset)
            }
            Read::List(_) => unreachable!(),
        };
        Ok(text(
            json!({"design_id":self.design,"revision":revision,"data":payload}),
        ))
    }
}

fn summary(doc: &Document) -> Value {
    let boards: Vec<_> = doc
        .nodes()
        .values()
        .filter(|n| n.parent.is_none())
        .take(128)
        .map(|n| json!({"id":n.id,"name":n.name,"width":n.width,"height":n.height}))
        .collect();
    json!({"artboards":boards,"count":doc.nodes().len(),"format":1})
}

fn page(doc: &Document, a: &Page, project: impl Fn(&Node) -> Option<Value>) -> Result<Value> {
    ensure!(
        a.ids.len() <= 64 && a.ids.iter().all(|id| doc.nodes().contains_key(id)),
        "invalid node selection"
    );
    let mut nodes = doc
        .nodes()
        .values()
        .filter(|n| a.ids.is_empty() || a.ids.contains(&n.id))
        .filter_map(project)
        .skip(a.offset);
    let items: Vec<_> = nodes.by_ref().take(64).collect();
    let next = nodes.next().map(|_| a.offset + 64);
    Ok(json!({"items":items,"next_offset":next}))
}

fn style(n: &Node) -> Value {
    let mut value = json!({"id":n.id,"fill":n.fill,"radius":n.radius,"appearance":n.appearance});
    if let Content::Text {
        size,
        bold,
        typography,
        ..
    } = &n.content
    {
        value["text"] = json!({"size":size,"bold":bold,"typography":typography});
    }
    value
}

fn changes(doc: &Document, old: &Document, offset: usize) -> Value {
    let mut iter = old
        .nodes()
        .keys()
        .filter(|id| !doc.nodes().contains_key(*id))
        .map(|id| json!({"removed":id}))
        .chain(
            doc.nodes()
                .values()
                .filter(|n| old.nodes().get(&n.id) != Some(n))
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

fn asset(store: &Store, doc: &Document, id: &str) -> Result<Value> {
    for n in doc.nodes().values() {
        if let Content::Image { asset, .. } = &n.content
            && asset == id
        {
            let bytes = store.asset(asset)?;
            ensure!(
                bytes.len() < 8 * 1024 * 1024,
                "asset exceeds transport limit"
            );
            return Ok(
                json!({"content":[{"type":"image","mimeType":"image/png","data":STANDARD.encode(bytes)}]}),
            );
        }
    }
    let n = doc.nodes().get(id).context("asset unavailable")?;
    ensure!(
        matches!(n.content, Content::Path { .. }),
        "asset unavailable"
    );
    let mut artboard = n.clone();
    artboard.content = Content::Artboard;
    artboard.appearance = Default::default();
    artboard.radius = 0.;
    artboard.parent = None;
    artboard.id = format!("asset_{}", Uuid::new_v4());
    artboard.fill = "#00000000".into();
    let mut vector = n.clone();
    vector.parent = Some(artboard.id.clone());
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

fn preview(store: &Store, doc: &Document, region: Option<[f32; 4]>) -> Result<Value> {
    ensure!(!doc.nodes().is_empty(), "empty design");
    let scene = Scene::with_assets(doc, |id| store.asset(id))?;
    let data = STANDARD.encode(if let Some(area) = region {
        scene.crop(area, 1920)?
    } else {
        scene.png(1920)?
    });
    Ok(json!({"content":[{"type":"image","mimeType":"image/png","data":data}]}))
}

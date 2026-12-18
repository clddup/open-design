use super::*;

pub(super) fn inspect(doc: &Document, ids: &[String]) -> Result<Value> {
    ensure!(!ids.is_empty() && ids.len() <= 64, "inspect 1-64 IDs");
    let mut entries = Vec::new();
    for id in ids {
        let visible = doc.resolved(id).context("unknown inspect id")?;
        entries.push(json!({
            "source":doc.nodes().get(id),
            "rendered":visible,
        }));
    }
    let children: Vec<_> = doc
        .rendered(None)
        .filter(|n| n.parent.as_ref().is_some_and(|p| ids.contains(p)))
        .take(128)
        .map(|n| [n.id.as_str(), &n.name])
        .collect();
    Ok(json!({"items":entries,"children":children}))
}

pub(super) fn geometry(doc: &Document, selected: &[String]) -> Vec<Value> {
    let mut entries = Vec::new();
    for n in doc.rendered(None) {
        let is_selected = selected
            .iter()
            .any(|id| id == n.id.split('/').next().unwrap_or_default());
        if !is_selected && (entries.len() >= 80 || doc.nodes().get(&n.id) == Some(n)) {
            continue;
        }
        entries.push(json!({"id":n.id,"parent":n.parent,"local_xywh":[n.x,n.y,n.width,n.height],"fill":n.fill}));
        if entries.len() == 144 {
            break;
        }
    }
    entries
}

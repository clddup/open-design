use super::*;
use std::collections::VecDeque;

const READ_BUDGET: usize = 32 * 1024;

pub(super) fn prior_edits(history: &[Message]) -> Vec<Value> {
    let mut edits: Vec<_> = history
        .iter()
        .rev()
        .skip_while(|m| m.role != "user")
        .filter(|m| m.role == "edit" && m.revision.is_some())
        .take(4)
        .map(|m| json!({"revision":m.revision,"label":m.body}))
        .collect();
    edits.reverse();
    edits
}

const LIMIT: usize = 120;

impl Editor {
    pub(crate) fn load_recent_ids(
        store: &Store,
        design: &str,
        doc: &Document,
    ) -> Result<Vec<String>> {
        if doc.nodes().len() <= LIMIT {
            return Ok(Vec::new());
        }
        Ok(store
            .edit_at(design, doc.revision())?
            .as_ref()
            .map(Self::changed_ids)
            .unwrap_or_default())
    }

    pub(crate) fn changed_ids(edit: &Edit) -> Vec<String> {
        edit.put
            .iter()
            .rev()
            .take(64)
            .map(|n| n.id.clone())
            .collect()
    }
}

// Keep the bounded sample in stable ID order, but don't make a large document's
// last edit invisible just because its IDs sort after the first page.
pub(super) fn context_nodes<'a>(doc: &'a Document, recent: &[String]) -> Vec<&'a Node> {
    let nodes = doc.nodes();
    if nodes.len() <= LIMIT || recent.is_empty() {
        return nodes.values().take(LIMIT).collect();
    }
    let mut sample = std::collections::BTreeMap::new();
    for node in recent.iter().filter_map(|id| nodes.get(id)) {
        sample.insert(&node.id, node);
    }
    let parents = recent.iter().filter_map(|id| {
        let parent = nodes.get(id)?.parent.as_ref()?;
        nodes.get(parent)
    });
    for node in parents.chain(nodes.values()) {
        if sample.len() == LIMIT {
            break;
        }
        sample.insert(&node.id, node);
    }
    sample.into_values().collect()
}

#[derive(Default)]
pub(super) struct ReadHistory {
    entries: VecDeque<(usize, Value)>,
}

impl ReadHistory {
    pub fn remember(&mut self, result: Value) -> Result<()> {
        let size = serde_json::to_vec(&result)?.len() + 1;
        if size + 2 > READ_BUDGET {
            return Ok(());
        }
        let mut used = 2 + self.entries.iter().map(|(n, _)| n).sum::<usize>();
        while used + size > READ_BUDGET {
            let (removed, _) = self.entries.pop_front().context("missing read history")?;
            used -= removed;
        }
        self.entries.push_back((size, result));
        Ok(())
    }

    pub fn results(&self) -> Vec<&Value> {
        self.entries.iter().map(|(_, value)| value).collect()
    }
}

pub(super) fn inspect(e: &Editor, ids: &[String]) -> Result<(Value, String)> {
    ensure!(!ids.is_empty() && ids.len() <= 64, "inspect 1-64 IDs");
    let doc = &e.doc;
    let mut entries = Vec::new();
    let mut names = Vec::new();
    let mut missing = Vec::new();
    for id in ids {
        let Some(visible) = doc.resolved(id) else {
            missing.push(id);
            continue;
        };
        names.push(if visible.name.is_empty() {
            id.as_str()
        } else {
            visible.name.as_str()
        });
        let mut item = json!({"source":doc.nodes().get(id),"rendered":visible});
        if let Some(metrics) = text_metrics(&e.scene, id) {
            item["text_metrics"] = metrics;
        }
        entries.push(item);
    }
    let children: Vec<_> = doc
        .rendered(None)
        .filter(|n| n.parent.as_ref().is_some_and(|p| ids.contains(p)))
        .take(128)
        .map(|n| [n.id.as_str(), &n.name])
        .collect();
    let mut result = json!({"items":entries,"children":children});
    let mut summary = names.join("、");
    if !missing.is_empty() {
        result["missing_ids"] = json!(missing);
        result["recovery"] = json!(
            "These IDs are absent at this revision. Use returned items or browse for current IDs. Do not repeat missing IDs."
        );
        if !summary.is_empty() {
            summary.push_str(" · ");
        }
        summary.push_str(&format!("{} 个对象未找到", missing.len()));
    }
    Ok((result, summary))
}

fn text_metrics(scene: &Scene, id: &str) -> Option<Value> {
    let m = scene.text_metrics(id)?;
    let mut layout = crate::text_layout(m);
    layout["clipped_by"] = json!(m.clipped_by);
    layout["overflow"] = json!(m.overflow);
    if let Some(cover) = scene.text_coverage().covered_by.get(id) {
        layout["covered_by"] = json!(cover);
    }
    Some(layout)
}

pub(super) fn text_issues(scene: &Scene) -> (Value, Value) {
    let coverage = scene.text_coverage();
    let mut issues = serde_json::Map::new();
    for id in coverage.covered_by.keys().chain(scene.text_overflow()) {
        if let Some(metrics) = text_metrics(scene, id) {
            issues.insert(id.clone(), metrics);
        }
        if issues.len() == 16 {
            break;
        }
    }
    let counts = json!({"checked":coverage.checked,"limited":coverage.limited,
        "covered":coverage.covered_by.len()});
    (issues.into(), counts)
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

#[test]
fn history_evicts_whole_reads_and_skips_oversized_entries() {
    let mut history = ReadHistory::default();
    let latest = json!({"items":"新".repeat(8000)});
    history
        .remember(json!({"items":"旧".repeat(4000)}))
        .unwrap();
    history.remember(latest.clone()).unwrap();
    history.remember(json!("a".repeat(READ_BUDGET))).unwrap();
    assert_eq!(history.results(), [&latest]);
}

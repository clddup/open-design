use super::*;
use std::collections::VecDeque;

const READ_BUDGET: usize = 32 * 1024;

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
    for id in ids {
        let visible = doc.resolved(id).context("unknown inspect id")?;
        names.push(if visible.name.is_empty() {
            id.as_str()
        } else {
            visible.name.as_str()
        });
        let mut item = json!({"source":doc.nodes().get(id),"rendered":visible});
        if let Some(metrics) = e.scene.text_metrics(id) {
            item["text_metrics"] = text_metrics(metrics);
        }
        entries.push(item);
    }
    let children: Vec<_> = doc
        .rendered(None)
        .filter(|n| n.parent.as_ref().is_some_and(|p| ids.contains(p)))
        .take(128)
        .map(|n| [n.id.as_str(), &n.name])
        .collect();
    Ok((
        json!({"items":entries,"children":children}),
        names.join("、"),
    ))
}

fn text_metrics(m: &graphics::TextMetrics) -> Value {
    let [_, _, _, h] = m.ink_xywh;
    json!({
        "lines":m.lines,
        "unwrapped_width":m.unwrapped_width.ceil(),
        "required_height_at_current_width":m.paragraph_height.max(h).ceil(),
        "ink_xywh":m.ink_xywh,
        "paint_offset":m.paint_offset,
        "clipped_by":m.clipped_by,
        "overflow":m.overflow
    })
}

pub(super) fn text_issues(scene: &Scene) -> Value {
    scene
        .text_overflow()
        .iter()
        .take(16)
        .filter_map(|id| {
            scene
                .text_metrics(id)
                .map(|m| (id.clone(), text_metrics(m)))
        })
        .collect::<serde_json::Map<_, _>>()
        .into()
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

use super::*;
use std::collections::{BTreeMap, HashSet, VecDeque};

const READ_BUDGET: usize = 32 * 1024;

pub(super) fn conversation(history: &[Message]) -> Result<(Vec<&Message>, Vec<Value>, bool)> {
    let request = history
        .iter()
        .rposition(|m| m.role == "user")
        .context("缺少用户请求")?;
    let start = history[request..]
        .iter()
        .rposition(|m| m.role == "resume")
        .unwrap_or(0)
        + request;
    let mut edits: Vec<_> = history[..start]
        .iter()
        .rev()
        .filter(|m| m.role == "edit" && m.revision.is_some())
        .take(4)
        .map(|m| json!({"revision":m.revision,"label":m.body}))
        .collect();
    edits.reverse();
    let mut messages = Vec::new();
    let mut remaining = budget::RECENT_COMMITS;
    for (index, message) in history.iter().enumerate().rev() {
        match message.role.as_str() {
            // Keep the transcript intact in storage, but don't feed failed plans back as progress.
            "assistant" if history.get(index + 1).is_some_and(|m| m.role == "retry") => {}
            "user" | "assistant" => messages.push(message),
            "edit" if index > request && remaining > 0 && message.revision.is_some() => {
                messages.push(message);
                remaining -= 1;
            }
            _ => {}
        }
    }
    messages.reverse();
    Ok((messages, edits, start > request))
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

fn region_objects(e: &Editor, region: Option<[f32; 4]>) -> Result<(Vec<&Node>, Value)> {
    let Some(area) = region else {
        return Ok((Vec::new(), Value::Null));
    };
    let mut hits = e.scene.intersecting(area);
    let mut layers = Vec::new();
    let mut items = Vec::new();
    for (id, bounds) in hits.by_ref().take(32) {
        let node = e.doc.nodes().get(id).context("圈定区域与当前作品不一致")?;
        layers.push(node);
        items.push(json!({"id":id,"parent":node.parent,"world_xywh":bounds}));
    }
    Ok((
        layers,
        json!({"items":items,"truncated":hits.next().is_some()}),
    ))
}

pub(super) struct Focus<'a> {
    pub ids: Vec<&'a str>,
    pub selected: Vec<&'a Node>,
    descendants: Vec<&'a Node>,
    truncated: bool,
}

impl<'a> Focus<'a> {
    pub fn new(doc: &'a Document, selected: &[String]) -> Self {
        let roots: HashSet<_> = selected.iter().map(String::as_str).collect();
        let mut tree = doc.subtrees(selected.iter().map(String::as_str)).peekable();
        let mut sample = Vec::new();
        while let Some(root) = tree.next_if(|n| roots.contains(n.id.as_str())) {
            sample.push(root);
        }
        let ids = sample.iter().map(|n| n.id.as_str()).collect();
        sample.truncate(64);
        Self {
            ids,
            selected: sample,
            descendants: tree.by_ref().take(64).collect(),
            truncated: tree.next().is_some(),
        }
    }

    pub fn contents(&self) -> Value {
        let ids: Vec<_> = self.descendants.iter().map(|node| &node.id).collect();
        json!({"ids":ids, "truncated":self.truncated})
    }
}

// Keep the existing source-node budget. Selected roots have their own sample.
pub(super) fn context_nodes<'a>(
    e: &'a Editor,
    region: Option<[f32; 4]>,
    focus: &Focus<'a>,
) -> Result<(Vec<&'a Node>, Value)> {
    let nodes = e.doc.nodes();
    let (mut priority, objects) = region_objects(e, region)?;
    if nodes.len() <= LIMIT {
        return Ok((nodes.values().take(LIMIT).collect(), objects));
    }
    priority.extend(e.recent_ids.iter().filter_map(|id| nodes.get(id)));
    priority.extend(focus.descendants.iter().copied());
    priority.extend(
        focus
            .ids
            .iter()
            .skip(focus.selected.len())
            .filter_map(|id| nodes.get(*id)),
    );
    let mut sample = std::collections::BTreeMap::new();
    let parents = focus
        .selected
        .iter()
        .chain(&priority)
        .filter_map(|n| nodes.get(n.parent.as_ref()?));
    for node in priority
        .iter()
        .copied()
        .chain(parents)
        .chain(nodes.values())
    {
        if sample.len() == LIMIT {
            break;
        }
        sample.insert(&node.id, node);
    }
    Ok((sample.into_values().collect(), objects))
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
        self.entries.retain(|(_, value)| value != &result);
        let mut used = 2 + self.entries.iter().map(|(n, _)| n).sum::<usize>();
        while used + size > READ_BUDGET {
            let (removed, _) = self.entries.pop_front().context("missing read history")?;
            used -= removed;
        }
        self.entries.push_back((size, result));
        Ok(())
    }

    pub fn previous(&self, current: &Value) -> Vec<&Value> {
        self.entries
            .iter()
            .map(|(_, value)| value)
            .filter(|value| *value != current)
            .collect()
    }
}

fn children<'a, 'p>(
    doc: &'a Document,
    parents: impl Iterator<Item = &'p str>,
) -> (Vec<[&'a str; 2]>, Value) {
    let parents: HashSet<_> = parents.collect();
    let mut names = Vec::new();
    let mut groups = BTreeMap::<_, Vec<Value>>::new();
    let mut truncated = false;
    for node in doc.rendered(None) {
        let Some(parent) = node.parent.as_deref().filter(|p| parents.contains(p)) else {
            continue;
        };
        if names.len() == 128 {
            truncated = true;
            break;
        }
        names.push([node.id.as_str(), node.name.as_str()]);
        groups.entry(parent).or_default().push(json!({
            "id":node.id, "z":node.z, "local_xywh":[node.x,node.y,node.width,node.height]
        }));
    }
    (names, json!({"groups":groups, "truncated":truncated}))
}

fn inspect_item(e: &Editor, visible: &Node) -> Value {
    let doc = &e.doc;
    let id = &visible.id;
    let mut item = json!({"source":doc.nodes().get(id),"rendered":visible});
    if let Some(metrics) = text_metrics(&e.scene, id) {
        item["text_metrics"] = metrics;
    }
    if let Some(metrics) = image_metrics(&e.scene, id) {
        item["image_metrics"] = metrics;
    }
    item
}

pub(super) fn inspect(
    e: &Editor,
    ids: &[String],
    include: &[design_api::Detail],
) -> Result<(Value, String)> {
    ensure!(
        (1..=design_api::MAX_INSPECT).contains(&ids.len()),
        "inspect 1-64 IDs"
    );
    let doc = &e.doc;
    let mut entries = Vec::new();
    let mut names = Vec::new();
    let mut missing = Vec::new();
    let mut bytes = 0;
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
        let item = inspect_item(e, visible);
        let selected = super::query::details(e, visible, item, include);
        bytes += serde_json::to_vec(&selected)?.len();
        ensure!(
            bytes <= 384 * 1024,
            "inspect result too large; request fewer IDs or fields"
        );
        entries.push(selected);
    }
    let mut result = json!({"items":entries});
    if include.is_empty() || include.contains(&design_api::Detail::Children) {
        let (names_by_id, layout) = children(doc, ids.iter().map(String::as_str));
        result["children"] = json!(names_by_id);
        result["child_layout"] = layout;
    }
    if e.scene.board_count() > 1
        && let Some(board) = e.scene.common_board(ids)
    {
        result["artboard_id"] = json!(board);
    }
    let summary = inspect_summary(&mut result, &names, &missing);
    Ok((result, summary))
}

fn inspect_summary(result: &mut Value, names: &[&str], missing: &[&String]) -> String {
    let mut summary = names.join("、");
    if !missing.is_empty() {
        result["missing_ids"] = json!(missing);
        result["recovery"] = json!(
            "These IDs are absent at this revision. Use returned items or search_nodes for current IDs."
        );
        if !summary.is_empty() {
            summary.push_str(" · ");
        }
        summary.push_str(&format!("{} 个对象未找到", missing.len()));
    }
    summary
}

pub(super) fn image_metrics(scene: &Scene, id: &str) -> Option<Value> {
    let m = scene.image_metrics(id)?;
    Some(json!({"asset_px":m.asset_px,"crop_px":m.crop_px,"scale_xy":m.scale_xy}))
}

fn text_metrics(scene: &Scene, id: &str) -> Option<Value> {
    let m = scene.text_metrics(id)?;
    let mut layout = crate::text_layout(m);
    layout["clipped_by"] = json!(m.clipped_by);
    layout["overflow"] = json!(m.overflow);
    if let Some(cover) = scene.text_coverage().covered_by.get(id) {
        layout["covered_by"] = json!(cover);
    }
    if let Some(pair) = scene.text_contrast().pairs.get(id) {
        layout["contrast"] = json!({"background_id":pair.background_id,
            "foreground":pair.foreground,"background":pair.background,
            "ratio":pair.ratio,"low":pair.low()});
    }
    Some(layout)
}

pub(super) fn text_issues(scene: &Scene) -> (Value, Value, Value) {
    let coverage = scene.text_coverage();
    let contrast = scene.text_contrast();
    let mut issues = serde_json::Map::new();
    for id in coverage
        .covered_by
        .keys()
        .chain(scene.text_overflow())
        .chain(&contrast.low_ids)
    {
        if let Some(metrics) = text_metrics(scene, id) {
            issues.insert(id.clone(), metrics);
        }
        if issues.len() == 16 {
            break;
        }
    }
    let counts = json!({"checked":coverage.checked,"limited":coverage.limited,
        "covered":coverage.covered_by.len()});
    let checked = contrast.pairs.len();
    let contrast_counts = json!({"checked":checked,"unchecked":contrast.total-checked,
        "limited":contrast.limited,"low":contrast.low_ids.len()});
    (issues.into(), counts, contrast_counts)
}

fn local_geometry(n: &Node) -> Value {
    json!({"id":n.id,"parent":n.parent,"local_xywh":[n.x,n.y,n.width,n.height],"fill":n.fill})
}

// Moving or deleting a child can reflow both stacks. Old parents identify
// where to look, but every position comes from the new projection.
fn affected_layout(doc: &Document, changed: &[&str], removed: &[String], inverse: &Edit) -> Value {
    let current = changed
        .iter()
        .filter_map(|id| doc.nodes().get(*id)?.parent.as_deref());
    let previous = inverse
        .put
        .iter()
        .filter(|n| changed.contains(&n.id.as_str()) || removed.contains(&n.id))
        .filter_map(|n| n.parent.as_deref());
    children(doc, changed.iter().copied().chain(current).chain(previous)).1
}

const SAMPLE: usize = 16;

// Track only the last batch, before sampling. Reading the same revision does
// not reset the streak, but an intervening commit by another writer does.
#[derive(Default)]
pub(super) struct Rework {
    revision: u64,
    streaks: BTreeMap<String, u8>,
}

impl Rework {
    fn record(&mut self, revision: u64, changed: &[&str]) {
        let consecutive = self.revision.checked_add(1) == Some(revision);
        self.streaks = changed
            .iter()
            .map(|&id| {
                let prior = if consecutive {
                    self.streaks.get(id).copied().unwrap_or(0)
                } else {
                    0
                };
                (id.to_owned(), prior.saturating_add(1))
            })
            .collect();
        self.revision = revision;
    }

    pub fn ids(&self, revision: u64) -> Vec<&str> {
        if self.revision != revision {
            return vec![];
        }
        self.streaks
            .iter()
            .filter(|(_, count)| **count >= 3)
            .map(|(id, _)| id.as_str())
            .take(SAMPLE)
            .collect()
    }
}

#[test]
fn rework_ignores_reads_but_never_spans_another_writers_revision() {
    let mut rework = Rework::default();
    for rev in [1, 2, 3, 5, 6] {
        rework.record(rev, &["title", &format!("row-{rev}")]);
        assert_eq!(
            rework.ids(rev),
            if rev == 3 { vec!["title"] } else { vec![] }
        );
        assert!(rework.ids(rev + 1).is_empty());
    }
}

// Measure the committed projection, not the requested geometry. A replacement
// batch may include identical containers, which are not new edits.
pub(super) fn receipt(
    e: &Editor,
    label: &str,
    edit: &Edit,
    inverse: &Edit,
    rework: &mut Rework,
) -> Value {
    let updated = inverse.put.iter().filter_map(|old| {
        let current = e.doc.nodes().get(&old.id)?;
        (current != old).then_some(&old.id)
    });
    let mut changed_ids: Vec<_> = updated.chain(&inverse.remove).map(String::as_str).collect();
    rework.record(e.doc.revision(), &changed_ids);
    let count = changed_ids.len();
    changed_ids.truncate(SAMPLE);
    let layout: Vec<_> = changed_ids
        .iter()
        .filter_map(|id| {
            let mut item = local_geometry(e.doc.resolved(id)?);
            let source = e.doc.nodes().get(*id)?;
            if let Some(color) = &source.styles.color_from {
                item["inherited"]["fill"] = json!(color);
            }
            if let Some(text) = &source.styles.text_from {
                item["inherited"]["text_style"] = json!(text);
            }
            if let Content::Instance { component, .. } = &source.content {
                item["inherited"]["component"] = json!(component);
            }
            if let Some(metrics) = e.scene.text_metrics(id) {
                item["lines"] = json!(metrics.lines);
                item["overflow"] = json!(metrics.overflow);
                item["clipped_by"] = json!(metrics.clipped_by);
            }
            if let Some(metrics) = image_metrics(&e.scene, id) {
                item["image_metrics"] = metrics;
            }
            Some(item)
        })
        .collect();
    let removed = &edit.remove[..edit.remove.len().min(SAMPLE)];
    json!({"committed":e.doc.revision(),"label":label,"created_count":inverse.remove.len(),
        "changed_ids":changed_ids,"changed_count":count,"layout":layout,
        "child_layout":affected_layout(&e.doc,&changed_ids,removed,inverse),
        "removed_ids":removed,"removed_count":edit.remove.len()})
}

pub(super) fn geometry(doc: &Document, focus: &Focus<'_>) -> Vec<Value> {
    let ids = focus
        .ids
        .iter()
        .copied()
        .chain(focus.descendants.iter().map(|n| n.id.as_str()));
    let mut entries: Vec<_> = ids
        .clone()
        .take(144)
        .filter_map(|id| doc.resolved(id))
        .map(local_geometry)
        .collect();
    let priority: HashSet<_> = ids.collect();
    for n in doc.rendered(None) {
        if entries.len() == 144 || (priority.is_empty() && entries.len() >= 80) {
            break;
        }
        if priority.contains(n.id.as_str()) {
            continue;
        }
        let instance =
            n.id.split_once('/')
                .is_some_and(|(owner, _)| priority.contains(owner));
        if instance || (entries.len() < 80 && doc.nodes().get(&n.id) != Some(n)) {
            entries.push(local_geometry(n));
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
    history.remember(latest.clone()).unwrap();
    assert_eq!(history.previous(&Value::Null), [&latest]);
    assert!(history.previous(&latest).is_empty());
}

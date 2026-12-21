use super::*;
use crate::editing::{copy_nodes, fresh};
use std::collections::BTreeSet;

fn size(count: usize) -> Result<()> {
    ensure!(
        count <= budget::BATCH,
        progress::BatchLimitError {
            count,
            limit: budget::BATCH
        }
    );
    ensure!(count > 0, design_core::BatchSizeError(count));
    Ok(())
}

fn delete(doc: &Document, ids: Vec<String>, recursive: bool) -> Result<Edit> {
    size(ids.len())?;
    let mut seen = BTreeSet::new();
    for (index, id) in ids.iter().enumerate() {
        ensure!(
            doc.nodes().contains_key(id) && seen.insert(id),
            design_api::InputError {
                path: format!("delete.ids[{index}]"),
                message: "Use an existing source ID once".into(),
                expected: "unique source ID".into(),
                actual: "missing, virtual or duplicate ID".into(),
                related: vec![],
            }
        );
    }
    let remove: Vec<_> = doc
        .subtrees(ids.iter().map(String::as_str))
        .take(budget::BATCH + 1)
        .map(|n| n.id.clone())
        .collect();
    size(remove.len())?;
    ensure!(
        recursive || remove.len() == ids.len(),
        design_api::InputError::invalid(
            "delete.recursive".into(),
            "include descendants or set recursive:true",
            "unlisted descendants"
        )
    );
    Ok(Edit {
        put: vec![],
        remove,
    })
}

fn duplicate(
    doc: &Document,
    source: &str,
    id: Option<String>,
    exclude: &[String],
) -> Result<(Edit, HashMap<String, String>)> {
    ensure!(
        doc.nodes().contains_key(source),
        design_api::InputError::invalid(
            "duplicate.source".into(),
            "existing source ID",
            "missing or virtual ID"
        )
    );
    let id = id.unwrap_or_else(fresh);
    ensure!(
        !doc.nodes().contains_key(&id),
        design_api::InputError::invalid("duplicate.id".into(), "new ID", "existing ID")
    );
    ensure!(exclude.len() <= budget::BATCH, "too many excluded roots");
    let mut ids: BTreeSet<_> = doc.subtrees([source]).map(|n| n.id.as_str()).collect();
    for (i, s) in exclude.iter().enumerate() {
        ensure!(
            s != source && ids.contains(s.as_str()),
            design_api::InputError::invalid(
                format!("duplicate.exclude_subtrees[{i}]"),
                "descendant of source",
                "not a descendant"
            )
        );
    }
    for n in doc.subtrees(exclude.iter().map(String::as_str)) {
        ids.remove(n.id.as_str());
    }
    size(ids.len())?;
    let mut map = copy_ids(doc, ids, &id, &[]);
    map.insert(source.to_owned(), id);
    Ok((copy_nodes(doc, &map), map))
}

// Short IDs keep follow-up patches small. Ordering by source ID preserves equal-z ties.
fn copy_ids(
    doc: &Document,
    ids: BTreeSet<&str>,
    root: &str,
    new: &[Node],
) -> HashMap<String, String> {
    let prefix = if root.len() <= 32 {
        root.to_owned()
    } else {
        fresh()
    };
    let reserved: BTreeSet<_> = new.iter().map(|n| &n.id).collect();
    let available = (1..)
        .map(|i| format!("{prefix}.{i:05}"))
        .filter(|id| !doc.nodes().contains_key(id) && !reserved.contains(id));
    ids.into_iter().map(str::to_owned).zip(available).collect()
}

fn check_roots(doc: &Document, roots: &[String]) -> Result<()> {
    let mut sources = BTreeSet::new();
    for (i, id) in roots.iter().enumerate() {
        ensure!(
            sources.insert(id) && doc.nodes().get(id).is_some_and(|n| n.parent.is_some()),
            design_api::InputError::invalid(
                format!("create.reuse.roots[{i}]"),
                "distinct non-artboard source ID",
                "invalid root"
            )
        );
    }
    Ok(())
}

fn reuse(doc: &Document, edit: &mut Edit, spec: design_api::Reuse) -> Result<Value> {
    let design_api::Reuse {
        parent,
        roots,
        overrides,
    } = spec;
    size(roots.len())?;
    ensure!(
        edit.put
            .iter()
            .any(|n| n.id == parent && design_core::is_container(n)),
        design_api::InputError::invalid(
            "create.reuse.parent".into(),
            "new artboard, frame, group or component ID",
            "not a new container"
        )
    );
    check_roots(doc, &roots)?;
    let ids: BTreeSet<_> = doc
        .subtrees(roots.iter().map(String::as_str))
        .take(budget::BATCH + 1)
        .map(|n| n.id.as_str())
        .collect();
    size(edit.put.len() + ids.len())?;
    let map = copy_ids(doc, ids, &parent, &edit.put);
    let mut copied = copy_nodes(doc, &map);
    let mut by_id: HashMap<_, _> = copied.put.iter_mut().map(|n| (n.id.clone(), n)).collect();
    for (i, id) in roots.iter().enumerate() {
        let source = &doc.nodes()[id];
        ensure!(
            !map.contains_key(source.parent.as_ref().unwrap()),
            design_api::InputError::invalid(
                format!("create.reuse.roots[{i}]"),
                "non-overlapping subtree",
                "nested root"
            )
        );
        let node = by_id.remove(&map[id]).context("missing copied root")?;
        node.parent = Some(parent.clone());
        (node.x, node.y, node.z) = (source.x, source.y, source.z);
    }
    customize(&mut copied, &map, &overrides, "create.reuse")?;
    let receipt = json!({"id_map":map,"reuse":{"parent":parent,"copied_count":map.len(),"new_count":edit.put.len()}});
    edit.put.extend(copied.put);
    Ok(receipt)
}

fn customize(
    edit: &mut Edit,
    map: &HashMap<String, String>,
    overrides: &[design_core::Override],
    prefix: &str,
) -> Result<usize> {
    if overrides.is_empty() {
        return Ok(0);
    }
    ensure!(overrides.len() <= map.len(), "too many {prefix}.overrides");
    let mut changed = 0;
    let mut targets: HashMap<_, _> = edit.put.iter_mut().map(|n| (n.id.clone(), n)).collect();
    for (index, value) in overrides.iter().enumerate() {
        let error = |message: &str| design_api::InputError {
            path: format!("{prefix}.overrides[{index}]"),
            message: message.into(),
            expected: "one retained source ID with text or fill".into(),
            actual: "invalid override".into(),
            related: vec![],
        };
        let node = map
            .get(&value.target)
            .and_then(|id| targets.remove(id))
            .ok_or_else(|| error("Use a retained source ID once"))?;
        ensure!(
            value.text.is_some() || value.fill.is_some(),
            error("Supply text or fill")
        );
        ensure!(
            !matches!(node.content, Content::Instance { .. }),
            error("Use update with instance overrides")
        );
        let different_text = matches!(&node.content, Content::Text { text, .. } if value.text.as_ref().is_some_and(|v| v != text));
        let different_fill = value
            .fill
            .as_ref()
            .is_some_and(|v| v != &node.fill || node.styles.color_from.is_some());
        node.apply_override(value)
            .map_err(|_| error("Text requires a text node"))?;
        changed += usize::from(different_text || different_fill);
    }
    Ok(changed)
}

fn create(
    doc: &Document,
    nodes: Vec<design_api::NewNode>,
    shared: Option<design_api::Reuse>,
    label: Option<String>,
) -> Result<(Option<String>, Edit, Value)> {
    size(nodes.len())?;
    let mut edit = design_api::create(doc, nodes, |icon, size| {
        graphics::icon_path(icon.source(), size)
    })?;
    let extra = match shared {
        Some(spec) => reuse(doc, &mut edit, spec)?,
        None => json!({}),
    };
    Ok((label, edit, extra))
}

// Count unique removed roots whose parent is retained, not redundant exclusions.
fn excluded_roots(doc: &Document, exclude: &[String], map: &HashMap<String, String>) -> usize {
    exclude
        .iter()
        .filter(|id| {
            doc.nodes()[*id]
                .parent
                .as_ref()
                .is_some_and(|p| map.contains_key(p))
        })
        .collect::<BTreeSet<_>>()
        .len()
}

fn unchanged_board() -> design_api::InputError {
    design_api::InputError {
        path: "duplicate.exact_copy".into(),
        message: "No page content would change. For a distinct page use create with reuse.roots and new content, or edit the existing destination. Set exact_copy:true only for an intentional identical copy".into(),
        expected: "new content or intentional copy".into(), actual: "unchanged artboard".into(),
        related: vec![],
    }
}

fn prepare(doc: &Document, tool: Tool) -> Result<(Option<String>, Edit, Value)> {
    let mut extra = json!({});
    let (label, edit) = match tool {
        Tool::Create {
            label,
            nodes,
            reuse,
        } => return create(doc, nodes, reuse, label),
        Tool::Update { label, updates } => {
            size(updates.len())?;
            (label, design_api::update(doc, updates)?)
        }
        Tool::Delete {
            label,
            ids,
            recursive,
        } => (label, delete(doc, ids, recursive)?),
        Tool::Duplicate {
            label,
            source,
            id,
            name,
            parent,
            position,
            exclude_subtrees,
            overrides,
            exact_copy,
        } => {
            let (mut edit, map) = duplicate(doc, &source, id, &exclude_subtrees)?;
            let changed = customize(&mut edit, &map, &overrides, "duplicate")?;
            let target = &map[&source];
            place(&mut edit, target, name, parent, position)?;
            let unchanged = exclude_subtrees.is_empty() && changed == 0;
            if unchanged && !exact_copy && matches!(doc.nodes()[&source].content, Content::Artboard)
            {
                return Err(unchanged_board().into());
            }
            let excluded = excluded_roots(doc, &exclude_subtrees, &map);
            extra = json!({"id_map":map,"copy":{"source":source,"target":target,"unchanged_content":unchanged,"modified_count":changed,"excluded_roots":excluded}});
            let label = label.unwrap_or_else(|| format!("复制了 {} 个对象", map.len()));
            (Some(label), edit)
        }
        _ => anyhow::bail!("not an editing operation"),
    };
    Ok((label, edit, extra))
}

impl Run {
    pub(super) fn perform(
        &mut self,
        e: &mut Editor,
        store: &mut Store,
        step: Step,
        task: &str,
    ) -> Result<Feedback> {
        let tool = match step {
            Step::Start => return Ok(Feedback::Data(Value::Null)),
            Step::Recover(limit) => return Ok(Feedback::Recovery(limit)),
            Step::Retry(problem) => return Err(problem.into()),
            Step::Reviewed(ticket, verdict) => {
                return self
                    .receive_review(e, store, ticket, verdict)
                    .map(Feedback::Data);
            }
            Step::Execute(tool) => tool,
        };
        ensure!(
            self.base == e.doc.revision(),
            "stale operation: inspect the current revision"
        );
        self.dispatch(e, store, task, tool)
    }
    fn dispatch(
        &mut self,
        e: &mut Editor,
        store: &mut Store,
        task: &str,
        tool: Tool,
    ) -> Result<Feedback> {
        let data = match tool {
            Tool::GetCanvas {} => resources::canvas(&e.doc, &self.selected, &self.references),
            Tool::GetTree(q) => query::tree(e, q)?,
            Tool::SearchNodes(q) => query::search(e, q)?,
            Tool::GetResources {
                kind,
                limit,
                cursor,
            } => resources::list(&e.doc, &self.references, kind, limit, cursor)?,
            Tool::SearchIcons {
                query,
                limit,
                source,
            } => resources::icons(query, limit, source, &self.iconify)?,
            Tool::Inspect { ids, include } => {
                let (data, names) = inspect::inspect(e, &ids, &include)?;
                store.message(&self.conversation.id, "inspect", &names)?;
                data
            }
            Tool::Guidance { domain, topic } => guidance(domain, topic)?,
            Tool::Review { ids, domain, focus } => {
                return self.review(e, store, ids, domain, focus);
            }
            Tool::Preview {
                id,
                artboard,
                region,
                max_size,
            } => return preview::render(&e.scene, id, artboard, region, max_size),
            write => self.write(e, store, task, write)?,
        };
        Ok(Feedback::Data(data))
    }

    fn write(
        &mut self,
        e: &mut Editor,
        store: &mut Store,
        task: &str,
        tool: Tool,
    ) -> Result<Value> {
        let (label, edit, extra) = prepare(&e.doc, tool)?;
        let mut result = self.apply_changes(e, store, task, label, edit)?;
        if let (Some(fields), Value::Object(extra)) = (result.as_object_mut(), extra) {
            fields.extend(extra);
        }
        Ok(result)
    }
}

fn guidance(domain: design_api::Domain, topic: Option<String>) -> Result<Value> {
    use design_api::Domain::*;
    let knowledge = match domain {
        Web => include_str!("../../../../skills/web.md"),
        Mobile => include_str!("../../../../skills/mobile.md"),
        Poster => include_str!("../../../../skills/poster.md"),
        Logo => include_str!("../../../../skills/logo.md"),
    };
    let needle = topic.as_deref().unwrap_or_default().trim().to_lowercase();
    let lines: Vec<_> = knowledge
        .lines()
        .filter(|s| s.to_lowercase().contains(&needle))
        .collect();
    Ok(
        json!({"domain":domain,"topic":topic,"guidance":if lines.is_empty(){knowledge.to_string()}else{lines.join("\n")}}),
    )
}

fn place(
    edit: &mut Edit,
    id: &str,
    name: Option<String>,
    parent: Option<String>,
    position: Option<design_api::Position>,
) -> Result<()> {
    let root = edit
        .put
        .iter_mut()
        .find(|n| n.id == id)
        .context("missing copied root")?;
    if let Some(name) = name {
        root.name = name;
    }
    if let Some(parent) = parent {
        ensure!(
            !matches!(root.content, Content::Artboard),
            design_api::InputError::invalid(
                "duplicate.parent".into(),
                "omit parent for artboards",
                "parent supplied"
            )
        );
        root.parent = Some(parent);
    }
    if let Some(p) = position {
        root.x = p.x;
        root.y = p.y;
    }
    Ok(())
}

impl Step {
    pub(super) fn remember_result(&self) -> bool {
        matches!(
            self,
            Step::Execute(
                Tool::GetTree(_)
                    | Tool::SearchNodes(_)
                    | Tool::Inspect { .. }
                    | Tool::GetResources { .. }
                    | Tool::GetCanvas {}
                    | Tool::SearchIcons { .. }
            ) | Step::Reviewed(..)
        )
    }
}

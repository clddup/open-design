use super::*;
use storage::HistoryLinks;

#[derive(Clone, Copy)]
pub(super) enum Track<'a> {
    Edit(&'a str),
    Navigate(HistoryLinks),
}

impl Track<'_> {
    fn links(
        self,
        store: &Store,
        design: &str,
        base: u64,
        current: HistoryLinks,
        merged: Option<&Edit>,
    ) -> Result<HistoryLinks> {
        if let Self::Navigate(links) = self {
            return Ok(links);
        }
        let undo = match merged {
            None => Some(base),
            Some(change) if empty(change) => {
                let start = current.undo.context("缺少任务起始版本")?;
                store.history_links(design, start)?.undo
            }
            Some(_) => current.undo,
        };
        Ok(HistoryLinks { undo, redo: None })
    }
}

fn difference(current: &Document, past: &Document) -> Edit {
    Edit {
        remove: current
            .nodes()
            .keys()
            .filter(|k| !past.nodes().contains_key(*k))
            .cloned()
            .collect(),
        put: past
            .nodes()
            .values()
            .filter(|n| current.nodes().get(&n.id) != Some(n))
            .cloned()
            .collect(),
    }
}

impl Host {
    pub(super) fn restore(&mut self, rev: u64) -> Result<()> {
        let past = self.store.load(&self.current.design, rev)?;
        let current = &self.editor().doc;
        let edit = difference(current, &past);
        let base = current.revision();
        let preview = self.preview.take();
        let result = self.edit(base, edit, "恢复历史版本");
        if result.is_err() {
            self.preview = preview;
        }
        result
    }

    pub(super) fn history(&mut self, undo: bool) -> Result<()> {
        ensure!(self.preview.is_none(), "历史预览为只读");
        let e = self
            .editors
            .get_mut(&self.current.design)
            .context("作品不可用")?;
        let (target, cached, label) = if undo {
            (e.links.undo, e.undo.last(), "撤销")
        } else {
            (e.links.redo, e.redo.last(), "重做")
        };
        let target = target.context("没有编辑记录")?;
        let design = &self.current.design;
        let past = self.store.history_links(design, target)?;
        let base = e.doc.revision();
        let links = if undo {
            HistoryLinks {
                undo: past.undo,
                redo: Some(base),
            }
        } else {
            HistoryLinks {
                undo: Some(base),
                redo: past.redo,
            }
        };
        let change = match cached {
            Some(edit) => Arc::clone(edit),
            None => Arc::new(difference(&e.doc, &self.store.load(design, target)?)),
        };
        let inverse = e.submit(
            &mut self.store,
            &self.current,
            base,
            &change,
            (label, Track::Navigate(links)),
            None,
        )?;
        e.last_task = None;
        if undo {
            e.undo.pop();
            e.redo.push(inverse);
        } else {
            e.redo.pop();
            e.undo.push(inverse);
        }
        Ok(())
    }
}

// Each adjacent edit contributes the oldest value for every affected ID.
fn merge(doc: &Document, previous: &Edit, inverse: &Edit) -> Edit {
    let mut state = std::collections::BTreeMap::new();
    for edit in [inverse, previous] {
        for node in &edit.put {
            state.insert(&node.id, Some(node));
        }
        for id in &edit.remove {
            state.insert(id, None);
        }
    }
    let mut result = Edit::default();
    for (id, node) in state {
        if node == doc.nodes().get(id) {
            continue;
        }
        if let Some(n) = node {
            result.put.push(n.clone());
        } else {
            result.remove.push(id.clone());
        }
    }
    result
}

fn empty(edit: &Edit) -> bool {
    edit.put.is_empty() && edit.remove.is_empty()
}

impl Editor {
    pub(super) fn submit(
        &mut self,
        store: &mut Store,
        session: &Conversation,
        base: u64,
        edit: &Edit,
        (label, action): (&str, Track<'_>),
        selection: Option<&[String]>,
    ) -> Result<Arc<Edit>> {
        let cached = self.movement.take().filter(|_| self.doc.has_preview(edit));
        let (task, previous) = match action {
            Track::Edit(task) if self.last_task.as_deref() == Some(task) => {
                (task.to_owned(), self.undo.last())
            }
            Track::Edit(task) => (task.to_owned(), None),
            Track::Navigate(_) => (Uuid::new_v4().to_string(), None),
        };
        let (inverse, (scene, links, merged)) =
            self.doc
                .commit_recorded(base, edit, selection, |doc, inverse| {
                    let merged = previous.map(|prev| merge(doc, prev, inverse));
                    let links =
                        action.links(store, &session.design, base, self.links, merged.as_ref())?;
                    let scene = match cached {
                        Some(scene) => scene,
                        None => Arc::new(self.scene.updated(doc, |id| store.asset(id))?),
                    };
                    store.append(session, doc, edit, label, &task, links)?;
                    Ok((scene, links, merged))
                })?;
        self.recent_ids = Self::changed_ids(edit);
        self.scene = scene;
        self.links = links;
        let inverse = Arc::new(inverse);
        if let Track::Edit(_) = action {
            self.record(task, &inverse, merged);
        }
        Ok(inverse)
    }

    fn record(&mut self, task: String, inverse: &Arc<Edit>, merged: Option<Edit>) {
        self.redo.clear();
        let change = match merged {
            Some(change) => {
                self.undo.pop();
                Arc::new(change)
            }
            None => Arc::clone(inverse),
        };
        if empty(&change) {
            self.last_task = None;
        } else {
            self.last_task = Some(task);
            self.undo.push(change);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edit(host: &mut Host, task: &str, color: &str) -> Result<()> {
        let edit = serde_json::from_value(serde_json::json!({"put":[{
            "id":"card","name":"A","x":0,"y":0,"width":40,"height":40,"z":0,
            "fill":color,"content":{"kind":"artboard"}
        }]}))?;
        let editor = host.editors.get_mut(&host.current.design).unwrap();
        editor.submit(
            &mut host.store,
            &host.current,
            editor.doc.revision(),
            &edit,
            ("配色", Track::Edit(task)),
            None,
        )?;
        Ok(())
    }

    #[test]
    fn interleaved_user_edit_splits_task_and_cancelled_changes_skip_a_step() -> Result<()> {
        let root = tempfile::tempdir()?;
        let open = || Host::open(root.path());
        let mut host = open()?;
        edit(&mut host, "agent", "#111111")?;
        edit(&mut host, "agent", "#222222")?;
        edit(&mut host, "user", "#333333")?;
        edit(&mut host, "agent", "#444444")?;
        edit(&mut host, "agent", "#555555")?;
        edit(&mut host, "another", "#666666")?;
        edit(&mut host, "another", "#555555")?;
        drop(host);
        let mut host = open()?;
        for color in ["#333333", "#222222"] {
            host.handle(Command::Undo)?;
            assert_eq!(host.editor().doc.nodes()["card"].fill, color);
        }
        host.handle(Command::Undo)?;
        assert!(host.editor().scene.empty());
        drop(host);
        let mut host = open()?;
        for color in ["#222222", "#333333", "#555555"] {
            host.handle(Command::Redo)?;
            assert_eq!(host.editor().doc.nodes()["card"].fill, color);
        }
        assert!(!host.snapshot()?.can_redo);
        Ok(())
    }
}

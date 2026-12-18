//! Read-only computed geometry. Unchanged boards share their previous projection, and a
//! free-positioned object without bindings is always read straight from the source document.
use super::*;
use crate::layout::{Box2, arrange};
use anyhow::Context;
use std::{borrow::Cow, sync::Arc};

#[derive(Default, Debug)]
pub(super) struct Projection {
    boards: BTreeMap<String, Arc<Board>>,
}

#[derive(Default, Debug)]
struct Board {
    // None = source node, Some = computed geometry, resolved property or virtual instance child.
    values: BTreeMap<String, Option<Box<Node>>>,
    dependencies: BTreeSet<String>,
    predecessor: std::sync::Weak<Board>,
    changes: BTreeSet<String>,
    bytes: usize,
}

type Children<'a> = BTreeMap<&'a str, Vec<&'a Node>>;

fn child_index(nodes: &BTreeMap<String, Node>) -> Children<'_> {
    let mut children = Children::new();
    for node in nodes.values() {
        if let Some(id) = node.parent.as_deref() {
            children.entry(id).or_default().push(node);
        }
    }
    for list in children.values_mut() {
        list.sort_by_key(|n| n.z);
    }
    children
}

impl Board {
    // Raw nodes have no computed value, so direct replacements cannot be detected by
    // comparing projections alone. A large change does not need a fine-grained change set.
    fn track(&mut self, old: &Arc<Self>, writes: &BTreeSet<&str>) {
        for id in self.values.keys().chain(old.values.keys()) {
            if writes.contains(id.as_str()) || self.values.get(id) != old.values.get(id) {
                self.changes.insert(id.clone());
                if self.changes.len() > 256 {
                    self.changes.clear();
                    return;
                }
            }
        }
        self.predecessor = Arc::downgrade(old);
    }
}

impl Projection {
    pub fn build(nodes: &BTreeMap<String, Node>, previous: Option<(&Self, &Edit)>) -> Result<Self> {
        let mut out = Self::default();
        let children = child_index(nodes);
        let mut count = 0;
        let mut bytes = 0;
        let touched = previous.map(|(_, e)| touched_ids(e)).unwrap_or_default();
        let writes = previous
            .map(|(_, e)| e.put.iter().map(|n| n.id.as_str()).collect())
            .unwrap_or_default();
        for root in nodes.values().filter(|n| n.parent.is_none()) {
            let prior = previous.and_then(|(p, _)| p.boards.get(&root.id));
            let board = if let Some(cached) = prior.filter(|b| b.dependencies.is_disjoint(&touched))
            {
                Arc::clone(cached)
            } else {
                let mut builder = Builder {
                    nodes,
                    children: &children,
                    board: Board::default(),
                    definitions: vec![],
                };
                let size = Box2::of(root).constrain(root);
                builder.visit(root, size, None, None, 0)?;
                if let Some(old) = prior {
                    builder.board.track(old, &writes);
                }
                Arc::new(builder.board)
            };
            count += board.values.len();
            bytes += board.bytes;
            ensure!(
                count <= 100_000 && bytes <= 128 * 1024 * 1024,
                "resolved scene exceeds budget"
            );
            out.boards.insert(root.id.clone(), board);
        }
        Ok(out)
    }

    // Check secondary effects after direct edits have passed allowed_ids: changing a master,
    // growing a stack, or rebinding a token must not alter anything outside a locked selection.
    pub fn check_scope(&self, old: &Self, scope: &BTreeSet<String>) -> Result<()> {
        for (id, board) in &self.boards {
            let Some(prior) = old.boards.get(id) else {
                continue;
            };
            if Arc::ptr_eq(board, prior) {
                continue;
            }
            for key in board.values.keys().chain(prior.values.keys()) {
                let owner = key.split('/').next().unwrap_or(key);
                if !scope.contains(owner) {
                    ensure!(
                        board.values.get(key) == prior.values.get(key),
                        "dependent change outside selection: {owner}"
                    );
                }
            }
        }
        Ok(())
    }
}

fn touched_ids(edit: &Edit) -> BTreeSet<String> {
    let mut ids: BTreeSet<_> = edit.remove.iter().cloned().collect();
    for n in &edit.put {
        ids.insert(n.id.clone());
        if let Some(p) = &n.parent {
            ids.insert(p.clone());
        }
    }
    ids
}

struct Builder<'a> {
    nodes: &'a BTreeMap<String, Node>,
    children: &'a Children<'a>,
    board: Board,
    definitions: Vec<&'a str>,
}

struct Instance<'a> {
    prefix: String,
    overrides: &'a [Override],
    matched: BTreeSet<&'a str>,
}

impl<'a> Builder<'a> {
    fn visit(
        &mut self,
        source: &'a Node,
        b: Box2,
        parent: Option<&str>,
        instance: Option<&mut Instance<'a>>,
        depth: usize,
    ) -> Result<()> {
        ensure!(depth < 32, "component expansion too deep");
        ensure!(
            self.board.values.len() < 100_000,
            "component expansion exceeds node budget"
        );
        self.board.dependencies.insert(source.id.clone());
        let mut node = Cow::Borrowed(source);
        if b != Box2::of(source) {
            b.write(node.to_mut());
        }
        if let Some(inst) = instance.as_deref() {
            let n = node.to_mut();
            n.id = format!("{}/{}", inst.prefix, source.id);
            n.parent = parent.map(str::to_owned);
        }
        if matches!(source.content, Content::Instance { .. }) {
            return self.expand(source, node, instance, depth);
        }
        let mut instance = instance;
        if let Some(inst) = instance.as_deref_mut() {
            self.apply(&mut node, &source.id, inst)?;
        }
        self.emit(node, source, instance, depth)
    }

    fn expand(
        &mut self,
        source: &'a Node,
        mut node: Cow<'a, Node>,
        instance: Option<&mut Instance<'a>>,
        depth: usize,
    ) -> Result<()> {
        let Content::Instance {
            component,
            overrides,
        } = &source.content
        else {
            unreachable!()
        };
        let master = self
            .nodes
            .get(component)
            .filter(|n| matches!(n.content, Content::Component))
            .with_context(|| format!("{}: missing component {component}", source.id))?;
        ensure!(
            !self.definitions.contains(&master.id.as_str()),
            "cyclic component {component}"
        );
        self.definitions.push(&master.id);
        self.board.dependencies.insert(master.id.clone());
        node.to_mut().inherit(master);
        let mut bound = Instance {
            prefix: node.id.clone(),
            overrides,
            matched: BTreeSet::new(),
        };
        self.apply(&mut node, &master.id, &mut bound)?;
        if let Some(inst) = instance {
            self.apply(&mut node, &source.id, inst)?;
        }
        self.emit(node, master, Some(&mut bound), depth)?;
        ensure!(
            bound.matched.len() == overrides.len(),
            "{}: override outside component",
            source.id
        );
        self.definitions.pop();
        Ok(())
    }
    fn apply(
        &self,
        node: &mut Cow<'a, Node>,
        target: &'a str,
        instance: &mut Instance<'a>,
    ) -> Result<()> {
        if let Some(value) = instance.overrides.iter().find(|v| v.target == target) {
            node.to_mut().apply_override(value)?;
            instance.matched.insert(target);
        }
        Ok(())
    }

    fn emit(
        &mut self,
        mut node: Cow<'a, Node>,
        source: &'a Node,
        mut instance: Option<&mut Instance<'a>>,
        depth: usize,
    ) -> Result<()> {
        if !node.styles.is_empty() {
            node.to_mut()
                .resolve_styles(self.nodes, &mut self.board.dependencies)?;
        }
        let children = self
            .children
            .get(source.id.as_str())
            .map_or(&[][..], Vec::as_slice);
        let positions = arrange(&node, children);
        let id = node.id.clone();
        let value = match node {
            Cow::Borrowed(_) => None,
            Cow::Owned(computed) => {
                ensure!(
                    computed.x.abs() <= 1e6 && computed.y.abs() <= 1e6,
                    "computed position exceeds budget"
                );
                self.board.bytes += computed.memory_cost();
                ensure!(
                    self.board.bytes <= 128 * 1024 * 1024,
                    "component expansion exceeds memory budget"
                );
                Some(Box::new(computed))
            }
        };
        self.board.values.insert(id.clone(), value);
        for (child, position) in children.iter().zip(positions) {
            self.visit(
                child,
                position,
                Some(&id),
                instance.as_deref_mut(),
                depth + 1,
            )?;
        }
        Ok(())
    }
}

impl Node {
    fn memory_cost(&self) -> usize {
        let content = match &self.content {
            Content::Path { d, combine } => {
                d.len() + combine.iter().map(|p| p.d.len() + 64).sum::<usize>()
            }
            Content::Text {
                text, typography, ..
            } => text.len() + typography.spans.len() * 96,
            Content::Instance { overrides, .. } => overrides
                .iter()
                .map(|o| o.text.as_ref().map_or(0, String::len) + 256)
                .sum(),
            _ => 0,
        };
        content
            + std::mem::size_of::<Self>()
            + self.id.len()
            + self.name.len()
            + self.appearance.mask.as_ref().map_or(0, String::len)
    }
}

/// Opaque cache identity. A weak key cannot retain old design content or match an
/// unrelated document with the same ID and revision.
pub struct BoardKey(std::sync::Weak<Board>);

impl PartialEq for BoardKey {
    fn eq(&self, other: &Self) -> bool {
        self.0.ptr_eq(&other.0)
    }
}

impl Document {
    /// Live source roots first, then descendants breadth-first in sibling paint order.
    /// Do not traverse references to component masters or virtual instance children.
    pub fn subtrees<'a, 'b>(
        &'a self,
        ids: impl IntoIterator<Item = &'b str>,
    ) -> impl Iterator<Item = &'a Node> {
        let mut roots = BTreeSet::new();
        let mut queue: std::collections::VecDeque<_> = ids
            .into_iter()
            .filter_map(|id| self.nodes.get(id))
            .filter(|node| roots.insert(node.id.as_str()))
            .collect();
        let mut children = if queue.iter().any(|node| is_container(node)) {
            child_index(&self.nodes)
        } else {
            Children::new()
        };
        std::iter::from_fn(move || {
            let node = queue.pop_front()?;
            if let Some(items) = children.remove(node.id.as_str()) {
                queue.extend(items.into_iter().filter(|n| !roots.contains(n.id.as_str())));
            }
            Some(node)
        })
    }

    /// Returning None means the caller must rebuild; a revision number alone cannot prove lineage.
    pub fn board_changes(&self, id: &str, from: &BoardKey) -> Option<&BTreeSet<String>> {
        let board = self.projection.boards.get(id)?;
        board.predecessor.ptr_eq(&from.0).then_some(&board.changes)
    }

    pub fn boards(&self) -> impl Iterator<Item = (&Node, BoardKey)> {
        self.projection.boards.iter().map(|(id, board)| {
            let root = board.values[id]
                .as_deref()
                .unwrap_or_else(|| &self.nodes[id]);
            (root, BoardKey(Arc::downgrade(board)))
        })
    }

    /// IDs containing '/' denote read-only descendants. Edits address their instance root.
    pub fn rendered<'a>(&'a self, board: Option<&'a str>) -> impl Iterator<Item = &'a Node> {
        use std::ops::Bound::{Included, Unbounded};
        let bound = board.map_or(Unbounded, Included);
        self.projection
            .boards
            .range::<str, _>((bound, bound))
            .flat_map(|(_, v)| v.values.iter())
            .map(|(id, n)| n.as_deref().unwrap_or_else(|| &self.nodes[id]))
    }

    pub fn resolved(&self, id: &str) -> Option<&Node> {
        let mut root = self.nodes.get(id.split('/').next()?)?;
        while let Some(parent) = &root.parent {
            root = self.nodes.get(parent)?;
        }
        let computed = self.projection.boards.get(&root.id)?.values.get(id)?;
        computed.as_deref().or_else(|| self.nodes.get(id))
    }
}

pub(super) fn allowed_ids(
    doc: &Document,
    selected: &[String],
    edit: &Edit,
) -> Result<BTreeSet<String>> {
    let allowed: BTreeSet<_> = doc
        .subtrees(selected.iter().map(String::as_str))
        .map(|n| n.id.clone())
        .collect();
    ensure!(
        edit.remove.iter().all(|id| allowed.contains(id)),
        "delete outside selection"
    );
    let mut new_parents = allowed.clone();
    for n in &edit.put {
        if let Some(old) = doc.nodes().get(&n.id) {
            ensure!(allowed.contains(&n.id), "edit outside selection");
            if old.parent == n.parent {
                continue;
            }
        }
        new_parents.insert(n.id.clone());
    }
    for n in &edit.put {
        if doc
            .nodes()
            .get(&n.id)
            .is_some_and(|old| old.parent == n.parent)
        {
            continue;
        }
        ensure!(
            n.parent.as_ref().is_some_and(|p| new_parents.contains(p)),
            "outside selected container"
        );
    }
    Ok(new_parents)
}

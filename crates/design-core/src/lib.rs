//! The document owns geometry and paint order. No UI or renderer handles live here.
mod appearance;
mod components;
mod layout;
mod projection;
pub use components::*;
pub use layout::*;
pub use projection::BoardKey;
mod typography;
use anyhow::{Result, ensure};
pub use appearance::*;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
pub use typography::*;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, tag = "kind", rename_all = "snake_case")]
pub enum Content {
    Artboard,
    Frame,
    /// A reusable container. Children form the definition.
    Component,
    /// A live reference. Set width and height for its own layout; use overrides for content.
    Instance {
        component: String,
        #[serde(default)]
        overrides: Vec<Override>,
    },
    /// A logical container with no background.
    Group,
    Rectangle,
    Ellipse,
    Image {
        asset: String,
        #[serde(default)]
        fit: Fit,
    },
    Text {
        text: String,
        size: f32,
        #[serde(default)]
        bold: bool,
        #[serde(default)]
        typography: Typography,
    },
    /// SVG path data in local coordinates, not a full SVG document.
    Path {
        d: String,
        /// Apply Boolean operations to d in the given order.
        #[serde(default)]
        combine: Vec<PathOperand>,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PathOperand {
    pub op: BooleanOp,
    pub d: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BooleanOp {
    Union,
    Subtract,
    Intersect,
    Xor,
}

fn validate_path(d: &str) -> Result<()> {
    ensure!(
        d.starts_with(['M', 'm']) && d.len() <= 65536 && !d.contains('\0'),
        "invalid path"
    );
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Node {
    /// Stable within the document. Reuse it to replace an object.
    pub id: String,
    pub name: String,
    /// Omit only on top-level artboards. Position is relative to the parent.
    #[serde(default)]
    pub parent: Option<String>,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    /// Higher values paint later among siblings.
    pub z: i32,
    /// #RRGGBB or #RRGGBBAA
    pub fill: String,
    #[serde(default)]
    pub radius: f32,
    pub content: Content,
    #[serde(default)]
    pub appearance: Appearance,
    #[serde(default, skip_serializing_if = "Layout::is_default")]
    pub layout: Layout,
    #[serde(default, skip_serializing_if = "Styles::is_empty")]
    pub styles: Styles,
}

#[derive(Clone, Default, Debug, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    pub put: Vec<Node>,
    /// Include descendants explicitly when removing containers.
    pub remove: Vec<String>,
}

#[derive(Default, Debug, Serialize)]
pub struct Document {
    revision: u64,
    nodes: BTreeMap<String, Node>,
    #[serde(skip)]
    projection: projection::Projection,
}

impl Node {
    fn validate(&self) -> Result<()> {
        ensure!(
            !self.id.is_empty()
                && self.id.len() <= 128
                && self
                    .id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c)),
            "invalid node id"
        );
        ensure!(
            !self.name.trim().is_empty() && self.name.len() <= 512,
            "{}: invalid name",
            self.id
        );
        ensure!(
            self.x.abs() <= 1e6
                && self.y.abs() <= 1e6
                && [self.width, self.height]
                    .iter()
                    .all(|v| (0.01..=65536.).contains(v))
                && (0.0..=65536.).contains(&self.radius),
            "{}: invalid bounds",
            self.id
        );
        ensure!(valid_color(&self.fill), "{}: invalid fill", self.id);
        self.appearance.validate()?;
        self.layout.validate(is_container(self))?;
        self.validate_links()?;
        ensure!(
            matches!(self.content, Content::Artboard) == self.parent.is_none(),
            "{}: only artboards may be roots",
            self.id
        );
        self.validate_content()
    }

    fn validate_content(&self) -> Result<()> {
        match &self.content {
            Content::Image { asset, .. } => ensure!(
                asset.len() == 64 && asset.bytes().all(|b| b.is_ascii_hexdigit()),
                "invalid asset id"
            ),
            Content::Text {
                text,
                size,
                typography,
                ..
            } => {
                typography.validate(text)?;
                ensure!(
                    (1.0..=2048.).contains(size) && text.len() <= 16384,
                    "{}: invalid text",
                    self.id
                )
            }
            Content::Path { d, combine } => {
                validate_path(d)?;
                ensure!(
                    combine.len() <= 32
                        && combine.iter().map(|op| op.d.len()).sum::<usize>() <= 65536,
                    "invalid path budget"
                );
                for operand in combine {
                    validate_path(&operand.d)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
}

impl Document {
    /// Snapshots can exceed the size of an individual edit batch.
    pub fn restore(revision: u64, nodes: BTreeMap<String, Node>) -> Result<Self> {
        ensure!(nodes.len() <= 100_000, "document limit");
        ensure!(revision > 0 || nodes.is_empty(), "invalid initial revision");
        for (id, node) in &nodes {
            ensure!(id == &node.id, "snapshot key differs from node id");
            node.validate()?;
            check_ancestry(node, &|id| nodes.get(id))?;
        }
        let projection = projection::Projection::build(&nodes, None)?;
        Ok(Self {
            revision,
            nodes,
            projection,
        })
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn nodes(&self) -> &BTreeMap<String, Node> {
        &self.nodes
    }

    /// Prepare the inverse without cloning unaffected objects or mutating history.
    fn inverse(&self, base: u64, edit: &Edit) -> Result<Edit> {
        ensure!(
            base == self.revision,
            "conflict: current revision {}",
            self.revision
        );
        ensure!(
            (1..=20000).contains(&(edit.put.len() + edit.remove.len())),
            "invalid batch size"
        );
        let mut overlay = BTreeMap::new();
        let mut undo = Edit::default();
        for id in &edit.remove {
            let old = self
                .nodes
                .get(id)
                .ok_or_else(|| anyhow::anyhow!("unknown object: {id}"))?;
            ensure!(overlay.insert(id, None).is_none(), "duplicate id: {id}");
            undo.put.push(old.clone());
        }
        for node in &edit.put {
            node.validate()?;
            ensure!(
                overlay.insert(&node.id, Some(node)).is_none(),
                "duplicate id: {}",
                node.id
            );
            match self.nodes.get(&node.id) {
                Some(old) => undo.put.push(old.clone()),
                None => undo.remove.push(node.id.clone()),
            }
        }
        ensure!(
            self.nodes.len() + undo.remove.len() - edit.remove.len() <= 100_000,
            "document limit"
        );
        ensure!(
            !undo.remove.is_empty() || !edit.remove.is_empty() || undo.put != edit.put,
            "no change"
        );
        self.validate_hierarchy(edit, &overlay)?;
        Ok(undo)
    }

    fn validate_hierarchy(
        &self,
        edit: &Edit,
        overlay: &BTreeMap<&String, Option<&Node>>,
    ) -> Result<()> {
        let lookup = |id: &String| {
            overlay
                .get(id)
                .copied()
                .unwrap_or_else(|| self.nodes.get(id))
        };
        for node in &edit.put {
            check_ancestry(node, &lookup)?;
        }
        let structural = !edit.remove.is_empty()
            || edit.put.iter().any(|n| {
                self.nodes.get(&n.id).is_some_and(|old| {
                    old.parent != n.parent || is_container(old) != is_container(n)
                })
            });
        if structural {
            for node in self.nodes.values().filter(|n| !overlay.contains_key(&n.id)) {
                check_ancestry(node, &lookup)?;
            }
        }
        Ok(())
    }

    pub fn apply(&mut self, base: u64, edit: &Edit) -> Result<Edit> {
        self.commit(base, edit, |_| Ok(())).map(|(undo, ())| undo)
    }

    /// The candidate is private to this call. Publish its projection only after durability succeeds.
    pub fn commit<T>(
        &mut self,
        base: u64,
        edit: &Edit,
        persist: impl FnOnce(&Self) -> Result<T>,
    ) -> Result<(Edit, T)> {
        self.commit_scoped(base, edit, None, persist)
    }

    pub fn commit_scoped<T>(
        &mut self,
        base: u64,
        edit: &Edit,
        selection: Option<&[String]>,
        persist: impl FnOnce(&Self) -> Result<T>,
    ) -> Result<(Edit, T)> {
        let inverse = self.inverse(base, edit)?;
        let scope = selection
            .map(|ids| projection::allowed_ids(self, ids, edit))
            .transpose()?;
        let next = base
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("revision overflow"))?;
        self.patch(edit);
        self.revision = next;
        let old = std::mem::take(&mut self.projection);
        let result =
            projection::Projection::build(&self.nodes, Some((&old, edit))).and_then(|next| {
                if let Some(scope) = &scope {
                    next.check_scope(&old, scope)?;
                }
                self.projection = next;
                persist(self)
            });
        match result {
            Ok(output) => Ok((inverse, output)),
            Err(error) => {
                self.projection = old;
                self.patch(&inverse);
                self.revision = base;
                Err(error)
            }
        }
    }

    fn patch(&mut self, edit: &Edit) {
        for id in &edit.remove {
            self.nodes.remove(id);
        }
        for node in &edit.put {
            self.nodes.insert(node.id.clone(), node.clone());
        }
    }

    pub fn subtree(&self, id: &str) -> BTreeSet<String> {
        let mut ids = BTreeSet::from([id.to_owned()]);
        loop {
            let before = ids.len();
            for node in self.nodes.values() {
                if node.parent.as_ref().is_some_and(|p| ids.contains(p)) {
                    ids.insert(node.id.clone());
                }
            }
            if before == ids.len() {
                return ids;
            }
        }
    }
}

fn is_container(n: &Node) -> bool {
    matches!(
        n.content,
        Content::Frame | Content::Group | Content::Artboard | Content::Component
    )
}

fn check_ancestry<'a>(node: &Node, lookup: &impl Fn(&String) -> Option<&'a Node>) -> Result<()> {
    let mut parent = node.parent.as_ref();
    for _ in 0..32 {
        let Some(id) = parent else { return Ok(()) };
        let ancestor = lookup(id)
            .filter(|n| is_container(n))
            .ok_or_else(|| anyhow::anyhow!("{}: missing or invalid parent {id}", node.id))?;
        parent = ancestor.parent.as_ref();
    }
    anyhow::bail!("{}: cyclic or too deep", node.id)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn board() -> Node {
        Node {
            id: "b".into(),
            name: "Design".into(),
            x: 0.,
            y: 0.,
            width: 320.,
            height: 400.,
            z: 0,
            fill: "#000000".into(),
            radius: 0.,
            parent: None,
            layout: Default::default(),
            styles: Default::default(),
            appearance: Default::default(),
            content: Content::Artboard,
        }
    }

    #[test]
    fn atomic_edits_and_inverse() {
        let mut doc = Document::default();
        let child = Node {
            id: "c".into(),
            parent: Some("b".into()),
            content: Content::Frame,
            ..board()
        };
        let first = Edit {
            put: vec![child.clone(), board()],
            remove: vec![],
        };
        let undo = doc.apply(0, &first).unwrap();
        assert!(doc.apply(0, &undo).is_err());
        assert!(
            doc.apply(
                1,
                &Edit {
                    put: vec![],
                    remove: vec!["b".into()]
                }
            )
            .is_err()
        );
        assert!(
            doc.apply(
                1,
                &Edit {
                    put: vec![Node {
                        parent: Some("c".into()),
                        ..child
                    }],
                    remove: vec![]
                }
            )
            .is_err()
        );
        assert_eq!(doc.nodes().len(), 2);
        let redo = doc.apply(1, &undo).unwrap();
        assert_eq!(redo, first);
        assert!(doc.nodes().is_empty());
        assert_eq!(doc.revision(), 2);
    }
}

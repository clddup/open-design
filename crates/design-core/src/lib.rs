//! The document owns geometry and paint order. No UI or renderer handles live here.
mod appearance;
mod components;
mod gradient;
pub use gradient::*;
mod layout;
mod projection;
mod ranges;
use ranges::*;
pub use ranges::{MAX_COORD, MAX_SIZE, MIN_SIZE, NodeRangeError};
mod transaction;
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
pub enum Content<T = String> {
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
        /// Optional source image region, applied before fitting the result in the node.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        crop: Option<ImageCrop>,
    },
    Text {
        text: T,
        #[schemars(range(min = MIN_FONT, max = MAX_FONT))]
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
pub struct Node<T = String> {
    /// Stable within the document. Reuse it to replace an object.
    pub id: String,
    pub name: String,
    /// ID of a container in the document or this batch. Use a frame for a card with
    /// children, not a rectangle. Omit only on artboards. Positions are parent-local.
    #[serde(default)]
    pub parent: Option<String>,
    #[schemars(range(min = -MAX_COORD, max = MAX_COORD))]
    pub x: f32,
    #[schemars(range(min = -MAX_COORD, max = MAX_COORD))]
    pub y: f32,
    #[schemars(range(min = MIN_SIZE, max = MAX_SIZE))]
    pub width: f32,
    #[schemars(range(min = MIN_SIZE, max = MAX_SIZE))]
    pub height: f32,
    /// Higher values paint later among siblings.
    pub z: i32,
    /// #RRGGBB or #RRGGBBAA
    pub fill: String,
    #[serde(default)]
    #[schemars(range(min = 0, max = MAX_SIZE))]
    pub radius: f32,
    pub content: Content<T>,
    #[serde(default)]
    pub appearance: Appearance,
    #[serde(default, skip_serializing_if = "Layout::is_default")]
    pub layout: Layout,
    #[serde(default, skip_serializing_if = "Styles::is_empty")]
    pub styles: Styles,
}

#[derive(Clone, Default, Debug, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
#[serde(bound(deserialize = "T: Deserialize<'de>"))]
pub struct Edit<T = String> {
    /// Complete nodes for new or changed IDs only.
    #[serde(default)]
    pub put: Vec<Node<T>>,
    /// Include descendants explicitly when removing containers.
    #[serde(default)]
    pub remove: Vec<String>,
}

pub const MAX_BATCH: usize = 20_000;

#[derive(Debug)]
pub struct BatchSizeError(pub usize);

impl std::fmt::Display for BatchSizeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "编辑批次包含 {} 个对象，需要 1–{MAX_BATCH} 个", self.0)
    }
}

impl std::error::Error for BatchSizeError {}

#[derive(Default, Debug, Serialize)]
pub struct Document {
    revision: u64,
    nodes: BTreeMap<String, Node>,
    #[serde(skip)]
    projection: projection::Projection,
    #[serde(skip)]
    preview: Option<(Edit, projection::Projection)>,
}

impl Node {
    fn validate(&self, index: usize) -> Result<()> {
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
        check_range(index, "x", self.x, -MAX_COORD, MAX_COORD)?;
        check_range(index, "y", self.y, -MAX_COORD, MAX_COORD)?;
        check_range(index, "width", self.width, MIN_SIZE, MAX_SIZE)?;
        check_range(index, "height", self.height, MIN_SIZE, MAX_SIZE)?;
        check_range(index, "radius", self.radius, 0., MAX_SIZE)?;
        ensure!(valid_color(&self.fill), "{}: invalid fill", self.id);
        self.appearance.validate(index)?;
        self.layout.validate(is_container(self), index)?;
        self.validate_links()?;
        ensure!(
            matches!(self.content, Content::Artboard) == self.parent.is_none(),
            "{}: only artboards may be roots",
            self.id
        );
        self.validate_content(index)
    }

    fn validate_content(&self, index: usize) -> Result<()> {
        match &self.content {
            Content::Image { asset, crop, .. } => {
                ensure!(
                    asset.len() == 64 && asset.bytes().all(|b| b.is_ascii_hexdigit()),
                    "invalid asset id"
                );
                if let Some(crop) = crop {
                    crop.validate(index)?;
                }
            }
            Content::Text {
                text,
                size,
                typography,
                ..
            } => {
                check_range(index, "content.size", *size, MIN_FONT, MAX_FONT)?;
                typography.validate(text, index)?;
                ensure!(text.len() <= 16384, "{}: invalid text", self.id)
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
        for (index, (id, node)) in nodes.iter().enumerate() {
            ensure!(id == &node.id, "snapshot key differs from node id");
            node.validate(index)?;
            check_ancestry(node, &|id| nodes.get(id))?;
        }
        let projection = projection::Projection::build(&nodes, None)?;
        Ok(Self {
            revision,
            nodes,
            projection,
            preview: None,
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
        let count = edit.put.len() + edit.remove.len();
        ensure!((1..=MAX_BATCH).contains(&count), BatchSizeError(count));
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
        for (index, node) in edit.put.iter().enumerate() {
            node.validate(index)?;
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

#[derive(Debug)]
pub struct ParentError {
    pub child: String,
    pub parent: String,
    pub missing: bool,
}

impl std::fmt::Display for ParentError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let reason = if self.missing {
            "不存在"
        } else {
            "不是容器"
        };
        write!(
            f,
            "{} 的父层 {}{}，请使用有效容器作为父层",
            self.child, self.parent, reason
        )
    }
}

impl std::error::Error for ParentError {}

fn check_ancestry<'a>(node: &Node, lookup: &impl Fn(&String) -> Option<&'a Node>) -> Result<()> {
    let mut child = node;
    for _ in 0..32 {
        let Some(id) = child.parent.as_ref() else {
            return Ok(());
        };
        let parent = lookup(id);
        child = parent
            .filter(|n| is_container(n))
            .ok_or_else(|| ParentError {
                child: child.id.clone(),
                parent: id.chars().take(128).collect(),
                missing: parent.is_none(),
            })?;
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

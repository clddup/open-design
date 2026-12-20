use super::*;
use anyhow::Context;

/// A style token is anchored by a stable source node ID, not by matching a color or font name.
/// Only that property is inherited; the source text, name and other properties stay private.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, default)]
pub struct Styles {
    /// ID of a node with an explicit fill, not another color link.
    pub color_from: Option<String>,
    /// ID of text providing font size, weight and paragraph style (not inline spans).
    pub text_from: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Override {
    /// Original source ID within the component or copied subtree.
    pub target: String,
    pub fill: Option<String>,
    pub text: Option<String>,
}

impl Node {
    pub(super) fn validate_links(&self) -> Result<()> {
        if let Content::Instance {
            component,
            overrides,
        } = &self.content
        {
            ensure!(
                component.len() <= 128 && overrides.len() <= 128,
                "invalid instance budget"
            );
            let mut targets = BTreeSet::new();
            for entry in overrides {
                ensure!(
                    entry.target.len() <= 128 && targets.insert(&entry.target),
                    "invalid or duplicate override"
                );
                ensure!(
                    entry.text.as_ref().is_none_or(|s| s.len() <= 16384)
                        && entry.fill.as_deref().is_none_or(valid_color)
                        && (entry.fill.is_some() || entry.text.is_some()),
                    "invalid override"
                );
            }
            ensure!(self.styles.is_empty(), "use overrides for instance styles");
        }
        if self.styles.text_from.is_some() {
            ensure!(
                matches!(self.content, Content::Text { .. }),
                "text style requires text"
            );
        }
        Ok(())
    }

    pub(super) fn inherit(&mut self, definition: &Node) {
        self.fill.clone_from(&definition.fill);
        self.radius = definition.radius;
        self.layout.stack = definition.layout.stack;
        self.styles.clone_from(&definition.styles);
        let (rotation, affine) = (self.appearance.rotation, self.appearance.affine);
        self.appearance.clone_from(&definition.appearance);
        self.appearance.rotation = rotation;
        self.appearance.affine = affine;
    }

    /// Apply to an already resolved target. The resulting edit still needs document validation.
    pub fn apply_override(&mut self, value: &Override) -> Result<()> {
        if let Some(fill) = &value.fill {
            self.styles.color_from = None;
            self.fill.clone_from(fill);
        }
        if let Some(content) = &value.text {
            let Content::Text {
                text, typography, ..
            } = &mut self.content
            else {
                anyhow::bail!("{}: text override requires text", value.target)
            };
            if text != content {
                typography.spans.clear();
                text.clone_from(content);
            }
        }
        Ok(())
    }

    /// When duplicating a subtree, references within the copy follow its new IDs.
    pub fn remap_links(&mut self, map: &std::collections::HashMap<String, String>) {
        let remap = |id: &mut String| {
            if let Some(new) = map.get(id) {
                id.clone_from(new)
            }
        };
        if let Content::Instance {
            component,
            overrides,
        } = &mut self.content
        {
            remap(component);
            for entry in overrides {
                remap(&mut entry.target);
            }
        }
        for id in [&mut self.styles.color_from, &mut self.styles.text_from]
            .into_iter()
            .flatten()
        {
            remap(id);
        }
    }

    pub(super) fn resolve_styles(
        &mut self,
        nodes: &BTreeMap<String, Node>,
        deps: &mut BTreeSet<String>,
    ) -> Result<()> {
        if let Some(id) = &self.styles.color_from {
            let source = nodes.get(id).context("missing color token source")?;
            ensure!(
                source.styles.color_from.is_none()
                    && !matches!(source.content, Content::Instance { .. }),
                "color token must be explicit"
            );
            self.fill.clone_from(&source.fill);
            deps.insert(id.clone());
        }
        if let Some(id) = &self.styles.text_from {
            let source = nodes.get(id).context("missing text style source")?;
            ensure!(
                source.styles.text_from.is_none(),
                "text token must be explicit"
            );
            let Content::Text {
                size,
                bold,
                typography,
                ..
            } = &source.content
            else {
                anyhow::bail!("text token must refer to a text node")
            };
            let Content::Text {
                size: s,
                bold: b,
                typography: t,
                ..
            } = &mut self.content
            else {
                anyhow::bail!("not a text node")
            };
            *s = *size;
            *b = *bold;
            let spans = std::mem::take(&mut t.spans);
            t.clone_from(typography);
            t.spans = spans;
            deps.insert(id.clone());
        }
        Ok(())
    }
}

impl Styles {
    pub fn is_empty(&self) -> bool {
        self.color_from.is_none() && self.text_from.is_none()
    }
}

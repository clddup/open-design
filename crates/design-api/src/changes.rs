use super::*;
use anyhow::{Result, ensure};
use design_core::{
    Appearance, Document, Edit, Fit, ImageCrop, Layout, MAX_COORD, MAX_FONT, MAX_SIZE, MAX_WEIGHT,
    MIN_FONT, MIN_SIZE, MIN_WEIGHT, Node, Override, PathOperand, Styles, Typography,
};
use serde_json::{Map, json};
use std::{collections::HashSet, num::NonZeroU16};

#[derive(Serialize, Deserialize, JsonSchema, Debug, Copy, Clone, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum NodeType {
    Artboard,
    Frame,
    Group,
    Component,
    Instance,
    Rectangle,
    Ellipse,
    Text,
    Image,
    Path,
    Icon,
}

// Keep the supplied keys for nested patches. The merged record is decoded as a
// canonical node before it can reach the editor, including all nested validation.
type Fields = Map<String, Value>;

#[derive(Serialize, Deserialize, JsonSchema, Debug)]
#[schemars(deny_unknown_fields)]
struct TextFormat {
    #[schemars(range(min = MIN_FONT, max = MAX_FONT))]
    #[serde(skip_serializing_if = "Option::is_none")]
    size: Option<f32>,
    #[serde(flatten)]
    #[schemars(with = "Typography")]
    style: Fields,
}

macro_rules! node_fields {
    ($name:ident, $($extra:tt)*) => {
        #[derive(Serialize,Deserialize,JsonSchema,Debug)]
        #[serde(deny_unknown_fields)]
        pub struct $name {
            #[schemars(regex(pattern = "^[A-Za-z0-9_.-]{1,128}$"))]
            pub id:String,
            $($extra)*
            name:Option<String>, parent:Option<String>,
            #[schemars(range(min=-MAX_COORD,max=MAX_COORD))]
            x:Option<f32>,
            #[schemars(range(min=-MAX_COORD,max=MAX_COORD))]
            y:Option<f32>,
            #[schemars(range(min=MIN_SIZE,max=MAX_SIZE))]
            width:Option<f32>,
            #[schemars(range(min=MIN_SIZE,max=MAX_SIZE))]
            height:Option<f32>,
            z:Option<i32>,
            /// #RRGGBB or #RRGGBBAA
            #[schemars(regex(pattern = "^#[0-9a-fA-F]{6}([0-9a-fA-F]{2})?$"))]
            fill:Option<String>,
            #[schemars(range(min=0,max=MAX_SIZE))]
            radius:Option<f32>,
            #[schemars(with="Option<Appearance>")]
            appearance:Option<Fields>,
            #[schemars(with="Option<Layout>")]
            layout:Option<Fields>,
            #[schemars(with="Option<Styles>")]
            styles:Option<Fields>,
            typography:Option<TextFormat>,
            #[schemars(with="TextInput",default)]
            text:Option<TextInput>,
            /// Font size (1–2048), or integer icon edge on create.
            size:Option<f32>,
            /// Text weight. Set size and weight here or in typography, not both.
            #[schemars(range(min=MIN_WEIGHT,max=MAX_WEIGHT))]
            weight:Option<u16>, bold:Option<bool>,
            component:Option<String>,
            #[schemars(length(max = 128))]
            overrides:Option<Vec<Override>>,
            /// Authorized image ID from get_resources, never a path or URL.
            #[schemars(regex(pattern = "^[0-9a-fA-F]{64}$"))]
            asset:Option<String>, fit:Option<Fit>,
            #[schemars(with="Option<ImageCrop>")]
            crop:Option<Fields>,
            /// SVG path starting with M or m, in local coordinates.
            d:Option<String>,
            #[schemars(length(max = 32))]
            combine:Option<Vec<PathOperand>>,
        }
    };
}
node_fields!(NewNode, #[serde(rename="type")] kind:NodeType, icon:Option<Symbol>,);
node_fields!(Patch, #[serde(default)] unset:Vec<OptionalField>,);

#[derive(Serialize, Deserialize, JsonSchema, Debug)]
pub enum OptionalField {
    #[serde(rename = "crop")]
    Crop,
    #[serde(rename = "appearance.affine")]
    Affine,
    #[serde(rename = "appearance.mask")]
    Mask,
    #[serde(rename = "appearance.gradient_to")]
    GradientTo,
    #[serde(rename = "appearance.gradient")]
    Gradient,
    #[serde(rename = "appearance.stroke")]
    Stroke,
    #[serde(rename = "appearance.shadow")]
    Shadow,
    #[serde(rename = "appearance.opacity")]
    Opacity,
    #[serde(rename = "layout.stack")]
    Stack,
    #[serde(rename = "layout.min")]
    Min,
    #[serde(rename = "layout.max")]
    Max,
    #[serde(rename = "styles.color_from")]
    Color,
    #[serde(rename = "styles.text_from")]
    Text,
    #[serde(rename = "typography.family")]
    Family,
    #[serde(rename = "typography.weight")]
    Weight,
    #[serde(rename = "typography.line_height")]
    LineHeight,
}

fn fields(node: &impl Serialize, prefix: &str) -> Result<Fields> {
    let Value::Object(mut map) = serde_json::to_value(node)? else {
        unreachable!()
    };
    map.retain(|_, v| !v.is_null());
    constraints::node_fields(&map, prefix)?;
    // Normalize before merging a patch or processing unset. Never overwrite a
    // conflicting value, and keep omitted typography fields absent on update.
    if let Some(weight) = map.remove("weight") {
        let style = map.entry("typography").or_insert_with(|| json!({}));
        ensure!(
            style.get("weight").is_none(),
            InputError::invalid(
                format!("{prefix}.typography.weight"),
                "weight in one place",
                "duplicate"
            )
        );
        style["weight"] = weight;
    }
    if let Some(size) = map
        .get_mut("typography")
        .and_then(Value::as_object_mut)
        .and_then(|style| style.remove("size"))
    {
        ensure!(
            !map.contains_key("size"),
            InputError::invalid(
                format!("{prefix}.typography.size"),
                "size in one place",
                "duplicate"
            )
        );
        map.insert("size".into(), size);
    }
    Ok(map)
}

fn merge(base: &mut Value, patch: Value) {
    match (base, patch) {
        (Value::Object(base), Value::Object(fields)) => {
            if fields
                .get("kind")
                .is_some_and(|kind| base.get("kind") != Some(kind))
            {
                base.clear();
            }
            for (key, value) in fields {
                merge(base.entry(key).or_insert(Value::Null), value);
            }
        }
        (target, value) => *target = value,
    }
}

fn check_content(kind: &Value, key: &str, prefix: &str) -> Result<()> {
    let expected = match key {
        "text" | "size" | "bold" | "typography" => "text",
        "asset" | "fit" | "crop" => "image",
        "component" | "overrides" => "instance",
        _ => "path",
    };
    ensure!(
        kind == expected,
        InputError::invalid(
            format!("{prefix}.{key}"),
            expected,
            kind.as_str().unwrap_or_default()
        )
    );
    Ok(())
}

fn compile(mut node: Value, mut patch: Fields, prefix: &str) -> Result<Node<TextInput>> {
    for key in [
        "text",
        "size",
        "bold",
        "typography",
        "component",
        "overrides",
        "asset",
        "fit",
        "crop",
        "d",
        "combine",
    ] {
        if let Some(value) = patch.remove(key) {
            check_content(&node["content"]["kind"], key, prefix)?;
            merge(&mut node["content"][key], value);
        }
    }
    merge(&mut node, Value::Object(patch));
    constraints::parent(&node, prefix)?;
    serde_path_to_error::deserialize(&node).map_err(|e| {
        if let Some(error) = tools::nested_error(&node, prefix) {
            return error.into();
        }
        let path = e.path().to_string().replace("content.", "");
        let msg = e.inner().to_string();
        let field = msg
            .strip_prefix("missing field `")
            .or_else(|| msg.strip_prefix("unknown field `"))
            .and_then(|s| s.split('`').next());
        let path = match (path.as_str(), field) {
            ("content" | ".", Some(key)) => key.to_string(),
            (_, Some(key)) if !path.ends_with(key) => format!("{path}.{key}"),
            _ => path,
        };
        InputError::invalid(
            format!("{prefix}.{path}"),
            "valid field for this node type",
            if msg.starts_with("missing field") {
                "missing"
            } else {
                "invalid value"
            },
        )
        .into()
    })
}

impl NewNode {
    fn icon_size(&self, prefix: &str) -> Result<NonZeroU16> {
        let size = self.size.or(self.width).or(self.height).unwrap_or(24.);
        for (key, edge) in [
            ("size", self.size),
            ("width", self.width),
            ("height", self.height),
        ] {
            if let Some(value) = edge {
                ensure!(
                    value.fract() == 0. && (1.0..=65535.).contains(&value),
                    InputError::invalid(
                        format!("{prefix}.{key}"),
                        "integer 1–65535",
                        "invalid icon size"
                    )
                );
                ensure!(
                    value == size,
                    InputError::invalid(
                        format!("{prefix}.{key}"),
                        "square icon: size, width and height must agree",
                        "conflicting dimensions"
                    )
                );
            }
        }
        Ok(NonZeroU16::new(size as u16).expect("validated icon size"))
    }

    fn icon_fields(
        &self,
        patch: &mut Fields,
        prefix: &str,
        render: &impl Fn(Symbol, NonZeroU16) -> String,
    ) -> Result<()> {
        let icon = self
            .icon
            .ok_or_else(|| InputError::invalid(format!("{prefix}.icon"), "icon name", "missing"))?;
        let size = self.icon_size(prefix)?;
        for field in ["d", "combine"] {
            ensure!(
                !patch.contains_key(field),
                InputError::invalid(
                    format!("{prefix}.{field}"),
                    "icon and size only",
                    "extra field"
                )
            );
        }
        patch.remove("icon");
        patch.remove("size");
        patch.insert("d".into(), json!(render(icon, size)));
        for k in ["width", "height"] {
            patch.insert(k.into(), json!(size));
        }
        Ok(())
    }

    fn build(
        self,
        i: usize,
        render: &impl Fn(Symbol, NonZeroU16) -> String,
    ) -> Result<Node<TextInput>> {
        let prefix = format!("create.nodes[{i}]");
        let mut patch = fields(&self, &prefix)?;
        patch.remove("type");
        let mut kind = self.kind;
        if kind == NodeType::Icon {
            self.icon_fields(&mut patch, &prefix, render)?;
            kind = NodeType::Path;
        } else {
            ensure!(
                self.icon.is_none(),
                InputError::invalid(format!("{prefix}.icon"), "type icon", "other node type")
            );
        }
        let fill = match self.kind {
            NodeType::Artboard => "#FFFFFF",
            NodeType::Text | NodeType::Icon => "#000000",
            _ => "#00000000",
        };
        let mut node =
            json!({"name":self.id,"x":0,"y":0,"z":0,"fill":fill,"content":{"kind":kind}});
        if kind == NodeType::Text {
            node["content"]["size"] = json!(16);
        }
        compile(node, patch, &prefix)
    }
}

impl Patch {
    fn apply(self, source: &Node, i: usize) -> Result<Node<TextInput>> {
        let prefix = format!("update.updates[{i}]");
        let mut patch = fields(&self, &prefix)?;
        patch.remove("unset");
        ensure!(
            patch.len() > 1 || !self.unset.is_empty(),
            InputError::invalid(prefix.clone(), "at least one change", "id only")
        );
        let mut node = serde_json::to_value(source)?;
        if self.text.is_some() && node["content"]["kind"] == "text" {
            node["content"]["typography"]["spans"] = json!([]);
        }
        for field in self.unset {
            let key = json!(field);
            let key = key.as_str().unwrap();
            let (target, name) = match key.split_once('.') {
                Some((group, name)) => (
                    &mut patch.entry(group).or_insert_with(|| json!({}))[name],
                    name,
                ),
                None => (patch.entry(key).or_insert(Value::Null), key),
            };
            ensure!(
                target.is_null(),
                InputError::invalid(format!("{prefix}.{key}"), "set or unset", name)
            );
        }
        compile(node, patch, &prefix)
    }
}

fn compile_batch(items: impl Iterator<Item = Result<Node<TextInput>>>) -> Result<Edit> {
    let mut put = Vec::new();
    let mut failure: Option<InputError> = None;
    for item in items {
        match item {
            Ok(node) => put.push(node),
            Err(error) => {
                let issue = error.downcast::<InputError>()?;
                if let Some(first) = &mut failure {
                    first.related.push(issue);
                    if first.related.len() == MAX_RELATED {
                        break;
                    }
                } else {
                    failure = Some(issue);
                }
            }
        }
    }
    if let Some(error) = failure {
        return Err(error.into());
    }
    lettering::compile(Edit {
        put,
        remove: vec![],
    })
}

pub fn create(
    doc: &Document,
    nodes: Vec<NewNode>,
    render: impl Fn(Symbol, NonZeroU16) -> String,
) -> Result<Edit> {
    let mut ids = HashSet::new();
    ensure!(
        nodes.iter().filter(|n| n.kind == NodeType::Icon).count() <= MAX_ICONS,
        InputError::invalid("create.nodes".into(), "at most 64 icons", "too many icons")
    );
    compile_batch(nodes.into_iter().enumerate().map(|(i, node)| {
        ensure!(
            !doc.nodes().contains_key(&node.id) && ids.insert(node.id.clone()),
            InputError::invalid(
                format!("create.nodes[{i}].id"),
                "new unique ID",
                "existing or duplicate ID"
            )
        );
        node.build(i, &render)
    }))
}

pub fn update(doc: &Document, updates: Vec<Patch>) -> Result<Edit> {
    let mut ids = HashSet::new();
    compile_batch(updates.into_iter().enumerate().map(|(i, patch)| {
        let path = format!("update.updates[{i}].id");
        ensure!(
            ids.insert(patch.id.clone()),
            InputError::invalid(path.clone(), "unique ID", "duplicate ID")
        );
        let source = doc.nodes().get(&patch.id).ok_or_else(|| {
            InputError::invalid(path, "existing source ID", "missing or virtual ID")
        })?;
        patch.apply(source, i)
    }))
}

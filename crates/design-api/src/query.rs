use super::*;
use design_core::MAX_COORD;

pub const MAX_PAGE: usize = 128;
pub const MAX_FIELDS: usize = 16;
pub const MAX_INSPECT: usize = 64;
pub const MAX_REVIEW: usize = 4;
pub const MIN_PREVIEW: u32 = 64;
pub const MAX_PREVIEW: u32 = 1920;

// Icons compile to ordinary editable paths. No icon discriminator survives in a document.
fn stored_types(schema: &mut schemars::Schema) {
    if let Some(variants) = schema
        .get_mut("items")
        .and_then(|s| s["enum"].as_array_mut())
    {
        variants.retain(|t| t != "icon");
    }
}

#[derive(Serialize, Deserialize, JsonSchema, Debug)]
#[serde(deny_unknown_fields)]
pub struct Tree {
    pub root: Option<String>,
    /// Defaults to 2.
    pub depth: Option<usize>,
    #[serde(default)]
    pub expand_instances: bool,
    #[serde(default)]
    pub include_text: bool,
    #[serde(default)]
    pub include_geometry: bool,
    #[schemars(range(min = 1, max = MAX_PAGE))]
    pub limit: Option<usize>,
    pub cursor: Option<String>,
}

#[derive(Serialize, Deserialize, JsonSchema, Debug)]
#[serde(deny_unknown_fields)]
pub struct Search {
    pub root: Option<String>,
    /// Case-insensitive substring, up to 4096 UTF-8 bytes.
    pub query: Option<String>,
    /// Stored types. Use path for vector icons.
    #[serde(default)]
    #[schemars(length(max = MAX_FIELDS), transform = stored_types)]
    pub types: Vec<NodeType>,
    pub component: Option<String>,
    /// Source ID of a linked color or text style.
    pub style: Option<String>,
    pub region: Option<[f32; 4]>,
    #[serde(default)]
    pub expand_instances: bool,
    #[serde(default)]
    #[schemars(length(max = MAX_FIELDS))]
    pub fields: Vec<Field>,
    #[schemars(range(min = 1, max = MAX_PAGE))]
    pub limit: Option<usize>,
    pub cursor: Option<String>,
}

#[derive(Serialize, Deserialize, JsonSchema, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Field {
    Id,
    Name,
    Type,
    Parent,
    Text,
    Geometry,
    Styles,
    Component,
    Fill,
}

#[derive(Serialize, Deserialize, JsonSchema, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Detail {
    Source,
    Geometry,
    Appearance,
    Layout,
    Typography,
    Children,
    References,
    Metrics,
    Issues,
}

#[derive(Serialize, Deserialize, JsonSchema, Debug, Copy, Clone)]
#[serde(rename_all = "snake_case")]
pub enum Resource {
    Components,
    Instances,
    Colors,
    Typography,
    Images,
}

#[derive(Serialize, Deserialize, JsonSchema, Debug)]
#[serde(deny_unknown_fields)]
pub struct Position {
    #[schemars(range(min = -MAX_COORD, max = MAX_COORD))]
    pub x: f32,
    #[schemars(range(min = -MAX_COORD, max = MAX_COORD))]
    pub y: f32,
}

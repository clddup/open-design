//! Wire values only. The worker has no way to supply a path, URL, token, or target design.
use design_core::Edit;
use schemars::{JsonSchema, generate::SchemaSettings};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Serialize, Deserialize, JsonSchema, Debug, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum Domain {
    Web,
    Mobile,
    Logo,
    Poster,
}

#[derive(Serialize, Deserialize, JsonSchema, Debug)]
#[serde(deny_unknown_fields, tag = "action", rename_all = "snake_case")]
pub enum Tool {
    /// Read 1-64 IDs with their authored source, rendered layout, visible text metrics and child IDs. Virtual IDs have no source.
    Inspect { ids: Vec<String> },
    /// Browse a page of up to 64 nodes by stable ID order. Use next_offset to continue.
    Browse { offset: usize },
    /// Request an independent visual critique of 1-4 visible boards or objects at the observed revision.
    Review { ids: Vec<String> },
    /// Load focused creative guidance if useful. This does not change the design.
    Guidance { domain: Domain },
    /// Commit a batch. Include complete objects only for new or changed IDs.
    Edit { label: String, changes: Edit },
}

pub fn tool_schema() -> Value {
    let mut settings = SchemaSettings::draft07();
    settings.inline_subschemas = true;
    let mut schema = settings.into_generator().into_root_schema_for::<Input>();
    schema.remove("$schema");
    Value::from(schema)
}

#[derive(Serialize, Deserialize, Debug, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Input {
    pub operation: Tool,
}

#[derive(Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields, tag = "type", rename_all = "snake_case")]
pub enum Worker {
    Generate { instructions: String },
    Execute { operation: Tool },
    Retry { problem: String },
    BudgetReached,
    Finish,
}

#[derive(Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Answer {
    pub text: String,
    pub arguments: Option<String>,
}

pub const WIRE_LIMIT: usize = 4 * 1024 * 1024;
pub mod read;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunStart {
    pub prompt: String,
    pub max_turns: usize,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToolReceipt {
    pub result: Value,
}

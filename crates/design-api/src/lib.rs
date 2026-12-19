//! Wire values only. The worker has no way to supply a path, URL, token, or target design.
mod changes;
pub use changes::Changes;
mod lettering;
pub use lettering::TextInput;
mod icons;
pub use icons::{IconPlacement, MAX_ICONS};
use schemars::JsonSchema;
mod tools;
use serde::{Deserialize, Serialize};
use serde_json::Value;
pub use tools::*;

#[derive(Serialize, Deserialize, JsonSchema, Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum Domain {
    Web,
    Mobile,
    Logo,
    Poster,
}

#[derive(Serialize, Deserialize, JsonSchema, Debug)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub enum Tool {
    /// Read 1-64 IDs together with authored source, rendered layout, text metrics and direct child positions. Inspect the container once to compare siblings. Virtual IDs have no source. Unresolved IDs appear in missing_ids; use browse to find current IDs.
    Inspect { ids: Vec<String> },
    /// Browse a page of up to 64 nodes by stable ID order. Use next_offset to continue.
    Browse { offset: usize },
    /// Request an independent visual critique of 1-4 visible boards or objects at the observed revision.
    Review {
        ids: Vec<String>,
        /// Choose the applicable design discipline. For logo, include the mark ID for a small-size proof.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        domain: Option<Domain>,
    },
    /// Load focused creative guidance if useful. This does not change the design.
    Guidance { domain: Domain },
    /// Commit one atomic batch. Pass changes as JSON, not a string. Use changes.put for complete nodes (including changes to z, fill or text) and changes.remove for IDs. Put icons as a top-level sibling of changes, never inside changes or content.kind="icon". The array form allows ONLY id plus x, y, width or height, e.g. {"changes":[{"id":"existing-id","width":160}]}.
    Edit {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        /// Use one format per call. The object form may contain only put and/or remove; icons is a sibling field, never changes.icons. Omit unchanged properties in adjustments and unused lists in batches.
        changes: Changes,
        /// Optional line icons, converted to editable paths in this same batch. Use changes:{} for icons alone.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        #[schemars(length(max = MAX_ICONS))]
        icons: Vec<IconPlacement>,
    },
}

#[derive(Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields, tag = "type", rename_all = "snake_case")]
pub enum Worker {
    Generate { instructions: String },
    Execute { operation: Tool },
    Retry { problem: InputError },
    BudgetReached,
    Finish,
}

#[derive(Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Answer {
    pub text: String,
    pub call: Option<Call>,
}

#[derive(Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Call {
    pub name: String,
    pub arguments: serde_json::Map<String, Value>,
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

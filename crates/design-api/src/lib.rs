//! Wire values only. The worker has no way to supply a path, URL, token, or target design.
mod changes;
mod constraints;
#[cfg(test)]
mod contract_tests;
pub use changes::*;
mod query;
pub use query::*;
mod layout;
pub use layout::profile as layout_profile;
mod lettering;
pub use lettering::TextInput;
mod icons;
pub use icons::{IconSource, MAX_ICONS, Symbol, search_icons};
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
    /// Overview of boards, selection and reusable resources.
    GetCanvas {},
    /// Hierarchy in parent-first order. Root is depth 0. Geometry is resolved. Reuse cursor with the same filters.
    GetTree(Tree),
    /// Find by ID, name or text, optionally under root. Region is world [x,y,width,height].
    SearchNodes(Search),
    /// Inspect 1-64 IDs. Omit include for full source, rendered geometry, children and metrics.
    Inspect {
        #[schemars(length(min = 1, max = MAX_INSPECT))]
        ids: Vec<String>,
        #[serde(default)]
        #[schemars(length(max = MAX_FIELDS))]
        include: Vec<Detail>,
    },
    /// Create new IDs atomically. For a distinct page, create its artboard and original content here; reuse can bring selected shared subtrees along. Supply width and height except for icons (icon + integer size, default 24, max 64 icons per call). Only artboards omit parent. Text needs text; image needs asset; path needs d; instance needs component.
    Create {
        /// Nonblank, up to 512 UTF-8 bytes.
        label: Option<String>,
        #[schemars(length(min = 1, max = MAX_BATCH))]
        nodes: Vec<NewNode>,
        reuse: Option<Reuse>,
    },
    /// Patch existing source IDs atomically. Objects merge (supply complete new styles); arrays replace. Use unset to clear optional fields. layout[].inherited reports sources: styles.color_from and styles.text_from control fill and type; instances inherit component paint, radius and stack.
    Update {
        /// Nonblank, up to 512 UTF-8 bytes.
        label: Option<String>,
        #[schemars(length(min = 1, max = MAX_BATCH), transform = constraints::patch_fields)]
        updates: Vec<Patch>,
    },
    /// Copy a subtree, remapping links. Position is parent-local. Overrides use original IDs. For different pages prefer create with reuse. An unchanged whole artboard requires exact_copy:true.
    Duplicate {
        /// Nonblank, up to 512 UTF-8 bytes.
        label: Option<String>,
        source: String,
        #[serde(default)]
        exact_copy: bool,
        #[schemars(regex(pattern = "^[A-Za-z0-9_.-]{1,128}$"))]
        id: Option<String>,
        name: Option<String>,
        parent: Option<String>,
        position: Option<Position>,
        #[serde(default)]
        #[schemars(length(max = MAX_BATCH))]
        exclude_subtrees: Vec<String>,
        #[serde(default)]
        #[schemars(length(max = MAX_BATCH))]
        overrides: Vec<design_core::Override>,
    },
    /// Remove existing IDs atomically. Use recursive to include descendants.
    Delete {
        /// Nonblank, up to 512 UTF-8 bytes.
        label: Option<String>,
        #[schemars(length(min = 1, max = MAX_BATCH))]
        ids: Vec<String>,
        #[serde(default)]
        recursive: bool,
    },
    /// List reusable components, instances, colors, typography or authorized images.
    GetResources {
        kind: Resource,
        #[schemars(range(min = 1, max = MAX_PAGE))]
        limit: Option<usize>,
        cursor: Option<String>,
    },
    /// Find available vector icons by name or keyword. Empty query lists the catalog.
    SearchIcons {
        query: Option<String>,
        #[schemars(range(min = 1, max = MAX_PAGE))]
        limit: Option<usize>,
        /// Search the built-in catalog or the configured Iconify server.
        #[serde(default)]
        source: Option<IconSource>,
    },
    /// Render the canvas (no target), id alone, artboard, or world region [x,y,width,height] optionally isolated to an artboard. max_size defaults to 1280 px.
    Preview {
        id: Option<String>,
        artboard: Option<String>,
        region: Option<[f32; 4]>,
        #[schemars(range(min = MIN_PREVIEW, max = MAX_PREVIEW))]
        max_size: Option<u32>,
    },
    /// Independent visual critique of 1-4 visible IDs. The reviewer returns PASS unless a material blocker prevents acceptance; optional polish suggestions do not require another edit.
    Review {
        #[schemars(length(min = 1, max = MAX_REVIEW))]
        ids: Vec<String>,
        domain: Option<Domain>,
        /// Up to 256 UTF-8 bytes per concern.
        #[serde(default)]
        #[schemars(length(max = MAX_FIELDS))]
        focus: Vec<String>,
    },
    /// Consult design guidance for a discipline and optionally a topic (up to 256 UTF-8 bytes).
    Guidance {
        domain: Domain,
        topic: Option<String>,
    },
}

#[derive(Serialize, Deserialize, JsonSchema, Debug)]
#[serde(deny_unknown_fields)]
pub struct Reuse {
    /// New destination container in this create call.
    pub parent: String,
    /// Existing non-artboard subtrees to copy at their original local positions.
    #[schemars(length(min = 1, max = MAX_BATCH))]
    pub roots: Vec<String>,
    #[serde(default)]
    #[schemars(length(max = MAX_BATCH))]
    pub overrides: Vec<design_core::Override>,
}

pub const MAX_CALLS: usize = 8;
pub const MAX_BATCH: usize = 256;
pub fn writes(name: &str) -> bool {
    matches!(name, "create" | "update" | "duplicate" | "delete")
}
pub fn valid_group(calls: &[Call]) -> bool {
    match calls {
        [_] => true,
        _ => {
            (2..=MAX_CALLS).contains(&calls.len())
                && calls.iter().all(|c| !writes(&c.name))
                && calls.iter().filter(|c| c.name == "review").count() <= 1
        }
    }
}

#[derive(Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields, tag = "type", rename_all = "snake_case")]
pub enum Worker {
    Generate { instructions: String },
    Execute { calls: Vec<Call> },
    BudgetReached,
    Finish,
}

#[derive(Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Answer {
    pub text: String,
    pub calls: Vec<Call>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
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
    pub results: Vec<Value>,
}

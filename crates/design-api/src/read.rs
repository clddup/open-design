use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Default, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct List {}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Design {
    pub design_id: String,
    /// Omit to read the latest revision. Use this version for the rest of the batch.
    pub revision: Option<u64>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Page {
    pub design_id: String,
    pub revision: u64,
    /// Up to 64 node IDs. Omit to page through the authorized scope.
    #[serde(default)]
    pub ids: Vec<String>,
    #[serde(default)]
    pub offset: usize,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Changes {
    pub design_id: String,
    pub revision: u64,
    pub since: u64,
    #[serde(default)]
    pub offset: usize,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Asset {
    pub design_id: String,
    pub revision: u64,
    pub id: String,
    /// PNG byte offset. Start at 0 to force paging even for small images.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<usize>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Preview {
    pub design_id: String,
    pub revision: u64,
    pub artboard: Option<String>,
    /// Optional world-space [x,y,width,height] crop within the authorized rendering.
    pub region: Option<[f32; 4]>,
}

macro_rules! tools {
    ($($variant:ident($ty:ty) => $name:literal, $help:literal);* $(;)?) => {
        #[derive(Debug,Serialize,Deserialize)]
        #[serde(tag="name",content="arguments",deny_unknown_fields)]
        pub enum Read {
            $(#[serde(rename=$name)] $variant($ty)),*
        }
        pub fn descriptions()->Value{
            json!([$({
                "name":$name,"description":$help,"inputSchema":schemars::schema_for!($ty),
                "annotations":{"readOnlyHint":true,"openWorldHint":false}
            }),*])
        }
    }
}

tools! {
    List(List) => "list_designs","List the designs this local session may read.";
    Design(Design) => "get_design","Read the authorized artboards and pin a revision.";
    Nodes(Page) => "get_nodes","Read resolved node structure. Positions are parent-local; z paints ascending. IDs with / represent expanded instance children.";
    Styles(Page) => "get_styles","Read resolved color, typography, token references and layout. text.metrics includes first_baseline and ink_xywh in text-local units after paint_offset.";
    Components(Page) => "get_components","Read authorized component definitions, instance links and overrides. Out-of-scope masters remain private; use get_nodes for instances.";
    Preview(Preview) => "get_preview","Render the design or one authorized artboard as PNG.";
    Asset(Asset) => "get_asset","Retrieve a referenced PNG by SHA-256 or SVG by path node ID. PNGs >=8 MiB or with offset return base64 pages: decode data per page and request next_offset as offset at the same revision until null. Verify the combined bytes against the ID.";
    Changes(Changes) => "get_changes","List changed and removed IDs since an authorized revision.";
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Query {
    pub capability: String,
    pub read: Read,
}

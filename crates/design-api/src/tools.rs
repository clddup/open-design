use super::*;
use schemars::generate::SchemaSettings;
use serde_path_to_error::{Path, Segment};
use std::sync::LazyLock;

#[derive(Serialize)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    pub parameters: Value,
}

// Each externally tagged variant is a function: the tag travels as its name, not in its arguments.
pub static TOOLS: LazyLock<Vec<ToolSpec>> = LazyLock::new(|| {
    let mut settings = SchemaSettings::draft07();
    settings.inline_subschemas = true;
    let schema = Value::from(settings.into_generator().into_root_schema_for::<Tool>());
    schema["oneOf"]
        .as_array()
        .expect("Tool variants")
        .iter()
        .map(|variant| {
            let fields = variant["properties"].as_object().expect("external tag");
            assert_eq!(fields.len(), 1);
            let (name, parameters) = fields.iter().next().expect("tool name");
            ToolSpec {
                name: name.clone(),
                description: variant["description"]
                    .as_str()
                    .expect("tool documentation")
                    .into(),
                parameters: parameters.clone(),
            }
        })
        .collect()
});

#[derive(Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct InputError {
    pub path: String,
    pub message: String,
    pub expected: String,
    pub actual: String,
}

impl std::fmt::Display for InputError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.path, self.message)
    }
}

impl std::error::Error for InputError {}

impl Tool {
    pub fn parse(name: &str, arguments: Value) -> Result<Self, InputError> {
        let input = Value::Object(serde_json::Map::from_iter([(name.to_owned(), arguments)]));
        serde_path_to_error::deserialize(&input).map_err(|e| {
            let (path, expected, actual) = describe(name, &input[name], e.path());
            InputError {
                path,
                message: e.inner().to_string().chars().take(384).collect(),
                expected,
                actual,
            }
        })
    }
}

// Follow the decoder's path in the advertised schema, never re-parse the error string.
fn describe(name: &str, mut value: &Value, path: &Path) -> (String, String, String) {
    let mut schema = TOOLS
        .iter()
        .find(|s| s.name == name)
        .map(|s| &s.parameters)
        .unwrap_or(&Value::Null);
    for part in path.iter().skip(1) {
        match part {
            Segment::Map { key } => {
                schema = &schema["properties"][key];
                value = &value[key];
            }
            Segment::Seq { index } => {
                schema = &schema["items"];
                value = &value[*index];
            }
            _ => break,
        }
    }
    let mut path: String = path.to_string().chars().take(256).collect();
    if let (Some(fields), Some(required)) = (value.as_object(), schema["required"].as_array())
        && let Some(key) = required
            .iter()
            .filter_map(Value::as_str)
            .find(|key| !fields.contains_key(*key))
    {
        path.push('.');
        path.push_str(key);
        return (path, "required field".into(), "missing".into());
    }
    let actual = match value {
        Value::Object(_) => "object",
        Value::Array(_) => "array",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Bool(_) => "boolean",
        Value::Null => "null",
    };
    let expected = schema["type"]
        .as_str()
        .unwrap_or("value matching the tool schema");
    (path, expected.into(), actual.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn each_function_receives_its_own_arguments() {
        assert_eq!(TOOLS.len(), 5);
        for spec in TOOLS.iter() {
            assert_eq!(spec.parameters["type"], "object");
            assert_eq!(spec.parameters["additionalProperties"], false);
            assert!(!spec.description.is_empty());
        }
        let edit = &TOOLS.iter().find(|t| t.name == "edit").unwrap().parameters;
        assert_eq!(edit["required"], json!(["changes"]));
        let changes = &edit["properties"]["changes"];
        assert!(changes.get("required").is_none());
        assert_eq!(changes["properties"]["put"]["type"], "array");
        assert_eq!(changes["properties"]["remove"]["type"], "array");
        let issue = Tool::parse("edit", json!({"changes":{"put":[{"width":"32px"}]}})).unwrap_err();
        assert_eq!(issue.path, "edit.changes.put[0].width");
        assert_eq!(issue.actual, "string");
        assert_eq!(issue.expected, "number");
        let missing = Tool::parse("edit", json!({"label":"test"})).unwrap_err();
        assert_eq!(missing.path, "edit.changes");
        assert_eq!(missing.actual, "missing");
    }
}

#[test]
fn edit_image_crop_is_advertised_and_bounds_errors_identify_the_edge() {
    use design_core::{Document, NodeRangeError};
    use serde_json::json;
    let spec = TOOLS.iter().find(|s| s.name == "edit").unwrap();
    let node = &spec.parameters["properties"]["changes"]["properties"]["put"]["items"];
    let variants = node["properties"]["content"]["oneOf"].as_array().unwrap();
    let image = variants
        .iter()
        .find(|v| v["properties"].get("asset").is_some())
        .unwrap();
    assert!(
        image["properties"].get("crop").is_some(),
        "image has no source crop"
    );
    let args = json!({"changes":{"put":[
        {"id":"board","name":"海报","x":0,"y":0,"width":400,"height":300,"z":0,
         "fill":"#ffffff","content":{"kind":"artboard"}},
        {"id":"photo","parent":"board","name":"题图","x":10,"y":10,"width":200,"height":200,
         "z":1,"fill":"#ffffff","content":{"kind":"image","asset":"a".repeat(64),
         "crop":{"left":0.6,"top":0,"right":0.5,"bottom":1}}}
    ]}});
    let Tool::Edit { changes, .. } = Tool::parse("edit", args).unwrap() else {
        panic!("edit")
    };
    let mut doc = Document::default();
    let error = doc.apply(0, &changes).unwrap_err();
    let issue = error.downcast_ref::<NodeRangeError>().unwrap();
    assert_eq!(issue.index, 1);
    assert_eq!(issue.field, "content.crop.right");
    assert_eq!(doc.revision(), 0);
    assert!(doc.nodes().is_empty());
}

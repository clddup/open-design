use super::*;
use schemars::generate::SchemaSettings;
use serde_path_to_error::{Path, Segment};
use std::sync::LazyLock;

// Avoid repeating Rust numeric format hints and serialized default objects
// in every request. Keep constraints, descriptions and scalar defaults.
fn trim_annotations(value: &mut Value) {
    match value {
        Value::Object(fields) => {
            if fields.get("format").is_some_and(Value::is_string) {
                fields.remove("format");
            }
            if fields
                .get("default")
                .is_some_and(|v| v.is_object() || v.is_null() || v.is_array())
            {
                fields.remove("default");
            }
            for child in fields.values_mut() {
                trim_annotations(child);
            }
        }
        Value::Array(values) => values.iter_mut().for_each(trim_annotations),
        _ => (),
    }
}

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
    let mut schema = Value::from(settings.into_generator().into_root_schema_for::<Tool>());
    trim_annotations(&mut schema);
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub related: Vec<InputError>,
}

pub(crate) const MAX_RELATED: usize = 7;

impl std::fmt::Display for InputError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.path, self.message)
    }
}

impl std::error::Error for InputError {}

impl InputError {
    pub fn recovery(&self) -> &str {
        let name = self.path.split('.').next();
        TOOLS
            .iter()
            .find(|spec| Some(spec.name.as_str()) == name)
            .map_or("Use the named function's direct arguments.", |spec| {
                spec.description.as_str()
            })
    }

    pub fn invalid(path: String, expected: &str, actual: &str) -> Self {
        Self::field((path, expected.into(), actual.into()))
    }

    fn field((path, expected, actual): (String, String, String)) -> Self {
        Self {
            path: path.chars().take(256).collect(),
            message: format!("Expected {expected}, received {actual}"),
            expected,
            actual,
            related: vec![],
        }
    }

    // Only scan siblings after rejection. Report one issue per other node and
    // never copy text, assets or whole bad arguments into the receipt.
    fn with_siblings(mut self, name: &str, args: &Value) -> Self {
        let key = match name {
            "create" => "nodes",
            "update" => "updates",
            _ => return self,
        };
        if let Some(items) = args[key].as_array() {
            let schema = &parameters(name)["properties"][key]["items"];
            for (i, value) in items.iter().take(MAX_BATCH).enumerate() {
                let path = format!("{name}.{key}[{i}]");
                if !self.path.starts_with(&path)
                    && let Some(issue) = detail(schema, value, &path)
                {
                    self.related.push(Self::field(issue));
                    if self.related.len() == MAX_RELATED {
                        break;
                    }
                }
            }
        }
        self
    }
}

impl Tool {
    pub fn parse(name: &str, arguments: Value) -> Result<Self, InputError> {
        if !arguments.is_object() {
            return Err(InputError {
                path: name.into(),
                message: "Expected named arguments".into(),
                expected: "object".into(),
                actual: kind(&arguments).into(),
                related: vec![],
            });
        }
        if let Some(issue) = positional(parameters(name), &arguments, name) {
            return Err(issue.with_siblings(name, &arguments));
        }
        let input = Value::Object(serde_json::Map::from_iter([(name.to_owned(), arguments)]));
        let tool: Self = serde_path_to_error::deserialize(&input).map_err(|e| {
            InputError::field(describe(name, &input[name], e.path()))
                .with_siblings(name, &input[name])
        })?;
        tool.check_inputs(name)?;
        Ok(tool)
    }
}

fn kind(value: &Value) -> &'static str {
    match value {
        Value::Object(_) => "object",
        Value::Array(_) => "array",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Bool(_) => "boolean",
        Value::Null => "null",
    }
}

fn branch<'a>(schema: &'a Value, value: &Value) -> &'a Value {
    let Some(options) = schema
        .get("oneOf")
        .or_else(|| schema.get("anyOf"))
        .and_then(Value::as_array)
    else {
        return schema;
    };
    if options
        .first()
        .is_some_and(|v| v["properties"].get("kind").is_some())
    {
        if let Some(tag) = value.get("kind") {
            return options
                .iter()
                .find(|v| {
                    let field = &v["properties"]["kind"];
                    field.get("const") == Some(tag)
                        || field["enum"].as_array().is_some_and(|a| a.contains(tag))
                })
                .unwrap_or(schema);
        }
        // A partial gradient can omit its kind; a complete gradient cannot.
        if schema.get("anyOf").is_some()
            && let Some(fields) = value.as_object()
        {
            return options
                .iter()
                .find(|v| fields.keys().all(|k| v["properties"].get(k).is_some()))
                .unwrap_or(schema);
        }
        return schema;
    }
    options
        .iter()
        .find(|v| v["type"] == kind(value))
        .or_else(|| options.iter().find(|v| v.get("type").is_none()))
        .map_or(schema, |s| branch(s, value))
}

// Serde also accepts positional sequences for structs. Only descend through
// compound inputs, leaving scalar checks and defaults to the typed decoder.
fn positional(schema: &Value, value: &Value, path: &str) -> Option<InputError> {
    let schema = branch(schema, value);
    match value {
        Value::Array(_) if expected_type(schema) == "object" => {
            Some(InputError::invalid(path.into(), "object", "array"))
        }
        Value::Array(items) => {
            let entry = schema.get("items")?;
            items
                .iter()
                .enumerate()
                .filter(|(_, v)| v.is_array() || v.is_object())
                .find_map(|(i, v)| positional(entry, v, &format!("{path}[{i}]")))
        }
        Value::Object(fields) => fields
            .iter()
            .filter(|(_, v)| v.is_array() || v.is_object())
            .find_map(|(k, v)| positional(schema["properties"].get(k)?, v, &format!("{path}.{k}"))),
        _ => None,
    }
}

fn parameters(name: &str) -> &'static Value {
    TOOLS
        .iter()
        .find(|s| s.name == name)
        .map(|s| &s.parameters)
        .unwrap_or(&Value::Null)
}

// Diagnose the complete, merged objects, not the intentionally partial patch.
pub(super) fn nested_error(node: &Value, prefix: &str) -> Option<InputError> {
    let fields = &parameters("create")["properties"]["nodes"]["items"]["properties"];
    ["appearance", "layout", "styles", "typography", "crop"]
        .into_iter()
        .find_map(|key| {
            let value = node.get(key).or_else(|| node["content"].get(key))?;
            detail(&fields[key], value, &format!("{prefix}.{key}")).map(InputError::field)
        })
}

// Follow the decoder's path in the advertised schema, never re-parse the error string.
fn describe(name: &str, mut value: &Value, path: &Path) -> (String, String, String) {
    let mut schema = parameters(name);
    for part in path.iter().skip(1) {
        schema = branch(schema, value);
        match part {
            Segment::Map { key } => {
                value = &value[key];
                if schema["additionalProperties"] == false
                    && schema["properties"].get(key).is_none()
                {
                    return (
                        path.to_string(),
                        "no additional field".into(),
                        kind(value).into(),
                    );
                }
                schema = &schema["properties"][key];
            }
            Segment::Seq { index } => {
                schema = &schema["items"];
                value = &value[*index];
            }
            _ => break,
        }
    }
    let path = path.to_string();
    detail(schema, value, &path)
        .unwrap_or_else(|| (path, expected_type(schema).into(), kind(value).into()))
}

// Serde buffers tagged enum contents. Recover the missing suffix only for rejected
// inputs, from the generated schema of the selected branch.
fn detail(schema: &Value, value: &Value, path: &str) -> Option<(String, String, String)> {
    let schema = branch(schema, value);
    if let Some(options) = schema.get("oneOf").or_else(|| schema.get("anyOf"))
        && options[0]["properties"].get("kind").is_some()
    {
        if !value.is_object() {
            return Some((path.into(), "object".into(), kind(value).into()));
        }
        return Some((
            format!("{path}.kind"),
            "linear or radial".into(),
            if value.get("kind").is_none() {
                "missing"
            } else {
                "unrecognized value"
            }
            .into(),
        ));
    }
    if let Some(issue) = enum_issue(schema, value, path) {
        return Some(issue);
    }
    let expected = expected_type(schema);
    let actual = kind(value);
    if schema.get("type").is_some()
        && expected != actual
        && !(expected == "integer" && (value.is_i64() || value.is_u64()))
        && !(value.is_null()
            && schema["type"]
                .as_array()
                .is_some_and(|ts| ts.iter().any(|t| t == "null")))
    {
        return Some((path.into(), expected.into(), actual.into()));
    }
    if let (Some(items), Some(entry)) = (value.as_array(), schema.get("items")) {
        if let Some(n) = schema["minItems"].as_u64()
            && schema["maxItems"] == n
            && items.len() as u64 != n
        {
            return Some((path.into(), format!("{n} items"), items.len().to_string()));
        }
        return items
            .iter()
            .enumerate()
            .find_map(|(i, item)| detail(entry, item, &format!("{path}[{i}]")));
    }
    object_issue(schema, value, path)
}

fn object_issue(schema: &Value, value: &Value, path: &str) -> Option<(String, String, String)> {
    if let (Some(fields), Some(required)) = (value.as_object(), schema["required"].as_array())
        && let Some(key) = required
            .iter()
            .filter_map(Value::as_str)
            .find(|key| !fields.contains_key(*key))
    {
        return Some((
            format!("{path}.{key}"),
            "required field".into(),
            "missing".into(),
        ));
    }
    let fields = schema["properties"].as_object()?;
    value.as_object()?.iter().find_map(|(key, item)| {
        let path = format!("{path}.{key}");
        match fields.get(key) {
            Some(field) => detail(field, item, &path),
            None if schema["additionalProperties"] == false => {
                Some((path, "no additional field".into(), kind(item).into()))
            }
            None => None,
        }
    })
}

fn enum_issue(schema: &Value, value: &Value, path: &str) -> Option<(String, String, String)> {
    if let Some(variants) = schema["enum"].as_array()
        && !variants.contains(value)
    {
        let expected = if path.ends_with(".icon") {
            "a name from search_icons".to_string()
        } else {
            format!("one of {}", schema["enum"])
        };
        return Some((path.into(), expected, "unrecognized value".into()));
    }
    None
}

fn expected_type(schema: &Value) -> &str {
    let types = &schema["type"];
    types
        .as_str()
        .or_else(|| {
            types
                .as_array()?
                .iter()
                .filter_map(Value::as_str)
                .find(|t| *t != "null")
        })
        .unwrap_or("value matching the tool schema")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn advertised_functions_have_named_arguments_and_complete_icon_catalog() {
        let names: Vec<_> = TOOLS.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "get_canvas",
                "get_tree",
                "search_nodes",
                "inspect",
                "create",
                "update",
                "duplicate",
                "delete",
                "get_resources",
                "search_icons",
                "preview",
                "review",
                "guidance"
            ]
        );
        for spec in TOOLS.iter() {
            assert_eq!(spec.parameters["type"], "object", "{}", spec.name);
            assert_eq!(
                spec.parameters["additionalProperties"], false,
                "{}",
                spec.name
            );
            assert!(Tool::parse(&spec.name, json!({"unexpected":true})).is_err());
        }
        let create = &TOOLS
            .iter()
            .find(|t| t.name == "create")
            .unwrap()
            .parameters;
        let icon = &create["properties"]["nodes"]["items"]["properties"]["icon"];
        let names: Vec<_> = icon["enum"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert_eq!(json!(names), json!(Symbol::ALL));
        for name in Symbol::ALL {
            let args = json!({"nodes":[{"type":"icon","id":"glyph","parent":"board","icon":name,"size":20}]});
            assert!(Tool::parse("create", args).is_ok());
        }
    }

    #[test]
    fn batch_diagnostics_are_bounded_and_do_not_echo_values() {
        let invalid = json!({"id":"x","weight":"not-a-font-weight"});
        let args = json!({"updates":vec![invalid;MAX_BATCH]});
        let error = Tool::parse("update", args).unwrap_err();
        assert_eq!(error.path, "update.updates[0].weight");
        assert_eq!(error.related.len(), MAX_RELATED);
        assert_eq!(error.related[0].path, "update.updates[1].weight");
        assert!(!json!(error).to_string().contains("not-a-font-weight"));
    }

    #[test]
    fn named_fields_and_batch_exclusivity_are_enforced() {
        for (name, args) in [
            ("create", json!({"nodes":[["id"]]})),
            ("update", json!({"updates":[["id"]]})),
            ("get_canvas", json!([])),
        ] {
            assert_eq!(Tool::parse(name, args).unwrap_err().expected, "object");
        }
        let call = |name: &str| Call {
            name: name.to_string(),
            arguments: Default::default(),
        };
        for name in ["create", "update", "duplicate", "delete"] {
            assert!(!valid_group(&[call("get_tree"), call(name)]));
            assert!(!valid_group(&[call(name), call(name)]));
        }
        assert!(!valid_group(&vec![call("inspect"); MAX_CALLS + 1]));
        assert!(!valid_group(&[call("review"), call("review")]));
    }
}

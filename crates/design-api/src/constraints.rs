use super::*;

// Patch objects merge recursively; replacement arrays still require complete items.
pub(super) fn patch_fields(schema: &mut schemars::Schema) {
    let Some(item) = schema.get_mut("items") else {
        return;
    };
    for key in ["appearance", "layout", "crop", "styles", "typography"] {
        partial(&mut item["properties"][key]);
    }
}

fn partial(value: &mut Value) {
    let Some(object) = value.as_object_mut() else {
        return;
    };
    object.remove("required");
    // A patch with only stops can apply to either gradient kind.
    if let Some(variants) = object.remove("oneOf") {
        object.insert("anyOf".into(), variants);
    }
    if let Some(branches) = object.get_mut("anyOf").and_then(Value::as_array_mut) {
        branches.iter_mut().for_each(partial);
    }
    if let Some(fields) = object.get_mut("properties").and_then(Value::as_object_mut) {
        fields.values_mut().for_each(partial);
    }
}

fn length(path: &str, n: usize, min: usize, max: usize) -> Result<(), InputError> {
    if !(min..=max).contains(&n) {
        return Err(InputError::invalid(
            path.into(),
            &format!("{min}–{max} items"),
            &n.to_string(),
        ));
    }
    Ok(())
}

fn page(name: &str, limit: Option<usize>) -> Result<(), InputError> {
    if let Some(n) = limit
        && !(1..=MAX_PAGE).contains(&n)
    {
        return Err(InputError::invalid(
            format!("{name}.limit"),
            &format!("1–{MAX_PAGE}"),
            &n.to_string(),
        ));
    }
    Ok(())
}

fn bytes(path: &str, text: Option<&str>, max: usize) -> Result<(), InputError> {
    if let Some(text) = text
        && text.len() > max
    {
        return Err(InputError::invalid(
            path.into(),
            &format!("at most {max} UTF-8 bytes"),
            &text.len().to_string(),
        ));
    }
    Ok(())
}

fn search(q: &Search) -> Result<(), InputError> {
    page("search_nodes", q.limit)?;
    length("search_nodes.types", q.types.len(), 0, MAX_FIELDS)?;
    length("search_nodes.fields", q.fields.len(), 0, MAX_FIELDS)?;
    if let Some(i) = q.types.iter().position(|kind| *kind == NodeType::Icon) {
        return Err(InputError::invalid(
            format!("search_nodes.types[{i}]"),
            "path (icons are stored as paths)",
            "icon",
        ));
    }
    bytes("search_nodes.query", q.query.as_deref(), 4096)
}

pub(super) fn parent(node: &Value, prefix: &str) -> Result<(), InputError> {
    let board = node["content"]["kind"] == "artboard";
    if board != node["parent"].is_null() {
        let (expected, actual) = if board {
            ("omit parent for artboards", "parent supplied")
        } else {
            ("container ID", "missing")
        };
        return Err(InputError::invalid(
            format!("{prefix}.parent"),
            expected,
            actual,
        ));
    }
    Ok(())
}

pub(super) fn node_fields(
    fields: &serde_json::Map<String, Value>,
    prefix: &str,
) -> Result<(), InputError> {
    id(&format!("{prefix}.id"), fields["id"].as_str().unwrap())?;
    title(
        &format!("{prefix}.name"),
        fields.get("name").and_then(Value::as_str),
    )?;
    let appearance = fields.get("appearance").unwrap_or(&Value::Null);
    for (key, value) in [
        ("fill", fields.get("fill")),
        ("appearance.stroke.color", appearance["stroke"].get("color")),
        ("appearance.shadow.color", appearance["shadow"].get("color")),
        ("appearance.gradient_to", appearance.get("gradient_to")),
    ] {
        if value
            .and_then(Value::as_str)
            .is_some_and(|c| !design_core::valid_color(c))
        {
            return Err(InputError::invalid(
                format!("{prefix}.{key}"),
                "#RRGGBB or #RRGGBBAA",
                "invalid color",
            ));
        }
    }
    Ok(())
}

fn title(path: &str, label: Option<&str>) -> Result<(), InputError> {
    if label.is_some_and(|s| s.trim().is_empty()) {
        return Err(InputError::invalid(path.into(), "nonblank text", "blank"));
    }
    bytes(path, label, 512)
}

pub(super) fn id(path: &str, value: &str) -> Result<(), InputError> {
    if !design_core::valid_node_id(value) {
        return Err(InputError::invalid(
            path.into(),
            "1–128 ASCII letters, digits, dots, hyphens or underscores",
            "invalid ID",
        ));
    }
    Ok(())
}

impl Tool {
    pub(super) fn check_inputs(&self, name: &str) -> Result<(), InputError> {
        match self {
            Self::Create { label, .. }
            | Self::Update { label, .. }
            | Self::Delete { label, .. } => title(&format!("{name}.label"), label.as_deref()),
            Self::Duplicate {
                label,
                id: target,
                name,
                ..
            } => {
                title("duplicate.label", label.as_deref())?;
                title("duplicate.name", name.as_deref())?;
                if let Some(value) = target {
                    id("duplicate.id", value)?;
                }
                Ok(())
            }
            Self::GetTree(Tree { limit, .. })
            | Self::GetResources { limit, .. }
            | Self::SearchIcons { limit, .. } => page(name, *limit),
            Self::SearchNodes(q) => search(q),
            Self::Inspect { ids, include } => {
                length("inspect.ids", ids.len(), 1, MAX_INSPECT)?;
                length("inspect.include", include.len(), 0, MAX_FIELDS)
            }
            Self::Review { ids, focus, .. } => {
                length("review.ids", ids.len(), 1, MAX_REVIEW)?;
                length("review.focus", focus.len(), 0, MAX_FIELDS)?;
                for (i, text) in focus.iter().enumerate() {
                    bytes(&format!("review.focus[{i}]"), Some(text), 256)?;
                }
                Ok(())
            }
            Self::Guidance { topic, .. } => bytes("guidance.topic", topic.as_deref(), 256),
            Self::Preview {
                id,
                artboard,
                region,
                max_size,
            } => preview(
                id.is_some() && (artboard.is_some() || region.is_some()),
                *max_size,
            ),
            Self::GetCanvas {} => Ok(()),
        }
    }
}

fn preview(conflict: bool, max_size: Option<u32>) -> Result<(), InputError> {
    if conflict {
        return Err(InputError::invalid(
            "preview.id".into(),
            "id alone, or artboard and/or region",
            "combined targets",
        ));
    }
    if let Some(n) = max_size
        && !(MIN_PREVIEW..=MAX_PREVIEW).contains(&n)
    {
        return Err(InputError::invalid(
            "preview.max_size".into(),
            &format!("{MIN_PREVIEW}–{MAX_PREVIEW}"),
            &n.to_string(),
        ));
    }
    Ok(())
}

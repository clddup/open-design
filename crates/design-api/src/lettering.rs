use super::*;
use anyhow::{Result, ensure};
use design_core::{Content, Edit, MAX_SPANS, Node, Span, SpanError, SpanStyle, Typography};
use serde_json::json;

#[derive(Serialize, Deserialize, JsonSchema, Debug)]
#[serde(untagged)]
pub enum TextInput {
    Plain(String),
    /// Ordered inline runs instead of typography.spans. Include spaces and punctuation.
    Runs(#[schemars(length(min = 1, max = MAX_SPANS))] Vec<TextRun>),
}

#[derive(Serialize, Deserialize, JsonSchema, Debug)]
#[serde(deny_unknown_fields)]
pub struct TextRun {
    #[schemars(length(min = 1))]
    text: String,
    #[serde(flatten)]
    style: SpanStyle,
}

impl TextInput {
    fn into_string(self, typography: &mut Typography, index: usize) -> Result<String> {
        let runs = match self {
            Self::Plain(text) => return Ok(text),
            Self::Runs(runs) => runs,
        };
        let issue = |field: String, expected, actual| SpanError {
            index,
            field,
            expected,
            actual,
        };
        ensure!(
            typography.spans.is_empty(),
            issue(
                "typography.spans".into(),
                json!({"maxItems":0}),
                json!(typography.spans.len())
            )
        );
        ensure!(
            (1..=MAX_SPANS).contains(&runs.len()),
            issue(
                "text".into(),
                json!({"minItems":1,"maxItems":MAX_SPANS}),
                json!(runs.len())
            )
        );
        let mut text = String::new();
        let mut start = 0;
        for (i, run) in runs.into_iter().enumerate() {
            ensure!(
                !run.text.is_empty(),
                issue(format!("text[{i}].text"), json!({"minLength":1}), json!(0))
            );
            let end = start + run.text.chars().count();
            if run.style != SpanStyle::default() {
                run.style.validate(index, &format!("text[{i}]"))?;
                typography.spans.push(Span {
                    start,
                    end,
                    style: run.style,
                });
            }
            text.push_str(&run.text);
            start = end;
        }
        Ok(text)
    }
}

// Only canonical text and scalar offsets cross the document boundary.
pub(super) fn compile(batch: Edit<TextInput>) -> Result<Edit> {
    let put = batch
        .put
        .into_iter()
        .enumerate()
        .map(|(index, n)| {
            Ok(Node {
                id: n.id,
                name: n.name,
                parent: n.parent,
                x: n.x,
                y: n.y,
                width: n.width,
                height: n.height,
                z: n.z,
                fill: n.fill,
                radius: n.radius,
                content: content(n.content, index)?,
                appearance: n.appearance,
                layout: n.layout,
                styles: n.styles,
            })
        })
        .collect::<Result<_>>()?;
    Ok(Edit {
        put,
        remove: batch.remove,
    })
}

fn content(input: Content<TextInput>, index: usize) -> Result<Content> {
    Ok(match input {
        Content::Text {
            text,
            size,
            bold,
            mut typography,
        } => Content::Text {
            text: text.into_string(&mut typography, index)?,
            size,
            bold,
            typography,
        },
        Content::Artboard => Content::Artboard,
        Content::Frame => Content::Frame,
        Content::Component => Content::Component,
        Content::Instance {
            component,
            overrides,
        } => Content::Instance {
            component,
            overrides,
        },
        Content::Group => Content::Group,
        Content::Rectangle => Content::Rectangle,
        Content::Ellipse => Content::Ellipse,
        Content::Image { asset, fit, crop } => Content::Image { asset, fit, crop },
        Content::Path { d, combine } => Content::Path { d, combine },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(text: Value, spans: Value) -> Value {
        json!({"changes":{"put":[
            {"id":"heading","parent":"board","name":"Headline","x":4,"y":8,
             "width":320,"height":48,"z":1,"fill":"#010203",
             "content":{"kind":"text","text":text,"size":24,"typography":{"spans":spans}}}
        ]}})
    }

    fn edit(text: Value, spans: Value) -> Result<Edit> {
        let Tool::Edit { changes, .. } = Tool::parse("edit", args(text, spans))? else {
            panic!("edit")
        };
        changes.into_edit(&design_core::Document::default())
    }

    #[test]
    fn provider_and_runtime_share_the_same_inline_styles() {
        let spec = TOOLS.iter().find(|t| t.name == "edit").unwrap();
        let put = &spec.parameters["properties"]["changes"]["anyOf"][0]["properties"]["put"];
        let variants = put["items"]["properties"]["content"]["oneOf"]
            .as_array()
            .unwrap();
        let props = &variants
            .iter()
            .find(|v| v["properties"].get("text").is_some())
            .unwrap()["properties"];
        let choices = &props["text"]["anyOf"];
        assert_eq!(choices[0]["type"], "string");
        let runs = &choices[1];
        assert_eq!(runs["type"], "array");
        assert_eq!(runs["minItems"], 1);
        assert_eq!(runs["maxItems"], MAX_SPANS);
        let item = &runs["items"];
        assert_eq!(item["required"], json!(["text"]));
        assert_eq!(item["additionalProperties"], false);
        let spans = &props["typography"]["properties"]["spans"];
        assert_eq!(spans["maxItems"], MAX_SPANS);
        for key in ["size", "weight", "color"] {
            assert!(item["properties"].get(key).is_some());
            assert_eq!(item["properties"][key], spans["items"]["properties"][key]);
        }
    }

    #[test]
    fn runs_compile_to_the_existing_document_format() -> Result<()> {
        let runs = json!([{"text":"Cafe\u{301} "},{"text":"👩‍💻","weight":600},
                         {"text":"\n 晨光","size":31,"color":"#11223344"}]);
        let spans = json!([{"start":6,"end":9,"weight":600},
                          {"start":9,"end":13,"size":31,"color":"#11223344"}]);
        let result = edit(runs.clone(), json!([]))?;
        assert_eq!(result, edit(json!("Cafe\u{301} 👩‍💻\n 晨光"), spans)?);
        let legacy: Edit = serde_json::from_value(json!(result))?;
        assert_eq!(legacy, result);
        assert!(serde_json::from_value::<Edit>(args(runs, json!([]))["changes"].take()).is_err());
        Ok(())
    }

    #[test]
    fn invalid_runs_report_the_original_field_without_guessing_offsets() {
        for (runs, spans, field) in [
            (json!([]), json!([]), "text"),
            (
                json!(vec![json!({"text":"x"}); MAX_SPANS + 1]),
                json!([]),
                "text",
            ),
            (
                json!([{"text":"hi"},{"text":""}]),
                json!([]),
                "text[1].text",
            ),
            (
                json!([{"text":"hi","weight":1001}]),
                json!([]),
                "text[0].weight",
            ),
            (json!([{"text":"hi","size":0}]), json!([]), "text[0].size"),
            (
                json!([{"text":"hi","color":"red"}]),
                json!([]),
                "text[0].color",
            ),
            (
                json!([{"text":"hi"}]),
                json!([{"start":0,"end":2}]),
                "typography.spans",
            ),
        ] {
            let err = edit(runs, spans).unwrap_err();
            let detail = err.downcast_ref::<SpanError>().unwrap();
            assert_eq!(detail.index, 0);
            assert_eq!(detail.field, field);
        }
        assert!(edit(json!("abc"), json!([{"start":0,"end":1,"extra":42}])).is_err());
    }

    #[test]
    fn malformed_runs_identify_the_failed_item() {
        for (invalid, field) in [
            (json!(["positional"]), ""),
            (json!({"text":"x","extra":false}), ".extra"),
            (json!({"color":"#ff0000"}), ".text"),
            (json!({"text":"x","size":"12px"}), ".size"),
        ] {
            let call = args(json!([{"text":"a"},invalid]), json!([]));
            let error = Tool::parse("edit", call).unwrap_err();
            assert_eq!(
                error.path,
                format!("edit.changes.put[0].content.text[1]{field}"),
                "{error}"
            );
        }
    }
}

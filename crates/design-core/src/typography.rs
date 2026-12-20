use super::*;
use serde_json::{Value, json};
pub const MAX_SPANS: usize = 256;

const MAX_TRACKING: f32 = 256.;
const MIN_LINE: f32 = 0.5;
const MAX_LINE: f32 = 5.;
pub const MIN_WEIGHT: u16 = 1;
pub const MAX_WEIGHT: u16 = 1000;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, default)]
pub struct Typography {
    /// Preferred installed family. Platform fallbacks cover missing glyphs.
    pub family: Option<String>,
    /// Numeric font weight; when present overrides bold.
    #[schemars(range(min = MIN_WEIGHT, max = MAX_WEIGHT))]
    pub weight: Option<u16>,
    /// Tracking in design units.
    #[schemars(range(min = -MAX_TRACKING, max = MAX_TRACKING))]
    pub tracking: f32,
    /// Baseline spacing in multiples of the font size.
    #[schemars(range(min = MIN_LINE, max = MAX_LINE))]
    pub line_height: Option<f32>,
    pub align: Alignment,
    /// Sorted, disjoint character ranges, counted in Unicode scalar values.
    #[schemars(length(max = MAX_SPANS))]
    pub spans: Vec<Span>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Alignment {
    #[default]
    Left,
    Center,
    Right,
    Justify,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Span {
    /// Inclusive.
    pub start: usize,
    /// Exclusive.
    pub end: usize,
    #[serde(flatten)]
    pub style: SpanStyle,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SpanStyle {
    /// #RRGGBB or #RRGGBBAA
    pub color: Option<String>,
    #[schemars(range(min = MIN_WEIGHT, max = MAX_WEIGHT))]
    pub weight: Option<u16>,
    #[schemars(range(min = MIN_FONT, max = MAX_FONT))]
    pub size: Option<f32>,
}

impl Typography {
    pub(super) fn validate(&self, text: &str, index: usize) -> Result<()> {
        ensure!(
            self.family.as_ref().is_none_or(|s| !s.trim().is_empty()
                && s.len() <= 128
                && !s.contains(char::is_control)),
            "invalid font family"
        );
        if let Some(weight) = self.weight {
            check_range(
                index,
                "content.typography.weight",
                weight as f32,
                MIN_WEIGHT as f32,
                MAX_WEIGHT as f32,
            )?;
        }
        check_range(
            index,
            "content.typography.tracking",
            self.tracking,
            -MAX_TRACKING,
            MAX_TRACKING,
        )?;
        if let Some(height) = self.line_height {
            check_range(
                index,
                "content.typography.line_height",
                height,
                MIN_LINE,
                MAX_LINE,
            )?;
        }
        self.validate_spans(text, index)
    }

    fn validate_spans(&self, text: &str, index: usize) -> Result<()> {
        ensure!(
            self.spans.len() <= MAX_SPANS,
            SpanError {
                index,
                field: "typography.spans".into(),
                expected: json!({"maxItems":MAX_SPANS}),
                actual: json!(self.spans.len())
            }
        );
        let len = text.chars().count();
        let mut end = 0;
        for (i, span) in self.spans.iter().enumerate() {
            let path = format!("typography.spans[{i}]");
            ensure!(
                end <= span.start && span.start < len,
                SpanError {
                    index,
                    field: format!("{path}.start"),
                    expected: json!({"minimum":end,"exclusiveMaximum":len}),
                    actual: json!(span.start)
                }
            );
            ensure!(
                span.start < span.end && span.end <= len,
                SpanError {
                    index,
                    field: format!("{path}.end"),
                    expected: json!({"minimum":span.start+1,"maximum":len}),
                    actual: json!(span.end)
                }
            );
            span.style.validate(index, &path)?;
            end = span.end;
        }
        Ok(())
    }
}

#[derive(Debug)]
pub struct SpanError {
    pub index: usize,
    pub field: String,
    pub expected: Value,
    pub actual: Value,
}

impl std::fmt::Display for SpanError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "第 {} 个对象的 content.{} 不符合要求：{}",
            self.index + 1,
            self.field,
            self.expected
        )
    }
}

impl std::error::Error for SpanError {}

impl SpanStyle {
    pub fn validate(&self, index: usize, path: &str) -> Result<()> {
        let error = |field, expected, actual| SpanError {
            index,
            field: format!("{path}.{field}"),
            expected,
            actual,
        };
        if let Some(color) = &self.color {
            ensure!(
                valid_color(color),
                error(
                    "color",
                    json!("#RRGGBB or #RRGGBBAA"),
                    json!(color.chars().take(12).collect::<String>())
                )
            );
        }
        if let Some(weight) = self.weight {
            ensure!(
                (MIN_WEIGHT..=MAX_WEIGHT).contains(&weight),
                error(
                    "weight",
                    json!({"minimum":MIN_WEIGHT,"maximum":MAX_WEIGHT}),
                    json!(weight)
                )
            );
        }
        if let Some(size) = self.size {
            ensure!(
                (MIN_FONT..=MAX_FONT).contains(&size),
                error(
                    "size",
                    json!({"minimum":MIN_FONT,"maximum":MAX_FONT}),
                    json!(size)
                )
            );
        }
        Ok(())
    }
}

use super::*;

const MAX_TRACKING: f32 = 256.;
const MIN_LINE: f32 = 0.5;
const MAX_LINE: f32 = 5.;
const MIN_WEIGHT: u16 = 1;
const MAX_WEIGHT: u16 = 1000;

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
        self.validate_spans(text)
    }

    fn validate_spans(&self, text: &str) -> Result<()> {
        ensure!(self.spans.len() <= 256, "too many spans");
        let len = text.chars().count();
        let mut end = 0;
        for (i, span) in self.spans.iter().enumerate() {
            ensure!(
                end <= span.start && span.start < span.end && span.end <= len,
                "invalid spans[{i}] range"
            );
            ensure!(
                span.color.as_deref().is_none_or(valid_color)
                    && span
                        .weight
                        .is_none_or(|w| (MIN_WEIGHT..=MAX_WEIGHT).contains(&w))
                    && span.size.is_none_or(|s| (MIN_FONT..=MAX_FONT).contains(&s)),
                "invalid spans[{i}] style"
            );
            end = span.end;
        }
        Ok(())
    }
}

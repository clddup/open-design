use super::*;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, default)]
pub struct Typography {
    /// Preferred installed family. Platform fallbacks cover missing glyphs.
    pub family: Option<String>,
    /// Numeric font weight; when present overrides bold.
    pub weight: Option<u16>,
    /// Tracking in design units.
    pub tracking: f32,
    /// Baseline spacing in multiples of the font size.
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
    pub weight: Option<u16>,
    pub size: Option<f32>,
}

impl Typography {
    pub(super) fn validate(&self, text: &str) -> Result<()> {
        ensure!(
            self.family.as_ref().is_none_or(|s| !s.trim().is_empty()
                && s.len() <= 128
                && !s.contains(char::is_control)),
            "invalid font family"
        );
        ensure!(valid_weight(self.weight), "invalid weight");
        ensure!(self.tracking.abs() <= 256., "invalid tracking");
        ensure!(
            self.line_height.is_none_or(|v| (0.5..=5.).contains(&v)),
            "invalid line height"
        );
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
                    && valid_weight(span.weight)
                    && span.size.is_none_or(|s| (1.0..=2048.).contains(&s)),
                "invalid spans[{i}] style"
            );
            end = span.end;
        }
        Ok(())
    }
}

fn valid_weight(weight: Option<u16>) -> bool {
    weight.is_none_or(|w| (1..=1000).contains(&w))
}

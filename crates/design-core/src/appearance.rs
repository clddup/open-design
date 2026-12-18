use super::*;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, default)]
pub struct Appearance {
    /// End color for a diagonal linear gradient starting with fill.
    pub gradient_to: Option<String>,
    pub stroke: Option<Stroke>,
    pub shadow: Option<Shadow>,
    pub blur: f32,
    pub opacity: Option<f32>,
    pub blend: Blend,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Stroke {
    pub color: String,
    pub width: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Shadow {
    pub x: f32,
    pub y: f32,
    pub sigma: f32,
    pub color: String,
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Blend {
    #[default]
    Normal,
    Multiply,
    Screen,
    Overlay,
    Darken,
    Lighten,
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Fit {
    #[default]
    Cover,
    Contain,
    Stretch,
}

pub fn valid_color(value: &str) -> bool {
    matches!(value.len(), 7 | 9)
        && value.starts_with('#')
        && value[1..].bytes().all(|c| c.is_ascii_hexdigit())
}

impl Appearance {
    pub(super) fn validate(&self) -> Result<()> {
        ensure!((0.0..=128.).contains(&self.blur), "invalid blur");
        ensure!(
            self.opacity.is_none_or(|v| (0.0..=1.).contains(&v)),
            "invalid opacity"
        );
        if let Some(s) = &self.stroke {
            ensure!(
                (0.01..=512.).contains(&s.width) && valid_color(&s.color),
                "invalid stroke"
            );
        }
        if let Some(s) = &self.shadow {
            ensure!(
                s.x.abs() <= 4096.
                    && s.y.abs() <= 4096.
                    && (0.0..=128.).contains(&s.sigma)
                    && valid_color(&s.color),
                "invalid shadow"
            );
        }
        ensure!(
            self.gradient_to.as_deref().is_none_or(valid_color),
            "invalid gradient"
        );
        Ok(())
    }
}

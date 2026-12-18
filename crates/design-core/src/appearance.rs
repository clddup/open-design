use super::*;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, default)]
pub struct Appearance {
    /// Clockwise degrees around the center of the object.
    pub rotation: f32,
    /// Local [a,b,c,d,tx,ty] with x'=a*x+c*y+tx, y'=b*x+d*y+ty, before rotation.
    pub affine: Option<[f32; 6]>,
    /// SVG path in local coordinates clipping this object and its children.
    pub mask: Option<String>,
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
    /// Paths use a centered stroke; other objects draw inside their bounds.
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
        ensure!(self.rotation.abs() <= 36000., "invalid angle");
        if let Some([a, b, c, d, x, y]) = self.affine {
            ensure!(
                [a, b, c, d].iter().all(|v| v.abs() <= 64.)
                    && (a * d - b * c).abs() >= 1e-5
                    && x.abs() <= 1e6
                    && y.abs() <= 1e6,
                "invalid affine transform"
            );
        }
        if let Some(mask) = &self.mask {
            validate_path(mask)?;
        }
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

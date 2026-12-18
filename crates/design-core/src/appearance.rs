use super::*;

const MAX_BLUR: f32 = 128.;
const MAX_OFFSET: f32 = 4096.;
const MAX_ROTATION: f32 = 36000.;
const MIN_STROKE: f32 = 0.01;
const MAX_STROKE: f32 = 512.;

#[derive(Debug)]
pub struct AppearanceRange {
    pub index: usize,
    pub field: &'static str,
    pub min: f32,
    pub max: f32,
    pub value: f32,
}

impl std::fmt::Display for AppearanceRange {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "第 {} 个对象的 {} 为 {}，可用范围 {}–{}",
            self.index + 1,
            self.field,
            self.value,
            self.min,
            self.max
        )
    }
}

impl std::error::Error for AppearanceRange {}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, default)]
pub struct Appearance {
    /// Clockwise degrees around the center of the object.
    #[schemars(range(min = -MAX_ROTATION, max = MAX_ROTATION))]
    pub rotation: f32,
    /// Local [a,b,c,d,tx,ty] with x'=a*x+c*y+tx, y'=b*x+d*y+ty, before rotation.
    pub affine: Option<[f32; 6]>,
    /// SVG path in local coordinates clipping this object and its children.
    pub mask: Option<String>,
    /// End color for a diagonal linear gradient starting with fill.
    pub gradient_to: Option<String>,
    pub stroke: Option<Stroke>,
    pub shadow: Option<Shadow>,
    /// Gaussian sigma for this layer and its children, not a backdrop blur. Omit for sharp edges.
    #[schemars(range(min = 0, max = MAX_BLUR))]
    pub blur: f32,
    #[schemars(range(min = 0, max = 1))]
    pub opacity: Option<f32>,
    pub blend: Blend,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Stroke {
    pub color: String,
    /// Paths use a centered stroke; other objects draw inside their bounds.
    #[schemars(range(min = MIN_STROKE, max = MAX_STROKE))]
    pub width: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Shadow {
    #[schemars(range(min = -MAX_OFFSET, max = MAX_OFFSET))]
    pub x: f32,
    #[schemars(range(min = -MAX_OFFSET, max = MAX_OFFSET))]
    pub y: f32,
    #[schemars(range(min = 0, max = MAX_BLUR))]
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
    pub(super) fn validate(&self, index: usize) -> Result<()> {
        let check = |field, value, min, max| -> Result<()> {
            ensure!(
                (min..=max).contains(&value),
                AppearanceRange {
                    index,
                    field,
                    min,
                    max,
                    value
                }
            );
            Ok(())
        };
        check("rotation", self.rotation, -MAX_ROTATION, MAX_ROTATION)?;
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
        check("blur", self.blur, 0., MAX_BLUR)?;
        if let Some(alpha) = self.opacity {
            check("opacity", alpha, 0., 1.)?;
        }
        if let Some(s) = &self.stroke {
            check("stroke.width", s.width, MIN_STROKE, MAX_STROKE)?;
            ensure!(valid_color(&s.color), "invalid stroke color");
        }
        if let Some(s) = &self.shadow {
            check("shadow.x", s.x, -MAX_OFFSET, MAX_OFFSET)?;
            check("shadow.y", s.y, -MAX_OFFSET, MAX_OFFSET)?;
            check("shadow.sigma", s.sigma, 0., MAX_BLUR)?;
            ensure!(valid_color(&s.color), "invalid shadow color");
        }
        ensure!(
            self.gradient_to.as_deref().is_none_or(valid_color),
            "invalid gradient"
        );
        Ok(())
    }
}

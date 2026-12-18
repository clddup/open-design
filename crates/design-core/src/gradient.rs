use super::*;
use serde_json::{Value, json};

const EXTENT: f32 = 4.;
const MIN_RADIUS: f32 = 0.001;
const MAX_STOPS: usize = 15;

/// Points and radii are fractions of the resolved local width and height.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, tag = "kind", rename_all = "snake_case")]
pub enum Gradient {
    /// Distinct endpoints; [0,0] to [0,1] is top to bottom.
    Linear {
        #[schemars(inner(range(min = -EXTENT, max = EXTENT)))]
        from: [f32; 2],
        #[schemars(inner(range(min = -EXTENT, max = EXTENT)))]
        to: [f32; 2],
        stops: Stops,
    },
    /// A centered glow uses center [0.5,0.5], radii [0.5,0.5].
    Radial {
        #[schemars(inner(range(min = -EXTENT, max = EXTENT)))]
        center: [f32; 2],
        #[schemars(inner(range(min = MIN_RADIUS, max = EXTENT)))]
        radii: [f32; 2],
        stops: Stops,
    },
}

/// Additional colors in strictly increasing order. Beyond the last stop its color extends.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct Stops(#[schemars(length(min = 1, max = MAX_STOPS))] pub Vec<GradientStop>);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GradientStop {
    /// Greater than zero; the node fill supplies the first color at zero.
    #[schemars(range(max = 1), extend("exclusiveMinimum" = 0))]
    pub offset: f32,
    /// #RRGGBB or #RRGGBBAA
    pub color: String,
}

#[derive(Debug)]
pub struct GradientError {
    pub index: usize,
    pub field: String,
    pub expected: String,
    pub actual: Value,
}

impl std::fmt::Display for GradientError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "节点 {} 的 appearance.{} 需要{}",
            self.index + 1,
            self.field,
            self.expected
        )
    }
}

impl std::error::Error for GradientError {}

impl Gradient {
    pub fn stops(&self) -> &[GradientStop] {
        match self {
            Self::Linear { stops, .. } | Self::Radial { stops, .. } => &stops.0,
        }
    }

    pub(super) fn validate(&self, index: usize, diagonal: bool) -> Result<()> {
        let issue = |field: String, expected: String, actual| GradientError {
            index,
            field,
            expected,
            actual,
        };
        ensure!(
            !diagonal,
            issue(
                "gradient_to".into(),
                "在使用 gradient 时省略".into(),
                json!("present")
            )
        );
        let fields = match self {
            Self::Linear { from, to, .. } => {
                ensure!(
                    from != to,
                    issue("gradient.to".into(), "与起点不同".into(), json!(to))
                );
                [("from", from, -EXTENT), ("to", to, -EXTENT)]
            }
            Self::Radial { center, radii, .. } => {
                [("center", center, -EXTENT), ("radii", radii, MIN_RADIUS)]
            }
        };
        for (name, point, min) in fields {
            for (axis, value) in point.iter().enumerate() {
                ensure!(
                    (min..=EXTENT).contains(value),
                    issue(
                        format!("gradient.{name}[{axis}]"),
                        format!("在 {min}–{EXTENT} 之间"),
                        json!(value)
                    )
                );
            }
        }
        validate_stops(self.stops(), index)
    }
}

fn validate_stops(stops: &[GradientStop], index: usize) -> Result<()> {
    ensure!(
        (1..=MAX_STOPS).contains(&stops.len()),
        GradientError {
            index,
            field: "gradient.stops".into(),
            expected: format!("1–{MAX_STOPS} 个色标"),
            actual: json!(stops.len())
        }
    );
    let mut previous = 0.;
    for (i, stop) in stops.iter().enumerate() {
        ensure!(
            stop.offset > previous && stop.offset <= 1.,
            GradientError {
                index,
                field: format!("gradient.stops[{i}].offset"),
                expected: format!("大于 {previous} 且不超过 1"),
                actual: json!(stop.offset)
            }
        );
        ensure!(
            valid_color(&stop.color),
            GradientError {
                index,
                field: format!("gradient.stops[{i}].color"),
                expected: "#RRGGBB 或 #RRGGBBAA".into(),
                actual: json!(stop.color.chars().take(12).collect::<String>())
            }
        );
        previous = stop.offset;
    }
    Ok(())
}

use serde_json::{Value, json};

/// Return a small, provider-independent layout profile for an artboard.
///
/// The profile is guidance for an agent, not a hard document constraint. Keeping
/// it here makes the Agent and MCP handoff use the same scale vocabulary.
pub fn profile(width: f32, height: f32) -> Value {
    let mobile = width <= 600.;
    let content_max_width = if mobile {
        (width - 32.).max(280.)
    } else {
        width.mul_add(0.84, 0.).min(1200.)
    };
    json!({
        "viewport": [width, height],
        "density": if mobile { "compact" } else { "comfortable" },
        "content_max_width": content_max_width.round(),
        "spacing": [4, 8, 12, 16, 24, 32, 48],
        "font_sizes": if mobile {
            json!({"caption": 12, "body": 14, "subheading": 20, "heading": 32, "display": 40})
        } else {
            json!({"caption": 12, "body": 16, "subheading": 24, "heading": 48, "display": 64})
        },
        "control_heights": {"small": 32, "medium": 40, "large": 48},
        "radii": {"small": 6, "medium": 10, "large": 16}
    })
}

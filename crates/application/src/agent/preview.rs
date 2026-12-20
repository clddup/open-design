use super::*;

impl Run {
    // A drawn region refers to the composited canvas. A selection refers to
    // actual layers, even if another board happens to occupy the same space.
    pub(super) fn previews(&mut self, scene: &Scene, context: &mut Value) -> Result<Vec<String>> {
        let mut images = Vec::new();
        context["canvas_is_first_image"] = json!(!scene.empty());
        if !scene.empty() {
            // Only the overview is constant within a revision. Focus may change on every read.
            let overview = match &self.overview {
                Some(image) => image,
                None => self.overview.insert(STANDARD.encode(scene.png(1440)?)),
            };
            images.push(overview.clone());
        }
        let (source, board, area, png) = if let Some(area) = self.region {
            ("region", None, area, scene.crop(area, 1024)?)
        } else if let Some(area) = scene.focus(&self.selected) {
            let board = scene.common_board(&self.selected);
            let png = match board {
                Some(id) => scene.board_crop(id, area, 1024)?,
                None => scene.crop(area, 1024)?,
            };
            ("selection", board, area, png)
        } else if let Some(id) = context["last_tool_result"]["artboard_id"].as_str()
            && scene.has(id)
        {
            let (area, png) = scene.object_preview(id, 1280)?;
            ("artboard", Some(id), area, png)
        } else {
            context["focus_world_xywh"] = Value::Null;
            context["focus_image_number"] = Value::Null;
            return Ok(images);
        };
        images.push(STANDARD.encode(png));
        context["focus_artboard_id"] = json!(board);
        context["focus_source"] = json!(source);
        context["focus_world_xywh"] = json!(area);
        context["focus_image_number"] = json!(images.len());
        Ok(images)
    }
}

pub(super) fn validate_region(tool: &str, area: [f32; 4]) -> Result<()> {
    if let Some(i) = Scene::invalid_region_field(area) {
        let range = if i < 2 { "-1e8 to 1e8" } else { "0.01 to 1e8" };
        return Err(design_api::InputError::invalid(
            format!("{tool}.region[{i}]"),
            range,
            "out of range",
        )
        .into());
    }
    Ok(())
}

fn validate_target(scene: &Scene, id: Option<&str>, board: Option<&str>, edge: u32) -> Result<()> {
    ensure!(
        (design_api::MIN_PREVIEW..=design_api::MAX_PREVIEW).contains(&edge),
        "max_size must be 64-1920"
    );
    if let Some(target) = id {
        ensure!(
            scene.can_preview(target),
            design_api::InputError::invalid(
                "preview.id".into(),
                "visible object ID",
                "missing or hidden object"
            )
        );
    }
    if let Some(b) = board {
        ensure!(
            scene.board_index(b).and_then(|index| scene.board_id(index)) == Some(b),
            design_api::InputError::invalid(
                "preview.artboard".into(),
                "artboard ID",
                "unknown artboard"
            )
        );
    }
    Ok(())
}

pub(super) fn render(
    scene: &Scene,
    id: Option<String>,
    board: Option<String>,
    region: Option<[f32; 4]>,
    max: Option<u32>,
) -> Result<Feedback> {
    let edge = max.unwrap_or(1280);
    validate_target(scene, id.as_deref(), board.as_deref(), edge)?;
    let (area, png) = match (id.as_deref(), board.as_deref(), region) {
        (Some(id), None, None) | (None, Some(id), None) => scene.object_preview(id, edge)?,
        (None, board, Some(area)) => {
            validate_region("preview", area)?;
            (
                area,
                match board {
                    Some(b) => scene.board_crop(b, area, edge)?,
                    None => scene.crop(area, edge)?,
                },
            )
        }
        (None, None, None) => {
            ensure!(!scene.empty(), "canvas is empty");
            (scene.canvas_bounds(), scene.png(edge)?)
        }
        _ => anyhow::bail!("id cannot be combined with artboard or region"),
    };
    Ok(Feedback::Preview(
        json!({"id":id,"artboard":board,"world_xywh":area}),
        STANDARD.encode(png),
    ))
}

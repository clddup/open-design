use super::*;

impl Run {
    // A drawn region refers to the composited canvas. A selection refers to
    // actual layers, even if another board happens to occupy the same space.
    pub(super) fn previews(&self, scene: &Scene, context: &mut Value) -> Result<Vec<String>> {
        let mut images = Vec::new();
        context["canvas_is_first_image"] = json!(!scene.empty());
        if !scene.empty() {
            images.push(STANDARD.encode(scene.png(1440)?));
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

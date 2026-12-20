use super::*;
use anyhow::Context;

fn modal(ui: &Ui<'_>) -> bool {
    ui.is_dialog_open(DELETE_DIALOG) || ui.is_dialog_open(EXPORT_DIALOG)
}

impl Stage {
    // Disabled controls still have a tooltip, even when they cannot receive presses.
    pub(crate) fn hint_action(&mut self, ui: &Ui<'_>, response: cpui::Response) -> bool {
        let over = ui
            .pointer()
            .is_some_and(|(x, y)| response.rect().contains(x, y));
        self.hint |= over || response.focus_ring() > 0.;
        response.clicked()
    }

    pub(crate) fn text_hint(&mut self, ui: &Ui<'_>, response: cpui::Response, text: &str) {
        if !response.hovered() {
            return;
        }
        // A short title can be wider than its label without reaching the canvas.
        let x = response.rect().x;
        let room = self.frame.as_ref().map_or(0., |frame| {
            let area = frame.area;
            if x < area.x {
                area.x - x
            } else {
                ui.window_size().0 - (area.x + area.width)
            }
        });
        let width = ui
            .font_system()
            .measure(cpui::Font::ui(ui.theme().font_size_sm), text);
        self.hint |= width + 24. > room;
    }

    pub(crate) fn sync_modal_canvas(&mut self, ui: &Ui<'_>) -> Result<()> {
        let visible = !modal(ui) && !self.session_menu_open && !self.hint;
        if visible {
            self.backdrop = None;
        }
        if let Some(display) = self.display.as_mut() {
            display.set_visible(visible)?;
        }
        Ok(())
    }
}

impl Workbench {
    pub(super) fn modal_backdrop(&mut self, ui: &mut Ui<'_>) -> bool {
        if !modal(ui) && !self.stage.session_menu_open {
            return false;
        }
        self.refresh_backdrop();
        if let (Some(image), Some(frame)) = (&self.stage.backdrop, &self.stage.frame) {
            ui.stack().fill().overflow_hidden().children(|ui| {
                ui.column().absolute().inset(0).children(|ui| {
                    ui.image(image).size(frame.area.width, frame.area.height);
                });
            });
        } else {
            ui.spacer();
        }
        true
    }

    // Keep the same input target while CPUI composites a tooltip over the viewport.
    pub(crate) fn hint_backdrop(&mut self, ui: &mut Ui<'_>) {
        self.stage.hint &= !self.canvas.dragging() && !ui.input().down && !ui.input().middle_down;
        if self.stage.hint && !self.stage.session_menu_open && !modal(ui) {
            if self.stage.backdrop.is_none() {
                self.refresh_backdrop();
                ui.request_repaint();
            }
            self.stage.hint = self.stage.backdrop.is_some();
        }
    }

    fn refresh_backdrop(&mut self) {
        let Some(frame) = &self.stage.frame else {
            return;
        };
        if self.stage.backdrop.is_none() {
            let scene = self.stage.movement.scene(&self.state.scene);
            match snapshot(frame, scene) {
                Ok(image) => self.stage.backdrop = Some(image),
                Err(error) => self.notice = error.to_string(),
            }
        }
    }
}

// Paint once underneath CPUI's scrim instead of leaving a topmost GPU layer
// in front of the dialog. Keep the current pan, zoom and selection.
fn snapshot(frame: &Frame, scene: &graphics::Scene) -> Result<cpui::Bitmap> {
    use skia_safe::{AlphaType, ColorType, ImageInfo, surfaces};
    let area = frame.area;
    let scale = area.scale.min(1600. / area.width.max(area.height));
    let w = (area.width * scale).round().max(1.) as i32;
    let h = (area.height * scale).round().max(1.) as i32;
    let info = ImageInfo::new((w, h), ColorType::RGBA8888, AlphaType::Premul, None);
    let mut surface = surfaces::raster(&info, None, None).context("无法生成画布背景")?;
    let canvas = surface.canvas();
    canvas.scale((scale, scale));
    scene.paint(canvas, frame.state.view, frame.overlay(), frame.dark, None);
    let map = canvas.peek_pixels().context("无法读取画布背景")?;
    let bytes = map.bytes().context("无法读取画布像素")?;
    cpui::Bitmap::from_rgba(w as u32, h as u32, bytes).context("无效的画布背景")
}

use super::*;
use cpui::{Key, Sizing};
use graphics::{Area, Display, MotionCache, Overlay, View};
use std::time::{Duration, Instant};

#[derive(PartialEq)]
struct Frame {
    area: Area,
    state: Canvas,
    revision: u64,
    preview: Option<u64>,
    design: String,
    dark: bool,
    moving: bool,
}

#[derive(Default)]
pub(super) struct Stage {
    cache: MotionCache,
    changed_at: Option<Instant>,
    pub(super) display: Option<Display>,
    frame: Option<Frame>,
    saved: Option<View>,
    fit: bool,
}

impl Stage {
    pub(super) fn invalidate(&mut self) {
        self.frame = None;
        self.cache = MotionCache::default();
        self.changed_at = None;
    }

    fn moving(&mut self, ui: &mut Ui<'_>, view: View) -> bool {
        if self
            .frame
            .as_ref()
            .is_some_and(|last| last.state.view != view)
        {
            self.changed_at = Some(Instant::now());
        }
        if let Some(changed_at) = self.changed_at {
            let delay = Duration::from_millis(140).saturating_sub(changed_at.elapsed());
            if !delay.is_zero() {
                ui.request_repaint_after(delay);
                return true;
            }
            self.changed_at = None;
        }
        false
    }

    pub(super) fn init(&mut self, ui: &Ui<'_>) -> Result<()> {
        if !cfg!(test) && self.display.is_none() {
            self.display = Some(Display::new(ui)?);
        }
        Ok(())
    }
}

impl Workbench {
    pub(super) fn stage(&mut self, ui: &mut Ui<'_>) {
        ui.column().fill().children(|ui| {
            self.toolbar(ui);
            let response = ui
                .canvas(Sizing::FILL, Sizing::FILL)
                .focusable()
                .track_pointer()
                .keys(&[
                    Key::Backspace,
                    Key::Delete,
                    Key::Undo,
                    Key::Redo,
                    Key::Escape,
                ])
                .aria_label("设计画布")
                .paint(|_| {});
            let rect = response.rect();
            if rect.w < 1. || rect.h < 1. {
                ui.request_repaint();
                return;
            }
            self.interact(ui, &response);
            let area = Area {
                x: rect.x,
                y: rect.y,
                width: rect.w,
                height: rect.h,
                scale: ui.scale_factor(),
            };
            if self.stage.fit {
                self.canvas.view = self.state.scene.fit(rect.w, rect.h);
                self.stage.fit = false;
            }
            if let Err(e) = self.present(ui, area) {
                self.notice = e.to_string();
            }
            self.save_view(ui);
        });
    }

    fn present(&mut self, ui: &mut Ui<'_>, area: Area) -> Result<()> {
        let s = &mut self.stage;
        let frame = Frame {
            area,
            state: self.canvas.clone(),
            revision: self.state.revision,
            preview: self.state.preview,
            design: self.state.current.design.clone(),
            dark: ui.theme().is_dark(),
            moving: s.moving(ui, self.canvas.view),
        };
        if s.frame.as_ref() == Some(&frame) {
            return Ok(());
        }
        s.init(ui)?;
        let canvas = &self.canvas;
        if let Some(display) = &mut s.display {
            display.present(area, |c| {
                self.state.scene.paint(
                    c,
                    canvas.view,
                    Overlay {
                        selected: &canvas.selected,
                        marquee: canvas.marquee(),
                        delta: canvas.delta(),
                    },
                    frame.dark,
                    frame.moving.then_some(&mut s.cache),
                )
            })?;
        }
        s.frame = Some(frame);
        Ok(())
    }

    fn interact(&mut self, ui: &mut Ui<'_>, r: &cpui::Response) {
        let bounds = r.rect();
        let scene = &self.state.scene;
        if let Some(pinch) = ui.pinch_on(r) {
            self.canvas.view.zoom_at(pinch.center, pinch.factor);
        } else if r.hovered() {
            self.canvas.view.x -= ui.input().scroll_x;
            self.canvas.view.y -= ui.input().scroll;
        }
        if ui.input().cancel || r.focused() && ui.take_key(Key::Escape) {
            self.canvas.cancel();
            self.canvas.selected.clear();
        }
        if let Some((x, y)) = ui.pointer() {
            let at = (x - bounds.x, y - bounds.y);
            if r.pressed() && !self.canvas.dragging() {
                self.canvas
                    .begin(scene, at, ui.input().shift, self.state.preview.is_none());
            }
            if self.canvas.dragging() {
                self.canvas.drag(scene, at);
            }
        }
        if r.released()
            && let Some((x, y)) = self.canvas.finish(scene)
        {
            self.change(ui, Action::Move(x, y));
        }
        if r.double_clicked()
            && !self.canvas.hand
            && self.state.preview.is_none()
            && let [id] = self.canvas.selected.as_slice()
            && let Some(value) = self.state.scene.text(id)
        {
            self.text = value.to_owned();
            self.panels.edit_text = Some(id.clone());
            self.panels.show_details();
        }
        if r.focused() && self.state.preview.is_none() {
            self.shortcuts(ui);
        }
    }

    fn shortcuts(&mut self, ui: &mut Ui<'_>) {
        if ui.take_key(Key::Undo) {
            self.send(ui, Command::Undo);
        }
        if ui.take_key(Key::Redo) {
            self.send(ui, Command::Redo);
        }
        if !self.canvas.selected.is_empty()
            && (ui.take_key(Key::Delete) || ui.take_key(Key::Backspace))
        {
            self.change(ui, Action::Delete);
        }
    }

    fn toolbar(&mut self, ui: &mut Ui<'_>) {
        ui.row()
            .w_fill()
            .h(46)
            .items_center()
            .px(10)
            .gap(5)
            .children(|ui| {
                let editable = self.state.preview.is_none();
                self.pointer_controls(ui, editable);
                if ui
                    .button("＋ 画板")
                    .small()
                    .ghost()
                    .disabled(!editable)
                    .clicked()
                {
                    self.change(ui, Action::Artboard);
                }
                for (label, tip, enabled, command) in [
                    ("↶", "撤销", self.state.can_undo, Command::Undo),
                    ("↷", "重做", self.state.can_redo, Command::Redo),
                ] {
                    if ui
                        .button(label)
                        .tooltip(tip)
                        .small()
                        .ghost()
                        .disabled(!editable || !enabled)
                        .clicked()
                    {
                        self.send(ui, command);
                    }
                }
                ui.spacer();
                self.zoom_controls(ui);
            });
    }

    fn pointer_controls(&mut self, ui: &mut Ui<'_>, editable: bool) {
        if ui
            .button(if self.canvas.hand { "抓手" } else { "选择" })
            .ghost()
            .small()
            .clicked()
        {
            self.canvas.hand = !self.canvas.hand;
            self.canvas.pointing = false;
        }
        let label = if self.canvas.pointing {
            "圈定中"
        } else {
            "圈定"
        };
        if ui
            .button(label)
            .small()
            .ghost()
            .tooltip("拖出区域，指给 AI 看")
            .disabled(!editable)
            .clicked()
        {
            self.canvas.pointing = !self.canvas.pointing;
            self.canvas.hand = false;
        }
    }

    fn zoom_controls(&mut self, ui: &mut Ui<'_>) {
        let center = self
            .stage
            .frame
            .as_ref()
            .map_or((0., 0.), |f| (f.area.width / 2., f.area.height / 2.));
        if ui.button("−").small().ghost().clicked() {
            self.canvas.view.zoom_at(center, 0.8);
        }
        if ui
            .button(format!("{:.0}%", self.canvas.view.zoom * 100.))
            .tooltip("适应窗口")
            .small()
            .ghost()
            .clicked()
        {
            self.stage.fit = true;
        }
        if ui.button("＋").small().ghost().clicked() {
            self.canvas.view.zoom_at(center, 1.25);
        }
    }

    fn save_view(&mut self, ui: &Ui<'_>) {
        let v = self.canvas.view;
        if !self.canvas.dragging() && self.state.preview.is_none() && self.stage.saved != Some(v) {
            self.stage.saved = Some(v);
            self.send(
                ui,
                Command::View(self.state.current.id.clone(), [v.x, v.y, v.zoom]),
            );
        }
    }

    pub(super) fn restore_view(&mut self) {
        self.canvas = Canvas::default();
        self.stage.saved = None;
        self.stage.fit = true;
        if let Some([x, y, zoom]) = self.state.current.view {
            self.canvas.view = View { x, y, zoom };
            self.stage.fit = false;
        }
    }

    pub(super) fn fit(&mut self) {
        self.stage.fit = true;
    }
}

#[cfg(test)]
pub(super) fn save_capture(target: &cpui::Offscreen, name: &str) -> Result<()> {
    let pixels = target.snapshot();
    if let Some(dir) = std::env::var_os("OD_LAYOUT_CAPTURES") {
        use skia_safe::{EncodedImageFormat, surfaces};
        let mut img =
            surfaces::raster_n32_premul((pixels.width as i32, pixels.height as i32)).unwrap();
        let mut map = img.canvas().peek_pixels().unwrap();
        for (p, value) in map
            .bytes_mut()
            .unwrap()
            .chunks_exact_mut(4)
            .zip(&pixels.pixels)
        {
            p.copy_from_slice(&value.to_le_bytes());
        }
        let bytes = map.encode(EncodedImageFormat::PNG, None).unwrap();
        std::fs::write(
            std::path::Path::new(&dir).join(format!("{name}.png")),
            bytes,
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use cpui::{Context, Offscreen, Theme};

    fn check(width: f32, height: f32, scale: f32, dark: bool) -> Result<()> {
        let root = tempfile::tempdir()?;
        let mut app = workbench(Host::open(root.path())?)?;
        app.state.activity = application::Activity {
            service: "请配置模型服务".into(),
            ..Default::default()
        };
        let mut target = Offscreen::new(width, height, scale).unwrap();
        let mut context = Context::new(if dark { Theme::dark() } else { Theme::light() });
        for _ in 0..3 {
            context.frame(&mut target, &mut app);
        }
        let area = app.stage.frame.as_ref().expect("stage laid out").area;
        save_capture(&target, &format!("ui-{width}"))?;
        assert_eq!(area.scale, scale);
        assert_eq!(area.x, if width >= 1000. { 245. } else { 0. });
        assert!(
            (area.x + area.width + app.panels.right.min(width * 0.43) + 5. - width).abs() <= 1.,
            "{area:?}"
        );
        assert!((area.y + area.height - height).abs() <= 1., "{area:?}");
        assert!(area.width > 380. && area.height > 380.);
        assert!(app.notice.is_empty(), "{}", app.notice);
        Ok(())
    }

    #[test]
    fn workbench_layout_keeps_the_stage_between_visible_panels() -> Result<()> {
        check(1420., 900., 1., false)?;
        check(750., 500., 1., true)?;
        check(1280., 800., 2., false)
    }
}

use super::*;
use cpui::{IconName as Icon, Key, Sizing};
use graphics::{Area, Display, MotionCache, Overlay, View};
use std::time::{Duration, Instant};
mod movement;
mod navigation;

pub fn frame_ready(ui: &mut Ui<'_>, display: &Display) -> Result<bool> {
    #[cfg(target_os = "macos")]
    {
        let waker = ui.waker();
        if let Some(timeout) = display.defer(Display::visible(ui)?, move || waker.wake()) {
            ui.request_repaint_after(timeout);
            return Ok(false);
        }
    }
    #[cfg(windows)]
    let _ = (ui, display);
    Ok(true)
}

#[derive(PartialEq)]
struct Frame {
    area: Area,
    state: Canvas,
    revision: u64,
    preview: Option<u64>,
    design: String,
    dark: bool,
    moving: bool,
    outline_offset: canvas::Point,
}

impl Frame {
    fn overlay(&self) -> Overlay<'_> {
        Overlay {
            selected: &self.state.selected,
            marquee: self.state.marquee(),
            delta: self.outline_offset,
        }
    }
}

#[derive(Default)]
pub(super) struct Stage {
    cache: MotionCache,
    changed_at: Option<Instant>,
    pub(super) display: Option<Display>,
    frame: Option<Frame>,
    saved: Option<View>,
    fit: bool,
    movement: movement::Movement,
    navigation: navigation::Navigation,
}

impl Stage {
    pub(super) fn reset_movement(&mut self) {
        self.movement = Default::default();
        self.frame = None;
    }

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

fn tool(ui: &mut Ui<'_>, label: &str, icon: Icon, enabled: bool) -> bool {
    ui.button(label)
        .icon(icon)
        .icon_only()
        .tooltip(label)
        .small()
        .ghost()
        .disabled(!enabled)
        .clicked()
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
            let previous = self.canvas.view;
            self.interact(ui, &response);
            if previous != self.canvas.view {
                self.stage.navigation.manual = true;
                self.stage.fit = false;
            }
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
        let (x, y) = s.movement.released.unwrap_or_else(|| self.canvas.delta());
        let (dx, dy) = s.movement.offset();
        let frame = Frame {
            area,
            state: self.canvas.clone(),
            revision: self.state.revision,
            preview: self.state.preview,
            design: self.state.current.design.clone(),
            dark: ui.theme().is_dark(),
            moving: s.moving(ui, self.canvas.view),
            outline_offset: (x - dx, y - dy),
        };
        if s.frame.as_ref() == Some(&frame) {
            return Ok(());
        }
        s.init(ui)?;
        if let Some(display) = &mut s.display {
            if !frame_ready(ui, display)? {
                return Ok(());
            }
            display.present(area, |c| {
                s.movement.scene(&self.state.scene).paint(
                    c,
                    frame.state.view,
                    frame.overlay(),
                    frame.dark,
                    frame.moving.then_some(&mut s.cache),
                )
            })?;
        }
        s.frame = Some(frame);
        Ok(())
    }

    fn interact(&mut self, ui: &mut Ui<'_>, r: &cpui::Response) {
        if self.navigate(ui, r) {
            return;
        }
        if ui.input().cancel || r.focused() && ui.take_key(Key::Escape) {
            if self.canvas.panning() {
                self.canvas.finish(&self.state.scene);
            } else {
                self.clear_focus();
                self.cancel_movement(ui);
            }
            return;
        }
        if self.stage.movement.released.is_some() {
            return;
        }
        self.track_drag(ui, r);
        let panning = self.canvas.panning();
        if r.released()
            && let Some((x, y)) = self.canvas.finish(&self.state.scene)
        {
            self.stage.movement.released = Some((x, y));
            self.change(ui, Action::Move(x, y));
            return;
        }
        self.update_movement(ui);
        if r.double_clicked()
            && !panning
            && self.state.preview.is_none()
            && let [id] = self.canvas.selected.as_slice()
            && let Some(value) = self.state.scene.text(id)
        {
            self.text = value.to_owned();
            self.panels.edit_text = Some(TextTarget::Replace(id.clone()));
            self.panels.show_details();
        }
        if r.focused() && self.state.preview.is_none() {
            self.shortcuts(ui);
        }
    }

    fn track_drag(&mut self, ui: &Ui<'_>, r: &cpui::Response) {
        let bounds = r.rect();
        let scene = &self.state.scene;
        if let Some((x, y)) = ui.pointer() {
            let at = (x - bounds.x, y - bounds.y);
            if ui.input().pressed && r.pressed() && !self.canvas.dragging() {
                if self.stage.navigation.space {
                    self.canvas.begin_pan(at);
                } else {
                    self.canvas
                        .begin(scene, at, ui.input().shift, self.state.preview.is_none());
                }
            }
            if self.canvas.dragging() {
                self.canvas.drag(scene, at);
            }
        }
    }

    fn shortcuts(&mut self, ui: &mut Ui<'_>) {
        if ui.take_key(Key::Undo) {
            self.send(ui, Command::Undo);
        }
        if ui.take_key(Key::Redo) {
            self.send(ui, Command::Redo);
        }
        if self.canvas.selected.is_empty() || self.canvas.dragging() {
            return;
        }
        if ui.take_key(Key::Delete) || ui.take_key(Key::Backspace) {
            self.change(ui, Action::Delete);
        } else if ui.shortcut_pressed(cpui::Shortcut::command('d')) {
            self.change(ui, Action::Copy);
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
                if tool(ui, "新建画板", Icon::Plus, editable) {
                    self.change(ui, Action::Artboard);
                }
                if tool(
                    ui,
                    "添加文字",
                    Icon::Type,
                    editable && !self.state.scene.empty(),
                ) {
                    self.begin_text();
                }
                if tool(ui, "撤销", Icon::Undo, editable && self.state.can_undo) {
                    self.send(ui, Command::Undo);
                }
                if tool(ui, "重做", Icon::Redo, editable && self.state.can_redo) {
                    self.send(ui, Command::Redo);
                }
                ui.spacer();
                self.zoom_controls(ui);
            });
    }

    fn pointer_controls(&mut self, ui: &mut Ui<'_>, editable: bool) {
        let mut select = !self.canvas.hand && !self.canvas.pointing;
        if ui
            .toggle(&mut select, "选择")
            .icon(Icon::Navigation)
            .small()
            .icon_only()
            .tooltip("选择")
            .clicked()
        {
            self.canvas.hand = false;
            self.canvas.pointing = false;
        }
        if ui
            .toggle(&mut self.canvas.hand, "抓手")
            .icon(Icon::Move)
            .small()
            .icon_only()
            .tooltip("抓手 · 按住空格拖动")
            .clicked()
        {
            self.canvas.pointing = false;
        }
        if ui
            .toggle(&mut self.canvas.pointing, "圈定")
            .icon(Icon::Crop)
            .small()
            .icon_only()
            .tooltip("圈定区域")
            .disabled(!editable)
            .clicked()
        {
            self.canvas.hand = false;
        }
    }

    fn zoom_controls(&mut self, ui: &mut Ui<'_>) {
        let center = self
            .stage
            .frame
            .as_ref()
            .map_or((0., 0.), |f| (f.area.width / 2., f.area.height / 2.));
        if tool(ui, "缩小画布", Icon::Minus, true) {
            self.stage.navigation.zoom(center, 0.8);
        }
        if ui
            .button(format!("{:.0}%", self.canvas.view.zoom * 100.))
            .tooltip("适应窗口")
            .small()
            .ghost()
            .clicked()
        {
            self.fit();
        }
        if tool(ui, "放大画布", Icon::Plus, true) {
            self.stage.navigation.zoom(center, 1.25);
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
        self.stage.navigation = Default::default();
        self.stage.fit = true;
        if let Some([x, y, zoom]) = self.state.current.view {
            self.canvas.view = View { x, y, zoom };
            self.stage.fit = false;
        }
    }

    pub(super) fn auto_fit(&mut self) {
        if !self.stage.navigation.manual && !self.canvas.dragging() {
            self.fit();
        }
    }

    pub(super) fn fit(&mut self) {
        self.stage.navigation = Default::default();
        self.stage.fit = true;
    }
}

#[cfg(test)]
pub(super) fn save_capture(target: &cpui::Offscreen, name: &str, app: &Workbench) -> Result<()> {
    let pixels = target.snapshot();
    if let Some(dir) = std::env::var_os("OD_LAYOUT_CAPTURES") {
        use skia_safe::{EncodedImageFormat, surfaces};
        let mut img =
            surfaces::raster_n32_premul((pixels.width as i32, pixels.height as i32)).unwrap();
        let mut map = img.canvas().peek_pixels().unwrap();
        let rgba = map.color_type() == skia_safe::ColorType::RGBA8888;
        for (p, value) in map
            .bytes_mut()
            .unwrap()
            .chunks_exact_mut(4)
            .zip(&pixels.pixels)
        {
            let [b, g, r, _] = value.to_le_bytes();
            p.copy_from_slice(&if rgba { [r, g, b, 255] } else { [b, g, r, 255] });
        }
        // Offscreen CPUI does not own the native swap chain. Exercise the same scene projection
        // into the reserved viewport for a layout reference, not a hardware composition test.
        if app.panels.settings.is_none()
            && let Some(frame) = &app.stage.frame
        {
            let area = frame.area;
            let canvas = img.canvas();
            canvas.save();
            canvas
                .scale((area.scale, area.scale))
                .translate((area.x, area.y));
            canvas.clip_rect(
                skia_safe::Rect::from_wh(area.width, area.height),
                None,
                false,
            );
            let scene = app.stage.movement.scene(&app.state.scene);
            scene.paint(canvas, frame.state.view, frame.overlay(), frame.dark, None);
            canvas.restore();
        }
        let bytes = img
            .canvas()
            .peek_pixels()
            .unwrap()
            .encode(EncodedImageFormat::PNG, None)
            .unwrap();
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
        app.state.activity = application::Activity::default();
        let mut target = Offscreen::new(width, height, scale).unwrap();
        let mut context = Context::new(if dark { Theme::dark() } else { Theme::light() });
        for _ in 0..3 {
            context.frame(&mut target, &mut app);
        }
        let area = app.stage.frame.as_ref().expect("stage laid out").area;
        save_capture(&target, &format!("ui-{width}"), &app)?;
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

#[cfg(test)]
mod gestures;

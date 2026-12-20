use super::*;
use cpui::{Key, Sizing};
use graphics::{Area, Scene};
use std::sync::Arc;

/// Keep the exact revision on screen while background tasks continue editing.
pub(super) struct Presentation {
    scene: Arc<Scene>,
    revision: u64,
    current: usize,
    pinned: Option<usize>,
    fullscreen: bool,
    last: Option<(Area, usize, Option<usize>)>,
}

impl Workbench {
    pub(super) fn presentation_button(&mut self, ui: &mut Ui<'_>) {
        let scene = &self.state.scene;
        let enabled = scene.board_count() > 0;
        if (ui
            .button("预览")
            .ghost()
            .small()
            .tooltip("打开画布预览 · F5")
            .disabled(!enabled)
            .clicked()
            || ui.take_key(Key::F5))
            && enabled
        {
            let mut chosen = self
                .canvas
                .selected
                .iter()
                .filter_map(|id| scene.board_index(id));
            let first = chosen.next().unwrap_or(0);
            let other = chosen.find(|&index| index != first);
            self.presentation = Some(Presentation {
                revision: self.state.preview.unwrap_or(self.state.revision),
                scene: scene.clone(),
                current: other.unwrap_or(first),
                pinned: other.map(|_| first),
                fullscreen: false,
                last: None,
            });
            self.canvas.cancel();
            self.cancel_movement(ui);
            ui.request_repaint();
        }
    }

    pub(super) fn present_boards(&mut self, ui: &mut Ui<'_>) {
        let Some(p) = self.presentation.as_mut() else {
            return;
        };
        let exit = p.controls(ui);
        if let Err(err) = p.paint(ui, &mut self.stage) {
            self.notice = format!("无法显示演示：{err}");
        } else if !exit {
            return;
        }
        self.exit_presentation(ui);
    }

    pub(super) fn exit_presentation(&mut self, ui: &mut Ui<'_>) {
        if self.presentation.take().is_some_and(|p| p.fullscreen) {
            ui.set_fullscreen(false);
        }
        self.stage.invalidate();
        ui.request_repaint();
    }
}

impl Presentation {
    fn advance(&mut self, step: isize) {
        let n = self.scene.board_count() as isize;
        self.current = (self.current as isize + step).rem_euclid(n) as usize;
        if self.pinned == Some(self.current) {
            self.current = (self.current as isize + step).rem_euclid(n) as usize;
        }
    }

    fn toggle_compare(&mut self) {
        if self.pinned.take().is_none() && self.scene.board_count() > 1 {
            self.pinned = Some(self.current);
            self.advance(1);
        }
    }

    fn controls(&mut self, ui: &mut Ui<'_>) -> bool {
        let mut exit = ui.take_key(Key::Escape) || ui.input().cancel;
        if ui.take_key(Key::Left) {
            self.advance(-1);
        }
        if ui.take_key(Key::Right) {
            self.advance(1);
        }
        let mut toggle = ui.take_key(Key::F11);
        if self.fullscreen {
            toggle |= exit;
            exit = false;
        } else {
            ui.row()
                .w_fill()
                .h(46)
                .px(12)
                .gap(8)
                .items_center()
                .children(|ui| {
                    exit |= ui.button("返回 · Esc").small().ghost().clicked();
                    ui.text(format!("v{}", self.revision)).text_sm().muted();
                    self.navigation(ui);
                    let full = ui.button("全屏").small().response();
                    ui.tooltip_with(&full, "F11 · 按 Esc 或单击退出全屏")
                        .side(cpui::Side::Left)
                        .align(cpui::Align::Center);
                    toggle |= full.clicked();
                });
        }
        if toggle && !exit {
            self.fullscreen = !self.fullscreen;
            ui.set_fullscreen(self.fullscreen);
            ui.request_repaint();
        }
        exit
    }

    fn navigation(&mut self, ui: &mut Ui<'_>) {
        let total = self.scene.board_count();
        let name = self.scene.board_name(self.current).unwrap_or_default();
        let label = if let Some(left) = self.pinned {
            format!(
                "{}  /  {name}",
                self.scene.board_name(left).unwrap_or_default()
            )
        } else {
            name.into()
        };
        ui.text(label).truncate();
        ui.spacer();
        let disabled = total <= 1 + usize::from(self.pinned.is_some());
        if ui.button("←").ghost().small().disabled(disabled).clicked() {
            self.advance(-1);
        }
        ui.text(format!("{} / {total}", self.current + 1)).text_sm();
        if ui.button("→").ghost().small().disabled(disabled).clicked() {
            self.advance(1);
        }
        let label = if self.pinned.is_some() {
            "取消对比"
        } else {
            "并排对比"
        };
        if ui
            .button(label)
            .small()
            .outline()
            .disabled(total < 2)
            .clicked()
        {
            self.toggle_compare();
        }
    }

    fn paint(&mut self, ui: &mut Ui<'_>, stage: &mut Stage) -> Result<()> {
        let r = ui
            .canvas(Sizing::FILL, Sizing::FILL)
            .track_pointer()
            .paint(|_| {});
        if self.fullscreen && r.clicked() {
            self.fullscreen = false;
            ui.set_fullscreen(false);
            ui.request_repaint();
        }
        let rect = r.rect();
        if rect.w < 1. || rect.h < 1. {
            ui.request_repaint();
            return Ok(());
        }
        let area = Area {
            x: rect.x,
            y: rect.y,
            width: rect.w,
            height: rect.h,
            scale: ui.scale_factor(),
        };
        let frame = (area, self.current, self.pinned);
        if self.last != Some(frame) {
            stage.init(ui)?;
            if let Some(display) = &mut stage.display {
                if !frame_ready(ui, display)? {
                    return Ok(());
                }
                display.present(area, |c| {
                    self.scene
                        .present_boards(c, (rect.w, rect.h), self.current, self.pinned)
                })?;
                display.set_visible(true)?;
            }
            self.last = Some(frame);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comparison_skips_pinned_board_and_preserves_its_revision() -> Result<()> {
        let data = tempfile::tempdir()?;
        let mut host = Host::open(data.path())?;
        for base in 0..3 {
            let selection = Selection {
                base,
                design: host.snapshot()?.current.design,
                ids: vec![],
            };
            host.handle(Command::Change(selection, Action::Artboard))?;
        }
        let snapshot = host.snapshot()?;
        let mut p = Presentation {
            scene: snapshot.scene,
            revision: snapshot.revision,
            current: 1,
            pinned: None,
            fullscreen: false,
            last: None,
        };
        p.toggle_compare();
        host.handle(Command::Undo)?;
        assert_eq!(host.snapshot()?.scene.board_count(), 2);
        assert_eq!(p.revision, 3);
        assert_eq!((p.current, p.pinned), (2, Some(1)));
        p.advance(-1);
        assert_eq!(p.current, 0);
        p.advance(1);
        assert_eq!(p.current, 2);
        p.toggle_compare();
        p.advance(-1);
        assert_eq!((p.current, p.pinned), (1, None));
        Ok(())
    }
}

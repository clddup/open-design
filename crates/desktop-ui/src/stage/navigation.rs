use super::*;
use canvas::Point;
use cpui::CursorIcon;

#[derive(Default)]
pub(super) struct Navigation {
    pub(super) manual: bool,
    middle: Option<Point>,
    zoom: Option<Zoom>,
}

struct Zoom {
    anchor: Point,
    remaining: f32,
    last: Instant,
}

impl Navigation {
    fn stop(&mut self) {
        self.zoom = None;
    }

    pub(super) fn zoom(&mut self, anchor: Point, factor: f32) {
        let z = self.zoom.get_or_insert_with(|| Zoom {
            anchor,
            remaining: 0.,
            last: Instant::now(),
        });
        z.anchor = anchor;
        z.remaining = (z.remaining + factor.ln()).clamp(-2., 2.);
    }

    fn animate(&mut self, ui: &mut Ui<'_>, view: &mut View) {
        let Some(z) = &mut self.zoom else { return };
        let now = Instant::now();
        let dt = now.duration_since(z.last).as_secs_f32().max(1. / 240.);
        z.last = now;
        // Ease in log space so both directions preserve the same cursor anchor.
        let tail = z.remaining * (-dt / 0.026).exp();
        if tail.abs() < 0.002 || dt >= 0.1 {
            view.zoom_at(z.anchor, z.remaining.exp());
            self.stop();
        } else {
            view.zoom_at(z.anchor, (z.remaining - tail).exp());
            z.remaining = tail;
            ui.request_repaint();
        }
    }
}

impl Workbench {
    pub(super) fn navigate(&mut self, ui: &mut Ui<'_>, r: &cpui::Response) -> bool {
        let nav = &mut self.stage.navigation;
        let pinch = ui.pinch_on(r);
        let input = ui.input();
        if input.cancel || !input.middle_down && !input.middle_released {
            nav.middle = None;
        }
        if self.canvas.dragging() || input.pressed {
            nav.stop();
            if self.canvas.panning() {
                ui.set_cursor(CursorIcon::Grabbing);
            }
            return false;
        }
        let view = &mut self.canvas.view;
        if input.middle_pressed && r.hovered() {
            nav.middle = input.pointer;
            nav.stop();
        }
        if let Some(last) = nav.middle {
            if let Some(at) = input.pointer {
                view.x += at.0 - last.0;
                view.y += at.1 - last.1;
                nav.middle = Some(at);
            }
            if input.middle_released {
                nav.middle = None;
            }
            ui.set_cursor(CursorIcon::Grabbing);
            return true;
        }
        if let Some(pinch) = pinch {
            nav.stop();
            view.zoom_at(pinch.center, pinch.factor);
        } else if r.hovered() {
            nav.scroll(input, r.rect(), view);
            if self.canvas.hand {
                ui.set_cursor(CursorIcon::Grab);
            }
        }
        nav.animate(ui, view);
        false
    }
}

impl Navigation {
    fn scroll(&mut self, input: &cpui::Input, bounds: cpui::Rect, view: &mut View) {
        if input.scroll_notches
            && input.scroll != 0.
            && let Some((x, y)) = input.pointer
        {
            let anchor = (x - bounds.x, y - bounds.y);
            self.zoom(anchor, (-input.scroll * 0.0035).clamp(-1., 1.).exp());
        } else if input.scroll != 0. || input.scroll_x != 0. {
            self.stop();
            view.x -= input.scroll_x;
            view.y -= input.scroll;
        }
    }
}

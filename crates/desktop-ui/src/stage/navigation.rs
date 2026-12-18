use super::*;
use canvas::Point;
use cpui::CursorIcon;

#[derive(Default)]
pub(super) struct Navigation {
    pub(super) manual: bool,
    pub(super) space: bool,
    middle: Option<Point>,
    motion: Option<(Motion, Instant)>,
}

enum Motion {
    Scroll(Point),
    Zoom { anchor: Point, log: f32 },
}

impl Navigation {
    pub(super) fn zoom(&mut self, anchor: Point, factor: f32) {
        let (remaining, last) = match self.motion {
            Some((Motion::Zoom { log, .. }, last)) => (log, last),
            _ => (0., Instant::now()),
        };
        let log = (remaining + factor.ln()).clamp(-2., 2.);
        self.motion = Some((Motion::Zoom { anchor, log }, last));
    }

    fn scroll(&mut self, input: &cpui::Input, view: &mut View) {
        let (x, y) = (input.scroll_x, input.scroll);
        if (x, y) == (0., 0.) {
            return;
        }
        // CPUI routes Shift + wheel into scroll_x. Precise deltas already have OS inertia.
        if !input.scroll_notches {
            self.motion = None;
            view.x -= x;
            view.y -= y;
            return;
        }
        let ((dx, dy), last) = match self.motion {
            Some((Motion::Scroll(delta), last)) => (delta, last),
            _ => ((0., 0.), Instant::now()),
        };
        self.motion = Some((Motion::Scroll((dx - x, dy - y)), last));
    }

    fn animate(&mut self, ui: &mut Ui<'_>, view: &mut View) {
        let Some((motion, last)) = self.motion.take() else {
            return;
        };
        let now = Instant::now();
        let dt = now.duration_since(last).as_secs_f32().max(1. / 240.);
        let tail = if dt >= 0.1 { 0. } else { (-dt / 0.026).exp() };
        let next = match motion {
            Motion::Scroll((dx, dy)) => {
                let (mut x, mut y) = (dx * tail, dy * tail);
                if x.hypot(y) < 0.1 {
                    (x, y) = (0., 0.);
                }
                view.x += dx - x;
                view.y += dy - y;
                ((x, y) != (0., 0.)).then_some(Motion::Scroll((x, y)))
            }
            Motion::Zoom { anchor, log } => {
                let mut remaining = log * tail;
                if remaining.abs() < 0.002 {
                    remaining = 0.;
                }
                view.zoom_at(anchor, (log - remaining).exp());
                (remaining != 0.).then_some(Motion::Zoom {
                    anchor,
                    log: remaining,
                })
            }
        };
        if let Some(next) = next {
            self.motion = Some((next, now));
            ui.request_repaint();
        }
    }

    fn middle_drag(&mut self, input: &cpui::Input, hovered: bool, view: &mut View) -> bool {
        if input.cancel || !input.middle_down && !input.middle_released {
            self.middle = None;
            return false;
        }
        if input.middle_pressed && hovered {
            self.middle = input.pointer;
            self.motion = None;
        }
        let Some(last) = self.middle else {
            return false;
        };
        if let Some(at) = input.pointer {
            view.x += at.0 - last.0;
            view.y += at.1 - last.1;
            self.middle = Some(at);
        }
        if input.middle_released {
            self.middle = None;
        }
        true
    }
}

impl Workbench {
    pub(super) fn navigate(&mut self, ui: &mut Ui<'_>, r: &cpui::Response) -> bool {
        let nav = &mut self.stage.navigation;
        let pinch = ui.pinch_on(r);
        let input = ui.input();
        let starting = input.pressed && r.pressed();
        nav.space = (r.hovered() || starting)
            && input.preedit.is_empty()
            && (input.keys.contains(&Key::Space) || (starting || nav.space) && space_down());
        if self.canvas.dragging() || input.pressed || input.cancel {
            nav.motion = None;
            nav.middle = None;
            if self.canvas.panning() || starting && (self.canvas.hand || nav.space) {
                ui.set_cursor(CursorIcon::Grabbing);
            }
            return false;
        }
        let view = &mut self.canvas.view;
        if nav.middle_drag(input, r.hovered(), view) {
            ui.set_cursor(CursorIcon::Grabbing);
            return true;
        }
        // pinch_on also converts Command/Ctrl + wheel to a canvas-local pinch.
        if let Some(pinch) = pinch {
            if input.scroll_notches {
                nav.zoom(pinch.center, pinch.factor);
            } else {
                nav.motion = None;
                view.zoom_at(pinch.center, pinch.factor);
            }
        } else if r.hovered() {
            nav.scroll(input, view);
            if nav.space {
                ui.request_repaint_after(Duration::from_millis(32));
            }
            if self.canvas.hand || nav.space {
                ui.set_cursor(CursorIcon::Grab);
            }
        }
        nav.animate(ui, view);
        false
    }
}

// CPUI exposes Space presses but not key-up. Only check the hand modifier during
// a canvas press or while showing the temporary hand cursor.
#[cfg(all(target_os = "macos", not(test)))]
fn space_down() -> bool {
    use objc2_core_graphics::{CGEventSource, CGEventSourceStateID};
    const SPACE: u16 = 0x31;
    CGEventSource::key_state(CGEventSourceStateID::CombinedSessionState, SPACE)
}

#[cfg(all(windows, not(test)))]
fn space_down() -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_SPACE};
    // SAFETY: VK_SPACE is a valid virtual key and this runs on the window thread.
    unsafe { GetKeyState(i32::from(VK_SPACE.0)) < 0 }
}

#[cfg(any(test, not(any(target_os = "macos", windows))))]
fn space_down() -> bool {
    false
}

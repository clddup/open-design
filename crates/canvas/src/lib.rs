use graphics::{Scene, View};

pub type Point = (f32, f32);
#[derive(Default, Debug, Clone, PartialEq)]
pub struct Canvas {
    pub view: View,
    pub selected: Vec<String>,
    pub hand: bool,
    gesture: Option<Gesture>,
}

#[derive(Debug, Clone, PartialEq)]
struct Gesture {
    kind: Kind,
    start: Point,
    offset: Point,
    origin: Point,
}

#[derive(Debug, Clone, PartialEq)]
enum Kind {
    Pan,
    Move,
    Marquee,
}

impl Canvas {
    pub fn begin(&mut self, scene: &Scene, at: Point, extend: bool, can_edit: bool) {
        let world = self.view.world(at);
        let kind = if self.hand {
            Kind::Pan
        } else if let Some(id) = scene.hit(world) {
            let selected = self.selected.iter().any(|v| v == id);
            if !extend && !selected {
                self.selected.clear();
            }
            if extend && selected {
                self.selected.retain(|v| v != id);
            } else if !selected {
                self.selected.push(id.into());
            }
            if can_edit { Kind::Move } else { Kind::Pan }
        } else {
            if !extend {
                self.selected.clear();
            }
            Kind::Marquee
        };
        self.gesture = Some(Gesture {
            kind,
            start: at,
            offset: (0., 0.),
            origin: (self.view.x, self.view.y),
        });
    }

    pub fn drag(&mut self, at: Point) {
        if let Some(g) = self.gesture.as_mut() {
            g.offset = (at.0 - g.start.0, at.1 - g.start.1);
            if g.kind == Kind::Pan {
                self.view.x = g.origin.0 + g.offset.0;
                self.view.y = g.origin.1 + g.offset.1;
            }
        }
    }

    pub fn delta(&self) -> Point {
        let Some(g) = self.gesture.as_ref() else {
            return (0., 0.);
        };
        if g.kind != Kind::Move || g.offset.0.hypot(g.offset.1) < 3. {
            return (0., 0.);
        }
        (g.offset.0 / self.view.zoom, g.offset.1 / self.view.zoom)
    }

    pub fn marquee(&self) -> Option<[Point; 2]> {
        let g = self.gesture.as_ref()?;
        if g.kind != Kind::Marquee {
            return None;
        }
        Some([
            self.view.world(g.start),
            self.view
                .world((g.start.0 + g.offset.0, g.start.1 + g.offset.1)),
        ])
    }

    pub fn finish(&mut self, scene: &Scene) -> Option<Point> {
        let delta = self.delta();
        if let Some(range) = self.marquee() {
            for id in scene.inside(range) {
                if !self.selected.contains(id) {
                    self.selected.push(id.clone());
                }
            }
        }
        self.gesture = None;
        (delta != (0., 0.) && !self.selected.is_empty()).then_some(delta)
    }

    pub fn cancel(&mut self) {
        self.gesture = None;
    }
    pub fn dragging(&self) -> bool {
        self.gesture.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn zoom_preserves_anchor_and_cancel_never_moves_object() {
        let mut state = Canvas::default();
        let anchor = (96., 91.);
        state.view.zoom_at(anchor, 2.);
        assert_eq!(state.view.world(anchor), anchor);
        let scene = Scene::new(&design_core::Document::default()).unwrap();
        state.begin(&scene, anchor, false, true);
        state.drag((105., 120.));
        assert_eq!(state.marquee().unwrap()[1], (100.5, 105.5));
        state.cancel();
        assert_eq!(state.finish(&scene), None);
    }
}

use graphics::{Scene, Snap, View};

pub type Point = (f32, f32);
#[derive(Default, Debug, Clone, PartialEq)]
pub struct Canvas {
    pub view: View,
    pub selected: Vec<String>,
    pub hand: bool,
    pub pointing: bool,
    pub region: Option<[Point; 2]>,
    gesture: Option<Gesture>,
}

#[derive(Debug, Clone, PartialEq)]
struct Gesture {
    kind: Kind,
    start: Point,
    offset: Point,
    origin: Point,
    snap: Option<Snap>,
}

#[derive(Debug, Clone, PartialEq)]
enum Kind {
    Background,
    Pan,
    Move,
    Marquee,
    Region,
}

impl Canvas {
    pub fn begin(&mut self, scene: &Scene, at: Point, extend: bool, can_edit: bool) {
        let world = self.view.world(at);
        let kind = if self.pointing {
            self.selected.clear();
            Kind::Region
        } else if self.hand {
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
        } else if extend {
            Kind::Marquee
        } else {
            Kind::Background
        };
        if !matches!(kind, Kind::Pan | Kind::Background) {
            self.region = None;
        }
        self.start(kind, at);
    }

    pub fn begin_pan(&mut self, at: Point) {
        self.start(Kind::Pan, at);
    }

    fn start(&mut self, kind: Kind, at: Point) {
        self.gesture = Some(Gesture {
            kind,
            start: at,
            offset: (0., 0.),
            origin: (self.view.x, self.view.y),
            snap: None,
        });
    }

    pub fn drag(&mut self, scene: &Scene, at: Point) {
        if let Some(g) = self.gesture.as_mut() {
            let offset = (at.0 - g.start.0, at.1 - g.start.1);
            if g.offset == offset {
                return;
            }
            g.offset = offset;
            if g.kind == Kind::Move {
                let z = self.view.zoom;
                g.snap = (offset.0.hypot(offset.1) >= 3. && !self.selected.is_empty())
                    .then(|| scene.snap(&self.selected, (offset.0 / z, offset.1 / z), 4. / z));
            }
            if g.kind == Kind::Background && g.offset.0.hypot(g.offset.1) >= 3. {
                g.kind = Kind::Pan;
            }
            if g.kind == Kind::Pan {
                self.view.x = g.origin.0 + g.offset.0;
                self.view.y = g.origin.1 + g.offset.1;
            }
        }
    }

    pub fn delta(&self) -> Point {
        self.snap().map_or((0., 0.), |s| s.delta)
    }

    pub fn snap(&self) -> Option<&Snap> {
        self.gesture
            .as_ref()?
            .snap
            .as_ref()
            .filter(|s| s.delta != (0., 0.))
    }

    pub fn marquee(&self) -> Option<[Point; 2]> {
        let Some(g) = self.gesture.as_ref() else {
            return self.region;
        };
        if !matches!(g.kind, Kind::Marquee | Kind::Region) {
            return self.region;
        }
        Some([
            self.view.world(g.start),
            self.view
                .world((g.start.0 + g.offset.0, g.start.1 + g.offset.1)),
        ])
    }

    pub fn finish(&mut self, scene: &Scene) -> Option<Point> {
        let delta = self.delta();
        if self
            .gesture
            .as_ref()
            .is_some_and(|g| g.kind == Kind::Background)
        {
            self.selected.clear();
            self.region = None;
        } else if self
            .gesture
            .as_ref()
            .is_some_and(|g| g.kind == Kind::Region)
        {
            self.region = self.marquee().filter(|[(x, y), (u, v)]| {
                (x - u).abs() * self.view.zoom >= 3. && (y - v).abs() * self.view.zoom >= 3.
            });
            self.pointing = false;
        } else if self
            .gesture
            .as_ref()
            .is_some_and(|g| g.kind == Kind::Marquee)
            && let Some(range) = self.marquee()
        {
            let selected: std::collections::HashSet<_> = self.selected.iter().collect();
            let added: Vec<_> = scene
                .inside(range)
                .filter(|id| !selected.contains(id))
                .cloned()
                .collect();
            self.selected.extend(added);
        }
        self.gesture = None;
        (delta != (0., 0.) && !self.selected.is_empty()).then_some(delta)
    }

    pub fn cancel(&mut self) {
        self.gesture = None;
        self.pointing = false;
        self.region = None;
    }

    pub fn region_xywh(&self) -> Option<[f32; 4]> {
        self.region
            .map(|[(x, y), (u, v)]| [x.min(u), y.min(v), (x - u).abs(), (y - v).abs()])
    }

    pub fn dragging(&self) -> bool {
        self.gesture.is_some()
    }

    pub fn panning(&self) -> bool {
        self.gesture.as_ref().is_some_and(|g| g.kind == Kind::Pan)
    }

    pub fn translating(&self) -> bool {
        self.gesture.as_ref().is_some_and(|g| g.kind == Kind::Move)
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
        state.begin(&scene, anchor, true, true);
        state.drag(&scene, (105., 120.));
        assert_eq!(state.marquee().unwrap()[1], (100.5, 105.5));
        state.cancel();
        assert_eq!(state.finish(&scene), None);
    }

    #[test]
    fn pointing_keeps_empty_space_as_context_not_a_write_selection() {
        let scene = Scene::new(&design_core::Document::default()).unwrap();
        let mut state = Canvas {
            pointing: true,
            selected: vec!["prior".into()],
            ..Default::default()
        };
        state.view.zoom_at((0., 0.), 2.);
        state.begin(&scene, (110., 200.), false, true);
        state.drag(&scene, (10., 40.));
        assert_eq!(state.finish(&scene), None);
        assert!(state.selected.is_empty());
        assert_eq!(state.region_xywh(), Some([5., 20., 50., 80.]));
        state.cancel();
        assert!(state.region.is_none());
    }
}

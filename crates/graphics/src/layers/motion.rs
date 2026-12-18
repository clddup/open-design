//! Display-local texture reuse for moving viewports. Never shared with documents or exports.
use super::*;
use skia_safe::{FilterMode, Image};
use std::sync::Weak;

const MAX_PIXELS: usize = 12 * 1024 * 1024;
const MIN_OBJECTS: usize = 512;

#[derive(Default)]
pub struct MotionCache {
    entries: BTreeMap<String, Entry>,
    reused: u64,
    patched: u64,
}

struct Entry {
    layer: Weak<Layer>,
    texture: Image,
    scale: f32,
}

impl MotionCache {
    pub fn reuses(&self) -> u64 {
        self.reused
    }

    pub fn patches(&self) -> u64 {
        self.patched
    }

    pub fn texture_pixels(&self) -> usize {
        self.entries
            .values()
            .map(|entry| entry.texture.width() as usize * entry.texture.height() as usize)
            .sum()
    }

    fn update(
        &mut self,
        c: &Canvas,
        layer: &Arc<Layer>,
        size: (i32, i32),
        scale: f32,
    ) -> Option<Image> {
        let old = self.entries.remove(&layer.id).filter(|e| e.scale == scale);
        let patch = if let Some(entry) = old {
            if entry.layer.ptr_eq(&Arc::downgrade(layer)) {
                self.reused += 1;
                return Some(entry.texture);
            }
            layer
                .damage
                .as_ref()
                .filter(|(key, _)| entry.layer.ptr_eq(key))
                .map(|(_, area)| (entry.texture, *area))
        } else {
            None
        };
        let patching = patch.is_some();
        let image = layer.record_texture(c, size, scale, patch)?;
        self.patched += u64::from(patching);
        Some(image)
    }

    pub(crate) fn draw(&mut self, scene: &Scene, c: &Canvas) {
        let scale = c.local_to_device_as_3x3().scale_x().ceil().max(1.);
        let mut next = BTreeMap::new();
        let mut budget = MAX_PIXELS;
        for layer in &scene.layers {
            let Some((w, h)) = layer.cache_size(scale, budget) else {
                c.draw_picture(&layer.picture, None, None);
                continue;
            };
            let Some(texture) = self.update(c, layer, (w, h), scale) else {
                c.draw_picture(&layer.picture, None, None);
                continue;
            };
            budget -= w as usize * h as usize;
            let b = layer.bounds;
            let count = c.save();
            c.clip_rect(b, None, false);
            c.translate((b.left, b.top));
            c.scale((1. / scale, 1. / scale));
            c.draw_image_with_sampling_options(&texture, (0., 0.), FilterMode::Linear, None);
            c.restore_to_count(count);
            next.insert(
                layer.id.clone(),
                Entry {
                    layer: Arc::downgrade(layer),
                    texture,
                    scale,
                },
            );
        }
        self.entries = next;
    }
}

impl Layer {
    pub(super) fn damage_after(
        &self,
        old: &Arc<Layer>,
        doc: &Document,
    ) -> Option<(Weak<Layer>, Rect)> {
        if !self.cacheable || self.bounds != old.bounds || self.hits.len() < MIN_OBJECTS {
            return None;
        }
        let ids = doc.board_changes(&self.id, &old.key)?;
        let mut region = Rect::default();
        for hit in self.hits.iter().chain(&old.hits) {
            if ids.contains(&hit.id) {
                // A shadow or blur may affect pixels outside the geometric bounds.
                if hit.filtered || hit.parent.is_none() {
                    return None;
                }
                region.join(hit.bounds);
            }
        }
        region.outset((2., 2.));
        Some((Arc::downgrade(old), region))
    }

    fn cache_size(&self, scale: f32, budget: usize) -> Option<(i32, i32)> {
        if !self.cacheable || self.hits.len() < MIN_OBJECTS {
            return None;
        }
        let w = (self.bounds.width() * scale).ceil() as i32;
        let h = (self.bounds.height() * scale).ceil() as i32;
        ((1..=4096).contains(&w) && (1..=4096).contains(&h) && w as usize * h as usize <= budget)
            .then_some((w, h))
    }

    fn record_texture(
        &self,
        c: &Canvas,
        (w, h): (i32, i32),
        scale: f32,
        patch: Option<(Image, Rect)>,
    ) -> Option<Image> {
        let info = c.image_info().with_dimensions((w, h));
        let mut surface = c.new_surface(&info, None)?;
        let canvas = surface.canvas();
        if let Some((image, _)) = &patch {
            canvas.draw_image(image, (0., 0.), None);
        } else {
            canvas.clear(Color::TRANSPARENT);
        }
        canvas.scale((scale, scale));
        canvas.translate((-self.bounds.left, -self.bounds.top));
        if let Some((_, area)) = patch {
            canvas.clip_rect(area, None, false);
        }
        canvas.draw_picture(&self.picture, None, None);
        let image = surface.image_snapshot();
        (cfg!(test) || image.is_texture_backed()).then_some(image)
    }
}

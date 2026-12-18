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

    pub fn texture_pixels(&self) -> usize {
        self.entries
            .values()
            .map(|entry| entry.texture.width() as usize * entry.texture.height() as usize)
            .sum()
    }

    pub(crate) fn draw(&mut self, scene: &Scene, c: &Canvas) {
        let scale = c.local_to_device_as_3x3().scale_x().ceil().max(1.);
        self.entries.retain(|_, e| e.layer.strong_count() != 0);
        let mut next = BTreeMap::new();
        let mut budget = MAX_PIXELS;
        for layer in &scene.layers {
            let Some((w, h)) = layer.cache_size(scale, budget) else {
                c.draw_picture(&layer.picture, None, None);
                continue;
            };
            let key = Arc::downgrade(layer);
            let previous = self
                .entries
                .remove(&layer.id)
                .filter(|e| e.layer.ptr_eq(&key) && e.scale == scale);
            let texture = if let Some(entry) = previous {
                self.reused += 1;
                entry.texture
            } else if let Some(image) = layer.record_texture(c, w, h, scale) {
                image
            } else {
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
                    layer: key,
                    texture,
                    scale,
                },
            );
        }
        self.entries = next;
    }
}

impl Layer {
    fn cache_size(&self, scale: f32, budget: usize) -> Option<(i32, i32)> {
        if !self.cacheable || self.hits.len() < MIN_OBJECTS {
            return None;
        }
        let w = (self.bounds.width() * scale).ceil() as i32;
        let h = (self.bounds.height() * scale).ceil() as i32;
        ((1..=4096).contains(&w) && (1..=4096).contains(&h) && w as usize * h as usize <= budget)
            .then_some((w, h))
    }

    fn record_texture(&self, c: &Canvas, w: i32, h: i32, scale: f32) -> Option<Image> {
        let info = c.image_info().with_dimensions((w, h));
        let mut surface = c.new_surface(&info, None)?;
        let canvas = surface.canvas();
        canvas.clear(Color::TRANSPARENT);
        canvas.scale((scale, scale));
        canvas.translate((-self.bounds.left, -self.bounds.top));
        canvas.draw_picture(&self.picture, None, None);
        let image = surface.image_snapshot();
        (cfg!(test) || image.is_texture_backed()).then_some(image)
    }
}

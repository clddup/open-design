//! Cache only immutable artboard recordings. Scope-limited reads never borrow the editor cache.
mod motion;
mod proof;
use super::*;
use design_core::BoardKey;
pub use motion::MotionCache;
pub use proof::LOGO_SIZES;

pub(super) struct Layer {
    id: String,
    key: BoardKey,
    bounds: Rect,
    picture: Picture,
    cacheable: bool,
    damage: Option<(std::sync::Weak<Layer>, Rect)>,
    pub(super) hits: Vec<Arc<Hit>>,
    overflow: Vec<String>,
}

impl Scene {
    pub fn for_board(
        doc: &Document,
        board: Option<&str>,
        load: impl FnMut(&str) -> Result<Vec<u8>>,
    ) -> Result<Self> {
        Self::build(doc, board, &[], load)
    }

    pub fn updated(
        &self,
        doc: &Document,
        load: impl FnMut(&str) -> Result<Vec<u8>>,
    ) -> Result<Self> {
        Self::build(doc, None, &self.layers, load)
    }

    fn build(
        doc: &Document,
        board: Option<&str>,
        previous: &[Arc<Layer>],
        mut load: impl FnMut(&str) -> Result<Vec<u8>>,
    ) -> Result<Self> {
        let cached: BTreeMap<_, _> = previous.iter().map(|l| (&l.id, l)).collect();
        let mut roots: Vec<_> = doc
            .boards()
            .filter(|(n, _)| board.is_none_or(|id| n.id == id))
            .collect();
        roots.sort_by_key(|(n, _)| n.z);
        let mut layers = Vec::with_capacity(roots.len());
        let mut resources = Resources::default();
        for (n, key) in roots {
            if let Some(layer) = cached.get(&n.id).filter(|l| l.key == key) {
                layers.push(Arc::clone(layer));
            } else {
                let mut layer = resources.record(doc, n, key, &mut load)?;
                if let Some(old) = cached.get(&n.id) {
                    layer.damage = layer.damage_after(old, doc);
                }
                layers.push(Arc::new(layer));
            }
        }
        Ok(Self::assemble(layers))
    }

    fn assemble(layers: Vec<Arc<Layer>>) -> Self {
        let mut bounds = Rect::default();
        let mut hits = Vec::new();
        let mut overflow = Vec::new();
        for layer in &layers {
            bounds.join(layer.bounds);
            hits.extend(layer.hits.iter().cloned());
            overflow.extend(layer.overflow.iter().cloned());
        }
        if bounds.is_empty() {
            bounds = Rect::from_wh(1., 1.);
        }
        Self {
            layers,
            bounds,
            spatial: spatial::Index::matching(&hits, |hit| !hit.id.contains('/')),
            coverage: Default::default(),
            contrast: Default::default(),
            by_id: hits
                .iter()
                .enumerate()
                .map(|(i, h)| (h.id.clone(), i))
                .collect(),
            hits,
            overflow,
        }
    }

    pub(super) fn draw_layers(&self, c: &Canvas) {
        for layer in &self.layers {
            c.draw_picture(&layer.picture, None, None);
        }
    }
}

#[derive(Default)]
struct Resources {
    images: BTreeMap<String, skia_safe::Image>,
    fonts: Option<FontCollection>,
}

impl Resources {
    fn children<'a>(
        &mut self,
        doc: &'a Document,
        id: &'a str,
        load: &mut impl FnMut(&str) -> Result<Vec<u8>>,
    ) -> Result<Children<'a>> {
        let mut children = Children::new();
        for node in doc.rendered(Some(id)) {
            if let Content::Image { asset, .. } = &node.content
                && !self.images.contains_key(asset)
            {
                self.images
                    .insert(asset.clone(), paint::decode(&load(asset)?)?);
            }
            children
                .entry(node.parent.as_deref())
                .or_default()
                .push(node);
        }
        for list in children.values_mut() {
            list.sort_by_key(|node| node.z);
        }
        Ok(children)
    }

    fn record(
        &mut self,
        doc: &Document,
        root: &Node,
        key: BoardKey,
        load: &mut impl FnMut(&str) -> Result<Vec<u8>>,
    ) -> Result<Layer> {
        let children = self.children(doc, &root.id, load)?;
        self.record_children(root, key, children)
    }

    fn record_children(
        &mut self,
        root: &Node,
        key: BoardKey,
        children: Children<'_>,
    ) -> Result<Layer> {
        let bounds = scene_bounds(&children);
        let fonts = self.fonts.get_or_insert_with(typography::fonts);
        let mut recorder = PictureRecorder::new();
        let mut hits = Vec::new();
        let mut overflow = Vec::new();
        let mut painter = Painter {
            canvas: recorder.begin_recording(bounds, true),
            fonts: fonts.clone(),
            children,
            images: &self.images,
            hits: &mut hits,
            overflow: &mut overflow,
        };
        painter.branch(None, bounds, None, skia_safe::Matrix::default())?;
        let picture = recorder
            .finish_recording_as_picture(None)
            .context("record board")?;
        Ok(Layer {
            id: root.id.clone(),
            damage: None,
            cacheable: matches!(root.content, Content::Artboard)
                && root.fill.len() == 7
                && root.radius == 0.
                && root.appearance == design_core::Appearance::default(),
            key,
            bounds,
            picture,
            hits,
            overflow,
        })
    }
}

impl Scene {
    pub fn board_count(&self) -> usize {
        self.layers.len()
    }

    pub fn board_id(&self, index: usize) -> Option<&str> {
        self.layers.get(index).map(|l| l.id.as_str())
    }

    pub fn board_name(&self, index: usize) -> Option<&str> {
        self.name(&self.layers.get(index)?.id)
    }

    fn owner_board(&self, id: &str) -> Option<&str> {
        let mut root = self.object(id)?;
        while let Some(parent) = root.parent.as_deref() {
            root = parent;
        }
        Some(&root.id)
    }

    pub fn board_index(&self, id: &str) -> Option<usize> {
        let root = self.owner_board(id)?;
        self.layers.iter().position(|layer| layer.id == root)
    }

    pub fn common_board(&self, ids: &[String]) -> Option<&str> {
        let (first, rest) = ids.split_first()?;
        let board = self.owner_board(first)?;
        rest.iter()
            .all(|id| self.owner_board(id) == Some(board))
            .then_some(board)
    }

    /// Use recording identity, not sampled edit IDs. A master edit can also
    /// rebuild other boards, and removing a child leaves no current hit.
    pub fn single_updated_board(&self, previous: &Scene) -> Option<&str> {
        if self.layers.len() < 2 || self.layers.len() < previous.layers.len() {
            return None;
        }
        let mut old: BTreeMap<_, _> = previous.layers.iter().map(|l| (&l.id, l)).collect();
        let mut changed = None;
        for layer in &self.layers {
            if old.remove(&layer.id).is_some_and(|l| Arc::ptr_eq(l, layer)) {
                continue;
            }
            if changed.replace(layer.id.as_str()).is_some() {
                return None;
            }
        }
        changed.filter(|_| old.is_empty())
    }

    fn export_layer(&self, id: &str) -> Result<&Layer> {
        self.layers
            .iter()
            .find(|layer| layer.id == id)
            .map(Arc::as_ref)
            .context("找不到要导出的画板，请重新选择")
    }

    pub fn board_png(&self, id: &str, max_edge: u32) -> Result<Vec<u8>> {
        let layer = self.export_layer(id)?;
        Self::raster(layer.bounds, max_edge, |c| layer.draw_clipped(c))
    }

    pub fn board_crop(&self, id: &str, area: [f32; 4], max_edge: u32) -> Result<Vec<u8>> {
        Self::validate_region(area)?;
        let [x, y, w, h] = area;
        let layer = self.export_layer(id)?;
        Self::raster(Rect::from_xywh(x, y, w, h), max_edge, |c| {
            layer.draw_clipped(c)
        })
    }

    pub fn board_svg(&self, id: &str) -> Result<Vec<u8>> {
        let layer = self.export_layer(id)?;
        Ok(Self::vector(layer.bounds, |c| {
            c.translate((-layer.bounds.left, -layer.bounds.top));
            layer.draw_clipped(c);
        }))
    }

    fn review_target(&self, id: &str) -> Result<(Rect, &Picture)> {
        let b = self
            .object(id)
            .context("review target is not visible")?
            .bounds;
        let area = [b.left, b.top, b.width(), b.height()];
        Self::validate_region(area)?;
        let index = self.board_index(id).context("missing artboard")?;
        Ok((b, &self.layers[index].picture))
    }

    /// Crop in the object's own board, keeping sibling occlusion but not other boards.
    pub fn object_preview(&self, id: &str, max_edge: u32) -> Result<([f32; 4], Vec<u8>)> {
        let (b, picture) = self.review_target(id)?;
        let png = Self::raster(b, max_edge, |c| {
            c.clip_rect(b, None, false);
            c.draw_picture(picture, None, None);
        })?;
        Ok(([b.left, b.top, b.width(), b.height()], png))
    }

    /// Draw directly from isolated recordings, even when artboards overlap in world space.
    pub fn present_boards(
        &self,
        c: &Canvas,
        size: (f32, f32),
        current: usize,
        pinned: Option<usize>,
    ) {
        c.clear(Color::from_rgb(29, 30, 33));
        let (width, height) = size;
        let pane = if pinned.is_some() { width * 0.5 } else { width };
        for (i, index) in pinned.into_iter().chain([current]).enumerate() {
            let Some(layer) = self.layers.get(index) else {
                continue;
            };
            let b = layer.bounds;
            let scale = ((pane - 48.).max(1.) / b.width()).min((height - 48.).max(1.) / b.height());
            let count = c.save();
            c.translate(((i as f32 + 0.5) * pane, height * 0.5));
            c.scale((scale, scale));
            c.translate((-b.center_x(), -b.center_y()));
            layer.draw_clipped(c);
            c.restore_to_count(count);
        }
    }
}

impl Layer {
    fn draw_clipped(&self, canvas: &Canvas) {
        canvas.clip_rect(self.bounds, None, false);
        canvas.draw_picture(&self.picture, None, None);
    }
}

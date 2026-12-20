use super::*;
use std::collections::BTreeSet;

pub struct Selection {
    pub design: String,
    pub base: u64,
    pub ids: Vec<String>,
}

pub enum Action {
    Artboard,
    AddText(String),
    Image(String),
    Move(f32, f32),
    Scale(f32),
    Align,
    Text(String),
    Delete,
    Copy,
}

pub(super) fn fresh() -> String {
    Uuid::new_v4().to_string()
}

impl Host {
    pub(super) fn prepare_change(&self, s: Selection, a: Action) -> Result<(Edit, &'static str)> {
        ensure!(self.preview.is_none(), "历史预览为只读");
        ensure!(s.design == self.current.design, "目标已切换");
        let editor = self.editor();
        ensure!(
            editor.doc.revision() == s.base,
            "设计版本已经变化，请重新选择"
        );
        let refs = if matches!(a, Action::Image(_)) {
            self.store.attachments(&self.current.id)?
        } else {
            Vec::new()
        };
        let (edit, label) = a.build(&editor.doc, &editor.scene, s.ids)?;
        assets::authorize(&editor.doc, &refs, &edit)?;
        Ok((edit, label))
    }

    pub(super) fn send_move(
        &mut self,
        s: Selection,
        delta: (f32, f32),
        reply: std::sync::mpsc::Sender<Result<Arc<Scene>>>,
    ) -> Result<()> {
        if reply.send(self.preview_move(s, delta)).is_err() {
            self.cancel_move();
        }
        Ok(())
    }

    fn preview_move(&mut self, s: Selection, (x, y): (f32, f32)) -> Result<Arc<Scene>> {
        let base = s.base;
        let (edit, _) = self.prepare_change(s, Action::Move(x, y))?;
        let editor = self
            .editors
            .get_mut(&self.current.design)
            .context("作品不可用")?;
        let scene = editor.doc.preview(base, edit, |doc| {
            editor
                .scene
                .updated(doc, |id| self.store.asset(id))
                .map(Arc::new)
        })?;
        editor.movement = Some(scene.clone());
        Ok(scene)
    }

    pub(super) fn cancel_move(&mut self) {
        if let Some(editor) = self.editors.get_mut(&self.current.design) {
            editor.doc.discard_preview();
            editor.movement = None;
        }
    }
}

impl Action {
    pub(super) fn build(
        self,
        doc: &Document,
        scene: &Scene,
        ids: Vec<String>,
    ) -> Result<(Edit, &'static str)> {
        let mut nodes = selection_roots(doc, ids)?;
        let label = match self {
            Self::Artboard => {
                nodes = vec![artboard(doc)];
                "新建画板"
            }
            Self::Image(asset) => {
                place_image(doc, &mut nodes, asset)?;
                "放置图片"
            }
            Self::AddText(text) => {
                nodes = vec![heading(doc, nodes.first(), text)?];
                "添加文字"
            }
            Self::Copy | Self::Delete => return self.subtrees(doc, nodes),
            Self::Align => {
                for n in &mut nodes {
                    detach_position(doc, n)?;
                }
                align_left(&mut nodes)?;
                "左对齐"
            }
            Self::Text(value) => {
                edit_text(scene, &mut nodes, value)?;
                "编辑文字"
            }
            Self::Move(dx, dy) => {
                translate(&mut nodes, doc, scene, (dx, dy))?;
                "移动"
            }
            Self::Scale(factor) => {
                scale(doc, &mut nodes, factor)?;
                "缩放"
            }
        };
        Ok((
            Edit {
                put: nodes,
                remove: vec![],
            },
            label,
        ))
    }

    fn subtrees(&self, doc: &Document, nodes: Vec<Node>) -> Result<(Edit, &'static str)> {
        let ids: BTreeSet<_> = doc
            .subtrees(nodes.iter().map(|n| n.id.as_str()))
            .map(|n| n.id.clone())
            .collect();
        if matches!(self, Self::Delete) {
            return Ok((
                Edit {
                    put: vec![],
                    remove: ids.into_iter().collect(),
                },
                "删除",
            ));
        }
        let names: HashMap<_, _> = ids.iter().map(|id| (id.clone(), fresh())).collect();
        Ok((copy_nodes(doc, &names), "复制"))
    }
}

pub(super) fn copy_nodes(doc: &Document, names: &HashMap<String, String>) -> Edit {
    let ids: BTreeSet<_> = names.keys().collect();
    let mut edit = Edit::default();
    for id in ids {
        let mut n = doc.nodes()[id].clone();
        n.id = names[id].clone();
        n.remap_links(names);
        if let Some(parent) = n.parent.as_ref().and_then(|p| names.get(p)) {
            n.parent = Some(parent.clone());
        } else {
            n.x += if n.parent.is_none() {
                n.width + 48.
            } else {
                16.
            };
            n.z = n.z.saturating_add(1);
        }
        edit.put.push(n);
    }
    edit
}

fn selection_roots(doc: &Document, ids: Vec<String>) -> Result<Vec<Node>> {
    let ids: BTreeSet<_> = ids.into_iter().collect();
    let mut nodes = ids
        .iter()
        .map(|id| doc.nodes().get(id).context("选择已失效").cloned())
        .collect::<Result<Vec<_>>>()?;
    nodes.retain(|n| {
        let mut parent = &n.parent;
        while let Some(id) = parent {
            if ids.contains(id) {
                return false;
            }
            parent = &doc.nodes()[id].parent;
        }
        true
    });
    Ok(nodes)
}

fn place_image(doc: &Document, nodes: &mut Vec<Node>, asset: String) -> Result<()> {
    ensure!(nodes.len() <= 1, "请选择单个目标");
    if let Some(Node {
        content: Content::Image { asset: current, .. },
        ..
    }) = nodes.first_mut()
    {
        *current = asset;
        return Ok(());
    }
    let mut node = heading(doc, nodes.first(), String::new())?;
    node.name = "图片".into();
    node.width = node.width.min(360.);
    node.height = 240.;
    node.content = Content::Image {
        asset,
        fit: design_core::Fit::Cover,
        crop: None,
    };
    *nodes = vec![node];
    Ok(())
}

fn edit_text(scene: &Scene, nodes: &mut [Node], value: String) -> Result<()> {
    let [node] = nodes else {
        anyhow::bail!("请选择一段文字")
    };
    match &mut node.content {
        Content::Text {
            text, typography, ..
        } => {
            if *text != value {
                rebase_spans(&mut typography.spans, text, &value);
                *text = value;
            }
        }
        Content::Instance { overrides, .. } => {
            let (target, _) = scene
                .editable_text(&node.id)
                .context("实例没有唯一可编辑的文字")?;
            if let Some(entry) = overrides.iter_mut().find(|e| e.target == target) {
                entry.text = Some(value);
            } else {
                overrides.push(design_core::Override {
                    target: target.into(),
                    text: Some(value),
                    fill: None,
                });
            }
        }
        _ => anyhow::bail!("请选择文字"),
    }
    Ok(())
}

// The text field submits one replacement, not a stream of cursor operations.
// Only a style covering the whole replaced range can extend to the new text.
fn rebase_spans(spans: &mut Vec<design_core::Span>, old: &str, new: &str) {
    if spans.is_empty() {
        return;
    }
    let prefix = old
        .chars()
        .zip(new.chars())
        .take_while(|(a, b)| a == b)
        .count();
    let old_len = old.chars().count();
    let new_len = new.chars().count();
    let suffix = old
        .chars()
        .rev()
        .zip(new.chars().rev())
        .take(old_len.min(new_len) - prefix)
        .take_while(|(a, b)| a == b)
        .count();
    let old_end = old_len - suffix;
    let new_end = new_len - suffix;
    spans.retain_mut(|span| {
        if span.end <= prefix {
            return true;
        }
        if span.start >= old_end {
            span.start = new_end + (span.start - old_end);
        } else if span.start > prefix {
            span.start = new_end;
        }
        span.end = if span.end >= old_end {
            new_end + (span.end - old_end)
        } else {
            prefix
        };
        span.start < span.end
    });
}

fn scale(doc: &Document, nodes: &mut Vec<Node>, factor: f32) -> Result<()> {
    ensure!(factor.is_finite() && factor > 0., "invalid scale");
    let children: Vec<_> = doc
        .subtrees(nodes.iter().map(|n| n.id.as_str()))
        .skip(nodes.len())
        .collect();
    for child in children {
        let mut node = child.clone();
        node.x *= factor;
        node.y *= factor;
        nodes.push(node);
    }
    nodes.iter_mut().try_for_each(|n| scale_node(n, factor))
}

fn scale_node(n: &mut Node, factor: f32) -> Result<()> {
    n.layout.scale(factor);
    n.width *= factor;
    n.height *= factor;
    n.radius *= factor;
    if let Some(s) = &mut n.appearance.stroke {
        s.width *= factor;
    }
    if let Some(shadow) = &mut n.appearance.shadow {
        shadow.x *= factor;
        shadow.y *= factor;
        shadow.sigma *= factor;
    }
    n.appearance.blur *= factor;
    if let Some(mask) = &mut n.appearance.mask {
        *mask = graphics::scale_path(mask, factor)?;
    }
    if let Some(m) = &mut n.appearance.affine {
        m[4] *= factor;
        m[5] *= factor;
    }
    match &mut n.content {
        Content::Text {
            size, typography, ..
        } => {
            *size *= factor;
            typography.tracking *= factor;
            for s in &mut typography.spans {
                if let Some(size) = &mut s.style.size {
                    *size *= factor;
                }
            }
        }
        Content::Path { d, combine } => {
            *d = graphics::scale_path(d, factor)?;
            for operand in combine {
                operand.d = graphics::scale_path(&operand.d, factor)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn artboard(doc: &Document) -> Node {
    let x = doc
        .nodes()
        .values()
        .filter(|n| n.parent.is_none())
        .map(|n| n.x + n.width + 64.)
        .fold(0., f32::max);
    Node {
        id: fresh(),
        name: "画板".into(),
        x,
        y: 0.,
        width: 960.,
        height: 720.,
        parent: None,
        z: 0,
        radius: 0.,
        fill: "#ffffff".into(),
        layout: Default::default(),
        styles: Default::default(),
        appearance: Default::default(),
        content: Content::Artboard,
    }
}

fn heading(doc: &Document, node: Option<&Node>, text: String) -> Result<Node> {
    let mut board = node
        .or_else(|| doc.nodes().values().find(|n| n.parent.is_none()))
        .context("请先创建画板")?;
    while let Some(id) = &board.parent {
        board = &doc.nodes()[id];
    }
    let count = doc
        .nodes()
        .values()
        .filter(|n| n.parent.as_ref() == Some(&board.id))
        .count();
    Ok(Node {
        id: fresh(),
        name: "文字".into(),
        parent: Some(board.id.clone()),
        x: 24.,
        y: 24. + count as f32 * 60.,
        width: (board.width - 48.).max(1.),
        height: 56.,
        z: 100,
        radius: 0.,
        fill: "#18181b".into(),
        layout: Default::default(),
        styles: Default::default(),
        appearance: Default::default(),
        content: Content::Text {
            text,
            size: 36.,
            bold: true,
            typography: Default::default(),
        },
    })
}

fn align_left(nodes: &mut [Node]) -> Result<()> {
    ensure!(
        nodes.len() >= 2 && nodes.iter().all(|n| n.parent == nodes[0].parent),
        "请选择同一容器中的多个对象"
    );
    let x = nodes.iter().map(|n| n.x).fold(f32::INFINITY, f32::min);
    for n in nodes {
        n.x = x;
    }
    Ok(())
}

fn detach_position(doc: &Document, node: &mut Node) -> Result<()> {
    if !node.layout.absolute
        && node
            .parent
            .as_ref()
            .and_then(|id| doc.resolved(id))
            .is_some_and(|p| p.layout.stack.is_some())
    {
        let visible = doc.resolved(&node.id).context("找不到布局对象")?;
        node.layout.absolute = true;
        node.x = visible.x;
        node.y = visible.y;
        node.width = visible.width;
        node.height = visible.height;
    }
    Ok(())
}

fn translate(
    nodes: &mut [Node],
    doc: &Document,
    scene: &Scene,
    (dx, dy): (f32, f32),
) -> Result<()> {
    for n in nodes {
        detach_position(doc, n)?;
        let (dx, dy) = scene.parent_delta(&n.id, (dx, dy))?;
        n.x += dx;
        n.y += dy;
    }
    Ok(())
}

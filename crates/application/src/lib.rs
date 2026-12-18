//! Serial authority for each document. Clients receive only display data and revision-bound commands.
use anyhow::{Context, Result, ensure};
use design_core::{Content, Document, Edit, Node};
use graphics::Scene;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};
use storage::{Conversation, Message, Store};
use uuid::Uuid;

mod agent;
mod assets;
mod package;
pub use assets::Reference;
mod share;
pub use agent::{Activity, Phase, Progress, Request};
pub use model_gateway::{Effort, ModelOptions, Provider};
pub use share::Access;
mod editing;
pub use editing::{Action, Selection};

fn text_layout(m: &graphics::TextMetrics) -> serde_json::Value {
    serde_json::json!({
        "lines":m.lines,
        "first_baseline":m.first_baseline,
        "unwrapped_width":m.unwrapped_width.ceil(),
        "required_height_at_current_width":m.paragraph_height.max(m.ink_xywh[3]).ceil(),
        "ink_xywh":m.ink_xywh,
        "paint_offset":m.paint_offset
    })
}

pub enum Command {
    Discover {
        provider: Provider,
        endpoint: String,
        key: String,
        reply: std::sync::mpsc::Sender<Result<Vec<String>>>,
    },
    Configure {
        options: ModelOptions,
        provider: String,
        endpoint: String,
        models: String,
        key: String,
    },
    Reference(String, Reference),
    Grant {
        design: String,
        client: String,
        board: Option<String>,
    },
    Revoke(String),
    Mcp(bool),
    Send(Request),
    Redirect(String, Request),
    Stop(String),
    New {
        reuse: bool,
    },
    Switch(String),
    Properties(Conversation),
    View(String, [f32; 3]),
    PreviewMove(
        Selection,
        (f32, f32),
        std::sync::mpsc::Sender<Result<Arc<Scene>>>,
    ),
    CancelMove,
    Change(Selection, Action),
    Undo,
    Redo,
    Preview(Option<u64>),
    Restore(u64),
    Export(PathBuf, Format),
    Import(PathBuf),
}

#[derive(Clone, Copy)]
pub enum Format {
    Png,
    Svg,
    Design,
}

#[derive(Clone)]
pub struct Target {
    conversation: String,
    revision: u64,
    preview: Option<u64>,
}

impl Snapshot {
    pub fn target(&self) -> Target {
        Target {
            conversation: self.current.id.clone(),
            revision: self.revision,
            preview: self.preview,
        }
    }
}

pub struct Snapshot {
    pub thumbnails: HashMap<String, Arc<[u8]>>,
    pub attachments: Vec<storage::Attachment>,
    pub grants: Vec<Access>,
    pub activity: Activity,
    pub conversations: Vec<Conversation>,
    pub current: Conversation,
    pub messages: Vec<Message>,
    pub scene: Arc<Scene>,
    pub revision: u64,
    pub preview: Option<u64>,
    pub can_undo: bool,
    pub can_redo: bool,
}

struct Editor {
    last_task: Option<String>,
    doc: Document,
    scene: Arc<Scene>,
    movement: Option<Arc<Scene>>,
    undo: Vec<Edit>,
    redo: Vec<Edit>,
}

pub struct Host {
    thumbnails: std::cell::RefCell<HashMap<String, Arc<[u8]>>>,
    shares: Vec<share::Service>,
    jobs: agent::Jobs,
    store: Store,
    current: Conversation,
    editors: HashMap<String, Editor>,
    preview: Option<(u64, Arc<Scene>)>,
}

impl Host {
    pub fn open(root: &Path) -> Result<Self> {
        let mut store = Store::open(root)?;
        if store.list()?.is_empty() {
            store.create(None)?;
        }
        let current = store.list()?.remove(0);
        let editor = Editor::load(&store, &current.design)?;
        Ok(Self {
            thumbnails: Default::default(),
            shares: Vec::new(),
            jobs: agent::Jobs::new()?,
            store,
            editors: HashMap::from([(current.design.clone(), editor)]),
            current,
            preview: None,
        })
    }

    fn editor(&self) -> &Editor {
        &self.editors[&self.current.design]
    }

    fn switch(&mut self, id: &str) -> Result<()> {
        let c = self
            .store
            .list()?
            .into_iter()
            .find(|c| c.id == id)
            .context("会话不存在")?;
        let revision = self.store.revision(&c.design)?;
        if self
            .editors
            .get(&c.design)
            .is_none_or(|e| e.doc.revision() != revision)
        {
            self.editors
                .insert(c.design.clone(), Editor::load(&self.store, &c.design)?);
        }
        self.store.activate(id)?;
        self.cancel_move();
        self.current = c;
        self.follow_design(revision);
        self.preview = None;
        Ok(())
    }

    pub fn snapshot(&self) -> Result<Snapshot> {
        let e = self.editor();
        let conversations = self.store.list()?;
        let current = conversations
            .iter()
            .find(|c| c.id == self.current.id)
            .context("会话不存在")?
            .clone();
        let messages = self.store.messages(&current.id)?;
        Ok(Snapshot {
            thumbnails: self.thumbnails(&messages),
            attachments: self.store.attachments(&current.id)?,
            grants: self.grants(),
            activity: self.jobs.activity(&self.current.id),
            messages,
            current,
            conversations,
            scene: self
                .preview
                .as_ref()
                .map_or_else(|| e.scene.clone(), |(_, s)| s.clone()),
            revision: e.doc.revision(),
            preview: self.preview.as_ref().map(|(r, _)| *r),
            can_undo: !e.undo.is_empty(),
            can_redo: !e.redo.is_empty(),
        })
    }

    /// Validate implicit targets again when dequeuing UI work, not only at click time.
    pub fn dispatch(&mut self, target: Target, cmd: Command) -> Result<()> {
        if matches!(
            cmd,
            Command::Undo
                | Command::Redo
                | Command::Export(..)
                | Command::Restore(_)
                | Command::Preview(_)
                | Command::New { reuse: true }
                | Command::PreviewMove(..)
                | Command::Change(..)
                | Command::Grant { .. }
        ) {
            ensure!(
                target.conversation == self.current.id
                    && target.revision == self.editor().doc.revision()
                    && target.preview == self.preview.as_ref().map(|(r, _)| *r),
                "会话或版本已经变化，请在当前画布重试"
            );
        }
        self.handle(cmd)
    }

    pub fn handle(&mut self, cmd: Command) -> Result<()> {
        match cmd {
            Command::Discover {
                provider,
                endpoint,
                key,
                reply,
            } => {
                self.jobs.discover(provider, endpoint, key, reply);
                Ok(())
            }
            Command::Configure {
                options,
                provider,
                endpoint,
                models,
                key,
            } => self.replace_service(&provider, &endpoint, key, &models, options),
            Command::Reference(id, r) => self.reference(&id, r),
            Command::Grant {
                design,
                client,
                board,
            } => self.grant(design, client, board),
            Command::Revoke(id) => self.revoke(id),
            Command::Mcp(enabled) => self.set_mcp(enabled),
            Command::Send(request) => self.start(request, None),
            Command::Redirect(id, request) => self.start(request, Some(&id)),
            Command::Stop(id) => self.stop(&id),
            Command::New { reuse } => {
                let id = self.store.create(reuse.then_some(&self.current.design))?;
                self.switch(&id)
            }
            Command::Switch(id) => self.switch(&id),
            Command::Properties(c) => self.store.update(&c),
            Command::View(id, view) => self.store.save_view(&id, view),
            Command::PreviewMove(s, delta, reply) => self.send_move(s, delta, reply),
            Command::CancelMove => {
                self.cancel_move();
                Ok(())
            }
            Command::Change(s, a) => self.change(s, a),
            Command::Undo => self.history(true),
            Command::Redo => self.history(false),
            Command::Preview(revision) => self.preview_revision(revision),
            Command::Restore(rev) => self.restore(rev),
            Command::Export(path, format) => self.export(path, format),
            Command::Import(path) => self.import(&path),
        }
    }

    fn replace_service(
        &mut self,
        provider: &str,
        endpoint: &str,
        key: String,
        models: &str,
        options: ModelOptions,
    ) -> Result<()> {
        ensure!(!self.running(), "请等待任务结束再切换服务");
        let service = self
            .jobs
            .connect(provider, endpoint, key)?
            .with_models(models)?
            .with_options(options)?;
        self.jobs.set_gateway(service);
        Ok(())
    }

    fn change(&mut self, s: Selection, a: Action) -> Result<()> {
        let base = s.base;
        let (edit, label) = self.prepare_change(s, a)?;
        self.edit(base, edit, label)
    }

    fn preview_revision(&mut self, revision: Option<u64>) -> Result<()> {
        self.cancel_move();
        self.preview = if let Some(r) = revision {
            let doc = self.store.load(&self.current.design, r)?;
            Some((
                r,
                Arc::new(Scene::with_assets(&doc, |id| self.store.asset(id))?),
            ))
        } else {
            None
        };
        Ok(())
    }

    fn restore(&mut self, rev: u64) -> Result<()> {
        let past = self.store.load(&self.current.design, rev)?;
        let current = &self.editor().doc;
        let edit = Edit {
            remove: current
                .nodes()
                .keys()
                .filter(|k| !past.nodes().contains_key(*k))
                .cloned()
                .collect(),
            put: past
                .nodes()
                .values()
                .filter(|n| current.nodes().get(&n.id) != Some(n))
                .cloned()
                .collect(),
        };
        let base = current.revision();
        let preview = self.preview.take();
        let result = self.edit(base, edit, "恢复历史版本");
        if result.is_err() {
            self.preview = preview;
        }
        result
    }
    fn export(&self, path: PathBuf, format: Format) -> Result<()> {
        ensure!(self.preview.is_none(), "请先退出历史预览");
        let e = self.editor();
        ensure!(!e.doc.nodes().is_empty(), "尚无作品");
        let (extension, bytes) = match format {
            Format::Png => ("png", e.scene.png(8192)?),
            Format::Svg => ("svg", e.scene.svg()),
            Format::Design => ("opendesign", package::encode(&e.doc, &self.store)?),
        };
        use std::io::Write;
        let destination = path.with_extension(extension);
        let folder = destination.parent().context("无效导出路径")?;
        let mut out = tempfile::NamedTempFile::new_in(folder)?;
        out.write_all(&bytes)?;
        out.as_file().sync_all()?;
        out.persist_noclobber(destination)
            .context("无法保存，请检查文件是否已经存在")?;
        Ok(())
    }

    fn edit(&mut self, base: u64, edit: Edit, label: &str) -> Result<()> {
        ensure!(self.preview.is_none(), "历史预览为只读");
        let e = self
            .editors
            .get_mut(&self.current.design)
            .context("作品不可用")?;
        let task = Uuid::new_v4().to_string();
        let inverse = e.submit(
            &mut self.store,
            &self.current,
            base,
            &edit,
            (label, &task),
            None,
        )?;
        e.record(&task, inverse);
        Ok(())
    }

    fn history(&mut self, undo: bool) -> Result<()> {
        ensure!(self.preview.is_none(), "历史预览为只读");
        let e = self
            .editors
            .get_mut(&self.current.design)
            .context("作品不可用")?;
        let change = if undo { e.undo.last() } else { e.redo.last() }
            .context("没有编辑记录")?
            .clone();
        let label = if undo { "撤销" } else { "重做" };
        let inverse = e.submit(
            &mut self.store,
            &self.current,
            e.doc.revision(),
            &change,
            (label, &Uuid::new_v4().to_string()),
            None,
        )?;
        e.last_task = None;
        if undo {
            e.undo.pop();
            e.redo.push(inverse);
        } else {
            e.redo.pop();
            e.undo.push(inverse);
        }
        Ok(())
    }
}

impl Editor {
    // Merge adjacent edits only. An intervening human or another task is an undo boundary.
    fn record(&mut self, task: &str, mut inverse: Edit) {
        self.redo.clear();
        if self.last_task.as_deref() == Some(task)
            && let Some(previous) = self.undo.pop()
        {
            let mut state = std::collections::BTreeMap::new();
            for edit in [inverse, previous] {
                for n in edit.put {
                    state.insert(n.id.clone(), Some(n));
                }
                for id in edit.remove {
                    state.insert(id, None);
                }
            }
            inverse = Edit::default();
            for (id, node) in state {
                if node.as_ref() == self.doc.nodes().get(&id) {
                    continue;
                }
                if let Some(n) = node {
                    inverse.put.push(n);
                } else {
                    inverse.remove.push(id);
                }
            }
        }
        if inverse.put.is_empty() && inverse.remove.is_empty() {
            self.last_task = None;
        } else {
            self.last_task = Some(task.to_string());
            self.undo.push(inverse);
        }
    }

    fn load(store: &Store, id: &str) -> Result<Self> {
        let doc = store.load(id, store.revision(id)?)?;
        let scene = Arc::new(Scene::with_assets(&doc, |id| store.asset(id))?);
        Ok(Self {
            doc,
            scene,
            movement: None,
            last_task: None,
            undo: vec![],
            redo: vec![],
        })
    }

    fn submit(
        &mut self,
        store: &mut Store,
        session: &Conversation,
        base: u64,
        edit: &Edit,
        (label, task): (&str, &str),
        selection: Option<&[String]>,
    ) -> Result<Edit> {
        let cached = self.movement.take().filter(|_| self.doc.has_preview(edit));
        let (inverse, scene) = self.doc.commit_scoped(base, edit, selection, |doc| {
            let scene = match cached {
                Some(scene) => scene,
                None => Arc::new(self.scene.updated(doc, |id| store.asset(id))?),
            };
            store.append(session, doc, edit, label, task)?;
            Ok(scene)
        })?;
        self.scene = scene;
        Ok(inverse)
    }
}

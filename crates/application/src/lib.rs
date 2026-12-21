//! Serial authority for each document. Clients receive only display data and revision-bound commands.
use anyhow::{Context, Result, ensure};
use design_core::{Content, Document, Edit, Node};
use graphics::Scene;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};
use storage::{Conversation, Message, MessageScope, Store};
use uuid::Uuid;

mod agent;
mod assets;
mod export;
mod history;
mod iconify;
mod undo;
use undo::Track;
mod package;
pub use assets::Reference;
mod share;
pub use agent::{
    Activity, Choice, Configuration, IconifySettings, ModelKey, Phase, Preferences, Progress,
    Request, Service, ServiceId, Tuning,
};
pub use model_gateway::{Effort, Model, ModelTransport, Provider};
pub use share::{Access, design_prompt};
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
        id: Option<ServiceId>,
        provider: Provider,
        endpoint: String,
        key: String,
        reply: std::sync::mpsc::Sender<Result<Vec<Model>>>,
    },
    Configure(Configuration),
    ConfigureIconify(IconifySettings),
    Prefer {
        choice: Choice,
        select: bool,
    },
    EnableService(ServiceId, bool),
    RemoveService(ServiceId),
    Reference(String, Reference),
    Grant {
        design: String,
        client: String,
        board: Option<String>,
    },
    Revoke(String),
    Mcp(bool),
    McpAll(bool),
    Send(Request),
    Resume(Request),
    Redirect(String, Request),
    Stop(String),
    New {
        reuse: bool,
    },
    Switch(String),
    Delete(String),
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
    /// Only for the exact path returned by a confirmed native save dialog.
    ExportFromDialog(PathBuf, Format),
    Import(PathBuf),
}

#[derive(Clone)]
pub enum Format {
    Png,
    Svg,
    BoardPng(String),
    BoardSvg(String),
    BoardsPng(Vec<String>),
    BoardsSvg(Vec<String>),
    Design,
}

#[derive(Clone, PartialEq, Eq)]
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
    pub mcp_error: Option<String>,
    pub activity: Activity,
    pub conversations: Vec<Conversation>,
    pub current: Conversation,
    pub messages: Arc<Vec<Arc<Message>>>,
    pub scene: Arc<Scene>,
    pub revision: u64,
    pub preview: Option<u64>,
    pub can_undo: bool,
    pub can_redo: bool,
}

struct Editor {
    last_task: Option<String>,
    recent_ids: Vec<String>,
    doc: Document,
    scene: Arc<Scene>,
    movement: Option<Arc<Scene>>,
    links: storage::HistoryLinks,
    undo: Vec<Arc<Edit>>,
    redo: Vec<Arc<Edit>>,
}

pub struct Host {
    history: std::cell::RefCell<history::History>,
    thumbnails: std::cell::RefCell<HashMap<String, Arc<[u8]>>>,
    shares: Vec<share::Service>,
    mcp_error: Option<String>,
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
        let mut host = Self {
            history: Default::default(),
            thumbnails: Default::default(),
            shares: Vec::new(),
            mcp_error: None,
            jobs: agent::Jobs::new(&store.root)?,
            store,
            editors: HashMap::from([(current.design.clone(), editor)]),
            current,
            preview: None,
        };
        if let Err(error) = host.restore_mcp() {
            host.mcp_error = Some(format!("MCP 未启动：{error}"));
        }
        Ok(host)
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
        let mut history = self.history.borrow_mut();
        history.refresh(&self.store, &current.id)?;
        let attachments = self.store.attachments(&current.id)?;
        Ok(Snapshot {
            thumbnails: self.thumbnails(&attachments, &history.images),
            attachments,
            grants: self.grants(),
            mcp_error: self.mcp_error.clone(),
            activity: self.jobs.activity(&self.current.id),
            messages: Arc::clone(&history.messages),
            current,
            conversations,
            scene: self
                .preview
                .as_ref()
                .map_or_else(|| e.scene.clone(), |(_, s)| s.clone()),
            revision: e.doc.revision(),
            preview: self.preview.as_ref().map(|(r, _)| *r),
            can_undo: e.links.undo.is_some(),
            can_redo: e.links.redo.is_some(),
        })
    }

    /// Validate implicit targets again when dequeuing UI work, not only at click time.
    pub fn dispatch(&mut self, target: Target, cmd: Command) -> Result<()> {
        if matches!(
            cmd,
            Command::Undo
                | Command::Redo
                | Command::Export(..)
                | Command::ExportFromDialog(..)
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
                id,
                provider,
                endpoint,
                key,
                reply,
            } => {
                self.jobs.discover(id, provider, endpoint, key, reply);
                Ok(())
            }
            Command::Prefer { choice, select } => self.jobs.prefer(choice, select),
            Command::Configure(config) => self.jobs.configure(config),
            Command::ConfigureIconify(settings) => {
                self.jobs.configure_iconify(settings.clone())?;
                for service in &self.shares {
                    service.set_iconify(settings.clone());
                }
                Ok(())
            }
            Command::EnableService(id, enabled) => self.jobs.enable(id, enabled),
            Command::RemoveService(id) => self.jobs.remove(id),
            Command::Reference(id, r) => self.reference(&id, r),
            Command::Grant {
                design,
                client,
                board,
            } => self.grant(design, client, board),
            Command::Revoke(id) => self.revoke(id),
            Command::Mcp(enabled) => self.set_mcp(enabled),
            Command::McpAll(all) => self.set_mcp_scope(all),
            Command::Send(request) => self.start(request, None, true),
            Command::Resume(request) => self.start(request, None, false),
            Command::Redirect(id, request) => self.start(request, Some(&id), true),
            Command::Stop(id) => self.stop(&id),
            Command::New { reuse } => self.new_conversation(reuse),
            Command::Switch(id) => self.switch(&id),
            Command::Delete(id) => self.delete(&id),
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
            Command::Export(path, format) => self.export(path, format, false),
            Command::ExportFromDialog(path, format) => self.export(path, format, true),
            Command::Import(path) => self.import(&path),
        }
    }

    fn new_conversation(&mut self, reuse: bool) -> Result<()> {
        let id = self.store.create(reuse.then_some(&self.current.design))?;
        self.switch(&id)
    }

    fn delete(&mut self, id: &str) -> Result<()> {
        ensure!(
            self.jobs.activity(id).current_run.is_none(),
            "生成中的会话不能删除，请先停止生成"
        );
        let current = id == self.current.id;
        let design = self.store.delete(id)?;
        if self.store.list()?.iter().all(|c| c.design != design) {
            self.editors.remove(&design);
        }
        if current {
            let next = match self.store.list()?.first() {
                Some(conversation) => conversation.id.clone(),
                None => self.store.create(None)?,
            };
            self.switch(&next)?;
        }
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

    fn edit(&mut self, base: u64, edit: Edit, label: &str) -> Result<()> {
        ensure!(self.preview.is_none(), "历史预览为只读");
        let e = self
            .editors
            .get_mut(&self.current.design)
            .context("作品不可用")?;
        let task = Uuid::new_v4().to_string();
        e.submit(
            &mut self.store,
            &self.current,
            base,
            &edit,
            (label, Track::Edit(&task)),
            None,
        )?;
        Ok(())
    }
}

impl Editor {
    fn load(store: &Store, id: &str) -> Result<Self> {
        let doc = store.load(id, store.revision(id)?)?;
        let scene = Arc::new(Scene::with_assets(&doc, |id| store.asset(id))?);
        Ok(Self {
            recent_ids: Self::load_recent_ids(store, id, &doc)?,
            links: store.history_links(id, doc.revision())?,
            doc,
            scene,
            movement: None,
            last_task: None,
            undo: vec![],
            redo: vec![],
        })
    }
}

mod budget;
mod execute;
mod inspect;
mod preview;
mod process;
mod progress;
mod query;
mod resources;
mod review;
mod services;
mod summary;
pub use progress::{Phase, Progress};
pub use services::*;

use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use design_api::Tool;
use model_gateway::Gateway;
use serde_json::{Value, json};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use tokio::{runtime::Runtime, sync::oneshot, task::JoinHandle};

pub struct Request {
    pub conversation: String,
    pub scope: Selection,
    pub restrict: bool,
    pub region: Option<[f32; 4]>,
    pub text: String,
    pub model: Choice,
}

enum Feedback {
    Data(Value),
    Preview(Value, String),
    Recovery(model_gateway::OutputLimit),
    Critique(Observation),
}

struct Observation {
    review: Option<review::Ticket>,
    context: Value,
    images: Vec<String>,
    preview: Option<String>,
}
enum Step {
    Start,
    Recover(model_gateway::OutputLimit),
    Execute(Tool),
    Retry(design_api::InputError),
    Reviewed(review::Ticket, Result<String>),
}
enum End {
    Finished,
    Paused(String),
    Failed(String),
}
enum Event {
    Compacted,
    Observe(Step, bool, oneshot::Sender<Result<Observation>>),
    Text(bool, String),
    Thinking(String),
    Progress(Phase),
    Stop(End),
}
struct Run {
    conversation: Conversation,
    references: Vec<storage::Attachment>,
    base: u64,
    selected: Vec<String>,
    region: Option<[f32; 4]>,
    restrict: bool,
    iconify: IconifySettings,
    partial: String,
    thinking: String,
    summary: bool,
    progress: Progress,
    reviewing: Option<u64>,
    reviews: HashMap<review::Key, Value>,
    reads: inspect::ReadHistory,
    overview: Option<String>,
    matching_text: Option<Value>,
    rework: inspect::Rework,
    worker: JoinHandle<()>,
    events: Receiver<Event>,
}

pub(super) struct Jobs {
    services: Vec<Connection>,
    profiles: Profiles,
    config_error: Option<String>,
    discovery: Option<JoinHandle<()>>,
    executable: PathBuf,
    pub(super) runtime: Runtime,
    active: HashMap<String, Run>,
}

#[derive(Default)]
pub struct Activity {
    pub services: Vec<Service>,
    pub preferences: Arc<Preferences>,
    pub config_error: Option<String>,
    pub running: Vec<String>,
    pub current_run: Option<String>,
    pub partial: String,
    pub thinking: String,
    pub summary: bool,
    pub progress: Option<Progress>,
    pub reviewing: Option<u64>,
}

impl Jobs {
    pub(super) fn new(root: &Path) -> Result<Self> {
        let executable = std::env::current_exe()?
            .with_file_name(format!("od-agent{}", std::env::consts::EXE_SUFFIX));
        let (mut services, mut config_error) = if std::env::var_os("OD_API_URL").is_some() {
            match Gateway::from_env() {
                Ok(g) => (vec![Connection::new(g, String::new())], None),
                Err(e) => (Vec::new(), Some(format!("OD_API_URL · {e}"))),
            }
        } else {
            (Vec::new(), None)
        };
        let profiles = Profiles::open(root, &mut services, &mut config_error)?;
        Ok(Self {
            profiles,
            services,
            config_error,
            discovery: None,
            executable,
            runtime: tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()?,
            active: HashMap::new(),
        })
    }

    pub(super) fn activity(&self, session: &str) -> Activity {
        let mut a = Activity {
            config_error: self.config_error.clone().or_else(|| {
                self.services
                    .iter()
                    .any(|s| s.gateway.is_none())
                    .then(|| "部分服务无法读取 API Key，请重新授权或编辑服务".into())
            }),
            preferences: self.profiles.preferences.clone(),
            services: self
                .services
                .iter()
                .map(|s| {
                    let mut info = s.info.clone();
                    info.enabled &= s.gateway.is_some();
                    info
                })
                .collect(),
            ..Default::default()
        };
        for (id, job) in &self.active {
            a.running.push(job.conversation.id.clone());
            if job.conversation.id == session {
                a.current_run = Some(id.clone());
                a.partial = job.partial.clone();
                a.thinking = job.thinking.clone();
                a.summary = job.summary;
                a.progress = Some(job.progress.clone());
                a.reviewing = job.reviewing;
            }
        }
        a
    }
}

impl Host {
    /// Install a host-owned provider. The worker never receives the credentials.
    pub fn configure(&mut self, gateway: Gateway, executable: PathBuf) {
        self.jobs.services = vec![Connection::new(gateway, String::new())];
        self.jobs.executable = executable;
    }

    pub fn running(&self) -> bool {
        !self.jobs.active.is_empty()
    }

    fn validate_request(&self, r: &Request) -> Result<()> {
        ensure!(self.preview.is_none(), "历史预览为只读");
        ensure!(
            r.conversation == self.current.id && self.current.design == r.scope.design,
            "会话已切换"
        );
        let doc = &self.editor().doc;
        ensure!(
            r.scope.ids.len() <= 256,
            "选区过大，请缩小选区或改用圈定区域"
        );
        if let Some(region) = r.region {
            Scene::validate_region(region)?;
        }
        ensure!(doc.revision() == r.scope.base, "作品已更新，请重新发送");
        ensure!(
            r.scope.ids.iter().all(|id| doc.nodes().contains_key(id)),
            "引用已过期"
        );
        ensure!(!r.restrict || !r.scope.ids.is_empty(), "请先选择对象");
        ensure!(
            !r.text.trim().is_empty() && r.text.len() <= 65536,
            "需求为空或过长"
        );
        Ok(())
    }

    pub(super) fn start(
        &mut self,
        r: Request,
        replacing: Option<&str>,
        use_draft: bool,
    ) -> Result<()> {
        self.validate_request(&r)?;
        let jobs = &self.jobs;
        let active = jobs
            .active
            .iter()
            .find(|(_, run)| run.conversation.id == r.conversation)
            .map(|(id, _)| id.as_str());
        ensure!(active == replacing, "当前任务已经变化，请重新发送");
        let gateway = jobs.resolve(&r.model)?;
        let iconify = jobs.iconify_settings();
        if let Some(id) = replacing {
            self.stop(id)?;
        }
        let message_scope = (!r.scope.ids.is_empty() || r.region.is_some()).then(|| MessageScope {
            ids: r.scope.ids.clone(),
            restrict: r.restrict,
            region: r.region,
        });
        let references = self.store.submit_with_scope(
            &self.current.id,
            &r.text,
            use_draft,
            message_scope.as_ref(),
        )?;
        let (sender, events) = mpsc::channel();
        let process = process::Process {
            path: self.jobs.executable.clone(),
            prompt: r.text,
            model: r.model.key.id,
            gateway,
            sender,
        };
        let job = Run {
            conversation: self.current.clone(),
            references,
            base: r.scope.base,
            selected: r.scope.ids,
            region: r.region,
            restrict: r.restrict,
            iconify,
            partial: String::new(),
            thinking: String::new(),
            summary: false,
            progress: Progress::new(&process.model),
            reviewing: None,
            reviews: HashMap::new(),
            reads: Default::default(),
            overview: None,
            matching_text: None,
            rework: Default::default(),
            worker: self.jobs.runtime.spawn(process.run()),
            events,
        };
        self.jobs.active.insert(Uuid::new_v4().to_string(), job);
        Ok(())
    }

    pub(super) fn stop(&mut self, id: &str) -> Result<()> {
        let mut job = self.jobs.active.remove(id).context("任务已结束")?;
        job.worker.abort();
        // Preserve already received text but never execute a queued operation after revocation.
        while let Ok(event) = job.events.try_recv() {
            if let Event::Text(summary, delta) = event {
                job.append(&mut self.store, summary, &delta)?;
            }
        }
        job.flush(&mut self.store)?;
        self.store
            .message(&job.conversation.id, "stopped", "已停止，保留已提交内容")
    }

    pub fn poll(&mut self) -> Result<bool> {
        let mut changed = false;
        let jobs = &mut self.jobs.active;
        for id in jobs.keys().cloned().collect::<Vec<_>>() {
            let mut job = jobs.remove(&id).context("任务已结束")?;
            let e = self
                .editors
                .get_mut(&job.conversation.design)
                .context("作品未打开")?;
            if job.drain(e, &mut self.store, &id, &mut changed)? {
                jobs.insert(id, job);
            }
        }
        Ok(changed)
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        self.worker.abort();
    }
}

impl Run {
    fn drain(
        &mut self,
        e: &mut Editor,
        store: &mut Store,
        id: &str,
        changed: &mut bool,
    ) -> Result<bool> {
        for _ in 0..256 {
            let event = match self.events.try_recv() {
                Ok(event) => event,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    Event::Stop(End::Failed("Agent 连接中断".into()))
                }
            };
            *changed = true;
            match event {
                Event::Text(summary, delta) => self.append(store, summary, &delta)?,
                Event::Thinking(text) => self.think(&text),
                Event::Compacted => self.progress.compacted = true,
                Event::Progress(phase) => self.progress.update(phase),
                Event::Stop(status) => {
                    self.flush(store)?;
                    let (role, text) = match &status {
                        End::Finished => ("status", "本次回复已结束"),
                        End::Paused(reason) => ("paused", reason.as_str()),
                        End::Failed(reason) => ("failed", reason.as_str()),
                    };
                    store.message(&self.conversation.id, role, text)?;
                    return Ok(false);
                }
                Event::Observe(step, full, reply) => {
                    self.flush(store)?;
                    if reply.is_closed() {
                        continue;
                    }
                    let result = self.observe(e, store, step, id, full);
                    if reply.send(result).is_err() {
                        store.message(&self.conversation.id, "failed", "Agent 连接中断")?;
                        return Ok(false);
                    }
                }
            }
        }
        Ok(true)
    }

    fn observe(
        &mut self,
        e: &mut Editor,
        store: &mut Store,
        step: Step,
        task: &str,
        full: bool,
    ) -> Result<Observation> {
        self.reviewing = None;
        self.thinking.clear();
        self.progress.update(Phase::Preparing);
        let activity = step.activity();
        let node_list = step.node_list();
        let is_read = step.remember_result();
        let mut preview = None;
        let feedback = self.perform(e, store, step, task);
        if feedback.is_ok()
            && let Some((role, body)) = activity
        {
            store.message(&self.conversation.id, role, &body)?;
        }
        let result = match feedback {
            Ok(Feedback::Recovery(limit)) => {
                ensure!(self.base == e.doc.revision(), "画布已变化，未自动续做");
                let detail = format!("从 v{} 继续。{limit}", self.base);
                store.message(&self.conversation.id, "recovery", &detail)?;
                return self.context(e, store, &Value::Null);
            }
            Ok(Feedback::Critique(capture)) => {
                self.reviewing = Some(self.base);
                return Ok(capture);
            }
            Ok(Feedback::Data(value)) => value,
            Ok(Feedback::Preview(value, image)) => {
                preview = Some(image);
                value
            }
            Err(error) => self.retry(store, error, node_list)?,
        };
        self.sync_revision(&e.doc);
        let mut observation = self.observation(e, store, &result, full)?;
        observation.preview = preview;
        if is_read && result.get("failed").is_none() {
            self.reads.remember(result)?;
        }
        Ok(observation)
    }

    fn observation(
        &mut self,
        e: &Editor,
        store: &Store,
        result: &Value,
        full: bool,
    ) -> Result<Observation> {
        // Only the last member of a read group needs canvas images, history and references.
        if full {
            self.context(e, store, result)
        } else {
            Ok(Observation {
                context: json!({"revision":self.base,"last_tool_result":result}),
                images: vec![],
                review: None,
                preview: None,
            })
        }
    }

    fn sync_revision(&mut self, doc: &Document) {
        if self.base != doc.revision() {
            self.overview = None;
            self.matching_text = None;
            self.reads = Default::default();
            self.reviews.clear();
            self.selected.retain(|id| doc.nodes().contains_key(id));
            self.base = doc.revision();
        }
    }

    fn context(&mut self, e: &Editor, store: &Store, result: &Value) -> Result<Observation> {
        let history = store.messages(&self.conversation.id)?;
        let (messages, prior_edits, resuming) = inspect::conversation(&history)?;
        let focus = inspect::Focus::new(&e.doc, &self.selected);
        let summary = query::artboards(&e.doc);
        let (nodes, region_objects) = inspect::context_nodes(e, self.region, &focus)?;
        let (issues, coverage, contrast) = inspect::text_issues(&e.scene);
        let mut context = json!({"conversation":messages,"resuming":resuming,"revision":self.base,"artboards":summary,
            "selected":focus.selected,"selected_ids":focus.ids,"selection_descendants":focus.contents(),
            "only_edit_selection":self.restrict,"nodes":summary::sample(&nodes,e.doc.nodes().len()),"region_objects":region_objects,
            "resolved_geometry":inspect::geometry(&e.doc,&focus),
            "run_progress":{"reworked_ids":self.rework.ids(self.base),
                "batch_limit":budget::BATCH},
            "recent_reads":self.reads.previous(result),"prior_edits":prior_edits,
            "text_issues":issues,"text_coverage":coverage,"text_contrast":contrast,
            "total_nodes":e.doc.nodes().len(),"text_overflow_ids":e.scene.text_overflow().iter().take(64).collect::<Vec<_>>(),"last_tool_result":result});
        self.summarize(e, &mut context, result);
        let mut images = self.previews(&e.scene, &mut context)?;
        context["reference_material"] =
            Value::Array(assets::references(store, &self.references, &mut images)?);
        Ok(Observation {
            context,
            images,
            review: None,
            preview: None,
        })
    }

    fn apply_changes(
        &mut self,
        e: &mut Editor,
        store: &mut Store,
        task: &str,
        label: Option<String>,
        changes: Edit,
    ) -> Result<Value> {
        let label = label.unwrap_or_else(|| {
            format!("编辑了 {} 个对象", changes.put.len() + changes.remove.len())
        });
        ensure!(
            !label.trim().is_empty() && label.len() <= 512,
            "invalid edit label"
        );
        assets::authorize(&e.doc, &self.references, &changes)?;
        let selected = self.restrict.then_some(self.selected.as_slice());
        let before = Arc::clone(&e.scene);
        let inverse = e.submit(
            store,
            &self.conversation,
            self.base,
            &changes,
            (&label, Track::Edit(task)),
            selected,
        )?;
        let mut receipt = inspect::receipt(e, &label, &changes, &inverse, &mut self.rework);
        let affected = e.scene.affected_boards(&before);
        receipt["affected_artboards"] = json!(affected);
        if e.scene.board_count() > 1
            && let [board] = affected.as_slice()
            && e.scene.has(board)
        {
            receipt["artboard_id"] = json!(board);
        }
        Ok(receipt)
    }
}

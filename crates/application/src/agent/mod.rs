mod inspect;
mod process;
mod progress;
mod review;
pub use progress::{Phase, Progress};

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
    pub model: String,
}

enum Feedback {
    Data(Value),
    Critique(Observation),
}

struct Observation {
    review: Option<review::Ticket>,
    context: Value,
    images: Vec<String>,
}
enum Step {
    Start,
    Execute(Tool),
    Retry(String),
    Reviewed(review::Ticket, Result<String>),
}
enum Event {
    Observe(Step, oneshot::Sender<Result<Observation>>),
    Text(bool, String),
    Progress(Phase),
    Stop(Result<(), String>),
}
struct Run {
    conversation: Conversation,
    base: u64,
    selected: Vec<String>,
    region: Option<[f32; 4]>,
    restrict: bool,
    partial: String,
    summary: bool,
    progress: Progress,
    reviewing: Option<u64>,
    reads: inspect::ReadHistory,
    last_error: Option<String>,
    worker: JoinHandle<()>,
    events: Receiver<Event>,
}

pub(super) struct Jobs {
    gateway: Result<Gateway>,
    discovery: Option<JoinHandle<()>>,
    executable: PathBuf,
    pub(super) runtime: Runtime,
    active: HashMap<String, Run>,
}

#[derive(Default)]
pub struct Activity {
    pub service: String,
    pub connection: Option<(Provider, String, bool)>,
    pub models: Vec<String>,
    pub running: Vec<String>,
    pub current_run: Option<String>,
    pub partial: String,
    pub summary: bool,
    pub progress: Option<Progress>,
    pub reviewing: Option<u64>,
}

impl Jobs {
    pub(super) fn connect(&self, provider: &str, endpoint: &str, key: String) -> Result<Gateway> {
        Gateway::connect(provider, endpoint, key, self.gateway.as_ref().ok())
    }

    pub(super) fn discover(
        &mut self,
        provider: Provider,
        endpoint: String,
        key: String,
        reply: mpsc::Sender<Result<Vec<String>>>,
    ) {
        if let Some(previous) = self.discovery.take() {
            previous.abort();
        }
        let service = self.connect(provider.name(), &endpoint, key);
        self.discovery = Some(self.runtime.spawn(async move {
            let result = async {
                tokio::time::timeout(std::time::Duration::from_secs(12), service?.discover())
                    .await
                    .context("获取模型超时")?
            }
            .await;
            // Closing or changing the form drops the receiver for this exact query.
            let _ = reply.send(result);
        }));
    }

    pub(super) fn set_gateway(&mut self, gateway: Gateway) {
        self.gateway = Ok(gateway);
    }

    pub(super) fn new() -> Result<Self> {
        let executable = std::env::current_exe()?
            .with_file_name(format!("od-agent{}", std::env::consts::EXE_SUFFIX));
        Ok(Self {
            gateway: Gateway::from_env(),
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
        let mut a = Activity::default();
        match &self.gateway {
            Ok(g) => {
                a.service = g.label();
                a.connection = Some(g.settings());
                a.models = g.models.clone();
            }
            Err(e) => a.service = e.to_string(),
        }
        for (id, job) in &self.active {
            a.running.push(job.conversation.id.clone());
            if job.conversation.id == session {
                a.current_run = Some(id.clone());
                a.partial = job.partial.clone();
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
        self.jobs.gateway = Ok(gateway);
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

    pub(super) fn start(&mut self, r: Request, replacing: Option<&str>) -> Result<()> {
        self.validate_request(&r)?;
        let jobs = &self.jobs;
        let active = jobs
            .active
            .iter()
            .find(|(_, run)| run.conversation.id == r.conversation)
            .map(|(id, _)| id.as_str());
        ensure!(active == replacing, "当前任务已经变化，请重新发送");
        let gateway = jobs
            .gateway
            .as_ref()
            .map_err(|e| anyhow::anyhow!("{e}"))?
            .clone();
        ensure!(gateway.models.contains(&r.model), "模型未配置");
        if let Some(id) = replacing {
            self.stop(id)?;
        }
        self.store.message(&self.current.id, "user", &r.text)?;
        let jobs = &mut self.jobs;
        let (sender, events) = mpsc::channel();
        let id = Uuid::new_v4().to_string();
        let process = process::Process {
            path: jobs.executable.clone(),
            model: r.model,
            gateway,
            sender,
        };
        let job = Run {
            conversation: self.current.clone(),
            base: r.scope.base,
            selected: r.scope.ids,
            region: r.region,
            restrict: r.restrict,
            partial: String::new(),
            summary: false,
            progress: Progress::new(&process.model),
            reviewing: None,
            reads: Default::default(),
            last_error: None,
            worker: jobs.runtime.spawn(process.run()),
            events,
        };
        jobs.active.insert(id, job);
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
                Err(TryRecvError::Disconnected) => Event::Stop(Err("Agent 连接中断".into())),
            };
            *changed = true;
            match event {
                Event::Text(summary, delta) => self.append(store, summary, &delta)?,
                Event::Progress(phase) => self.progress.update(phase),
                Event::Stop(status) => {
                    self.flush(store)?;
                    let (role, text) = match &status {
                        Ok(()) => ("status", "本次回复已结束"),
                        Err(reason) => ("failed", reason.as_str()),
                    };
                    store.message(&self.conversation.id, role, text)?;
                    return Ok(false);
                }
                Event::Observe(step, reply) => {
                    self.flush(store)?;
                    if reply.is_closed() {
                        continue;
                    }
                    let result = self.observe(e, store, step, id);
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
    ) -> Result<Observation> {
        self.reviewing = None;
        self.progress.update(Phase::Preparing);
        let activity = step.activity();
        let is_read = matches!(
            &step,
            Step::Execute(Tool::Browse { .. } | Tool::Inspect { .. }) | Step::Reviewed(..)
        );
        let feedback = self.perform(e, store, step, task);
        if feedback.is_ok()
            && let Some((role, body)) = activity
        {
            store.message(&self.conversation.id, role, &body)?;
        }
        let result = match feedback {
            Ok(Feedback::Critique(capture)) => {
                self.reviewing = Some(self.base);
                return Ok(capture);
            }
            Ok(Feedback::Data(value)) => {
                self.last_error = None;
                value
            }
            Err(error) => {
                let why = error.to_string();
                ensure!(
                    self.last_error.as_ref() != Some(&why),
                    "重复操作失败：{why}"
                );
                store.message(&self.conversation.id, "retry", &why)?;
                self.last_error = Some(why.clone());
                json!({"failed":why,"recovery":"Use the current revision. Correct the operation, do not repeat the same input."})
            }
        };
        if self.base != e.doc.revision() {
            self.reads = Default::default();
            self.base = e.doc.revision();
        }
        let observation = self.context(e, store, &result)?;
        if is_read && self.last_error.is_none() {
            self.reads.remember(result)?;
        }
        Ok(observation)
    }

    fn context(&self, e: &Editor, store: &Store, result: &Value) -> Result<Observation> {
        let mut messages = store.messages(&self.conversation.id)?;
        messages.retain(|m| m.role == "assistant" || m.role == "user");
        let history = messages.split_off(messages.len().saturating_sub(32));
        let selected: Vec<_> = self
            .selected
            .iter()
            .filter_map(|id| e.doc.nodes().get(id))
            .take(64)
            .collect();
        let summary: Vec<_> = e
            .doc
            .nodes()
            .values()
            .filter(|n| n.parent.is_none())
            .take(100)
            .map(|n| json!([n.id, n.name, n.width, n.height]))
            .collect();
        let nodes: Vec<_> = e.doc.nodes().values().take(120).collect();
        let mut images = Vec::new();
        if !e.scene.empty() {
            images.push(STANDARD.encode(e.scene.png(1440)?));
        }
        let focus = self.region.or_else(|| e.scene.focus(&self.selected));
        if let Some(area) = focus {
            images.push(STANDARD.encode(e.scene.crop(area, 1024)?));
        }
        let refs = assets::references(store, &self.conversation.id, &mut images)?;
        let context = json!({"reference_material":refs,"canvas_is_first_image":!e.scene.empty(),"conversation":history,"revision":self.base,"artboards":summary,
            "selected":selected,"focus_world_xywh":focus,"focus_image_number":focus.map(|_|if e.scene.empty(){1}else{2}),"only_edit_selection":self.restrict,"nodes":nodes,
            "resolved_geometry":inspect::geometry(&e.doc,&self.selected),
            "recent_reads":self.reads.results(),
            "total_nodes":e.doc.nodes().len(),"text_overflow_ids":e.scene.text_overflow().iter().take(64).collect::<Vec<_>>(),"last_tool_result":result});
        Ok(Observation {
            context,
            images,
            review: None,
        })
    }

    fn perform(
        &self,
        e: &mut Editor,
        store: &mut Store,
        step: Step,
        task: &str,
    ) -> Result<Feedback> {
        match step {
            Step::Execute(Tool::Review { ids }) => {
                return self.capture(e, store, ids).map(Feedback::Critique);
            }
            Step::Reviewed(ticket, verdict) => self.receive_review(e, store, ticket, verdict),
            Step::Start => Ok(Value::Null),
            Step::Retry(problem) => anyhow::bail!("invalid input: {problem}"),
            Step::Execute(Tool::Guidance { .. }) => Ok(json!("guidance loaded")),
            Step::Execute(Tool::Browse { offset }) => {
                ensure!(offset <= e.doc.nodes().len(), "invalid browse offset");
                let nodes: Vec<_> = e.doc.nodes().values().skip(offset).take(64).collect();
                let next = offset + nodes.len();
                Ok(json!({"items":nodes,"next_offset":(next<e.doc.nodes().len()).then_some(next)}))
            }
            Step::Execute(Tool::Inspect { ids }) => {
                let (data, names) = inspect::inspect(&e.doc, &ids)?;
                store.message(&self.conversation.id, "inspect", &names)?;
                Ok(data)
            }
            Step::Execute(Tool::Edit { label, changes }) => {
                ensure!(
                    !label.trim().is_empty() && label.len() <= 512,
                    "invalid edit label"
                );
                assets::authorize(&e.doc, store, &self.conversation.id, &changes)?;
                let selected = self.restrict.then_some(self.selected.as_slice());
                let inverse = e.submit(
                    store,
                    &self.conversation,
                    self.base,
                    &changes,
                    (&label, task),
                    selected,
                )?;
                e.record(task, inverse);
                Ok(json!({"committed":e.doc.revision(),"label":label}))
            }
        }
        .map(Feedback::Data)
    }
}

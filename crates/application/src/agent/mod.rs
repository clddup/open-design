mod process;

use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use design_api::Tool;
use model_gateway::Gateway;
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    sync::mpsc::{self, Receiver, Sender},
};
use tokio::{runtime::Runtime, sync::oneshot, task::JoinHandle};

pub struct Request {
    pub conversation: String,
    pub scope: Selection,
    pub restrict: bool,
    pub region: Option<[f32; 4]>,
    pub text: String,
    pub model: String,
}

struct Observation {
    context: Value,
    images: Vec<String>,
}
enum Step {
    Start,
    Waiting,
    Execute(Tool),
    Retry(String),
}
enum Event {
    Observe(Step, oneshot::Sender<Result<Observation>>),
    Text(String),
    Stop(String),
}
struct Update {
    id: String,
    event: Event,
}

struct Run {
    conversation: Conversation,
    base: u64,
    selected: Vec<String>,
    region: Option<[f32; 4]>,
    restrict: bool,
    partial: String,
    last_error: Option<String>,
    worker: JoinHandle<()>,
}

pub(super) struct Jobs {
    gateway: Result<Gateway>,
    executable: PathBuf,
    pub(super) runtime: Runtime,
    active: HashMap<String, Run>,
    tx: Sender<Update>,
    rx: Receiver<Update>,
}

#[derive(Default)]
pub struct Activity {
    pub service: String,
    pub models: Vec<String>,
    pub running: Vec<String>,
    pub partial: String,
}

impl Jobs {
    pub(super) fn set_gateway(&mut self, gateway: Gateway) {
        self.gateway = Ok(gateway);
    }

    pub(super) fn new() -> Result<Self> {
        let (tx, rx) = mpsc::channel();
        let executable = std::env::current_exe()?
            .with_file_name(format!("od-agent{}", std::env::consts::EXE_SUFFIX));
        Ok(Self {
            gateway: Gateway::from_env(),
            executable,
            runtime: tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()?,
            active: HashMap::new(),
            tx,
            rx,
        })
    }

    pub(super) fn activity(&self, session: &str) -> Activity {
        let mut a = Activity::default();
        match &self.gateway {
            Ok(g) => {
                a.service = g.label();
                a.models = g.models.clone();
            }
            Err(e) => a.service = e.to_string(),
        }
        for job in self.active.values() {
            a.running.push(job.conversation.id.clone());
            if job.conversation.id == session {
                a.partial = job.partial.clone();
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

    pub(super) fn start(&mut self, r: Request) -> Result<()> {
        self.validate_request(&r)?;
        let jobs = &mut self.jobs;
        ensure!(
            !jobs
                .active
                .values()
                .any(|j| j.conversation.id == self.current.id),
            "请先停止当前任务"
        );
        let gateway = jobs
            .gateway
            .as_ref()
            .map_err(|e| anyhow::anyhow!("{e}"))?
            .clone();
        ensure!(gateway.models.contains(&r.model), "模型未配置");
        self.store.message(&self.current.id, "user", &r.text)?;
        let id = Uuid::new_v4().to_string();
        let process = process::Process {
            path: jobs.executable.clone(),
            id: id.clone(),
            model: r.model,
            gateway,
            sender: jobs.tx.clone(),
        };
        let job = Run {
            conversation: self.current.clone(),
            base: r.scope.base,
            selected: r.scope.ids,
            region: r.region,
            restrict: r.restrict,
            partial: String::new(),
            last_error: None,
            worker: jobs.runtime.spawn(process.run()),
        };
        jobs.active.insert(id, job);
        Ok(())
    }

    pub(super) fn stop(&mut self, session: &str) -> Result<()> {
        let id = self
            .jobs
            .active
            .iter()
            .find(|(_, job)| job.conversation.id == session)
            .map(|(id, _)| id.clone())
            .context("任务已结束")?;
        let mut job = self.jobs.active.remove(&id).context("任务已停止")?;
        job.worker.abort();
        job.flush(&mut self.store)?;
        self.store
            .message(session, "status", "已停止，保留已提交内容")
    }

    /// Removing the run before handling its final event makes late messages harmless.
    pub fn poll(&mut self) -> Result<bool> {
        let mut changed = false;
        for update in self.jobs.rx.try_iter().take(256) {
            let Some(mut job) = self.jobs.active.remove(&update.id) else {
                continue;
            };
            changed = true;
            match update.event {
                Event::Text(delta) => job.partial.push_str(&delta),
                Event::Stop(status) => {
                    job.flush(&mut self.store)?;
                    self.store
                        .message(&job.conversation.id, "status", &status)?;
                    continue;
                }
                Event::Observe(step, reply) => {
                    job.flush(&mut self.store)?;
                    let e = self
                        .editors
                        .get_mut(&job.conversation.design)
                        .context("作品未打开")?;
                    let result = job.observe(e, &mut self.store, step, &update.id);
                    if reply.send(result).is_err() {
                        self.store
                            .message(&job.conversation.id, "status", "Agent 连接中断")?;
                        continue;
                    }
                }
            }
            self.jobs.active.insert(update.id, job);
        }
        Ok(changed)
    }
}

impl Run {
    fn flush(&mut self, store: &mut Store) -> Result<()> {
        if !self.partial.is_empty() {
            store.message(&self.conversation.id, "assistant", &self.partial)?;
            self.partial.clear();
        }
        Ok(())
    }

    fn observe(
        &mut self,
        e: &mut Editor,
        store: &mut Store,
        step: Step,
        task: &str,
    ) -> Result<Observation> {
        let result = match self.perform(e, store, step, task) {
            Ok(value) => {
                self.last_error = None;
                value
            }
            Err(error) => {
                let why = error.to_string();
                ensure!(
                    self.last_error.as_ref() != Some(&why),
                    "重复操作失败：{why}"
                );
                self.last_error = Some(why.clone());
                json!({"failed":why,"recovery":"Use the current revision. Correct the operation, do not repeat the same input."})
            }
        };
        self.base = e.doc.revision();
        self.context(e, store, result)
    }

    fn context(&self, e: &Editor, store: &Store, result: Value) -> Result<Observation> {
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
            "total_nodes":e.doc.nodes().len(),"text_overflow_ids":e.scene.text_overflow().iter().take(64).collect::<Vec<_>>(),"last_tool_result":result});
        Ok(Observation { context, images })
    }

    fn perform(&self, e: &mut Editor, store: &mut Store, step: Step, task: &str) -> Result<Value> {
        match step {
            Step::Start => Ok(Value::Null),
            Step::Waiting => anyhow::bail!("missing operation"),
            Step::Retry(problem) => anyhow::bail!("invalid input: {problem}"),
            Step::Execute(Tool::Guidance { .. }) => Ok(json!("guidance loaded")),
            Step::Execute(Tool::Browse { offset }) => {
                ensure!(offset <= e.doc.nodes().len(), "invalid browse offset");
                let nodes: Vec<_> = e.doc.nodes().values().skip(offset).take(64).collect();
                let next = offset + nodes.len();
                Ok(json!({"items":nodes,"next_offset":(next<e.doc.nodes().len()).then_some(next)}))
            }
            Step::Execute(Tool::Inspect { ids }) => {
                ensure!(!ids.is_empty() && ids.len() <= 64, "inspect 1-64 IDs");
                let items = ids
                    .iter()
                    .map(|id| e.doc.nodes().get(id).context("unknown inspect id"))
                    .collect::<Result<Vec<_>>>()?;
                Ok(serde_json::to_value(items)?)
            }
            Step::Execute(Tool::Edit { label, changes }) => {
                ensure!(
                    !label.trim().is_empty() && label.len() <= 512,
                    "invalid edit label"
                );
                assets::authorize(&e.doc, store, &self.conversation.id, &changes)?;
                if self.restrict {
                    check_scope(&e.doc, &self.selected, &changes)?;
                }
                let inverse =
                    e.submit(store, &self.conversation, self.base, &changes, &label, task)?;
                e.record(task, inverse);
                Ok(json!({"committed":e.doc.revision(),"label":label}))
            }
        }
    }
}

fn check_scope(doc: &Document, selected: &[String], edit: &Edit) -> Result<()> {
    let allowed: BTreeSet<_> = selected
        .iter()
        .filter(|id| doc.nodes().contains_key(*id))
        .flat_map(|id| doc.subtree(id))
        .collect();
    ensure!(
        edit.remove.iter().all(|id| allowed.contains(id)),
        "delete outside selection"
    );
    let mut new_parents = allowed.clone();
    for n in &edit.put {
        if let Some(old) = doc.nodes().get(&n.id) {
            ensure!(allowed.contains(&n.id), "edit outside selection");
            if old.parent == n.parent {
                continue;
            }
        }
        new_parents.insert(n.id.clone());
    }
    for n in &edit.put {
        if doc
            .nodes()
            .get(&n.id)
            .is_some_and(|old| old.parent == n.parent)
        {
            continue;
        }
        ensure!(
            n.parent.as_ref().is_some_and(|p| new_parents.contains(p)),
            "outside selected container"
        );
    }
    Ok(())
}

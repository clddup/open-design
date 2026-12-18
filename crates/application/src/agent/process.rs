use super::{Event, Phase, Step};
use anyhow::{Context, Result, ensure};
use design_api::{Tool, WIRE_LIMIT, Worker};
use model_gateway::{Gateway, Prompt, Update};
use std::{path::PathBuf, process::Stdio, sync::mpsc::Sender};
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::Command,
    sync::oneshot,
    time::{Duration, timeout},
};

const MAX_TURNS: usize = 16;

async fn receive(reader: &mut (impl AsyncBufRead + Unpin)) -> Result<Worker> {
    let mut line = Vec::new();
    reader
        .take(WIRE_LIMIT as u64)
        .read_until(b'\n', &mut line)
        .await?;
    ensure!(line.last() == Some(&b'\n'), "Agent 已退出或消息超限");
    Ok(serde_json::from_slice(&line)?)
}

pub(super) struct Process {
    pub path: PathBuf,
    pub gateway: Gateway,
    pub model: String,
    pub sender: Sender<Event>,
}

impl Process {
    fn send(&self, event: Event) -> Result<()> {
        self.sender
            .send(event)
            .map_err(|_| anyhow::anyhow!("host disconnected"))
    }

    pub async fn run(self) {
        let status = match timeout(Duration::from_secs(900), self.drive()).await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(error)) => Err(format!("{error:#}")),
            Err(_) => Err("执行超时，保留已提交内容".into()),
        };
        if let Err(e) = self.send(Event::Stop(status)) {
            eprintln!("{e}");
        }
    }

    async fn drive(&self) -> Result<()> {
        let mut process = Command::new(&self.path);
        process
            .env_clear()
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        #[cfg(windows)]
        process.creation_flags(0x08000000);
        let mut child = process
            .spawn()
            .context("无法启动 od-agent，请构建完整工作区")?;
        let mut stdin = child.stdin.take().context("agent stdin")?;
        let mut reader = BufReader::new(child.stdout.take().context("agent stdout")?);
        let mut step = Step::Start;
        for _ in 0..MAX_TURNS {
            let Worker::Generate { instructions } = receive(&mut reader).await? else {
                anyhow::bail!("Agent 未请求生成");
            };
            let response = self.generate(step, &instructions).await?;
            stdin.write_all(&response).await?;
            stdin.flush().await?;
            step = match receive(&mut reader).await? {
                Worker::Finish => {
                    drop(stdin);
                    ensure!(child.wait().await?.success(), "Agent 异常退出");
                    return Ok(());
                }
                Worker::Execute { operation } => Step::Execute(operation),
                Worker::Retry { problem } => Step::Retry(problem),
                Worker::Generate { .. } => anyhow::bail!("Agent 未返回操作"),
            };
        }
        // The budget caps author requests, not the edit already returned by the last one.
        if matches!(&step, Step::Execute(Tool::Edit { .. })) {
            let obs = self.observe(step).await?;
            if let Some(reason) = obs.context["last_tool_result"]["failed"].as_str() {
                anyhow::bail!("已达调用上限，末次修改失败：{reason}");
            }
        }
        anyhow::bail!("已达本次设计调用上限，保留已提交内容")
    }

    async fn observe(&self, step: Step) -> Result<super::Observation> {
        let (tx, rx) = oneshot::channel();
        self.send(Event::Observe(step, tx))?;
        rx.await.context("任务已停止")?
    }

    async fn generate(&self, step: Step, instructions: &str) -> Result<Vec<u8>> {
        let mut obs = self.observe(step).await?;
        if let Some(ticket) = obs.review.take() {
            let prompt = Prompt {
                model: &self.model,
                instructions: include_str!("../../../../skills/review.md"),
                context: &obs.context,
                images: &obs.images,
            };
            let verdict = self.gateway.review(prompt).await;
            obs = self.observe(Step::Reviewed(ticket, verdict)).await?;
        }
        let request = Prompt {
            model: &self.model,
            instructions,
            context: &obs.context,
            images: &obs.images,
        };
        self.send(Event::Progress(Phase::Waiting))?;
        let answer = self.gateway.generate(request, self.updates()).await?;
        if answer.arguments.is_some() {
            self.send(Event::Progress(Phase::Validating))?;
        }
        let mut data = serde_json::to_vec(&answer)?;
        ensure!(data.len() < WIRE_LIMIT, "response too large");
        data.push(b'\n');
        Ok(data)
    }

    fn updates(&self) -> impl FnMut(Update<'_>) {
        let mut last = None;
        move |update| {
            let event = match update {
                Update::Text(text) => Event::Text(false, text.into()),
                Update::Summary(text) => Event::Text(true, text.into()),
                Update::Connected => Event::Progress(Phase::Connected),
                Update::ThinkingText(text) => Event::Thinking(text.into()),
                Update::Thinking => Event::Progress(Phase::Thinking),
                Update::Arguments(size) => Event::Progress(Phase::ReceivingTool(size)),
            };
            // Long argument streams can contain thousands of fragments. Never throttle text.
            if let Event::Progress(phase) = &event {
                let kind = std::mem::discriminant(phase);
                let now = std::time::Instant::now();
                if last.is_some_and(|(prev, at)| {
                    prev == kind && now.duration_since(at) < Duration::from_millis(120)
                }) {
                    return;
                }
                last = Some((kind, now));
            }
            if let Err(error) = self.send(event) {
                eprintln!("{error}");
            }
        }
    }
}

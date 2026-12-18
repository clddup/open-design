use super::{Event, Step, Update};
use anyhow::{Context, Result, ensure};
use design_api::{WIRE_LIMIT, Worker};
use model_gateway::{Gateway, Prompt};
use std::{path::PathBuf, process::Stdio, sync::mpsc::Sender};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::Command,
    sync::oneshot,
    time::{Duration, timeout},
};

pub(super) struct Process {
    pub path: PathBuf,
    pub gateway: Gateway,
    pub model: String,
    pub id: String,
    pub sender: Sender<Update>,
}

impl Process {
    fn send(&self, event: Event) -> Result<()> {
        self.sender
            .send(Update {
                id: self.id.clone(),
                event,
            })
            .map_err(|_| anyhow::anyhow!("host disconnected"))
    }

    pub async fn run(self) {
        let status = match timeout(Duration::from_secs(900), self.drive()).await {
            Ok(Ok(())) => "本次回复已结束".to_owned(),
            Ok(Err(error)) => format!("执行失败：{error:#}"),
            Err(_) => "执行超时，保留已提交内容".to_owned(),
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
        loop {
            let mut line = Vec::new();
            (&mut reader)
                .take(WIRE_LIMIT as u64)
                .read_until(b'\n', &mut line)
                .await?;
            ensure!(line.last() == Some(&b'\n'), "Agent 已退出或消息超限");
            match serde_json::from_slice::<Worker>(&line)? {
                Worker::Finish => {
                    drop(stdin);
                    ensure!(child.wait().await?.success(), "Agent 异常退出");
                    return Ok(());
                }
                Worker::Generate { instructions } => {
                    let response = self.generate(step, &instructions).await?;
                    stdin.write_all(&response).await?;
                    stdin.flush().await?;
                    step = Step::Waiting;
                }
                Worker::Execute { operation } => step = Step::Execute(operation),
                Worker::Retry { problem } => step = Step::Retry(problem),
            }
        }
    }

    async fn observe(&self, step: Step) -> Result<super::Observation> {
        ensure!(!matches!(step, Step::Waiting), "missing operation");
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
        let answer = self
            .gateway
            .generate(request, |delta| {
                if let Err(e) = self.send(Event::Text(delta.into())) {
                    eprintln!("{e}");
                }
            })
            .await?;
        let mut data = serde_json::to_vec(&answer)?;
        ensure!(data.len() < WIRE_LIMIT, "response too large");
        data.push(b'\n');
        Ok(data)
    }
}

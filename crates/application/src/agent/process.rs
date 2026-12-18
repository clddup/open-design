use super::budget::{Budget, Read};
use super::{End, Event, Phase, Step};
use anyhow::{Context, Result, ensure};
use design_api::{Answer, RunStart, ToolReceipt, WIRE_LIMIT, Worker};
use model_gateway::{Gateway, OutputLimit, Prompt, Update};
use std::{path::PathBuf, process::Stdio, sync::mpsc::Sender};
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::Command,
    sync::oneshot,
    time::{Duration, timeout},
};

const IPC_WAIT: Duration = Duration::from_secs(30);

fn focus(instructions: &str, progress: &serde_json::Value) -> String {
    let mut prompt = instructions.to_owned();
    if progress["reworked_ids"]
        .as_array()
        .is_some_and(|ids| !ids.is_empty())
    {
        prompt.push('\n');
        prompt.push_str(include_str!("../../../../skills/rework.md"));
    }
    if progress["repeated_read"] == true {
        prompt.push_str("\nThese targets were already read at this revision. Use the returned evidence. \
            If the request is satisfied, reply now without a tool. Otherwise make the specific missing change.");
    }
    if progress["remaining_after_this"] == 0 {
        prompt.push_str("\nThere is no follow-up turn for another read or review. \
            Use the current canvas to answer briefly or submit a necessary, self-contained edit now. \
            State any unresolved work honestly. Do not promise a later step.");
    }
    prompt
}

const RESUME: &str =
    "The previous response hit its output limit. No operation from that response ran.
Continue from the committed canvas and last tool result. Do not repeat completed edits or narration.
For design work, plan only the next small part and submit one complete edit of a few nodes now.
Never append to partial JSON. If only text remains, finish the reply briefly without repeating it.";

async fn reply(
    stdin: &mut tokio::process::ChildStdin,
    payload: impl serde::Serialize,
) -> Result<()> {
    let mut data = serde_json::to_vec(&payload)?;
    ensure!(data.len() < WIRE_LIMIT, "Agent 消息过大");
    data.push(b'\n');
    timeout(IPC_WAIT, stdin.write_all(&data))
        .await
        .context("Agent 未接收消息")??;
    Ok(())
}

async fn wait(mut child: tokio::process::Child) -> Result<()> {
    ensure!(
        timeout(IPC_WAIT, child.wait())
            .await
            .context("Agent 退出超时")??
            .success(),
        "Agent 异常退出"
    );
    Ok(())
}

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
    pub prompt: String,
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
        let status = match self.drive().await {
            Ok(end) => end,
            Err(e) if e.is::<OutputLimit>() => End::Paused(e.to_string()),
            Err(e) => End::Failed(format!("{e:#}")),
        };
        if let Err(e) = self.send(Event::Stop(status)) {
            eprintln!("{e}");
        }
    }

    fn spawn(&self) -> Result<tokio::process::Child> {
        let mut process = Command::new(&self.path);
        process
            .env_clear()
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        #[cfg(windows)]
        process.creation_flags(0x08000000);
        process
            .spawn()
            .context("无法启动 od-agent，请构建完整工作区")
    }

    async fn drive(&self) -> Result<End> {
        let mut child = self.spawn()?;
        let mut stdin = child.stdin.take().context("agent stdin")?;
        let mut reader = BufReader::new(child.stdout.take().context("agent stdout")?);
        let max_turns = self.gateway.options().max_turns;
        reply(
            &mut stdin,
            RunStart {
                prompt: self.prompt.clone(),
                max_turns,
            },
        )
        .await?;
        let mut observation = Some(self.observe(Step::Start).await?);
        let mut budget = Budget::new(max_turns);
        loop {
            let event = timeout(IPC_WAIT, receive(&mut reader))
                .await
                .context("Agent 进程 30 秒未响应，保留已提交内容")??;
            let step = match event {
                Worker::Generate { instructions } if budget.available() => {
                    let obs = observation.take().context("缺少工具执行结果")?;
                    let answer = self.generate(obs, &instructions, &mut budget).await?;
                    reply(&mut stdin, answer).await?;
                    continue;
                }
                Worker::Finish if observation.is_none() => {
                    drop(stdin);
                    return wait(child).await.map(|_| End::Finished);
                }
                Worker::BudgetReached | Worker::Generate { .. } => {
                    return Ok(End::Paused(budget.pause()));
                }
                Worker::Execute { operation } if observation.is_none() => Step::Execute(operation),
                Worker::Retry { problem } if observation.is_none() => Step::Retry(problem),
                _ => anyhow::bail!("Agent 消息顺序错误"),
            };
            let read = Read::key(&step);
            let obs = self.execute(step).await?;
            budget.record(read, &obs.context)?;
            reply(
                &mut stdin,
                ToolReceipt {
                    result: obs.context["last_tool_result"].clone(),
                },
            )
            .await?;
            observation = Some(obs);
        }
    }

    async fn observe(&self, step: Step) -> Result<super::Observation> {
        let (tx, rx) = oneshot::channel();
        self.send(Event::Observe(step, tx))?;
        rx.await.context("任务已停止")?
    }

    async fn execute(&self, step: Step) -> Result<super::Observation> {
        let mut obs = self.observe(step).await?;
        if let Some(ticket) = obs.review.take() {
            let prompt = Prompt {
                model: &self.model,
                instructions: &ticket.instructions(),
                context: &obs.context,
                images: &obs.images,
            };
            let verdict = self.gateway.review(prompt).await;
            obs = self.observe(Step::Reviewed(ticket, verdict)).await?;
        }
        Ok(obs)
    }

    async fn generate(
        &self,
        mut obs: super::Observation,
        instructions: &str,
        budget: &mut Budget,
    ) -> Result<Answer> {
        let revision = obs.context["revision"].as_u64().context("缺少画布版本")?;
        budget.begin(&mut obs.context);
        let result = self.request(&obs, instructions).await;
        if budget.recovered_revision == Some(revision) || !budget.available() {
            return result;
        }
        let limit = match result {
            Ok(answer) => return Ok(answer),
            Err(error) => error.downcast::<OutputLimit>()?,
        };
        budget.recovered_revision = Some(revision);
        let previous = obs.context["last_tool_result"].take();
        drop(obs);
        let mut next = self.observe(Step::Recover(limit, previous)).await?;
        budget.begin(&mut next.context);
        self.request(&next, &format!("{instructions}\n{RESUME}"))
            .await
    }

    async fn request(&self, obs: &super::Observation, instructions: &str) -> Result<Answer> {
        let focused = focus(instructions, &obs.context["run_progress"]);
        let request = Prompt {
            model: &self.model,
            instructions: &focused,
            context: &obs.context,
            images: &obs.images,
        };
        self.send(Event::Progress(Phase::Waiting))?;
        let answer = self.gateway.generate(request, self.updates()).await?;
        if answer.call.is_some() {
            self.send(Event::Progress(Phase::Validating))?;
        }
        Ok(answer)
    }

    fn updates(&self) -> impl FnMut(Update) {
        let mut last = None;
        move |update| {
            let event = match update {
                Update::Text(text) => Event::Text(false, text),
                Update::Summary(text) => Event::Text(true, text),
                Update::Compacted => Event::Compacted,
                Update::Connected => Event::Progress(Phase::Connected),
                Update::ThinkingText(text) => Event::Thinking(text),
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

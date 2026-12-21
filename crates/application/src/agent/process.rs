use super::budget::{self, Budget};
use super::{End, Event, Phase, Step};
use anyhow::{Context, Result, ensure};
use design_api::{Answer, RunStart, ToolReceipt, WIRE_LIMIT, Worker};
use design_api::{Call, Tool};
use model_gateway::{Gateway, OutputLimit, Prompt, ToolCallProtocolError, Update};
use serde_json::{Value, json};
use std::{path::PathBuf, process::Stdio, sync::mpsc::Sender};
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::Command,
    sync::oneshot,
    time::{Duration, timeout},
};

const IPC_WAIT: Duration = Duration::from_secs(30);

fn focus(instructions: &str, context: &Value) -> String {
    let mut prompt = instructions.to_owned();
    let progress = &context["run_progress"];
    if context["total_nodes"] == 0 {
        prompt.push_str(include_str!("../../../../skills/first-edit.md"));
    }
    if progress["remaining_after_this"] == 0 {
        prompt.push_str("\nThere is no follow-up turn for another read or review. Report unresolved work honestly.");
    }
    if progress["repeated_read"] == true {
        prompt.push_str("\nA previous read repeated an earlier query. Stop inspecting the same detail; make the smallest valid edit or finish with the remaining issue.");
    }
    prompt
}

const RESUME: &str =
    "The previous response hit its output limit. No operation from that response ran.
Continue from the committed canvas and last tool result. Do not repeat completed edits or narration.
Reduce the amount of output if necessary.
Never append to partial JSON. If only text remains, finish the reply briefly without repeating it.";

const TOOL_PROTOCOL_RETRY: &str = "Your previous response violated the tool protocol and nothing was committed. Use registered tools only: one write alone or up to eight independent reads including at most one review.";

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
        let mut observation = Some(self.observe(Step::Start, true).await?);
        let mut budget = Budget::new(max_turns);
        let mut pending = Vec::new();
        loop {
            let event = timeout(IPC_WAIT, receive(&mut reader))
                .await
                .context("Agent 进程 30 秒未响应，保留已提交内容")??;
            let calls = match event {
                Worker::Generate { instructions } if budget.available() => {
                    let obs = observation.take().context("缺少工具执行结果")?;
                    let answer = self.generate(obs, &instructions, &mut budget).await?;
                    reply(&mut stdin, &answer).await?;
                    pending = answer.calls;
                    continue;
                }
                Worker::Finish if pending.is_empty() => {
                    drop(stdin);
                    return wait(child).await.map(|_| End::Finished);
                }
                Worker::BudgetReached | Worker::Generate { .. } => {
                    return Ok(End::Paused(budget.pause()));
                }
                Worker::Execute { calls }
                    if observation.is_none()
                        && calls == pending
                        && design_api::valid_group(&calls) =>
                {
                    calls
                }
                _ => anyhow::bail!("Agent 消息顺序或调用不匹配"),
            };
            pending.clear();
            let (obs, results) = self.group(calls, &mut budget).await?;
            reply(&mut stdin, ToolReceipt { results }).await?;
            observation = Some(obs);
        }
    }

    async fn group(
        &self,
        calls: Vec<Call>,
        budget: &mut Budget,
    ) -> Result<(super::Observation, Vec<Value>)> {
        let mut results = Vec::new();
        let mut latest = None;
        let mut previews = Vec::new();
        let mut revision = None;
        let mut bytes = 0;
        let count = calls.len();
        for (index, call) in calls.into_iter().enumerate() {
            let step = match Tool::parse(&call.name, Value::Object(call.arguments)) {
                Ok(tool) => Step::Execute(tool),
                Err(err) => Step::Retry(err),
            };
            let key = (!design_api::writes(&call.name))
                .then(|| budget::read_key(&step))
                .flatten();
            let mut obs = self.execute(step, index + 1 == count).await?;
            let current = obs.context["revision"].as_u64().context("缺少画布版本")?;
            ensure!(
                revision.replace(current).is_none_or(|v| v == current),
                "批量读取期间画布已变化，请重新读取"
            );
            let receipt = budget.record(&call.name, key, index, &mut obs.context)?;
            bytes += serde_json::to_vec(&receipt)?.len();
            ensure!(bytes < WIRE_LIMIT - 1024, "工具结果过大，请缩小查询范围");
            if let Some(image) = obs.preview.take() {
                previews.push((index, image));
            }
            latest = Some(obs);
            results.push(receipt);
        }
        let mut obs = latest.context("空调用")?;
        attach(&mut obs, previews, &mut results);
        if results.len() == 1 {
            obs.context["last_tool_result"] = results[0].clone();
        } else {
            obs.context["tool_results"] = json!(results);
            if let Some(history) = obs.context["recent_reads"].as_array_mut() {
                history.retain(|v| !results.iter().any(|r| r["result"] == *v));
            }
        }
        Ok((obs, results))
    }

    async fn observe(&self, step: Step, full: bool) -> Result<super::Observation> {
        let (tx, rx) = oneshot::channel();
        self.send(Event::Observe(step, full, tx))?;
        rx.await.context("任务已停止")?
    }

    async fn execute(&self, step: Step, full: bool) -> Result<super::Observation> {
        let mut obs = self.observe(step, full).await?;
        if let Some(ticket) = obs.review.take() {
            let prompt = Prompt {
                model: &self.model,
                instructions: &ticket.instructions(),
                context: &obs.context,
                images: &obs.images,
            };
            let verdict = self.gateway.review(prompt).await;
            obs = self.observe(Step::Reviewed(ticket, verdict), full).await?;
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
        let result = self.request(&mut obs, instructions, budget).await;
        if budget.recovered_revision == Some(revision) || !budget.available() {
            return result;
        }
        let limit = match result {
            Ok(answer) => return Ok(answer),
            Err(error) => error.downcast::<OutputLimit>()?,
        };
        budget.recovered_revision = Some(revision);
        let refreshed = self.observe(Step::Recover(limit), true).await?;
        let mut next = obs;
        next.context["conversation"] = refreshed.context["conversation"].clone();
        budget.begin(&mut next.context);
        self.request(&mut next, &format!("{instructions}\n{RESUME}"), budget)
            .await
    }

    async fn request(
        &self,
        obs: &mut super::Observation,
        instructions: &str,
        budget: &mut Budget,
    ) -> Result<Answer> {
        let focused = focus(instructions, &obs.context);
        let request = Prompt {
            model: &self.model,
            instructions: &focused,
            context: &obs.context,
            images: &obs.images,
        };
        match self.send_generation(request).await {
            Err(error) if error.is::<ToolCallProtocolError>() && budget.available() => {
                budget.begin(&mut obs.context);
                let focused = focus(instructions, &obs.context);
                let retry = format!("{focused}\n\n{TOOL_PROTOCOL_RETRY}");
                self.send_generation(Prompt {
                    model: &self.model,
                    instructions: &retry,
                    context: &obs.context,
                    images: &obs.images,
                })
                .await
            }
            result => result,
        }
    }

    async fn send_generation(&self, request: Prompt<'_>) -> Result<Answer> {
        self.send(Event::Progress(Phase::Waiting))?;
        let answer = self.gateway.generate(request, self.updates()).await?;
        if !answer.calls.is_empty() {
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

fn attach(obs: &mut super::Observation, previews: Vec<(usize, String)>, results: &mut [Value]) {
    if previews.is_empty() {
        return;
    }
    let count = previews.len();
    let mut offset = obs.images.len();
    if let Some(refs) = obs.context["reference_material"].as_array_mut() {
        for item in refs {
            if let Some(n) = item["image_number"].as_u64() {
                offset = offset.min(n as usize - 1);
                item["image_number"] = json!(n as usize + count);
            }
        }
    }
    for (index, image) in previews {
        obs.images.insert(offset, image);
        offset += 1;
        results[index]["result"]["image_number"] = json!(offset);
    }
}

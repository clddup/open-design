//! Rig owns protocol encoding, SSE framing and completion decoding. Keep OpenDesign's
//! redirect policy, idle deadline, response budget and gateway-specific end-of-stream rule.
use super::*;
use futures::stream::try_unfold;
use rig_core::{
    ProviderError,
    driver::{Exchange, Opened, Opening, Transport},
    http_client::framing::Framer,
    wire::{Body, Encoded, Framing, Wire, WireFrame},
};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};
use tokio::sync::mpsc::UnboundedSender;

// API-key inference only. Model discovery does not borrow a CLI identity.
fn inference_headers(
    provider: Provider,
    request: reqwest::RequestBuilder,
) -> reqwest::RequestBuilder {
    match provider {
        Provider::Anthropic => request
            .header("User-Agent", "claude-cli/2.1.322 (external, sdk-cli)")
            .header("X-App", "cli"),
        Provider::OpenAi | Provider::Responses => request.header("User-Agent", codex_agent()),
    }
}

fn codex_agent() -> String {
    use std::env::consts::{ARCH, OS};
    let system = match OS {
        "macos" => "Mac OS",
        "windows" => "Windows",
        "linux" => "Linux",
        other => other,
    };
    let arch = if ARCH == "aarch64" { "arm64" } else { ARCH };
    format!("codex-app-server/0.169.0 ({system}; {arch})")
}

#[derive(Clone)]
pub(super) struct Http {
    pub gateway: Gateway,
    pub notices: UnboundedSender<Update>,
    pub failure: Arc<Mutex<Option<anyhow::Error>>>,
}

impl Http {
    fn notice(&self, event: Update) -> Result<()> {
        self.notices.send(event).context("模型请求已停止")
    }

    fn fail(&self, e: anyhow::Error) -> ProviderError {
        *self.failure.lock().unwrap_or_else(|e| e.into_inner()) = Some(e);
        ProviderError::Provider("gateway".into())
    }

    async fn open(&self, payload: Encoded) -> Result<Opened<WireFrame>> {
        let (parts, body) = payload.request.into_parts();
        let Body::Bytes(body) = body else {
            anyhow::bail!("模型请求格式不受支持")
        };
        let gateway = &self.gateway;
        let url = gateway.base.join(gateway.provider.path())?;
        let mut request = inference_headers(
            gateway.provider,
            gateway.authorize(gateway.client.post(url)),
        );
        // Keep Rig's feature flags, never copy its destination or credentials.
        if gateway.provider == Provider::Anthropic
            && let Some(beta) = parts.headers.get("anthropic-beta")
        {
            request = request.header("anthropic-beta", beta.to_str()?);
        }
        let response = request
            .header("Content-Type", "application/json")
            .header("Accept", "text/event-stream")
            .body(body)
            .send()
            .await
            .map_err(request_error)?
            .error_for_status()
            .map_err(request_error)?;
        self.notice(Update::Connected)?;
        let state = (self.clone(), Frames::new(response, gateway.provider)?);
        Ok(Opened::new(try_unfold(
            state,
            |(http, mut frames)| async move {
                let frame = frames.next(&http).await.map_err(|err| http.fail(err))?;
                Ok(frame.map(|frame| (frame, (http, frames))))
            },
        )))
    }
}

impl<W: Wire<Payload = Encoded, Frame = WireFrame>> Transport<W> for Http {
    fn send(&self, payload: Encoded, _: Exchange) -> Opening<WireFrame> {
        let http = self.clone();
        Opening::new(async move { http.open(payload).await.map_err(|e| http.fail(e)) })
    }
}

struct Frames {
    response: reqwest::Response,
    provider: Provider,
    framer: Framer,
    queue: VecDeque<WireFrame>,
    total: usize,
    ended: bool,
    await_usage: bool,
    chat_tool: bool,
    arguments: usize,
}

impl Frames {
    fn new(response: reqwest::Response, provider: Provider) -> Result<Self> {
        Ok(Self {
            response,
            provider,
            framer: Framing::Sse.framer().context("SSE unavailable")?,
            queue: VecDeque::new(),
            total: 0,
            ended: false,
            await_usage: false,
            chat_tool: false,
            arguments: 0,
        })
    }

    async fn next(&mut self, http: &Http) -> Result<Option<WireFrame>> {
        if std::mem::take(&mut self.await_usage) {
            // Chat may send usage after finish_reason. A missing trailer must not
            // turn an already known length stop into a network timeout.
            let Ok(Ok(Some(frame))) =
                tokio::time::timeout(Duration::from_millis(300), self.read_frame()).await
            else {
                return Ok(None);
            };
            let usage = serde_json::from_slice::<Value>(frame.as_bytes()).is_ok_and(|v| {
                v["usage"].is_object() && v["choices"].as_array().is_some_and(Vec::is_empty)
            });
            return Ok(usage.then_some(frame));
        }
        if self.ended {
            return Ok(None);
        }
        let Some(mut frame) = self.read_frame().await? else {
            return Ok(None);
        };
        self.ended = self.terminal(&mut frame, http)?;
        Ok(Some(frame))
    }

    async fn read_frame(&mut self) -> Result<Option<WireFrame>> {
        loop {
            if let Some(frame) = self.queue.pop_front() {
                return Ok(Some(frame));
            }
            let start = tokio::time::Instant::now();
            let chunk = self
                .response
                .chunk()
                .await
                .map_err(|e| read_error(e, start.elapsed()))?;
            let Some(bytes) = chunk else {
                return Ok(self.framer.finish());
            };
            if self.total == 0 {
                ensure!(
                    bytes.trim_ascii_start().first() != Some(&b'{'),
                    "模型服务未返回流式响应，请检查协议或网关设置"
                );
            }
            self.total += bytes.len();
            ensure!(self.total <= design_api::WIRE_LIMIT * 4, "模型响应过大");
            for frame in self.framer.push(&bytes) {
                self.queue
                    .push_back(frame.map_err(|_| anyhow::anyhow!("模型事件过大"))?);
            }
        }
    }
    fn terminal(&mut self, frame: &mut WireFrame, http: &Http) -> Result<bool> {
        if frame.as_bytes() == b"[DONE]" {
            return Ok(true);
        }
        let mut value: Value =
            serde_json::from_slice(frame.as_bytes()).context("模型事件格式错误")?;
        ensure!(value.get("error").is_none(), "模型服务返回流错误");
        match self.provider {
            Provider::OpenAi => {
                let choice = &value["choices"][0];
                self.chat_tool |= choice["delta"]["tool_calls"]
                    .as_array()
                    .is_some_and(|a| !a.is_empty());
                if let Some(reason) = choice["finish_reason"].as_str() {
                    self.await_usage = reason == "length" && !value["usage"].is_object();
                    ensure!(
                        reason == "length"
                            || matches!(reason, "tool_calls" | "stop")
                                && (reason == "tool_calls") == self.chat_tool,
                        "模型未完成响应"
                    );
                    return Ok(true);
                }
            }
            Provider::Responses => self.responses(&value, http)?,
            Provider::Anthropic => {
                if value["delta"]["stop_reason"] == "model_context_window_exceeded" {
                    anyhow::bail!("模型上下文窗口不足，请减少引用或选择更大的窗口");
                }
                // Some gateways omit the block number for a standalone text delta.
                if value["type"] == "content_block_delta"
                    && value["delta"]["type"] == "text_delta"
                    && value.get("index").is_none()
                {
                    value["index"] = json!(0);
                    *frame = WireFrame::Text(value.to_string());
                }
            }
        }
        Ok(false)
    }

    // Rig may coalesce deltas without an item ID. Report progress only, never
    // assemble or execute a call from those fragments.
    fn responses(&mut self, event: &Value, http: &Http) -> Result<()> {
        // Rig merges raw reasoning and summaries. Only an explicitly labelled
        // summary may become persistent conversation history.
        if let Some(delta) = event["delta"].as_str().filter(|s| !s.is_empty()) {
            match event["type"].as_str() {
                Some("response.reasoning_summary_text.delta") => {
                    return http.notice(Update::Summary(delta.into()));
                }
                Some("response.reasoning_text.delta") => {
                    return http.notice(Update::ThinkingText(delta.into()));
                }
                _ => {}
            }
        }
        if event["type"] == "response.function_call_arguments.delta" {
            if let Some(delta) = event["delta"].as_str().filter(|s| !s.is_empty()) {
                self.arguments += delta.len();
                ensure!(self.arguments < design_api::WIRE_LIMIT / 2, "模型输出过大");
                http.notice(Update::Arguments(self.arguments))?;
            }
        } else if event["type"] == "response.completed" {
            let response = &event["response"];
            ensure!(response["status"] == "completed", "模型响应中断");
            let items = response["output"].as_array().context("模型响应缺少输出")?;
            let mut calls = items.iter().filter(|i| i["type"] == "function_call");
            if let Some(call) = calls.next() {
                ensure!(
                    calls.next().is_none() && call.get("status").is_none_or(|s| s == "completed"),
                    "模型未完成单个操作"
                );
                let size = call["arguments"]
                    .as_str()
                    .context("模型缺少操作参数")?
                    .len();
                if size > self.arguments {
                    http.notice(Update::Arguments(size))?;
                }
            } else {
                ensure!(self.arguments == 0, "模型未完成操作");
            }
        }
        Ok(())
    }
}

fn read_error(error: reqwest::Error, elapsed: std::time::Duration) -> anyhow::Error {
    if error.is_timeout() && elapsed >= super::READ_TIMEOUT {
        anyhow::anyhow!(
            "模型响应中断：{} 秒未收到数据",
            super::READ_TIMEOUT.as_secs()
        )
    } else if error.is_timeout() {
        anyhow::anyhow!("读取模型响应超时")
    } else {
        anyhow::anyhow!("模型响应中断：{}", error.without_url())
    }
}

use super::transport::Http;
use super::*;
use futures::StreamExt;
use rig_core::{
    ProviderError,
    completion::{CompletionRequest, CompletionResponse, FinishReason, ToolDefinition},
    driver::Model,
    message::{DocumentSourceKind, Image, ImageMediaType, ToolName, UserContent},
    providers::{
        anthropic::wire::AnthropicConfig,
        openai::{OpenAIConfig, responses_api::wire::Responses},
    },
    streaming::{Item, PartKind, StreamEvent},
};

/// Only emitted for an explicit protocol length stop, never for a broken stream.
#[derive(Debug)]
pub struct OutputLimit(String);

impl std::fmt::Display for OutputLimit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for OutputLimit {}

#[derive(Debug)]
pub enum ToolCallProtocolError {
    Unknown(String),
    Multiple,
}

impl std::fmt::Display for ToolCallProtocolError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unknown(name) => {
                write!(f, "模型调用了未注册操作“{name}”，本次未提交，请重新生成")
            }
            Self::Multiple => f.write_str(
                "模型同时发起了多个设计操作，每次只能提交一个操作，本次未提交，请重新生成",
            ),
        }
    }
}

impl std::error::Error for ToolCallProtocolError {}

#[derive(Debug, Clone, PartialEq)]
pub enum Update {
    Compacted,
    Connected,
    Thinking,
    ThinkingText(String),
    Summary(String),
    Text(String),
    Arguments(usize),
}

impl Gateway {
    fn build(&self, prompt: &Prompt<'_>, tools: bool) -> Result<(CompletionRequest, bool)> {
        let model = self
            .models
            .iter()
            .find(|m| m.id == prompt.model)
            .context("未配置的模型")?;
        let options = self.options.for_model(model);
        let specs = tools.then(|| TOOLS.as_slice());
        let packed = options.context(prompt, specs)?;
        let mut parts = vec![UserContent::text(packed.text)];
        for (index, image) in packed.images.into_iter().enumerate() {
            if let Some((at, label)) = &packed.boundary
                && index == *at
            {
                parts.push(UserContent::text(label.clone()));
            }
            parts.push(UserContent::Image(Image {
                media_type: Some(ImageMediaType::PNG),
                data: DocumentSourceKind::Base64(image.to_owned()),
                detail: None,
                native: None,
            }));
        }
        let mut req = CompletionRequest::new(parts).preamble(prompt.instructions);
        let mut extra = self.parameters(options.max_output);
        if self.provider == Provider::Anthropic {
            req.max_tokens = Some(options.output_reserve() as u64);
        }
        if let Some(specs) = specs {
            for spec in specs {
                req = req.tool(ToolDefinition::new(
                    ToolName::new(spec.name.clone())?,
                    &spec.description,
                    spec.parameters.clone(),
                ));
            }
            if self.provider == Provider::Anthropic {
                extra["tool_choice"] = json!({"type":"auto","disable_parallel_tool_use":true});
            } else {
                extra["parallel_tool_calls"] = json!(false);
            }
        }
        req.additional_params = Some(extra);
        Ok((req, packed.compressed))
    }

    pub(super) async fn complete(
        &self,
        prompt: Prompt<'_>,
        tools: bool,
        mut update: impl FnMut(Update),
    ) -> Result<Answer> {
        let (notices, mut receiver) = tokio::sync::mpsc::unbounded_channel();
        let http = Http {
            gateway: self.clone(),
            notices,
            failure: Default::default(),
        };
        let (req, compressed) = self.build(&prompt, tools)?;
        if compressed {
            update(Update::Compacted);
        }
        let model = prompt.model;
        let openai = || OpenAIConfig::new(self.key.clone()).with_base_url(self.base.to_string());
        let mut stream = match self.provider {
            Provider::OpenAi => Model::new(openai().chat(model), http.clone()).stream(req),
            Provider::Responses => {
                Model::new(Responses::new(openai(), model), http.clone()).stream(req)
            }
            Provider::Anthropic => Model::new(
                AnthropicConfig::new(self.key.clone())
                    .with_base_url(&self.base)
                    .completion(model),
                http.clone(),
            )
            .stream(req),
        }
        .map_err(|_| anyhow::anyhow!("无法构建模型请求，请检查模型配置"))?;
        let mut progress = Progress::default();
        loop {
            let item = tokio::select! {
                biased;
                Some(notice)=receiver.recv()=>{update(notice);continue;}
                item=stream.next()=>item,
            };
            while let Ok(notice) = receiver.try_recv() {
                update(notice);
            }
            let Some(item) = item else { break };
            if let Item::Event(event) = item.map_err(|e| http.error(e))? {
                progress.event(self.provider, event, &mut update)?;
            }
        }
        let response = stream.finish().await.map_err(|e| http.error(e))?;
        progress.finish(response, update)
    }
}

impl Http {
    fn error(&self, e: ProviderError) -> anyhow::Error {
        if let Some(error) = self
            .failure
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            return error;
        }
        match e {
            ProviderError::Truncated => anyhow::anyhow!("模型连接中断，未提交不完整的操作"),
            ProviderError::Stalled(d) => {
                anyhow::anyhow!("模型响应中断：{} 秒未收到事件", d.as_secs())
            }
            _ => anyhow::anyhow!("模型响应格式错误，未提交不完整的操作"),
        }
    }
}

#[derive(Default)]
struct Progress {
    text: String,
    bytes: usize,
}

impl Progress {
    fn event(
        &mut self,
        provider: Provider,
        event: StreamEvent,
        mut update: impl FnMut(Update),
    ) -> Result<()> {
        match event {
            StreamEvent::Text { text, .. } => {
                self.text.push_str(&text);
                update(Update::Text(text));
            }
            StreamEvent::Start {
                kind: PartKind::Reasoning,
                ..
            } => update(Update::Thinking),
            StreamEvent::Reasoning { text, .. }
                if provider != Provider::Responses && !text.is_empty() =>
            {
                update(Update::ThinkingText(text))
            }
            StreamEvent::Arguments { json, .. }
                if provider != Provider::Responses && !json.is_empty() =>
            {
                self.bytes += json.len();
                update(Update::Arguments(self.bytes));
            }
            _ => {}
        }
        ensure!(
            self.text.len() + self.bytes < design_api::WIRE_LIMIT / 2,
            "模型输出过大"
        );
        Ok(())
    }

    fn finish(
        self,
        response: CompletionResponse,
        mut update: impl FnMut(Update),
    ) -> Result<Answer> {
        let reason = response.finish_reason();
        if reason == Some(FinishReason::Length) {
            return Err(self.output_limit(&response).into());
        }
        ensure!(
            response.unfinished_calls().next().is_none(),
            "模型未完成操作"
        );
        let mut calls = response.tool_calls();
        let call = if let Some(call) = calls.next() {
            if calls.next().is_some() {
                return Err(ToolCallProtocolError::Multiple.into());
            }
            let name = call.function.name.as_str();
            if !TOOLS.iter().any(|s| s.name == name) {
                return Err(ToolCallProtocolError::Unknown(name.into()).into());
            }
            ensure!(reason == Some(FinishReason::ToolCalls), "模型未完成操作");
            Some(Call {
                name: name.into(),
                arguments: call.function.arguments.clone(),
            })
        } else {
            ensure!(
                reason == Some(FinishReason::Stop) && self.bytes == 0,
                "模型响应中断"
            );
            None
        };
        let text = response.text();
        let tail = text.strip_prefix(&self.text).context("模型响应不一致")?;
        if !tail.is_empty() {
            update(Update::Text(tail.into()));
        }
        ensure!(!text.trim().is_empty() || call.is_some(), "模型返回空响应");
        Ok(Answer { text, call })
    }

    fn output_limit(&self, response: &CompletionResponse) -> OutputLimit {
        let usage = &response.usage;
        let mut counts = Vec::new();
        if let Some(total) = usage.output_tokens {
            counts.push(format!("输出 {total}"));
        }
        if let Some(reasoning) = usage.reasoning_tokens {
            counts.push(format!("推理 {reasoning}"));
        }
        let detail = if self.bytes > 0
            || response.tool_calls().next().is_some()
            || response.unfinished_calls().next().is_some()
        {
            "本次设计操作未提交，请分小批继续"
        } else if self.text.trim().is_empty()
            && response.text().trim().is_empty()
            && (usage.reasoning_tokens.is_some_and(|n| n > 0) || !response.reasoning().is_empty())
        {
            "仅收到思考，未收到正文或设计操作。可降低思考强度后重试"
        } else {
            "本次输出被截断，未提交本次操作"
        };
        let mut message = format!("模型达到输出上限，{detail}。");
        if !counts.is_empty() {
            message.push_str(&format!("（{} tokens）", counts.join("，")));
        }
        OutputLimit(message)
    }
}

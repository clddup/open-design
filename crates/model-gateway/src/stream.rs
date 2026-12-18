use super::{Answer, Provider};
use anyhow::{Context, Result, ensure};
use design_api::WIRE_LIMIT;
use serde_json::Value;

const OUTPUT_LIMIT: &str = "模型达到输出上限，未提交本次未完成的操作";

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Update<'a> {
    Connected,
    Thinking,
    ThinkingText(&'a str),
    Summary(&'a str),
    Text(&'a str),
    Arguments(usize),
}

#[derive(Default)]
struct Stream {
    text: String,
    name: String,
    args: String,
    complete: bool,
    block: Option<u64>,
    response_args: usize,
}

fn report_thinking(event: &Value, update: &mut impl FnMut(Update<'_>)) {
    let delta = &event["choices"][0]["delta"];
    if event["type"] == "response.reasoning_summary_text.delta" {
        if let Some(summary) = event["delta"].as_str().filter(|s| !s.is_empty()) {
            update(Update::Summary(summary));
        }
        return;
    }
    let text =
        if event["type"] == "content_block_delta" && event["delta"]["type"] == "thinking_delta" {
            event["delta"]["thinking"].as_str()
        } else {
            ["reasoning_content", "reasoning"]
                .iter()
                .filter_map(|key| delta[*key].as_str())
                .find(|s| !s.is_empty())
        };
    if let Some(text) = text.filter(|s| !s.is_empty()) {
        update(Update::ThinkingText(text));
    } else if event["type"] == "response.output_item.added" && event["item"]["type"] == "reasoning"
    {
        update(Update::Thinking);
    }
}

impl Stream {
    fn consume(
        &mut self,
        provider: Provider,
        event: &Value,
        update: impl FnMut(Update<'_>),
    ) -> Result<()> {
        ensure!(event.get("error").is_none(), "模型服务返回流错误");
        let previous = (self.text.len(), self.args.len());
        let result = match provider {
            Provider::Anthropic if event["type"] == "message_stop" => {
                anyhow::bail!("模型未完成响应")
            }
            Provider::Anthropic => self.anthropic(event),
            Provider::OpenAi => self.openai(event),
            Provider::Responses => self.responses(event),
        };
        ensure!(
            self.text.len() + self.args.len() < WIRE_LIMIT / 2,
            "model output too large"
        );
        self.report(event, previous, update);
        result
    }

    fn report(
        &mut self,
        event: &Value,
        previous: (usize, usize),
        mut update: impl FnMut(Update<'_>),
    ) {
        report_thinking(event, &mut update);
        if self.text.len() > previous.0 {
            update(Update::Text(&self.text[previous.0..]));
        }
        if event["type"] == "response.function_call_arguments.delta"
            && let Some(part) = event["delta"].as_str().filter(|part| !part.is_empty())
        {
            self.response_args += part.len();
            update(Update::Arguments(self.response_args));
        } else if self.args.len() > previous.1.max(self.response_args) {
            update(Update::Arguments(self.args.len()));
        }
    }

    fn openai(&mut self, event: &Value) -> Result<()> {
        let Some(choice) = event["choices"].get(0) else {
            return Ok(());
        };
        let delta = &choice["delta"];
        if let Some(text) = delta["content"].as_str() {
            self.text.push_str(text);
        }
        if let Some(calls) = delta["tool_calls"].as_array() {
            for call in calls {
                ensure!(call["index"] == 0, "multiple calls not allowed");
                let f = &call["function"];
                if let Some(name) = f["name"].as_str() {
                    self.name.push_str(name);
                }
                if let Some(args) = f["arguments"].as_str() {
                    self.args.push_str(args);
                }
            }
        }
        if let Some(reason) = choice["finish_reason"].as_str() {
            ensure!(reason != "length", OUTPUT_LIMIT);
            ensure!(
                matches!(reason, "stop" | "tool_calls"),
                "incomplete generation: {reason}"
            );
            ensure!(
                (reason == "tool_calls") != self.name.is_empty(),
                "mismatched finish reason"
            );
            self.complete = true;
        }
        Ok(())
    }

    fn responses(&mut self, event: &Value) -> Result<()> {
        match event["type"].as_str() {
            Some("response.output_text.delta" | "response.refusal.delta") => {
                self.text
                    .push_str(event["delta"].as_str().context("text delta")?);
            }
            Some("response.incomplete")
                if event["response"]["incomplete_details"]["reason"] == "max_output_tokens" =>
            {
                anyhow::bail!(OUTPUT_LIMIT)
            }
            Some("response.failed" | "response.incomplete" | "error") => {
                anyhow::bail!("模型未完成响应")
            }
            Some("response.completed") => {
                self.completed_response(&event["response"])?;
            }
            _ => {}
        }
        Ok(())
    }

    fn completed_response(&mut self, response: &Value) -> Result<()> {
        ensure!(response["status"] == "completed", "incomplete response");
        // Only the completed envelope can authorize a tool invocation. Partial JSON is never executed.
        let mut text = String::new();
        for item in response["output"]
            .as_array()
            .context("missing response output")?
        {
            match item["type"].as_str() {
                Some("function_call") => {
                    ensure!(
                        self.name.is_empty() && item["name"] == "design",
                        "unexpected tool"
                    );
                    ensure!(
                        item["status"].is_null() || item["status"] == "completed",
                        "incomplete call"
                    );
                    self.name = "design".into();
                    self.args = item["arguments"]
                        .as_str()
                        .context("missing arguments")?
                        .into();
                    ensure!(!self.args.is_empty(), "empty arguments");
                }
                Some("message") => {
                    for part in item["content"].as_array().context("message content")? {
                        if let Some(t) = part["text"].as_str().or_else(|| part["refusal"].as_str())
                        {
                            text.push_str(t);
                        }
                    }
                }
                Some("reasoning") => {}
                _ => anyhow::bail!("unexpected response output"),
            }
        }
        ensure!(text.starts_with(&self.text), "inconsistent response text");
        self.text = text;
        self.complete = true;
        Ok(())
    }

    fn anthropic(&mut self, event: &Value) -> Result<()> {
        let block = &event["content_block"];
        let delta = &event["delta"];
        match event["type"].as_str() {
            Some("content_block_start") if block["type"] == "tool_use" => {
                ensure!(self.name.is_empty(), "multiple calls not allowed");
                self.block = Some(event["index"].as_u64().context("missing block index")?);
                self.name = block["name"].as_str().context("tool name")?.into();
            }
            Some("content_block_delta") if delta["type"] == "text_delta" => {
                self.text
                    .push_str(delta["text"].as_str().context("text delta")?);
            }
            Some("content_block_delta") if delta["type"] == "input_json_delta" => {
                ensure!(
                    self.block.is_some() && self.block == event["index"].as_u64(),
                    "wrong tool index"
                );
                self.args
                    .push_str(delta["partial_json"].as_str().context("argument delta")?);
            }
            Some("message_delta") => {
                ensure!(delta["stop_reason"] != "max_tokens", OUTPUT_LIMIT);
                ensure!(
                    matches!(
                        delta["stop_reason"].as_str(),
                        Some("end_turn" | "tool_use" | "stop_sequence")
                    ),
                    "incomplete generation"
                );
                ensure!(
                    (delta["stop_reason"] == "tool_use") != self.name.is_empty(),
                    "mismatched stop reason"
                );
                self.complete = true;
            }
            _ => {}
        }
        Ok(())
    }

    fn finish(self) -> Result<Answer> {
        ensure!(self.complete, "模型连接中断，未提交不完整的操作");
        ensure!(
            self.name == "design" || (self.name.is_empty() && self.args.is_empty()),
            "unexpected tool"
        );
        ensure!(
            !self.text.trim().is_empty() || !self.args.is_empty(),
            "empty response"
        );
        Ok(Answer {
            text: self.text,
            arguments: (!self.name.is_empty()).then_some(self.args),
        })
    }
}

pub(super) async fn read(
    mut response: reqwest::Response,
    provider: Provider,
    mut update: impl FnMut(Update<'_>),
) -> Result<Answer> {
    let mut stream = Stream::default();
    let mut buffer = Vec::<u8>::new();
    let mut total = 0;
    loop {
        let started = tokio::time::Instant::now();
        let Some(chunk) = response
            .chunk()
            .await
            .map_err(|error| read_error(error, started.elapsed()))?
        else {
            break;
        };
        if total == 0 {
            ensure!(
                chunk.trim_ascii_start().first() != Some(&b'{'),
                "模型服务未返回流式响应，请检查协议或网关设置"
            );
        }
        total += chunk.len();
        ensure!(total <= WIRE_LIMIT * 4, "response too large");
        buffer.extend_from_slice(&chunk);
        let mut start = 0;
        while let Some(end) = buffer[start..].iter().position(|&c| c == b'\n') {
            let line = std::str::from_utf8(&buffer[start..start + end])?.trim();
            start += end + 1;
            let Some(raw) = line.strip_prefix("data:").map(str::trim) else {
                continue;
            };
            if raw == "[DONE]" {
                return stream.finish();
            }
            let event: Value = serde_json::from_str(raw)?;
            stream.consume(provider, &event, &mut update)?;
            if stream.complete {
                return stream.finish();
            }
        }
        buffer.drain(..start);
    }
    stream.finish()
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn thinking_preview_excludes_empty_markers_and_opaque_data() {
        let mut parts = Vec::new();
        for event in [
            json!({"choices":[{"delta":{"reasoning":"","reasoning_content":""}}]}),
            json!({"choices":[{"delta":{"reasoning":"a","reasoning_content":"a"}}]}),
            json!({"type":"content_block_delta","delta":{"type":"thinking_delta","thinking":"b"}}),
            json!({"type":"content_block_delta","delta":{"type":"signature_delta","signature":"opaque"}}),
            json!({"type":"content_block_start","content_block":{"type":"redacted_thinking","data":"opaque"}}),
            json!({"type":"response.output_item.added","item":{"type":"reasoning","encrypted_content":"opaque"}}),
            json!({"type":"response.reasoning_summary_text.delta","delta":"c"}),
        ] {
            report_thinking(&event, &mut |update| match update {
                Update::ThinkingText(t) => parts.push(format!("preview:{t}")),
                Update::Summary(t) => parts.push(format!("summary:{t}")),
                Update::Thinking => parts.push("marker".into()),
                _ => panic!("unrelated event"),
            });
        }
        assert_eq!(parts, ["preview:a", "preview:b", "marker", "summary:c"]);
    }

    #[test]
    fn responses_reports_argument_bytes_once_with_or_without_deltas() {
        let completed = json!({"type":"response.completed","response":{
            "status":"completed","output":[{"type":"function_call","name":"design","arguments":"{}"}]
        }});
        for parts in [vec!["{", "}"], vec!["{"], vec![]] {
            let mut s = Stream::default();
            let mut sizes = Vec::new();
            let mut report = |update: Update<'_>| {
                if let Update::Arguments(size) = update {
                    sizes.push(size);
                }
            };
            for part in &parts {
                let event = json!({"type":"response.function_call_arguments.delta","delta":part});
                s.consume(Provider::Responses, &event, &mut report).unwrap();
            }
            s.consume(Provider::Responses, &completed, report).unwrap();
            assert_eq!(
                sizes,
                if parts.is_empty() {
                    vec![2]
                } else {
                    vec![1, 2]
                }
            );
            assert_eq!(s.finish().unwrap().arguments.as_deref(), Some("{}"));
        }
    }

    #[test]
    fn output_limit_keeps_streamed_text_but_rejects_complete_json() {
        let cases = [
            (
                Provider::OpenAi,
                vec![json!({"choices":[{"delta":{"content":"已读","tool_calls":[
                    {"index":0,"function":{"name":"design","arguments":"{}"}}
                ]},"finish_reason":"length"}]})],
            ),
            (
                Provider::Responses,
                vec![
                    json!({"type":"response.output_text.delta","delta":"已读"}),
                    json!({"type":"response.function_call_arguments.delta","delta":"{}"}),
                    json!({"type":"response.incomplete","response":{
                        "incomplete_details":{"reason":"max_output_tokens"}
                    }}),
                ],
            ),
            (
                Provider::Anthropic,
                vec![
                    json!({"type":"content_block_delta","delta":{"type":"text_delta","text":"已读"}}),
                    json!({"type":"content_block_start","index":1,"content_block":{"type":"tool_use","name":"design"}}),
                    json!({"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{}"}}),
                    json!({"type":"message_delta","delta":{"stop_reason":"max_tokens"}}),
                ],
            ),
        ];
        for (provider, events) in cases {
            let mut s = Stream::default();
            let mut text = String::new();
            let result = events.iter().try_for_each(|event| {
                s.consume(provider, event, |update| {
                    if let Update::Text(t) = update {
                        text.push_str(t);
                    }
                })
            });
            assert_eq!(text, "已读");
            assert!(result.unwrap_err().to_string().contains("输出上限"));
            assert!(s.finish().is_err());
        }
    }

    #[test]
    fn truncated_tool_never_executes() {
        let mut s = Stream::default();
        s.openai(&json!({"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"name":"design","arguments":"{}"}}]}}]})).unwrap();
        assert!(s.finish().is_err());
    }
    #[test]
    fn responses_requires_complete_single_tool() {
        let mut s = Stream::default();
        s.responses(&json!({"type":"response.function_call_arguments.delta","delta":"{}"}))
            .unwrap();
        assert!(s.finish().is_err());
        let call = json!({"type":"function_call","name":"design","arguments":"{}"});
        let mut s = Stream::default();
        assert!(s.responses(&json!({"type":"response.completed","response":{"status":"completed","output":[call,call]}})).is_err());
        assert!(s.finish().is_err());
    }

    #[test]
    fn anthropic_tool_requires_matching_index() {
        let mut s = Stream::default();
        s.anthropic(&json!({"type":"content_block_start","index":1,"content_block":{"type":"tool_use","name":"design"}})).unwrap();
        let mut payload = json!({"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{}"}});
        assert!(s.anthropic(&payload).is_err());
        payload["index"] = json!(1);
        s.anthropic(&payload).unwrap();
        s.anthropic(&json!({"type":"message_delta","delta":{"stop_reason":"tool_use"}}))
            .unwrap();
        assert_eq!(s.finish().unwrap().arguments.unwrap(), "{}");
    }
}

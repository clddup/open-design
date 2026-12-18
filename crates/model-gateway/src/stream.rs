use super::{Answer, Provider};
use anyhow::{Context, Result, ensure};
use design_api::WIRE_LIMIT;
use serde_json::Value;

#[derive(Default)]
struct Stream {
    text: String,
    name: String,
    args: String,
    complete: bool,
    block: Option<u64>,
}

impl Stream {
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
    mut update: impl FnMut(&str),
) -> Result<Answer> {
    let mut stream = Stream::default();
    let mut buffer = Vec::<u8>::new();
    let mut total = 0;
    while let Some(chunk) = response.chunk().await? {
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
            ensure!(event.get("error").is_none(), "模型服务返回流错误");
            let previous = stream.text.len();
            match provider {
                Provider::Anthropic if event["type"] == "message_stop" => return stream.finish(),
                Provider::Anthropic => stream.anthropic(&event)?,
                Provider::OpenAi => stream.openai(&event)?,
            }
            ensure!(
                stream.text.len() + stream.args.len() < WIRE_LIMIT / 2,
                "model output too large"
            );
            if stream.text.len() > previous {
                update(&stream.text[previous..]);
            }
        }
        buffer.drain(..start);
    }
    stream.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn truncated_tool_never_executes() {
        let mut s = Stream::default();
        s.openai(&json!({"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"name":"design","arguments":"{}"}}]}}]})).unwrap();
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

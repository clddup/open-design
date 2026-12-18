use anyhow::{Context, Result, ensure};
use design_api::{Answer, tool_schema};
use reqwest::{Client, Url};
use serde_json::{Value, json};
use std::time::Duration;

const READ_TIMEOUT: Duration = Duration::from_secs(120);

mod catalog;
mod stream;
pub use catalog::Provider;
pub use stream::Update;

#[derive(Clone)]
pub struct Gateway {
    provider: Provider,
    base: Url,
    key: String,
    client: Client,
    pub models: Vec<String>,
}

pub struct Prompt<'a> {
    pub model: &'a str,
    pub instructions: &'a str,
    pub context: &'a Value,
    pub images: &'a [String],
}

impl Gateway {
    pub fn from_env() -> Result<Self> {
        let env = |key| std::env::var(key).unwrap_or_default();
        Self::new(
            &env("OD_PROVIDER"),
            &env("OD_API_URL"),
            env("OD_API_KEY"),
            &env("OD_MODEL"),
        )
    }

    pub fn new(name: &str, url: &str, key: String, models: &str) -> Result<Self> {
        Self::connect(name, url, key, None)?.with_models(models)
    }

    pub fn label(&self) -> String {
        self.base.origin().ascii_serialization()
    }

    pub async fn generate(
        &self,
        prompt: Prompt<'_>,
        update: impl FnMut(Update<'_>),
    ) -> Result<Answer> {
        self.request(prompt, true, update).await
    }

    /// Separate turn with no design tools, author transcript or streaming UI messages.
    pub async fn review(&self, prompt: Prompt<'_>) -> Result<String> {
        let answer = self.request(prompt, false, |_| {}).await?;
        ensure!(
            answer.arguments.is_none()
                && !answer.text.trim().is_empty()
                && answer.text.len() <= 16384,
            "无效的视觉复核结果"
        );
        Ok(answer.text)
    }

    async fn request(
        &self,
        prompt: Prompt<'_>,
        tools: bool,
        mut update: impl FnMut(Update<'_>),
    ) -> Result<Answer> {
        ensure!(
            self.models.iter().any(|m| m == prompt.model),
            "未配置的模型"
        );
        let request = self.authorize(self.client.post(self.base.join(self.provider.path())?));
        let mut content =
            vec![json!({"type":"text","text":serde_json::to_string(prompt.context)?})];
        let mut body = match self.provider {
            Provider::OpenAi => {
                for png in prompt.images {
                    content.push(json!({"type":"image_url","image_url":{"url":format!("data:image/png;base64,{png}")}}));
                }
                json!({"model":prompt.model,"stream":true,
                    "messages":[{"role":"system","content":prompt.instructions},{"role":"user","content":content}]})
            }
            Provider::Responses => {
                content[0]["type"] = json!("input_text");
                for png in prompt.images {
                    content.push(json!({"type":"input_image","image_url":format!("data:image/png;base64,{png}")}));
                }
                json!({"model":prompt.model,"stream":true,"store":false,
                    "instructions":prompt.instructions,"input":[{"role":"user","content":content}]})
            }
            Provider::Anthropic => {
                for png in prompt.images {
                    content.push(json!({"type":"image","source":{"type":"base64","media_type":"image/png","data":png}}));
                }
                json!({"model":prompt.model,"stream":true,"max_tokens":16000,
                    "system":prompt.instructions,"messages":[{"role":"user","content":content}]})
            }
        };
        if tools {
            self.add_tools(&mut body);
        }
        let response = request
            .json(&body)
            .send()
            .await
            .map_err(request_error)?
            .error_for_status()
            .map_err(request_error)?;
        update(Update::Connected);
        stream::read(response, self.provider, update).await
    }

    fn add_tools(&self, body: &mut Value) {
        let schema = tool_schema();
        let description = "Inspect, review, learn a design method, or edit the current work.";
        match self.provider {
            Provider::OpenAi => {
                body["parallel_tool_calls"] = json!(false);
                body["tools"] = json!([{"type":"function","function":{"name":"design","description":description,"parameters":schema}}]);
            }
            Provider::Responses => {
                body["parallel_tool_calls"] = json!(false);
                body["tools"] = json!([{"type":"function","name":"design","description":description,"parameters":schema,"strict":false}]);
            }
            Provider::Anthropic => {
                body["tool_choice"] = json!({"type":"auto","disable_parallel_tool_use":true});
                body["tools"] =
                    json!([{"name":"design","description":description,"input_schema":schema}]);
            }
        }
    }
}

fn request_error(error: reqwest::Error) -> anyhow::Error {
    if let Some(status) = error.status() {
        anyhow::anyhow!("模型服务返回 HTTP {}", status.as_u16())
    } else if error.is_timeout() && error.is_connect() {
        anyhow::anyhow!("连接模型服务超时")
    } else if error.is_timeout() {
        anyhow::anyhow!("等待模型服务返回响应超时")
    } else {
        anyhow::anyhow!("模型连接失败：{}", error.without_url())
    }
}

#[cfg(test)]
mod timeouts;

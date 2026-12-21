use anyhow::{Context, Result, ensure};
use design_api::{Answer, Call, TOOLS};
use reqwest::{Client, Url};
use serde_json::{Value, json};
use std::time::Duration;

const READ_TIMEOUT: Duration = Duration::from_secs(60);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(300);

mod catalog;
mod context;
mod options;
pub use options::{Effort, ModelOptions};
mod stream;
mod transport;
pub use catalog::{Model, ModelTransport, Provider};
pub use stream::{OutputLimit, ToolCallProtocolError, Update};

#[derive(Clone)]
pub struct Gateway {
    options: ModelOptions,
    provider: Provider,
    base: Url,
    key: String,
    client: Client,
    pub models: std::sync::Arc<[Model]>,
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

    async fn request(
        &self,
        prompt: Prompt<'_>,
        tools: bool,
        update: impl FnMut(Update),
    ) -> Result<Answer> {
        tokio::time::timeout(REQUEST_TIMEOUT, self.complete(prompt, tools, update))
            .await
            .context("单次模型请求超过 5 分钟，保留已提交内容")?
    }

    pub async fn generate(&self, prompt: Prompt<'_>, update: impl FnMut(Update)) -> Result<Answer> {
        self.request(prompt, true, update).await
    }

    /// Separate turn with no design tools, author transcript or streaming UI messages.
    pub async fn review(&self, prompt: Prompt<'_>) -> Result<String> {
        let answer = self.request(prompt, false, |_| {}).await?;
        ensure!(
            answer.calls.is_empty() && !answer.text.trim().is_empty() && answer.text.len() <= 16384,
            "无效的视觉复核结果"
        );
        Ok(answer.text)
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

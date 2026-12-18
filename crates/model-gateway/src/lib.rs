use anyhow::{Context, Result, ensure};
use design_api::{Answer, tool_schema};
use reqwest::{Client, Url};
use serde_json::{Value, json};
use std::time::Duration;

mod stream;

#[derive(Clone)]
pub struct Gateway {
    provider: Provider,
    endpoint: Url,
    key: String,
    client: Client,
    pub models: Vec<String>,
}

#[derive(Clone, Copy)]
enum Provider {
    OpenAi,
    Anthropic,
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
        let provider = match name {
            "openai" | "" => Provider::OpenAi,
            "anthropic" => Provider::Anthropic,
            _ => anyhow::bail!("未知服务 OD_PROVIDER"),
        };
        let models = model_names(models)?;
        ensure!(
            url.len() <= 2048 && !url.contains(char::is_whitespace),
            "模型地址无效"
        );
        let endpoint = Url::parse(url).context("请配置完整的 OD_API_URL")?;
        let local = matches!(
            endpoint.host_str(),
            Some("127.0.0.1" | "[::1]" | "localhost")
        );
        ensure!(
            endpoint.scheme() == "https" || (endpoint.scheme() == "http" && local),
            "仅支持 HTTPS 或本机模型"
        );
        ensure!(
            endpoint.username().is_empty()
                && endpoint.password().is_none()
                && endpoint.query().is_none()
                && endpoint.fragment().is_none(),
            "地址不可包含凭据或查询参数"
        );
        ensure!(local || !key.is_empty(), "请填写 API Key");
        ensure!(
            key.len() <= 8192 && key.bytes().all(|c| c.is_ascii_graphic()),
            "API Key 格式无效"
        );
        let client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(180))
            .build()?;
        Ok(Self {
            provider,
            endpoint,
            key,
            client,
            models,
        })
    }

    pub fn label(&self) -> String {
        self.endpoint.origin().ascii_serialization()
    }

    pub async fn generate(&self, prompt: Prompt<'_>, on_text: impl FnMut(&str)) -> Result<Answer> {
        self.request(prompt, true, on_text).await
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
        on_text: impl FnMut(&str),
    ) -> Result<Answer> {
        ensure!(
            self.models.iter().any(|m| m == prompt.model),
            "未配置的模型"
        );
        let mut request = self.client.post(self.endpoint.clone());
        let mut content =
            vec![json!({"type":"text","text":serde_json::to_string(prompt.context)?})];
        let mut body = match self.provider {
            Provider::OpenAi => {
                if !self.key.is_empty() {
                    request = request.bearer_auth(&self.key);
                }
                for png in prompt.images {
                    content.push(json!({"type":"image_url","image_url":{"url":format!("data:image/png;base64,{png}")}}));
                }
                json!({"model":prompt.model,"stream":true,
                    "messages":[{"role":"system","content":prompt.instructions},{"role":"user","content":content}]})
            }
            Provider::Anthropic => {
                request = request
                    .header("x-api-key", &self.key)
                    .header("anthropic-version", "2023-06-01");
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
        let response = request.json(&body).send().await?.error_for_status()?;
        stream::read(response, self.provider, on_text).await
    }

    fn add_tools(&self, body: &mut Value) {
        let schema = tool_schema();
        let description = "Inspect, review, learn a design method, or edit the current work.";
        match self.provider {
            Provider::OpenAi => {
                body["parallel_tool_calls"] = json!(false);
                body["tools"] = json!([{"type":"function","function":{"name":"design","description":description,"parameters":schema}}]);
            }
            Provider::Anthropic => {
                body["tool_choice"] = json!({"type":"auto","disable_parallel_tool_use":true});
                body["tools"] =
                    json!([{"name":"design","description":description,"input_schema":schema}]);
            }
        }
    }
}

fn model_names(models: &str) -> Result<Vec<String>> {
    let models: Vec<_> = models
        .split(',')
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .map(str::to_owned)
        .collect();
    ensure!(!models.is_empty(), "请设置模型名称");
    ensure!(
        models.len() <= 32
            && models
                .iter()
                .all(|m| m.len() <= 256 && !m.contains(char::is_control)),
        "模型列表无效"
    );
    Ok(models)
}

use super::*;
use reqwest::{RequestBuilder, StatusCode};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

const MAX_MODELS: usize = 2048;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Provider {
    #[default]
    OpenAi,
    Responses,
    Anthropic,
}

impl Provider {
    pub fn name(self) -> &'static str {
        match self {
            Self::OpenAi => "openai",
            Self::Responses => "responses",
            Self::Anthropic => "anthropic",
        }
    }

    pub fn path(self) -> &'static str {
        match self {
            Self::OpenAi => "chat/completions",
            Self::Responses => "responses",
            Self::Anthropic => "messages",
        }
    }

    fn parse(name: &str) -> Result<Self> {
        match name {
            "openai" | "" => Ok(Self::OpenAi),
            "responses" => Ok(Self::Responses),
            "anthropic" => Ok(Self::Anthropic),
            _ => anyhow::bail!("未知服务 OD_PROVIDER"),
        }
    }
}

fn base_url(url: &str) -> Result<Url> {
    ensure!(
        url.len() <= 2048 && !url.contains(char::is_whitespace),
        "模型地址无效"
    );
    let mut base = Url::parse(url).context("请填写 API 地址")?;
    ensure!(
        base.host_str().is_some() && matches!(base.scheme(), "http" | "https"),
        "请填写 HTTP 或 HTTPS 模型服务地址"
    );
    ensure!(
        base.username().is_empty()
            && base.password().is_none()
            && base.query().is_none()
            && base.fragment().is_none(),
        "地址不可包含凭据或查询参数"
    );
    let path = base.path().trim_end_matches('/');
    let root = [Provider::OpenAi, Provider::Responses, Provider::Anthropic]
        .into_iter()
        .find_map(|p| path.strip_suffix(&format!("/{}", p.path())))
        .unwrap_or(path);
    let directory = if path.is_empty() {
        "/v1/".into()
    } else {
        format!("{root}/")
    };
    base.set_path(&directory);
    Ok(base)
}

fn local(url: &Url) -> bool {
    matches!(url.host_str(), Some("127.0.0.1" | "[::1]" | "localhost"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelTransport {
    Local,
    RemoteHttp,
    RemoteHttps,
}

impl ModelTransport {
    pub fn for_endpoint(endpoint: &str) -> Option<Self> {
        let base = base_url(endpoint.trim()).ok()?;
        Some(if local(&base) {
            Self::Local
        } else if base.scheme() == "http" {
            Self::RemoteHttp
        } else {
            Self::RemoteHttps
        })
    }
}

#[derive(Deserialize)]
struct Page {
    data: Vec<Entry>,
    #[serde(default)]
    has_more: bool,
    last_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Model {
    pub id: String,
    pub window: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output: Option<usize>,
}

impl From<&str> for Model {
    fn from(id: &str) -> Self {
        Self {
            id: id.into(),
            window: None,
            max_output: None,
        }
    }
}

#[derive(Deserialize)]
struct Entry {
    id: String,
    #[serde(default)]
    context_length: Value,
    #[serde(default)]
    context_window: Value,
    #[serde(default)]
    max_context_tokens: Value,
    #[serde(default)]
    max_output_tokens: Value,
    #[serde(default)]
    max_completion_tokens: Value,
    #[serde(default)]
    top_provider: Value,
}

impl Entry {
    fn max_output(&self) -> Option<usize> {
        [
            &self.max_output_tokens,
            &self.max_completion_tokens,
            &self.top_provider["max_completion_tokens"],
        ]
        .into_iter()
        .filter_map(number)
        .filter(|n| (1..=16_777_216).contains(n))
        .min()
    }

    fn window(&self) -> Option<usize> {
        [
            &self.context_length,
            &self.context_window,
            &self.max_context_tokens,
        ]
        .into_iter()
        .filter_map(number)
        .find(|n| (1024..=16_777_216).contains(n))
    }
}

fn number(v: &Value) -> Option<usize> {
    v.as_u64()
        .and_then(|n| n.try_into().ok())
        .or_else(|| v.as_str()?.parse().ok())
}

impl Gateway {
    pub fn connect(name: &str, url: &str, key: String, current: Option<&Self>) -> Result<Self> {
        let provider = Provider::parse(name)?;
        let base = base_url(url)?;
        let key = match current {
            Some(old)
                if key.is_empty()
                    && old.base == base
                    && (old.provider == Provider::Anthropic)
                        == (provider == Provider::Anthropic) =>
            {
                old.key.clone()
            }
            _ => key,
        };
        ensure!(local(&base) || !key.is_empty(), "请填写 API Key");
        ensure!(
            key.len() <= 8192 && key.bytes().all(|c| c.is_ascii_graphic()),
            "API Key 格式无效"
        );
        let client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(20))
            .read_timeout(READ_TIMEOUT)
            .build()?;
        Ok(Self {
            provider,
            base,
            key,
            client,
            models: Default::default(),
            options: Default::default(),
        })
    }

    pub fn settings(&self) -> (Provider, String, bool) {
        // A bare origin defaults to /v1, so keep explicit unversioned endpoints intact.
        let address = if self.base.path() == "/" {
            format!("{}{}", self.base, self.provider.path())
        } else {
            self.base.as_str().trim_end_matches('/').to_owned()
        };
        (self.provider, address, !self.key.is_empty())
    }

    pub(super) fn authorize(&self, req: RequestBuilder) -> RequestBuilder {
        match self.provider {
            Provider::Anthropic => req.header("x-api-key", &self.key).header(
                "anthropic-version",
                rig_core::providers::anthropic::completion::ANTHROPIC_VERSION_LATEST,
            ),
            _ if !self.key.is_empty() => req.bearer_auth(&self.key),
            _ => req,
        }
    }

    pub async fn discover(&self) -> Result<Vec<Model>> {
        let mut models = BTreeMap::new();
        let mut url = self.base.join("models")?;
        for _ in 0..32 {
            let page = self.page(url.clone()).await?;
            let before = models.len();
            for model in page.data {
                ensure!(valid_id(&model.id), "模型名称无效");
                let window = model.window();
                let max_output = model.max_output();
                let existing = models.entry(model.id).or_insert((None, None));
                existing.0 = existing.0.or(window);
                existing.1 = existing.1.into_iter().chain(max_output).min();
            }
            ensure!(models.len() <= MAX_MODELS, "模型列表过长");
            if !page.has_more {
                ensure!(!models.is_empty(), "未找到模型");
                return Ok(models
                    .into_iter()
                    .map(|(id, (window, max_output))| Model {
                        id,
                        window,
                        max_output,
                    })
                    .collect());
            }
            ensure!(models.len() > before, "模型列表分页重复");
            let cursor = page.last_id.context("模型列表缺少分页标识")?;
            ensure!(valid_id(&cursor), "分页标识无效");
            url.query_pairs_mut()
                .clear()
                .append_pair("after_id", &cursor);
        }
        anyhow::bail!("模型列表页数过多")
    }

    async fn page(&self, url: Url) -> Result<Page> {
        let mut res = self
            .authorize(self.client.get(url))
            .header("Accept", "application/json")
            .send()
            .await
            .map_err(|_| anyhow::anyhow!("无法连接服务"))?;
        match res.status() {
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
                anyhow::bail!("请检查 API Key 或权限")
            }
            StatusCode::NOT_FOUND => anyhow::bail!("服务不支持模型列表"),
            code if !code.is_success() => anyhow::bail!("获取失败 · HTTP {}", code.as_u16()),
            _ => {}
        }
        let mut data = Vec::new();
        while let Some(chunk) = res.chunk().await.context("模型列表传输中断")? {
            ensure!(data.len() + chunk.len() <= 2 * 1024 * 1024, "模型列表过大");
            data.extend_from_slice(&chunk);
        }
        serde_json::from_slice(&data).context("无法识别模型列表")
    }

    pub fn with_models(self, models: &str) -> Result<Self> {
        self.enable(
            models
                .split(',')
                .map(str::trim)
                .filter(|m| !m.is_empty())
                .map(Model::from)
                .collect(),
        )
    }

    pub fn enable(mut self, models: Vec<Model>) -> Result<Self> {
        ensure!(!models.is_empty(), "请选择模型");
        let mut seen = BTreeSet::new();
        ensure!(
            models.len() <= MAX_MODELS
                && models.iter().all(|m| valid_id(&m.id)
                    && seen.insert(&m.id)
                    && m.max_output.is_none_or(|n| (1..=16_777_216).contains(&n))
                    && m.window.is_none_or(|n| (1024..=16_777_216).contains(&n))),
            "模型列表无效"
        );
        self.models = models.into();
        Ok(self)
    }
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 256
        && !id.contains([','])
        && !id.chars().any(|c| c.is_control() || c.is_whitespace())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_output_is_distinct_from_context_and_optional_in_saved_models() -> Result<()> {
        let old: Model = serde_json::from_value(json!({"id":"shared","window":1000000}))?;
        assert_eq!(old.max_output, None);
        for (item, expected) in [
            (
                json!({"id":"a","max_completion_tokens":"32768"}),
                Some(32768),
            ),
            (
                json!({"id":"b","max_output_tokens":65536,"top_provider":{"max_completion_tokens":8192}}),
                Some(8192),
            ),
            (
                json!({"id":"c","max_output_tokens":0,"context_length":1000000}),
                None,
            ),
        ] {
            let entry: Entry = serde_json::from_value(item)?;
            assert_eq!(entry.max_output(), expected);
        }
        Ok(())
    }

    #[test]
    fn remote_http_supports_catalog_and_inference_without_changing_scheme() -> Result<()> {
        for (provider, base) in [
            (Provider::OpenAi, "http://192.0.2.1:5003/v1"),
            (Provider::Responses, "http://models.example.test/proxy/v1"),
            (Provider::Anthropic, "http://[2001:db8::1]:8080/v1"),
        ] {
            let endpoint = format!("{base}/{}", provider.path());
            assert_eq!(
                ModelTransport::for_endpoint(base),
                Some(ModelTransport::RemoteHttp)
            );
            let service = Gateway::connect(provider.name(), &endpoint, "fixture".into(), None)?;
            assert_eq!(service.settings().1, base);
            assert_eq!(
                service.base.join("models")?.as_str(),
                format!("{base}/models")
            );
            assert_eq!(service.base.join(provider.path())?.as_str(), endpoint);
            assert!(Gateway::connect(provider.name(), base, String::new(), None).is_err());
        }
        Ok(())
    }

    #[test]
    fn remote_http_does_not_allow_embedded_credentials_or_other_protocols() {
        for url in [
            "ftp://models.example.test/v1",
            "http://user@models.example.test/v1",
            "http://models.example.test/v1?x=1",
            "http://models.example.test/v1#fragment",
        ] {
            assert!(base_url(url).is_err());
        }
    }

    #[test]
    fn explicit_root_endpoints_round_trip_without_inserting_a_version() -> Result<()> {
        for p in [Provider::OpenAi, Provider::Responses, Provider::Anthropic] {
            let endpoint = format!("http://localhost:8080/{}", p.path());
            let service = Gateway::connect(p.name(), &endpoint, String::new(), None)?;
            assert_eq!(service.base.join("models")?.path(), "/models");
            let (_, address, _) = service.settings();
            let reopened = Gateway::connect(p.name(), &address, String::new(), None)?;
            assert_eq!(reopened.base.join(p.path())?.as_str(), endpoint);
        }
        Ok(())
    }

    #[test]
    fn bases_preserve_proxy_prefix_and_never_forward_a_saved_secret_to_another_service() {
        let gateway = Gateway::new(
            "openai",
            "https://example.test/proxy/v1/chat/completions/",
            "fixture".into(),
            "one",
        )
        .unwrap();
        assert_eq!(gateway.settings().1, "https://example.test/proxy/v1");
        let connect =
            |provider, url| Gateway::connect(provider, url, String::new(), Some(&gateway));
        let responses = connect("responses", "https://example.test/proxy/v1").unwrap();
        assert_eq!(
            responses
                .base
                .join(responses.provider.path())
                .unwrap()
                .as_str(),
            "https://example.test/proxy/v1/responses"
        );
        assert!(connect("openai", "http://example.test/proxy/v1").is_err());
        assert!(connect("openai", "https://other.test/proxy/v1").is_err());
        assert!(connect("openai", "https://example.test/another/v1").is_err());
        assert!(connect("anthropic", "https://example.test/proxy/v1").is_err());
        assert_eq!(
            base_url("https://example.test").unwrap().as_str(),
            "https://example.test/v1/"
        );
    }
}

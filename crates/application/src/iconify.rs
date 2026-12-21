use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::time::Duration;

const DEFAULT_ENDPOINT: &str = "https://api.iconify.design";
const MAX_ENDPOINT: usize = 2048;

#[derive(Clone, Debug, Deserialize)]
struct SearchResponse {
    #[serde(default)]
    total: usize,
    #[serde(default)]
    icons: Vec<String>,
}

pub(crate) fn default_endpoint() -> String {
    DEFAULT_ENDPOINT.into()
}

pub(crate) fn validate_endpoint(endpoint: &str) -> Result<String> {
    let endpoint = endpoint.trim().trim_end_matches('/');
    ensure!(
        !endpoint.is_empty() && endpoint.len() <= MAX_ENDPOINT,
        "Iconify 地址无效"
    );
    let url = reqwest::Url::parse(endpoint).context("Iconify 地址无效")?;
    ensure!(
        matches!(url.scheme(), "http" | "https"),
        "Iconify 只支持 HTTP(S)"
    );
    ensure!(
        url.username().is_empty() && url.password().is_none(),
        "Iconify 地址不能包含凭据"
    );
    Ok(endpoint.into())
}

pub(crate) fn search(endpoint: &str, query: &str, limit: usize) -> Result<SearchResult> {
    let endpoint = validate_endpoint(endpoint)?;
    let mut url = reqwest::Url::parse(&format!("{endpoint}/search"))?;
    url.query_pairs_mut()
        .append_pair("query", query.trim())
        .append_pair("limit", &limit.to_string());
    let response = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(6))
        .build()?
        .get(url)
        .send()
        .context("Iconify 搜索失败")?
        .error_for_status()
        .context("Iconify 返回错误")?
        .json::<SearchResponse>()
        .context("Iconify 返回格式无效")?;
    Ok(SearchResult {
        total: response.total.max(response.icons.len()),
        icons: response.icons,
    })
}

pub(crate) struct SearchResult {
    pub total: usize,
    pub icons: Vec<String>,
}

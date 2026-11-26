//! Shared HTTP plumbing: the JSON client, URL building and retry policy.

use std::future::Future;
use std::time::Duration;

use axum::http::header;
use serde_json::Value;
use url::Url;

use crate::error::SourceError;

#[derive(Debug, thiserror::Error)]
pub enum UpstreamError {
    #[error("rate limited: retry after {retry_after}s")]
    RateLimited { retry_after: u64 },
    #[error("not found")]
    NotFound,
    #[error("http {0}")]
    Http(u16),
    #[error("network: {0}")]
    Network(String),
    #[error("bad body: {0}")]
    BadBody(String),
}

impl From<UpstreamError> for SourceError {
    fn from(e: UpstreamError) -> Self {
        match e {
            UpstreamError::RateLimited { retry_after } => SourceError::RateLimited {
                retry_after_seconds: retry_after,
            },
            UpstreamError::NotFound => SourceError::Failed("record not found upstream".into()),
            other => SourceError::Failed(other.to_string()),
        }
    }
}

#[derive(Clone)]
pub struct HttpClient {
    inner: reqwest::Client,
}

impl HttpClient {
    pub fn new(user_agent: &str) -> Result<Self, reqwest::Error> {
        let inner = reqwest::Client::builder()
            .user_agent(user_agent)
            .connect_timeout(Duration::from_secs(4))
            .timeout(Duration::from_secs(8))
            .pool_max_idle_per_host(4)
            .build()?;
        Ok(Self { inner })
    }

    pub async fn get_json(&self, url: &str, bearer: Option<&str>) -> Result<Value, UpstreamError> {
        let mut req = self.inner.get(url);
        if let Some(token) = bearer {
            req = req.bearer_auth(token);
        }
        let res = req
            .send()
            .await
            .map_err(|e| UpstreamError::Network(e.to_string()))?;
        let status = res.status();
        if status == 429 {
            let retry = retry_after(&res);
            return Err(UpstreamError::RateLimited { retry_after: retry });
        }
        if status == 404 {
            return Err(UpstreamError::NotFound);
        }
        let body = res
            .text()
            .await
            .map_err(|e| UpstreamError::Network(e.to_string()))?;
        if !status.is_success() {
            return Err(UpstreamError::Http(status.as_u16()));
        }
        serde_json::from_str(&body).map_err(|e| UpstreamError::BadBody(e.to_string()))
    }
}

/// Retry once on upstream throttling and transient 5xx; everything else propagates.
pub async fn retry_once<F, Fut>(mut f: F) -> Result<Value, UpstreamError>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<Value, UpstreamError>>,
{
    match f().await {
        Err(UpstreamError::RateLimited { retry_after }) => {
            tokio::time::sleep(Duration::from_secs(retry_after.min(5))).await;
            f().await
        }
        Err(UpstreamError::Http(status)) if status >= 500 => {
            tokio::time::sleep(Duration::from_millis(400)).await;
            f().await
        }
        other => other,
    }
}

/// Build a URL with encoded query parameters.
pub fn build_url(base: &str, params: &[(&str, &str)]) -> String {
    let mut url = Url::parse(base).expect("valid base url");
    {
        let mut pairs = url.query_pairs_mut();
        pairs.clear();
        for (k, v) in params {
            pairs.append_pair(k, v);
        }
    }
    url.to_string()
}

fn retry_after(res: &reqwest::Response) -> u64 {
    res.headers()
        .get(header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse().ok())
        .unwrap_or(2)
        .min(60)
}

//! Error types and their mapping onto the status codes the contract defines.

use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;

#[derive(Debug, thiserror::Error)]
pub enum SourceError {
    #[error("rate limited for {retry_after_seconds}s")]
    RateLimited { retry_after_seconds: u64 },
    #[error("source failed: {0}")]
    Failed(String),
}

/// Status codes are part of the contract: BookOrbit backs off on 429 and treats
/// 5xx as a failure it may answer from its cache, never as "no results".
pub fn source_error(err: SourceError) -> Response {
    match err {
        SourceError::RateLimited { retry_after_seconds } => {
            let mut res = error(StatusCode::TOO_MANY_REQUESTS, "rate limited");
            res.headers_mut().insert(
                header::RETRY_AFTER,
                HeaderValue::from(retry_after_seconds),
            );
            res
        }
        SourceError::Failed(message) => {
            tracing::warn!(error = %message, "upstream failure");
            error(StatusCode::BAD_GATEWAY, "source unavailable")
        }
    }
}

pub fn error(status: StatusCode, message: &str) -> Response {
    (status, Json(serde_json::json!({ "error": message }))).into_response()
}

pub fn bad_request(message: &str) -> Response {
    error(StatusCode::BAD_REQUEST, message)
}

/// The refusal to send when `AUTH_TOKEN` is set and the request does not carry it exactly.
pub fn deny_unauthorized(token: Option<&str>, headers: &axum::http::HeaderMap) -> Option<Response> {
    let token = token?;
    let given = headers
        .get(header::AUTHORIZATION)
        .map(HeaderValue::as_bytes)
        .unwrap_or_default();
    let matches = given.len() == token.len()
        && given
            .iter()
            .zip(token.as_bytes())
            .fold(0u8, |diff, (a, b)| diff | (a ^ b))
            == 0;
    (!matches).then(|| error(StatusCode::UNAUTHORIZED, "Unauthorized"))
}

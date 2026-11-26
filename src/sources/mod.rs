//! Upstream metadata sources, normalised into [`Work`]s.

pub mod crossref;
pub mod openalex;

use crate::http::UpstreamError;
use crate::model::Work;

/// The shape the app consumes; both upstreams implement it and tests fake it.
#[async_trait::async_trait]
pub trait Source: Send + Sync + 'static {
    /// Search by title (+ author), best first.
    async fn search(&self, title: &str, author: &str, limit: usize)
        -> Result<Vec<Work>, UpstreamError>;
    /// One work by OpenAlex id.
    async fn by_id(&self, id: &str) -> Result<Option<Work>, UpstreamError>;
    /// One work by DOI.
    async fn by_doi(&self, doi: &str) -> Result<Option<Work>, UpstreamError>;
    /// All works for an ISBN (usually several chapters plus the book itself).
    async fn by_isbn(&self, isbn: &str) -> Result<Vec<Work>, UpstreamError>;
}

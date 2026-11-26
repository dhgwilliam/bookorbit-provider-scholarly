//! OpenAlex: the primary source. Its search tolerates noisy, filename-style
//! queries (proven against the flagship record), and single-work lookups are
//! free and fast. Needs nothing to run; a free API key raises the per-second
//! limit from 10 to 30 and buys a real daily budget.

use std::sync::Arc;

use serde_json::Value;
use tokio::sync::Semaphore;

use super::Source;
use crate::http::{build_url, retry_once, HttpClient, UpstreamError};
use crate::model::{SourceKind, Work};
use crate::text;

const BASE: &str = "https://api.openalex.org/works";
const TYPES: &str =
    "article|book|book-chapter|conference-paper|dissertation|preprint|review|report";

pub struct OpenAlex {
    http: HttpClient,
    api_key: Option<String>,
    semaphore: Arc<Semaphore>,
}

impl OpenAlex {
    pub fn new(http: HttpClient, api_key: Option<String>) -> Self {
        Self {
            http,
            api_key,
            semaphore: Arc::new(Semaphore::new(4)),
        }
    }

    fn bearer(&self) -> Option<&str> {
        self.api_key.as_deref()
    }

    async fn get(&self, params: &[(&str, &str)]) -> Result<Value, UpstreamError> {
        let _permit = self
            .semaphore
            .acquire()
            .await
            .expect("openalex semaphore not closed");
        let url = build_url(BASE, params);
        retry_once(|| self.http.get_json(&url, self.bearer())).await
    }
}

#[async_trait::async_trait]
impl Source for OpenAlex {
    async fn search(
        &self,
        title: &str,
        author: &str,
        limit: usize,
    ) -> Result<Vec<Work>, UpstreamError> {
        // Appending the author to the search text measurably improves ranking
        // for noisy queries; the local ranker checks the author again anyway.
        let mut query = title.to_string();
        if !author.is_empty() {
            query.push(' ');
            query.push_str(author);
        }
        let per_page = limit.clamp(3, 25).to_string();
        let filter = format!("type:{TYPES}");
        let value = self
            .get(&[("search", &query), ("filter", &filter), ("per_page", &per_page)])
            .await?;
        let results = value
            .get("results")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        Ok(results.iter().filter_map(parse_work).collect())
    }

    async fn by_id(&self, id: &str) -> Result<Option<Work>, UpstreamError> {
        let url = format!("{BASE}/{id}");
        let _permit = self
            .semaphore
            .acquire()
            .await
            .expect("openalex semaphore not closed");
        match retry_once(|| self.http.get_json(&url, self.bearer())).await {
            Ok(value) => Ok(parse_work(&value)),
            Err(UpstreamError::NotFound) => Ok(None),
            Err(e) => Err(e),
        }
    }

    async fn by_doi(&self, doi: &str) -> Result<Option<Work>, UpstreamError> {
        let filter = format!("doi:https://doi.org/{doi}");
        let value = self.get(&[("filter", &filter), ("per_page", "1")]).await?;
        let results = value
            .get("results")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        Ok(results.first().and_then(parse_work))
    }

    async fn by_isbn(&self, _isbn: &str) -> Result<Vec<Work>, UpstreamError> {
        // OpenAlex doesn't filter works by ISBN; the app falls back to Crossref.
        Ok(Vec::new())
    }
}

pub fn parse_work(v: &Value) -> Option<Work> {
    let work_type = v.get("type")?.as_str()?.to_string();
    if !crate::model::accepted_type(&work_type) {
        return None;
    }
    let title = v
        .get("title")
        .and_then(Value::as_str)
        .filter(|t| !t.is_empty())
        .or_else(|| v.get("display_name").and_then(Value::as_str))
        .map(str::to_string)?;
    let doi = v
        .get("doi")
        .and_then(Value::as_str)
        .map(|d| d.trim_start_matches("https://doi.org/").to_string());
    let openalex_id = v
        .get("id")
        .and_then(Value::as_str)
        .map(|id| id.trim_start_matches("https://openalex.org/").to_string());
    let authors: Vec<String> = v
        .get("authorships")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(|a| {
                    // raw_author_name is the publisher-deposited form; OpenAlex's
                    // display_name normalises it and loses hyphens (José-Carlos ->
                    // José Carlos). Prefer raw unless it is inverted ("Mariátegui,
                    // José-Carlos") or missing.
                    let raw = a.get("raw_author_name").and_then(Value::as_str);
                    let display = a
                        .get("author")
                        .and_then(|x| x.get("display_name"))
                        .and_then(Value::as_str);
                    let name = match raw {
                        Some(r) if !r.is_empty() && !r.contains(',') => r,
                        _ => display.unwrap_or(""),
                    };
                    text::collapse_ws(name)
                })
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let pl = v.get("primary_location");
    let source = pl.and_then(|p| p.get("source"));
    let container = source
        .and_then(|s| s.get("display_name"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let publisher = source
        .and_then(|s| s.get("host_organization_name"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let biblio = v.get("biblio");
    let page = match (
        biblio.and_then(|b| b.get("first_page")).and_then(Value::as_str),
        biblio.and_then(|b| b.get("last_page")).and_then(Value::as_str),
    ) {
        (Some(a), Some(b)) if !a.is_empty() && !b.is_empty() && a != b => {
            Some(format!("{a}-{b}"))
        }
        (Some(a), _) if !a.is_empty() => Some(a.to_string()),
        _ => None,
    };
    let year = v
        .get("publication_year")
        .and_then(Value::as_u64)
        .map(|y| y.to_string());
    let date = v
        .get("publication_date")
        .and_then(Value::as_str)
        .map(str::to_string);
    let keywords: Vec<String> = v
        .get("keywords")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|k| k.get("display_name").and_then(Value::as_str))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let abstract_text = v.get("abstract_inverted_index").and_then(text::reconstruct_abstract);
    let is_oa = v
        .get("open_access")
        .and_then(|o| o.get("is_oa"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let url = pl
        .and_then(|p| p.get("landing_page_url"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let language = v.get("language").and_then(Value::as_str).map(str::to_string);
    let volume = biblio
        .and_then(|b| b.get("volume"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let issue = biblio
        .and_then(|b| b.get("issue"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let cited = v.get("cited_by_count").and_then(Value::as_u64);

    Some(Work {
        source: SourceKind::OpenAlex,
        work_type,
        title,
        subtitle: None,
        authors,
        publisher,
        container,
        volume,
        issue,
        page,
        year,
        date,
        language,
        isbn13: None,
        isbn10: None,
        doi,
        openalex_id,
        abstract_text,
        keywords,
        cited,
        is_oa,
        url,
    })
}

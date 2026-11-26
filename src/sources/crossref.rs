//! Crossref: the canonical registry. Used for the ISBN path, as the fallback
//! when OpenAlex fails, and for DOIs OpenAlex does not know. Crossref
//! throttles bursts hard, so every request passes through a 1-per-second
//! [`Pace`], which keeps the fallback path cheap and quiet.

use std::time::Duration;

use serde_json::Value;

use super::Source;
use crate::http::{build_url, HttpClient, UpstreamError};
use crate::limiters::Pace;
use crate::model::{SourceKind, Work};
use crate::text;

const BASE: &str = "https://api.crossref.org/v1";

pub struct Crossref {
    http: HttpClient,
    mailto: String,
    pace: Pace,
}

impl Crossref {
    pub fn new(http: HttpClient, mailto: String) -> Self {
        Self {
            http,
            mailto,
            pace: Pace::new(Duration::from_secs(1)),
        }
    }

    fn works_url(&self, params: Vec<(&str, &str)>) -> String {
        let mut owned: Vec<(&str, &str)> = params;
        if !self.mailto.is_empty() {
            owned.push(("mailto", &self.mailto));
        }
        build_url(&format!("{BASE}/works"), &owned)
    }
}

#[async_trait::async_trait]
impl Source for Crossref {
    async fn search(
        &self,
        title: &str,
        author: &str,
        limit: usize,
    ) -> Result<Vec<Work>, UpstreamError> {
        self.pace.wait().await;
        let rows = limit.clamp(3, 20).to_string();
        let mut params = vec![("query.title", title), ("rows", rows.as_str())];
        let author_owned;
        if !author.is_empty() {
            author_owned = author.to_string();
            params.push(("query.author", &author_owned));
        }
        let url = self.works_url(params);
        let value = self.http.get_json(&url, None).await?;
        let items = value
            .pointer("/message/items")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        Ok(items.iter().filter_map(parse_work).collect())
    }

    async fn by_id(&self, _id: &str) -> Result<Option<Work>, UpstreamError> {
        Ok(None)
    }

    async fn by_doi(&self, doi: &str) -> Result<Option<Work>, UpstreamError> {
        self.pace.wait().await;
        let url = format!("{BASE}/works/{doi}");
        match self.http.get_json(&url, None).await {
            Ok(value) => Ok(value.get("message").and_then(parse_work)),
            Err(UpstreamError::NotFound) => Ok(None),
            Err(e) => Err(e),
        }
    }

    async fn by_isbn(&self, isbn: &str) -> Result<Vec<Work>, UpstreamError> {
        self.pace.wait().await;
        let filter = format!("isbn:{isbn}");
        let url = self.works_url(vec![("filter", &filter), ("rows", "20")]);
        let value = self.http.get_json(&url, None).await?;
        let items = value
            .pointer("/message/items")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        Ok(items.iter().filter_map(parse_work).collect())
    }
}

fn date_str(date_parts: &Value) -> Option<String> {
    let arr = date_parts.as_array()?;
    let y = arr.first()?.as_u64()?;
    let m = arr.get(1).and_then(Value::as_u64).unwrap_or(1);
    let d = arr.get(2).and_then(Value::as_u64).unwrap_or(1);
    Some(format!("{y:04}-{m:02}-{d:02}"))
}

fn classify_isbns(values: &[String]) -> (Option<String>, Option<String>) {
    let mut isbn13 = None;
    let mut isbn10 = None;
    for v in values {
        let digits: String = v
            .chars()
            .filter(|c| c.is_ascii_digit() || matches!(c, 'x' | 'X'))
            .collect::<String>()
            .to_lowercase();
        match digits.len() {
            13 if isbn13.is_none() => isbn13 = Some(digits),
            10 if isbn10.is_none() => isbn10 = Some(digits),
            _ => {}
        }
    }
    (isbn13, isbn10)
}

pub fn parse_work(v: &Value) -> Option<Work> {
    let work_type = v.get("type")?.as_str()?.to_string();
    if !crate::model::accepted_type(&work_type) {
        return None;
    }
    let title = v
        .get("title")
        .and_then(Value::as_array)?
        .first()
        .and_then(Value::as_str)
        .map(|s| text::collapse_ws(&text::decode_entities(s)))?;
    let subtitle = v
        .get("subtitle")
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .and_then(Value::as_str)
        .map(|s| text::collapse_ws(&text::decode_entities(s)))
        .filter(|s| !s.is_empty() && !title.to_lowercase().contains(&s.to_lowercase()));
    let authors: Vec<String> = v
        .get("author")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|a| {
                    let given = a.get("given").and_then(Value::as_str);
                    let family = a.get("family").and_then(Value::as_str);
                    let name = a.get("name").and_then(Value::as_str);
                    let joined = text::author_name(given, family, name);
                    Some(text::collapse_ws(&text::decode_entities(&joined)))
                })
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let publisher = v
        .get("publisher")
        .and_then(Value::as_str)
        .map(str::to_string);
    let container = v
        .get("container-title")
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .and_then(Value::as_str)
        .map(|s| text::collapse_ws(&text::decode_entities(s)));
    let year = v
        .pointer("/issued/date-parts/0/0")
        .and_then(Value::as_u64)
        .map(|y| y.to_string())
        .or_else(|| {
            v.pointer("/published/date-parts/0/0")
                .and_then(Value::as_u64)
                .map(|y| y.to_string())
        });
    let date = v
        .pointer("/published/date-parts/0")
        .and_then(date_str)
        .or_else(|| v.pointer("/issued/date-parts/0").and_then(date_str));
    let page = v
        .get("page")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| {
            v.get("article-number")
                .and_then(Value::as_str)
                .map(str::to_string)
        });
    let isbns: Vec<String> = v
        .get("ISBN")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let (isbn13, isbn10) = classify_isbns(&isbns);
    let language = v.get("language").and_then(Value::as_str).map(str::to_string);
    let abstract_text = v
        .get("abstract")
        .and_then(Value::as_str)
        .map(text::strip_jats);
    let keywords: Vec<String> = v
        .get("subject")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let cited = v.get("is-referenced-by-count").and_then(Value::as_u64);
    let url = v.get("URL").and_then(Value::as_str).map(str::to_string);
    let doi = v.get("DOI").and_then(Value::as_str).map(str::to_string);
    let volume = v.get("volume").and_then(Value::as_str).map(str::to_string);
    let issue = v.get("issue").and_then(Value::as_str).map(str::to_string);
    let is_oa = v
        .get("license")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter().any(|l| {
                l.get("URL")
                    .and_then(Value::as_str)
                    .map(|u| u.contains("creativecommons"))
                    .unwrap_or(false)
            })
        })
        .unwrap_or(false);

    Some(Work {
        source: SourceKind::Crossref,
        work_type,
        title,
        subtitle,
        authors,
        publisher,
        container,
        volume,
        issue,
        page,
        year,
        date,
        language,
        isbn13,
        isbn10,
        doi,
        openalex_id: None,
        abstract_text,
        keywords,
        cited,
        is_oa,
        url,
    })
}

//! Data model shared by sources, ranking, mapping and routes.

use serde::Serialize;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// What a client asked for, already trimmed.
#[derive(Debug, Clone, Default)]
pub struct Query {
    pub title: String,
    pub author: String,
    pub isbn: String,
    pub media_type: String,
    pub limit: usize,
}

/// One record in the shape BookOrbit reads. Empty fields are left out of the answer.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BookMetadata {
    pub provider_id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub media_type: String,
    pub title: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub subtitle: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub authors: Vec<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub publisher: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub published_year: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub published_date: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub cover: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cover_width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cover_height: Option<u32>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub isbn13: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub isbn10: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub genres: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub series: Vec<Series>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub language_code: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pages: Option<u32>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub url: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Series {
    pub series: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub sequence: String,
}

/// A search answer. `partial` tells BookOrbit not to cache it as complete.
#[derive(Debug, Clone, Default, Serialize)]
pub struct SearchOutcome {
    pub matches: Vec<BookMetadata>,
    #[serde(skip_serializing_if = "is_false", default)]
    pub partial: bool,
}

fn is_false(b: &bool) -> bool {
    !*b
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceKind {
    OpenAlex,
    Crossref,
}

/// A scholarly work, normalised from either source. Everything optional except title/type.
#[derive(Debug, Clone)]
pub struct Work {
    pub source: SourceKind,
    pub work_type: String,
    pub title: String,
    pub subtitle: Option<String>,
    pub authors: Vec<String>,
    pub publisher: Option<String>,
    pub container: Option<String>,
    pub volume: Option<String>,
    pub issue: Option<String>,
    pub page: Option<String>,
    pub year: Option<String>,
    pub date: Option<String>,
    pub language: Option<String>,
    pub isbn13: Option<String>,
    pub isbn10: Option<String>,
    pub doi: Option<String>,
    pub openalex_id: Option<String>,
    pub abstract_text: Option<String>,
    pub keywords: Vec<String>,
    pub cited: Option<u64>,
    pub is_oa: bool,
    pub url: Option<String>,
}

impl Work {
    /// Journal-article-like types: what a `container` name means a journal for.
    pub fn is_article_like(&self) -> bool {
        matches!(
            self.work_type.as_str(),
            "article"
                | "journal-article"
                | "review"
                | "conference-paper"
                | "proceedings-article"
        )
    }
}

/// Content types we treat as shelf items. Everything else (datasets, peer
/// reviews, components, standards, grants, errata, letters, editorials) is
/// dropped: BookOrbit holds books, and a wrong result is worse than none.
pub fn accepted_type(t: &str) -> bool {
    matches!(
        t,
        "article"
            | "journal-article"
            | "book"
            | "monograph"
            | "edited-book"
            | "reference-book"
            | "book-chapter"
            | "book-section"
            | "book-part"
            | "conference-paper"
            | "proceedings-article"
            | "dissertation"
            | "posted-content"
            | "preprint"
            | "review"
            | "report"
    )
}

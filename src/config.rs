//! Environment configuration.

use serde_json::{json, Value};

use crate::model::VERSION;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Genres {
    /// OpenAlex keywords (up to six), the richest scholarly tags.
    Keywords,
    Off,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeriesMode {
    Off,
    /// Journal name + volume as the series for article-like works.
    Journal,
    /// Journal mode plus the containing book for chapters.
    All,
}

#[derive(Debug, Clone)]
pub struct Config {
    pub port: u16,
    pub public_base_url: String,
    pub openalex_api_key: Option<String>,
    pub crossref_mailto: String,
    pub auth_token: Option<String>,
    pub covers: bool,
    pub genres: Genres,
    pub series_mode: SeriesMode,
}

impl Config {
    pub fn from_env() -> Self {
        let var = |key: &str, default: &str| std::env::var(key).unwrap_or_else(|_| default.to_string());
        let opt = |key: &str| std::env::var(key).ok().filter(|v| !v.is_empty());

        let genres = match var("GENRES", "keywords").as_str() {
            "off" | "none" => Genres::Off,
            _ => Genres::Keywords,
        };
        let series_mode = match var("SERIES_MODE", "off").as_str() {
            "journal" => SeriesMode::Journal,
            "all" => SeriesMode::All,
            _ => SeriesMode::Off,
        };
        let covers = var("COVERS", "on").as_str() != "off";
        let port: u16 = var("PORT", "8080").parse().unwrap_or(8080);
        let public_base_url = var("PUBLIC_BASE_URL", "http://localhost:8080")
            .trim_end_matches('/')
            .to_string();

        Self {
            port,
            public_base_url,
            openalex_api_key: opt("OPENALEX_API_KEY"),
            crossref_mailto: opt("CROSSREF_MAILTO").unwrap_or_default(),
            auth_token: opt("AUTH_TOKEN"),
            covers,
            genres,
            series_mode,
        }
    }

    pub fn user_agent(&self) -> String {
        let mut ua = format!("scholarly-provider/{VERSION}");
        if !self.crossref_mailto.is_empty() {
            ua.push_str(&format!(" (mailto:{})", self.crossref_mailto));
        }
        ua
    }

    /// The `/provider/info` answer. `key` is permanent: BookOrbit files every
    /// id and rating under it.
    pub fn info(&self) -> Value {
        json!({
            "name": "Scholarly",
            "key": "scholarly",
            "version": VERSION,
            "avatarUrl": format!("{}/icon.png", self.public_base_url),
            "color": "#1f6feb",
            "mediaTypes": ["book"],
            "lookup": true,
            "searchParams": ["isbn", "limit"],
            "supportedFields": [
                "title", "subtitle", "description", "cover", "authors", "publisher",
                "isbn", "publishedYear", "language", "pageCount", "genres",
                "seriesName", "seriesIndex"
            ],
            "idMaxLength": 200,
            "rateLimit": { "maxConcurrency": 4, "minIntervalMs": 0 },
            "coverShape": "portrait",
            "authenticationRequired": self.auth_token.is_some(),
        })
    }
}

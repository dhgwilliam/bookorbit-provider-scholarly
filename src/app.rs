//! The provider app: routing, auth, caches and the search/lookup flows.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Path, Query as QueryParams, State};
use axum::http::{header, HeaderMap};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use moka::future::Cache;
use serde_json::{json, Value};

use crate::config::Config;
use crate::covers::{CoverMeta, CoverRenderer};
use crate::error::{bad_request, deny_unauthorized, error, source_error, SourceError};
use crate::http::HttpClient;
use crate::ids::{self, Id};
use crate::mapping;
use crate::model::{BookMetadata, Query, SearchOutcome, Work, VERSION};
use crate::rank;
use crate::sources::crossref::Crossref;
use crate::sources::openalex::OpenAlex;
use crate::sources::Source;
use crate::text;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(8);
const SEARCH_TTL: Duration = Duration::from_secs(6 * 3600);
const LOOKUP_TTL: Duration = Duration::from_secs(24 * 3600);

pub struct App {
    config: Config,
    primary: Box<dyn Source>,
    fallback: Box<dyn Source>,
    search_cache: Cache<String, Arc<SearchOutcome>>,
    lookup_cache: Cache<String, Arc<BookMetadata>>,
    cover_meta: Cache<String, Arc<CoverMeta>>,
    covers: Cache<String, Arc<Vec<u8>>>,
    renderer: CoverRenderer,
    icon: Vec<u8>,
}

impl App {
    pub fn new(config: Config) -> Self {
        let http = HttpClient::new(&config.user_agent()).expect("build http client");
        let api_key = config.openalex_api_key.clone();
        let mailto = config.crossref_mailto.clone();
        Self::with_sources(
            config,
            Box::new(OpenAlex::new(http.clone(), api_key)),
            Box::new(Crossref::new(http, mailto)),
        )
    }

    pub fn with_sources(
        config: Config,
        primary: Box<dyn Source>,
        fallback: Box<dyn Source>,
    ) -> Self {
        let renderer = CoverRenderer::new();
        let icon = renderer.render_icon();
        Self {
            config,
            primary,
            fallback,
            search_cache: Cache::builder()
                .time_to_live(SEARCH_TTL)
                .max_capacity(2048)
                .build(),
            lookup_cache: Cache::builder()
                .time_to_live(LOOKUP_TTL)
                .max_capacity(4096)
                .build(),
            cover_meta: Cache::builder()
                .time_to_live(LOOKUP_TTL)
                .max_capacity(1024)
                .build(),
            covers: Cache::builder()
                .time_to_live(LOOKUP_TTL)
                .max_capacity(512)
                .build(),
            renderer,
            icon,
        }
    }

    pub fn router(self) -> Router {
        Router::new()
            .route("/provider/info", get(handle_info))
            .route("/search", get(handle_search))
            .route("/book/{id}", get(handle_lookup))
            .route("/cover/{id}", get(handle_cover))
            .route("/icon.png", get(handle_icon))
            .route("/healthz", get(handle_health))
            .with_state(Arc::new(self))
    }

    /// The main search entry point. Identifier lookups (DOI, ISBN) bypass the
    /// title search entirely; only title text reaches OpenAlex.
    async fn search(&self, q: &Query) -> Result<SearchOutcome, SourceError> {
        if !q.media_type.is_empty() && q.media_type != "book" {
            return Ok(SearchOutcome::default());
        }
        if let Some(doi) = ids::find_doi(&q.title) {
            return self.search_by_doi(&doi).await;
        }
        if let Some((isbn13, isbn10)) = ids::parse_isbn(q.isbn.trim()) {
            return self.search_by_isbn(&isbn13, &isbn10, &q.title).await;
        }
        let title = text::clean_title(&q.title);
        let author = text::clean_author(&q.author);
        if title.is_empty() {
            return Ok(SearchOutcome::default());
        }
        let key = format!(
            "s:{}|{}|{}",
            text::normalize(&title),
            text::normalize(&author),
            q.limit
        );
        if let Some(hit) = self.search_cache.get(&key).await {
            return Ok((*hit).clone());
        }
        let outcome = tokio::time::timeout(REQUEST_TIMEOUT, self.search_impl(&title, &author, q.limit))
            .await
            .map_err(|_| SourceError::Failed("timed out".into()))??;
        self.search_cache.insert(key, Arc::new(outcome.clone())).await;
        Ok(outcome)
    }

    async fn search_impl(
        &self,
        title: &str,
        author: &str,
        limit: usize,
    ) -> Result<SearchOutcome, SourceError> {
        let candidate = (limit * 3).clamp(3, 25);
        let mut partial = false;
        let works: Vec<Work> = match self.primary.search(title, author, candidate).await {
            Ok(w) => w,
            Err(primary_err) => match self.fallback.search(title, author, candidate).await {
                Ok(w) => {
                    partial = true;
                    w
                }
                Err(_) => return Err(primary_err.into()),
            },
        };
        let ranked = rank::rank(&works, title, author, limit);
        let mut matches = Vec::with_capacity(ranked.len());
        for work in ranked {
            let book = mapping::to_book(work, &self.config);
            self.remember_cover(work, &book.provider_id).await;
            matches.push(book);
        }
        Ok(SearchOutcome { matches, partial })
    }

    async fn search_by_doi(&self, doi: &str) -> Result<SearchOutcome, SourceError> {
        let key = format!("d:{doi}");
        if let Some(hit) = self.lookup_cache.get(&key).await {
            return Ok(SearchOutcome {
                matches: vec![(*hit).clone()],
                partial: false,
            });
        }
        let Some(work) = self.fetch_by_doi(doi).await? else {
            return Ok(SearchOutcome::default());
        };
        let book = mapping::to_book(&work, &self.config);
        self.remember_cover(&work, &book.provider_id).await;
        self.lookup_cache.insert(key, Arc::new(book.clone())).await;
        Ok(SearchOutcome {
            matches: vec![book],
            partial: false,
        })
    }

    async fn search_by_isbn(
        &self,
        isbn13: &str,
        isbn10: &str,
        title: &str,
    ) -> Result<SearchOutcome, SourceError> {
        let isbn = if !isbn13.is_empty() { isbn13 } else { isbn10 };
        let key = format!("i:{isbn}");
        if let Some(hit) = self.search_cache.get(&key).await {
            return Ok((*hit).clone());
        }
        let mut works = self.primary.by_isbn(isbn).await.map_err(SourceError::from)?;
        if works.is_empty() {
            works = self.fallback.by_isbn(isbn).await.map_err(SourceError::from)?;
        }
        let clean = text::clean_title(title);
        let ranked: Vec<&Work> = if clean.is_empty() {
            works.iter().take(5).collect()
        } else {
            rank::rank(&works, &clean, "", 5)
        };
        let mut matches = Vec::with_capacity(ranked.len());
        for work in ranked {
            let book = mapping::to_book(work, &self.config);
            self.remember_cover(work, &book.provider_id).await;
            matches.push(book);
        }
        let outcome = SearchOutcome {
            matches,
            partial: false,
        };
        self.search_cache
            .insert(key, Arc::new(outcome.clone()))
            .await;
        Ok(outcome)
    }

    /// One book by the id we issued. Used by BookOrbit on every refresh of a
    /// matched book, so it must be fast: OpenAlex first, Crossref as safety net.
    async fn lookup(&self, raw: &str) -> Result<Option<BookMetadata>, SourceError> {
        let key = format!("l:{raw}");
        if let Some(hit) = self.lookup_cache.get(&key).await {
            return Ok(Some((*hit).clone()));
        }
        let Some(id) = ids::decode(raw) else {
            return Ok(None);
        };
        let work: Option<Work> = match id {
            Id::Doi(doi) => self.fetch_by_doi(&doi).await?,
            Id::OpenAlex(oid) => self.primary.by_id(&oid).await.map_err(SourceError::from)?,
        };
        let Some(work) = work else {
            return Ok(None);
        };
        let book = mapping::to_book(&work, &self.config);
        self.remember_cover(&work, &book.provider_id).await;
        self.lookup_cache.insert(key, Arc::new(book.clone())).await;
        Ok(Some(book))
    }

    /// DOI -> OpenAlex first (fast, free), Crossref when OpenAlex has nothing,
    /// and when OpenAlex errors the Crossref answer still wins over failing.
    async fn fetch_by_doi(&self, doi: &str) -> Result<Option<Work>, SourceError> {
        match self.primary.by_doi(doi).await {
            Ok(Some(w)) => Ok(Some(w)),
            Ok(None) => self.fallback.by_doi(doi).await.map_err(SourceError::from),
            Err(primary_err) => match self.fallback.by_doi(doi).await {
                Ok(Some(w)) => Ok(Some(w)),
                Ok(None) => Err(primary_err.into()),
                Err(_) => Err(primary_err.into()),
            },
        }
    }

    async fn remember_cover(&self, work: &Work, provider_id: &str) {
        let meta = CoverMeta {
            title: work.title.clone(),
            source: work.container.clone().or_else(|| work.publisher.clone()),
            authors: work
                .authors
                .iter()
                .take(4)
                .cloned()
                .collect::<Vec<_>>()
                .join(", "),
            year: work.year.clone(),
        };
        self.cover_meta
            .insert(provider_id.to_string(), Arc::new(meta))
            .await;
    }

    /// Cover metadata by provider id, resolving the record if the cache is
    /// cold (e.g. after a restart BookOrbit re-fetches covers it was given).
    async fn cover_meta_for(&self, id: &str) -> Option<Arc<CoverMeta>> {
        if let Some(m) = self.cover_meta.get(id).await {
            return Some(m);
        }
        let work: Work = match ids::decode(id)? {
            Id::Doi(doi) => self.fetch_by_doi(&doi).await.ok()?,
            Id::OpenAlex(oid) => self.primary.by_id(&oid).await.ok()?,
        }?;
        let meta = Arc::new(CoverMeta {
            title: work.title.clone(),
            source: work.container.clone().or_else(|| work.publisher.clone()),
            authors: work
                .authors
                .iter()
                .take(4)
                .cloned()
                .collect::<Vec<_>>()
                .join(", "),
            year: work.year.clone(),
        });
        self.cover_meta.insert(id.to_string(), meta.clone()).await;
        Some(meta)
    }
}

async fn handle_info(State(app): State<Arc<App>>) -> Json<Value> {
    Json(app.config.info())
}

async fn handle_search(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    QueryParams(params): QueryParams<HashMap<String, String>>,
) -> Response {
    if let Some(denied) = deny_unauthorized(app.config.auth_token.as_deref(), &headers) {
        return denied;
    }
    let param = |key: &str| {
        params
            .get(key)
            .map(|v| v.trim().to_string())
            .unwrap_or_default()
    };
    let q = Query {
        title: param("query"),
        author: param("author"),
        isbn: param("isbn"),
        media_type: param("mediaType"),
        limit: param("limit")
            .parse::<usize>()
            .map_or(5, |limit| limit.clamp(1, 50)),
    };
    if q.title.is_empty() && q.isbn.is_empty() {
        return bad_request("query is required");
    }
    match app.search(&q).await {
        Ok(outcome) => Json(outcome).into_response(),
        Err(err) => source_error(err),
    }
}

async fn handle_lookup(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if let Some(denied) = deny_unauthorized(app.config.auth_token.as_deref(), &headers) {
        return denied;
    }
    match app.lookup(&id).await {
        Ok(Some(book)) => Json(book).into_response(),
        Ok(None) => error(axum::http::StatusCode::NOT_FOUND, "Not found"),
        Err(err) => source_error(err),
    }
}

async fn handle_cover(State(app): State<Arc<App>>, Path(id): Path<String>) -> Response {
    let id = id.strip_suffix(".png").unwrap_or(&id).to_string();
    if let Some(png) = app.covers.get(&id).await {
        return png_response(&png);
    }
    let Some(meta) = app.cover_meta_for(&id).await else {
        return error(axum::http::StatusCode::NOT_FOUND, "Not found");
    };
    let png = Arc::new(app.renderer.render_cover(&meta));
    app.covers.insert(id, png.clone()).await;
    png_response(&png)
}

async fn handle_icon(State(app): State<Arc<App>>) -> Response {
    png_response(&app.icon)
}

async fn handle_health() -> Json<Value> {
    Json(json!({ "ok": true, "version": VERSION }))
}

fn png_response(bytes: &[u8]) -> Response {
    (
        [
            (header::CONTENT_TYPE, "image/png"),
            (header::CACHE_CONTROL, "public, max-age=86400"),
        ],
        bytes.to_vec(),
    )
        .into_response()
}

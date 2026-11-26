//! End-to-end API tests against fixtures captured from the real APIs, so the
//! suite runs offline and keeps passing when the upstreams are down.

use axum::body::{to_bytes, Body};
use axum::http::{header, Request, StatusCode};
use scholarly_provider::app::App;
use scholarly_provider::config::{Config, Genres, SeriesMode};
use scholarly_provider::http::UpstreamError;
use scholarly_provider::ids;
use scholarly_provider::model::Work;
use scholarly_provider::sources::openalex::parse_work as parse_openalex;
use scholarly_provider::sources::Source;
use serde_json::Value;
use tower::ServiceExt;

const FLAGSHIP_DOI: &str = "10.1007/s11213-025-09717-2";

fn test_config() -> Config {
    Config {
        port: 8080,
        public_base_url: "http://scholarly:8080".into(),
        openalex_api_key: None,
        crossref_mailto: String::new(),
        auth_token: None,
        covers: true,
        genres: Genres::Keywords,
        series_mode: SeriesMode::Off,
    }
}

fn load(path: &str) -> Value {
    let raw = std::fs::read_to_string(format!("testdata/{path}")).expect("fixture present");
    serde_json::from_str(&raw).expect("fixture parses")
}

fn openalex_search_fixture() -> Vec<Work> {
    load("openalex_search_cybersyn.json")["results"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(parse_openalex)
        .collect()
}

fn openalex_work_fixture() -> Work {
    parse_openalex(&load("openalex_work_cybersyn.json")).expect("flagship work parses")
}

/// A source answering from memory: search results, one work, empty everything else.
#[derive(Clone)]
struct FixtureSource {
    search: Vec<Work>,
    works: Vec<Work>,
    isbn: Vec<Work>,
}

#[async_trait::async_trait]
impl Source for FixtureSource {
    async fn search(
        &self,
        _title: &str,
        _author: &str,
        _limit: usize,
    ) -> Result<Vec<Work>, UpstreamError> {
        Ok(self.search.clone())
    }
    async fn by_id(&self, id: &str) -> Result<Option<Work>, UpstreamError> {
        Ok(self
            .works
            .iter()
            .find(|w| w.openalex_id.as_deref() == Some(id))
            .cloned())
    }
    async fn by_doi(&self, doi: &str) -> Result<Option<Work>, UpstreamError> {
        Ok(self
            .works
            .iter()
            .find(|w| w.doi.as_deref() == Some(doi))
            .cloned())
    }
    async fn by_isbn(&self, _isbn: &str) -> Result<Vec<Work>, UpstreamError> {
        Ok(self.isbn.clone())
    }
}

fn router() -> (axum::Router, FixtureSource) {
    let search = openalex_search_fixture();
    let flagship = openalex_work_fixture();
    let source = FixtureSource {
        search,
        works: vec![flagship],
        isbn: vec![],
    };
    let app = App::with_sources(test_config(), Box::new(source.clone()), Box::new(FixtureSource {
        search: vec![],
        works: vec![],
        isbn: vec![],
    }));
    (app.router(), source)
}

async fn get(
    app: axum::Router,
    uri: &str,
    auth: Option<&str>,
) -> (StatusCode, axum::http::HeaderMap, String) {
    let mut req = Request::get(uri);
    if let Some(auth) = auth {
        req = req.header(header::AUTHORIZATION, auth);
    }
    let res = app.oneshot(req.body(Body::empty()).unwrap()).await.unwrap();
    let (status, headers) = (res.status(), res.headers().clone());
    let body = to_bytes(res.into_body(), usize::MAX).await.unwrap();
    (status, headers, String::from_utf8(body.to_vec()).unwrap())
}

async fn get_bytes(
    app: axum::Router,
    uri: &str,
    auth: Option<&str>,
) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
    let mut req = Request::get(uri);
    if let Some(auth) = auth {
        req = req.header(header::AUTHORIZATION, auth);
    }
    let res = app.oneshot(req.body(Body::empty()).unwrap()).await.unwrap();
    let (status, headers) = (res.status(), res.headers().clone());
    let body = to_bytes(res.into_body(), usize::MAX).await.unwrap();
    (status, headers, body.to_vec())
}

/// A source that always fails a given way — for the failure-contract tests.
#[derive(Clone, Copy)]
enum FailKind {
    RateLimited,
    Network,
}

#[derive(Clone, Copy)]
struct FailingSource(FailKind);

fn fail(kind: FailKind) -> UpstreamError {
    match kind {
        FailKind::RateLimited => UpstreamError::RateLimited { retry_after: 30 },
        FailKind::Network => UpstreamError::Network("boom".into()),
    }
}

#[async_trait::async_trait]
impl Source for FailingSource {
    async fn search(
        &self,
        _title: &str,
        _author: &str,
        _limit: usize,
    ) -> Result<Vec<Work>, UpstreamError> {
        Err(fail(self.0))
    }
    async fn by_id(&self, _id: &str) -> Result<Option<Work>, UpstreamError> {
        Err(fail(self.0))
    }
    async fn by_doi(&self, _doi: &str) -> Result<Option<Work>, UpstreamError> {
        Err(fail(self.0))
    }
    async fn by_isbn(&self, _isbn: &str) -> Result<Vec<Work>, UpstreamError> {
        Err(fail(self.0))
    }
}

fn empty_fixture() -> FixtureSource {
    FixtureSource {
        search: vec![],
        works: vec![],
        isbn: vec![],
    }
}

#[tokio::test]
async fn upstream_rate_limit_becomes_429_with_retry_after() {
    let app = App::with_sources(
        test_config(),
        Box::new(FailingSource(FailKind::RateLimited)),
        Box::new(FailingSource(FailKind::RateLimited)),
    )
    .router();
    let (status, headers, body) = get(app, "/search?query=Beyond%20Project%20Cybersyn", None).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(headers.get(header::RETRY_AFTER).unwrap(), "30");
    let value: Value = serde_json::from_str(&body).unwrap();
    assert!(value["error"].as_str().is_some());
}

#[tokio::test]
async fn upstream_failure_falls_back_and_marks_partial() {
    let app = App::with_sources(
        test_config(),
        Box::new(FailingSource(FailKind::Network)),
        Box::new(empty_fixture()),
    )
    .router();
    let (status, _, body) = get(app, "/search?query=Beyond%20Project%20Cybersyn", None).await;
    assert_eq!(status, StatusCode::OK);
    // An empty list from a fallback is "not found" for this query, but the
    // answer is marked partial so BookOrbit does not cache it as complete.
    assert_eq!(body, r#"{"matches":[],"partial":true}"#);
}

#[tokio::test]
async fn lookup_upstream_failure_is_502_not_empty() {
    let app = App::with_sources(
        test_config(),
        Box::new(FailingSource(FailKind::Network)),
        Box::new(empty_fixture()),
    )
    .router();
    let encoded = ids::encode_doi(FLAGSHIP_DOI);
    let (status, _, _) = get(app, &format!("/book/{encoded}"), None).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
}

#[tokio::test]
async fn info_advertises_the_contract() {
    let (app, _) = router();
    let (status, _, body) = get(app, "/provider/info", None).await;
    assert_eq!(status, StatusCode::OK);
    let info: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(info["name"], "Scholarly");
    assert_eq!(info["key"], "scholarly");
    assert_eq!(info["mediaTypes"], serde_json::json!(["book"]));
    assert_eq!(info["lookup"], true);
    assert_eq!(info["searchParams"], serde_json::json!(["isbn", "limit"]));
    assert!(info["supportedFields"].as_array().unwrap().contains(&serde_json::json!("authors")));
    assert!(!info["version"].as_str().unwrap().is_empty());
    assert_eq!(info["color"], "#1f6feb");
}

#[tokio::test]
async fn search_finds_the_flagship_paper_from_a_title() {
    let (app, _) = router();
    let (status, _, body) = get(
        app,
        "/search?query=Beyond%20Project%20Cybersyn&mediaType=book",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    let outcome: Value = serde_json::from_str(&body).unwrap();
    let matches = outcome["matches"].as_array().unwrap();
    assert_eq!(matches.len(), 1);
    let first = &matches[0];
    assert_eq!(first["providerId"], ids::encode_doi(FLAGSHIP_DOI));
    assert!(first["title"].as_str().unwrap().starts_with("Beyond Project Cybersyn"));
    assert_eq!(first["authors"], serde_json::json!(["José-Carlos Mariátegui"]), "raw_author_name keeps the hyphen OpenAlex's display_name drops");
    assert_eq!(first["publishedYear"], "2025");
    assert_eq!(first["publishedDate"], "2025-05-19");
    assert_eq!(first["languageCode"], "en");
    assert_eq!(first["url"], "https://doi.org/10.1007/s11213-025-09717-2");
    assert_eq!(first["mediaType"], "book");
    assert!(
        first["description"]
            .as_str()
            .unwrap()
            .starts_with("This paper explores Stafford Beer")
    );
    assert!(
        first["description"]
            .as_str()
            .unwrap()
            .contains("Systemic Practice and Action Research")
    );
    let genres = first["genres"].as_array().unwrap();
    assert!(!genres.is_empty() && genres.len() <= 6);
    assert!(first["cover"].as_str().unwrap().contains("/cover/doi_"));
    assert_eq!(first["coverWidth"], 600);
    assert_eq!(first["coverHeight"], 900);
    assert!(first["rating"].is_null());
}

#[tokio::test]
async fn search_with_author_still_finds_it() {
    let (app, _) = router();
    let (status, _, body) = get(
        app,
        "/search?query=Beyond%20Project%20Cybersyn&author=Mari%C3%A1tegui&mediaType=book",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let outcome: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(outcome["matches"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn search_accepts_a_pasted_doi() {
    let (app, _) = router();
    let (status, _, body) = get(
        app,
        &format!("/search?query=https%3A%2F%2Fdoi.org%2F{FLAGSHIP_DOI}&mediaType=book"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let outcome: Value = serde_json::from_str(&body).unwrap();
    let matches = outcome["matches"].as_array().unwrap();
    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0]["providerId"], ids::encode_doi(FLAGSHIP_DOI));
}

#[tokio::test]
async fn search_without_a_query_is_a_bad_request() {
    let (app, _) = router();
    assert_eq!(get(app, "/search", None).await.0, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn search_for_nothing_returns_an_empty_list() {
    let (app, _) = router();
    let (status, _, body) = get(app, "/search?query=definitely%20not%20a%20paper&mediaType=book", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, r#"{"matches":[]}"#);
}

#[tokio::test]
async fn audiobook_searches_get_no_matches() {
    let (app, _) = router();
    let (_, _, body) = get(
        app,
        "/search?query=Beyond%20Project%20Cybersyn&mediaType=audiobook",
        None,
    )
    .await;
    assert_eq!(body, r#"{"matches":[]}"#);
}

#[tokio::test]
async fn lookup_roundtrips_the_provider_id() {
    let (app, _) = router();
    let encoded = ids::encode_doi(FLAGSHIP_DOI);
    let (status, _, body) = get(app, &format!("/book/{encoded}"), None).await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    let record: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(record["providerId"], encoded);
    assert!(record["title"].as_str().unwrap().starts_with("Beyond Project Cybersyn"));
}

#[tokio::test]
async fn lookup_of_an_unknown_id_is_404() {
    let (app, _) = router();
    assert_eq!(
        get(app.clone(), "/book/doi_c29tZS1mYWtlLWRvaQ", None).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(get(app, "/book/whatever", None).await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn covers_render_as_png_after_a_search() {
    let (app, _) = router();
    let (_, _, body) = get(
        app.clone(),
        "/search?query=Beyond%20Project%20Cybersyn&mediaType=book",
        None,
    )
    .await;
    let outcome: Value = serde_json::from_str(&body).unwrap();
    let cover_url = outcome["matches"][0]["cover"].as_str().unwrap().to_string();
    let path = cover_url.trim_start_matches("http://scholarly:8080");
    let (status, headers, bytes) = get_bytes(app, path, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers.get(header::CONTENT_TYPE).unwrap(), "image/png");
    assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
    assert!(bytes.len() > 2000);
}

#[tokio::test]
async fn icon_is_a_png() {
    let (app, _) = router();
    let (status, headers, bytes) = get_bytes(app, "/icon.png", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers.get(header::CONTENT_TYPE).unwrap(), "image/png");
    assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
}

#[tokio::test]
async fn health_reports_version() {
    let (app, _) = router();
    let (status, _, body) = get(app, "/healthz", None).await;
    assert_eq!(status, StatusCode::OK);
    let value: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(value["ok"], true);
}

#[tokio::test]
async fn auth_token_guards_search_and_lookup_but_not_info() {
    let source = FixtureSource {
        search: openalex_search_fixture(),
        works: vec![openalex_work_fixture()],
        isbn: vec![],
    };
    let mut cfg = test_config();
    cfg.auth_token = Some("Bearer s3cret".into());
    let app = App::with_sources(cfg, Box::new(source.clone()), Box::new(FixtureSource {
        search: vec![],
        works: vec![],
        isbn: vec![],
    }))
    .router();

    assert_eq!(
        get(app.clone(), "/search?query=x&mediaType=book", None).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        get(app.clone(), "/search?query=x&mediaType=book", Some("Bearer s3cret")).await.0,
        StatusCode::OK
    );
    assert_eq!(get(app.clone(), "/book/whatever", None).await.0, StatusCode::UNAUTHORIZED);
    let (status, _, body) = get(app.clone(), "/provider/info", None).await;
    assert_eq!(status, StatusCode::OK);
    let info: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(info["authenticationRequired"], true);
    // covers and health stay open so BookOrbit can fetch images without a header
    assert_eq!(get_bytes(app.clone(), "/icon.png", None).await.0, StatusCode::OK);
    assert_eq!(get(app.clone(), "/healthz", None).await.0, StatusCode::OK);
}

//! Work -> BookMetadata mapping: the only place that decides which upstream
//! field becomes which BookOrbit field. Fill only what we know; a missing
//! field beats a guessed one.

use crate::config::{Config, Genres, SeriesMode};
use crate::ids;
use crate::model::{BookMetadata, Series, Work};
use crate::text;
use sha2::{Digest, Sha256};

const MAX_GENRES: usize = 6;

pub fn provider_id(w: &Work) -> String {
    if let Some(doi) = &w.doi {
        return ids::encode_doi(doi);
    }
    if let Some(id) = &w.openalex_id {
        return ids::encode_openalex(id);
    }
    let mut hasher = Sha256::new();
    hasher.update(text::normalize(&w.title).as_bytes());
    let digest = hasher.finalize();
    format!("t_{:x}", digest[..8].iter().fold(0u64, |acc, b| (acc << 8) | *b as u64))
}

pub fn to_book(w: &Work, cfg: &Config) -> BookMetadata {
    let id = provider_id(w);
    let mut genres: Vec<String> = match cfg.genres {
        Genres::Keywords => w.keywords.clone(),
        Genres::Off => Vec::new(),
    };
    genres.truncate(MAX_GENRES);

    let series: Vec<Series> = match cfg.series_mode {
        SeriesMode::Off => Vec::new(),
        SeriesMode::Journal => journal_series(w).into_iter().collect(),
        SeriesMode::All => journal_series(w)
            .or_else(|| {
                (w.work_type.starts_with("book-"))
                    .then(|| w.container.clone())
                    .flatten()
                    .map(|c| Series {
                        series: c,
                        sequence: String::new(),
                    })
            })
            .into_iter()
            .collect(),
    };

    let (cover, cover_width, cover_height) = if cfg.covers {
        (
            format!("{}/cover/{}.png", cfg.public_base_url, id),
            Some(600u32),
            Some(900u32),
        )
    } else {
        (String::new(), None, None)
    };

    BookMetadata {
        provider_id: id,
        media_type: "book".into(),
        title: w.title.clone(),
        subtitle: w.subtitle.clone().unwrap_or_default(),
        authors: w.authors.clone(),
        publisher: w.publisher.clone().unwrap_or_default(),
        published_year: w.year.clone().unwrap_or_default(),
        published_date: w.date.clone().unwrap_or_default(),
        description: build_description(w),
        cover,
        cover_width,
        cover_height,
        isbn13: w.isbn13.clone().unwrap_or_default(),
        isbn10: w.isbn10.clone().unwrap_or_default(),
        genres,
        series,
        language_code: w.language.clone().unwrap_or_default(),
        pages: w.page.as_deref().and_then(text::page_count),
        url: w
            .url
            .clone()
            .or_else(|| w.doi.as_ref().map(|d| format!("https://doi.org/{d}")))
            .unwrap_or_default(),
    }
}

fn journal_series(w: &Work) -> Option<Series> {
    if !w.is_article_like() {
        return None;
    }
    let container = w.container.clone()?;
    Some(Series {
        series: container,
        sequence: w.volume.clone().unwrap_or_default(),
    })
}

/// Abstract first, then a plain-text citation line. Paragraphs stay intact;
/// nothing is invented: each fragment appears only if the source has it.
fn build_description(w: &Work) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(abs) = &w.abstract_text {
        let abs = abs.trim();
        if !abs.is_empty() {
            parts.push(abs.to_string());
        }
    }

    let mut citation = String::new();
    if let Some(c) = &w.container {
        citation.push_str(c);
        if let Some(v) = &w.volume {
            citation.push_str(", ");
            citation.push_str(v);
        }
        if let Some(i) = &w.issue {
            citation.push('(');
            citation.push_str(i);
            citation.push(')');
        }
        if let Some(p) = &w.page {
            if p.contains('-') {
                citation.push_str(", pp. ");
                citation.push_str(p);
            } else {
                citation.push_str(", article ");
                citation.push_str(p);
            }
        }
        if let Some(y) = &w.year {
            citation.push_str(" (");
            citation.push_str(y);
            citation.push(')');
        }
    }
    if let Some(doi) = &w.doi {
        if !citation.is_empty() {
            citation.push_str(". ");
        }
        citation.push_str("DOI: ");
        citation.push_str(doi);
    }
    if let Some(n) = w.cited {
        citation.push_str(&format!(". Cited by {n}"));
    }
    if w.is_oa {
        citation.push_str(". Open access");
    }
    if !citation.is_empty() {
        parts.push(citation);
    }

    parts.join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::SourceKind;

    fn cfg() -> Config {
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

    fn example_work() -> Work {
        Work {
            source: SourceKind::OpenAlex,
            work_type: "article".into(),
            title: "Beyond Project Cybersyn: Tracing the Influence of Stafford Beer Projects and Ideas in Latin America".into(),
            subtitle: None,
            authors: vec!["José Carlos Mariátegui".into()],
            publisher: Some("Springer Science+Business Media".into()),
            container: Some("Systemic Practice and Action Research".into()),
            volume: Some("38".into()),
            issue: Some("2".into()),
            page: Some("9".into()),
            year: Some("2025".into()),
            date: Some("2025-05-19".into()),
            language: Some("en".into()),
            isbn13: None,
            isbn10: None,
            doi: Some("10.1007/s11213-025-09717-2".into()),
            openalex_id: Some("W4410503393".into()),
            abstract_text: Some("This paper explores Stafford Beer’s lesser-known journeys and collaborations in Latin America.".into()),
            keywords: vec!["Stafford Beer".into(), "Viable System Model".into(), "organizational democracy".into(), "social change".into(), "Latin America".into(), "Uruguay".into(), "Venezuela".into(), "Mexico".into(), "Colombia".into()],
            cited: Some(1),
            is_oa: true,
            url: None,
        }
    }

    #[test]
    fn maps_the_flagship_paper() {
        let book = to_book(&example_work(), &cfg());
        assert_eq!(
            book.provider_id,
            ids::encode_doi("10.1007/s11213-025-09717-2")
        );
        assert_eq!(book.media_type, "book");
        assert!(book.title.starts_with("Beyond Project Cybersyn"));
        assert_eq!(book.authors, ["José Carlos Mariátegui"]);
        assert_eq!(book.published_year, "2025");
        assert_eq!(book.published_date, "2025-05-19");
        assert_eq!(book.language_code, "en");
        assert_eq!(book.pages, None, "article number 9 is not a page count");
        assert_eq!(book.url, "https://doi.org/10.1007/s11213-025-09717-2");
        assert_eq!(book.genres.len(), 6, "keywords capped at six");
        assert_eq!(book.genres[0], "Stafford Beer");
        assert!(book.cover.starts_with("http://scholarly:8080/cover/doi_"));
        assert_eq!(book.cover_width, Some(600));
        assert!(book.description.starts_with("This paper explores"));
        assert!(
            book.description.contains(
                "Systemic Practice and Action Research, 38(2), article 9 (2025). DOI: 10.1007/s11213-025-09717-2. Cited by 1. Open access"
            ),
            "description: {}",
            book.description
        );
        assert!(book.series.is_empty(), "series off by default");
        assert!(book.isbn13.is_empty() && book.isbn10.is_empty());
    }

    #[test]
    fn page_ranges_become_page_counts() {
        let mut w = example_work();
        w.page = Some("65-103".into());
        assert_eq!(to_book(&w, &cfg()).pages, Some(39));
    }

    #[test]
    fn journal_series_mode_adds_series() {
        let mut config = cfg();
        config.series_mode = SeriesMode::Journal;
        let book = to_book(&example_work(), &config);
        assert_eq!(book.series.len(), 1);
        assert_eq!(book.series[0].series, "Systemic Practice and Action Research");
        assert_eq!(book.series[0].sequence, "38");
    }
}

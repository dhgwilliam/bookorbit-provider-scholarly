//! Local ranking and deduplication over upstream results.
//!
//! Upstream relevance is a suggestion only: Crossref's `query.title` put the
//! exact paper fifth, and OpenAlex happily returns adjacent works. We re-rank
//! with title similarity (partial match against a sliding window), author
//! overlap and a per-type prior, then drop anything under the bar. Precision
//! over recall: BookOrbit's field rules are global, and it remembers empty
//! answers, so a wrong result is worse than no result.

use std::collections::HashSet;

use strsim::normalized_levenshtein;

use crate::model::{accepted_type, Work};
use crate::text;

const TITLE_THRESHOLD: f64 = 0.80;
const TOTAL_THRESHOLD: f64 = 0.80;
const SHORT_QUERY_TOKENS: usize = 3;

/// Rank works best-first, deduplicated, at most `limit`.
pub fn rank<'a>(works: &'a [Work], title: &str, author: &str, limit: usize) -> Vec<&'a Work> {
    let query = text::normalize(title);
    let query_tokens: Vec<&str> = query.split(' ').collect();
    let author_tokens = text::author_tokens(author);

    let mut scored: Vec<(f64, &'a Work)> = works
        .iter()
        .filter(|w| accepted_type(&w.work_type))
        .filter_map(|w| score(w, &query, &query_tokens, &author_tokens).map(|s| (s, w)))
        .collect();

    scored.sort_by(|(a, wa), (b, wb)| {
        b.total_cmp(a).then_with(|| {
            wb.cited
                .unwrap_or(0)
                .cmp(&wa.cited.unwrap_or(0))
                .then_with(|| wb.year.cmp(&wa.year))
        })
    });

    let mut out: Vec<&'a Work> = Vec::with_capacity(limit.min(scored.len()));
    let mut seen: HashSet<String> = HashSet::new();
    for (_, work) in scored {
        let key = dedupe_key(work);
        if seen.insert(key) {
            out.push(work);
            if out.len() == limit {
                break;
            }
        }
    }
    out
}

fn score(w: &Work, query: &str, query_tokens: &[&str], author_tokens: &[String]) -> Option<f64> {
    let title = text::normalize(&w.title);
    if title.is_empty() {
        return None;
    }

    let title_score = title_score(&query, &title);

    let author_score = author_score(w, author_tokens);
    // When the client names an author and nobody matches, the result is a
    // different work with the same title — drop it.
    if !author_tokens.is_empty() && author_score == 0.0 {
        return None;
    }

    // A one- or two-word query is unidentifiable on its own ("Introduction")
    // unless the record title is equally short or the author pins it down.
    let is_short = query_tokens.len() < SHORT_QUERY_TOKENS;
    let title_tokens = title.split(' ').count();
    if is_short && query != title && title_tokens > 3 && author_score != 1.0 {
        return None;
    }

    let total = 0.75 * title_score + 0.20 * author_score + 0.05 * type_prior(w);
    if total < TOTAL_THRESHOLD || title_score < TITLE_THRESHOLD {
        return None;
    }
    Some(total)
}

fn title_score(query: &str, title: &str) -> f64 {
    if query == title {
        return 1.0;
    }
    if query.len() >= 12 && title.contains(query) {
        // The whole query is the beginning of the record title.
        return 1.0;
    }
    // Query-anchored partial match: how well does some window of the record
    // title equal the query? Word coverage alone is too weak — "definitely
    // not a paper" would match any title containing those four words.
    partial_ratio(query, title).max(normalized_levenshtein(query, title))
}

/// Best normalized Levenshtein over a sliding window of the *query* against
/// the record title. When the query is at least as long as the title, there
/// is no window to slide, and the full ratio is the honest answer.
fn partial_ratio(query: &str, title: &str) -> f64 {
    let qn = query.chars().count();
    let tn = title.chars().count();
    if qn < 3 || qn >= tn {
        return 0.0;
    }
    let title_chars: Vec<char> = title.chars().collect();
    let mut best = 0.0f64;
    for start in 0..=title_chars.len() - qn {
        let window: String = title_chars[start..start + qn].iter().collect();
        let s = normalized_levenshtein(query, &window);
        if s > best {
            best = s;
        }
    }
    best
}

fn author_score(w: &Work, author_tokens: &[String]) -> f64 {
    if author_tokens.is_empty() {
        return 0.5; // unknown author: neutral, not a penalty
    }
    let work_tokens: HashSet<String> = w
        .authors
        .iter()
        .flat_map(|a| text::normalize(a).split(' ').map(str::to_string).collect::<Vec<_>>())
        .collect();
    if author_tokens.iter().any(|t| work_tokens.contains(t)) {
        1.0
    } else {
        0.0
    }
}

fn type_prior(w: &Work) -> f64 {
    match w.work_type.as_str() {
        "book" | "monograph" | "edited-book" | "reference-book" => 1.0,
        "article" | "journal-article" => 0.97,
        "review" => 0.94,
        "conference-paper" | "proceedings-article" => 0.93,
        "book-chapter" | "book-section" | "book-part" => 0.92,
        "dissertation" | "report" => 0.90,
        _ => 0.85,
    }
}

fn dedupe_key(w: &Work) -> String {
    if let Some(doi) = &w.doi {
        return format!("doi:{doi}");
    }
    if let Some(id) = &w.openalex_id {
        return format!("oa:{id}");
    }
    format!("t:{}", text::normalize(&w.title))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn work(title: &str, doi: Option<&str>, authors: &[&str], work_type: &str) -> Work {
        Work {
            source: crate::model::SourceKind::OpenAlex,
            work_type: work_type.to_string(),
            title: title.to_string(),
            subtitle: None,
            authors: authors.iter().map(|s| s.to_string()).collect(),
            publisher: None,
            container: None,
            volume: None,
            issue: None,
            page: None,
            year: Some("2025".into()),
            date: None,
            language: None,
            isbn13: None,
            isbn10: None,
            doi: doi.map(str::to_string),
            openalex_id: None,
            abstract_text: None,
            keywords: vec![],
            cited: Some(1),
            is_oa: false,
            url: None,
        }
    }

    #[test]
    fn exact_title_with_author_ranks_first() {
        let works = vec![
            work("Revisiting Cybersyn: A participatory framework", None, &["Paul Wilson"], "article"),
            work(
                "Beyond Project Cybersyn: Tracing the Influence of Stafford Beer Projects and Ideas in Latin America",
                Some("10.1007/s11213-025-09717-2"),
                &["José-Carlos Mariátegui"],
                "article",
            ),
        ];
        let ranked = rank(&works, "Beyond Project Cybersyn", "Mariátegui", 5);
        assert_eq!(ranked.len(), 1);
        assert_eq!(ranked[0].doi.as_deref(), Some("10.1007/s11213-025-09717-2"));
    }

    #[test]
    fn rejects_author_mismatch() {
        let works = vec![work(
            "Beyond Project Cybersyn: Tracing the Influence of Stafford Beer Projects and Ideas in Latin America",
            Some("10.1007/s11213-025-09717-2"),
            &["José-Carlos Mariátegui"],
            "article",
        )];
        assert!(rank(&works, "Beyond Project Cybersyn", "Smith", 5).is_empty());
        assert!(rank(&works, "Beyond Project Cybersyn", "Mariategui", 5).len() == 1, "accents must not matter");
    }

    #[test]
    fn rejects_short_ambiguous_queries() {
        let works = vec![work("Introduction: The Impact of the Structure of Scientific Revolutions", Some("10.1017/x.2"), &["K. Brad Wray"], "book-chapter")];
        assert!(rank(&works, "Introduction", "", 5).is_empty(), "1-token query without author");
        assert_eq!(rank(&works, "Introduction", "Wray", 5).len(), 1);
    }

    #[test]
    fn dedupes_by_doi() {
        let a = work("Same Title", Some("10.1/x"), &["A B"], "article");
        let b = work("Same Title", Some("10.1/x"), &["A B"], "article");
        assert_eq!(rank(&[a, b], "Same Title", "", 5).len(), 1);
    }

    #[test]
    fn drops_non_shelf_types() {
        let works = vec![work("Dataset of Things", Some("10.1/d"), &["A B"], "dataset")];
        assert!(rank(&works, "Dataset of Things", "", 5).is_empty());
    }
}

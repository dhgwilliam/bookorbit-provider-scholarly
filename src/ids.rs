//! Identifier detection and the providerId codec.
//!
//! BookOrbit stores provider ids on books and puts them in URL paths on
//! `/book/{id}` lookups, so ids must never contain a slash. DOIs do, so they
//! are base64url-encoded behind the `doi_` prefix; OpenAlex ids (`W...`) are
//! URL-safe already and keep the `oa_` prefix.

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use regex::Regex;
use std::sync::LazyLock;

pub const DOI_PREFIX: &str = "doi_";
pub const OA_PREFIX: &str = "oa_";

static DOI_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b10\.\d{4,9}/[-._;()/:a-z0-9]+\b").expect("valid doi regex")
});
static ARXIV_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:arxiv\s*:)?\s*(\d{4}\.\d{4,5})(?:v\d+)?").expect("valid arxiv regex")
});

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Id {
    Doi(String),
    OpenAlex(String),
}

pub fn encode_doi(doi: &str) -> String {
    format!("{DOI_PREFIX}{}", URL_SAFE_NO_PAD.encode(doi.as_bytes()))
}

pub fn encode_openalex(id: &str) -> String {
    format!("{OA_PREFIX}{id}")
}

/// Decode a provider id issued by us. Unknown shapes answer `None`, which the
/// lookup route turns into a 404.
pub fn decode(id: &str) -> Option<Id> {
    if let Some(rest) = id.strip_prefix(DOI_PREFIX) {
        let bytes = URL_SAFE_NO_PAD.decode(rest).ok()?;
        let doi = String::from_utf8(bytes).ok()?;
        return is_doi(&doi).then_some(Id::Doi(doi));
    }
    if let Some(rest) = id.strip_prefix(OA_PREFIX) {
        let ok = !rest.is_empty() && rest.len() <= 64 && rest.chars().all(|c| c.is_ascii_alphanumeric());
        return ok.then(|| Id::OpenAlex(rest.to_string()));
    }
    None
}

pub fn is_doi(s: &str) -> bool {
    DOI_RE.is_match(s.trim())
}

/// Find a DOI inside a free-text query (someone pasted it into the search box).
pub fn find_doi(s: &str) -> Option<String> {
    let m = DOI_RE.find(s)?;
    let mut doi = m.as_str().to_string();
    while doi.ends_with(['.', ',', ';', ':', ')', ']']) {
        doi.pop();
    }
    Some(doi)
}

/// Find an arXiv id in free text. Returned ids are accepted by OpenAlex via
/// `filter=ids.arxiv:`, so lookups ride the same path as everything else.
pub fn find_arxiv(s: &str) -> Option<String> {
    ARXIV_RE.captures(s).map(|c| c[1].to_string())
}

/// Return (isbn13, isbn10) when the string is a plausible ISBN; both are
/// validated with their check digit. Empty strings mean "not that kind".
pub fn parse_isbn(raw: &str) -> Option<(String, String)> {
    let digits: String = raw
        .chars()
        .filter(|c| c.is_ascii_digit() || *c == 'x' || *c == 'X')
        .collect::<String>()
        .to_lowercase();
    match digits.len() {
        13 if digits.chars().all(|c| c.is_ascii_digit()) && isbn13_ok(&digits) => {
            Some((digits, String::new()))
        }
        10 if isbn10_ok(&digits) => Some((String::new(), digits)),
        _ => None,
    }
}

fn isbn13_ok(d: &str) -> bool {
    let sum: u32 = d
        .chars()
        .take(12)
        .enumerate()
        .map(|(i, c)| c.to_digit(10).expect("ascii digit") * if i % 2 == 0 { 1 } else { 3 })
        .sum();
    (10 - (sum % 10)) % 10 == d.chars().nth(12).expect("13 digits").to_digit(10).expect("digit")
}

fn isbn10_ok(d: &str) -> bool {
    let vals: Vec<u32> = d
        .chars()
        .map(|c| if c == 'x' { 10 } else { c.to_digit(10).expect("digit") })
        .collect();
    vals.iter()
        .enumerate()
        .map(|(i, v)| (10 - i as u32) * v)
        .sum::<u32>()
        % 11
        == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_doi_in_free_text() {
        assert_eq!(
            find_doi("see https://doi.org/10.1007/s11213-025-09717-2 for details").as_deref(),
            Some("10.1007/s11213-025-09717-2")
        );
        assert_eq!(
            find_doi("10.1007/s11213-025-09717-2.").as_deref(),
            Some("10.1007/s11213-025-09717-2")
        );
        assert!(find_doi("no identifier here").is_none());
    }

    #[test]
    fn codec_roundtrips() {
        let doi = "10.1007/s11213-025-09717-2";
        let encoded = encode_doi(doi);
        assert!(!encoded.contains('/'));
        assert_eq!(decode(&encoded), Some(Id::Doi(doi.to_string())));
        let oa = encode_openalex("W4410503393");
        assert_eq!(decode(&oa), Some(Id::OpenAlex("W4410503393".to_string())));
        assert!(decode("goodreads:123").is_none());
        assert!(decode("doi_!!!not-base64!!!").is_none());
    }

    #[test]
    fn isbn_validation() {
        // 978-0-226-45812-0 (University of Chicago Press edition of Kuhn)
        assert_eq!(
            parse_isbn("978-0-226-45812-0").as_ref().map(|(a, _)| a.as_str()),
            Some("9780226458120")
        );
        assert_eq!(
            parse_isbn("9780226458120").as_ref().map(|(a, _)| a.as_str()),
            Some("9780226458120")
        );
        assert!(parse_isbn("9780226458121").is_none(), "bad check digit");
        assert!(parse_isbn("123").is_none());
        assert!(parse_isbn("").is_none());
    }

    #[test]
    fn finds_arxiv_ids() {
        assert_eq!(find_arxiv("arXiv:1706.03762").as_deref(), Some("1706.03762"));
        assert_eq!(find_arxiv("see 1706.03762v3"), Some("1706.03762".to_string()));
    }
}

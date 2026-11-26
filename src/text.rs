//! Text normalisation: query cleaning, name formatting, JATS stripping,
//! OpenAlex abstract reconstruction, page counting.

use regex::Regex;
use std::sync::LazyLock;
use unicode_normalization::UnicodeNormalization;

static TITLE_ELEMENT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?is)<(?:\w+:)?title>.*?</(?:\w+:)?title>").expect("valid title regex")
});
static NUMERIC_ENTITY_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"&#(?:x([0-9a-fA-F]+)|(\d+));").expect("valid entity regex")
});

/// Case/diacritic/punctuation-insensitive token string used for matching.
pub fn normalize(s: &str) -> String {
    let nfkd: String = s
        .nfkd()
        .filter(|c| !matches!(c, '\u{0300}'..='\u{036f}'))
        .collect();
    let lower = nfkd.to_lowercase();
    let mut out = String::with_capacity(lower.len());
    for c in lower.chars() {
        if c.is_alphanumeric() {
            out.push(c);
        } else {
            out.push(' ');
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn strip_trailing_year(s: &str) -> &str {
    let mut cur = s;
    loop {
        let t = cur.trim_end();
        let mut changed = false;
        for (open, close) in [('(', ')'), ('[', ']')] {
            if let Some(rest) = t.strip_suffix(close) {
                if let Some(start) = rest.rfind(open) {
                    let inner = &rest[start + 1..];
                    if inner.len() == 4 && inner.chars().all(|c| c.is_ascii_digit()) {
                        cur = rest[..start].trim_end();
                        changed = true;
                        break;
                    }
                }
            }
        }
        if !changed {
            break;
        }
    }
    cur
}

/// Clean a title as it might arrive from a filename: strip a trailing file
/// extension, "(2025)"-style year parentheticals, and an `" - Author"` tail.
/// Identifier detection happens on the raw string before this is called.
pub fn clean_title(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    if let Some(pos) = s.rfind('.') {
        let ext = &s[pos + 1..];
        let prefix_has_dot = s[..pos].contains('.');
        if !prefix_has_dot && !ext.is_empty() && ext.len() <= 5 && ext.chars().all(|c| c.is_ascii_alphabetic()) {
            s.truncate(pos);
        }
    }
    let s = strip_trailing_year(&s).trim();
    // "Title - Author" is the classic filename pattern; keep the main title
    // when the tail is short (an author name is a handful of words at most).
    for sep in [" - ", " – "] {
        if let Some(pos) = s.find(sep) {
            let tail = s[pos + sep.len()..].trim();
            if tail.split_whitespace().count() <= 5 {
                return s[..pos].trim().to_string();
            }
        }
    }
    s.to_string()
}

pub fn clean_author(raw: &str) -> String {
    let s = raw.trim().trim_end_matches(|c: char| !c.is_alphanumeric());
    strip_trailing_year(s).trim().to_string()
}

/// Normalised tokens of length >= 3 used for author matching.
pub fn author_tokens(author: &str) -> Vec<String> {
    normalize(author)
        .split(' ')
        .filter(|t| t.chars().count() >= 3)
        .map(str::to_string)
        .collect()
}

/// Build a display name from Crossref author parts; falls back to the `name` field.
pub fn author_name(given: Option<&str>, family: Option<&str>, name: Option<&str>) -> String {
    let given = given.map(str::trim).unwrap_or("");
    let family = family.map(str::trim).unwrap_or("");
    match (given.is_empty(), family.is_empty()) {
        (false, false) => format!("{given} {family}"),
        (false, true) => given.to_string(),
        (true, false) => family.to_string(),
        (true, true) => name.map(str::trim).unwrap_or("").to_string(),
    }
}

/// Decode the handful of entities publishers actually use, including numeric ones.
pub fn decode_entities(s: &str) -> String {
    let basic = s
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ");
    NUMERIC_ENTITY_RE
        .replace_all(&basic, |caps: &regex::Captures| {
            let code = caps
                .get(1)
                .map(|m| u32::from_str_radix(m.as_str(), 16).ok())
                .flatten()
                .or_else(|| caps.get(2).and_then(|m| m.as_str().parse::<u32>().ok()));
            match code.and_then(char::from_u32) {
                Some(c) => c.to_string(),
                None => String::new(),
            }
        })
        .to_string()
}

/// Strip JATS XML (Crossref abstracts) to plain text, preserving paragraphs.
pub fn strip_jats(raw: &str) -> String {
    let without_title = TITLE_ELEMENT_RE.replace_all(raw, " ");
    let text = html2text::from_read(std::io::Cursor::new(without_title.as_bytes()), 1000)
        .unwrap_or_default();
    text.split('\n')
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Rebuild an abstract from OpenAlex's inverted index, words in position order.
pub fn reconstruct_abstract(inverted: &serde_json::Value) -> Option<String> {
    let obj = inverted.as_object()?;
    let mut words: Vec<(usize, &str)> = Vec::new();
    for (word, positions) in obj {
        if let Some(arr) = positions.as_array() {
            for p in arr {
                if let Some(i) = p.as_u64() {
                    words.push((i as usize, word.as_str()));
                }
            }
        }
    }
    if words.is_empty() {
        return None;
    }
    words.sort_by_key(|(i, _)| *i);
    Some(words.into_iter().map(|(_, w)| w).collect::<Vec<_>>().join(" "))
}

/// A page range like "65-103" becomes a count; roman numerals, article
/// numbers and single pages are not a book length.
pub fn page_count(page: &str) -> Option<u32> {
    let mut parts = page.splitn(2, '-').map(str::trim);
    let a: u32 = parts.next()?.parse().ok()?;
    let b: u32 = parts.next()?.parse().ok()?;
    (b >= a && b - a < 5000).then_some(b - a + 1)
}

pub fn collapse_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn normalizes_accents_and_case() {
        assert_eq!(normalize("José-Carlos Mariátegui"), "jose carlos mariategui");
        assert_eq!(normalize("  The   Structure\t of "), "the structure of");
    }

    #[test]
    fn cleans_filename_artifacts() {
        assert_eq!(clean_title("Beyond Project Cybersyn.pdf"), "Beyond Project Cybersyn");
        assert_eq!(clean_title("Beyond Project Cybersyn (2025)"), "Beyond Project Cybersyn");
        assert_eq!(
            clean_title("Beyond Project Cybersyn - Mariategui (2025).pdf"),
            "Beyond Project Cybersyn"
        );
        assert_eq!(
            clean_title("Beyond Project Cybersyn – Mariategui"),
            "Beyond Project Cybersyn"
        );
        assert_eq!(clean_title("10.1007/s11213-025-09717-2"), "10.1007/s11213-025-09717-2");
        assert_eq!(clean_title("Dr. Strangelove"), "Dr. Strangelove");
    }

    #[test]
    fn strips_jats() {
        let jats = "<jats:title>Abstract</jats:title>\n<jats:p>This paper explores Stafford Beer’s journeys &amp; collaborations.</jats:p>";
        let text = strip_jats(jats);
        assert!(text.starts_with("This paper explores"));
        assert!(text.contains("&"));
        assert!(!text.contains("Abstract"));
        assert!(!text.contains("<jats:"));
    }

    #[test]
    fn reconstructs_inverted_abstract() {
        let inv = json!({ "the": [0, 2], "cat": [1] });
        assert_eq!(reconstruct_abstract(&inv).as_deref(), Some("the cat the"));
        assert!(reconstruct_abstract(&json!(null)).is_none());
    }

    #[test]
    fn counts_pages_only_for_ranges() {
        assert_eq!(page_count("65-103"), Some(39));
        assert_eq!(page_count("xix-xx"), None);
        assert_eq!(page_count("9"), None);
        assert_eq!(page_count(""), None);
    }

    #[test]
    fn formats_author_names() {
        assert_eq!(author_name(Some("José-Carlos"), Some("Mariátegui"), None), "José-Carlos Mariátegui");
        assert_eq!(author_name(None, Some("Mariátegui"), None), "Mariátegui");
        assert_eq!(author_name(None, None, Some("World Health Organization")), "World Health Organization");
    }

    #[test]
    fn decodes_entities() {
        assert_eq!(
            decode_entities("Kuhn's &lt;i&gt;Structure&lt;/i&gt; &#8212; 3rd ed."),
            "Kuhn's <i>Structure</i> — 3rd ed."
        );
    }
}

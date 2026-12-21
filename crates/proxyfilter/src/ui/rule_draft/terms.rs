//! `;`-separated condition text codec shared by the apps, hosts and ports
//! fields. Codec failures keep a typed cause; no text, index or input is echoed.

/// Typed codec failure. Display text comes from the catalog, never from input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TermError {
    UnclosedQuote,
    Empty,
}

impl TermError {
    /// Localized, catalog-backed reason for codec-only call sites.
    pub fn text(self) -> String {
        super::validation::Cause::from(self).text()
    }
}

/// Split raw field text into trimmed terms. Double quotes protect `;` inside
/// a term and are stripped in pairs; doubled `""` inside quotes represents a
/// literal `"`. An unclosed quote is an error.
pub fn split_terms(raw: &str) -> Result<Vec<String>, TermError> {
    if raw.trim().is_empty() {
        return Ok(Vec::new());
    }
    let mut terms = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '"' => {
                if quoted && chars.peek() == Some(&'"') {
                    chars.next();
                    current.push('"');
                } else {
                    quoted = !quoted;
                    current.push(ch);
                }
            }
            ';' if !quoted => {
                push_term(&mut terms, &current)?;
                current.clear();
            }
            _ => current.push(ch),
        }
    }
    if quoted {
        return Err(TermError::UnclosedQuote);
    }
    push_term(&mut terms, &current)?;
    Ok(terms)
}

fn push_term(terms: &mut Vec<String>, raw: &str) -> Result<(), TermError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(TermError::Empty);
    }
    let term = unquote(trimmed);
    if term.is_empty() {
        return Err(TermError::Empty);
    }
    terms.push(term);
    Ok(())
}

/// Remove one pair of surrounding double quotes, keeping the inner text
/// verbatim so quoted paths with spaces round-trip unchanged.
fn unquote(term: &str) -> String {
    let inner = term
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'));
    inner.unwrap_or(term).to_owned()
}

/// Quote a stored term when re-serializing would otherwise split it again.
pub(super) fn quote_term(term: &str) -> String {
    if term.contains(';') || term.contains('"') {
        format!("\"{}\"", term.replace('"', "\"\""))
    } else {
        term.to_owned()
    }
}

/// Canonical field text for a stored list; the editor initializes its `Field`
/// with this so an untouched save compares equal and skips the rewrite.
pub fn join_terms(items: &[String]) -> String {
    items
        .iter()
        .map(|item| quote_term(item))
        .collect::<Vec<_>>()
        .join("; ")
}

/// Append picker-supplied terms to existing field text, skipping names that
/// are already present. Unparseable current text is an error so a caller can
/// leave the field untouched instead of overwriting a half-typed condition.
pub fn append_terms(raw: &str, additions: &[String]) -> Result<String, TermError> {
    let mut terms = split_terms(raw)?;
    for addition in additions {
        let term = addition.trim();
        if term.is_empty() || terms.iter().any(|existing| existing == term) {
            continue;
        }
        terms.push(term.to_owned());
    }
    Ok(join_terms(&terms))
}

/// Remove the first matching term (case-insensitive for app names, exact fallback)
/// from a `;`-separated field while preserving remaining terms and quoting.
pub fn remove_term(raw: &str, target: &str) -> Result<String, TermError> {
    let mut terms = split_terms(raw)?;
    let needle = target.trim();
    if let Some(pos) = terms
        .iter()
        .position(|existing| existing == needle || existing.eq_ignore_ascii_case(needle))
    {
        terms.remove(pos);
    }
    Ok(join_terms(&terms))
}

#[cfg(test)]
mod tests {
    use super::{join_terms, split_terms};

    #[test]
    fn splits_on_semicolons_and_trims() {
        assert_eq!(split_terms(" a.exe ; b.exe ").unwrap(), ["a.exe", "b.exe"]);
        assert_eq!(split_terms("").unwrap(), Vec::<String>::new());
        assert_eq!(split_terms("   ").unwrap(), Vec::<String>::new());
    }

    #[test]
    fn quoted_terms_keep_semicolons_and_spaces() {
        assert_eq!(
            split_terms("\"C:\\a;b\\c.exe\"; other.exe").unwrap(),
            ["C:\\a;b\\c.exe", "other.exe"]
        );
        assert_eq!(
            split_terms("\" D:\\dir with space\\app.exe \"").unwrap(),
            [" D:\\dir with space\\app.exe "]
        );
        // A lone quote inside a term still toggles protection for the rest.
        assert!(split_terms("\"unterminated").is_err());
    }

    #[test]
    fn empty_terms_between_semicolons_are_rejected() {
        for raw in ["a;;b", ";a", "a;", " ; "] {
            assert!(split_terms(raw).is_err(), "{raw}");
        }
        assert!(split_terms("\"\"").is_err());
    }

    #[test]
    fn append_terms_dedups_and_preserves_order() {
        let raw = "a.exe; \"C:\\dir;b\\c.exe\"";
        let additions = vec![
            "a.exe".to_owned(),
            "  ".to_owned(),
            "d.exe".to_owned(),
            "C:\\dir;b\\c.exe".to_owned(),
            "e.exe".to_owned(),
        ];
        assert_eq!(
            super::append_terms(raw, &additions).unwrap(),
            "a.exe; \"C:\\dir;b\\c.exe\"; d.exe; e.exe"
        );
        // Empty existing text just becomes the additions.
        assert_eq!(
            super::append_terms("", &["x.exe".to_owned()]).unwrap(),
            "x.exe"
        );
        // Unparseable input must fail instead of dropping the typed text.
        assert!(super::append_terms("\"open", &["x.exe".to_owned()]).is_err());
        assert!(super::append_terms("a;;b", &["x.exe".to_owned()]).is_err());
    }

    #[test]
    fn join_quotes_only_terms_that_need_it() {
        assert_eq!(join_terms(&["a.exe".into()]), "a.exe");
        assert_eq!(
            join_terms(&["a;b".into(), "c.exe".into()]),
            "\"a;b\"; c.exe"
        );
        // Round-trip: a stored term containing `;` survives quoted; plain
        // terms come back trimmed, matching the core's own per-term trim.
        let stored = vec![" D:\\private;a\\b.exe".to_owned(), "other.exe ".to_owned()];
        let text = join_terms(&stored);
        assert_eq!(
            split_terms(&text).unwrap(),
            [" D:\\private;a\\b.exe", "other.exe"]
        );
        // Embedded double quotes round-trip via RFC-style doubled quotes without
        // breaking Windows backslashes.
        let quoted = vec![
            r#"C:\dir\say "hi";x.exe"#.to_owned(),
            "plain.exe".to_owned(),
        ];
        let encoded = join_terms(&quoted);
        assert_eq!(split_terms(&encoded).unwrap(), quoted);
    }

    #[test]
    fn remove_term_drops_single_entry_and_preserves_rest() {
        assert_eq!(
            super::remove_term("xray.exe; chrome.exe; pwsh.exe", "chrome.exe").unwrap(),
            "xray.exe; pwsh.exe"
        );
        assert_eq!(super::remove_term("xray.exe", "XRAY.EXE").unwrap(), "");
        assert_eq!(
            super::remove_term("a.exe; b.exe", "missing.exe").unwrap(),
            "a.exe; b.exe"
        );
    }
}

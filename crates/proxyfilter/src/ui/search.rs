//! What the search box of a page finds: one term, or several separated by `|`
//! of which any may match. Upper and lower case are the same.

pub(in crate::ui) struct Terms(Vec<String>);

impl Terms {
    pub(in crate::ui) fn new(text: &str) -> Self {
        Self(
            text.split('|')
                .map(|term| term.trim().to_lowercase())
                .filter(|term| !term.is_empty())
                .collect(),
        )
    }

    pub(in crate::ui) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Whether `found` holds for any term; everything matches no terms.
    pub(in crate::ui) fn any(&self, found: impl Fn(&str) -> bool) -> bool {
        self.0.is_empty() || self.0.iter().any(|term| found(term))
    }

    /// Whether any term is part of any of `texts`.
    pub(in crate::ui) fn hit(&self, texts: &[&str]) -> bool {
        self.any(|term| texts.iter().any(|text| text.to_lowercase().contains(term)))
    }
}

#[cfg(test)]
mod tests {
    use super::Terms;

    #[test]
    fn any_of_the_terms_is_enough_and_blanks_do_not_count() {
        let terms = Terms::new(" Chrome |  | :443");
        assert!(terms.hit(&["chrome.exe"]) && terms.hit(&["x", "10.0.0.1:443"]));
        assert!(!terms.hit(&["firefox", "80"]));
        for blank in ["", "  ", "|", " | | "] {
            assert!(Terms::new(blank).is_empty() && Terms::new(blank).hit(&["anything"]));
        }
    }
}

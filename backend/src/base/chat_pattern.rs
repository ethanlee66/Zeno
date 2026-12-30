//! One pattern of a chat rule or the WeChat policy: plain text, or a regular expression after `re:`.
use crate::base::store_error::StoreError;
use fancy_regex::Regex;

enum Matcher { Literal(String), Regex(Box<Regex>) }
pub struct Pattern { pub source: String, matcher: Matcher }

impl Pattern {
    pub fn compile(value: &str) -> Result<Option<Self>, StoreError> {
        let value = value.trim();
        if value.is_empty() { return Ok(None); }
        let matcher = match value.strip_prefix("re:") {
            Some(pat) => Matcher::Regex(Box::new(Regex::new(&format!("(?i){pat}")).map_err(|_| StoreError::UnsupportedRule)?)),
            None => Matcher::Literal(value.to_lowercase()),
        };
        Ok(Some(Self { source: value.into(), matcher }))
    }

    pub fn matches(&self, value: &str) -> Result<bool, StoreError> {
        match &self.matcher {
            Matcher::Literal(pat) => Ok(value.to_lowercase().contains(pat)),
            Matcher::Regex(pat) => pat.is_match(value).map_err(|_| StoreError::UnsupportedRule),
        }
    }

    pub fn matches_with_lower(&self, value: &str, lower: &str) -> Result<bool, StoreError> {
        match &self.matcher {
            Matcher::Literal(pat) => Ok(lower.contains(pat)),
            Matcher::Regex(pat) => pat.is_match(value).map_err(|_| StoreError::UnsupportedRule),
        }
    }
}

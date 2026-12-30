//! Why stored files or a request for them could not be used.

#[derive(Debug)]
pub enum StoreError { Request, Read, Json, Config { field: String, message: String }, UnsupportedRule, UnsupportedData }

impl StoreError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Request => "invalid_request", Self::Read => "read_error", Self::Json => "invalid_json",
            Self::Config { .. } => "invalid_config", Self::UnsupportedRule => "unsupported_rule",
            Self::UnsupportedData => "unsupported_data",
        }
    }
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self { Self::Config { message, .. } => f.write_str(message), other => f.write_str(other.code()) }
    }
}

use std::fmt;

/// A browser error. Kept small and cloneable so it can be stored in tabs.
#[derive(Debug, Clone)]
pub struct BrowserError(pub String);

impl BrowserError {
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }

    pub fn message(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for BrowserError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for BrowserError {}

impl From<reqwest::Error> for BrowserError {
    fn from(value: reqwest::Error) -> Self {
        Self(value.to_string())
    }
}

impl From<std::io::Error> for BrowserError {
    fn from(value: std::io::Error) -> Self {
        Self(value.to_string())
    }
}

impl From<url::ParseError> for BrowserError {
    fn from(value: url::ParseError) -> Self {
        Self(value.to_string())
    }
}

impl From<image::ImageError> for BrowserError {
    fn from(value: image::ImageError) -> Self {
        Self(value.to_string())
    }
}

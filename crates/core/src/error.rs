use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// Server answered with this non-success HTTP status.
    Http(u16),
    /// Network failure (connect, reset, timeout).
    Net(String),
    /// Local file or database failure.
    Io(String),
    /// Download was cancelled; resume state was saved.
    Cancelled,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Http(code) => write!(f, "server returned HTTP {code}"),
            Error::Net(e) => write!(f, "network error: {e}"),
            Error::Io(e) => write!(f, "file error: {e}"),
            Error::Cancelled => write!(f, "cancelled"),
        }
    }
}

impl std::error::Error for Error {}

impl From<reqwest::Error> for Error {
    fn from(e: reqwest::Error) -> Self {
        match e.status() {
            Some(s) => Error::Http(s.as_u16()),
            None => Error::Net(e.to_string()),
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e.to_string())
    }
}

//! Find out a file's size, whether the server accepts byte ranges, and its ETag.

use reqwest::header::{CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_RANGE, ETAG, LAST_MODIFIED, RANGE};
use reqwest::StatusCode;

use crate::Error;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeInfo {
    pub final_url: String,
    pub size: Option<u64>,
    pub ranges: bool,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub content_disposition: Option<String>,
}

/// Sends `GET` with `Range: bytes=0-0` and reads only the headers.
pub async fn probe(client: &reqwest::Client, url: &str) -> Result<ProbeInfo, Error> {
    let r = client.get(url).header(RANGE, "bytes=0-0").send().await?;
    let status = r.status();
    if !status.is_success() {
        return Err(Error::Http(status.as_u16()));
    }
    let h = r.headers();
    let text = |name| h.get(name).and_then(|v: &reqwest::header::HeaderValue| v.to_str().ok());
    let ranges = status == StatusCode::PARTIAL_CONTENT;
    let size = if ranges {
        // "bytes 0-0/12345"
        text(CONTENT_RANGE).and_then(|v| v.rsplit('/').next()?.parse().ok())
    } else {
        text(CONTENT_LENGTH).and_then(|v| v.parse().ok())
    };
    Ok(ProbeInfo {
        final_url: r.url().to_string(),
        size,
        ranges,
        etag: text(ETAG).map(str::to_owned),
        last_modified: text(LAST_MODIFIED).map(str::to_owned),
        content_disposition: text(CONTENT_DISPOSITION).map(str::to_owned),
    })
    // body dropped here without being read
}

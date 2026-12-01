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
pub async fn probe(
    client: &reqwest::Client,
    url: &str,
    headers: &reqwest::header::HeaderMap,
) -> Result<ProbeInfo, Error> {
    let r = client.get(url).headers(headers.clone()).header(RANGE, "bytes=0-0").send().await?;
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
        // Many servers send raw UTF-8 names (e.g. Bangla) here, which to_str() would reject.
        content_disposition: h.get(CONTENT_DISPOSITION).map(|v| String::from_utf8_lossy(v.as_bytes()).into_owned()),
    })
    // body dropped here without being read
}

/// File name for a URL: Content-Disposition, then final URL, then the URL itself (Windows-safe).
/// Falls back to the URL's name if the server can't be reached.
pub async fn suggest_name(url: &str) -> String {
    let client = reqwest::Client::builder()
        .user_agent(concat!("SpeedPull/", env!("CARGO_PKG_VERSION")))
        .timeout(std::time::Duration::from_secs(15))
        .build();
    match client {
        Ok(c) => match probe(&c, url, &reqwest::header::HeaderMap::new()).await {
            Ok(p) => crate::naming::file_name(p.content_disposition.as_deref(), &p.final_url, url),
            Err(_) => crate::naming::file_name(None, url, url),
        },
        Err(_) => crate::naming::file_name(None, url, url),
    }
}

/// The one header rule for the probe and the download, so a link the probe accepts never fails later.
/// Values go in as raw bytes: browsers send non-ASCII cookie values as UTF-8. Control characters are refused.
pub(crate) fn header_map(pairs: &[(String, String)]) -> Result<reqwest::header::HeaderMap, Error> {
    let mut m = reqwest::header::HeaderMap::new();
    for (k, v) in pairs {
        let name = reqwest::header::HeaderName::from_bytes(k.as_bytes())
            .map_err(|_| Error::Net(format!("bad header name {k}")))?;
        let value = reqwest::header::HeaderValue::from_bytes(v.as_bytes())
            .map_err(|_| Error::Net(format!("bad header value for {k}")))?;
        m.insert(name, value);
    }
    Ok(m)
}

/// Checks that the link really gives the file (with the browser's headers) and picks its name:
/// Content-Disposition, then the browser's suggested name, then the final URL, then the URL.
pub async fn check_link(
    url: &str,
    headers: &[(String, String)],
    name_hint: Option<&str>,
) -> Result<(String, ProbeInfo), Error> {
    let map = header_map(headers)?;
    let client = reqwest::Client::builder()
        .user_agent(concat!("SpeedPull/", env!("CARGO_PKG_VERSION")))
        .timeout(std::time::Duration::from_secs(8))
        .http1_only()
        .build()
        .map_err(|e| Error::Net(e.to_string()))?;
    let info = probe(&client, url, &map).await?;
    let name = match (info.content_disposition.as_deref(), name_hint.map(str::trim).filter(|h| !h.is_empty())) {
        (Some(cd), _) => crate::naming::file_name(Some(cd), &info.final_url, url),
        (None, Some(hint)) => crate::naming::windows_safe(hint.rsplit(['/', '\\']).next().unwrap_or(hint)),
        (None, None) => crate::naming::file_name(None, &info.final_url, url),
    };
    Ok((name, info))
}

#[cfg(test)]
mod tests {
    use super::header_map;

    fn pair(k: &str, v: &str) -> Vec<(String, String)> {
        vec![(k.into(), v.into())]
    }

    #[test]
    fn non_ascii_cookie_is_kept_as_utf8() {
        let m = header_map(&pair("Cookie", "name=Ünïcode")).unwrap();
        assert_eq!(m["cookie"].as_bytes(), "name=Ünïcode".as_bytes());
    }

    #[test]
    fn control_characters_are_refused() {
        assert!(header_map(&pair("Cookie", "a=1\r\nX-Evil: 1")).is_err());
        assert!(header_map(&pair("Bad Name", "1")).is_err());
    }
}

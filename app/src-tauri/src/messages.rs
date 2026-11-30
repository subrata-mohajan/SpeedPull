//! Turns extension messages into manager requests.

use serde_json::Value;
use speedpull_manager::AddRequest;

/// `{"type":"add","url","referrer","cookies","userAgent","filename"}` → AddRequest. Only http(s) links.
pub fn to_request(m: &Value) -> Result<AddRequest, String> {
    let url = m["url"].as_str().map(str::trim).ok_or("missing url")?;
    let lower = url.to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return Err("only http and https links can be downloaded".into());
    }
    let text = |k: &str| m[k].as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
    let headers = [("Cookie", "cookies"), ("Referer", "referrer"), ("User-Agent", "userAgent")]
        .into_iter()
        .filter_map(|(h, k)| text(k).map(|v| (h.to_string(), v)))
        .collect();
    Ok(AddRequest { url: url.to_string(), headers, name_hint: text("filename") })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn add_message_to_request() {
        let m = json!({"type":"add","url":"https://x/a.zip","referrer":"https://x/page","cookies":"a=1; b=2","userAgent":"Mozilla/5.0 X","filename":"a.zip"});
        let r = to_request(&m).unwrap();
        assert_eq!(r.url, "https://x/a.zip");
        assert_eq!(r.name_hint.as_deref(), Some("a.zip"));
        assert!(r.headers.contains(&("Cookie".into(), "a=1; b=2".into())));
        assert!(r.headers.contains(&("Referer".into(), "https://x/page".into())));
        assert!(r.headers.contains(&("User-Agent".into(), "Mozilla/5.0 X".into())));
    }

    #[test]
    fn empty_fields_are_left_out() {
        let r = to_request(&json!({"type":"add","url":"https://x/a.zip","cookies":"","referrer":null})).unwrap();
        assert!(r.headers.is_empty());
        assert_eq!(r.name_hint, None);
    }

    #[test]
    fn only_http_links() {
        assert!(to_request(&json!({"type":"add","url":"file:///C:/secret"})).is_err());
        assert!(to_request(&json!({"type":"add","url":"javascript:alert(1)"})).is_err());
        assert!(to_request(&json!({"type":"add"})).is_err());
        assert!(to_request(&json!({"type":"add","url":"HTTPS://X/a"})).is_ok());
    }
}

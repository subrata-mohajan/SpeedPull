//! Picks a safe file name for a download and never reuses an existing file.

use std::path::{Path, PathBuf};

const RESERVED: [&str; 22] = [
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8", "com9", "lpt1", "lpt2",
    "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

fn pct_decode(s: &str) -> String {
    let b = s.as_bytes();
    let hex = |c: u8| (c as char).to_digit(16);
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Name from a Content-Disposition header: `filename*=UTF-8''...` wins over `filename="..."`.
fn from_content_disposition(cd: &str) -> Option<String> {
    let mut plain = None;
    for part in cd.split(';').map(str::trim) {
        let Some((k, v)) = part.split_once('=') else { continue };
        let v = v.trim();
        match k.trim().to_ascii_lowercase().as_str() {
            "filename*" => {
                let encoded = v.splitn(3, '\'').nth(2)?;
                return Some(pct_decode(encoded.trim_matches('"')));
            }
            "filename" => plain = Some(v.trim_matches('"').to_string()),
            _ => {}
        }
    }
    plain
}

/// Last path segment of a URL, percent-decoded ("" when the path is empty).
fn from_url(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let path = rest.split(['?', '#']).next().unwrap_or("");
    match path.split_once('/') {
        Some((_, p)) => pct_decode(p.rsplit('/').next().unwrap_or("")),
        None => String::new(),
    }
}

pub fn file_name(content_disposition: Option<&str>, final_url: &str, url: &str) -> String {
    let raw = content_disposition
        .and_then(from_content_disposition)
        .filter(|n| !n.trim().is_empty())
        .or_else(|| Some(from_url(final_url)).filter(|n| !n.trim().is_empty()))
        .unwrap_or_else(|| from_url(url));
    windows_safe(&raw)
}

/// Replaces characters Windows forbids, trims trailing dots/spaces, guards reserved device names.
pub fn windows_safe(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if c < ' ' || "<>:\"/\\|?*".contains(c) { '_' } else { c })
        .collect();
    let cleaned = cleaned.trim_end_matches(['.', ' ']).trim_start().to_string();
    if cleaned.is_empty() {
        return "download.bin".into();
    }
    let stem = cleaned.split('.').next().unwrap_or("").to_ascii_lowercase();
    if RESERVED.contains(&stem.as_str()) {
        format!("_{cleaned}")
    } else {
        cleaned
    }
}

/// `dir/name` if neither it nor its `.part` exists, else "stem (n).ext".
pub fn free_path(dir: &Path, name: &str) -> PathBuf {
    free_path_with(dir, name, |_| false)
}

/// Like `free_path`, but `also_taken` can reserve names that don't exist on disk yet (queued downloads).
pub fn free_path_with(dir: &Path, name: &str, also_taken: impl Fn(&Path) -> bool) -> PathBuf {
    let taken = |p: &Path| p.exists() || crate_part(p).exists() || also_taken(p);
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    std::iter::once(dir.join(name))
        .chain((1..).map(|n| dir.join(format!("{stem} ({n}){ext}"))))
        .find(|p| !taken(p))
        .expect("some name is free")
}

fn crate_part(p: &Path) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(".part");
    s.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_disposition_plain() {
        assert_eq!(file_name(Some("attachment; filename=\"a b.zip\""), "https://x/y", "https://x/y"), "a b.zip");
    }

    #[test]
    fn content_disposition_utf8_name() {
        let cd = "attachment; filename=\"fallback.pdf\"; filename*=UTF-8''%E0%A6%AC%E0%A6%87.pdf";
        assert_eq!(file_name(Some(cd), "https://x/y", "https://x/y"), "বই.pdf");
    }

    #[test]
    fn falls_back_to_final_url() {
        assert_eq!(file_name(None, "https://x/dl/file.iso?x=1", "https://x/get?id=5"), "file.iso");
        assert_eq!(file_name(None, "https://x/", "https://x/a/b.bin"), "b.bin");
        assert_eq!(file_name(None, "https://x/", "https://x"), "download.bin");
    }

    #[test]
    fn reserved_names() {
        assert_eq!(windows_safe("con.txt"), "_con.txt");
        assert_eq!(windows_safe("NUL"), "_NUL");
        assert_eq!(windows_safe("lpt9.log"), "_lpt9.log");
        assert_eq!(windows_safe("console.txt"), "console.txt");
    }

    #[test]
    fn unsafe_characters_and_trailing_dots() {
        assert_eq!(windows_safe("a<b>:c\"d|e?f*.zip"), "a_b__c_d_e_f_.zip");
        assert_eq!(windows_safe("name. . "), "name");
        assert_eq!(windows_safe("bad\u{0}\u{1f}name"), "bad__name");
        assert_eq!(windows_safe(".."), "download.bin");
        assert_eq!(windows_safe("   "), "download.bin");
    }

    #[test]
    fn trailing_escape_decoded() {
        assert_eq!(file_name(None, "https://x/a%20", "https://x/a%20"), "a");
        assert_eq!(file_name(None, "https://x/a%2Fb.zip", "https://x/a%2Fb.zip"), "a_b.zip");
    }

    #[test]
    fn same_name_twice_gets_suffix() {
        let dir = std::env::temp_dir().join(format!("sp-naming-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(free_path(&dir, "a.zip"), dir.join("a.zip"));
        std::fs::write(dir.join("a.zip"), b"x").unwrap();
        assert_eq!(free_path(&dir, "a.zip"), dir.join("a (1).zip"));
        std::fs::write(dir.join("a (1).zip"), b"x").unwrap();
        assert_eq!(free_path(&dir, "a.zip"), dir.join("a (2).zip"));
        std::fs::write(dir.join("noext.part"), b"x").unwrap();
        assert_eq!(free_path(&dir, "noext"), dir.join("noext (1)"), "an unfinished .part also reserves the name");
    }
}

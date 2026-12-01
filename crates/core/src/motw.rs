//! Mark-of-the-Web: tells Windows the file came from the internet, so SmartScreen and Office Protected View
//! still check it. The browser would add it itself, but a captured download never reaches the browser.

use std::io;
use std::path::Path;

/// Strips user name and password, which must never be written to disk.
fn clean(url: &str) -> Option<String> {
    let mut u = reqwest::Url::parse(url).ok()?;
    let _ = u.set_username("");
    let _ = u.set_password(None);
    Some(u.to_string())
}

/// Writes `<path>:Zone.Identifier` (Internet zone, like Chrome and Edge). Fails on disks without
/// alternate data streams (FAT32, exFAT); the file itself is fine then.
pub fn mark(path: &Path, url: &str, referrer: Option<&str>) -> io::Result<()> {
    let mut text = String::from("[ZoneTransfer]\r\nZoneId=3\r\n");
    if let Some(r) = referrer.and_then(clean) {
        text.push_str(&format!("ReferrerUrl={r}\r\n"));
    }
    if let Some(h) = clean(url) {
        text.push_str(&format!("HostUrl={h}\r\n"));
    }
    let mut ads = path.as_os_str().to_owned();
    ads.push(":Zone.Identifier");
    std::fs::write(ads, text)
}

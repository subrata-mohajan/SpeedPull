//! speedpull get <URL> [-o <PATH>] [--max-conns <N>]

use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use clap::{Parser, Subcommand};
use speedpull_core::engine::{download, Options, Progress, DEFAULT_START};
use speedpull_core::Error;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

#[derive(Parser)]
#[command(name = "speedpull", version, about = "Fast, self-tuning downloader")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Download a URL
    Get {
        url: String,
        /// Output file (default: name from the URL, in the current folder)
        #[arg(short = 'o', long)]
        output: Option<PathBuf>,
        /// Upper limit for parallel connections
        #[arg(long, default_value_t = 32)]
        max_conns: usize,
    },
}

/// Last path segment of the URL, percent-decoded and made safe for Windows; "download.bin" if empty.
fn default_name(url: &str) -> String {
    let after_scheme = url.split_once("://").map_or(url, |(_, rest)| rest);
    let path = after_scheme.split(['?', '#']).next().unwrap_or("");
    let last = match path.split_once('/') {
        Some((_, p)) => p.rsplit('/').next().unwrap_or(""),
        None => "", // only a host
    };
    let b = last.as_bytes();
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
    let name = String::from_utf8_lossy(&out).replace(['\\', '/', ':', '*', '?', '"', '<', '>', '|'], "_");
    if name.trim().is_empty() {
        "download.bin".into()
    } else {
        name
    }
}

/// `path` if free, else "name (1).ext", "name (2).ext", ... — never replaces a file the user already has.
fn free_path(path: PathBuf) -> PathBuf {
    if !path.exists() {
        return path;
    }
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    (1..)
        .map(|n| path.with_file_name(format!("{stem} ({n}){ext}")))
        .find(|p| !p.exists())
        .expect("some name is free")
}

/// Decimal units, as speed tests and ISPs use them.
fn human(bytes: u64) -> String {
    let b = bytes as f64;
    if b >= 1e9 {
        format!("{:.2} GB", b / 1e9)
    } else {
        format!("{:.1} MB", b / 1e6)
    }
}

/// %LOCALAPPDATA%\SpeedPull\state.db (falls back to the temp folder).
fn state_db() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("SpeedPull").join("state.db")
}

#[tokio::main]
async fn main() -> ExitCode {
    let Cmd::Get { url, output, max_conns } = Cli::parse().cmd;
    let path = free_path(output.unwrap_or_else(|| PathBuf::from(default_name(&url))));
    let cancel = CancellationToken::new();
    let c = cancel.clone();
    tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            c.cancel();
        }
    });

    let (tx, mut rx) = mpsc::channel::<Progress>(16);
    let printer = tokio::spawn(async move {
        while let Some(p) = rx.recv().await {
            let pct = p.total.map(|t| format!("  {:.0}%", p.done as f64 * 100.0 / t.max(1) as f64)).unwrap_or_default();
            // A closed stdout (e.g. piped into `head`) must not kill the download.
            let _ = writeln!(std::io::stdout(), "{:.1} MB/s  {} conn{pct}  {}", p.bps / 1e6, p.conns, human(p.done));
        }
    });

    println!("Downloading {url}\n  to {}  (start {DEFAULT_START} conn, max {max_conns})", path.display());
    let opts = Options { url, path, max_conns, store: Some(state_db()), cancel,
        tick: Duration::from_secs(1),
        stall: Duration::from_secs(30),
        retry_base: Duration::from_millis(500),
    };
    let result = download(opts, tx).await;
    let _ = printer.await;
    match result {
        Ok(r) => {
            let speed = r.bytes as f64 / r.secs.max(0.001);
            println!(
                "Done: {} in {:.1} s ({:.1} MB/s), peak {} conn, {} rejects",
                human(r.bytes),
                r.secs,
                speed / 1e6,
                r.peak_conns,
                r.rejects
            );
            ExitCode::SUCCESS
        }
        Err(Error::Cancelled) => {
            println!("Cancelled. Run the same command again to resume.");
            ExitCode::from(130)
        }
        Err(e) => {
            eprintln!("Error: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_name_from_url() {
        assert_eq!(default_name("https://x.com/a/b/ubuntu.iso?token=1"), "ubuntu.iso");
        assert_eq!(default_name("https://x.com/"), "download.bin");
        assert_eq!(default_name("https://x.com"), "download.bin");
        assert_eq!(default_name("https://x.com/a%20b.zip"), "a b.zip");
        assert_eq!(default_name("https://x.com/a%2Fb%3F.zip"), "a_b_.zip");
    }

    #[test]
    fn human_sizes() {
        assert_eq!(human(1_000_000_000), "1.00 GB");
        assert_eq!(human(38_300_000), "38.3 MB");
    }
}

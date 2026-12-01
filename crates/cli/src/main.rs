//! speedpull get <URL> [-o <PATH>] [--max-conns <N>]

use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use clap::{Parser, Subcommand};
use speedpull_core::engine::{download, Options, Progress, DEFAULT_START};
use speedpull_core::naming::{file_name, free_path};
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
    // Never replace an existing file: an explicit -o name also gets "name (1).ext" if taken.
    let wanted = output.unwrap_or_else(|| PathBuf::from(file_name(None, &url, &url)));
    let dir =
        wanted.parent().filter(|d| !d.as_os_str().is_empty()).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    let name = wanted.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "download.bin".into());
    // Only a finished file blocks the name: an existing `.part` means "run again to resume".
    let path = if dir.join(&name).exists() { free_path(&dir, &name) } else { dir.join(&name) };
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
    let opts = Options {
        url,
        path,
        max_conns,
        store: Some(state_db()),
        cancel,
        tick: Duration::from_secs(1),
        stall: Duration::from_secs(30),
        retry_base: Duration::from_millis(500),
        sources: vec![],
        headers: vec![],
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
            println!("Saved to {}", r.path.display()); // may differ if a file took the name meanwhile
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
    fn human_sizes() {
        assert_eq!(human(1_000_000_000), "1.00 GB");
        assert_eq!(human(38_300_000), "38.3 MB");
    }
}

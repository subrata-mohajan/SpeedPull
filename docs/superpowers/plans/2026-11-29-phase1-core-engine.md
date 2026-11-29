# Phase 1 Core Engine Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A Rust download engine + CLI (`speedpull get <url>`) that downloads in parallel segments, tunes its connection count per host, survives HTTP 503/429 by backing off, and resumes after a crash — proven against a local test server.

**Architecture:** Cargo workspace. `crates/core` holds the engine as small focused modules (probe, segments, writer, store, tuner, engine). `crates/cli` is a thin binary over core. `bench/testserver` is a local HTTP server (library + binary) that serves deterministic bytes with configurable per-connection speed cap and connection limit (503 beyond it), used by integration tests and benchmarks.

**Tech Stack:** Rust stable (1.100, MSVC), tokio, tokio-util, bytes, reqwest (rustls, http2, stream), rusqlite (bundled), axum (test server only), sha2 (tests only), clap (CLI).

**Spec:** `docs/PRD.md` (v1 features 1, 2, 4, 6, 7), `docs/ARCHITECTURE.md` (adaptive tuner rules), `docs/TASKS.md` Phase 1, `bench/RESULTS.md` (503 finding).

## Global Constraints

- License GPL-3.0-only; every crate's `Cargo.toml` has `license = "GPL-3.0-only"`.
- Windows 10/11 x64 is the target; code must also compile on Linux (CI later) — no Windows-only APIs in core.
- Tuner: start 4 connections, max 32, evaluate every ~2 s, grow ×1.5 when throughput rose > 10% after the last increase, on flat throughput or 429/503/reset drop back to the last best count, remember best count per host in SQLite.
- Never fewer than 1 connection; a server that rejects extra connections must still finish the download on the connections it accepts.
- Single writer per file; file preallocated to full size when size is known.
- No dependency beyond the Tech Stack list without a written reason in the commit message.
- Package manager for any JS later: pnpm. Not used in Phase 1.

## Review Focus

1. Server ignores `Range` (answers 200 with the full body) — expect a correct single-stream download, no corruption. Test: Task 6 `no_range_server_single_stream`.
2. Server sends no `Content-Length` — expect single-stream download to EOF. Test: Task 6 `unknown_size_single_stream`.
3. Server allows only 2 connections, 503s the rest (the Vultr case) — expect the download to finish correctly at ~2 connections, never stall at 0. Test: Task 6 `connection_limited_server_finishes`.
4. Process killed mid-download, then restarted — expect resume from saved positions and a byte-exact file. Test: Task 6 `resume_after_cancel`.
5. File changed on server between runs (ETag differs) — expect resume state discarded and a clean restart, never a mixed file. Test: Task 6 `etag_change_restarts`.

---

### Task 1: Workspace + local test server

**Files:**
- Create: `Cargo.toml` (workspace: `crates/core`, `crates/cli`, `bench/testserver`)
- Create: `bench/testserver/Cargo.toml`, `bench/testserver/src/lib.rs`, `bench/testserver/src/main.rs`
- Test: `bench/testserver/tests/server.rs`

**Interfaces:**
- Produces:
  - `pub struct Config { pub size: u64, pub per_conn_bps: Option<u64>, pub max_conns: Option<usize>, pub ranges: bool, pub content_length: bool, pub etag: String }` with `Default` = 64 MiB, no cap, no limit, ranges true, content_length true, etag `"v1"`.
  - `pub fn byte_at(i: u64) -> u8` = `((i * 31 + 7) % 251) as u8` — the deterministic content.
  - `pub async fn spawn(cfg: Config) -> std::net::SocketAddr` — binds `127.0.0.1:0`, serves `GET /file` in a background task.
  - Binary: `testserver --size 1G --per-conn 5M --max-conns 2 --port 8765`.
- Behaviour: honours `Range: bytes=a-b` with 206 + `Content-Range` when `ranges`; counts open responses and returns 503 when `max_conns` reached; paces each response to `per_conn_bps`.

- [ ] **Step 1: Write failing tests** `serves_full_file` (200, len == size, bytes match `byte_at`), `serves_range` (`bytes=10-19` → 206, 10 bytes, `Content-Range: bytes 10-19/<size>`), `rejects_over_limit` (max_conns 1: hold one open response, second request → 503), `per_conn_cap` (1 MiB at 2 MiB/s takes ≥ 0.4 s).
- [ ] **Step 2:** `cargo test -p testserver` → FAIL (not defined).
- [ ] **Step 3:** Implement with axum + a `Body::from_stream` that yields 64 KiB chunks and sleeps to meet the cap; an `Arc<AtomicUsize>` guard decremented on body drop.
- [ ] **Step 4:** `cargo test -p testserver` → PASS.
- [ ] **Step 5:** Commit `feat: add workspace and local test server`.

### Task 2: Probe

**Files:** Create `crates/core/Cargo.toml`, `crates/core/src/lib.rs`, `crates/core/src/probe.rs`; Test `crates/core/tests/probe.rs`

**Interfaces:**
- Consumes: `testserver::spawn`, `testserver::Config`.
- Produces: `pub struct ProbeInfo { pub final_url: String, pub size: Option<u64>, pub ranges: bool, pub etag: Option<String> }`; `pub async fn probe(client: &reqwest::Client, url: &str) -> Result<ProbeInfo, Error>`; `pub enum Error { Http(u16), Net(String), Io(String), Cancelled }` in `crates/core/src/error.rs`.
- Method: `GET` with `Range: bytes=0-0`; 206 → `ranges = true`, size from `Content-Range` total; 200 → `ranges = false`, size from `Content-Length` if present. Drop the body after headers.

- [ ] **Step 1: Failing tests** `probe_range_server` (size 64 MiB, ranges true, etag `"v1"`), `probe_no_range_server` (ranges false, size Some), `probe_no_length` (ranges false, size None).
- [ ] **Step 2:** run → FAIL. **Step 3:** implement. **Step 4:** run → PASS.
- [ ] **Step 5:** Commit `feat(core): probe range support, size and etag`.

### Task 3: Segment table with work stealing

**Files:** Create `crates/core/src/segments.rs`; tests inline `#[cfg(test)]`

**Interfaces:**
- Produces: `pub struct Segment { pub start: u64, pub end: u64, pub pos: u64 }` (half-open `[start,end)`, `pos` = next byte to fetch); `pub struct Segments` with `pub fn new(size: u64, parts: usize) -> Self`, `pub fn take_idle(&mut self) -> Option<usize>` (a segment with remaining bytes not owned by a worker), `pub fn split_largest(&mut self, min: u64) -> Option<usize>` (halves the remaining range of the segment with most bytes left, returns the new segment's index, `None` if remaining < 2×min), `pub fn advance(&mut self, idx: usize, n: u64)`, `pub fn release(&mut self, idx: usize)`, `pub fn done(&self) -> bool`, `pub fn all(&self) -> &[Segment]`, `pub fn from_saved(v: Vec<Segment>) -> Self`.
- `min` split size constant: `MIN_SPLIT = 1 MiB`.

- [ ] **Step 1: Failing tests** `new_covers_whole_file_without_gaps`, `split_largest_halves_remaining` (100 MiB, 1 part, pos 20 MiB → split at 60 MiB), `no_split_below_min`, `done_when_all_pos_eq_end`.
- [ ] **Steps 2–4:** FAIL → implement → PASS. **Step 5:** Commit `feat(core): segment table with work stealing`.

### Task 4: Single writer

**Files:** Create `crates/core/src/writer.rs`; Test inline

**Interfaces:**
- Produces: `pub fn spawn_writer(path: &Path, size: Option<u64>) -> Result<(mpsc::Sender<Chunk>, JoinHandle<Result<(), Error>>), Error>`; `pub struct Chunk { pub offset: u64, pub data: bytes::Bytes }`. Opens without truncating (resume), `set_len(size)` when known, writes each chunk with seek + `write_all`, `sync_all` on channel close.

- [ ] **Step 1: Failing test** `out_of_order_chunks_land_at_offsets` (write offsets 8, 0, 4 of 4-byte chunks → file equals ordered bytes, len 12).
- [ ] **Steps 2–4**, **Step 5:** Commit `feat(core): single file writer`.

### Task 5: Resume store + host memory

**Files:** Create `crates/core/src/store.rs`; Test inline (temp dir)

**Interfaces:**
- Produces: `pub struct Store`; `Store::open(path: &Path) -> Result<Store, Error>`; `save(&self, key: &Job, segs: &[Segment]) -> Result<(), Error>`; `load(&self, url: &str, path: &Path) -> Result<Option<(Job, Vec<Segment>)>, Error>`; `clear(&self, url: &str, path: &Path)`; `best_conns(&self, host: &str) -> Option<usize>`; `set_best_conns(&self, host: &str, n: usize)`. `pub struct Job { pub url: String, pub path: PathBuf, pub size: u64, pub etag: Option<String> }`.
- Tables: `jobs(url, path, size, etag, PRIMARY KEY(url, path))`, `segments(url, path, idx, start, end, pos)`, `hosts(host PRIMARY KEY, best_conns)`. Default DB path: `%LOCALAPPDATA%\SpeedPull\state.db` (core takes the path as argument; CLI picks it).

- [ ] **Step 1: Failing tests** `save_then_load_roundtrip`, `clear_removes_job`, `host_memory_roundtrip`.
- [ ] **Steps 2–4**, **Step 5:** Commit `feat(core): sqlite resume store and host memory`.

### Task 6: Adaptive tuner + engine

**Files:** Create `crates/core/src/tuner.rs`, `crates/core/src/engine.rs`; Test inline for tuner, `crates/core/tests/engine.rs`

**Interfaces:**
- Consumes: Tasks 2–5.
- Produces (tuner, pure, no IO): `pub struct Tuner`; `Tuner::new(start: usize, max: usize) -> Self` (defaults 4, 32); `fn target(&self) -> usize`; `fn on_tick(&mut self, bytes_per_sec: f64) -> usize`; `fn on_reject(&mut self) -> usize`; `fn best(&self) -> usize`. Rules exactly as Global Constraints; `on_reject` sets target to `max(1, best_so_far)` where best_so_far defaults to `max(1, current/2)` if no measurement yet, and stops further growth for this download.
- Produces (engine): `pub struct Options { pub url: String, pub path: PathBuf, pub max_conns: usize, pub store: Option<PathBuf>, pub cancel: tokio_util::sync::CancellationToken }`; `pub async fn download(opts: Options, progress: mpsc::Sender<Progress>) -> Result<Report, Error>`; `pub struct Progress { pub done: u64, pub total: Option<u64>, pub conns: usize, pub bps: f64 }`; `pub struct Report { pub bytes: u64, pub secs: f64, pub peak_conns: usize, pub rejects: u32 }`.
- Flow: probe → if `!ranges || size.is_none()` single stream → else load resume state (discard if etag/size differ) → spawn up to `tuner.target()` workers, each takes or splits a segment and streams `Range: bytes=pos-(end-1)` → chunks to writer, `advance`, save state every 1 s → worker getting 429/503 returns its segment and calls `on_reject` → every 2 s `on_tick` → on finish `set_best_conns`, `clear` resume state. Cancel saves state and returns `Error::Cancelled`.

- [ ] **Step 1: Failing tuner tests** `grows_when_throughput_rises` (4→6→9), `holds_when_flat`, `reject_drops_to_best_and_stops_growth`, `never_below_one`, `caps_at_max`.
- [ ] **Step 2: Failing engine tests** (all verify every byte against `testserver::byte_at`): `downloads_full_file_multi_conn` (64 MiB, per-conn 8 MiB/s → peak_conns > 4), `no_range_server_single_stream`, `unknown_size_single_stream`, `connection_limited_server_finishes` (max_conns 2 → completes, rejects ≥ 1, peak ≤ 3), `resume_after_cancel` (cancel at ~30%, rerun → completes, file correct, second run fetches < 80% of size), `etag_change_restarts` (cancel, restart server with etag `"v2"`, rerun → file correct).
- [ ] **Step 3:** `cargo test -p speedpull-core` → FAIL. **Step 4:** implement tuner, then engine. **Step 5:** PASS.
- [ ] **Step 6:** Commit `feat(core): adaptive tuner and download engine`.

### Task 7: CLI + benchmark hook

**Files:** Create `crates/cli/Cargo.toml`, `crates/cli/src/main.rs`; Modify `bench/run_bench.py` (add `speedpull` tool), `bench/RESULTS.md`

**Interfaces:**
- Consumes: `speedpull_core::download`, `Options`, `Progress`.
- Produces: binary `speedpull`: `speedpull get <URL> [-o <PATH>] [--max-conns <N>]`; prints one progress line per second `12.3 MB/s  8 conn  45%`, final `Done: 1.00 GB in 26.1 s (38.3 MB/s), peak 12 conn, 2 rejects`; Ctrl+C cancels and saves resume state; exit code 0 success, 1 error, 130 cancelled.
- `run_bench.py`: tool `speedpull` runs `target/release/speedpull get <url> -o <tmp>` for the test duration and reads bytes from its final/last progress line.

- [ ] **Step 1:** `cargo build --release -p speedpull` → binary exists.
- [ ] **Step 2:** Local check: run `testserver --size 1G --per-conn 5M` and `testserver --size 1G --per-conn 5M --max-conns 2`; run speedpull and aria2c (`-x16`) against both; record in `bench/RESULTS.md` "Run 2 (local lab)". Pass = speedpull ≥ aria2 on the first, speedpull completes on the second while aria2 does not.
- [ ] **Step 3:** One real-server run on ThinkBroadband (20 s) next to NDM's 37.5 MB/s; record.
- [ ] **Step 4:** Commit `feat(cli): speedpull get command and benchmark hook`; tick Phase 1 items in `docs/TASKS.md`.

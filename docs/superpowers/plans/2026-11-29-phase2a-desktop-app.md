# Phase 2a Desktop App + Multi-Network Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A Tauri 2 desktop app in the "Nothing × Glass" look that queues and runs SpeedPull downloads, spreads connections over several networks, and explains the bottleneck in one line.

**Architecture:** Engine features (networks, multi-network download, Doctor, file naming) go into `crates/core`. Queue, history, settings and restart recovery go into a new UI-free crate `crates/manager` so they are testable without a window. `app/` is a Tauri 2 shell: Rust commands/events over `manager`, React + TypeScript UI.

**Tech Stack:** Rust 1.100 (MSVC), tokio, reqwest, rusqlite, `netdev` (interfaces + gateways), `windows` crate (`Networking_Connectivity` for metered + adapter GUID), Tauri 2 (+ `tray-icon` feature, `tauri-plugin-opener`), React 18 + TypeScript + Vite via **pnpm**, Vitest, lucide-react.

**Spec:** `docs/superpowers/specs/2026-11-29-phase2a-desktop-app-design.md`

## Global Constraints

- License GPL-3.0-only on every new crate/package (`license = "GPL-3.0-only"`, `"license": "GPL-3.0-only"`).
- Package manager pnpm only (`pnpm install`, `pnpm dlx`); never npm/npx unless pnpm fails (say so).
- Fonts bundled from `app/src/assets/fonts/` (Doto, IBM Plex Mono, Archivo, Hind Siliguri, all OFL) — no CDN at runtime.
- Colours: background `#0a0a0a`, text `#f2f2f2`, accent `#d71921`; every text/background pair ≥ 4.5:1 (≥ 3:1 for ≥ 24 px).
- Exactly one liquid glass panel per screen (the hero); small glass pills allowed for buttons. No glow borders, no neon, no bento.
- Every number shown is real engine data; no placeholders in the shipped UI.
- Progress events at 1 Hz, coalesced for all downloads; UI never polls.
- Defaults: max connections 32, parallel downloads 3, close → tray on, start with Windows off, metered networks off.
- Never overwrite an existing file: name rule = Content-Disposition → final URL → typed URL, Windows-safe, then `name (n).ext`.
- Existing 50 Phase 1 tests stay green.

## Review Focus

1. Network disappears mid-download (Wi-Fi off, cable pulled) — download continues on the remaining network. Test: Task 2 `source_failing_midway_is_dropped`.
2. Only one network (most users) — behaves exactly like Phase 1, no regression. Test: Task 2 `single_default_source_unchanged`.
3. App closed while 3 downloads run, reopened — running ones resume, paused stay paused, history intact. Test: Task 4 `restart_resumes_running_keeps_paused`.
4. Same URL added twice / same name in folder — second gets `name (1).ext`, nothing overwritten. Test: Task 3 `same_name_twice_gets_suffix`.
5. Unicode / Bangla file names in Content-Disposition (`filename*=UTF-8''...`) — saved with the real name. Test: Task 3 `content_disposition_utf8_name`.

---

### Task 1: Network discovery (`netif`)

**Files:** Create `crates/core/src/netif.rs`; Test inline.

**Interfaces — Produces:**
- `pub enum NetKind { Ethernet, WiFi, Cellular, Other }`
- `pub struct Network { pub id: String, pub name: String, pub kind: NetKind, pub local_ip: std::net::IpAddr, pub metered: bool }` — `id` = adapter GUID + "/" + gateway MAC (lowercase hex, `:`-separated).
- `pub fn list_networks() -> Vec<Network>` — up, has gateway, non-loopback, IPv4 preferred (IPv6 only if no IPv4). Uses `netdev`; `metered` via WinRT `NetworkInformation::GetConnectionProfiles` → `GetConnectionCost().NetworkCostType() != Unrestricted`, matched by adapter GUID; non-Windows: `false`.
- `fn kind_from(if_type: netdev::interface::InterfaceType) -> NetKind` (private, tested).

- [ ] **Step 1: Failing tests** `kind_mapping` (Ethernet→Ethernet, Wireless80211→WiFi, Wwanpp/Wwanpp2→Cellular, Tunnel→Other), `lists_at_least_one_real_network` (this PC: ≥ 1 entry, none loopback, every `id` contains `/`).
- [ ] **Step 2:** `cargo test -p speedpull-core --lib netif` → FAIL. **Step 3:** implement. **Step 4:** PASS.
- [ ] **Step 5:** Commit `feat(core): list usable networks with metered flag`.

### Task 2: Multi-network engine

**Files:** Modify `crates/core/src/engine.rs`, `bench/testserver/src/lib.rs`; Test `crates/core/tests/multinet.rs`.

**Interfaces:**
- Consumes: `Network` (Task 1) only via ids/ips.
- Produces: `pub struct Source { pub id: String, pub local_ip: Option<std::net::IpAddr> }` (`local_ip: None` = default route); `Options.sources: Vec<Source>` (empty ⇒ one default source); `Progress.per_network: Vec<NetProgress>`; `pub struct NetProgress { pub id: String, pub conns: usize, pub bps: f64 }`; `Report.per_network: Vec<NetProgress>` (bytes/sec averages).
- testserver: `pub async fn spawn_recording(cfg: Config) -> (SocketAddr, Arc<Mutex<HashSet<IpAddr>>>)` — records peer IPs (axum `ConnectInfo`).
- Assignment: each new connection goes to the source with the lowest `conns / max(bps_share, 0.05)`; start = round-robin. A source whose last 3 connections failed before `Started` is dropped for this download; if all are dropped → existing failure path.

- [ ] **Step 1: Failing tests** `uses_every_source` (sources 127.0.0.1 and 127.0.0.2, 32 MiB, per-conn 2 MiB/s → both IPs in recorded set, file byte-exact, `per_network.len() == 2`), `source_failing_midway_is_dropped` (sources 127.0.0.1 and 192.0.2.1 (TEST-NET, bind fails) → completes, byte-exact), `single_default_source_unchanged` (`sources: vec![]` → same result as Phase 1 test `downloads_full_file_multi_conn`).
- [ ] **Steps 2–4:** FAIL → implement (one `reqwest::Client` per source via `ClientBuilder::local_address`) → PASS, plus full `cargo test --workspace`.
- [ ] **Step 5:** Commit `feat(core): spread connections over several networks`.

### Task 3: File naming in core (+ CLI uses it)

**Files:** Create `crates/core/src/naming.rs`; Modify `crates/core/src/probe.rs` (add `content_disposition: Option<String>` to `ProbeInfo`), `crates/cli/src/main.rs` (drop its own `default_name`/`free_path`, use core).

**Interfaces — Produces:** `pub fn file_name(content_disposition: Option<&str>, final_url: &str, url: &str) -> String`; `pub fn free_path(dir: &Path, name: &str) -> PathBuf`; `pub fn windows_safe(name: &str) -> String` (strip `< > : " / \ | ? *` and chars < 0x20, trim trailing dots/spaces, prefix `_` to reserved stems CON PRN AUX NUL COM1–9 LPT1–9, empty → `download.bin`).

- [ ] **Step 1: Failing tests** `content_disposition_plain` (`attachment; filename="a b.zip"` → `a b.zip`), `content_disposition_utf8_name` (`attachment; filename*=UTF-8''%E0%A6%AC%E0%A6%87.pdf` → `বই.pdf`), `falls_back_to_final_url` (`None`, `https://x/dl/file.iso?x=1`, `https://x/get?id=5` → `file.iso`), `reserved_names` (`con.txt` → `_con.txt`, `nul` → `_nul`), `trailing_escape_decoded` (`https://x/a%20` → `a`), `same_name_twice_gets_suffix` (temp dir with `a.zip` → `a (1).zip`).
- [ ] **Steps 2–4**, CLI tests still green. **Step 5:** Commit `feat(core): shared Windows-safe file naming`.

### Task 4: Doctor v1

**Files:** Create `crates/core/src/doctor.rs`; Modify `crates/core/src/store.rs` (table `net_max(network TEXT, host TEXT, bps REAL, PRIMARY KEY(network, host))`, `record_net_max(network, host, bps)`, `net_max(network) -> Vec<(String /*host*/, f64)>`), engine emits `Progress.doctor: Verdict` (engine measures `writer_queue_full_secs` from `wtx.capacity() == 0` time; `growth_stopped` = tuner settled or rejected).

**Interfaces — Produces:** `pub enum Verdict { ServerLimitsConnections, DiskBound, LineFull { percent: u8 }, ServerSpeedLimit, FullSpeed }`; `pub struct DoctorInput { pub rejected: bool, pub writer_queue_full_secs: f64, pub tuner_settled_flat: bool, pub growth_stopped: bool, pub networks: Vec<(f64 /*current bps*/, Option<f64> /*known max, only if ≥ 2 hosts*/)> }`; `pub fn diagnose(i: &DoctorInput) -> Verdict` with the spec §8 rule order (line full = any network `current > 0.9 × max` and `growth_stopped`; disk = `writer_queue_full_secs > 3.0`).

- [ ] **Step 1: Failing tests** one per rule in priority order (`rejected_wins`, `disk_bound`, `line_full_needs_two_hosts` (max None → not LineFull), `line_full_percent` (90 of 100 → `LineFull{percent:90}`), `server_speed_limit`, `full_speed_default`), store `net_max_roundtrip`.
- [ ] **Steps 2–4**, **Step 5:** Commit `feat(core): Speed Doctor v1`.

### Task 5: Manager crate (queue, history, settings, recovery)

**Files:** Create `crates/manager/{Cargo.toml,src/lib.rs,src/settings.rs,src/history.rs,src/queue.rs}`; Test `crates/manager/tests/manager.rs`.

**Interfaces — Produces:**
- `pub struct Settings { folder: PathBuf, max_conns: usize /*32*/, parallel: usize /*3*/, networks_off: Vec<String>, language: String /*"en"|"bn"*/, autostart: bool /*false*/, close_to_tray: bool /*true*/ }`, `Settings::load(path) / save(path)` (JSON; missing file ⇒ defaults; folder default = user Downloads dir).
- `pub enum Status { Waiting, Running, Paused, Done, Failed(String) }`; `pub struct Item { id: i64, url, path: PathBuf, size: Option<u64>, status: Status, added_at: i64, finished_at: Option<i64> }` stored in table `downloads` in the same `state.db`.
- `pub struct Manager` with `pub async fn open(state_db: &Path, settings: Settings, events: mpsc::Sender<Snapshot>) -> Result<Manager>`, `add(url) -> Result<i64>`, `pause(id)`, `resume(id)`, `cancel(id)` (stop + delete `.part` + status Failed("cancelled")), `remove(id)` (list only, file kept), `list() -> Vec<Item>`, `set_settings(Settings)`.
- `pub struct Snapshot { items: Vec<ItemProgress>, total_bps: f64 }`, `ItemProgress { id, done, total, bps, conns, per_network, doctor }` — sent at 1 Hz.
- Sources: `list_networks()` minus `networks_off` minus metered (unless explicitly on) → `Vec<Source>`.
- On `open`: items with status Running → re-queued and started; Paused stay Paused.

- [ ] **Step 1: Failing tests** `parallel_limit_respected` (parallel 2, add 3 slow downloads → 2 Running, 1 Waiting; finishing one starts the third), `pause_then_resume_finishes_byte_exact`, `cancel_removes_part`, `remove_keeps_file`, `restart_resumes_running_keeps_paused` (drop Manager mid-run with one Running + one Paused, reopen → first finishes, second Paused), `settings_roundtrip_and_defaults`.
- [ ] **Steps 2–4**, **Step 5:** Commit `feat(manager): download queue, history, settings, restart recovery`.

### Task 6: Tauri app shell + UI

**Files:** Create `app/` with `pnpm create tauri-app` (React + TS, pnpm), then `app/src-tauri/src/{main.rs,commands.rs,tray.rs}`, `app/src/{main.tsx,App.tsx,styles/*.css,components/{Hero,DotStrip,NetworkRows,Queue,AddUrl,Settings}.tsx,lib/{format.ts,i18n.ts,state.ts},i18n/{en,bn}.json,assets/fonts/*}`; Test `app/src/lib/*.test.ts`.

**Interfaces:**
- Consumes: `manager::*`.
- Produces Tauri commands (snake_case, JSON camelCase via serde): `add_download(url)`, `pause(id)`, `resume(id)`, `cancel(id)`, `remove(id)`, `open_file(id)`, `open_folder(id)`, `list()`, `get_settings()`, `set_settings(settings)`, `list_networks()`; event `progress` = `Snapshot`.
- `format.ts`: `speed(bps) -> "61.4"` + unit `"MB/s"` (decimal MB), `eta(secs) -> "01:12"`, `size(bytes) -> "5.80 GB"`, `bnDigits(s)` (0-9 → ০-৯).
- Tray: tooltip `SpeedPull — 61.4 MB/s`; menu Show / Pause all / Quit; close button hides when `close_to_tray`.
- Start with Windows: `tauri-plugin-autostart`, toggled from `Settings.autostart`.

- [ ] **Step 1: Failing Vitest tests** `format.test.ts`: `speed(61_400_000) === "61.4"`, `eta(72) === "01:12"`, `size(5_800_000_000) === "5.80 GB"`, `bnDigits("61.4") === "৬১.৪"`; `state.test.ts`: hero = most recently started Running item; clicking a queue item sets hero; snapshot merge keeps order.
- [ ] **Step 2:** `pnpm --dir app test` → FAIL. **Step 3:** implement libs, then components per spec §6 layout and the picked mockup (card F), fonts bundled, `prefers-reduced-motion` stops the light.
- [ ] **Step 4:** `pnpm --dir app test` PASS; `pnpm --dir app tauri build --debug` builds; `cargo test --workspace` green.
- [ ] **Step 5:** Run the app (`pnpm --dir app tauri dev`), add a local test-server URL and a real URL, screenshot at 900×600 and 1440×900, check contrast of every text style, check idle CPU < 3%. Fix what fails.
- [ ] **Step 6:** Commit `feat(app): Tauri desktop app in Nothing x Glass style`.

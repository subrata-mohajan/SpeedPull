# Phase 2b Browser Extension Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Big browser downloads (and right-clicked links) go to SpeedPull with the browser's cookies, through native messaging and a named pipe, never losing a download.

**Architecture:** Engine gains request headers; manager gains `add_with` (verify link first, dedupe, cookies in memory); new `crates/host` (native-messaging host exe) forwards to a named-pipe server in the app; the app registers the host per user; `extension/` is one MV3 codebase built into Chromium and Firefox folders.

**Tech Stack:** Rust (tokio named pipes `tokio::net::windows::named_pipe`, `winreg`, `windows-sys` for process flags), `tauri-plugin-single-instance`, plain JS ES modules for the extension, Vitest, pnpm.

**Spec:** `docs/superpowers/specs/2026-11-30-phase2b-browser-extension-design.md` (incl. §11 decisions)

## Global Constraints

- Native host name `io.github.subratamohajan.speedpull`; Firefox extension id `speedpull@subratamohajan.github.io`.
- Pipe name `\\.\pipe\speedpull-<user SID>`; pipe ACL = current user only (tokio default for `ServerOptions` is the user's default DACL — keep `reject_remote_clients(true)`).
- Messages: `ping` → `{"ok":true,"version":…}` or `{"ok":false,"error":"not running"}` (ping never starts the app); `add` → `{"ok":true,"id":…}` / `{"ok":false,"error":…}`; max 1 MB.
- Timing: extension waits 20 s; host waits ≤ 10 s for a cold app; `add_with` probe limit 8 s; dedupe window 30 s.
- Default capture: on, threshold 5 MB, http/https only, not in private windows, not `blob:`/`data:`, not POST.
- Cookies only in memory; the `Cookie` header never follows a cross-host redirect.
- Never cancel the browser download before an `ok` reply.
- pnpm only. GPL-3.0-only on every new crate/package.

## Review Focus

1. App closed when a big download starts → host starts the app, `ok` within 20 s, browser copy erased once; no duplicate. Test: Task 3 `add_starts_app_when_pipe_missing` (fake launcher) + Task 2 `same_link_twice_within_30s_added_once`.
2. Expired/one-time link with cookies → SpeedPull's verify fails → browser download resumes. Test: Task 2 `add_with_refuses_unreachable_link`.
3. Login-only file → works with cookies, 403 without. Test: Task 1 `cookie_required_download_works`.
4. Redirect to another host → cookie not sent there. Test: Task 1 `cookie_dropped_on_cross_host_redirect`.
5. Huge or malformed native message → host answers an error, never crashes the browser port. Test: Task 3 `rejects_oversized_message`, `rejects_bad_json`.

---

### Task 1: Request headers in the engine

**Files:** Modify `crates/core/src/engine.rs` (Options, `make_client` callers, every request), `crates/core/src/probe.rs` (`probe` takes headers), `bench/testserver/src/lib.rs`; Test `crates/core/tests/headers.rs`.

**Interfaces — Produces:** `Options.headers: Vec<(String, String)>`; `probe(client, url, headers: &[(String, String)])`; testserver `Config.require_cookie: Option<String>` (403 unless the request's `Cookie` contains it), `Config.redirect_to: Option<String>` (302 to that URL), and `spawn_recording` already records peers — add `cookies_seen: Arc<Mutex<Vec<Option<String>>>>` via `spawn_full` returned struct `Spawned { addr, cfg, peers, cookies }` with helper fns kept for old callers.

- [ ] **Step 1: Failing tests** `cookie_required_download_works` (server requires `session=abc`; with header `Cookie: session=abc` → byte-exact; without → `Err(Http(403))`), `cookie_dropped_on_cross_host_redirect` (server A on 127.0.0.1 redirects to server B on `localhost` (different host string); B records cookies: none received; download completes from B), `referer_and_user_agent_sent` (server records `Referer`/`User-Agent` values).
- [ ] **Steps 2–4:** FAIL → implement (headers applied per request; reqwest already strips `Cookie` on cross-host redirect — test proves it; if not, custom redirect policy) → PASS + workspace green.
- [ ] **Step 5:** Commit `feat(core): request headers for browser cookies and referrer`.

### Task 2: `Manager::add_with`

**Files:** Modify `crates/manager/src/lib.rs`, `crates/core/src/probe.rs` (`suggest_name` takes headers + hint, returns `Result<(String, ProbeInfo), Error>` → renamed `check_link`); Test `crates/manager/tests/manager.rs`.

**Interfaces — Produces:** `pub struct AddRequest { pub url: String, pub headers: Vec<(String, String)>, pub name_hint: Option<String> }`; `Manager::add_with(&self, req: AddRequest) -> Result<i64, Error>` — probes with headers (8 s), error if not 2xx/206; name = Content-Disposition → `name_hint` → final URL → URL; same (url, referrer) within 30 s returns the first id; headers kept in `Inner.headers: Mutex<HashMap<i64, Vec<(String,String)>>>` and passed to `Options.headers`; a download that fails with 401/403 and has no stored headers gets `Failed("Login needed — download again from the browser")`. `add(url)` = `add_with` with empty headers (keeps old tests).

- [ ] **Step 1: Failing tests** `add_with_uses_cookies` (server requires cookie → Done), `add_with_refuses_unreachable_link` (404 → `Err(Http(404))`, list unchanged), `same_link_twice_within_30s_added_once`, `name_hint_used_when_no_content_disposition`, `restart_without_cookies_says_login_needed` (pause, shutdown, reopen → Failed with that text).
- [ ] **Steps 2–4**, **Step 5:** Commit `feat(manager): add_with verifies links and carries browser headers`.

### Task 3: Native messaging host

**Files:** Create `crates/host/{Cargo.toml, src/lib.rs, src/main.rs}`; Test inline + `crates/host/tests/forward.rs`.

**Interfaces — Produces (lib):** `pub fn read_message(r: &mut impl Read) -> Result<serde_json::Value, HostError>` (4-byte little-endian length, ≤ 1 MB); `pub fn write_message(w: &mut impl Write, v: &Value) -> io::Result<()>`; `pub fn pipe_name() -> String` (`\\.\pipe\speedpull-<SID>`); `pub async fn forward(msg: &Value, pipe: &str, launcher: &dyn Fn() -> io::Result<()>) -> Value` — ping: no pipe → `{"ok":false,"error":"not running"}`; add: no pipe → launcher, retry every 250 ms ≤ 10 s. Launcher in main: start `SpeedPull.exe --background` next to the host exe with `CREATE_BREAKAWAY_FROM_JOB | DETACHED_PROCESS`.

- [ ] **Step 1: Failing tests** `roundtrip_framing`, `rejects_oversized_message`, `rejects_bad_json`, `ping_without_app_does_not_launch` (launcher counter stays 0), `add_starts_app_when_pipe_missing` (fake launcher creates a test pipe server after 300 ms → reply `ok`), `forwards_reply_from_app`.
- [ ] **Steps 2–4**, **Step 5:** Commit `feat(host): native messaging host forwarding to the app pipe`.

### Task 4: App side — pipe server, registration, single instance, background start

**Files:** Create `app/src-tauri/src/{pipe.rs, register.rs}`; Modify `app/src-tauri/src/lib.rs`, `app/src-tauri/Cargo.toml` (`tauri-plugin-single-instance`, `winreg`, host exe bundled as sidecar resource later — for dev, `target/debug/speedpull-host.exe`); Test inline in `pipe.rs`, `register.rs`.

**Interfaces:** `pipe::serve(name: String, handler: Arc<dyn Fn(Value) -> BoxFuture<Value> + Send + Sync>)`; `register::host_manifests(host_exe: &Path, chromium_ids: &[&str], firefox_id: &str) -> (String /*chromium json*/, String /*firefox json*/)`; `register::register_all(dir: &Path, host_exe: &Path) -> io::Result<()>` writes both JSON files and the 4 HKCU keys (spec §11.6). `--background` → main window starts hidden. Single instance: second launch focuses/keeps the first.

- [ ] **Step 1: Failing tests** `pipe_roundtrip` (serve with echo handler, client writes framed JSON, gets reply), `manifests_list_ids_and_path` (chromium has `allowed_origins: ["chrome-extension://<id>/"]`, firefox has `allowed_extensions: ["speedpull@subratamohajan.github.io"]`, both `"path"` = host exe, `"type":"stdio"`).
- [ ] **Steps 2–4:** + wire into `run()`: register on start, serve pipe with handler → `ping` / `add` (`AddRequest` from message: url, headers from referrer/cookies/userAgent, name_hint from filename). `cargo build -p speedpull-app -p speedpull-host`.
- [ ] **Step 5:** Commit `feat(app): pipe server, native host registration, single instance`.

### Task 5: Extension

**Files:** Create `extension/{package.json, src/manifest.base.json, src/background.js, src/capture.js, src/popup.html, src/popup.js, src/popup.css, scripts/build.mjs, test/capture.test.js, test/build.test.js, keys/README.md}`; `.gitignore` `extension/dist/`, `extension/keys/*.pem`.

**Interfaces — Produces:** `capture.js`: `shouldCapture(item, settings, isPrivate) -> boolean`, `isExcluded(url, list) -> boolean` (host and subdomains), `buildAddMessage({url, referrer, cookies, userAgent, filename}) -> object`; `build.mjs` → `dist/chromium/manifest.json` (`background.service_worker`, `key`) and `dist/firefox/manifest.json` (`background.scripts`, `browser_specific_settings.gecko.id`). Permissions: `downloads`, `cookies`, `contextMenus`, `nativeMessaging`, `storage`; host_permissions `<all_urls>`.
- Background: `downloads.onCreated` → rules → `pause` → cookies (tab's store; Firefox `partitionKey: {}`) → `runtime.sendNativeMessage(host, add)` with 20 s timeout → ok: `cancel` + `erase`; else `resume` + badge "!". Context menu "Download with SpeedPull" on link/image/video/audio. Popup: on/off, connection line (ping), threshold, exclude list (stored in `storage.local`).
- Fixed Chromium id: generate an RSA key once (`keys/speedpull.pem`, git-ignored, kept in `.env.secrets.local`-style private place); put the public key in the base manifest; record the resulting id in `register.rs`.

- [ ] **Step 1: Failing Vitest tests** `captures_big_http_download`, `skips_small`, `unknown_size_non_html_captured`, `unknown_size_html_skipped`, `skips_private`, `skips_blob_and_data`, `skips_excluded_site_and_subdomain`, `builds_add_message_with_cookie_header` (`cookies:[{name:"a",value:"1"},{name:"b",value:"2"}]` → `"a=1; b=2"`), `chromium_manifest_has_service_worker_and_key`, `firefox_manifest_has_gecko_id_and_scripts`.
- [ ] **Steps 2–4:** FAIL → implement → PASS; `pnpm --dir extension build` produces both folders.
- [ ] **Step 5:** Commit `feat(extension): MV3 extension for Chromium and Firefox`.

### Task 6: End-to-end check

- [ ] Run the app (`pnpm tauri dev`), confirm the 4 registry keys and manifests exist.
- [ ] Write `extension/INSTALL.md` (owner steps: Chrome → `chrome://extensions` → Developer mode → Load unpacked `extension/dist/chromium`; Firefox → `about:debugging` → Load Temporary Add-on → `extension/dist/firefox/manifest.json`).
- [ ] Owner loads it; then I test via the local test server page and one real file: capture, app closed → app starts, fallback with host renamed, right-click, exclude list; screenshot the popup.
- [ ] Commit `docs(extension): install steps`.

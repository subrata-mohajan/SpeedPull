# Phase 2b — Browser extension (Chrome, Edge, Brave, Firefox)

Status: draft for owner approval, 2026-11-30.
Parent: `docs/PRD.md` (v1 feature 3, browser capture), Phase 2a app (`app/`, `crates/manager`).

## 1. Intent

Downloads started in the browser go to SpeedPull automatically, like NDM/IDM do today on the owner's PC,
for users worldwide. Login-protected downloads must work, so the browser's cookies and referrer travel with
the link.

## 2. Goals

- One extension codebase for Chromium browsers (Chrome, Edge, Brave) and Firefox, Manifest V3.
- **Capture mode C (owner's pick):** automatic capture of big downloads + right-click "Download with SpeedPull".
- Automatic capture rules: http/https only; size ≥ threshold (default 5 MB) or size unknown and not an HTML page;
  site not in the user's exclude list; capture switched on (toolbar toggle).
- Right-click menu on links, images, video and audio: "Download with SpeedPull" (always, ignores size/exclude).
- Toolbar popup: on/off switch, "app connected" / "app not running" line, size threshold, exclude-site list.
- What is sent: URL, page URL (Referer), cookies for that URL, the browser's User-Agent, the browser's
  suggested file name.
- If SpeedPull can't be reached, the browser's own download continues — nothing is ever lost.

## 3. Non-goals

- Store publishing (Chrome Web Store $5, Edge Add-ons, Firefox AMO) — later, at launch.
- Video-page grabbing (YouTube etc.), torrents, POST-form downloads, `blob:`/`data:` URLs (left to the browser).
- Safari, mobile browsers.

## 4. Anti-goals

- Any website or local program being able to push downloads into SpeedPull (an open local port like NDM's).
- Cookies written to disk in plain text.
- A capture that cancels the browser download before SpeedPull has confirmed it took it.

## 5. Approaches considered

| Area | Options | Picked | Why |
| --- | --- | --- | --- |
| Capture | A auto only, B right-click only, C both | **C** (owner) | Closest to how the owner uses NDM today |
| Link to the app | Local HTTP/WebSocket port (NDM-style) vs browser **native messaging** | **Native messaging** (Claude's call) | Only our extension can talk to the app; store-approved; no open port |

## 6. Architecture

```
Extension (MV3) --native messaging (stdin/stdout JSON)--> speedpull-host.exe --named pipe--> SpeedPull app
```

- **`crates/host`** → `speedpull-host.exe`, started by the browser per message. Reads one length-prefixed JSON
  message, forwards it over the named pipe `\\.\pipe\speedpull-<windows user SID>`, writes the app's reply back.
  If the pipe isn't there, starts `SpeedPull.exe --background` (path next to the host exe) and retries for 10 s.
- **App** (`app/src-tauri`): named-pipe server (current user only) accepting `Add` and `Ping` messages; `Add`
  calls `Manager::add_with(...)`. On every start the app (re)registers the host for the current user (HKCU, no
  admin): host manifest JSON in `%LOCALAPPDATA%\SpeedPull\host\` + registry keys for Chrome, Edge, Brave and Firefox.
- Messages (JSON): `{"type":"ping"}` → `{"ok":true,"version":"0.1.0"}`;
  `{"type":"add","url":…,"referrer":…,"cookies":…,"userAgent":…,"filename":…}` → `{"ok":true,"id":42}` or
  `{"ok":false,"error":"…"}`. Max message 1 MB (Chrome's host→extension limit).
- Extension id: Chromium manifest carries a fixed public `key` so the id is the same unpacked and in testing;
  Firefox id `speedpull@subratamohajan.github.io`. Host manifest `allowed_origins` / `allowed_extensions` list them.

## 7. Engine and manager changes

- `Options.headers: Vec<(String, String)>` sent on every request (probe and ranges): `Cookie`, `Referer`,
  `User-Agent` (overrides ours when given).
- `Manager::add_with(AddRequest { url, headers, name_hint })`; `add(url)` = `add_with` with no headers.
  Name: Content-Disposition → **browser's suggested name** → final URL → typed URL.
- Headers are kept **in memory only** (cookies are secrets). After an app restart a resumed download goes without
  them; if the server then refuses (401/403), the item fails with "Login needed — download again from the browser".
  *(Claude's call: privacy over convenience.)*

## 8. Capture flow (automatic)

1. `downloads.onCreated` → rule check (§2). Not matching → do nothing.
2. Matching → `downloads.pause(id)` immediately, collect cookies (`cookies.getAll({url})`), send `add` to the host.
3. Reply `ok` → `downloads.cancel` + `downloads.erase` (no "failed" entry left in the browser's list).
   Reply error / host missing / 5 s timeout → `downloads.resume(id)`; toolbar badge shows "!".

## 9. Testing

- Extension: Vitest unit tests for the pure parts — `shouldCapture(item, settings)`, `isExcluded(url, list)`,
  `buildAddMessage(...)`, manifest generation for both browser families.
- Host: Rust tests for native-messaging framing (length prefix, 1 MB limit, bad JSON) and pipe forwarding with a
  fake pipe server; "app not running" path with a fake launcher.
- App: pipe server test — `Add` reaches the manager with headers; a second user's process can't connect is not
  testable here (documented).
- Engine: test server option "require cookie" → download only works when `headers` carry it.
- Manual: load unpacked in Chrome and Firefox on this PC, download a test file from the local test server and one
  real file; check capture, fallback with the app closed, right-click, exclude list.

## 10. Left to the builder

- Popup layout (follow the app's Nothing × Glass look in a small form: black, Doto wordmark, mono labels).
- Whether the host starts the app minimised to tray (yes unless trivial issues).
- Exact retry timing within the 10 s / 5 s limits above.

## 11. Decisions after the builder check (Claude's calls, owner can change)

1. **Timing:** the host waits up to 10 s for a cold-started app; the extension waits up to 20 s for a reply. The app
   also ignores an identical `add` (same URL + referrer) received within 30 s, so a late reply never makes two copies.
2. **`ok` means "SpeedPull reached the file":** `add_with` first probes the link with the browser's cookies (8 s limit).
   Only a 2xx/206 answer gives `ok`; then the browser copy is erased. Anything else → `ok:false` → the browser download
   resumes. One-time or IP-bound links are therefore never lost.
3. **`ping` never starts the app:** it answers `{"ok":false,"error":"not running"}` when the pipe is absent. Only `add`
   starts the app.
4. **Private windows / containers:** automatic capture is off in private (incognito) windows; right-click still works
   there. Cookies are always read from the tab's own store (`incognito` / Firefox `cookieStoreId`), and on Firefox
   with `partitionKey: {}` so partitioned cookies are included.
5. **Threat model:** other Windows users are blocked (pipe ACL = current user). Programs of the same user are trusted,
   as with every desktop app; no client-process checks.
6. **Registration:** the app registers the host on every start (HKCU, no admin); the installer (Phase 2d) will also
   register and its uninstaller will remove the keys. Two host manifests: Chromium (`allowed_origins`) and Firefox
   (`allowed_extensions`). Keys written: `HKCU\Software\Google\Chrome\NativeMessagingHosts\…`,
   `HKCU\Software\Microsoft\Edge\NativeMessagingHosts\…`, `HKCU\Software\BraveSoftware\Brave-Browser\NativeMessagingHosts\…`
   (harmless if Brave reads Chrome's), `HKCU\Software\Mozilla\NativeMessagingHosts\…`. Store builds get their own ids
   later; the host manifest will list both.
7. **App start from the host:** add `tauri-plugin-single-instance` (a second launch just forwards to the running app)
   and a `--background` flag (start hidden in the tray). The host starts the app with `CREATE_BREAKAWAY_FROM_JOB |
   DETACHED_PROCESS` so Firefox's job object doesn't kill it.
8. **Cookie safety on redirects:** the `Cookie` header is dropped when a redirect goes to another host (test required).

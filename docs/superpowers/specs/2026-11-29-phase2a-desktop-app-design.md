# Phase 2a — SpeedPull desktop app + multi-network downloads

Status: draft for owner approval, 2026-11-29.
Parent docs: `docs/PRD.md`, `docs/ARCHITECTURE.md`, `docs/TASKS.md` (Phase 2), Phase 1 engine in `crates/core`.
Mockup the owner picked: "F. Nothing × Glass" (`.superpowers/brainstorm/.../main-screen-v4.html`, card F).

## 1. Intent

Turn the Phase 1 engine into a desktop app people want to keep open, for users worldwide.
Two things make it stand out:

1. **A look that is clearly designed, not AI-generated** — Nothing phone language (black/white,
   dot-matrix numbers, one red accent) with one Apple-style liquid glass panel.
2. **Multi-network downloading** — users with more than one internet connection (Ethernet + Wi-Fi,
   phone tether, second ISP) get them added together for SpeedPull downloads, like Plexo.

## 2. Goals

- Windows 10/11 desktop app (Tauri 2) wrapping `speedpull-core`.
- Main screen in the picked style: the active download as the hero, queue below.
- Add URL, pause, resume, cancel, open file / open folder, delete from list (keep file).
- Queue: up to 3 downloads at once (setting), the rest wait.
- Multi-network: engine spreads connections over the networks the user enables.
- Speed Doctor v1: one plain line saying what limits the current download.
- Settings: download folder, max connections per download (default 32), parallel downloads
  (default 3), networks on/off, language English / বাংলা, start with Windows (off by default),
  close button minimises to tray (on by default).
- System tray icon with total speed in the tooltip; menu: Show, Pause all, Quit.
- History of finished downloads survives restarts; unfinished ones resume after restart.

## 3. Non-goals (this phase)

- Browser extension (Phase 2b), Network Optimizer (Phase 2c), installer / auto-update / signing (Phase 2d).
- System-wide connection merging like net-merge (later, optional, sidecar).
- Torrents, scheduler, speed limit, categories (PRD v1 items that move to a later phase).
- macOS / Linux builds (code stays portable; not built or tested now).

## 4. Anti-goals (would make it a failure even if it works)

- Looks generic / AI-made: neon rings, glowing borders, flat frosted "glassmorphism" cards, bento grids,
  hacker-green HUDs. (Owner rejected all of these on 2026-11-29.)
- Fake or decorative numbers. Every number on screen is real engine data.
- UI that stutters while downloading at full speed (progress updates must not block the engine).
- Multi-network that silently breaks a normal single-network download.
- Text that fails WCAG AA contrast (4.5:1 body, 3:1 large).

## 5. Approaches considered

| Area | Options | Picked | Why |
| --- | --- | --- | --- |
| Multi-network | A: per-download, engine binds connections to each network's local IP (Plexo-style). B: system-wide virtual adapter (net-merge-style, admin + wintun). C: A now, B later as optional sidecar | **C** (owner, 2026-11-29) | No admin or driver, fits the segment engine, safe for everyone; whole-PC merging can come later via net-merge (MIT) |
| Look | Neon Cockpit, Glass Flow, Hacker HUD (rejected as AI-looking); Night, Paper; Nothing Glyph, CMF Modular, Liquid Glass, Nothing × Glass | **Nothing × Glass** (owner) | Owner's pick after references (vanta.supply grain, guipaulino poster restraint, Nothing/CMF, liquid glass) |
| App shell | Tauri 2 vs Electron | **Tauri 2** (decided in TECH_STACK.md) | Small installer, Rust backend calls core directly |

## 6. Look and feel (decided by the owner's pick)

- Background `#0a0a0a`. One slow, grainy red light (`#d71921` family, low opacity, drifting over ~16 s).
  Grain = SVG fractal-noise overlay. Nothing else glows.
- Type: **Doto** (dot-matrix, OFL) for big numbers and the wordmark; **IBM Plex Mono** for labels and facts;
  **Archivo** for body text; **Hind Siliguri** for বাংলা. All fonts bundled in the app (no CDN).
- Accent: red `#d71921` (dot, Doctor line, errors). Otherwise black/white with opacity steps that still pass AA.
- **One liquid glass panel** per screen: the active download hero. Liquid glass = backdrop blur + saturation,
  bright top edge, faint inner rim, light diagonal sheen. Buttons may use small glass pills. No other glass.
- Progress = row of dots (Glyph-light style): solid = done, faint = pending.
- Networks and Doctor = borderless rows separated by dashed hairlines; numbers right-aligned in Doto.
- Motion: light drift, digits tick at the 1 s progress rate, dots fill. No bounce, no parallax.
  Respect Windows "reduce animations" (prefers-reduced-motion): light stops, digits still update.

Main screen layout (one window, min 900×600):

```
SPEEDPULL                                   [+ ADD URL]  [⚙]
┌─ liquid glass ───────────────────────────────────────────┐
│ UBUNTU-24.04-DESKTOP-AMD64.ISO · 5.80 GB      [❚❚] [✕]   │
│ 61.4            (Doto, huge)                              │
│ MB/S · 72% · 01:12 LEFT                         28 CONN   │
│ ●●●●●●●●●●●●●●●●●●●●●●●●●○○○○○○○○                         │
└──────────────────────────────────────────────────────────┘
ETHERNET            18      48.2
WI-FI               06      09.1
PHONE               04      04.1
DOCTOR                      ● LINE FULL 98%
─ QUEUE ───────────────────────────────────────────────────
game-patch.zip        2.1 GB     waiting
dataset.tar           3.4 GB     done ✓   (open · folder)
```

When nothing is downloading, the hero shows total of today in Doto and the big "+ ADD URL" target.

With several downloads running: the hero is the most recently started one; clicking a queue row makes it the hero.
The network rows and the Doctor line describe the **hero** download; the window title and tray tooltip show the total
speed of all downloads. *(Claude's call.)*

বাংলা mode: labels and words in Bangla (Hind Siliguri); the big Doto numbers stay in Latin digits because Doto has no
Bengali glyphs and the dot-matrix look is the point. Small numbers in labels use Bangla digits. *(Claude's call.)*

## 7. Multi-network design (engine)

- `crates/core/src/netif.rs`: list usable networks — up, has a default gateway, has an IPv4 (and/or IPv6)
  address, not loopback/virtual-only. Each = `{ id, name, kind (Ethernet/Wi-Fi/Cellular/Other), local_ip }`.
  Windows: `GetAdaptersAddresses`.
- Each enabled network gets its own `reqwest::Client` with `local_address(local_ip)`.
  Windows' strong-host model sends traffic out of the interface that owns the source IP.
- The engine assigns each new connection to a network, weighted by that network's measured speed
  (start: equal split). A network whose connections all fail is dropped for this download, never the
  whole download.
- The tuner stays per download (total connection count); the split across networks is separate.
- Progress gains `per_network: Vec<{ id, conns, bps }>` so the UI can draw the rows.
- Default: all usable networks enabled **except metered ones** (phone tether, cellular, any connection Windows marks
  as metered via `INetworkCostManager`). Metered networks show in Settings and on the main screen as "off · metered"
  and the user can switch them on. *(Claude's call: protects users' data plans worldwide.)*
- If only one network exists the rows show just that one.
- A network is identified across restarts by adapter GUID + gateway MAC (same Wi-Fi card on a different router = a
  different network). *(Claude's call.)*
- Host memory key stays `host:port` (best total connections).

## 8. Speed Doctor v1 (one line)

Decided from what the engine already knows, in this priority:

1. Tuner got 429/503 → "Server limits connections".
2. Writer queue mostly full for > 3 s → "Disk is the limit".
3. One network carries > 90% of its known max **and** that max was reached on at least 2 different hosts, and adding
   connections stopped helping → "Your line is full (xx%)". Max = best 5 s average seen on that network, stored per
   network (GUID + gateway MAC). Until a network has maxes from 2 hosts, rule 3 is skipped, so a first fast download
   does not wrongly say "line full". *(Claude's call.)*
4. Tuner settled flat while networks are below their max → "Server speed limit".
5. Otherwise → "Running at full speed".

No external speed test in v1 (needs a server; later).

## 9. App architecture

- `app/` = Tauri 2 project: `src-tauri/` (Rust, depends on `speedpull-core`) + `src/` (React 18 + TypeScript + Vite,
  **pnpm**). No UI kit; hand-made components to match the look. Icons: lucide-react where needed.
- Rust side owns a `Manager`: queue, running downloads (each a tokio task with its CancellationToken), history in the
  existing SQLite file (new table `downloads`: id, url, path, size, status, added_at, finished_at, error).
- Tauri commands: `add_download(url, folder?)`, `pause(id)`, `resume(id)`, `cancel(id)`, `remove(id)`,
  `open_file(id)`, `open_folder(id)`, `list()`, `get_settings()`, `set_settings(s)`, `list_networks()`.
- One Tauri event `progress` at 1 Hz with all running downloads (coalesced; UI never polls).
- Pause = cancel with saved resume state; resume = start again (Phase 1 resume path).
- After an app restart: downloads that were running resume by themselves (except on metered-only networks);
  downloads the user paused stay paused. *(Claude's call.)*
- File name: Content-Disposition name, else the final URL after redirects, else the typed URL; made Windows-safe.
  If a file with that name exists, auto-rename to "name (1).ext" like the CLI — never overwrite. *(Claude's call;
  same rule as Phase 1 CLI.)*
- Settings stored as JSON in `%APPDATA%\SpeedPull\settings.json`.
- i18n: two JSON string files (en, bn); language switch without restart.

## 10. Testing

- Core: multi-network integration test — bind sources `127.0.0.1` and `127.0.0.2` (both loopback on Windows),
  test server records peer IPs → both used, file byte-exact; one source failing → download still completes.
- Core: Doctor unit tests for each rule.
- App Rust: Manager tests (queue limit, pause/resume, restart recovery) with the local test server.
- Frontend: Vitest for formatting (speed, time, sizes, Bangla digits) and state reducer.
- Manual + screenshot check of the real window at 900×600 and 1440×900, light-check contrast with a tool.
- Existing 50 Phase 1 tests stay green.

## 11. Left to the builder

- Exact component split in React, CSS approach (plain CSS modules preferred, no Tailwind needed).
- Exact grain/light implementation as long as it costs < 3% CPU on an idle window.
- Tray icon artwork (simple dot-matrix "SP" glyph, monochrome) — show the owner before final.
- App icon: placeholder dot-matrix mark; final icon is a separate owner-approved design task.

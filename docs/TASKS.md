# Roadmap

Rough sizes assume one developer with AI help. Each phase ends with a usable build.

## Phase 0 — Decide (1 week)
- [x] Name: SpeedPull (site on speedpull.vercel.app, no domain)
- [x] License: GPL-3.0 + section 7 name terms (LICENSING.md); LICENSE + NOTICE in repo
- [x] Payout route: SupportKori (BD) + Open Collective (international); GitHub Sponsors not available in BD (GROWTH.md)
- [ ] Benchmark NDM/IDM/FDM/aria2 on 5 fixed test files — this is the bar to beat
- [x] GitHub repo: github.com/subrata-mohajan/SpeedPull (main + develop)

## Phase 1 — Core engine + CLI (3–4 weeks)
- [ ] Rust workspace, `crates/core`, `crates/cli`
- [ ] Probe (range support, size, ETag), segmented download, single writer, preallocation
- [ ] Resume state in SQLite
- [ ] Dynamic segment splitting
- [ ] Adaptive connection tuner + per-host memory
- [ ] Local test server with configurable per-connection cap / 429 behaviour (`bench/`)
- [ ] Tests: resume, hash match, rate-limited server
- **Exit:** CLI beats or ties aria2 on the benchmark

## Phase 2 — Desktop app + extension (3–4 weeks)
- [ ] Tauri 2 app, queue UI, progress, settings, tray
- [ ] MV3 extension + native messaging host; Chrome/Edge/Brave/Firefox
- [ ] Scheduler, speed limit, categories, Bengali + English
- [ ] Installer, auto-update, code signing
- **Exit:** daily-driver replacement for NDM on the owner's PC

## Phase 3 — Speed Doctor + launch (2–3 weeks)
- [ ] Line probe, Wi-Fi link rate, disk and per-connection analysis
- [ ] Public benchmark page + `bench` command
- [ ] README, GIF, docs site, winget + Scoop manifests
- [ ] Launch (GROWTH.md)
- **Exit:** v1.0.0 tag on main

## Phase 4 — v2 (after launch, by user demand)
- [ ] Multi-mirror + Metalink
- [ ] HTTP/3
- [ ] Own-account plugins via official APIs (download + parallel chunked upload)
- [ ] BitTorrent/magnet

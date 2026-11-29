# Benchmark results

## Run 1 — 2026-11-29, owner's PC (Chattogram, wired Ethernet, ISP line ~500 Mbps = ~62 MB/s)

20 s per test. Speed = bytes the tool reports / 20 s. Raw data: `results/results.csv`.

| Server | curl (1 conn) | aria2c 4 conn | aria2c 16 conn |
| --- | --- | --- | --- |
| ThinkBroadband UK | 22.3 MB/s | 26.4 MB/s | **39.5 MB/s** (63% of line) |
| Vultr London | 22.2 MB/s | 0 — HTTP 503 | 0 — HTTP 503 |
| Vultr Singapore | 1.5 MB/s | 0 — HTTP 503 | 0 — HTTP 503 |
| OVH France | 0 — blocked | 0 | 0 |

### NDM and FDM (same day, GUI apps driven by script)

| Server | NDM 1.4 (its default, up to 32 conn) | FDM 6.36 |
| --- | --- | --- |
| ThinkBroadband UK | **37.5 MB/s** steady (32.0 MB/s whole 1 GB file) | Refused: "Forbidden" (server blocks FDM; curl/NDM fine) |
| Vultr London | **Fails**: "HTTP/1.1 503", download stops | **Fails**: "HTTP Error 503" after 3.8 MB, tells user "link likely expired"; after retry ~4.4 MB/s |
| (same moment) curl, 1 conn, Vultr London | 12.9 MB/s — works | |

Note: FDM had "Snail mode" (its own speed limiter) switched ON on this PC; it was turned off for the test and switched back on after.

## What this shows

1. **Multi-connection helps when the server allows it** (ThinkBroadband: 22 → 39.5 MB/s). Still only 63% of the line — room to win.
2. **Every existing tool breaks on servers that punish multi-connection.** aria2, NDM and FDM all hit HTTP 503 on Vultr, while one plain connection works. FDM even blames an "expired link". Vultr answers HTTP 503 to aria2's extra connections, and aria2 gets *nothing* (worse than 1 connection). A fixed connection count fails here. This is the core case for SpeedPull's adaptive tuner: detect 503/429, fall back, still beat 1 connection.
3. **Servers rate-limit repeated tests from one IP.** OVH went from working to blocked, Vultr Singapore dropped to 1.5 MB/s after earlier runs today. Benchmarks must use a local test server (`bench/` lab, Phase 1) for repeatable numbers, plus a few real servers run rarely.

## Method notes

- Adapter byte counter (`Get-NetAdapterStatistics`) was tried first and read 1.3–2x higher than the bytes curl actually received, so it is not used.
- NDM: URL handed over through its extension's local WebSocket (`ndm_send.py`); progress read from its window via UI Automation (`ndm_probe.ps1`).
- FDM: driven by screenshots + mouse clicks; speed read from its window.
- IDM not tested (paid, not installed).

## Run 2 — 2026-11-29 evening, SpeedPull Phase 1 (CLI, release build)

### Local lab (`testserver --size 1G --per-conn 5M`, same PC, no network noise)

| Tool | 1 GB time | Avg speed | Note |
| --- | --- | --- | --- |
| aria2c -x16 | 13.1 s | ~82 MB/s | fixed 16 connections |
| SpeedPull, first contact with host | 13.4–14.5 s | 74–80 MB/s | ramps 4 → 6 → 9 → 14 → 21 → 32 |
| SpeedPull, host remembered | **7.4 s** | **146 MB/s** | starts at the remembered 32 connections |

Connection-limited server (`--max-conns 2`): SpeedPull finished 256 MB at 9.5 MB/s (the 2-connection maximum), 2 rejects, peak 2. aria2 also finished on this local server (it retries 503s); on real Vultr earlier it did not.

### Real server, same evening (conditions worse than morning)

| Tool | ThinkBroadband UK, 20–25 s |
| --- | --- |
| curl (1 conn) | 9.4 MB/s |
| aria2c -x16 | 24.1 MB/s |
| SpeedPull | 18–26 MB/s steady at 14–21 conn (14 MB/s average incl. ramp-up) |

Result: on par with aria2 on a real server, not yet better. A fair verdict needs alternating runs in the same minutes (Phase 3 benchmark page).

### Bugs found by this run and fixed

1. Tuner settled too early on one noisy sample (stalled start + server catch-up burst) — now ignores the first sample after each change and re-probes 20 s after a "flat" decision.
2. Host memory keyed by host only — a 2-connection server on one port capped another port. Now `host:port`.
3. No User-Agent header — ThinkBroadband answered HTTP 403. Now sends `SpeedPull/<version>`.
4. CLI crashed when its output pipe closed. Now ignores it.

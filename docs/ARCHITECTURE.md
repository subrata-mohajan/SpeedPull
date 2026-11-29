# Architecture

```
Browser extension (MV3)
      | native messaging (JSON over stdio)
      v
+---------------- Tauri app (one process) ----------------+
|  UI (React)  <--- Tauri commands / events --->          |
|                                                         |
|  core (Rust crate, also used by CLI)                    |
|   - Scheduler: queue, limits, schedule                  |
|   - Probe: HEAD/range check, size, ETag, mirrors        |
|   - Tuner: adaptive connection count per host           |
|   - Segmenter: dynamic split / work stealing            |
|   - Connections: HTTP/1.1, HTTP/2, (HTTP/3)             |
|   - Writer: preallocate, single writer, aligned writes  |
|   - Verifier: size + hash                               |
|   - Doctor: line probe, per-conn stats, disk test       |
|   - Store: SQLite (queue, resume state, host memory)    |
+---------------------------------------------------------+
```

## Adaptive tuner (core idea)

1. Start with 4 connections.
2. Every ~2 s: if total throughput rose > 10% after the last increase, add more (x1.5, max 32).
3. If throughput flat, or server returns 429/503/reset → drop back to the last best count, mark host.
4. Save best count per host in SQLite; next download starts there.

## Speed Doctor inputs

- Line speed: short multi-connection probe to a nearby public speed server (cached, optional).
- Wi-Fi link rate: Windows `WlanQueryInterface` / `netsh wlan show interfaces`.
- Per-connection rate: if each connection plateaus at the same value and adding connections stops helping → server cap.
- Disk: writer queue backlog > threshold → disk bound.

## Repo layout (planned)

```
crates/core      download engine
crates/cli       CLI
app/             Tauri app (src-tauri + React UI)
extension/       browser extension
bench/           benchmark scripts + local test server
docs/            these docs
```

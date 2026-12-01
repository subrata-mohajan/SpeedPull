# CI/CD design

Date: 2026-12-01. Status: approved by the owner (approach B).

## Intent

Every change to SpeedPull must be checked automatically on GitHub before it can land, and a release must be
one tag away. Today all tests run only on the developer's PC, and nothing stops an untested change reaching
`develop` or `main`. The owner wants "everything tested": every part has its own tests, the whole browser →
host → app flow is tested end to end, and test coverage is measured and may never drop.

## Goals

- One CI workflow on every pull request and every push to `develop`/`main`, on a Windows runner (the product is
  Windows-only).
- Rust: `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`.
- App frontend (`app/`): `tsc`, `vitest run`, `vite build`.
- Extension (`extension/`): `vitest run`, `node scripts/build.mjs` (both builds).
- Security: `gitleaks` (binary, not the Action) over the full history; `cargo audit` for known-vulnerable crates.
- Coverage: `cargo-llvm-cov` for Rust, `vitest --coverage` for JS. Floor = the coverage measured when this lands;
  CI fails if a change drops below it. The floor is raised by hand as tests are added, never lowered.
- End-to-end: headless Edge on the runner loads the built extension, downloads from the local test server,
  the host cold-starts the app, the file finishes, the browser entry is erased, the file has a
  `Zone.Identifier` stream. This automates the manual Phase 2b checks.
- Release workflow on `v*` tags: Tauri installers (MSI + NSIS) and the two extension zips, attached to a
  **draft** GitHub Release. The owner publishes by hand.
- Dependabot: weekly update PRs for Cargo, pnpm (app, extension) and GitHub Actions.
- Branch protection on `develop` and `main` requiring CI to pass, applied only after the owner says yes
  (it changes repository settings).

## Non-goals

- 100 % line coverage as a target (Windows APIs, tray UI and real browsers can't be unit-tested meaningfully;
  a forced number only produces empty tests).
- Firefox or Brave end-to-end, benchmarks in CI, code signing (Phase 2d adds SignPath to the release workflow),
  auto-publishing releases, deploying anything.

## Anti-goals

- Secrets in workflow files, or any job that needs a secret for pull requests.
- Flaky CI: the e2e job must be deterministic (local test server only, no internet downloads in tests).
- Anything that costs money: public-repo GitHub-hosted runners and free tools only.

## Constraints

- Public repo → GitHub Actions is free and unlimited on standard runners (Windows included).
- pnpm for all JS (`pnpm install --frozen-lockfile`).
- Actions pinned to a version tag at least; permissions minimal (`contents: read` for CI, `contents: write` only
  in the release job).
- No AI attribution in commits, PRs or workflow files.
- The app's debug build loads `devUrl` (Vite); the e2e job must either run the Vite dev server or use a build
  that serves the bundled frontend. Builder's call, documented in the plan.

## Approaches

| | What | Trade-off |
|---|---|---|
| A | CI checks only (fmt, clippy, tests, builds, secret scan) | Fast and simple, but no coverage floor, no e2e, no release automation |
| **B (picked)** | A + coverage floor + headless Edge e2e + `cargo audit` + draft release on tag + Dependabot + branch protection | More setup and a longer CI run; covers everything the owner asked for |
| C | B + nightly benchmarks + Firefox e2e | Slower and more fragile for little gain now; Firefox e2e can be added later |

Picked B: it is the smallest setup that checks every part automatically and makes releases one step.

## Left to the builder

- Job split (one job vs parallel jobs), caching (`Swatinem/rust-cache`, pnpm store), timeouts.
- How the e2e test is driven (a Node script reusing the CDP approach from Phase 2b is expected) and where it
  lives in the repo.
- Exact coverage floor numbers (measured on the runner when CI first passes).

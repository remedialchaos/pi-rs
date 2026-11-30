# `pi-rs` Handoff

- **Checkpoint**: **Waves 1 & 2 Linux parity remediation complete and verified across all 18 crates** on working tree above `56ba3cc43` (uncommitted per repo rules). Pinned to upstream `earendil-works/pi` **`v1.7.0` (`fb0fe823`)** plus targeted post-`v1.7.0` Linux/core fixes (`d87e3273`, `b9aae359`, `cdf74062`, `9f3cf365`, `e4ed3d61`, `28e57fcb`, `2126569d`, and MCP `2026-07-28` `981a5ee9` + `57310f8c`).
- **Stage**: Pure-Rust standalone monorepo with 18 crates and 8 binaries (`pi`, `pi-ai`, `pi-env`, `pi-evals`, `p3`, `p2`, `pi-mac`, `pi-voice-server`), 0% fallback, zero runtime or build dependency on Node.js, Swift, or Python. `pi --version` reports `1.7.0`.
- **Verification**: `cargo fmt --all -- --check` PASS, `cargo clippy --workspace --all-targets --locked -- -D warnings` PASS (0 warnings), `cargo clippy --target wasm32-unknown-unknown -p pi-rs-p2-web --lib --locked -- -D warnings` PASS (0 warnings), `./scripts/package-p2.sh --locked` PASS, `cargo test --workspace --locked` PASS (**226 suites, 2,909 passed, 0 failed, 2 ignored**, +109 net tests, 662.59s summed test time; real-Chromium `browser_live_e2e` 3/3 PASS, `contract_parity` 43/43 PASS, `tui_wave2a_parity` 2/2 PASS).
- **Next action**: Review uncommitted diff (`147` files modified/added across 11 crates + `HANDOFF.md`) and commit / run `airlock-review` when ready. Wave 3 (Chord Protocol v3 `listOf`/`whileFollowed` + `pi-rs-p3` rewrite) remains deferred until upstream stabilizes.

## Parity Gate Table (Linux Scope)

| Gate / Workstream | Status | Verified State & Evidence |
| --- | --- | --- |
| Core libraries (`schema`, `telemetry`, `codemode`, `agent`) | **PASS** | Full functional parity through `v1.7.0`; `AgentEvent` `large_enum_variant` handled cleanly with `#[expect(...)]`. |
| `pi-rs-evals` & `pi-rs-voice-server` | **PASS (minor gaps)** | Zero functional drift; `docker_live` 2/2 PASS; minor baseline items (`evals` preflight/UID chown; `voice-server` external Pocket ONNX context). |
| **Wave 1A — `pi-rs-env` (`v1.7.0` + ERNDL-731)** | **PASS** | All 5 ERNDL-731 commits ported (session-wide kill, Linux `pidfd`, tokenized `Groups`, forget-before-reap, natural-exit session kill, `VERSION = "1.7.0"`); 61/61 tests (+5, 5/5 mutations). |
| **Wave 1A — `pi-rs-tui` + `pi-rs-mcp`** | **PASS** | GNU screen 256-color (`d87e3273`) + full MCP `2026-07-28` stateless protocol, `Mcp-*` headers, `-32020` re-list, `subscriptions/listen`, and extension hooks (`981a5ee9`, `57310f8c`); +33 tests, 4/4 mutations. |
| **Wave 1A — `pi-rs-ai`** | **PASS** | SSE `timeout_ms` propagation across all 6 SSE providers, `pi-image`, Radius `decision`/`images[]`, `Usage.image_output`/`ModelCostRates.image_output`, OpenRouter images error/cost/reasoning, Codex WS `max_output_tokens`, `ant-ling` -> `deepseek` alias, `1.7.0` UA & static catalog; 76/76 tests (+9, 9/9 mutations). |
| **Wave 1A — `pi-rs-chord` (surgical, Protocol v2)** | **PASS** | `SharedReads` cursor/paging key fix, `BOUND_LIMIT` (`LIMIT +?`), `FileSystemSyncRemote` fsync/per-session queue/`head.json`, own-object `transaction_cancelled` suppression, registry version cache clear; 221/221 tests (+12, 12/12 mutations). |
| **Wave 1B — `pi-rs-coding-agent`** | **PASS** | `VERSION = "1.7.0"` + changelog, `models.json` `cost.tiers` + `cost.imageOutput`, `Usage.image_output` totals, unified WSL `/proc/version`, MCP `2026-07-28` config/stdio restart/listen loop, once-per-session `/bug` hint; 956/956 tests (+12, 7/7 mutation paths). |
| **Wave 1B — `pi-rs-durable`** | **PASS** | `Extension.namespace` wired to `Harness`, `host_observer` detach + report on error, `StoreStorage::commit` Chord `LiveQuery` publication, `BOUND_LIMIT` scans, codemode `nested_output_truncated` diagnostic, `Usage.image_output` aggregation; 125/125 tests (+9, 9/9 mutations). |
| **Wave 1B — `pi-rs-p2` (runtime)** | **PASS** | Wired `ports` worker facet (`p2.port-tools`), implemented `search` worker facet (`p2.search-indexer`/`p2.search-index-scan`), remote `p2.traces` fallback for child-worker `telemetry` tools, file-backed `models.json`/`models-store.json` + watchers shared with `LoginResources`, `pending_work` stopped-subagent fix (`9f3cf365`), unified WSL `hosts/tui`; +7 tests, 6/6 mutations. |
| **Wave 2A — `pi-rs-p2-tui` & `hosts/tui`** | **PASS** | All 9 TUI interactive parity fixes (`/attach`, `/detach`, Wayland/X11 clipboard image paste, `p2.tree.rename`, `/scoped-models` save, `/login` `SecretInput`/OAuth answer, `/reply` `replyTo`, `/dev-restart` dev socket, `ResumeSessionOverlay` toggles + `/new`/`/cd`/`/move` completion); +15 tests, 8/8 mutations, live PTY E2E PASS. |
| **Wave 2B — `pi-rs-p2-web`** | **PASS** | Vendored all 16 plugin CSS sheets + SHA-512-verified Elanor `0.1.2`/`design-tokens 0.1.1` (bundled cleanly into 518 KiB `p2.css`), HTML artifact iframe `postMessage` bridge + `v-1` diff + inline chat artifacts, rich `workspace`/`views`/`terminals`/`settings`/`envs`/`tree`/`discord`/`scope-prompt`/`telemetry` UIs; 200/200 tests (+7, 7/7 mutations), `wasm32` Clippy PASS, packaged `browser_live_e2e` 3/3 PASS, `contract_parity` 43/43 PASS. |
| **Wave 3 — `pi-rs-chord` v3 & `pi-rs-p3`** | **DEFERRED** | `pi-rs-chord` stays on Protocol v2 (`Host::route`, host-level `self.queries`/`list`, Protocol v3 `listOf`/`whileFollowed`, rollout `runs` deferred). `pi-rs-p3` (currently 4/20 plugins wired) deferred until upstream `p3` + Chord v3 stabilize. |

## Key Links

- Port history: [MAP.md](MAP.md) | Decisions: [DECISIONS.md](DECISIONS.md) | Glossary: [GLOSSARY.md](GLOSSARY.md) | Workspace: [Cargo.toml](../Cargo.toml) | Packaging: [package-p2.sh](../scripts/package-p2.sh)

## Known Hazards

1. **Build cache & temp disk (`ecryptfs` hygiene)**: Always set `CARGO_TARGET_DIR=/var/tmp/<worker>`, `CARGO_BUILD_JOBS=2`, `CARGO_PROFILE_DEV_DEBUG=0`, `CARGO_PROFILE_TEST_DEBUG=0`, and short `TMPDIR=/dev/shm/<worker>`. Clean up `/var/tmp` targets when done.
2. **Packaged `p2` builds**: Run `./scripts/package-p2.sh [--release] [--locked]` (`wasm-bindgen` CLI must match `Cargo.lock`, currently `0.2.130`).
3. **Chord wire protocol**: Currently `PROTOCOL_VERSION = 2` (grantable members/flags). Upstream `main` moved to `PROTOCOL_VERSION = 3` (`listOf`/`whileFollowed`), deferred to Wave 3.
4. **Deferred non-Linux scope (ADR-005)**: macOS (`pi-rs-p2-mac`, AppKit/`WKWebView`, signing), Windows live runtime verification, and live third-party OAuth accounts.

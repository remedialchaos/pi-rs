# `pi-rs` Handoff

- **Checkpoint**: **Phase 3 (post-`v1.6.1` upstream `main`, `ef4a1cfcc..ede8bdca0`, all 418 non-merge commits)** complete and verified across all 18 crates on `main` (Workstreams 3.1 core updates, 3.2 breaking Chord grantable-members migration, 3.3 `p2`/`p2-tui`/`p2-web` sync, and 3.4 `p3` 20-plugin `things`/`workspaces` expansion, plus `browser_live_e2e` process-group cleanup fix).
- **Stage**: Pure-Rust standalone monorepo with all 18 crates, all 8 binaries (`pi`, `pi-ai`, `pi-env`, `pi-evals`, `p3`, `p2`, `pi-mac`, `pi-voice-server`), all 48 built-in `p2` plugins (`sync` folded into `backup`), full `p2 tui` + `p2` browser UI parity, full 20-plugin `p3` `things`/`workspaces` app on Chord SQLite store, native Rust `pi-rs-evals` OCI harness, Linux external adapters, and full upstream `ede8bdca0` parity verified.
- **Fallback rate**: 0% fallback; zero runtime or build dependency on Node.js, Swift, or Python.
- **Next action**: Run `airlock-review` and push `main` when ready; remaining open items are strictly Group F non-Linux live runtime checks (ADR-005).

## Gate Table

| Gate | Status | Evidence |
| --- | --- | --- |
| Alignment, ADRs (`ADR-001`..`ADR-012`), primary-source research (8/8) | **PASS** | [DECISIONS.md](DECISIONS.md); all 8 notes in `rust/research/` |
| Root 18-crate Cargo workspace + zero-Node packaging & CI | **PASS** | `Cargo.toml`, `crates/pi-rs-*`, `scripts/package-p2.sh`, `.github/workflows/{ci,release}.yml` |
| Groups **A–E** baseline parity & Linux external adapters | **PASS** | Merged onto `main` at `69ccbbc42` |
| **Phase 1 — `v1.6.0` (`780bf31fc`) Full Parity & Post-ADR-012 Remediation (1.1a–1.7)** | **PASS** | Landed on `main` at `bfcce0595` (220 suites, 2,691 passed, 0 failed, 2 ignored) |
| **Phase 2 — `v1.6.1` (`780bf31fc..ef4a1cfcc`) Full Parity (P2-A..P2-D)** | **PASS** | Landed on `main` at `d670c03a6` (220 suites, 2,757 passed, 0 failed, 2 ignored) |
| **Phase 3 — Workstream 3.1 (`pi-rs-ai`, `pi-rs-tui`, `pi-rs-coding-agent`, `pi-rs-p2-mac`)** | **PASS** | `ed65e2916` (43 files): Copilot `reasoning_opaque` + prompt cache preservation, Bedrock Kimi K3 + flat `reasoning_effort`, image gen options, Ant Ling + catalog refresh; Kitty regular-mode append + signed 32-bit IDs, OSC 7577 `program_resume`, `Editor.confirm_autocomplete`; `--agent-dir`, install telemetry removal, `models.json` diagnostics in all modes, `!!` token exclusion, configured key hints, `/llama` confirmation, Windows `Ctrl+Break`; `p2-mac` `'Cannot reach Pi'` fix (9/9 mutations) |
| **Phase 3 — Workstream 3.2 (`pi-rs-chord`, `pi-rs-durable`)** | **PASS** | `d3ef29faa` (63 files): grantable members & flags replacing contract variants (`PROTOCOL_VERSION = 2`, `BoundEntry.granted`, `MessageData` flag labels/denials, updated binary/text goldens against `ede8bdca0`), commit-time `ReadIndex`/skip optimization, `SharedReads`, runtime `set_outbox`, `clear_stale_lock`, cancellable serialized `Plugins::apply`, WS heartbeat `link_closed`, `sync::Refused`, retained-memory reductions (325/325 tests, 8/8 mutations) |
| **Phase 3 — Workstream 3.3a (`pi-rs-p2-web`)** | **PASS** | `6315f83dd` (13 files, verified on Linux `aarch64`): Protocol v2 + `GrantedBinding` UTF-16 member resolution across all 41 browser contracts, `link_closed` + outdated Cloud Brain page stop-reconnect & notice suppression, project coordinator sidebar UI, Radius short-lived share invites + duration selector (193/193 tests; `wasm32` Clippy PASS) |
| **Phase 3 — Workstream 3.3b (`pi-rs-p2`, `pi-rs-p2-tui`)** | **PASS** | `65acd6edb` (207 files): all server/worker/TUI facets & 41 `p2_contracts` ported to grantable members/flags matching `pi-rs-p2-web` bit-for-bit, `plugins/sync/` folded into `plugins/backup/` (48 plugin dirs) + streaming uploads, project coordinator sessions, Radius short-lived share invites, `reload_plugins` by name, `ModelConfigurationSource` wait-on-withdraw, `link_closed`, updated `writing-p2-plugins` skill/docs (267/267 tests, 8/8 mutations) |
| **Phase 3 — Workstream 3.4 (`pi-rs-p3`)** | **PASS** | `b9af81c82` (42 files): migrated onto grantable-members Chord SQLite store + outbox switching + `local_socket`, expanded to all 20 built-in plugins (`things`/`workspaces`, `sessions`, `providers`, `notes`, `harness`, `checklist`, `transcript`, `chrome`, `canvas`, `prompt`, `layout`, `runner`, `apps`, `tools`, `sign-in`, `environments`, `backup`, `people`, `coding`, `control`), web plugin API & Leptos CSR surface (93/93 tests, 5/5 mutations) |
| **Phase 3 — Full Integrated Workspace & Packaged E2E (`ede8bdca0`)** | **PASS** | Integrated all 5 streams + `browser_live_e2e` process-group & stderr-drain fix: `cargo fmt --all -- --check` PASS, `cargo clippy --workspace --all-targets --locked -- -D warnings` (0 warnings), `cargo clippy --target wasm32-unknown-unknown -p pi-rs-p2-web --lib --locked -- -D warnings` (0 warnings), `./scripts/package-p2.sh --locked` PASS, full 18-crate test suite + doctests (**223 suites, 2,800 passed, 0 failed, 2 ignored**, +43 net tests, 1,944.68s summed test time; `browser_live_e2e` 3/3 PASS with zero leaked child processes) |

## Key Links

- Parity plan: [PARITY.md](../PARITY.md) | Port history: [MAP.md](MAP.md) | Decisions: [DECISIONS.md](DECISIONS.md) | Glossary: [GLOSSARY.md](GLOSSARY.md) | Workspace: [Cargo.toml](../Cargo.toml) | Packaging: [package-p2.sh](../scripts/package-p2.sh)

## Known Hazards & Remaining External-Environment Items

1. **Build cache & temp disk**: Point `CARGO_TARGET_DIR` to raw ext4 (e.g. `/var/tmp`) with `CARGO_BUILD_JOBS=2 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0`. Avoid `/tmp` if `/tmp/.git` exists (breaks `pi-rs-durable` `local_execution_environment_conformance`) and avoid long `TMPDIR` paths for `pi-rs-p2-mac` Unix sockets (`SUN_LEN` 108-byte limit); e.g. `TMPDIR=/dev/shm/pi-rs-test`.
2. **Packaged `p2` builds**: Run `./scripts/package-p2.sh [--release] [--locked]` (`wasm-bindgen` CLI version must match `Cargo.lock`, currently `0.2.130`).
3. **Chord wire protocol v2 (grantable members)**: Remote Chord links speak `PROTOCOL_VERSION = 2` (v1 peers are rejected), send `BoundEntry.granted` index lists over UTF-16-sorted `(grantable + flags)`, and address state/method/event members using sorted granted member indices.
4. **Remaining external/non-Linux items (Group F)**:
   - `pi-rs-p2-mac`: live macOS AppKit/`WKWebView`, tray, and signing (deferred per ADR-005; compile-checked via CI matrix).
   - `pi-rs-env` / `pi-rs-tui` / `pi-rs-coding-agent`: live macOS and Windows runtime verification (compile-checked via CI matrix).
   - `pi-rs-coding-agent`: live OAuth sign-in against external third-party identity providers with real accounts (loopback PKCE + real Chromium verified).

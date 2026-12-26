# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## What this is

A macOS (and Windows) **menubar widget** built with Tauri 2 that tracks AI coding agent usage across multiple providers (Anthropic, Z.ai, GitHub, Alibaba, Moonshot, xAI, Codex). It reads local CLI session logs, optionally fetches live vendor quota data, and renders limits, token spend, cost estimates, and per-session history in a click-to-toggle dropdown window. Menubar-only (`LSUIElement` / `skipTaskbar`), single-instance, launch-at-login, self-updating via the Tauri updater.

## Commands

```bash
npm install                 # NOTE: if your shell has NODE_ENV=production, use
                            #   NODE_ENV=development npm install --include=dev
npm run tauri dev           # run the app (Vite + Rust, hot reload)
npm run tauri build         # bundle an UNSIGNED .app + .dmg (local testing only)
npm run build               # frontend only: tsc typecheck + vite build → dist/
npm test                    # JS unit tests (vitest: src/**/*.test.ts, *.test.tsx)

cd src-tauri && cargo test --all          # full Rust suite (scanner, encryption, vendor parsers)
cd src-tauri && cargo test scan_          # one module/group by name substring
cd src-tauri && cargo test --lib status_for   # a single test fn
```

There is no separate lint step — `npm run build` runs `tsc` (strict) as the typecheck gate, and `npm test` runs the vitest suite (`*.test.ts` / `*.test.tsx` under `src/`). Rust is the source of nearly all logic; run both `cargo test --all` and `npm test` before a release or when changing shared types.

The Vite dev server is fixed to port **5173** (`strictPort`); `tauri dev` expects it there.

Rust is the newest **stable** (`rust-toolchain.toml`). Keep `tauri-build` at 2.7.1 or newer: older ones put the sidecar in the wrong folder with Cargo 1.100+. On macOS run `rustup target add x86_64-apple-darwin` once, for the universal release build.

### Releases

Releases are signed + notarized + auto-updating and are driven by skills, **not** raw build commands:

- macOS: the `release-macos` skill → `scripts/release-mac.sh` (needs `.env`, see `.env.example` + `docs/RELEASE.md`).
- Windows: the `release-windows` skill → `scripts/release-win.ps1`. Windows is always a **follower** that merges its `windows-x86_64` entry into the *same* GitHub release macOS already created (via `scripts/merge-manifest.mjs`) — never clobber the mac signatures or notes.

A version bump must stay in sync across **`package.json`, `package-lock.json` (two places), `src-tauri/Cargo.toml`, `src-tauri/crates/agent-status-mcp/Cargo.toml`, `src-tauri/Cargo.lock` (both entries), and `src-tauri/tauri.conf.json`** — the release skills handle this.

### Signing key — there is NO password

Full release procedure (macOS leads, Windows follows) is in **[docs/RELEASE.md](docs/RELEASE.md)** — including a `scripts/release-win.ps1` + `/release-windows` skill that automates the Windows side and a manual `.nsis.zip` fallback. The non-obvious facts that bite releases:

The Tauri updater signing key (`~/.tauri/agent-status-updater.key`) is **not password-protected**. Its base64 payload decodes to an `rsign encrypted secret key` header, but that "encrypted" marker is just the minisign/`rsign` format label — the key was generated with an **empty password**. When signing, always pass an empty password:

```bash
# env-var form (for `tauri build`):
export TAURI_SIGNING_PRIVATE_KEY="$(cat ~/.tauri/agent-status-updater.key)"
export TAURI_PRIVATE_KEY_PASSWORD=""
npx tauri build

# explicit CLI form (for signing a single artifact):
npx tauri signer sign -f ~/.tauri/agent-status-updater.key -p "" <file>
```

Never ask for or set a signing password — there isn't one. If a future release hangs on a password prompt or fails with a decryption error using an empty password, the key has changed and this note is stale. The public half embedded in `tauri.conf.json` (`plugins.updater.pubkey`, key id `RWQd3bhFhWatl…`) must match the secret key; the `tauri-plugin-updater` verifies every downloaded update against it and signature checks **cannot be disabled**.

> Build-troubleshooting note: if `tauri build` is invoked with the env vars set but the `.nsis.zip` + `.nsis.zip.sig` updater artifacts still don't appear (only the `.exe`), the bundled signing step silently failed. The `.nsis.zip` is just a **stored** (uncompressed) zip of the NSIS `.exe` with `0o755` perms (see `tauri-bundler/.../updater_bundle.rs::create_zip`), so it can be built and signed manually as a fallback, then the `windows-x86_64` entry in `latest.json` updated to point at it.

## Architecture

**Thin React frontend that only renders; rich Rust backend that does all the work.** All real logic (log parsing, vendor APIs, encryption, throttling, plan ceilings) lives in Rust. The frontend invokes commands and renders whatever snapshot comes back.

```
src/ (React)                         src-tauri/src/ (Rust)
  hooks/useUsage ─── invoke ───────▶ commands/usage.rs ── collect()
  hooks/useTauriCommand              scanner/   logs → UsageSnapshot
  components/Meter,WeekChart,…       vendors/   claude·glm·anthropic·copilot·alibaba·kimi·grok·codex
  renders snapshot  ◀── event ────── encryption/ settings/ state/ storage/
                  "usage-updated"    mcp/       snapshot export + agent registration
                                     tray.rs    menubar icon + dropdown
                                     updater.rs background update check
                                       ▲ lib.rs: background timer loop
                  "update-status" ◀── updater.rs → tray badge + banner + hover
```

When `settings.mcp_enabled` is on, `collect()` also writes a compact
`McpSnapshot` (`mcp::build_mcp_snapshot`) to `agent-snapshot.json` in the app
data dir — a read-only export for AI coding agents. `src-tauri/crates/
agent-status-mcp` is a separate, Tauri-free binary crate (workspace member;
`rust-version = "1.88"` because rmcp 3.x needs it — the main app stays at
1.77) that serves that file as an MCP stdio server (`get_capacity`,
`get_provider_status`). Its serde mirror types must stay in sync with
`src/mcp/mod.rs`. Per-agent registration (commands in `commands/mcp.rs`:
`set_mcp_enabled`, `get_mcp_agents`, `register_mcp_agent`,
`unregister_mcp_agent`) read-modify-writes `~/.claude.json`,
`~/.cursor/mcp.json`, `$CODEX_HOME/config.toml`, `$KIMI_CODE_HOME/config.toml`
(serde_json / toml_edit, preserving everything else). While the window is
hidden the background loop still collects every `MCP_HIDDEN_TICK_SECS` (300)
when the toggle is on, so the snapshot agents read stays fresh. The sidecar is
built by `scripts/build-mcp.mjs` into `src-tauri/binaries/agent-status-mcp-
<triple>` and bundled via `bundle.externalBin` — `npm run tauri …` always runs
it first (`pretauri`), and the release scripts do too (mac universal builds
lipo both arches).

### The snapshot is the single source of truth

`commands::usage::collect()` (in [src-tauri/src/commands/usage.rs](src-tauri/src/commands/usage.rs)) is the heart of the app. Every refresh path funnels through it:

1. Scan local logs off the async runtime via `spawn_blocking` (`scanner::scan_default`) → a base `UsageSnapshot` with **estimated** Claude meters and the cross-provider Sessions list.
2. Optionally overwrite the Claude meters with **live** `/usage` data (`vendors::claude::fetch`).
3. Fetch live GLM / Anthropic / Copilot / Kimi / Grok / Codex vendor status (network, async).
4. Compute `Detection` (which provider tabs to show) and attach the `VendorReport`.
5. Cache the merged snapshot in `AppState` and return it.

`collect()` is invoked from three places and **must stay consistent across all of them**: the `get_usage` command (frontend load + manual refresh), the `reconnect_claude` command, and the background timer loop in [src-tauri/src/lib.rs](src-tauri/src/lib.rs). Each emits a `usage-updated` event the frontend listens for.

### Concurrency & freshness invariants (don't break these)

- **`CollectLock`** (a `tokio::sync::Mutex` in [state/mod.rs](src-tauri/src/state/mod.rs), managed separately from `AppState` because it's held across `.await`) serializes all `collect()` calls. On window open, `refresh_on_open` and the frontend's `get_usage` fire near-simultaneously; without serialization they race the rate-limited live endpoint and emit conflicting estimate-vs-live snapshots.
- **Live `/usage` throttle**: the live Claude endpoint rate-limits hard, so it's fetched at most once per `LIVE_CLAUDE_MIN_SECS` (120s) regardless of the faster log-scan refresh interval. Between fetches, `collect()` serves `live_claude_buckets` (the last *good* live reading). Never fall back to the local estimate mid-stream — the two are on different scales and the meters would visibly flip-flop. The live-data state machine has distinct UI states (`live` / `pending` / `needs_reauth` / `signed_out`) — read the big `if live_claude { … }` block before touching it.
- **Out-of-order snapshots**: `Meta.generatedMs` stamps every snapshot; the frontend (`useUsage`'s `applySnapshot`) drops any snapshot older than what's displayed. Multiple emitters race, so this guard is load-bearing.
- The background loop **only polls while the window is visible** — no vendor API calls when the dropdown is hidden. Two exceptions: when the MCP export (`settings.mcp_enabled`) is on, it also collects every `MCP_HIDDEN_TICK_SECS` while hidden so the snapshot agents read stays fresh; and the **update checker** ([updater.rs](src-tauri/src/updater.rs)) is a separate task that polls the release manifest regardless of visibility (20s after launch, backoff on failure, every 4h after a definitive answer). Do not gate it on the window — that reintroduces the missed-release bug it exists to fix. It caches `UpdateStatus` in `AppState`, badges the tray, and emits `update-status`; the frontend (`useUpdater`) only mirrors that state, and the About tab's manual button goes through the same `check_for_update` path. Results are ordered by issue time (`checkedMs`) so a slow older check can't overwrite a newer one. Skipped in dev builds unless `AGENT_STATUS_UPDATER` is set.

### Sessions come from several log formats, and they disagree

`scanner::scan_roots` takes a `ScanRoots` (one path per provider) and merges session rows from every CLI that keeps a local log — see the table in the `scanner` module doc. The formats are not equivalent, and the differences are load-bearing:

- **Claude** and **Kimi** record per-turn token usage, so their rows are exact. Kimi splits usage across `agents/*/wire.jsonl` (main loop + one file per subagent), each turn recorded exactly once, so summing across agents is correct and summing anything else double-counts.
- **Grok / xAI** records billed spend on `turn_completed` usage objects (`inputTokens` / `outputTokens`, optionally split by `modelUsage`). Bare `_meta.totalTokens` is the context-window size and must not be counted. A session without billed usage reports `—`. Week/5h totals read every session active in the last 7 days; the Sessions list is still capped at `MAX_PROVIDER_ROWS`. Honor `$GROK_HOME` (default `~/.grok`).
- **Codex** records per-turn spend on `event_msg` / `token_count` rows (`last_token_usage`). `total_token_usage` is cumulative — take the last one only when no last-turn figure exists. `turn_context` is authoritative for the model. Subagent rollouts (`source: subagent`) are skipped. Cached/reasoning counts are already inside `input_tokens` / `output_tokens` and must not be added again. Cost is `—` (subscription). Honor `$CODEX_HOME` (default `~/.codex`).
- **Copilot** writes totals only in `session.shutdown`. A running session has none — that's `—`, not zero. Resumed sessions emit several shutdowns: current builds restore cumulative counters (don't sum them), older ones reset to zero (don't take the last), so `scan_copilot` takes the **max**.
- **GLM** and **Alibaba** have no per-session local data at all and never will from a log scan; don't add speculative parsing for them.

Token/cost figures are rendered to strings **in Rust** (`tokensText` / `costText`) because "unavailable" is provider-specific — dollars for Claude, premium requests for Copilot, `—` for a flat-rate plan. The UI must not re-derive them from the numeric fields, which are zero when unknown.

Both new scanners are on the refresh path, so they read only the newest `MAX_PROVIDER_ROWS` sessions per provider and prefilter lines by substring before parsing JSON. Copilot event logs run to megabytes; keep the cheap path cheap.

**The Claude read is incremental.** Those logs dwarf every other local source — a busy week runs to 10 GB — and reading them in full on every tick made each refresh take ~9 s. `scan_default` keeps a process-wide `ScanCache` ([`scanner/claude.rs`](src-tauri/src/scanner/claude.rs)) of how far it got into each file: an unchanged file costs a `stat`, a grown one is read from where the last scan stopped, and a first read is split across up to 8 threads (measured on that 10 GB corpus: ~1 s for the first scan). The result has to be *exactly* what a full read gives, and three rules keep it so — the tests diff the two paths, so a change that breaks one fails loudly:

- Records come back in **file order, lines in order**. The cross-file dedupe and every floating-point sum depend on it; never sort, merge or filter them in the reader.
- A line takes the typed fast path (`UsageLine`) only if it is the plain shape. Anything else — a float token count, an escaped id, a duplicate key, nesting past serde_json's recursion limit — falls through to the original `serde_json::Value` read, which stays the definition of what a line means.
- Only *finished* lines are cached. A trailing line with no `\n` yet is re-read next time, never appended to, and a cached prefix is only continued when the bytes at the start of the file and just before the read position still match (a file rewritten under its name).

One deliberate difference from the old read: a line that isn't valid UTF-8 is skipped on its own. The reader works in bytes and never validates a whole file, so one bad byte — a multi-byte character cut off mid-write — no longer drops every session that shares its log.

`scan_roots` remains a full, stateless scan for tests. Lines are read as bytes everywhere through [`scanner/reader.rs`](src-tauri/src/scanner/reader.rs) — no `String` per line — so don't bring `read_to_string` back on this path. To time a first and a repeat refresh on a real machine: `cargo test --release --lib real_logs_cold_then_warm -- --ignored --nocapture` (with the sidecar and `dist/` staged first, as in CI).

**The other readers remember whole files.** Kimi, Copilot and Codex go through the same `ScanCache`: each log's parse is kept under its length and mtime ([`scanner/memo.rs`](src-tauri/src/scanner/memo.rs)), so an unchanged file costs one `stat` and a finished rollout or event log is never read twice (measured on the same machine: Codex 69 → 3 ms, Copilot 41 → 14 ms, Kimi 56 → 8 ms; a whole repeat refresh ~60 ms). Which folders exist comes from one directory listing each ([`scanner/files.rs`](src-tauri/src/scanner/files.rs)) rather than a glob, which opens and enumerates every folder — the Copilot CLI leaves over a thousand behind that hold no log. Three rules:

- Only memo a read that depends on nothing but the file's bytes. A Codex rollout with no timestamps is stamped with the clock, so it is deliberately not kept.
- Every reader brackets its work with `begin_pass` / `end_pass`, which drops whatever the scan has stopped looking at. A rollout that has left the 7-day window must not stay in memory forever.
- Don't memo *whether a folder holds a log* against the folder's own mtime. On NTFS a directory listing reports a subfolder's mtime stale, so a log arriving in an existing folder would never be seen; the lookup is made every time.

### Estimated vs. live data

Read [docs/RELEASE.md](docs/RELEASE.md) and [docs/DATA-SOURCES.md](docs/DATA-SOURCES.md), but the core distinction: Claude **token usage** is exact (parsed from `~/.claude/projects/**/*.jsonl`), but the **"% left" ceilings** are estimates derived from an editable plan tier (Pro / Max 5× / Max 20×) in `scanner` — there's no public subscription-quota API. Turning on "live Claude" reads the Claude Code OAuth token to show the same numbers `/usage` shows. Costs are derived from hardcoded per-model pricing in `scanner::price()`.

### Vendors

Each `vendors/*.rs` client does a thin network call + pure, unit-tested JSON parsing, and **degrades to an error string instead of panicking** — a bad key or unreachable endpoint must never crash the scan. They return a uniform `VendorStatus { configured, ok, error, primary, secondary, detail }`. GLM/z.ai and Anthropic need an API key; Copilot reads a locally-discovered editor/`gh` token by default but prefers an in-app token from the GitHub **device flow** (`copilot_device_start` / `_poll` / `_cancel`, state held in `AppState::pending_copilot_device`); Kimi reads the Kimi Code CLI's stored OAuth login (`~/.kimi-code/credentials/kimi-code.json`, honoring `KIMI_CODE_HOME`) and **renews it in place**: access tokens live only ~15 min and the CLI refreshes only while running, so `collect()` auto-refreshes an expired-by-clock login via the CLI's own public OAuth client (`kimi::refresh`, throttled by `KIMI_REFRESH_MIN_SECS`) and writes the rotated (single-use) refresh token back to the shared file — race-safe because the CLI re-reads that file before/after its own refresh. Grok does the same against `~/.grok/auth.json` (`GROK_HOME`, `GROK_REFRESH_MIN_SECS`) but **only refreshes a SpaceXAI (`auth.x.ai`) issuer** — never a foreign OIDC entry. SuperGrok billing has no % ceiling; an unrecognized body is an error, not a fake “Grok Build” plan. Codex does the same against `~/.codex/auth.json` (`CODEX_HOME`, `CODEX_REFRESH_MIN_SECS`) using the ChatGPT OAuth client and `GET …/wham/usage`. Sign-in is **in-app OAuth** (authorization-code + PKCE on localhost:1455/1457, same as `codex login`) and does not require the CLI; Settings can optionally `npm i -g @openai/codex` for local session logs. `rate_limit.primary_window` / `secondary_window` map to the 5-hour / weekly lanes, and `additional_rate_limits[]` (e.g. Codex Spark) become extra meter rows. A login that can't be refreshed is surfaced as `auth_expired`.

### Secrets

API keys/tokens are encrypted at rest with **AES-256-GCM + Argon2id** ([encryption/mod.rs](src-tauri/src/encryption/mod.rs)), keyed off the machine UID — so a copied `settings.json` can't be decrypted elsewhere. **Plaintext keys never cross the IPC boundary**: settings are persisted as `Settings` (holds `EncryptedSecret`s), but the frontend only ever receives `SettingsView`, which exposes booleans like `glmKeySet` — never ciphertext or plaintext. Preserve this split when adding any secret.

### Conventions

- **Rust → JS serialization is `camelCase`** (`#[serde(rename_all = "camelCase")]` on every output struct). TS types in [src/types.ts](src/types.ts) must mirror the Rust structs in `scanner` and `vendors`; change them together.
- New backend functionality = a `#[tauri::command]` registered in `lib.rs`'s `invoke_handler!`, exposed to the UI through a typed `useTauriCommand<T>` wrapper composed inside `useUsage`. Don't call `invoke` inline in components.
- All file I/O in `scanner` is synchronous and **must** be called via `spawn_blocking` from async commands.
- Frontend code that may run before the IPC bridge is ready must guard with `isTauriReady()`.
- The same frontend bundle renders three contexts keyed off the window label: the `main` dropdown, the `hover` popover (compact preview, see `tray.rs`), and a `minimal` Overview (compact, window auto-fit). `App.tsx` branches on these.
- `panic = "abort"` is set, so a panic kills the whole app — untrusted JSON (e.g. OAuth `expires_in`) is clamped and arithmetic uses checked/`try_` variants.
- `open_url` is scheme-restricted to http(s) so it can't be abused as a generic process launcher; Windows uses `rundll32 url.dll,FileProtocolHandler` (not `cmd /C start`) to avoid shell metacharacter re-interpretation.

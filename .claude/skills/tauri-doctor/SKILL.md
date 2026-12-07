---
name: tauri-doctor
description: Unstick the agent-status dev build when cargo/tauri fails with "Access is denied" (Os code 5, PermissionDenied) from the Tauri build script, locked exe/sidecar binaries in src-tauri/target or src-tauri/binaries, the app exiting instantly after a good compile (exit 0xffffffff from an orphaned WebView2 holding the app's EBWebView user-data lock, Windows), "Blocking waiting for file lock on build directory", or corrupted artifacts after an interrupted build. Drives scripts/tauri-doctor.ps1 (Windows) or scripts/tauri-doctor.sh (macOS). Use this skill whenever a local dev build (`npm run tauri dev`, `cargo build`/`cargo run`/`cargo check`) fails with file-lock, permission, or instant-exit errors, or the user says the build is stuck, the sidecar is locked, or "fix the tauri/cargo errors" — even if they don't name the skill. Do NOT trigger for release builds (use release-windows/release-macos) or for genuine compile errors in the code.
---

# Tauri Doctor

Fixes the recurring local-dev build failures in this repo, via `scripts/tauri-doctor.ps1` (Windows, invoked from Git Bash as `powershell -NoProfile -ExecutionPolicy Bypass -File ./scripts/tauri-doctor.ps1`) or `scripts/tauri-doctor.sh` (macOS).

## Mental model — why the build locks up

- **Windows locks running exes.** `tauri-build`'s `copy_binaries()` strips the target triple off the staged sidecar and calls `fs::remove_file(dest).unwrap()` before copying it to `target\<profile>\agent-status-mcp.exe` (`tauri-build 2.6.3`, `lib.rs:80`). If a process is running that file, the removal fails with `Os { code: 5, kind: PermissionDenied }` and the build script panics; relinking a running `target\debug\agent-status.exe` fails the same way. It hits **both profiles**: `target\debug` (dev builds, `cargo test`) and `target\release` (`release-win.ps1`, whose preflight names the lockers). Only a process running *out of the build tree* locks anything — a copy running from elsewhere, including the installed app, does not. **macOS never gets this class of error** — Unix lets you replace a running binary's file.
- **The sidecar respawns.** `agent-status-mcp` processes are spawned by MCP clients, not just by the app — OpenCode/T3 sessions have been seen running `target\debug\agent-status-mcp.exe`, Python clients `target\release\agent-status-mcp.exe`. Killing them is safe but they come back while the client lives — expect to re-run the doctor, or stop the MCP client / disable the MCP export in app settings during heavy dev. `npm run install:mcp` points clients at a stable path so they stop locking `target`.
- **Orphaned WebViews break the next launch (Windows).** When the app is force-killed, its `msedgewebview2.exe` children can survive and hold the app's EBWebView user-data lock; the next run then compiles fine but dies instantly with `exit code: 0xffffffff`. The `-WebView` flag matches WebView processes by command line containing the app identifier (`com.dennisrongo.agentstatus`) so Edge/Teams/VS Code WebViews are never touched.
- **Cargo locks are advisory and stale-able.** A killed cargo/rustc can leave the target-dir file lock "held" by a dead process, and an interrupted build can leave half-written artifacts that fail the next link opaquely.

## When to use this skill

- `error: failed to run custom build command` + `PermissionDenied` / `Access is denied` (Os code 5)
- `process didn't exit successfully: target\debug\agent-status.exe (exit code: 0xffffffff)` right after a good compile
- `Blocking waiting for file lock on build directory` with no visible build running
- Weird link errors right after an interrupted/forced-stopped build
- User: "the build is locked again", "fix the tauri errors", "cargo errors when running the app"

Do **not** use it for Rust compile errors, type errors, or test failures — those are code problems; read the error and fix the code.

Do **not** use it for `Is a directory` (os error 21) at the same `tauri-build` panic site either — that is not a lock. Cargo 1.100 (Nov 2026) moved build output to `target/<profile>/build/<pkg>/<hash>/out`, and `tauri-build 2.6.3` finds the target dir three levels above `OUT_DIR`, so it lands in `build/`, where the sidecar's copy target is the `agent-status-mcp` package's own directory. There is no process to kill. The repo pins Rust 1.99.1 (`rust-toolchain.toml`) for this reason, so seeing this means an override or `RUSTUP_TOOLCHAIN` is beating the file — check `rustup show active-toolchain`. Lift the pin only once a `tauri-build` release handles the new layout. On Windows the same bug does not panic — it just copies the sidecar to the wrong folder, so `cargo run` / `tauri dev` cannot find it.

## Workflow (Windows)

1. **Default fix (do this first):**
   ```bash
   powershell -NoProfile -ExecutionPolicy Bypass -File ./scripts/tauri-doctor.ps1 -Verify
   ```
   Kills app/sidecar processes locking `src-tauri/target` or `src-tauri/binaries`, then runs `cargo check --no-default-features` to prove the build is unblocked. Safe: only touches processes whose image is one of this repo's exes or lives under the repo's `src-tauri` tree.

2. **If the app compiles but exits instantly (0xffffffff), or a run was recently force-killed:**
   ```bash
   powershell -NoProfile -ExecutionPolicy Bypass -File ./scripts/tauri-doctor.ps1 -WebView -Verify
   ```
   Stops only the orphaned `msedgewebview2.exe` processes that belong to this app (matched via the `com.dennisrongo.agentstatus` identifier in their command line), releasing the EBWebView user-data lock.

3. **If it reports a cargo file-lock wait or the lock persists** — orphaned toolchain processes:
   ```bash
   powershell -NoProfile -ExecutionPolicy Bypass -File ./scripts/tauri-doctor.ps1 -KillCargo -Verify
   ```
   Also stops every `cargo`/`rustc`/`cargo-clippy`/`rust-analyzer` on the machine (they respawn on next build). Warn the user first if they might have another Rust project building.

4. **If the next build fails with strange link/artifact errors after an interrupted build:**
   ```bash
   powershell -NoProfile -ExecutionPolicy Bypass -File ./scripts/tauri-doctor.ps1 -CleanPackages -Verify
   ```
   Runs `cargo clean -p agent-status -p agent-status-mcp` — clears only this workspace's artifacts; dependency caches survive, so the rebuild is minutes, not an hour.

5. **Preview before killing anything** — `-DryRun` prints exactly what would be stopped:
   ```bash
   powershell -NoProfile -ExecutionPolicy Bypass -File ./scripts/tauri-doctor.ps1 -DryRun -WebView -KillCargo -CleanPackages
   ```

Flags compose; typical escalation is `-Verify` → add `-WebView` / `-KillCargo` → add `-CleanPackages`. A full `cargo clean` (deps included) is the last resort and is deliberately NOT in the script — suggest it manually only after the above fails.

## Workflow (macOS)

The PermissionDenied class doesn't exist on macOS, so the bash script is a lighter equivalent:

```bash
./scripts/tauri-doctor.sh            # kill leftover app/sidecar processes (pgrep -f agent-status)
./scripts/tauri-doctor.sh --clean    # + cargo clean -p the app crates
./scripts/tauri-doctor.sh --verify   # + cargo check afterward
./scripts/tauri-doctor.sh --dry-run  # preview kills
```

Use it when a previous dev run is still alive (single-instance conflict / tray already owned) or for the same corrupted-artifact case. It has no WebView or cargo-lock steps — neither applies there.

## Anti-patterns

- **Don't `rm -rf target` as a first response.** It's a 10+ minute rebuild for what is usually a 5-second process kill.
- **Don't kill processes by PID guesswork.** The script filters by image path/name; hand-rolled `taskkill` on a PID from an old log can hit the wrong process.
- **Don't edit the script to auto-kill MCP clients** (the python/node parents). They're the user's agent sessions — killing them kills real work. Report them instead.
- **Don't use the blanket kill for release builds.** For a `release-win.ps1` build, stop only processes running from `src-tauri\target\release` or `src-tauri\binaries` — its preflight lists them — and leave everything else alone.
- **PowerShell 5.1 reads .ps1 as ANSI without a BOM.** Keep the script pure ASCII (no em dashes / box-drawing chars) or it mis-parses — that bug has bitten once already.

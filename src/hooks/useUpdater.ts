import { useCallback, useEffect, useState } from "react";
import { check as checkForUpdate } from "@tauri-apps/plugin-updater";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

import { isTauriReady } from "../tauriReady";
import type { UpdateStatus } from "../types";

type Phase =
  | "idle"
  | "checking"
  | "uptodate"
  | "available"
  | "downloading"
  | "ready"
  | "error";

interface UpdaterState {
  phase: Phase;
  version: string | null;
  notes: string | null;
  error: string | null;
}

const IDLE: UpdaterState = { phase: "idle", version: null, notes: null, error: null };

function fromStatus(s: UpdateStatus | null): UpdaterState {
  if (!s) return IDLE;
  return s.available
    ? { phase: "available", version: s.version, notes: s.notes, error: null }
    : { phase: "uptodate", version: null, notes: null, error: null };
}

/** Keep whichever status was issued later; ties go to the incoming one. */
function newer(cur: UpdateStatus | null, incoming: UpdateStatus): UpdateStatus {
  return cur && cur.checkedMs > incoming.checkedMs ? cur : incoming;
}

/**
 * Subscribe to the backend's update status without triggering any network
 * call. Reads the cached result on mount (`get_update_status`) and follows the
 * `update-status` event the Rust background checker emits after every check.
 * Both paths are ordered by `checkedMs` so a stale delivery never overwrites a
 * newer one. Lightweight enough for passive surfaces like the tray hover
 * popover. Pass `enabled: false` to skip the subscription entirely.
 */
export function useUpdateStatus(enabled = true): UpdateStatus | null {
  const [status, setStatus] = useState<UpdateStatus | null>(null);

  useEffect(() => {
    if (!enabled || !isTauriReady()) return;
    let cancelled = false;
    let unlisten: (() => void) | undefined;
    (async () => {
      const off = await listen<UpdateStatus>("update-status", (e) => {
        if (!cancelled) setStatus((cur) => newer(cur, e.payload));
      });
      // Cleanup may already have run while we awaited the registration
      // (StrictMode double-mount); release the listener rather than leak it.
      if (cancelled) {
        off();
        return;
      }
      unlisten = off;
      try {
        const cached = await invoke<UpdateStatus | null>("get_update_status");
        if (!cancelled && cached) setStatus((cur) => newer(cur, cached));
      } catch {
        // Bridge not ready or command missing: the event will still arrive.
      }
    })();
    return () => {
      cancelled = true;
      if (unlisten) unlisten();
    };
  }, [enabled]);

  return status;
}

/**
 * Update state for the UI.
 *
 * The actual endpoint polling lives in Rust (`updater::spawn_background`),
 * which retries on failure and runs whether or not a window is open. This hook
 * only mirrors that state: `auto: true` (default) follows the background
 * checker — suitable for the passive banner. `auto: false` does not subscribe
 * and only reflects explicit `check()` calls, surfacing errors and an explicit
 * "up to date" result — suitable for the manual button in About. `check()` asks
 * Rust to check right now (which also badges the tray and notifies every
 * window). `install()` downloads, applies, and relaunches.
 */
export function useUpdater(opts: { auto?: boolean } = {}) {
  const { auto = true } = opts;
  const background = useUpdateStatus(auto);
  const [manual, setManual] = useState<UpdaterState>(IDLE);
  // Local phases (checking / downloading / ready / error) override whatever
  // the background status says, so an in-flight install isn't clobbered by a
  // routine re-check landing mid-download.
  const [local, setLocal] = useState<UpdaterState | null>(null);

  // A fresh background result clears a lingering install error so the banner
  // offers the update again instead of showing "failed" for the process
  // lifetime (the dropdown is hidden/shown, never reloaded).
  useEffect(() => {
    setLocal((l) => (l?.phase === "error" ? null : l));
  }, [background]);

  const state: UpdaterState = local ?? (auto ? fromStatus(background) : manual);

  const check = useCallback(async () => {
    setLocal({ ...IDLE, phase: "checking" });
    try {
      const s = await invoke<UpdateStatus>("check_for_update");
      setManual(fromStatus(s));
      setLocal(null);
    } catch (e) {
      const error = e instanceof Error ? e.message : String(e);
      setLocal({ ...IDLE, phase: "error", error });
    }
  }, []);

  const install = useCallback(async () => {
    const step = (phase: Phase) =>
      setLocal((l) => ({ ...(l ?? IDLE), phase, error: null }));
    try {
      step("downloading");
      // Re-fetch the manifest at click time to get the plugin's `Update`
      // handle; the background check only tells us one exists.
      const update = await checkForUpdate();
      if (!update) {
        // The release is gone or we're already current. Let Rust re-check so
        // the cache, tray badge, and every window agree, then stop overriding.
        try {
          const s = await invoke<UpdateStatus>("check_for_update");
          setManual(fromStatus(s));
        } catch {
          setManual({ ...IDLE, phase: "uptodate" });
        }
        setLocal(null);
        return;
      }
      await update.downloadAndInstall();
      step("ready");
      // Relaunch via our own command, which clears the single-instance lock
      // before spawning the new binary — the plugin's restart races the lock
      // on macOS and the relaunched child silently exits as a "duplicate".
      await invoke("restart_after_update");
    } catch (e) {
      const error = e instanceof Error ? e.message : String(e);
      setLocal((l) => ({ ...(l ?? IDLE), phase: "error", error }));
    }
  }, []);

  /** Drop a local error/phase override and fall back to the mirrored state. */
  const dismiss = useCallback(() => setLocal(null), []);

  return { ...state, check, install, dismiss };
}

import { describe, it, expect, vi, beforeEach } from "vitest";
import { renderHook, act, waitFor } from "@testing-library/react";

import type { UpdateStatus } from "../types";

// Mock the Tauri invoke function so tests don't need the real IPC bridge.
const mockInvoke = vi.fn();
vi.mock("@tauri-apps/api/core", () => ({
  invoke: (...args: unknown[]) => mockInvoke(...args),
}));

// Capture the `update-status` listener so tests can push events from "Rust",
// and count disposals so unmount behaviour is observable.
let emitStatus: ((s: UpdateStatus) => void) | null = null;
const mockUnlisten = vi.fn();
const mockListen = vi.fn(async (_name: string, cb: (e: { payload: UpdateStatus }) => void) => {
  emitStatus = (s) => cb({ payload: s });
  return () => {
    mockUnlisten();
    emitStatus = null;
  };
});
vi.mock("@tauri-apps/api/event", () => ({
  listen: (...args: unknown[]) => (mockListen as unknown as (...a: unknown[]) => unknown)(...args),
}));

// The plugin's `check` is only used at install time now.
const mockCheck = vi.fn();
vi.mock("@tauri-apps/plugin-updater", () => ({
  check: (...args: unknown[]) => mockCheck(...args),
}));

vi.mock("../tauriReady", () => ({ isTauriReady: () => true }));

// Import after mocks are registered.
import { useUpdater, useUpdateStatus } from "./useUpdater";

const AVAILABLE: UpdateStatus = { available: true, version: "9.9.9", notes: "Fixes", checkedMs: 100 };
const UPTODATE: UpdateStatus = { available: false, version: null, notes: null, checkedMs: 100 };

/** Respond to `get_update_status` with `cached`; other commands per `rest`. */
function seedInvoke(cached: UpdateStatus | null, rest: Record<string, unknown | Error> = {}) {
  mockInvoke.mockImplementation(async (cmd: string) => {
    if (cmd === "get_update_status") return cached;
    if (cmd in rest) {
      const v = rest[cmd];
      if (v instanceof Error) throw v;
      return v;
    }
    return undefined;
  });
}

beforeEach(() => {
  vi.clearAllMocks();
  emitStatus = null;
});

describe("useUpdateStatus", () => {
  it("reads the cached status on mount without hitting the endpoint", async () => {
    seedInvoke(AVAILABLE);
    const { result } = renderHook(() => useUpdateStatus());
    await waitFor(() => expect(result.current).toEqual(AVAILABLE));
    expect(mockInvoke).toHaveBeenCalledWith("get_update_status");
    expect(mockCheck).not.toHaveBeenCalled();
  });

  it("follows update-status events from the background checker", async () => {
    seedInvoke(null);
    const { result } = renderHook(() => useUpdateStatus());
    await waitFor(() => expect(mockInvoke).toHaveBeenCalledWith("get_update_status"));
    expect(result.current).toBeNull();
    act(() => emitStatus?.({ ...AVAILABLE, checkedMs: 200 }));
    expect(result.current?.available).toBe(true);
    expect(result.current?.version).toBe("9.9.9");
  });

  it("does not let a stale cached read overwrite a newer event", async () => {
    let resolveCached: (v: UpdateStatus) => void = () => {};
    mockInvoke.mockReturnValue(new Promise<UpdateStatus>((r) => (resolveCached = r)));
    const { result } = renderHook(() => useUpdateStatus());
    await waitFor(() => expect(emitStatus).not.toBeNull());
    act(() => emitStatus?.({ ...UPTODATE, checkedMs: 500 }));
    await act(async () => {
      resolveCached({ ...AVAILABLE, checkedMs: 100 });
    });
    expect(result.current?.available).toBe(false);
  });

  it("drops an out-of-order event older than the current status", async () => {
    seedInvoke(null);
    const { result } = renderHook(() => useUpdateStatus());
    await waitFor(() => expect(emitStatus).not.toBeNull());
    act(() => emitStatus?.({ ...AVAILABLE, checkedMs: 300 }));
    act(() => emitStatus?.({ ...UPTODATE, checkedMs: 200 }));
    expect(result.current?.available).toBe(true);
  });

  it("releases the event listener on unmount", async () => {
    seedInvoke(null);
    const { unmount } = renderHook(() => useUpdateStatus());
    await waitFor(() => expect(emitStatus).not.toBeNull());
    unmount();
    expect(mockUnlisten).toHaveBeenCalledTimes(1);
  });

  it("releases a listener whose registration resolved after unmount", async () => {
    let resolveListen: (off: () => void) => void = () => {};
    mockListen.mockReturnValueOnce(new Promise<() => void>((r) => (resolveListen = r)));
    seedInvoke(null);
    const { unmount } = renderHook(() => useUpdateStatus());
    unmount();
    await act(async () => {
      resolveListen(mockUnlisten);
    });
    expect(mockUnlisten).toHaveBeenCalledTimes(1);
  });

  it("subscribes to nothing when disabled", async () => {
    seedInvoke(AVAILABLE);
    const { result } = renderHook(() => useUpdateStatus(false));
    await act(async () => {});
    expect(mockListen).not.toHaveBeenCalled();
    expect(mockInvoke).not.toHaveBeenCalled();
    expect(result.current).toBeNull();
  });
});

describe("useUpdater (auto)", () => {
  it("shows 'available' from the cached background result", async () => {
    seedInvoke(AVAILABLE);
    const { result } = renderHook(() => useUpdater({ auto: true }));
    await waitFor(() => expect(result.current.phase).toBe("available"));
    expect(result.current.version).toBe("9.9.9");
    expect(result.current.notes).toBe("Fixes");
  });

  it("is idle until Rust has an answer, then up to date", async () => {
    seedInvoke(null);
    const { result } = renderHook(() => useUpdater({ auto: true }));
    await waitFor(() => expect(emitStatus).not.toBeNull());
    expect(result.current.phase).toBe("idle");
    act(() => emitStatus?.(UPTODATE));
    expect(result.current.phase).toBe("uptodate");
  });

  it("check() reflects the fresh result through the mirrored status", async () => {
    seedInvoke(AVAILABLE, { check_for_update: { ...UPTODATE, checkedMs: 900 } });
    const { result } = renderHook(() => useUpdater({ auto: true }));
    await waitFor(() => expect(result.current.phase).toBe("available"));
    await act(async () => {
      const p = result.current.check();
      // Rust applies the result and broadcasts it before the command returns.
      emitStatus?.({ ...UPTODATE, checkedMs: 900 });
      await p;
    });
    expect(result.current.phase).toBe("uptodate");
  });

  it("install: fetches the Update handle, installs, and relaunches via restart_after_update", async () => {
    seedInvoke(AVAILABLE);
    const downloadAndInstall = vi.fn().mockResolvedValue(undefined);
    mockCheck.mockResolvedValue({ version: "9.9.9", downloadAndInstall });
    const { result } = renderHook(() => useUpdater({ auto: true }));
    await waitFor(() => expect(result.current.phase).toBe("available"));
    await act(async () => {
      await result.current.install();
    });
    expect(downloadAndInstall).toHaveBeenCalled();
    expect(mockInvoke).toHaveBeenCalledWith("restart_after_update");
    expect(result.current.phase).toBe("ready");
  });

  it("install: a background re-check landing mid-install does not clobber the phase", async () => {
    seedInvoke(AVAILABLE);
    let finish: () => void = () => {};
    mockCheck.mockResolvedValue({
      version: "9.9.9",
      downloadAndInstall: () => new Promise<void>((r) => (finish = r)),
    });
    const { result } = renderHook(() => useUpdater({ auto: true }));
    await waitFor(() => expect(result.current.phase).toBe("available"));
    let installing: Promise<void> = Promise.resolve();
    act(() => {
      installing = result.current.install();
    });
    await waitFor(() => expect(result.current.phase).toBe("downloading"));
    act(() => emitStatus?.({ ...AVAILABLE, checkedMs: 900 }));
    expect(result.current.phase).toBe("downloading");
    await act(async () => {
      finish();
      await installing;
    });
    expect(result.current.phase).toBe("ready");
  });

  it("install: when the release is gone, re-checks via Rust so the banner clears", async () => {
    seedInvoke(AVAILABLE, { check_for_update: { ...UPTODATE, checkedMs: 900 } });
    mockCheck.mockResolvedValue(null);
    const { result } = renderHook(() => useUpdater({ auto: true }));
    await waitFor(() => expect(result.current.phase).toBe("available"));
    await act(async () => {
      const p = result.current.install();
      emitStatus?.({ ...UPTODATE, checkedMs: 900 });
      await p;
    });
    expect(mockInvoke).toHaveBeenCalledWith("check_for_update");
    expect(mockInvoke).not.toHaveBeenCalledWith("restart_after_update");
    expect(result.current.phase).toBe("uptodate");
  });

  it("install: a failed download surfaces as an error with the message", async () => {
    seedInvoke(AVAILABLE);
    mockCheck.mockResolvedValue({
      version: "9.9.9",
      downloadAndInstall: vi.fn().mockRejectedValue(new Error("signature mismatch")),
    });
    const { result } = renderHook(() => useUpdater({ auto: true }));
    await waitFor(() => expect(result.current.phase).toBe("available"));
    await act(async () => {
      await result.current.install();
    });
    expect(result.current.phase).toBe("error");
    expect(result.current.error).toBe("signature mismatch");
    expect(mockInvoke).not.toHaveBeenCalledWith("restart_after_update");
  });

  it("install: the next background result clears a lingering error", async () => {
    seedInvoke(AVAILABLE);
    mockCheck.mockResolvedValue({
      version: "9.9.9",
      downloadAndInstall: vi.fn().mockRejectedValue(new Error("offline")),
    });
    const { result } = renderHook(() => useUpdater({ auto: true }));
    await waitFor(() => expect(result.current.phase).toBe("available"));
    await act(async () => {
      await result.current.install();
    });
    expect(result.current.phase).toBe("error");
    act(() => emitStatus?.({ ...AVAILABLE, checkedMs: 900 }));
    expect(result.current.phase).toBe("available");
  });

  it("install() keeps a stable identity across background events", async () => {
    seedInvoke(AVAILABLE);
    const { result } = renderHook(() => useUpdater({ auto: true }));
    await waitFor(() => expect(result.current.phase).toBe("available"));
    const first = result.current.install;
    act(() => emitStatus?.({ ...AVAILABLE, checkedMs: 900 }));
    expect(result.current.install).toBe(first);
  });
});

describe("useUpdater (manual)", () => {
  it("does not subscribe and stays idle until check() is called", async () => {
    seedInvoke(AVAILABLE, { check_for_update: UPTODATE });
    const { result } = renderHook(() => useUpdater({ auto: false }));
    await act(async () => {});
    expect(mockListen).not.toHaveBeenCalled();
    expect(mockInvoke).not.toHaveBeenCalledWith("get_update_status");
    expect(result.current.phase).toBe("idle");
    await act(async () => {
      await result.current.check();
    });
    expect(mockInvoke).toHaveBeenCalledWith("check_for_update");
    expect(result.current.phase).toBe("uptodate");
  });

  it("check() reports an available update with its version", async () => {
    seedInvoke(null, { check_for_update: AVAILABLE });
    const { result } = renderHook(() => useUpdater({ auto: false }));
    await act(async () => {
      await result.current.check();
    });
    expect(result.current.phase).toBe("available");
    expect(result.current.version).toBe("9.9.9");
  });

  it("surfaces a failed check as an error", async () => {
    seedInvoke(null, { check_for_update: new Error("offline") });
    const { result } = renderHook(() => useUpdater({ auto: false }));
    await act(async () => {
      await result.current.check();
    });
    expect(result.current.phase).toBe("error");
    expect(result.current.error).toBe("offline");
  });
});

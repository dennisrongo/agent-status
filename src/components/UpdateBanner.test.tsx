import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen, fireEvent } from "@testing-library/react";

// Mock useUpdater so we can control the phase without real Tauri IPC.
const baseline = () => ({
  phase: "idle" as string,
  version: null as string | null,
  notes: null as string | null,
  error: null as string | null,
  check: vi.fn(),
  install: vi.fn(),
  dismiss: vi.fn(),
});
let mockState = baseline();
vi.mock("../hooks/useUpdater", () => ({
  useUpdater: () => mockState,
}));

import { UpdateBanner } from "./UpdateBanner";

beforeEach(() => {
  mockState = baseline();
});

describe("UpdateBanner", () => {
  it.each(["idle", "checking", "uptodate"])("renders nothing when phase is %s", (phase) => {
    mockState.phase = phase;
    const { container } = render(<UpdateBanner />);
    expect(container.innerHTML).toBe("");
  });

  it("shows 'Update available' with the version and an install button", () => {
    mockState.phase = "available";
    mockState.version = "1.2.3";
    render(<UpdateBanner />);
    expect(screen.getByText(/Update available/)).toBeInTheDocument();
    expect(screen.getByText(/v1\.2\.3/)).toBeInTheDocument();
    const btn = screen.getByRole("button", { name: "Update & restart" });
    expect(btn).toBeEnabled();
    fireEvent.click(btn);
    expect(mockState.install).toHaveBeenCalledTimes(1);
  });

  it("omits the version suffix when none is known", () => {
    mockState.phase = "available";
    render(<UpdateBanner />);
    expect(screen.getByText("Update available")).toBeInTheDocument();
  });

  it("disables the button while downloading and while restarting", () => {
    mockState.phase = "downloading";
    mockState.version = "1.2.3";
    mockState.notes = "Big release";
    const { rerender } = render(<UpdateBanner />);
    expect(screen.getByRole("button", { name: "Downloading…" })).toBeDisabled();
    expect(screen.getByText(/Installing/)).toBeInTheDocument();
    expect(screen.queryByText("Big release")).not.toBeInTheDocument();

    mockState.phase = "ready";
    rerender(<UpdateBanner />);
    expect(screen.getByRole("button", { name: "Restarting…" })).toBeDisabled();
  });

  it("shows the error message with a Retry button that re-runs install", () => {
    mockState.phase = "error";
    mockState.error = "network timeout";
    render(<UpdateBanner />);
    expect(screen.getByText(/Update failed/)).toBeInTheDocument();
    expect(screen.getByText(/network timeout/)).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(mockState.install).toHaveBeenCalledTimes(1);
  });
});

describe("UpdateBanner release notes", () => {
  it("shows the first non-empty line of the notes as a headline", () => {
    mockState.phase = "available";
    mockState.version = "1.2.3";
    mockState.notes = "## What's new\n\n- Faster scans\n- Bug fixes";
    render(<UpdateBanner />);
    expect(screen.getByText("What's new")).toBeInTheDocument();
    expect(screen.queryByText(/Faster scans/)).not.toBeInTheDocument();
  });

  it.each([null, "", "   \n\t\n"])("renders no headline for notes %j", (notes) => {
    mockState.phase = "available";
    mockState.notes = notes;
    const { container } = render(<UpdateBanner />);
    expect(container.querySelector(".update-notes")).toBeNull();
  });
});

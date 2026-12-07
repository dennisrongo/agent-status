import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";

import { ResetText } from "./ResetText";
import { tileLabel } from "../format";
import { useUpdateStatus } from "../hooks/useUpdater";
import { fitWindowHeight } from "../platform";
import { isTauriReady } from "../tauriReady";
import type { TooltipProvider, UsageSnapshot, VendorStatus } from "../types";

// Must match HOVER_WIDTH in tray.rs — Rust anchors the window's right edge to
// the tray icon, so the width has to stay fixed while we fit the height here.
const WIDTH = 300;

/**
 * Compact preview of one provider's usage, shown in its own borderless window
 * when the cursor hovers the tray icon. Listens for the same `usage-updated`
 * broadcast the main window uses, plus a `hover-provider` event that tells it
 * which provider (Anthropic, Z.ai, GitHub, Alibaba, Moonshot, xAI, or Codex) to show. Fits its window to the rendered
 * content so spacing is controlled by CSS rather than the OS tooltip.
 */
export function HoverPopover() {
  const [snapshot, setSnapshot] = useState<UsageSnapshot | null>(null);
  const [provider, setProvider] = useState<TooltipProvider>("claude");
  // Mirrors the Rust background update check so a pending release is visible
  // on a mere hover, before the user ever opens the dropdown.
  const update = useUpdateStatus();
  const lastGenMs = useRef(-1);
  const rootRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!isTauriReady()) return;
    const unlisteners: (() => void)[] = [];
    (async () => {
      unlisteners.push(
        await listen<UsageSnapshot>("usage-updated", (e) => {
          // Drop out-of-order deliveries (several emitters can race), same guard
          // the main window uses.
          const gen = e.payload.meta.generatedMs ?? 0;
          if (gen < lastGenMs.current) return;
          lastGenMs.current = gen;
          setSnapshot(e.payload);
        }),
      );
      unlisteners.push(
        await listen<TooltipProvider>("hover-provider", (e) => {
          if (e.payload === "claude" || e.payload === "glm" || e.payload === "copilot" || e.payload === "alibaba" || e.payload === "kimi" || e.payload === "grok" || e.payload === "codex" || e.payload === "cursor")
            setProvider(e.payload);
        }),
      );
    })();
    return () => {
      for (const u of unlisteners) u();
    };
  }, []);

  // Fit the window to the card's natural height (it varies by provider and
  // state), so there's never dead space below the content. On macOS the window
  // is top-anchored under the icon and grows downward; on Windows fitWindowHeight
  // keeps the bottom edge pinned above the taskbar so it grows upward.
  useLayoutEffect(() => {
    if (!isTauriReady() || !rootRef.current) return;
    const height = Math.max(60, Math.ceil(rootRef.current.offsetHeight));
    fitWindowHeight(getCurrentWindow(), WIDTH, height).catch(() => {});
  }, [snapshot, provider, update]);

  return (
    <div className="hover-pop" ref={rootRef}>
      <HoverContent snapshot={snapshot} provider={provider} />
      {update?.available && (
        <div className="update-pill hp-update" role="status">
          <span className="hp-update-dot" />
          <span>
            Update available{update.version ? ` · v${update.version}` : ""}
          </span>
          <span className="hp-update-hint">click icon to install</span>
        </div>
      )}
    </div>
  );
}

function HoverContent({
  snapshot,
  provider,
}: {
  snapshot: UsageSnapshot | null;
  provider: TooltipProvider;
}) {
  if (!snapshot) {
    return <div className="hp-status">Reading usage…</div>;
  }
  if (provider === "glm")
    return (
      <VendorMeters
        vendor={snapshot.vendor?.glm}
        srcLabel="Z.ai"
        setupHint="Add a Z.ai API key in the app to see quota."
        errorLead="Couldn’t reach Z.ai"
      />
    );
  if (provider === "copilot")
    return (
      <VendorMeters
        vendor={snapshot.vendor?.copilot}
        srcLabel="GitHub"
        setupHint="Connect GitHub in the app to see quota."
        errorLead="Couldn't read GitHub usage"
      />
    );
  if (provider === "alibaba")
    return (
      <VendorMeters
        vendor={snapshot.vendor?.alibaba}
        srcLabel="Alibaba"
        setupHint="Install the Bailian CLI (bl) to see usage."
        errorLead="Couldn't read Alibaba usage"
      />
    );
  if (provider === "kimi")
    return (
      <VendorMeters
        vendor={snapshot.vendor?.kimi}
        srcLabel="Moonshot"
        setupHint="Sign in to Kimi Code (kimi login) to see quota."
        errorLead="Couldn't read Moonshot usage"
      />
    );
  if (provider === "grok") {
    const gw = snapshot.grokWeek;
    const vendor = snapshot.vendor?.grok;
    const hasMeter = Boolean(vendor?.detail.some((d) => d.pct != null));
    const hasLocal = Boolean(gw && gw.sessions > 0);
    const live = Boolean(vendor?.configured && vendor.ok);
    const expired = Boolean(vendor?.authExpired);
    const meters = (
      <VendorMeters
        vendor={vendor}
        srcLabel="xAI"
        setupHint="Sign in to xAI (grok login) to see quota."
        errorLead="Couldn't read xAI usage"
      />
    );
    if (hasMeter) return meters;
    if (gw && hasLocal) {
      return (
        <>
          <Head src={live ? "live · xAI" : "xAI"} />
          {expired && (
            <div className="hp-status warn">xAI login expired — reconnect in the app.</div>
          )}
          <div className="hp-rows">
            <div className="hp-kv">
              <span className="hp-kv-label">Last 5 hours</span>
              <span className="hp-kv-val">{gw.sessionTokens}</span>
            </div>
            <div className="hp-kv">
              <span className="hp-kv-label">7-day tokens</span>
              <span className="hp-kv-val">{gw.weekTokens}</span>
            </div>
            <div className="hp-kv">
              <span className="hp-kv-label">sessions</span>
              <span className="hp-kv-val">{gw.sessions}</span>
            </div>
          </div>
        </>
      );
    }
    if (live) return meters;
    if (expired) {
      return (
        <>
          <Head src="xAI" />
          <div className="hp-status warn">xAI login expired — reconnect in the app.</div>
        </>
      );
    }
    return (
      <>
        <Head src="xAI" />
        <div className="hp-status">Sign in to xAI (grok login) to see usage.</div>
      </>
    );
  }
  if (provider === "codex") {
    const cw = snapshot.codexWeek;
    const vendor = snapshot.vendor?.codex;
    const liveWindows = vendor?.detail.filter((d) => d.pct != null) ?? [];
    const localWindows = cw?.windows?.filter((d) => d.pct != null) ?? [];
    const windows = liveWindows.length > 0 ? liveWindows : localWindows;
    const hasLocal = Boolean(cw && cw.sessions > 0);
    const live = Boolean(vendor?.configured && vendor.ok);
    const expired = Boolean(vendor?.authExpired);
    const meters = (
      <VendorMeters
        vendor={vendor}
        srcLabel="Codex"
        setupHint="Sign in to Codex (codex login) to see quota."
        errorLead="Couldn't read Codex usage"
      />
    );
    if (liveWindows.length > 0) return meters;
    if (windows.length > 0) {
      return (
        <>
          <Head src="Codex" />
          {expired && (
            <div className="hp-status warn">Codex login expired — reconnect in the app.</div>
          )}
          <div className="hp-rows">
            {windows.map((d, i) => (
              <MeterRow
                key={`${d.label}-${i}`}
                status={d.status ?? "ok"}
                label={d.label}
                aux={<ResetText value={d.value} />}
                pct={d.pct ?? 0}
              />
            ))}
          </div>
        </>
      );
    }
    if (cw && hasLocal) {
      return (
        <>
          <Head src={live ? "live · Codex" : "Codex"} />
          {expired && (
            <div className="hp-status warn">Codex login expired — reconnect in the app.</div>
          )}
          <div className="hp-rows">
            <div className="hp-kv">
              <span className="hp-kv-label">Last 5 hours</span>
              <span className="hp-kv-val">{cw.sessionTokens}</span>
            </div>
            <div className="hp-kv">
              <span className="hp-kv-label">7-day tokens</span>
              <span className="hp-kv-val">{cw.weekTokens}</span>
            </div>
            <div className="hp-kv">
              <span className="hp-kv-label">sessions</span>
              <span className="hp-kv-val">{cw.sessions}</span>
            </div>
          </div>
        </>
      );
    }
    if (live) return meters;
    if (expired) {
      return (
        <>
          <Head src="Codex" />
          <div className="hp-status warn">Codex login expired — reconnect in the app.</div>
        </>
      );
    }
    return (
      <>
        <Head src="Codex" />
        <div className="hp-status">Sign in to Codex (codex login) to see usage.</div>
      </>
    );
  }
  if (provider === "cursor")
    return (
      <VendorMeters
        vendor={snapshot.vendor?.cursor}
        srcLabel="Cursor"
        setupHint="Add a Cursor User API Key (crsr_…) in the app to see usage."
        errorLead="Couldn’t reach Cursor"
      />
    );
  return <ClaudeContent snapshot={snapshot} />;
}

function ClaudeContent({ snapshot }: { snapshot: UsageSnapshot }) {
  const { limits, detection } = snapshot;

  // A present, non-expired Claude login is required to show any Claude usage
  // (the local estimate included) — without it, show only a connect / reconnect
  // line, never the stats, mirroring the main window. Default to "connected" if
  // a snapshot ever lacks detection so a valid reading isn't blanked.
  const claudeConnected = detection
    ? detection.claudeSignedIn && !detection.claudeExpired
    : true;
  if (!claudeConnected) {
    const expired = detection?.claudeExpired ?? false;
    return (
      <>
        <Head src="Anthropic" />
        <div className={`hp-status${expired ? " warn" : ""}`}>
          {expired
            ? "Anthropic login expired — reconnect in the app."
            : "Connect Anthropic in the app to see usage."}
        </div>
      </>
    );
  }

  const source = limits.live ? "live · Anthropic" : `${limits.planLabel} plan · est.`;
  return (
    <>
      <Head src={source} />
      {limits.buckets.length > 0 ? (
        <div className="hp-rows">
          {limits.buckets.slice(0, 3).map((b) => (
            <MeterRow
              key={b.name}
              status={b.status}
              label={tileLabel(b.name)}
              aux={<ResetText value={b.reset} />}
              pct={b.usedPct}
            />
          ))}
        </div>
      ) : (
        <div className="hp-status">
          {limits.pending ? "Reading live Anthropic usage…" : "No usage data yet."}
        </div>
      )}
    </>
  );
}

/**
 * One quota meter: a status dot, label, faint right-aligned aux text, the
 * percent, and a progress bar below. Shared by Claude buckets and GLM quota
 * windows so both providers render identically.
 */
function MeterRow({
  status,
  label,
  aux,
  pct,
}: {
  status: "ok" | "warn" | "danger";
  label: string;
  aux: ReactNode;
  pct: number;
}) {
  return (
    <div className="hp-row">
      <div className="hp-line">
        <span className={`hp-dot ${status}`} />
        <span className="hp-label">{label}</span>
        <span className="hp-reset">{aux}</span>
        <span className="hp-pct">{pct}%</span>
      </div>
      <div className="track">
        <div className={`fill ${status}`} style={{ width: `${pct}%` }} />
      </div>
    </div>
  );
}

/**
 * Live usage for an API-key vendor (GLM, Copilot). Each quota window renders as
 * a MeterRow — same status dot + bar as Claude's buckets — while non-metered
 * facts (plan, reset date) fall back to a plain key/value line.
 */
function VendorMeters({
  vendor,
  srcLabel,
  setupHint,
  errorLead,
}: {
  vendor: VendorStatus | undefined;
  srcLabel: string;
  setupHint: string;
  errorLead: string;
}) {
  const live = Boolean(vendor?.configured && vendor.ok);

  return (
    <>
      <Head src={live ? `live · ${srcLabel}` : srcLabel} />
      {!vendor || !vendor.configured ? (
        <div className="hp-status">{setupHint}</div>
      ) : !vendor.ok ? (
        <div className="hp-status warn">
          {errorLead}
          {vendor.error ? `: ${vendor.error}` : ""}.
        </div>
      ) : (
        <div className="hp-rows">
          {vendor.detail.map((d, i) =>
            d.pct != null ? (
              <MeterRow
                key={`${d.label}-${i}`}
                status={d.status ?? "ok"}
                label={d.label}
                aux={<ResetText value={d.value} />}
                pct={d.pct}
              />
            ) : (
              <div className="hp-kv" key={`${d.label}-${i}`}>
                <span className="hp-kv-label">{d.label}</span>
                <span className="hp-kv-val">{d.value}</span>
              </div>
            ),
          )}
        </div>
      )}
    </>
  );
}

function Head({ src }: { src: string }) {
  return (
    <div className="hp-head">
      <span className="hp-title">Agent Usage</span>
      <span className="hp-src">{src}</span>
    </div>
  );
}

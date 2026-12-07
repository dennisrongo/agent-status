import { useCallback, useLayoutEffect, useState, type MouseEvent as ReactMouseEvent } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";

import { About } from "./components/About";
import { ResetText } from "./components/ResetText";
import { RingGauge } from "./components/RingGauge";
import { Settings } from "./components/Settings";
import { UpdateBanner } from "./components/UpdateBanner";
import { WeekChart } from "./components/WeekChart";
import { useUsage } from "./hooks/useUsage";
import { useAutoRotate } from "./hooks/useAutoRotate";
import { fitWindowHeight, isWindows } from "./platform";
import { isTauriReady } from "./tauriReady";
import { generatedLabel, tileLabel } from "./format";
import type { CodexWeek, CursorWeek, Glm, GlmWeek, GrokWeek, PlanKey, VendorKeyVal, VendorStatus } from "./types";

type Tab = "overview" | "sessions" | "providers" | "settings" | "about";

// Full window height from tauri.conf.json. Minimal view shrinks below this to
// fit the headline stats; everything else uses the full height.
const FULL_HEIGHT = 660;
const WINDOW_WIDTH = 440;

const PLANS: { key: PlanKey; label: string }[] = [
  { key: "pro", label: "Pro" },
  { key: "max5x", label: "Max 5×" },
  { key: "max20x", label: "Max 20×" },
];

export default function App() {
  const {
    snapshot,
    settings,
    setPlan,
    setApiKey,
    clearApiKey,
    setGlmEndpoint,
    setRefreshSecs,
    setLiveClaude,
    setLaunchOnStartup,
    setMinimalView,
    setTooltipProvider,
    setWindowMode,
    setHiddenProviders,
    setAutoRotate,
    setRotateSecs,
    setMcpEnabled,
    getMcpAgents,
    registerMcpAgent,
    unregisterMcpAgent,
    reloadSettings,
    connectCopilotStart,
    copilotPoll,
    copilotCancel,
    disconnectCopilot,
    refresh,
    claudeLoginStart,
    claudeLoginFinish,
    claudeLoginCancel,
    claudeLoginBusy,
    claudeLoginError,
    claudeSignOut,
    claudeSignOutError,
    bailianStatus,
    installBailian,
    bailianInstallBusy,
    bailianInstallError,
    loginBailian,
    bailianLoginBusy,
    bailianLoginError,
    logoutBailian,
    bailianLogoutBusy,
    bailianLogoutError,
    setBailianOpenApi,
    bailianSetOpenApiBusy,
    bailianSetOpenApiError,
    kimiStatus,
    loginKimi,
    kimiLoginBusy,
    kimiLoginError,
    logoutKimi,
    kimiLogoutBusy,
    kimiLogoutError,
    grokStatus,
    installGrok,
    grokInstallBusy,
    grokInstallError,
    loginGrok,
    grokLoginBusy,
    grokLoginError,
    logoutGrok,
    grokLogoutBusy,
    grokLogoutError,
    codexStatus,
    installCodex,
    codexInstallBusy,
    codexInstallError,
    loginCodex,
    cancelCodexLogin,
    codexLoginBusy,
    codexLoginError,
    logoutCodex,
    codexLogoutBusy,
    codexLogoutError,
    isLoading,
    error,
    keyError,
  } = useUsage();
  const [tab, setTab] = useState<Tab>("overview");
  const [provider, setProvider] = useState<"claude" | "glm" | "copilot" | "alibaba" | "kimi" | "grok" | "codex" | "cursor">("claude");
  const plan: PlanKey = settings?.plan ?? "max5x";
  // Minimal view only trims the Overview; other tabs always show full content.
  const minimal = (settings?.minimalView ?? false) && tab === "overview";
  const floating = settings?.windowMode === "float";

  // In float mode the header is a drag handle that moves the whole window.
  // `startDragging()` hands the pointer to the OS's native window-drag loop
  // (macOS performWindowDragWithEvent / Win32 WM_NCLBUTTONDOWN), which tracks
  // the move across every monitor at the system level — no per-frame JS, so it
  // stays smooth and never drops mid-drag. Interactive controls in the header
  // (plan select, refresh button) are excluded so they still receive clicks.
  const startWindowDrag = useCallback(
    (e: ReactMouseEvent<HTMLElement>) => {
      if (!floating) return;
      if ((e.target as HTMLElement).closest("button, select, input, a")) return;
      e.preventDefault();
      void getCurrentWindow().startDragging();
    },
    [floating],
  );

  // Fit the window to its content in minimal view (no scrollbar, no dead
  // space); restore the full height otherwise. macOS is anchored top-under-tray
  // so resizing grows/shrinks downward; on Windows fitWindowHeight keeps the
  // bottom edge pinned above the taskbar instead. useLayoutEffect (not
  // useEffect) so the resize is dispatched in the same frame the view changes —
  // switching feels instant instead of lagging a paint behind.
  useLayoutEffect(() => {
    if (!isTauriReady()) return;
    const win = getCurrentWindow();
    const root = document.querySelector<HTMLElement>(".widget");
    const body = document.querySelector<HTMLElement>(".body");
    const panel = body?.firstElementChild as HTMLElement | null;
    if (!minimal || !root || !body || !panel) {
      fitWindowHeight(win, WINDOW_WIDTH, FULL_HEIGHT, floating).catch(() => {});
      return;
    }
    // Fit to the panel's own height. NB: not body.scrollHeight — that clamps to
    // the viewport when content underflows, so it can never shrink the window
    // (and the buffer would make it creep upward each refresh). The panel's
    // height is set by its content at the fixed window width, so it's stable —
    // which is also why the fixed BREATHING_ROOM below can't accumulate.
    const cs = getComputedStyle(body);
    const bodyPad = parseFloat(cs.paddingTop) + parseFloat(cs.paddingBottom);
    const nonBodyChrome = root.offsetHeight - body.offsetHeight;
    // Windows clips a sub-pixel row in the borderless content (and minimal hides
    // overflow, so a shortfall isn't scrollable); a little slack avoids it. macOS
    // fit the content exactly and looked right, so leave it unchanged there.
    const BREATHING_ROOM = isWindows ? 10 : 0;
    const natural = nonBodyChrome + panel.offsetHeight + bodyPad + BREATHING_ROOM;
    const height = Math.min(FULL_HEIGHT, Math.max(200, Math.ceil(natural)));
    fitWindowHeight(win, WINDOW_WIDTH, height, floating).catch(() => {});
  }, [minimal, provider, tab, snapshot, floating]);

  // Provider-tab visibility is computed from detection + the hidden-providers
  // setting. Computed before the snapshot guard so the auto-rotate effect (a
  // hook) is always called in the same order — Rules of Hooks.
  const showClaude = snapshot?.detection?.claude ?? true;
  const showGlm = snapshot?.detection?.glm ?? true;
  const showCopilot = snapshot?.detection?.copilot ?? false;
  const showAlibaba = snapshot?.detection?.alibaba ?? false;
  const showKimi = snapshot?.detection?.kimi ?? false;
  const showGrok = snapshot?.detection?.grok ?? false;
  const showCodex = snapshot?.detection?.codex ?? false;
  const showCursor = snapshot?.detection?.cursor ?? false;
  const hidden = new Set(settings?.hiddenProviders ?? []);
  const available: ("claude" | "glm" | "copilot" | "alibaba" | "kimi" | "grok" | "codex" | "cursor")[] = [
    ...(showClaude ? (["claude"] as const) : []),
    ...(showGlm ? (["glm"] as const) : []),
    ...(showCopilot ? (["copilot"] as const) : []),
    ...(showAlibaba ? (["alibaba"] as const) : []),
    ...(showKimi ? (["kimi"] as const) : []),
    ...(showGrok ? (["grok"] as const) : []),
    ...(showCodex ? (["codex"] as const) : []),
    ...(showCursor ? (["cursor"] as const) : []),
  ];
  const visible = available.filter((p) => !hidden.has(p));
  const providerTabs: ("claude" | "glm" | "copilot" | "alibaba" | "kimi" | "grok" | "codex" | "cursor")[] = visible.length
    ? visible
    : available.length
      ? available
      : ["claude", "glm"];
  const allHidden = available.length > 0 && visible.length === 0;
  const eff = providerTabs.includes(provider) ? provider : providerTabs[0];

  // Auto-rotate: cycle through visible provider tabs on a timer so the user
  // can glance at each provider's numbers without clicking.
  const autoRotate = (settings?.autoRotate ?? false) && tab === "overview" && providerTabs.length > 1;
  const rotateMs = (settings?.rotateSecs ?? 10) * 1000;

  useAutoRotate(autoRotate, rotateMs, providerTabs, setProvider);

  if (!snapshot) {
    return (
      <main className="widget">
        {error ? (
          <div className="empty">
            <p className="err">Couldn’t read usage: {error}</p>
          </div>
        ) : (
          // First snapshot is still being assembled (local log scan + live
          // provider fetches). Show a branded boot screen — spinning logo arc,
          // the provider dots pulsing in sequence, and shimmering
          // placeholders for the stats about to land — instead of a bare line
          // of text.
          <div className="boot">
            <span className="boot-mark" aria-hidden="true">
              <svg viewBox="0 0 24 24" fill="none">
                <circle cx="12" cy="12" r="7.5" stroke="oklch(36% 0.04 220)" strokeWidth="3" />
                <circle
                  className="boot-arc"
                  cx="12" cy="12" r="7.5" fill="none"
                  stroke="oklch(82% 0.13 200)" strokeWidth="3" strokeLinecap="round"
                  strokeDasharray="12 35" pathLength="47"
                />
                <circle cx="12" cy="12" r="2.1" fill="oklch(82% 0.13 200)" />
              </svg>
            </span>
            <h2 className="boot-title">Warming up</h2>
            <p className="boot-sub">reading local logs · connecting to providers</p>
            <div className="boot-provs" aria-hidden="true">
              <span className="boot-dot claude" />
              <span className="boot-dot glm" />
              <span className="boot-dot copilot" />
              <span className="boot-dot alibaba" />
              <span className="boot-dot kimi" />
              <span className="boot-dot grok" />
              <span className="boot-dot codex" />
              <span className="boot-dot cursor" />
            </div>
            <div className="boot-skel" aria-hidden="true">
              <div className="skel-kpis">
                <span className="sk" />
                <span className="sk" />
                <span className="sk" />
              </div>
              <span className="sk skel-line" />
              <span className="sk skel-line short" />
            </div>
          </div>
        )}
      </main>
    );
  }

  const { meta, limits, week, models, sessions, providers, glm, kpi } = snapshot;
  const glmWeek = snapshot.glmWeek;
  const grokWeek = snapshot.grokWeek;
  const codexWeek = snapshot.codexWeek;
  const cursorWeek = snapshot.cursorWeek;

  // A present, non-expired Claude Code login is required to show ANY Claude
  // usage now — the local estimate included. Without it (signed out or expired)
  // the Overview shows a connect/reconnect prompt instead of stats. Detection
  // reflects the login independent of the live toggle, so this also subsumes the
  // live-mode signed-out / needs-reauth states the backend flags. Default to
  // "connected" if a snapshot ever lacks detection, so we never blank a valid
  // reading on missing data.
  const claudeExpired = snapshot.detection?.claudeExpired ?? false;
  const claudeConnected = snapshot.detection
    ? snapshot.detection.claudeSignedIn && !claudeExpired
    : true;
  // Anthropic's local-log totals row for the Providers tab.
  const claudeProv = providers.find((p) => p.name === "Anthropic") ?? providers[0];

  return (
    <main className="widget">
      <header
        className={`head${floating ? " float-drag" : ""}`}
        onMouseDown={floating ? startWindowDrag : undefined}
      >
        <span className="logo">
          <svg viewBox="0 0 24 24" fill="none">
            <circle cx="12" cy="12" r="7.5" stroke="oklch(40% 0.04 220)" strokeWidth="3" />
            <circle
              cx="12" cy="12" r="7.5" fill="none"
              stroke="oklch(82% 0.13 200)" strokeWidth="3" strokeLinecap="round"
              strokeDasharray="32 47" pathLength="47"
              transform="rotate(-90 12 12)"
            />
            <circle cx="12" cy="12" r="2.1" fill="oklch(82% 0.13 200)" />
          </svg>
        </span>
        <div>
          <h1>Agent Usage</h1>
          <div className="sub">updated {generatedLabel(meta.generatedMs, meta.generated)}</div>
        </div>
        <span className="spacer" />
        {/* The plan tier only sets the ceiling for the *local estimate*. When
            live Claude data is active it reports real limits directly, so the
            selector does nothing — hide it to avoid implying it has an effect. */}
        {!limits.live && claudeConnected && (
          <select
            className="plan-select"
            value={plan}
            onChange={(e) => setPlan(e.target.value as PlanKey)}
            title="Plan tier — sets the limit ceilings for the local estimate"
          >
            {PLANS.map((p) => (
              <option key={p.key} value={p.key}>
                {p.label}
              </option>
            ))}
          </select>
        )}
        <button
          className={`refresh ${isLoading ? "spin" : ""}`}
          onClick={() => refresh()}
          title="Refresh now"
        >
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={2} strokeLinecap="round" strokeLinejoin="round">
            <path d="M21 12a9 9 0 1 1-3-6.7L21 8" />
            <path d="M21 3v5h-5" />
          </svg>
        </button>
      </header>

      <UpdateBanner />

      <nav className="tabs">
        {(["overview", "sessions", "providers", "settings", "about"] as Tab[]).map((t) => (
          <button
            key={t}
            className="tab"
            aria-selected={tab === t}
            onClick={() => setTab(t)}
          >
            {t[0].toUpperCase() + t.slice(1)}
          </button>
        ))}
      </nav>

      <div className={`body${minimal ? " minimal" : ""}`}>
        {tab === "overview" && (
          <section className={`panel prov-${eff}`}>
            {allHidden ? (
              <div className="connect-card">
                <p className="connect-title">All providers hidden</p>
                <p className="connect-sub">
                  Every detected provider is hidden from the Overview. Re-enable
                  one in Settings → Providers.
                </p>
                <button className="btn primary" onClick={() => setTab("settings")}>
                  Open Settings →
                </button>
              </div>
            ) : (
              <>
            {providerTabs.length > 1 && (
              <div className="seg" role="tablist">
                {providerTabs.map((p) => (
                  <button
                    key={p}
                    className="seg-btn"
                    aria-selected={eff === p}
                    onClick={() => setProvider(p)}
                  >
                    <span className={`seg-dot ${p}`} />{" "}
                    {p === "claude" ? "Anthropic" : p === "glm" ? "Z.ai" : p === "copilot" ? "GitHub" : p === "alibaba" ? "Alibaba" : p === "kimi" ? "Moonshot" : p === "grok" ? "xAI" : p === "codex" ? "Codex" : "Cursor"}
                  </button>
                ))}
              </div>
            )}

            {eff === "claude" &&
              (!claudeConnected ? (
                <ClaudeConnectPrompt
                  expired={claudeExpired}
                  onConnect={() => setTab("settings")}
                />
              ) : (
                <>
                  {limits.pending ? (
                    <div className="connect-card">
                      <p className="connect-title">Reading live Anthropic usage…</p>
                      <p className="connect-sub">{limits.estimateNote}</p>
                    </div>
                  ) : (
                    <div className="kpis">
                      {limits.buckets.slice(0, 3).map((b) => (
                        <div className="kpi" key={b.name}>
                          <div className="k-label">{tileLabel(b.name)}</div>
                          <RingGauge pct={b.usedPct} status={b.status}>
                            <div className="k-num">{b.usedPct}%</div>
                          </RingGauge>
                          {/* Absolute used/limit counts — estimate mode only; live reports just the %. */}
                          <div className="k-sub">
                            {!b.live && b.usedFmt && b.limitFmt !== "—" && (
                              <span className="k-cnt">
                                {b.usedFmt} / {b.limitFmt}
                              </span>
                            )}
                            <ResetText value={b.reset} />
                          </div>
                        </div>
                      ))}
                    </div>
                  )}

                  {!minimal && (
                    <>
                      <div className="sec-head">
                        <h2>Last 7 days</h2>
                        <span className="meta">tokens / day</span>
                      </div>
                      <WeekChart week={week} />

                      <div className="sec-head">
                        <h2>By model</h2>
                        <span className="meta">all-time tokens</span>
                      </div>
                      <div className="models">
                        {models.map((m) => (
                          <div className="model-row" key={m.key}>
                            <span className="name">{m.name}</span>
                            <div className="mtrack">
                              <div className={`mfill ${m.key}`} style={{ width: `${m.pct}%` }} />
                            </div>
                            <span className="mval">
                              <b>{m.tokens}</b> · {m.cost}
                            </span>
                          </div>
                        ))}
                      </div>

                      {!limits.pending && (
                        <div className="note">
                          <InfoIcon />
                          <p>{limits.estimateNote}</p>
                        </div>
                      )}
                    </>
                  )}
                </>
              ))}

            {eff === "glm" && (
              <GlmOverview
                vendor={snapshot.vendor?.glm}
                glm={glm}
                glmWeek={glmWeek}
                minimal={minimal}
                onConnect={() => setTab("settings")}
              />
            )}

            {eff === "copilot" && (
              <CopilotOverview
                vendor={snapshot.vendor?.copilot}
                minimal={minimal}
                onConnect={() => setTab("settings")}
              />
            )}

            {eff === "alibaba" && (
              <AlibabaOverview
                vendor={snapshot.vendor?.alibaba}
                onConnect={() => setTab("settings")}
                onLogin={() => void loginBailian()}
                loginBusy={bailianLoginBusy}
                loginError={bailianLoginError}
              />
            )}

            {eff === "kimi" && (
              <KimiOverview
                vendor={snapshot.vendor?.kimi}
                minimal={minimal}
                onConnect={() => setTab("settings")}
                onLogin={() => void loginKimi()}
                loginBusy={kimiLoginBusy}
                loginError={kimiLoginError}
              />
            )}

            {eff === "grok" && (
              <GrokOverview
                vendor={snapshot.vendor?.grok}
                grokWeek={grokWeek}
                minimal={minimal}
                onConnect={() => setTab("settings")}
                onLogin={() => void loginGrok()}
                loginBusy={grokLoginBusy}
                loginError={grokLoginError}
              />
            )}

            {eff === "codex" && (
              <CodexOverview
                vendor={snapshot.vendor?.codex}
                codexWeek={codexWeek}
                minimal={minimal}
                onConnect={() => setTab("settings")}
                onLogin={() => void loginCodex()}
                loginBusy={codexLoginBusy}
                loginError={codexLoginError}
              />
            )}

            {eff === "cursor" && (
              <CursorOverview
                vendor={snapshot.vendor?.cursor}
                cursorWeek={cursorWeek}
                minimal={minimal}
                onConnect={() => setTab("settings")}
              />
            )}
              </>
            )}
          </section>
        )}

        {tab === "sessions" && (
          <section className="panel">
            <div className="sec-head">
              <h2>Recent activity</h2>
              <span className="meta">{meta.filesScanned} logs scanned</span>
            </div>
            <div className="sess">
              {sessions.map((s) => {
                // The scanner's key-less fallback row aggregates MCP-log
                // sessions; real (per-hour) rows carry their own bucket id.
                const isGlmSummary = s.provider === "glm" && s.id === "glm";
                return (
                  <div className="sess-row" key={`${s.provider}-${s.id}`}>
                    <div className="s-main">
                      <div className="s-proj">
                        <span className={`s-prov ${s.provider}`} />
                        <span className="s-name">{s.project}</span>
                      </div>
                      <div className="s-meta">
                        {s.model && <span className={`badge ${s.model}`}>{s.model}</span>}
                        {isGlmSummary ? (
                          <span>{glm.sessions} session{glm.sessions === 1 ? "" : "s"}</span>
                        ) : (
                          <span>#{s.id}</span>
                        )}
                        <span>{s.when}</span>
                      </div>
                    </div>
                    <div>
                      <div className="s-num">{s.tokensText}</div>
                      <div className="s-cost">{s.costText}</div>
                    </div>
                  </div>
                );
              })}
            </div>
            <div className="note">
              <InfoIcon />
              <p>
                Activity spans every provider that keeps a local session log. Anthropic,
                Moonshot, xAI, and Codex record per-turn tokens when the CLI wrote billed usage;
                Anthropic cost is estimated from standard-tier pricing, while Moonshot, xAI,
                and Codex bill a subscription plan. GitHub totals are written when a session ends, so a
                running one shows —, and it meters premium requests rather than dollars.
                Z.ai logs are server-lifecycle only; Alibaba has no local session
                log — see the Providers tab for both.
              </p>
            </div>
          </section>
        )}

        {tab === "providers" && (
          <section className="panel">
            <div className="sec-head">
              <h2>Providers</h2>
              <span className="meta">
                {meta.windowFirst} → {meta.windowLast}
              </span>
            </div>
            {/* One self-contained card per provider — local-log totals and live
                API usage merged, so each provider appears exactly once. */}
            <div className="prov">
              <ProviderCard
                status="ok"
                name="Anthropic"
                meta={`${claudeProv?.sessions ?? 0} sessions · local logs`}
                primary={claudeProv?.tokens ?? "—"}
                secondary={claudeProv?.cost}
              />
              {showCopilot && (
                <ProviderCard
                  status={vendorState(snapshot.vendor?.copilot)}
                  name="GitHub"
                  meta={vendorMeta(snapshot.vendor?.copilot, "not connected")}
                  primary={vendorPrimary(snapshot.vendor?.copilot)}
                />
              )}
              {(showGlm || glm.sessions > 0) && (
                <ProviderCard
                  status={vendorState(snapshot.vendor?.glm)}
                  name="Z.ai"
                  meta={vendorMeta(snapshot.vendor?.glm, "no API key set")}
                  primary={vendorPrimary(snapshot.vendor?.glm)}
                  detail={`${glm.sessions} server sessions · ${glm.activeDays} active days · last ${glm.last}`}
                />
              )}
              <ProviderCard
                status={vendorState(snapshot.vendor?.anthropic)}
                name="Anthropic (org)"
                meta={vendorMeta(snapshot.vendor?.anthropic, "add an admin API key for org cost")}
                primary={vendorPrimary(snapshot.vendor?.anthropic)}
              />
              {showAlibaba && (
                <ProviderCard
                  status={vendorState(snapshot.vendor?.alibaba)}
                  name="Alibaba"
                  meta={vendorMeta(snapshot.vendor?.alibaba, "install the Bailian CLI (bl)")}
                  primary={vendorPrimary(snapshot.vendor?.alibaba)}
                />
              )}
              {showKimi && (
                <ProviderCard
                  status={vendorState(snapshot.vendor?.kimi)}
                  name="Moonshot"
                  meta={vendorMeta(snapshot.vendor?.kimi, "sign in via the Kimi Code CLI")}
                  primary={vendorPrimary(snapshot.vendor?.kimi)}
                />
              )}
              {showGrok && (
                <ProviderCard
                  status={vendorState(snapshot.vendor?.grok)}
                  name="xAI"
                  meta={vendorMeta(snapshot.vendor?.grok, "sign in via the Grok CLI")}
                  primary={vendorPrimary(snapshot.vendor?.grok)}
                />
              )}
              {showCodex && (
                <ProviderCard
                  status={vendorState(snapshot.vendor?.codex)}
                  name="Codex"
                  meta={vendorMeta(snapshot.vendor?.codex, "sign in via the Codex CLI")}
                  primary={vendorPrimary(snapshot.vendor?.codex)}
                />
              )}
              {showCursor && (
                <ProviderCard
                  status={vendorState(snapshot.vendor?.cursor)}
                  name="Cursor"
                  meta={vendorMeta(snapshot.vendor?.cursor, "add a User API Key (crsr_…) in Settings")}
                  primary={vendorPrimary(snapshot.vendor?.cursor)}
                />
              )}
            </div>
            <div className="note">
              <InfoIcon />
              <p>
                Live figures come from each provider’s API; Anthropic totals and Z.ai
                activity are read from local logs.
              </p>
            </div>
          </section>
        )}

        {tab === "settings" && settings && (
          <Settings
            settings={settings}
            setApiKey={setApiKey}
            clearApiKey={clearApiKey}
            setGlmEndpoint={setGlmEndpoint}
            setRefreshSecs={setRefreshSecs}
            setLiveClaude={setLiveClaude}
            claudeSignedIn={snapshot?.detection?.claudeSignedIn ?? false}
            claudeExpired={snapshot?.detection?.claudeExpired ?? false}
            claudeSignOut={claudeSignOut}
            claudeSignOutError={claudeSignOutError}
            claudeLoginStart={claudeLoginStart}
            claudeLoginFinish={claudeLoginFinish}
            claudeLoginCancel={claudeLoginCancel}
            claudeLoginBusy={claudeLoginBusy}
            claudeLoginError={claudeLoginError}
            setLaunchOnStartup={setLaunchOnStartup}
            setTooltipProvider={setTooltipProvider}
            setWindowMode={setWindowMode}
            setHiddenProviders={setHiddenProviders}
            setAutoRotate={setAutoRotate}
            setRotateSecs={setRotateSecs}
            setMcpEnabled={setMcpEnabled}
            getMcpAgents={getMcpAgents}
            registerMcpAgent={registerMcpAgent}
            unregisterMcpAgent={unregisterMcpAgent}
            copilotConnected={settings.copilotConnected}
            connectCopilotStart={connectCopilotStart}
            copilotPoll={copilotPoll}
            copilotCancel={copilotCancel}
            disconnectCopilot={disconnectCopilot}
            reloadSettings={reloadSettings}
            bailianStatus={bailianStatus}
            installBailian={installBailian}
            bailianInstallBusy={bailianInstallBusy}
            bailianInstallError={bailianInstallError}
            loginBailian={loginBailian}
            bailianLoginBusy={bailianLoginBusy}
            bailianLoginError={bailianLoginError}
            logoutBailian={logoutBailian}
            bailianLogoutBusy={bailianLogoutBusy}
            bailianLogoutError={bailianLogoutError}
            setBailianOpenApi={setBailianOpenApi}
            bailianSetOpenApiBusy={bailianSetOpenApiBusy}
            bailianSetOpenApiError={bailianSetOpenApiError}
            alibabaVendorStatus={snapshot?.vendor?.alibaba}
            kimiStatus={kimiStatus}
            loginKimi={loginKimi}
            kimiLoginBusy={kimiLoginBusy}
            kimiLoginError={kimiLoginError}
            logoutKimi={logoutKimi}
            kimiLogoutBusy={kimiLogoutBusy}
            kimiLogoutError={kimiLogoutError}
            kimiVendorStatus={snapshot?.vendor?.kimi}
            grokStatus={grokStatus}
            installGrok={installGrok}
            grokInstallBusy={grokInstallBusy}
            grokInstallError={grokInstallError}
            loginGrok={loginGrok}
            grokLoginBusy={grokLoginBusy}
            grokLoginError={grokLoginError}
            logoutGrok={logoutGrok}
            grokLogoutBusy={grokLogoutBusy}
            grokLogoutError={grokLogoutError}
            grokVendorStatus={snapshot?.vendor?.grok}
            codexStatus={codexStatus}
            installCodex={installCodex}
            codexInstallBusy={codexInstallBusy}
            codexInstallError={codexInstallError}
            loginCodex={loginCodex}
            cancelCodexLogin={cancelCodexLogin}
            codexLoginBusy={codexLoginBusy}
            codexLoginError={codexLoginError}
            logoutCodex={logoutCodex}
            codexLogoutBusy={codexLogoutBusy}
            codexLogoutError={codexLogoutError}
            codexVendorStatus={snapshot?.vendor?.codex}
            setMinimalView={async (enabled) => {
              // Enabling minimal view jumps to Overview so the window shrinks
              // to the compact stats immediately, rather than waiting for the
              // user to leave Settings.
              if (enabled) setTab("overview");
              await setMinimalView(enabled);
            }}
            keyError={keyError}
          />
        )}

        {tab === "about" && <About />}
      </div>

      {!minimal && (
        <footer className="foot">
          <span className="live">
            <span className="pulse" />
            Live · local CLI data
          </span>
          {/* All-time totals are Claude local-log figures — hide them when
              there's no usable Claude login, same as the rest of its stats. */}
          {claudeConnected && (
            <span>
              {kpi.totalTokens} all-time · {kpi.totalCost}
            </span>
          )}
        </footer>
      )}
    </main>
  );
}

/** Quota windows for an API-key vendor (GLM, Copilot, Alibaba) as glanceable ring-gauge tiles. */
function QuotaMeters({ windows }: { windows: VendorKeyVal[] }) {
  if (windows.length === 0) return null;
  return (
    <div
      className="kpis"
      style={{ gridTemplateColumns: `repeat(${windows.length}, 1fr)` }}
    >
      {windows.map((d, i) => (
        <div className="kpi" key={`${d.label}-${i}`}>
          <div className="k-label">{d.label}</div>
          <RingGauge pct={d.pct ?? 0} status={d.status ?? "ok"}>
            <div className="k-num">{Math.round(d.pct ?? 0)}%</div>
          </RingGauge>
          <div className="k-sub">
            {d.value ? <ResetText value={d.value} /> : "live"}
          </div>
        </div>
      ))}
    </div>
  );
}

function GlmOverview({
  vendor,
  glm,
  glmWeek,
  minimal,
  onConnect,
}: {
  vendor: VendorStatus | undefined;
  glm: Glm;
  glmWeek: GlmWeek | undefined;
  minimal: boolean;
  onConnect: () => void;
}) {
  const live = Boolean(vendor?.configured && vendor.ok);
  // Quota windows carry a pct + status, so they render as glanceable
  // ring-gauge tiles, mirroring Claude's overview.
  const windows = vendor?.detail.filter((d) => d.pct != null) ?? [];
  // Per-tool breakdown rows (usageDetails) are plain text — no pct.
  const toolRows = vendor?.detail.filter((d) => d.pct == null) ?? [];

  return (
    <>
      {live && vendor ? (
        <>
          <QuotaMeters windows={windows} />
          {!minimal && glmWeek && glmWeek.days.length > 0 && (
            <>
              <div className="sec-head">
                <h2>Last 7 days</h2>
                <span className="meta">
                  {glmWeek.totalTokens} · {glmWeek.totalCalls} calls
                </span>
              </div>
              <WeekChart week={glmWeek.days} />
              {glmWeek.models.length > 0 && (
                <div className="budget">
                  {glmWeek.models.map((m, i) => (
                    <div
                      className="budget-foot"
                      key={`${m.label}-${i}`}
                      style={i === 0 ? { marginTop: 0 } : undefined}
                    >
                      <span className="used">{m.label}</span>
                      <span className="rem">{m.value}</span>
                    </div>
                  ))}
                </div>
              )}
            </>
          )}
          {!minimal && toolRows.length > 0 && (
            <>
              <div className="sec-head">
                <h2>Tool breakdown</h2>
                <span className="meta">monthly quota</span>
              </div>
              <div className="budget">
                {toolRows.map((d, i) => (
                  <div className="budget-foot" key={`${d.label}-${i}`} style={i === 0 ? { marginTop: 0 } : undefined}>
                    <span className="used">{d.label}</span>
                    <span className="rem">{d.value}</span>
                  </div>
                ))}
              </div>
            </>
          )}
        </>
      ) : (
        <div className="connect-card">
          <p className="connect-title">
            {vendor?.configured
              ? `Couldn’t reach Z.ai${vendor.error ? `: ${vendor.error}` : ""}`
              : "No Z.ai usage data yet"}
          </p>
          <p className="connect-sub">
            Z.ai exposes no per-session tokens locally. Add your GLM Coding Plan API
            key to pull real 5-hour &amp; weekly quota.
          </p>
          <button className="btn primary" onClick={onConnect}>
            Add API key →
          </button>
        </div>
      )}

      {/* MCP-log activity is GLM data, so it's shown only when GLM is connected
          (a key is configured). With no key the provider is signed out — just
          the connect card, no data — matching every other provider. */}
      {!minimal && vendor?.configured && (
        <>
          <div className="sec-head">
            <h2>Local activity</h2>
            <span className="meta">MCP logs</span>
          </div>
          <div className="budget">
            <div className="budget-foot" style={{ marginTop: 0 }}>
              <span className="used">{glm.sessions} server sessions</span>
              <span className="rem">{glm.activeDays} active days</span>
            </div>
            <div className="budget-foot">
              <span className="used">last seen</span>
              <span className="rem">{glm.last}</span>
            </div>
          </div>
          <div className="note">
            <InfoIcon />
            <p>{glm.note}</p>
          </div>
        </>
      )}
    </>
  );
}

function CopilotOverview({
  vendor,
  minimal,
  onConnect,
}: {
  vendor: VendorStatus | undefined;
  minimal: boolean;
  onConnect: () => void;
}) {
  const live = Boolean(vendor?.configured && vendor.ok);
  const windows = vendor?.detail.filter((d) => d.pct != null) ?? [];
  // Plan / Resets / Overage (and an "unlimited" plan's premium-requests line)
  // carry no percentage, so they show as plain rows beneath the quota tiles.
  const facts = vendor?.detail.filter((d) => d.pct == null) ?? [];

  return (
    <>
      {live && vendor ? (
        <>
          {windows.length > 0 ? (
            <QuotaMeters windows={windows} />
          ) : (
            // Unlimited plan: no quota to meter, so show the headline instead.
            <div className="kpis glm-kpis">
              <div className="kpi">
                <div className="k-label">{vendor.secondary || "premium requests"}</div>
                <div className="k-num">{vendor.primary}</div>
                <div className="k-sub">live</div>
              </div>
            </div>
          )}
          {!minimal && facts.length > 0 && (
            <div className="budget" style={{ marginTop: 9 }}>
              {facts.map((d, i) => (
                <div className="budget-foot" key={`${d.label}-${i}`} style={{ marginTop: 0 }}>
                  <span className="used">{d.label}</span>
                  <span className="rem">{d.value}</span>
                </div>
              ))}
            </div>
          )}
        </>
      ) : (
        <div className="connect-card">
          <p className="connect-title">
            {vendor?.configured
              ? `Couldn’t read GitHub usage${vendor.error ? `: ${vendor.error}` : ""}`
              : "No GitHub token found"}
          </p>
          <p className="connect-sub">
            Reads your editor / <code>gh</code> CLI Copilot token to show real
            premium-request quota. If none is found, connect GitHub to
            authorize this app.
          </p>
          <button className="btn primary" onClick={onConnect}>
            Connect GitHub →
          </button>
        </div>
      )}
    </>
  );
}

function AlibabaOverview({
  vendor,
  onConnect,
  onLogin,
  loginBusy,
  loginError,
}: {
  vendor: VendorStatus | undefined;
  onConnect: () => void;
  onLogin: () => void;
  loginBusy: boolean;
  loginError: string | null;
}) {
  const live = Boolean(vendor?.configured && vendor.ok);
  // Bailian detail is only ever percent quota meters — no text rows to render.
  const windows = (vendor?.detail ?? []).filter((d) => d.pct != null);

  return (
    <>
      {live && vendor ? (
        windows.length > 0 ? (
          <QuotaMeters windows={windows} />
        ) : (
          <div className="kpis glm-kpis">
            <div className="kpi">
              <div className="k-label">{vendor.secondary || "usage"}</div>
              <div className="k-num">{vendor.primary}</div>
              <div className="k-sub">live</div>
            </div>
          </div>
        )
      ) : vendor?.authExpired ? (
        // The CLI is installed and `bl auth status` reports a credential, but
        // the *console session* has expired — usage calls fail with code 3.
        // This is terminal (retrying won't help until the user re-logs-in), so
        // show a reconnect card instead of the indefinite "Connecting…"
        // spinner. Mirrors ClaudeConnectPrompt's expired branch.
        <div className="connect-card warn">
          <p className="connect-title">Alibaba session expired</p>
          <p className="connect-sub">
            The Bailian CLI&rsquo;s console session has expired. Sign in again to
            restore your usage and quota.
          </p>
          {vendor.error && <p className="connect-hint">{vendor.error}</p>}
          <button className="btn primary" disabled={loginBusy} onClick={onLogin}>
            {loginBusy ? "Signing in…" : "Sign in to Alibaba"}
          </button>
          {loginError && <p className="key-err">{loginError}</p>}
        </div>
      ) : vendor?.configured ? (
        // The CLI is installed but this fetch failed and there's no recent
        // reading to fall back on. The background loop keeps retrying, so show
        // a calm "connecting" state instead of dumping the raw CLI error.
        <div className="connect-card connecting">
          <div className="connect-anim" aria-hidden="true">
            <span className="ping" />
            <span className="ping p2" />
            <span className="core" />
          </div>
          <p className="connect-title">Connecting to Alibaba…</p>
          <p className="connect-sub">
            Reading your Bailian usage — this can take a moment. We&rsquo;ll keep
            retrying in the background.
          </p>
          {vendor.error && <p className="connect-hint">{vendor.error}</p>}
          <button className="btn" onClick={onConnect}>
            Setup guide →
          </button>
        </div>
      ) : (
        <div className="connect-card">
          <p className="connect-title">No Alibaba usage data yet</p>
          <p className="connect-sub">
            Install the Bailian CLI (<code>npm i -g bailian-cli</code>) and run{" "}
            <code>bl auth login --console</code> to see token usage and quota.
          </p>
          <button className="btn primary" onClick={onConnect}>
            Setup guide →
          </button>
        </div>
      )}
    </>
  );
}

function KimiOverview({
  vendor,
  minimal,
  onConnect,
  onLogin,
  loginBusy,
  loginError,
}: {
  vendor: VendorStatus | undefined;
  minimal: boolean;
  onConnect: () => void;
  onLogin: () => void;
  loginBusy: boolean;
  loginError: string | null;
}) {
  const live = Boolean(vendor?.configured && vendor.ok);
  // Quota windows (Session / Weekly) carry a pct + status → ring-gauge tiles.
  const windows = vendor?.detail.filter((d) => d.pct != null) ?? [];
  // Extra Usage wallet rows are plain text — no pct.
  const facts = vendor?.detail.filter((d) => d.pct == null) ?? [];

  return (
    <>
      {live && vendor ? (
        <>
          <QuotaMeters windows={windows} />
          {!minimal && facts.length > 0 && (
            <>
              <div className="sec-head">
                <h2>Extra Usage</h2>
                <span className="meta">pay-as-you-go balance</span>
              </div>
              <div className="budget">
                {facts.map((d, i) => (
                  <div className="budget-foot" key={`${d.label}-${i}`} style={i === 0 ? { marginTop: 0 } : undefined}>
                    <span className="used">{d.label}</span>
                    <span className="rem">{d.value}</span>
                  </div>
                ))}
              </div>
            </>
          )}
        </>
      ) : vendor?.authExpired ? (
        // A credential exists but is stale/rejected — offer the in-app device
        // login (mirrors Alibaba's expired card) instead of sending the user
        // off to a terminal.
        <div className="connect-card warn">
          <p className="connect-title">Moonshot login expired</p>
          <p className="connect-sub">
            Sign in again to restore your usage and quota — a browser window
            opens to approve the login.
          </p>
          {vendor.error && <p className="connect-hint">{vendor.error}</p>}
          <button className="btn primary" disabled={loginBusy} onClick={onLogin}>
            {loginBusy ? "Signing in…" : "Sign in to Moonshot"}
          </button>
          {loginError && <p className="key-err">{loginError}</p>}
        </div>
      ) : (
        <div className="connect-card">
          <p className="connect-title">
            {vendor?.configured
              ? `Couldn’t reach Moonshot${vendor.error ? `: ${vendor.error}` : ""}`
              : "No Moonshot usage data yet"}
          </p>
          <p className="connect-sub">
            Reads the Kimi Code CLI&rsquo;s own login to show your real weekly
            &amp; 5-hour quota. Sign in from Settings to get started.
          </p>
          <button className="btn primary" onClick={onConnect}>
            Setup guide →
          </button>
        </div>
      )}
    </>
  );
}

function GrokOverview({
  vendor,
  grokWeek,
  minimal,
  onConnect,
  onLogin,
  loginBusy,
  loginError,
}: {
  vendor: VendorStatus | undefined;
  grokWeek: GrokWeek | undefined;
  minimal: boolean;
  onConnect: () => void;
  onLogin: () => void;
  loginBusy: boolean;
  loginError: string | null;
}) {
  const live = Boolean(vendor?.configured && vendor.ok);
  const windows = vendor?.detail.filter((d) => d.pct != null) ?? [];
  const facts = vendor?.detail.filter((d) => d.pct == null) ?? [];
  const hasLocal = Boolean(grokWeek && grokWeek.sessions > 0);
  const hasChart = Boolean(grokWeek && grokWeek.days.length > 0);

  if (vendor?.authExpired && !hasLocal) {
    return (
      <div className="connect-card warn">
        <p className="connect-title">xAI login expired</p>
        <p className="connect-sub">
          Sign in again to restore live quota — a browser window opens to
          authenticate with xAI.
        </p>
        {vendor.error && <p className="connect-hint">{vendor.error}</p>}
        <button className="btn primary" disabled={loginBusy} onClick={onLogin}>
          {loginBusy ? "Signing in…" : "Sign in to xAI"}
        </button>
        {loginError && <p className="key-err">{loginError}</p>}
      </div>
    );
  }

  if (!live && !hasLocal) {
    return (
      <div className="connect-card">
        <p className="connect-title">
          {vendor?.configured
            ? `Couldn’t reach xAI${vendor.error ? `: ${vendor.error}` : ""}`
            : "No xAI usage data yet"}
        </p>
        <p className="connect-sub">
          Reads the Grok CLI&rsquo;s local session logs and xAI login. Sign in
          from Settings if you have the CLI but no login yet.
        </p>
        <button className="btn primary" onClick={onConnect}>
          Setup guide →
        </button>
      </div>
    );
  }

  return (
    <>
      {vendor?.authExpired && hasLocal && (
        <div className="connect-card warn" style={{ marginBottom: 10 }}>
          <p className="connect-title">xAI login expired</p>
          <p className="connect-sub">
            Local session totals still show below. Sign in again to restore the
            live weekly window.
          </p>
          {vendor.error && <p className="connect-hint">{vendor.error}</p>}
          <button className="btn primary" disabled={loginBusy} onClick={onLogin}>
            {loginBusy ? "Signing in…" : "Sign in to xAI"}
          </button>
          {loginError && <p className="key-err">{loginError}</p>}
        </div>
      )}
      {windows.length > 0 && <QuotaMeters windows={windows} />}

      {hasChart && grokWeek && (windows.length === 0 || !minimal) && (
        <>
          <div className="sec-head" style={windows.length === 0 ? { marginTop: 0 } : undefined}>
            <h2>Last 7 days</h2>
            <span className="meta">{grokWeek.weekTokens} tokens</span>
          </div>
          <WeekChart week={grokWeek.days} />
          {!minimal && grokWeek.models.length > 0 && (
            <>
              <div className="sec-head">
                <h2>By model</h2>
                <span className="meta">last 7 days</span>
              </div>
              <div className="models">
                {grokWeek.models.map((m) => (
                  <div className="model-row" key={m.key}>
                    <span className="name">{m.name}</span>
                    <div className="mtrack">
                      <div className="mfill" style={{ width: `${m.pct}%`, background: "var(--grok)" }} />
                    </div>
                    <span className="mval">
                      <b>{m.tokens}</b>
                    </span>
                  </div>
                ))}
              </div>
            </>
          )}
        </>
      )}

      {!hasChart && windows.length === 0 && hasLocal && (
        <div className="kpis" style={{ gridTemplateColumns: "repeat(3, 1fr)" }}>
          <div className="kpi">
            <div className="k-label">Last 5 hours</div>
            <div className="k-num">{grokWeek?.sessionTokens ?? "—"}</div>
            <div className="k-sub">local spend</div>
          </div>
          <div className="kpi">
            <div className="k-label">Last 7 days</div>
            <div className="k-num">{grokWeek?.weekTokens ?? "—"}</div>
            <div className="k-sub">{vendor?.secondary || "local logs"}</div>
          </div>
          <div className="kpi">
            <div className="k-label">sessions</div>
            <div className="k-num">{grokWeek?.sessions ?? 0}</div>
            <div className="k-sub">{grokWeek?.last ? `last ${grokWeek.last}` : "local"}</div>
          </div>
        </div>
      )}

      {!minimal && (facts.length > 0 || live || hasLocal) && (
        <div className="budget" style={{ marginTop: 9 }}>
          {hasLocal && (
            <>
              <div className="budget-foot" style={{ marginTop: 0 }}>
                <span className="used">Last 5 hours</span>
                <span className="rem">{grokWeek?.sessionTokens ?? "—"}</span>
              </div>
              <div className="budget-foot">
                <span className="used">sessions</span>
                <span className="rem">
                  {grokWeek?.sessions ?? 0}
                  {grokWeek?.last ? ` · last ${grokWeek.last}` : ""}
                </span>
              </div>
            </>
          )}
          {facts.map((d, i) => (
            <div
              className="budget-foot"
              key={`${d.label}-${i}`}
              style={!hasLocal && i === 0 ? { marginTop: 0 } : undefined}
            >
              <span className="used">{d.label}</span>
              <span className="rem">{d.value}</span>
            </div>
          ))}
        </div>
      )}

      {!minimal && (
        <div className="note">
          <InfoIcon />
          <p>
            Token counts come from local Grok CLI session logs. Grok Build
            bills a weekly pool — there is no 5-hour session quota like
            Claude. Live meters are the Grok Build (CLI) weekly pool; the
            grok.com web-chat limit is a separate pool xAI doesn’t expose
            to the CLI.
          </p>
        </div>
      )}
    </>
  );
}

function CodexOverview({
  vendor,
  codexWeek,
  minimal,
  onConnect,
  onLogin,
  loginBusy,
  loginError,
}: {
  vendor: VendorStatus | undefined;
  codexWeek: CodexWeek | undefined;
  minimal: boolean;
  onConnect: () => void;
  onLogin: () => void;
  loginBusy: boolean;
  loginError: string | null;
}) {
  const live = Boolean(vendor?.configured && vendor.ok);
  const liveWindows = vendor?.detail.filter((d) => d.pct != null) ?? [];
  const localWindows = codexWeek?.windows?.filter((d) => d.pct != null) ?? [];
  const windows = liveWindows.length > 0 ? liveWindows : localWindows;
  const facts = vendor?.detail.filter((d) => d.pct == null) ?? [];
  const hasLocal = Boolean(codexWeek && codexWeek.sessions > 0);
  const hasChart = Boolean(codexWeek && codexWeek.days.length > 0);

  if (vendor?.authExpired && !hasLocal) {
    return (
      <div className="connect-card warn">
        <p className="connect-title">Codex login expired</p>
        <p className="connect-sub">
          Sign in again to restore live quota — a browser window opens to
          authenticate with ChatGPT.
        </p>
        {vendor.error && <p className="connect-hint">{vendor.error}</p>}
        <button className="btn primary" disabled={loginBusy} onClick={onLogin}>
          {loginBusy ? "Signing in…" : "Sign in to Codex"}
        </button>
        {loginError && <p className="key-err">{loginError}</p>}
      </div>
    );
  }

  if (!live && !hasLocal) {
    return (
      <div className="connect-card">
        <p className="connect-title">
          {vendor?.configured
            ? `Couldn’t reach Codex${vendor.error ? `: ${vendor.error}` : ""}`
            : "No Codex usage data yet"}
        </p>
        <p className="connect-sub">
          Reads your ChatGPT / Codex login for live 5-hour and weekly quota.
          Sign in from Settings — the Codex CLI is not required.
        </p>
        <button className="btn primary" onClick={onConnect}>
          Setup guide →
        </button>
      </div>
    );
  }

  return (
    <>
      {vendor?.authExpired && hasLocal && (
        <div className="connect-card warn" style={{ marginBottom: 10 }}>
          <p className="connect-title">Codex login expired</p>
          <p className="connect-sub">
            Local session totals still show below. Sign in again to restore the
            live 5-hour and weekly windows.
          </p>
          {vendor.error && <p className="connect-hint">{vendor.error}</p>}
          <button className="btn primary" disabled={loginBusy} onClick={onLogin}>
            {loginBusy ? "Signing in…" : "Sign in to Codex"}
          </button>
          {loginError && <p className="key-err">{loginError}</p>}
        </div>
      )}
      {windows.length > 0 && <QuotaMeters windows={windows} />}

      {hasChart && codexWeek && (windows.length === 0 || !minimal) && (
        <>
          <div className="sec-head" style={windows.length === 0 ? { marginTop: 0 } : undefined}>
            <h2>Last 7 days</h2>
            <span className="meta">{codexWeek.weekTokens} tokens</span>
          </div>
          <WeekChart week={codexWeek.days} />
          {!minimal && codexWeek.models.length > 0 && (
            <>
              <div className="sec-head">
                <h2>By model</h2>
                <span className="meta">last 7 days</span>
              </div>
              <div className="models">
                {codexWeek.models.map((m) => (
                  <div className="model-row" key={m.key}>
                    <span className="name">{m.name}</span>
                    <div className="mtrack">
                      <div className="mfill" style={{ width: `${m.pct}%`, background: "var(--codex)" }} />
                    </div>
                    <span className="mval">
                      <b>{m.tokens}</b>
                    </span>
                  </div>
                ))}
              </div>
            </>
          )}
        </>
      )}

      {!hasChart && windows.length === 0 && hasLocal && (
        <div className="kpis" style={{ gridTemplateColumns: "repeat(3, 1fr)" }}>
          <div className="kpi">
            <div className="k-label">Last 5 hours</div>
            <div className="k-num">{codexWeek?.sessionTokens ?? "—"}</div>
            <div className="k-sub">local spend</div>
          </div>
          <div className="kpi">
            <div className="k-label">Last 7 days</div>
            <div className="k-num">{codexWeek?.weekTokens ?? "—"}</div>
            <div className="k-sub">{vendor?.secondary || "local logs"}</div>
          </div>
          <div className="kpi">
            <div className="k-label">sessions</div>
            <div className="k-num">{codexWeek?.sessions ?? 0}</div>
            <div className="k-sub">{codexWeek?.last ? `last ${codexWeek.last}` : "local"}</div>
          </div>
        </div>
      )}

      {!minimal && (facts.length > 0 || live || hasLocal) && (
        <div className="budget" style={{ marginTop: 9 }}>
          {hasLocal && (
            <>
              <div className="budget-foot" style={{ marginTop: 0 }}>
                <span className="used">Last 5 hours</span>
                <span className="rem">{codexWeek?.sessionTokens ?? "—"}</span>
              </div>
              <div className="budget-foot">
                <span className="used">sessions</span>
                <span className="rem">
                  {codexWeek?.sessions ?? 0}
                  {codexWeek?.last ? ` · last ${codexWeek.last}` : ""}
                </span>
              </div>
            </>
          )}
          {facts.map((d, i) => (
            <div
              className="budget-foot"
              key={`${d.label}-${i}`}
              style={!hasLocal && i === 0 ? { marginTop: 0 } : undefined}
            >
              <span className="used">{d.label}</span>
              <span className="rem">{d.value}</span>
            </div>
          ))}
        </div>
      )}

      {!minimal && (
        <div className="note">
          <InfoIcon />
          <p>
            Live 5-hour and weekly windows come from the Codex ChatGPT login.
            Token counts come from local Codex CLI session logs. Plus and Pro
            are subscription plans, so there is no dollar column.
          </p>
        </div>
      )}
    </>
  );
}

function CursorOverview({
  vendor,
  cursorWeek,
  minimal,
  onConnect,
}: {
  vendor: VendorStatus | undefined;
  cursorWeek: CursorWeek | undefined;
  minimal: boolean;
  onConnect: () => void;
}) {
  const live = Boolean(vendor?.configured && vendor.ok);
  // The included-usage window carries a pct + status → ring-gauge tile.
  const windows = vendor?.detail.filter((d) => d.pct != null) ?? [];
  // Plan / Cycle resets / On-demand rows are plain text — no pct.
  const facts = vendor?.detail.filter((d) => d.pct == null) ?? [];

  return (
    <>
      {live && vendor ? (
        <>
          {windows.length > 0 ? (
            <QuotaMeters windows={windows} />
          ) : (
            // No metered window (unmetered plan): show the headline instead.
            <div className="kpis glm-kpis">
              <div className="kpi">
                <div className="k-label">{vendor.secondary || "included usage"}</div>
                <div className="k-num">{vendor.primary}</div>
                <div className="k-sub">live</div>
              </div>
            </div>
          )}
          {!minimal && cursorWeek && (
            <div className="kpis" style={{ gridTemplateColumns: "repeat(2, 1fr)" }}>
              <div className="kpi">
                <div className="k-label">Today</div>
                <div className="k-num">{cursorWeek.todaySpend}</div>
                <div className="k-sub">
                  {cursorWeek.todayEvents} {cursorWeek.todayEvents === 1 ? "event" : "events"}
                </div>
              </div>
              <div className="kpi">
                <div className="k-label">Last 7 days</div>
                <div className="k-num">{cursorWeek.weekSpend}</div>
                <div className="k-sub">
                  {cursorWeek.events} {cursorWeek.events === 1 ? "event" : "events"}
                </div>
              </div>
            </div>
          )}
          {!minimal && cursorWeek && cursorWeek.days.length > 0 && (
            <>
              <div className="sec-head">
                <h2>Last 7 days</h2>
                <span className="meta">
                  {cursorWeek.weekSpend} · {cursorWeek.events} events
                </span>
              </div>
              <WeekChart week={cursorWeek.days} />
              {cursorWeek.models.length > 0 && (
                <div className="budget">
                  {cursorWeek.models.map((m, i) => (
                    <div
                      className="budget-foot"
                      key={`${m.label}-${i}`}
                      style={i === 0 ? { marginTop: 0 } : undefined}
                    >
                      <span className="used">{m.label}</span>
                      <span className="rem">{m.value}</span>
                    </div>
                  ))}
                </div>
              )}
            </>
          )}
          {!minimal && facts.length > 0 && (
            <div className="budget" style={{ marginTop: 9 }}>
              {facts.map((d, i) => (
                <div className="budget-foot" key={`${d.label}-${i}`} style={{ marginTop: 0 }}>
                  <span className="used">{d.label}</span>
                  <span className="rem">{d.value}</span>
                </div>
              ))}
            </div>
          )}
        </>
      ) : (
        <div className="connect-card">
          <p className="connect-title">
            {vendor?.configured
              ? `Couldn’t reach Cursor${vendor.error ? `: ${vendor.error}` : ""}`
              : "No Cursor usage data yet"}
          </p>
          <p className="connect-sub">
            Add a Cursor User API Key (Cursor Dashboard → API Keys, starts with{" "}
            <code>crsr_</code>) to pull real plan spend &amp; usage. If the Cursor
            Agent CLI is signed in, its key is used automatically.
          </p>
          <button className="btn primary" onClick={onConnect}>
            Add API key →
          </button>
        </div>
      )}
    </>
  );
}

/**
 * Shown in place of all Claude usage when there's no usable Claude Code login —
 * either none at all (signed out) or one that's expired. A present, valid login
 * is required to show Claude stats now (local estimate included), so this stands
 * in for the tiles / history with a single connect-or-reconnect prompt.
 */
function ClaudeConnectPrompt({
  expired,
  onConnect,
}: {
  expired: boolean;
  onConnect: () => void;
}) {
  return (
    <div className={`connect-card${expired ? " warn" : ""}`}>
      <p className="connect-title">
        {expired ? "Anthropic login expired" : "Not connected to Anthropic"}
      </p>
      <p className="connect-sub">
        {expired
          ? "Reconnect to see your session limits, token usage, and history."
          : "Sign in to Anthropic to see your session limits, token usage, and history."}
      </p>
      <button className="reconnect-btn" onClick={onConnect}>
        {expired ? "Reconnect in Settings →" : "Connect in Settings →"}
      </button>
    </div>
  );
}

// ---- Providers tab: one unified card per provider ----

function vendorState(s?: VendorStatus): "ok" | "err" | "idle" {
  if (!s || !s.configured) return "idle";
  return s.ok ? "ok" : "err";
}

function vendorMeta(s: VendorStatus | undefined, idleText: string): string {
  if (!s || !s.configured) return idleText;
  return s.ok ? s.secondary : s.error || "unavailable";
}

function vendorPrimary(s?: VendorStatus): string {
  return s && s.configured && s.ok ? s.primary : "—";
}

function ProviderCard({
  status,
  name,
  meta,
  primary,
  secondary,
  detail,
}: {
  status: "ok" | "err" | "idle";
  name: string;
  meta: string;
  primary: string;
  secondary?: string;
  detail?: string;
}) {
  return (
    <div className="prov-row stacked">
      <div className="prov-head">
        <span className={`stat ${status}`} />
        <div>
          <div className="pname">{name}</div>
          <div className="pmeta">{meta}</div>
        </div>
        <span className="spacer" />
        <div>
          <div className="pnum">{primary}</div>
          {secondary && <div className="pcost">{secondary}</div>}
        </div>
      </div>
      {detail && <div className="prov-sub">{detail}</div>}
    </div>
  );
}

function InfoIcon() {
  return (
    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={2} strokeLinecap="round" strokeLinejoin="round">
      <circle cx={12} cy={12} r={10} />
      <path d="M12 16v-4M12 8h.01" />
    </svg>
  );
}

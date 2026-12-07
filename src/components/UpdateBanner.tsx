import { useUpdater } from "../hooks/useUpdater";

/**
 * Slim banner shown only when a newer signed build is available from the
 * update endpoint. Hidden entirely otherwise (incl. dev / offline). The
 * availability itself comes from the Rust background checker, so this appears
 * as soon as the dropdown opens after a release — no manual check needed.
 */
export function UpdateBanner() {
  const { phase, version, notes, error, install } = useUpdater();

  if (phase === "idle" || phase === "checking" || phase === "uptodate") return null;

  const busy = phase === "downloading" || phase === "ready";
  // First non-empty line of the release notes, if any — enough to say what
  // changed without turning the banner into a changelog.
  const headline = notes
    ?.split("\n")
    .map((l) => l.replace(/^[#*\-\s]+/, "").trim())
    .find((l) => l.length > 0);

  return (
    <div className={`update-pill update-banner ${phase === "error" ? "err" : ""}`} role="status">
      {phase === "error" ? (
        <>
          <span className="update-text">Update failed: {error}</span>
          <button className="update-btn" onClick={install}>
            Retry
          </button>
        </>
      ) : (
        <>
          <span className="update-text">
            <span>
              {busy ? "Installing" : "Update available"}
              {version ? ` · v${version}` : ""}
            </span>
            {!busy && headline && <span className="update-notes">{headline}</span>}
          </span>
          <button className="update-btn" onClick={install} disabled={busy}>
            {phase === "downloading"
              ? "Downloading…"
              : phase === "ready"
                ? "Restarting…"
                : "Update & restart"}
          </button>
        </>
      )}
    </div>
  );
}

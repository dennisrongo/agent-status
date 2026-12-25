# Data sources: what is real and what is estimated

[Back to the README](../README.md)

Each provider reports different things. Local data comes from parsing logs on disk; live data is pulled from the provider's API or CLI and is opt-in.

## Claude Code

| Metric | Source | Real? |
| --- | --- | --- |
| Token usage (session / week / model) | `~/.claude/projects/**/*.jsonl` | ✅ exact |
| Cost | derived from per-model pricing | ≈ estimated |
| Reset countdowns | computed from log timestamps | ✅ real |
| "% left" ceilings | editable plan tier (Pro / Max 5× / Max 20×) | ≈ estimated\* |

\* The Pro/Max subscription "weekly % left" has **no public API**, so ceilings are estimates you set by picking your plan.

## GLM / z.ai

| Metric | Source | Real? |
| --- | --- | --- |
| Token / cost (local) | `~/.zai/*.log` — lifecycle only | ❌ shown as `—` |
| 5h / weekly quota (with key) | z.ai monitor API (`/api/monitor/usage/quota/limit`) | ✅ real |
| Monthly tool quota + breakdown (with key) | same endpoint, `TIME_LIMIT` entry | ✅ real |
| Last 7 days chart + per-model tokens (with key) | z.ai monitor API (`/api/monitor/usage/model-usage`) | ✅ real |

## Anthropic (org-level, with admin key)

| Metric | Source | Real? |
| --- | --- | --- |
| Cost | Anthropic Admin Cost API | ✅ real (org-level) |

> Reports **org-level** spend, not your Claude Code subscription quota — it's a separate, complementary metric.

## GitHub Copilot

| Metric | Source | Real? |
| --- | --- | --- |
| Premium-request quota | GitHub `copilot_internal/user` (your editor / `gh` token) | ✅ real (per-user) |
| Session rows (project / model / tokens) | `~/.copilot/session-state/*/events.jsonl` | ✅ exact, but only once a session ends |

> Copilot writes a session's totals when the session shuts down, so a session you're still in shows `—` until you close it. Its second figure is **premium requests**, not dollars.

## Alibaba Bailian

| Metric | Source | Real? |
| --- | --- | --- |
| Usage / quota | Bailian CLI (`bl`) — `bl auth` login | ✅ real (per-account) |

> The console session expires after a few hours, but with OpenAPI AK/SK configured (Settings → Enable auto-refresh) the CLI renews it automatically — the app also retries once on an expired-session error before declaring it dead.

## Kimi Code

| Metric | Source | Real? |
| --- | --- | --- |
| Weekly / 5h quota | Kimi `coding/v1/usages` (the Kimi Code CLI's own OAuth login) | ✅ real (per-user) |
| Extra Usage balance | same endpoint (`boosterWallet`) | ✅ real |
| Session rows (project / model / tokens) | `~/.kimi-code/sessions/**/wire.jsonl` | ✅ exact, per turn |

> Kimi tokens are summed across the main loop **and** every subagent of a session. There's no cost column — the coding plan is flat-rate, so a dollar figure would be invented.

> Kimi access tokens live only ~15 minutes, so an expired login is **renewed in place automatically** using the CLI's stored refresh token (written back to the shared credentials file). Only a dead refresh token asks you to open Kimi Code or run `kimi login` again.

## xAI / Grok Build

| Metric | Source | Real? |
| --- | --- | --- |
| Weekly window (live) | Grok CLI billing `GET /v1/billing?format=credits` | ✅ real (per-user). SuperGrok has **no % ceiling** |
| Token spend (5h / 7d / session) | `$GROK_HOME/sessions/**/updates.jsonl` (`turn_completed.usage.inputTokens`) | ✅ exact, per user turn |
| Session rows (project / model / tokens) | same store + `summary.json` | ✅ exact when billed usage was written; otherwise `—` |

> There is no 5-hour vendor quota like Claude. The “Last 5 hours” tile is local spend from session logs. Cost is always `—` (flat-rate plan). Honor `$GROK_HOME` (default `~/.grok`) the same way `$KIMI_CODE_HOME` works for Moonshot.

> Access tokens last a few hours. An expired login is **renewed in place** from the Grok CLI’s `auth.json` (SpaceXAI OIDC only — `auth.x.ai`) and written back to that file. Only a dead refresh token asks you to run `grok login` again.

## Codex

| Metric | Source | Real? |
| --- | --- | --- |
| 5-hour / weekly quota | `GET https://chatgpt.com/backend-api/wham/usage` via the Codex CLI ChatGPT login | ✅ real (per-user) |
| Extra model limits (e.g. Spark) | same payload (`additional_rate_limits[]`) | ✅ real when present |
| Token spend (5h / 7d / session) | `$CODEX_HOME/sessions/YYYY/MM/DD/*.jsonl` (`event_msg` / `token_count`) | ✅ exact, per turn |
| Session rows (project / model / tokens) | same store + `archived_sessions/*.jsonl` | ✅ exact when `last_token_usage` was written; otherwise last `total_token_usage` |

> `turn_context` is the model source when both it and a token-count row are present. Subagent rollouts are skipped so they aren't double-counted with the parent session. Cost is always `—` (Plus / Pro is a subscription). Honor `$CODEX_HOME` (default `~/.codex`).

> Sign in from Settings with **in-app ChatGPT OAuth** (the same `codex login` flow). The Codex CLI is optional — install it from Settings if you also want local session rows. Access tokens last a few hours and are **renewed in place** in `auth.json`. Only a dead refresh token asks you to reconnect.

## Cursor

| Metric | Source | Real? |
| --- | --- | --- |
| Plan spend vs. limit | Cursor dashboard API (`GetCurrentPeriodUsage`) with your User API Key (`crsr_…`) | ✅ real (per-user) |
| Plan name and billing cycle | same API (`GetPlanInfo`) | ✅ real |
| On-demand spend cap | same API (`GetHardLimit`) | ✅ real when set |
| Today, last 7 days and the chart | same API (`GetFilteredUsageEvents`), up to 1,000 events | ✅ real |

> Create the key in the Cursor Dashboard under **API Keys**. Without one, the app falls back to the key that the Cursor Agent CLI keeps in its own `auth.json`. The API is unofficial, so it can change; when it does, the Cursor tab reports an error and the other providers carry on.

## Sessions ("Recent activity")

Rows come from every CLI that keeps a local session log — Anthropic, Moonshot, xAI, Codex, and GitHub — interleaved by recency. **Z.ai contributes real per-hour rows** from the Z.ai monitor API (`/api/monitor/usage/model-usage`) when an API key is set — one row per active hour with tokens, call count, and the dominant model, covering activity from any machine, not just this one. Without a key it falls back to a single summary row from the local MCP logs. **Alibaba contributes no rows**: `bl` is a one-shot API client with no session store, and when it's wired into another coding agent that agent's logs are indistinguishable from its own.

Anything a provider doesn't record locally shows `—` rather than a zero.

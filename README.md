<p align="center">
  <a href="https://dennisrongo.github.io/agent-status/">
    <img src="docs/readme/hero.webp" alt="Agent Usage Monitor: a small panel under the menu bar with your 5-hour and weekly AI coding limits" width="100%">
  </a>
</p>

<h1 align="center">Agent Usage Monitor</h1>

<p align="center">
  <b>See how much AI coding quota you have left, right in your menu bar or tray.</b><br>
  One panel for Claude Code, Codex, Cursor, GitHub Copilot, Grok, Kimi, Z.ai and Alibaba Bailian.
</p>

<p align="center">
  <a href="https://github.com/dennisrongo/agent-status/releases/latest/download/Agent-Usage-Monitor-macOS.dmg"><img alt="Download for macOS" src="https://img.shields.io/badge/Download_for_macOS-111111?style=for-the-badge&logo=apple&logoColor=white"></a>
  <a href="https://github.com/dennisrongo/agent-status/releases/latest/download/Agent-Usage-Monitor-Windows-setup.exe"><img alt="Download for Windows" src="https://img.shields.io/badge/Download_for_Windows-0067C0?style=for-the-badge"></a>
</p>

<p align="center">
  <a href="https://github.com/dennisrongo/agent-status/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/dennisrongo/agent-status?label=release&color=2ea043"></a>
  <a href="https://github.com/dennisrongo/agent-status/actions/workflows/unit-tests.yml"><img alt="Unit tests" src="https://github.com/dennisrongo/agent-status/actions/workflows/unit-tests.yml/badge.svg?branch=main"></a>
  <a href="LICENSE"><img alt="MIT license" src="https://img.shields.io/badge/license-MIT-2ea043"></a>
  <img alt="macOS and Windows" src="https://img.shields.io/badge/macOS_%C2%B7_Windows-555555">
  <img alt="Built with Tauri 2 and Rust" src="https://img.shields.io/badge/Tauri_2-Rust-24C8DB?logo=tauri&logoColor=white">
</p>

<p align="center">
  <a href="https://dennisrongo.github.io/agent-status/">Website</a> ·
  <a href="#get-started">Get started</a> ·
  <a href="#let-your-agents-check-too">MCP server</a> ·
  <a href="docs/DATA-SOURCES.md">Where the numbers come from</a> ·
  <a href="https://github.com/dennisrongo/agent-status/releases">Releases</a>
</p>

<br>

<p align="center">
  <img src="docs/readme/demo.webp" alt="Opening the panel from the menu bar and going through the providers, sessions and settings" width="820">
</p>

## Why

You are deep in a task and the agent stops: limit reached. Agent Usage Monitor shows that moment coming. Click the icon and you see what is left of every window, when each one resets, and which provider still has room.

## What you get

- **Limits you can read at a glance.** A ring for each window, with a countdown to its reset.
- **Eight providers in one panel.** Switch between them, let the tabs rotate on their own, or hide the ones you don't use.
- **Where the tokens went.** A 7-day chart, a split by model, and your recent sessions with project, model, tokens and cost.
- **A preview without a click.** Hover the tray icon to see the top meters of the provider you choose.
- **Out of your way.** Dock it or let it float, shrink it to a minimal view, and start it at login.
- **Always current.** It refreshes every 30 seconds, or from 10 seconds to 5 minutes if you prefer. New versions are signed and install from inside the app.

<table>
  <tr>
    <td align="center" width="33%"><img src="docs/readme/sessions.webp" alt="Sessions tab with recent sessions from every provider"></td>
    <td align="center" width="33%"><img src="docs/readme/providers.webp" alt="Providers tab with one card for each provider"></td>
    <td align="center" width="33%"><img src="docs/readme/settings.webp" alt="Settings tab with connections and refresh options"></td>
  </tr>
  <tr>
    <td align="center"><b>Sessions</b><br><sub>What ran, on which model, and what it used</sub></td>
    <td align="center"><b>Providers</b><br><sub>Which accounts are connected, with live usage</sub></td>
    <td align="center"><b>Settings</b><br><sub>Sign in, plan, refresh and window options</sub></td>
  </tr>
</table>

<sub>The pictures show the real app with made-up data.</sub>

## Get started

1. Download the app for [macOS](https://github.com/dennisrongo/agent-status/releases/latest/download/Agent-Usage-Monitor-macOS.dmg) or [Windows](https://github.com/dennisrongo/agent-status/releases/latest/download/Agent-Usage-Monitor-Windows-setup.exe) and open it. It lives in the menu bar or tray, not in the Dock.
2. Click the icon. Sessions from tools that keep a log on your computer show up by themselves.
3. Open **Settings** to connect the providers you want live limits for:

| Provider | How it connects | What you see |
| --- | --- | --- |
| **Claude Code** | Sign in from the app | 5-hour and weekly use, tokens, estimated cost |
| **Codex** | Sign in with ChatGPT, or your Codex CLI login | 5-hour and weekly use, tokens |
| **Cursor** | User API key (`crsr_…`) | Plan spend against its limit, today, last 7 days |
| **GitHub Copilot** | Sign in with GitHub | Premium requests |
| **Grok** (xAI) | Your Grok CLI login | Weekly window, tokens |
| **Kimi Code** (Moonshot) | Your Kimi Code login | 5-hour and weekly use, extra balance |
| **Z.ai** | API key | 5-hour and weekly use, monthly tools, tokens by model |
| **Alibaba Bailian** | Bailian CLI login | Usage and quota |

Some figures come straight from the provider and some are estimates. [Where the numbers come from](docs/DATA-SOURCES.md) says which is which. Anything a provider doesn't report shows as `—`, never as a zero.

## Let your agents check too

The app includes a small read-only [MCP](https://modelcontextprotocol.io) server, so an agent can look at your limits before it starts something long:

> Use the agent-status MCP server's get_capacity tool to check which provider has the most 5-hour headroom before we start.

Turn on **Settings → AI agents (MCP)**, flip the switch for Claude Code, Cursor, Codex CLI or Kimi Code, and restart that agent.

| Tool | What it returns |
| --- | --- |
| `get_capacity` | Every provider, with suggested picks |
| `get_provider_status` | One provider in detail |

Agents only ever see a saved snapshot of the numbers, never a key. Setting it up by hand: [docs/MCP.md](docs/MCP.md).

## Your keys stay yours

Keys are encrypted on your computer with AES-256-GCM, using a key derived with Argon2id from this machine's ID. A settings file copied to another computer can't be opened there, and the interface itself never receives a key. The app has no server of its own: it talks to the providers you connect, and to GitHub for updates.

## Build it yourself

```bash
git clone https://github.com/dennisrongo/agent-status.git
cd agent-status
npm install
npm run tauri dev
```

You need Node.js and Rust. The code is a thin React front end on a Rust back end.

| Read | For |
| --- | --- |
| [Development](docs/DEVELOPMENT.md) | Architecture, project layout, tests, icons |
| [Data sources](docs/DATA-SOURCES.md) | Every figure, its source, and whether it is exact |
| [MCP server](docs/MCP.md) | Setup by hand for each agent |
| [Releasing](docs/RELEASE.md) | Signing, notarization and auto-updates |

Found a bug or missing a provider? [Open an issue](https://github.com/dennisrongo/agent-status/issues).

## License

[MIT](LICENSE)

---

<p align="center">
  Made by <a href="https://dennisrongo.com">Dennis Rongo</a> · <a href="https://www.youtube.com/@codingmenace">YouTube</a>
</p>

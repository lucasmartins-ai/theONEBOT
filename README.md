<p align="center">
  <img src="docs/media/mascot.gif" width="720" alt="The theONEBOT mascot, a gold ring with one living eye, thinking, working, waiting for approval and celebrating">
</p>

<h1 align="center">theONEBOT</h1>

<p align="center"><b>One bot to rule them all.</b></p>

<p align="center">
  Run Claude Code, Codex, Antigravity and Grok Build from one local dashboard,<br>
  on the subscriptions you already have.
</p>

<p align="center">
  <a href="https://github.com/lucasmartins-ai/theONEBOT/releases/latest"><b>Download (v0.6.0)</b></a> ·
  <a href="#install">Install</a> ·
  <a href="docs/MANUAL.md">Manual</a> ·
  <a href="CHANGELOG.md">Changelog</a> ·
  <a href="docs/README.pt-BR.md">Português</a>
</p>

![The dashboard: projects on the left, the chats of one project, and a conversation with Claude Code](docs/media/dashboard.jpg)

<p align="center"><sub>Sample projects and chats.</sub></p>

theONEBOT is a small desktop app with a local Rust daemon behind it. It launches the official coding CLIs you installed and signed into, keeps one list of their sessions, routes around rate limits, and shows what each agent is doing, what it changed and what waits for your approval. Everything stays on your computer. Your phone can reach it over your own Tailscale network, or over WhatsApp when running from source on macOS and Linux.

> **Status:** early (v0.6.0). macOS is the platform used every day. The Windows and Linux packages are installed, opened and removed by an automated test, but nobody has used them day to day yet: please report what breaks.

## Why theONEBOT

A lightweight Rust daemon and your system's own webview, without Electron. No telemetry, no theONEBOT account, Apache-2.0. Approvals, git worktrees and swarms all run from your machine.

- **vs [T3 Code](https://github.com/pingdotgg/t3code):** both drive the coding agents you already use; T3 Code's desktop app is built on Electron, theONEBOT's on Rust and the system webview.
- **vs [OpenBot](https://github.com/openbot-hub/openbot):** both run a team of agents on your computer; OpenBot is an Electron app under a noncommercial license, theONEBOT is Apache-2.0.
- **vs [Hermes Agent](https://github.com/NousResearch/hermes-agent):** Hermes is an agent of its own that you connect to models; theONEBOT is a local control panel for the official `claude`, `codex`, `agy` and `grok` CLIs.

## What you get

- **One list of sessions** across the four CLIs, from the dashboard and from your terminal, with failover when one hits its limit.
- **Swarms** of up to 24 workers on a shared `@mention` board, with parallel edits isolated in git worktrees.
- **Approvals** before theONEBOT's own tools push, merge to main or send anything outside. Tools inside each CLI follow that CLI's sandbox: read the [known limits](SECURITY.md#known-limits).
- **Phone access** over your own Tailscale network, or WhatsApp when running from source on macOS and Linux.

The [manual](docs/MANUAL.md#what-it-does) has the full list, and [what it does not do](docs/MANUAL.md#what-it-does-not-do).

## Install

1. **Install and sign in to at least one CLI:** Claude Code, Codex, Antigravity or Grok Build. [Commands for each system](docs/MANUAL.md#1-install-and-sign-in-to-at-least-one-cli).
2. **Download the app** for macOS, Windows or Linux from the [latest release](https://github.com/lucasmartins-ai/theONEBOT/releases/latest). The packages are not signed yet, so your system warns you the first time: [how to allow it](docs/INSTALL.md).
3. **Open theONEBOT,** check your CLIs under **Get started -> Connected accounts**, and send your first message.

Prefer the source? With [Rust](https://rustup.rs) installed, clone the repository and run `cargo run -p nexus-daemon` ([details](docs/MANUAL.md#run-from-source)).

## Documentation

| Guide | What is in it |
|---|---|
| [Manual](docs/MANUAL.md) | How it works, features, limits, configuration, troubleshooting |
| [Install](docs/INSTALL.md) | Each system, data folders, uninstall, building a package |
| [Accounts](docs/ACCOUNTS.md) | CLI subscriptions, extra seats, API keys, local models |
| [Phone access](docs/REMOTE.md) | Tailscale, QR pairing, home Wi-Fi, threat model |
| [WhatsApp](docs/WHATSAPP.md) | Setup from source, commands, voice notes |
| [Signals](docs/SIGNALS.md) | Daily briefings and Ideas from your own script |
| [Security](SECURITY.md) | Reporting a vulnerability, design notes, known limits |
| [Changelog](CHANGELOG.md) | Every release and its notes |

## What does connect to the internet

theONEBOT sends no analytics, crash reports or update checks. These do connect:

- **The CLIs,** to their vendors, with the prompts you send. They may also send their own telemetry.
- **What agents run:** shell commands you allow, scripts, browser tools and MCP servers.
- **Features you turn on:** HTTP API models, the WhatsApp bridge and Tailscale phone access.
- **A second Claude profile,** if you configure one: a short usage check when you open the limits panel.
- **The Windows installer,** to download WebView2 if it is missing.

[Full details](docs/MANUAL.md#what-does-connect-to-the-internet).

## Português

O guia completo em português está em [docs/README.pt-BR.md](docs/README.pt-BR.md).

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md).

## License

[Apache-2.0](LICENSE). The mascots and the icon are original artwork under the same license. theONEBOT is an independent project, not affiliated with Anthropic, OpenAI, Google or xAI, and unrelated to the OneBot chat-protocol standard.

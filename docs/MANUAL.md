# theONEBOT manual

[Português](README.pt-BR.md) · [Back to the README](../README.md) · [Changelog](../CHANGELOG.md)

theONEBOT is a small desktop app with a local Rust daemon behind it. It launches the official coding CLIs you installed and signed into, keeps one list of their sessions, routes around rate limits, and shows what each agent is doing, what it changed and what waits for your approval. theONEBOT stores its data on your computer and sends no telemetry of its own; the CLIs send your prompts to their vendors. Your phone can reach it over your own Tailscale network, or over WhatsApp when running from source on macOS and Linux.

> **Status:** early (v0.7.0). macOS is the platform used every day. The Windows and Linux packages are installed, opened and removed by an automated test, but nobody has used them day to day yet: please report what breaks.

**Contents:** [Core promises](#core-promises) · [Install](#install) · [How it works](#how-it-works) · [Connect WhatsApp](#connect-whatsapp) · [What it does](#what-it-does) · [What it does not do](#what-it-does-not-do) · [On Windows](#on-windows) · [Run from source](#run-from-source) · [Security](#security)

## Core promises

- **Use the subscriptions you already pay for.** Runs directly on your logged-in `claude`, `codex`, `agy` and `grok` CLIs with `$0` default API spend. Optional HTTP API keys stay in the OS Keychain and local Ollama/LM Studio models stay off until you add them.
- **Set up accounts and team seats with clicks.** Open **Get started -> Connected accounts** to add CLI subscriptions, isolated work or QA seats (`.claude-*`), browser OAuth logins, workspace/memory sync, Keychain API keys, or local models without opening a terminal ([docs/ACCOUNTS.md](ACCOUNTS.md)).
- **Calm Studio UI on desktop and phone.** Neutral matte dark and light palettes, disciplined sans-serif typography (monospace reserved strictly for code, paths, diffs and handles), generous reading margins, a single slim top bar, collapsible right Operations drawer, an original geometric SVG icon family, and a first-class 390px mobile layout.
- **Orchestrate Swarm v2 & folderless workspaces.** Coordinate up to 24 workers per Swarm across a shared `@mention` message board (bounded active concurrency, lightweight `inherit` mode for read-only audits/research vs isolated `git worktree` mode for parallel edits, dynamic recruitment, in-flight provider/model switching, and Graph + Replay UI), start new projects without picking a folder (`~/.theonebot/workspaces`), optionally enable the suggested **Regent -> Domain Leads -> 1 Agent per task** preset (for Swarm Hub or WhatsApp `/swarm`), merge safely even when unrelated local WIP exists in the repo, and recover cleanly from conflicts or failed nodes with 1 click.
- **Run 10+ parallel sessions with deterministic organization.** Admits up to 12 external sessions concurrently (10 per account/engine bucket) with a 24-slot FIFO queue, 6 warm Claude Code processes, active-first project/session/swarm sorting, reversible project archiving, and a 0-token bilingual Follow-Up Radar anchored in git/session evidence.
- **Keep one responsive workspace across all four CLIs.** Lists terminal and dashboard sessions side by side, streams replies over throttled `60ms` SSE frames, and lets WhatsApp users trigger intent-matched roles without bypassing `/pin` locks.
- **Pause before risky moves.** Separates tool calls into three policy tiers, executes code tasks inside isolated git worktrees reviewed by a second model family, redacts common secret formats (DLP), and holds pushes, main merges, external commands and sends in the Approvals tray until you approve.
- **Stay local with zero telemetry.** Stores chats, FTS5 memory, approvals and quota cooldowns in SQLite on your machine, binds to loopback (`127.0.0.1`) by default, and sends zero analytics, crash reports or update checks.

## Install

### 1. Install and sign in to at least one CLI

theONEBOT runs the official CLIs you already use in your terminal:

| CLI | macOS / Linux install | Windows install | Sign-in command | Docs |
|---|---|---|---|---|
| **Claude Code** (`claude`) | `curl -fsSL https://claude.ai/install.sh \| bash` | `irm https://claude.ai/install.ps1 \| iex` | `claude` | [Setup](https://code.claude.com/docs/en/setup) |
| **Codex** (`codex`) | `npm install -g @openai/codex` | `npm install -g @openai/codex` | `codex login` | [Repo](https://github.com/openai/codex) |
| **Antigravity** (`agy`) | `curl -fsSL https://antigravity.google/cli/install.sh \| bash` | `irm https://antigravity.google/cli/install.ps1 -OutFile install.ps1; powershell -ExecutionPolicy Bypass -File .\install.ps1; del install.ps1` | `agy login` | [Docs](https://antigravity.google/docs/cli/install) |
| **Grok Build** (`grok`) | `curl -fsSL https://x.ai/cli/unified/install.sh \| bash` | `irm https://x.ai/cli/unified/install.ps1 \| iex` | `grok` | [Docs](https://docs.grok.com/build/overview) |

Code tasks that commit changes also require `git` with `user.name` and `user.email` configured.

### 2. Download the desktop app

Grab the package for your system from the [latest release](https://github.com/lucasmartins-ai/theONEBOT/releases/latest):

| System | File | Then |
|---|---|---|
| macOS 12+, Apple silicon | `…-macos-apple-silicon.dmg` | Drag theONEBOT to Applications |
| macOS 12+, Intel | `…-macos-intel.dmg` | Drag theONEBOT to Applications |
| Windows 10 and 11, 64-bit | `…-windows-x64-setup.exe` | Run it (per-user install, administrator not needed) |
| Windows, portable | `…-windows-x64-portable.zip` | Extract inside your user folder and run `theonebot.exe` |
| Debian, Ubuntu 22.04+ | `theonebot_…_amd64.deb` | `sudo apt install ./theonebot_*_amd64.deb` |
| Other Linux, x86_64 | `…-linux-x86_64.tar.gz` | Install WebKitGTK 4.1, extract and run `./install.sh` |

The packages are not signed by Apple or Microsoft yet, so the OS warns you the first time:
- **macOS:** **System Settings -> Privacy & Security -> Open Anyway** (or `xattr -dr com.apple.quarantine /Applications/theONEBOT.app`).
- **Windows:** **More info -> Run anyway**.

Each release includes `SHA256SUMS.txt`. Full install paths, data directories and uninstall instructions are in [docs/INSTALL.md](INSTALL.md).

### 3. Open and send your first message

1. Launch **theONEBOT**. The desktop app starts `nexus-daemon`, signs the window in, and stops the daemon when you quit.
2. Open **Get started -> Connected accounts** to verify CLIs, add isolated seats (`~/.claude-*`), sign in through browser OAuth, save API keys to the OS Keychain, or scan localhost for Ollama / LM Studio ([docs/ACCOUNTS.md](ACCOUNTS.md)).
3. Launch a multi-agent **Swarm** from the sidebar, open a chat, or add a repository under **Projects**.

## How it works

```
browser / desktop app ──HTTP + SSE── nexus-daemon ──stdin/stdout── claude · codex · agy · grok
                                          │
                                          ├── SQLite ledger (threads, approvals, events, quotas)
                                          ├── 3-tier policy engine + DLP redactor
                                          └── optional sidecars: Playwright browser, WhatsApp (macOS/Linux)
```

1. **You pick a task or send a message** in the desktop app, in a paired phone browser ([docs/REMOTE.md](REMOTE.md)), or in your WhatsApp self-chat ([docs/WHATSAPP.md](WHATSAPP.md)).
2. **The router picks a healthy CLI slot.** `nexus-daemon` runs the official CLI with your local login, streams tokens live, records rate-limit errors in SQLite (`runtime/ledger.db`), fails over to another slot in the role chain, or pauses quota-exhausted tasks (`SUSPENDED_QUOTA`) and resumes them after reset.
3. **Actions are gated by policy tier.** Tier 0 covers read-only checks (on macOS, safe read-only shell commands run inside the macOS sandbox without prompting; on Windows and Linux every shell command asks). Tier 1 covers scoped worktree edits and registered 0-token script crons. Tier 2 holds `git.push`, `git.merge_main`, `shell.exec_outside_worktree`, `pc.input_control`, `whatsapp.send_external`, `fs.delete_recursive` and unallowlisted MCP tools in the **Approvals** tray until you decide.
4. **Code tasks stay isolated until reviewed.** `/code` (and `code.run_task`) checks out a dedicated `git worktree`, executes project test/lint commands, runs a cross-family review (`different_family_than_author`), and waits for your approval before merging.

| Path | What it is |
|---|---|
| `crates/nexus-daemon` | HTTP/SSE API, sessions, warm CLI pool, onboarding, phone remote access |
| `crates/nexus-harness` | CLI drivers, PTY, git worktrees, quota probes |
| `crates/nexus-ledger` | SQLite WAL ledger and migrations |
| `crates/nexus-security` | 3-tier policy engine, DLP redactor, OS keyring |
| `crates/nexus-memory` | 3-layer context compiler, markdown vault FTS5 search |
| `crates/nexus-orchestrator` | Task DAG, cross-model review, durable cron watchdog |
| `crates/nexus-router` | Slot routing, circuit breakers, optional HTTP model adapters |
| `crates/nexus-pc` | Restricted shell, screen capture, dual-track browser bridges |
| `crates/nexus-cli` | The `nexus` admin and chat CLI |
| `crates/nexus-protocol` | Shared protocol types and config schema |
| `dashboard/` | React 19 + Vite + Tailwind v4 UI (`dist/` embedded via `rust-embed`) |
| `apps/desktop` | Native desktop shell (`tao` + `wry`) and cross-platform packager |
| `sidecars/` | Playwright browser (TypeScript) and WhatsApp (Go) sidecars |

## Connect WhatsApp

The WhatsApp bridge connects your own **"Message yourself"** chat in WhatsApp to `nexus-daemon` so you can talk to agents, run 0-token `/` commands, and approve Tier 2 prompts from your phone.

> **Important:** The pre-built desktop app installers do **not** include the WhatsApp sidecar (`nexus-whatsapp`), and Windows is not supported (it uses Unix domain sockets). If you use the desktop app and want phone access without building from source, use **Tailscale Serve + QR pairing** in [docs/REMOTE.md](REMOTE.md). To use WhatsApp on **macOS or Linux**, build and run from source as shown below.

### Quick setup (macOS and Linux, from source)

1. Install [Rust](https://rustup.rs) (stable) and Go 1.26+, then clone and build the Go sidecar:

   ```sh
   git clone https://github.com/lucasmartins-ai/theONEBOT.git theonebot
   cd theonebot
   (cd sidecars/whatsapp-go && go build -o nexus-whatsapp .)
   ```

2. Start `nexus-daemon` in an interactive terminal with WhatsApp enabled:

   ```sh
   NEXUS_START_WHATSAPP=1 cargo run -p nexus-daemon
   ```

   *(Or run `just run-daemon-whatsapp` if you have `just` and `bun` installed.)*

3. Scan the QR code printed in the terminal from WhatsApp on your phone (**Settings -> Linked Devices -> Link a Device**). Credentials are stored locally in `runtime/whatsapp.db`, so future runs reconnect without scanning again.
4. Open your **"Message yourself"** chat in WhatsApp and send `/help` or a regular message.

### What works on WhatsApp and how it stays safe

- **Self-chat only by default (`NEXUS_WA_MODE=self_chat`):** Only messages sent by your account inside your own self-chat are accepted. Forwarded messages from other people are wrapped as quoted context (`<quoted_message>`), never executed as commands. Optional shared-group mode uses `NEXUS_WA_MODE=group` and `NEXUS_WA_GROUP_JID` (still accepts only your own messages, though group members see replies).
- **0-token commands:** `/help`, `/status` (`/quotas`), `/approvals`, `/approve [all|session|code]`, `/reject [all|code]`, `/projects`, `/sessions`, `/claude`, `/agy`, `/codex`, `/grok`, `/code`, `/tasks`, `/cancel`, `/diff`, `/crons`, `/cron`, `/goals`, `/goal`, `/triggers`, `/memory`, `/pin`, `/unpin`, `/auto`, `/balanced`, `/pty`, `/sh`, `/compact`, `/new`.
- **Media and local voice notes:** Accepts images and documents up to 10 MiB (`runtime/artifacts/`), plus voice notes transcribed locally at `$0` API cost when `ffmpeg` and `whisper-cli` + a Whisper GGML model are configured.
- **Push alerts with DLP:** Tier 2 approval prompts and deduplicated cron alerts (6h cooldown) arrive automatically, redacted before leaving the daemon.

Full environment variables, Whisper setup and troubleshooting are in [docs/WHATSAPP.md](WHATSAPP.md).

## What it does

- **Unified session list across 4 CLIs and multiple profiles:** Lists sessions created in theONEBOT and in your terminal, filters Claude sessions per profile seat when more than one is configured, and resumes directly in the dashboard.
- **Swarms Mission Control & Live Operations Isle:** Decomposes multi-step tasks across parallel agent nodes with DAG visualization, `.worktreeinclude` file copying into isolated git worktrees, live step streaming, and explicit merge approvals.
- **Click-only account setup & hot-reload routing:** Adds CLI subscriptions, isolated `.claude-*` seats with workspace/memory sync, OS Keychain API keys, and Ollama/LM Studio endpoints from **Get started -> Connected accounts** ([docs/ACCOUNTS.md](ACCOUNTS.md)).
- **Warm Claude Code pool & fast streaming:** Keeps a live `claude` process per session to skip startup overhead and pushes `60ms` throttled live frames over reactive SSE channels.
- **Quota-aware failover & smart WhatsApp routing:** Tracks slot health and reset cooldowns in SQLite, switches across healthy subscriptions on failure, auto-resumes `SUSPENDED_QUOTA` tasks once quota resets, and routes WhatsApp text or voice intents to matching model roles (`wa_router`) while honoring `/pin` overrides.
- **Isolated code tasks (`git worktree`):** Runs repo tasks in dedicated worktrees, executes configured or detected test/lint checks, triggers cross-family review, and shows diffs before merging.
- **3-tier policy engine, Approvals tray & DLP:** Gates destructive or external actions in Tier 2, supports scoped/timed `/auto` rules, and masks secrets before router and WhatsApp delivery.
- **3-layer memory & vault search:** Combines curated notes, episodic compaction (every 16 messages), and sub-5ms SQLite FTS5 search over an optional markdown/Obsidian folder (`config/memory.local.toml`).
- **Automation built in:** Schedules 0-token shell scripts and agent cron jobs, runs continuous goals and command triggers, exposes stdio MCP servers (`config/mcp.local.toml`), and includes an embedded PTY terminal.
- **Phone access:** Connects over encrypted Tailscale Serve with single-use QR pairing (90-day device tokens) or optional home Wi-Fi LAN mode ([docs/REMOTE.md](REMOTE.md)).
- **Optional briefings & Ideas:** Generates morning, midday and evening briefings when you wire your own JSON `NEXUS_HARVESTER_SCRIPT` ([docs/SIGNALS.md](SIGNALS.md)).
- **Bilingual UI & mascot:** Switches between English (default) and Portuguese across the dashboard, WhatsApp and notifications, paired with a live gold-ring mascot (also pixel-art and terminal themes).

## What it does not do

- **Collect telemetry or phone home.** There are zero analytics, crash reports or update checks. Nobody, including the authors, knows when you install or open the app.
- **Read or steal CLI OAuth tokens.** Login status comes strictly from each CLI's official status command (`claude auth status --json`, `codex login status`, `agy login --status`), except reading the email address in Claude Code's `.claude.json` solely to separate usage stats across two profiles.
- **Require API keys or host your data.** Optional HTTP models (OpenAI/Anthropic/Gemini APIs or local Ollama) stay off unless you configure them. Everything runs locally on your machine.
- **Bypass vendor quotas or account limits.** If your CLI subscription hits its 5-hour or weekly cap, theONEBOT puts that slot in cooldown, tries another configured CLI, or pauses the task until the limit resets.
- **Ship WhatsApp or Playwright sidecars in the desktop installers or on Windows.** Both sidecars run on macOS and Linux when built/started from source (`NEXUS_START_WHATSAPP=1` for WhatsApp; Windows lacks Unix domain sockets).
- **Reply to other people on WhatsApp.** It reads only your self-chat (or one configured group where only your messages trigger it) and never replies to external contacts on your behalf.
- **Replace the sandbox inside each external CLI.** Sessions spawned inside `claude`, `codex`, `agy` or `grok` run non-interactively using each CLI's own autonomous flags inside its sandbox. Open only projects you trust and review [SECURITY.md](../SECURITY.md#known-limits).
- **Ship Apple/Microsoft code-signed binaries yet.** First launch shows an OS security prompt; verify downloads against `SHA256SUMS.txt`.

### What does connect to the internet

theONEBOT sends no analytics, crash reports or update checks. These do connect:

- **The CLIs.** Prompts you send go to the vendor of the CLI that answers. Those CLIs may also send their own telemetry unless you turn it off in each CLI's settings. For Claude Code, set `DISABLE_TELEMETRY=1` and `DISABLE_ERROR_REPORTING=1` in the `env` block of its settings (its docs note this can make Remote Control unavailable).
- **What agents run.** Shell commands you allow, scripts, browser tools and MCP servers you configure can reach any address.
- **Features you explicitly turn on.** HTTP API model slots, the WhatsApp bridge and Tailscale phone access.
- **Second Claude profile usage check.** If you configure a second Claude profile via `NEXUS_CLAUDE_PROFILE_DIR`, opening the limits panel can send that account one short Haiku check, at most once every 10 minutes, to read its usage window.
- **The Windows installer** downloads Microsoft Edge WebView2 if it is not installed on the machine.

## On Windows

Chat, sessions, approvals, PTY terminal and diffs run on Windows with two current limits:

- Every shell command run through theONEBOT asks for your approval (same as Linux; macOS runs safe read-only commands inside the macOS sandbox without asking).
- Projects must live inside your user folder.
- The WhatsApp sidecar, Playwright browser sidecar and screen capture are disabled on Windows.

## Run from source

Needs [Rust](https://rustup.rs) (stable). `dashboard/dist` is committed in the repository so you do not need a Node toolchain just to run it. First build takes a few minutes.

```bash
git clone https://github.com/lucasmartins-ai/theONEBOT.git theonebot
cd theonebot
cargo run -p nexus-daemon
```

Open the URL printed in the interactive terminal (`http://127.0.0.1:4747/#token=...`) to sign in automatically. Your state stays in `runtime/` inside the folder.

Optional toolchains:
- **Edit the dashboard UI:** [Bun](https://bun.sh) and [`just`](https://github.com/casey/just)
- **Run the WhatsApp bridge:** Go 1.26+ (macOS / Linux)
- **Build desktop installers:** see [docs/INSTALL.md](INSTALL.md#build-a-package-locally)

```bash
just run-daemon              # rebuild the dashboard, then start nexus-daemon
just run-daemon-whatsapp     # rebuild dashboard + Go sidecar, start with WhatsApp enabled
just test                    # cargo test --workspace
just dev-ui                  # dashboard dev server (Vite)
cargo run -p nexus-cli -- --help   # the `nexus` admin CLI
```

### If something does not work

| What you see | What to do |
|---|---|
| "No coding assistant is ready on this computer" | Open **Get started**, install or sign in to one CLI in your terminal, click **Check again** (or restart the desktop app) and resend. |
| Browser asks for an access code | Open the `#token=...` link printed when `nexus-daemon` started, or paste the token from `runtime/.daemon-token`. The desktop app signs in automatically. |
| Port 4747 is already in use | The desktop app automatically picks the next free port and saves it to `config/policies.toml` (unless Tailscale phone access is on or `config/policies.local.toml` exists). From source, edit `bind_addr` in `config/policies.local.toml`. |
| "Task paused by quota" | Your CLI reached its usage limit. theONEBOT keeps the checkpoint and resumes the task automatically when the limit resets. |
| `sidecar binary not built yet` | Run `(cd sidecars/whatsapp-go && go build -o nexus-whatsapp .)` before starting with `NEXUS_START_WHATSAPP=1`. See [docs/WHATSAPP.md](WHATSAPP.md). |

### Configuration

`nexus-daemon` listens on `http://127.0.0.1:4747` by default and prints the sign-in link only to an interactive terminal, never to a log file. Configuration loads in order from `config/*.local.toml` (git-ignored), then `config/*.toml`, then `config/*.example.toml`. Run from the repository root or set `NEXUS_HOME` to a folder holding `config/`.

- **Click-only accounts, team seats, keys & Ollama:** Configure everything in **Get started -> Connected accounts** ([docs/ACCOUNTS.md](ACCOUNTS.md)), which writes `config/accounts.local.toml` and `config/routing.local.toml` and stores API keys in the OS Keychain without restarting.
- **Manual TOML customization:** Copy any example file (`accounts`, `routing`, `policies`, `projects`, `memory`, `mcp`) to `config/<name>.local.toml` to tune quotas, vault paths or MCP servers, or pass `NEXUS_CLAUDE_PROFILE_DIR=.claude-work` in environment config.
- **Copy ignored files into worktrees:** Add paths to `.worktreeinclude` at a repo root so new task/swarm worktrees copy local env or asset files cleanly.
- **Optional CLI keys:** Store keys from the UI or via `cargo run -p nexus-cli -- keys set <name>`.
- **Phone access:** [docs/REMOTE.md](REMOTE.md)
- **WhatsApp bridge:** [docs/WHATSAPP.md](WHATSAPP.md)
- **Daily briefings & Ideas:** [docs/SIGNALS.md](SIGNALS.md)

## Security

The daemon binds to loopback by default and every API request requires a token (`runtime/.daemon-token` or a paired phone token). Remote access stays off until enabled; read the threat model in [docs/REMOTE.md](REMOTE.md) first. Report vulnerabilities privately through [SECURITY.md](../SECURITY.md).

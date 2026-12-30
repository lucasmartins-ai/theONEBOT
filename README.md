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
  <a href="#core-promises">Promises</a> ·
  <a href="#install">Install</a> ·
  <a href="#how-it-works">How it works</a> ·
  <a href="#connect-whatsapp">WhatsApp</a> ·
  <a href="docs/ACCOUNTS.md">Accounts</a> ·
  <a href="docs/INSTALL.md">Guides</a> ·
  <a href="#português">Português</a>
</p>

![The dashboard: projects on the left, the chats of one project, and a conversation with Claude Code](docs/media/dashboard.jpg)

<p align="center"><sub>Sample projects and chats.</sub></p>

theONEBOT is a small desktop app with a local Rust daemon behind it. It launches the official coding CLIs you installed and signed into, keeps one list of their sessions, routes around rate limits, and shows what each agent is doing, what it changed and what waits for your approval. Everything stays on your computer. Your phone can reach it over your own Tailscale network, or over WhatsApp when running from source on macOS and Linux.

> **Status:** early (v0.6.0). macOS is the platform used every day. The Windows and Linux packages are installed, opened and removed by an automated test, but nobody has used them day to day yet: please report what breaks.

## Core promises

- **Use the subscriptions you already pay for.** Runs directly on your logged-in `claude`, `codex`, `agy` and `grok` CLIs with `$0` default API spend. Optional HTTP API keys stay in the OS Keychain and local Ollama/LM Studio models stay off until you add them.
- **Set up accounts and team seats with clicks.** Open **Get started -> Connected accounts** to add CLI subscriptions, isolated work or QA seats (`.claude-*`), browser OAuth logins, workspace/memory sync, Keychain API keys, or local models without opening a terminal ([docs/ACCOUNTS.md](docs/ACCOUNTS.md)).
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

Each release includes `SHA256SUMS.txt`. Full install paths, data directories and uninstall instructions are in [docs/INSTALL.md](docs/INSTALL.md).

### 3. Open and send your first message

1. Launch **theONEBOT**. The desktop app starts `nexus-daemon`, signs the window in, and stops the daemon when you quit.
2. Open **Get started -> Connected accounts** to verify CLIs, add isolated seats (`~/.claude-*`), sign in through browser OAuth, save API keys to the OS Keychain, or scan localhost for Ollama / LM Studio ([docs/ACCOUNTS.md](docs/ACCOUNTS.md)).
3. Launch a multi-agent **Swarm** from the sidebar, open a chat, or add a repository under **Projects**.

## How it works

```
browser / desktop app ──HTTP + SSE── nexus-daemon ──stdin/stdout── claude · codex · agy · grok
                                          │
                                          ├── SQLite ledger (threads, approvals, events, quotas)
                                          ├── 3-tier policy engine + DLP redactor
                                          └── optional sidecars: Playwright browser, WhatsApp (macOS/Linux)
```

1. **You pick a task or send a message** in the desktop app, in a paired phone browser ([docs/REMOTE.md](docs/REMOTE.md)), or in your WhatsApp self-chat ([docs/WHATSAPP.md](docs/WHATSAPP.md)).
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

> **Important:** The pre-built desktop app installers do **not** include the WhatsApp sidecar (`nexus-whatsapp`), and Windows is not supported (it uses Unix domain sockets). If you use the desktop app and want phone access without building from source, use **Tailscale Serve + QR pairing** in [docs/REMOTE.md](docs/REMOTE.md). To use WhatsApp on **macOS or Linux**, build and run from source as shown below.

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

Full environment variables, Whisper setup and troubleshooting are in [docs/WHATSAPP.md](docs/WHATSAPP.md).

## What it does

- **Unified session list across 4 CLIs and multiple profiles:** Lists sessions created in theONEBOT and in your terminal, filters Claude sessions per profile seat when more than one is configured, and resumes directly in the dashboard.
- **Swarms Mission Control & Live Operations Isle:** Decomposes multi-step tasks across parallel agent nodes with DAG visualization, `.worktreeinclude` file copying into isolated git worktrees, live step streaming, and explicit merge approvals.
- **Click-only account setup & hot-reload routing:** Adds CLI subscriptions, isolated `.claude-*` seats with workspace/memory sync, OS Keychain API keys, and Ollama/LM Studio endpoints from **Get started -> Connected accounts** ([docs/ACCOUNTS.md](docs/ACCOUNTS.md)).
- **Warm Claude Code pool & fast streaming:** Keeps a live `claude` process per session to skip startup overhead and pushes `60ms` throttled live frames over reactive SSE channels.
- **Quota-aware failover & smart WhatsApp routing:** Tracks slot health and reset cooldowns in SQLite, switches across healthy subscriptions on failure, auto-resumes `SUSPENDED_QUOTA` tasks once quota resets, and routes WhatsApp text or voice intents to matching model roles (`wa_router`) while honoring `/pin` overrides.
- **Isolated code tasks (`git worktree`):** Runs repo tasks in dedicated worktrees, executes configured or detected test/lint checks, triggers cross-family review, and shows diffs before merging.
- **3-tier policy engine, Approvals tray & DLP:** Gates destructive or external actions in Tier 2, supports scoped/timed `/auto` rules, and masks secrets before router and WhatsApp delivery.
- **3-layer memory & vault search:** Combines curated notes, episodic compaction (every 16 messages), and sub-5ms SQLite FTS5 search over an optional markdown/Obsidian folder (`config/memory.local.toml`).
- **Automation built in:** Schedules 0-token shell scripts and agent cron jobs, runs continuous goals and command triggers, exposes stdio MCP servers (`config/mcp.local.toml`), and includes an embedded PTY terminal.
- **Phone access:** Connects over encrypted Tailscale Serve with single-use QR pairing (90-day device tokens) or optional home Wi-Fi LAN mode ([docs/REMOTE.md](docs/REMOTE.md)).
- **Optional briefings & Ideas:** Generates morning, midday and evening briefings when you wire your own JSON `NEXUS_HARVESTER_SCRIPT` ([docs/SIGNALS.md](docs/SIGNALS.md)).
- **Bilingual UI & mascot:** Switches between English (default) and Portuguese across the dashboard, WhatsApp and notifications, paired with a live gold-ring mascot (also pixel-art and terminal themes).

## What it does not do

- **Collect telemetry or phone home.** There are zero analytics, crash reports or update checks. Nobody, including the authors, knows when you install or open the app.
- **Read or steal CLI OAuth tokens.** Login status comes strictly from each CLI's official status command (`claude auth status --json`, `codex login status`, `agy login --status`), except reading the email address in Claude Code's `.claude.json` solely to separate usage stats across two profiles.
- **Require API keys or host your data.** Optional HTTP models (OpenAI/Anthropic/Gemini APIs or local Ollama) stay off unless you configure them. Everything runs locally on your machine.
- **Bypass vendor quotas or account limits.** If your CLI subscription hits its 5-hour or weekly cap, theONEBOT puts that slot in cooldown, tries another configured CLI, or pauses the task until the limit resets.
- **Ship WhatsApp or Playwright sidecars in the desktop installers or on Windows.** Both sidecars run on macOS and Linux when built/started from source (`NEXUS_START_WHATSAPP=1` for WhatsApp; Windows lacks Unix domain sockets).
- **Reply to other people on WhatsApp.** It reads only your self-chat (or one configured group where only your messages trigger it) and never replies to external contacts on your behalf.
- **Replace the sandbox inside each external CLI.** Sessions spawned inside `claude`, `codex`, `agy` or `grok` run non-interactively using each CLI's own autonomous flags inside its sandbox. Open only projects you trust and review [SECURITY.md](SECURITY.md#known-limits).
- **Ship Apple/Microsoft code-signed binaries yet.** First launch shows an OS security prompt; verify downloads against `SHA256SUMS.txt`.

### What does connect to the internet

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
- **Build desktop installers:** see [docs/INSTALL.md](docs/INSTALL.md#build-a-package-locally)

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
| `sidecar binary not built yet` | Run `(cd sidecars/whatsapp-go && go build -o nexus-whatsapp .)` before starting with `NEXUS_START_WHATSAPP=1`. See [docs/WHATSAPP.md](docs/WHATSAPP.md). |

### Configuration

`nexus-daemon` listens on `http://127.0.0.1:4747` by default and prints the sign-in link only to an interactive terminal, never to a log file. Configuration loads in order from `config/*.local.toml` (git-ignored), then `config/*.toml`, then `config/*.example.toml`. Run from the repository root or set `NEXUS_HOME` to a folder holding `config/`.

- **Click-only accounts, team seats, keys & Ollama:** Configure everything in **Get started -> Connected accounts** ([docs/ACCOUNTS.md](docs/ACCOUNTS.md)), which writes `config/accounts.local.toml` and `config/routing.local.toml` and stores API keys in the OS Keychain without restarting.
- **Manual TOML customization:** Copy any example file (`accounts`, `routing`, `policies`, `projects`, `memory`, `mcp`) to `config/<name>.local.toml` to tune quotas, vault paths or MCP servers, or pass `NEXUS_CLAUDE_PROFILE_DIR=.claude-work` in environment config.
- **Copy ignored files into worktrees:** Add paths to `.worktreeinclude` at a repo root so new task/swarm worktrees copy local env or asset files cleanly.
- **Optional CLI keys:** Store keys from the UI or via `cargo run -p nexus-cli -- keys set <name>`.
- **Phone access:** [docs/REMOTE.md](docs/REMOTE.md)
- **WhatsApp bridge:** [docs/WHATSAPP.md](docs/WHATSAPP.md)
- **Daily briefings & Ideas:** [docs/SIGNALS.md](docs/SIGNALS.md)

## Security

The daemon binds to loopback by default and every API request requires a token (`runtime/.daemon-token` or a paired phone token). Remote access stays off until enabled; read the threat model in [docs/REMOTE.md](docs/REMOTE.md) first. Report vulnerabilities privately through [SECURITY.md](SECURITY.md).

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md).

## License

[Apache-2.0](LICENSE). The mascots and the icon are original artwork under the same license. theONEBOT is an independent project, not affiliated with Anthropic, OpenAI, Google or xAI, and unrelated to the OneBot chat-protocol standard.

---

## Português

**Um bot para a todos governar.**

O theONEBOT roda Claude Code, Codex, Antigravity e Grok Build em um painel local único, usando as assinaturas que você já paga. É um app desktop com um daemon Rust local que abre as CLIs oficiais em que você já fez login, reúne todas as sessões em uma lista, contorna limites de cota com failover, e mostra em tempo real o que cada agente está fazendo, o que alterou e o que espera sua aprovação. Tudo fica no seu computador. O celular acessa pela sua rede privada Tailscale, ou pelo WhatsApp ao rodar pelo código no macOS e no Linux.

### Principais promessas

- **Use as assinaturas que você já tem.** Roda direto nas suas CLIs logadas (`claude`, `codex`, `agy` e `grok`) com custo padrão de `$0` em APIs pagas. Chaves HTTP ficam no Cofre do sistema operacional e modelos locais Ollama/LM Studio só entram se você cadastrar.
- **Cadastre contas e perfis de equipe sem terminal.** Abra **Começar -> Contas conectadas** para adicionar novas assinaturas, perfis isolados de trabalho ou QA (`.claude-*`), fazer login OAuth pelo navegador, sincronizar projetos confiados e memórias, salvar chaves no Cofre ou detectar servidores locais ([docs/ACCOUNTS.md](docs/ACCOUNTS.md#portugu%C3%AAs)).
- **Interface Studio limpa no computador e no celular.** Paleta neutra fosca nos modos escuro e claro, tipografia sans-serif legível (monoespaçada reservada a código, caminhos, diffs e `@handles`), margens amplas, barra superior enxuta, painel **Operações ao vivo** recolhido por padrão, família própria de ícones SVG geométricos e navegação mobile repensada do zero.
- **Orquestre o Swarm v2 e workspaces sem pasta.** Coordene até 24 workers por Swarm em um mural compartilhado com `@menções` (concorrência ativa limitada, modo leve `inherit` para auditorias/pesquisa vs `git worktree` isolado para edições paralelas, recrutamento dinâmico, troca de provedor/modelo ao vivo em pausa por cota e visualização em Grafo + Replay), crie projetos sem escolher pasta (`~/.theonebot/workspaces`), ative opcionalmente o modo **Regente -> Líderes -> 1 Agente por tarefa**, faça merge com segurança mesmo com WIP local não relacionado e recupere nós falhos com 1 clique.
- **Rode mais de 10 sessões em paralelo com organização determinística.** Suporta até 12 sessões externas simultâneas (10 por bucket de perfil/motor) com fila FIFO de 24 posições, 6 processos aquecidos do Claude Code, ordenação ativos-primeiro, arquivamento reversível de projetos e Radar de Follow-up de 0 tokens com busca fuzzy bilíngue ancorada em evidências reais.
- **Painel ágil em 4 CLIs.** Lista conversas criadas no painel e no terminal, mantém o processo do Claude Code aquecido por conversa para pular espera de boot, entrega streaming ao vivo em quadros de `60ms` e classifica mensagens ou áudios do WhatsApp sem ignorar travas de `/pin`.
- **Trava humana antes de ações arriscadas.** Separa ações em três camadas de política, executa tarefas de código em `git worktree` isolado com revisão por outra família de modelo, mascara segredos (DLP) e segura `git push`, merge na `main`, comandos externos e envios na bandeja **Aprovações** até você liberar.
- **Privacidade local real.** Histórico, memória FTS5, aprovações e cooldowns ficam no SQLite da sua máquina (`127.0.0.1` por padrão), sem telemetria, analytics, relatório automático de erro nem checagem de atualização.

### Como instalar

#### 1. Instale e faça login em pelo menos uma CLI

| CLI | Instalação macOS / Linux | Instalação Windows | Login |
|---|---|---|---|
| **Claude Code** (`claude`) | `curl -fsSL https://claude.ai/install.sh \| bash` | `irm https://claude.ai/install.ps1 \| iex` | `claude` |
| **Codex** (`codex`) | `npm install -g @openai/codex` | `npm install -g @openai/codex` | `codex login` |
| **Antigravity** (`agy`) | `curl -fsSL https://antigravity.google/cli/install.sh \| bash` | `irm https://antigravity.google/cli/install.ps1 -OutFile install.ps1; powershell -ExecutionPolicy Bypass -File .\install.ps1; del install.ps1` | `agy login` |
| **Grok Build** (`grok`) | `curl -fsSL https://x.ai/cli/unified/install.sh \| bash` | `irm https://x.ai/cli/unified/install.ps1 \| iex` | `grok` |

Para tarefas de código que fazem commit, configure também `user.name` e `user.email` no `git`.

#### 2. Baixe o app desktop

Baixe o arquivo do seu sistema na [última versão](https://github.com/lucasmartins-ai/theONEBOT/releases/latest):

| Sistema | Arquivo | Depois |
|---|---|---|
| macOS 12+, Apple Silicon | `…-macos-apple-silicon.dmg` | Arraste o theONEBOT para Aplicativos |
| macOS 12+, Intel | `…-macos-intel.dmg` | Arraste o theONEBOT para Aplicativos |
| Windows 10 e 11, 64 bits | `…-windows-x64-setup.exe` | Execute (instala só no seu usuário, sem administrador) |
| Windows, portátil | `…-windows-x64-portable.zip` | Extraia na pasta do usuário e execute `theonebot.exe` |
| Debian, Ubuntu 22.04+ | `theonebot_…_amd64.deb` | `sudo apt install ./theonebot_*_amd64.deb` |
| Outros Linux, x86_64 | `…-linux-x86_64.tar.gz` | Instale WebKitGTK 4.1, extraia e rode `./install.sh` |

Os pacotes ainda não são assinados pela Apple nem pela Microsoft, então o sistema avisa na primeira abertura:
- **macOS:** **Ajustes do Sistema -> Privacidade e Segurança -> Abrir Mesmo Assim** (ou `xattr -dr com.apple.quarantine /Applications/theONEBOT.app`).
- **Windows:** **Mais informações -> Executar assim mesmo**.

Cada release inclui `SHA256SUMS.txt`. Passo a passo completo e desinstalação em [docs/INSTALL.md](docs/INSTALL.md#instalar-o-theonebot-app-desktop).

#### 3. Abra e envie a primeira mensagem

1. Abra o **theONEBOT**. O app sobe o `nexus-daemon` ao abrir, autentica a janela e encerra o daemon ao fechar.
2. Entre em **Começar -> Contas conectadas** para verificar suas CLIs, criar perfis isolados (`.claude-*`), entrar pelo navegador, salvar chaves no Cofre do SO ou detectar Ollama / LM Studio ([docs/ACCOUNTS.md](docs/ACCOUNTS.md#portugu%C3%AAs)).
3. Crie um **Swarm** pela barra lateral, envie uma mensagem no chat ou cadastre um repositório em **Projetos**.

### Como funciona

1. **Você envia o pedido** pelo app desktop, pelo navegador do celular pareado ([docs/REMOTE.md](docs/REMOTE.md)) ou pelo seu chat próprio no WhatsApp ([docs/WHATSAPP.md](docs/WHATSAPP.md)).
2. **O roteador escolhe um slot saudável.** O `nexus-daemon` chama a CLI oficial autenticada, mostra a resposta ao vivo, registra rate limits e cooldowns no SQLite (`runtime/ledger.db`), troca para outro slot da cadeia se houver falha, ou pausa a tarefa (`SUSPENDED_QUOTA`) e retoma sozinho quando a cota volta.
3. **As ações passam pelas camadas de política.** Tier 0 faz leituras automáticas (no macOS, comandos de leitura seguros rodam no sandbox do sistema sem perguntar; no Windows e no Linux todo comando pede confirmação). Tier 1 cobre edições dentro do worktree e crons script de zero tokens. Tier 2 exige aprovação em **Aprovações** (ou `/approve` no WhatsApp) para `git.push`, `git.merge_main`, comandos fora do worktree, controle de tela/PC, envios externos, remoção recursiva e ferramentas MCP fora da lista segura.
4. **Tarefas de código rodam isoladas.** O `/code` cria um `git worktree` próprio, roda testes e lint configurados no projeto, passa por revisão com outra família de modelo e só faz merge após sua aprovação.

### Como colocar no WhatsApp

A ponte de WhatsApp liga o seu chat próprio (**"Mensagem para si mesmo"**) ao `nexus-daemon` para enviar prompts, rodar comandos `/` sem gastar tokens e aprovar ações Tier 2 direto do celular.

> **Importante:** Os instaladores desktop (`.dmg`, `.deb`, `.tar.gz`, `.exe`) **não** trazem o sidecar `nexus-whatsapp`, e o recurso não funciona no Windows (depende de socket Unix). Quem usa o app desktop pronto pode acessar pelo celular usando **Tailscale Serve + QR code** em [docs/REMOTE.md](docs/REMOTE.md). Para usar o WhatsApp no **macOS ou Linux**, rode pelo código-fonte conforme os passos abaixo.

1. Instale [Rust](https://rustup.rs) (stable) e Go 1.26+, clone o repositório e compile o sidecar Go:

   ```sh
   git clone https://github.com/lucasmartins-ai/theONEBOT.git theonebot
   cd theonebot
   (cd sidecars/whatsapp-go && go build -o nexus-whatsapp .)
   ```

2. Suba o `nexus-daemon` em um terminal interativo com a variável ligada:

   ```sh
   NEXUS_START_WHATSAPP=1 cargo run -p nexus-daemon
   ```

   *(Ou `just run-daemon-whatsapp` se tiver `just` e `bun` instalados.)*

3. Leia o QR code impresso no terminal pelo WhatsApp do celular (**Configurações -> Dispositivos conectados -> Conectar aparelho**). A sessão fica salva em `runtime/whatsapp.db` para reconectar sozinho depois.
4. Abra sua conversa com você mesmo no WhatsApp e mande `/help` ou qualquer mensagem.

- **Segurança no WhatsApp:** Por padrão (`NEXUS_WA_MODE=self_chat`), só responde mensagens enviadas por você para você mesmo. Mensagens encaminhadas de terceiros entram apenas como citação (`<quoted_message>`), nunca como comando. Para usar em um grupo específico, defina `NEXUS_WA_MODE=group` e `NEXUS_WA_GROUP_JID` (apenas suas mensagens acionam o bot, mas todos no grupo leem as respostas).
- **Comandos 0-token e mídia:** Suporta `/help`, `/status`, `/quotas`, `/approvals`, `/approve`, `/reject`, `/projects`, `/sessions`, `/claude`, `/agy`, `/codex`, `/grok`, `/code`, `/tasks`, `/cancel`, `/diff`, `/crons`, `/cron`, `/goals`, `/goal`, `/triggers`, `/memory`, `/pin`, `/unpin`, `/auto`, `/balanced`, `/pty`, `/sh`, `/compact` e `/new`. Aceita imagens/documentos de até 10 MiB e transcreve notas de voz localmente a `$0` com `ffmpeg` + `whisper-cli` + modelo GGML.

Guia completo, variáveis de ambiente e solução de problemas em [docs/WHATSAPP.md](docs/WHATSAPP.md#whatsapp-no-theonebot).

### O que faz

- **Uma lista de sessões para 4 CLIs e múltiplos perfis**, incluindo filtro por perfil Claude quando há mais de uma conta ativa e retomada direta no painel.
- **Swarm v2 (mural compartilhado, Grafo + Replay e Operações ao vivo)**, com até 24 workers por Swarm (modo leitura `inherit` ou `git worktree` isolado com `.worktreeinclude`), recrutamento dinâmico, troca de modelo em pausa por cota e aprovação explícita de merge.
- **Cadastro de contas sem terminal:** adicione assinaturas, perfis `.claude-*` com sincronização de projetos/memórias, chaves de API no Cofre do SO e servidores locais Ollama/LM Studio em **Começar -> Contas conectadas** com hot-reload instantâneo ([docs/ACCOUNTS.md](docs/ACCOUNTS.md#portugu%C3%AAs)).
- **Processo aquecido do Claude Code e streaming rápido** em quadros de `60ms` sobre eventos reativos SSE, reduzindo latência entre turnos.
- **Roteamento com failover, retomada de cotas e intenção no WhatsApp (`wa_router`),** classificando mensagens de texto e voz para o papel adequado enquanto preserva `/pin` e trava de revisão entre famílias de modelo.
- **Tarefas de código isoladas em `git worktree`**, com detecção e execução de testes, revisão por outra família de modelo e visualização de diffs antes do merge.
- **Bandeja de aprovações (3 camadas) + redação DLP** de chaves e segredos antes de enviar ao modelo ou ao WhatsApp.
- **Memória em 3 camadas**, com notas curadas, compactação episódica automática (a cada 16 mensagens) e busca FTS5 em pasta markdown/Obsidian opcional (`config/memory.local.toml`).
- **Automações locais:** terminal PTY, crons de script (0 tokens) e de agente, metas contínuas, gatilhos por comando e servidores MCP stdio (`config/mcp.local.toml`).
- **Acesso pelo celular** via Tailscale Serve com HTTPS e QR code (ou Wi-Fi local opcional) em [docs/REMOTE.md](docs/REMOTE.md).
- **Briefings diários e Ideias** automáticos quando você conecta seu próprio script JSON via `NEXUS_HARVESTER_SCRIPT` ([docs/SIGNALS.md](docs/SIGNALS.md)).
- **Inglês e português:** inglês como padrão; ao mudar para português no painel, o idioma de WhatsApp, feed e notificações muda junto.

### O que não faz

- **Não coleta telemetria nem manda relatórios de erro.** Não existe analytics, crash report nem verificação remota de atualização.
- **Não lê nem copia seus tokens OAuth das CLIs.** Apenas consulta o comando de status oficial de cada CLI (lendo somente o e-mail no `.claude.json` para separar uso entre duas contas Claude).
- **Não exige chaves de API nem usa nuvem própria.** Tudo roda e fica salvo localmente na pasta do aplicativo.
- **Não burla limites das assinaturas.** Quando uma conta bate no teto de 5h ou semanal, ele coloca o slot em cooldown, troca para outro ou pausa a tarefa até o reset.
- **Não inclui WhatsApp nem navegador Playwright nos instaladores desktop nem no Windows.** Esses dois sidecars rodam no macOS e no Linux a partir do código-fonte (o Windows não tem Unix domain socket).
- **Não responde terceiros no WhatsApp.** Só escuta seu chat próprio (ou um grupo fixado onde apenas mensagens suas disparam comandos).
- **Não substitui o sandbox interno de cada CLI.** Como não há terminal interativo anexado, as CLIs rodam com flags autônomas dentro dos próprios sandboxes; abra apenas projetos confiáveis e leia [SECURITY.md](SECURITY.md#known-limits).
- **Ainda não tem assinatura digital da Apple/Microsoft.** Na primeira execução o sistema pede confirmação; valide o download pelo `SHA256SUMS.txt`.

### No Windows

Chat, sessões, aprovações, terminal PTY e diffs funcionam no Windows, com estas diferenças atuais:

- Todo comando shell executado pelo theONEBOT pede sua aprovação (igual ao Linux).
- Os projetos precisam ficar dentro da sua pasta de usuário.
- Sidecars de WhatsApp, navegador Playwright e captura de tela ficam desabilitados.

### Rodar pelo código

Precisa do [Rust](https://rustup.rs) (stable). A pasta `dashboard/dist` já vem compilada no repositório, então você não precisa de Node/Bun só para rodar o servidor. A primeira compilação leva alguns minutos.

```bash
git clone https://github.com/lucasmartins-ai/theONEBOT.git theonebot
cd theonebot
cargo run -p nexus-daemon
```

Abra o link exibido no terminal (`http://127.0.0.1:4747/#token=...`) para entrar direto. Os dados ficam em `runtime/`.

### Se algo não funcionar

| Sintoma | O que fazer |
|---|---|
| "Nenhum assistente de código está pronto" | Abra **Começar**, instale ou faça login em uma CLI no terminal, clique em **Verificar de novo** (ou reabra o app) e reenvie. |
| O navegador pede código de acesso | Use o link completo com `#token=...` impresso ao subir o daemon, ou cole o código salvo em `runtime/.daemon-token`. |
| Porta 4747 ocupada | O app desktop escolhe a próxima porta livre sozinho e salva em `config/policies.toml` (exceto com Tailscale ligado ou `config/policies.local.toml`). Pelo código, ajuste `bind_addr` em `config/policies.local.toml`. |
| "Tarefa pausada por cota" | A CLI atingiu o limite; o theONEBOT guarda o checkpoint e retoma sozinho quando a cota reseta. |
| `sidecar binary not built yet` | Compile `(cd sidecars/whatsapp-go && go build -o nexus-whatsapp .)` antes de rodar com `NEXUS_START_WHATSAPP=1`. Veja [docs/WHATSAPP.md](docs/WHATSAPP.md#whatsapp-no-theonebot). |

### Privacidade e guias

- Contas, perfis isolados, chaves no Cofre e Ollama: [docs/ACCOUNTS.md](docs/ACCOUNTS.md#portugu%C3%AAs)
- Instalação desktop e pacotes: [docs/INSTALL.md](docs/INSTALL.md#instalar-o-theonebot-app-desktop)
- Acesso pelo celular (Tailscale / Wi-Fi): [docs/REMOTE.md](docs/REMOTE.md)
- Ponte de WhatsApp (macOS / Linux): [docs/WHATSAPP.md](docs/WHATSAPP.md#whatsapp-no-theonebot)
- Briefings e Ideias com script próprio: [docs/SIGNALS.md](docs/SIGNALS.md)
- Limites de segurança: [SECURITY.md](SECURITY.md#known-limits)
- O que acessa a internet: [What does connect to the internet](#what-does-connect-to-the-internet)

Licença [Apache-2.0](LICENSE). Projeto independente, sem vínculo com Anthropic, OpenAI, Google ou xAI, nem com o padrão de chat OneBot.

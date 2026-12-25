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
  <a href="https://github.com/lucasmartins-ai/theONEBOT/releases/latest"><b>Download for macOS, Windows or Linux</b></a> ·
  <a href="#install">Install</a> ·
  <a href="docs/INSTALL.md">Guide</a> ·
  <a href="#português">Português</a>
</p>

![The dashboard: projects on the left, the chats of one project, and a conversation with Claude Code](docs/media/dashboard.jpg)

<p align="center"><sub>Sample projects and chats.</sub></p>

theONEBOT is a small desktop app with a local daemon behind it. It starts the official coding
CLIs you installed and signed into, keeps one list of their sessions, and shows what each
agent is doing, what it changed and what is waiting for your approval. Everything runs on
your computer. Your phone can reach it over your own Tailscale network.

> **Status:** early (0.1). macOS is the platform used every day. The Windows and Linux
> packages are installed, opened and removed by an automated test, but nobody has used them
> day to day yet: please report what breaks.

## Install

1. Install at least one of these CLIs and sign in to it, as you would to use it in a terminal:
   `claude`, `codex`, `agy` (Antigravity) or `grok`.
2. Download the file for your system from the [latest release](https://github.com/lucasmartins-ai/theONEBOT/releases/latest):

   | System | File | Then |
   |---|---|---|
   | macOS, Apple silicon | `…-macos-apple-silicon.dmg` | Drag theONEBOT to Applications |
   | macOS, Intel | `…-macos-intel.dmg` | Drag theONEBOT to Applications |
   | Windows 10 and 11, 64-bit | `…-windows-x64-setup.exe` | Run it. No administrator needed |
   | Debian, Ubuntu 22.04+ | `theonebot_…_amd64.deb` | `sudo apt install ./theonebot_*_amd64.deb` |
   | Other Linux, x86_64 | `…-linux-x86_64.tar.gz` | Extract it and run `./install.sh` |

3. Open theONEBOT. **Get started** shows which CLIs are ready and the command for each missing
   step. With one of them ready, open the chat and send a message.

The packages are not signed by Apple or Microsoft yet, so the system warns you the first time.
On macOS: **System Settings → Privacy & Security → Open Anyway**. On Windows: **More info → Run
anyway**. Each release lists SHA-256 checksums. Details and uninstall steps are in
[docs/INSTALL.md](docs/INSTALL.md).

## What you get

- **One session list across four CLIs**, including sessions you started in a terminal, with
  resume from the dashboard.
- **A warm Claude Code process per session**, so a follow-up message skips start-up and
  session reload.
- **One approvals tray** for actions you want to see before they run, with a policy engine
  (three tiers), secret redaction (DLP) and scoped, time-limited auto-approval.
- **Desktop app** for macOS, Windows and Linux: a small native window around the dashboard that
  starts the daemon when it opens and stops it when it closes.
- **First-run checklist** that shows which CLIs are installed and signed in, with the install
  and login command for the rest.
- **Phone access** through Tailscale Serve and QR pairing, optional LAN mode. See
  [docs/REMOTE.md](docs/REMOTE.md).
- **A mascot that tells you what is going on**: a ring with one living eye that thinks, works,
  waits for you, celebrates or falls asleep with the agent. Pixel-art and terminal looks too.
- Also in the box: projects and git worktrees, diffs, a PTY terminal, cron jobs, goals, a
  markdown-vault memory with SQLite FTS5 search, MCP servers, and an optional WhatsApp
  bridge.
- **Daily briefings and Ideas**, off until you connect a script of yours that prints your
  signals. See [docs/SIGNALS.md](docs/SIGNALS.md).
- **English and Portuguese.** English by default. The language you pick in the dashboard also
  applies to WhatsApp, the feed and notifications.

## What it does not do

- It has no telemetry, analytics, crash reports or update check. Nobody, including the
  authors, learns that you installed it.
- It does not read the CLIs' login tokens. Each CLI talks to its own vendor exactly as it does
  in your terminal.
- It needs no API keys. Optional HTTP model slots (a local Ollama, your own endpoint, a vendor
  API with your key) are off by default.
- It is not a hosted service. Your chats, memory and settings stay in its folder on your
  computer.

### What does connect to the internet

- **The CLIs.** What you write goes to the vendor of the CLI that answers. They may also send
  their own usage data: theONEBOT does not change those settings, so turn them off in each CLI
  if you want. For Claude Code, set `DISABLE_TELEMETRY=1` and `DISABLE_ERROR_REPORTING=1` in
  the `env` block of its settings (its docs warn that this can make Remote Control
  unavailable).
- **What agents run.** Shell commands, scripts, the browser tools and the MCP servers you add
  can reach any address.
- **What you turn on.** HTTP model slots, the WhatsApp bridge and Tailscale phone access.
- **Usage limits.** If you keep a second Claude profile (see
  [Configuration](#configuration)), opening the usage panel can send that account one very
  short Haiku request, at most every 10 minutes, to read its limits.
- **The Windows installer** downloads Microsoft's WebView2 if the computer does not have it.

## On Windows

The chat, sessions, approvals, terminal and diffs are built for Windows. Differences today:

- Every shell command an agent runs through theONEBOT asks for your approval. The same goes for
  Linux. On macOS, commands that only read run without asking, inside the system's sandbox.
- Projects must be inside your user folder.
- The browser and WhatsApp sidecars and screen capture are not available, and say so.

## Run from source

Needs [Rust](https://rustup.rs) (stable). The dashboard comes already built. The first build takes
a few minutes.

```bash
git clone https://github.com/lucasmartins-ai/theONEBOT.git theonebot
cd theonebot
cargo run -p nexus-daemon
```

Open the link it prints in the terminal. The link signs you in, and the browser stays signed
in. Stop it with Ctrl-C. Your data stays in `runtime/`, inside the folder.

Only to change the dashboard: [Bun](https://bun.sh) and [just](https://github.com/casey/just).
Only for the WhatsApp sidecar: Go. To build an installer, see
[docs/INSTALL.md](docs/INSTALL.md#build-a-package-locally).

### If something does not work

| What you see | What to do |
|---|---|
| "No coding assistant is ready on this computer" | Open **Get started**, install or sign in to one CLI, tap **Check again** and send the message again. |
| The browser asks for an access code | Open the link printed in the terminal, or paste the code saved in `runtime/.daemon-token`. The desktop app signs in by itself. |
| Port 4747 is taken | The desktop app switches to the next free port by itself. From source, close the other program, or copy `config/policies.example.toml` to `config/policies.local.toml` and change `bind_addr`. |
| "Task paused by quota" | Your CLI hit its usage limit. theONEBOT resumes the task by itself when the limit resets. |

### Configuration

The daemon listens on `http://127.0.0.1:4747`. It prints the sign-in link only to an
interactive terminal, never to a log. It reads `config/*.local.toml` first, then `config/*.toml`, then the
`config/*.example.toml` files, so it starts with neutral defaults. Copy an example to
`config/<name>.local.toml` (git-ignored) to change it. Run it from the repo root, or set
`NEXUS_HOME` to a folder that has a `config/` directory.

The WhatsApp bridge answers only messages you send yourself, and only in your own chat. Text
you forward from someone else is read as a quote, never as a command.
Besides `self_chat`, list your own WhatsApp ids, comma-separated, in
`THEONEBOT_OWNER_CHAT_IDS`. To talk to it in one group instead, set `NEXUS_WA_MODE=group` and
`NEXUS_WA_GROUP_JID` to that group's id: everyone in the group then reads the answers.

If you keep a second Claude profile in a `.claude-…` folder of your home, set
`NEXUS_CLAUDE_PROFILE_DIR` to its name (for example `.claude-work`): new Claude sessions
then run on that account, and sessions from both profiles are listed.

Other commands:

```bash
just run-daemon        # rebuild the dashboard, then start the daemon
just test              # cargo test --workspace
just dev-ui            # dashboard dev server (Vite)
cargo run -p nexus-cli -- --help    # the `nexus` CLI
```

## How it works

```
browser / desktop app ──HTTP + SSE── nexus-daemon ──stdin/stdout── claude · codex · agy · grok
                                          │
                                          ├── SQLite ledger (sessions, approvals, events, usage)
                                          ├── policy engine + DLP
                                          └── optional sidecars: Playwright browser, WhatsApp
```

| Path | What it is |
|---|---|
| `crates/nexus-daemon` | HTTP/SSE API, sessions, live process pool, onboarding, remote access |
| `crates/nexus-harness` | CLI drivers, PTY, git worktrees, quota probes |
| `crates/nexus-ledger` | SQLite ledger and migrations |
| `crates/nexus-security` | policy engine, DLP, keyring |
| `crates/nexus-memory` | context compiler, markdown vault search |
| `crates/nexus-orchestrator` | task DAG, cron runner |
| `crates/nexus-router` | slot routing, optional HTTP model adapters |
| `crates/nexus-pc` | browser and computer-use bridges |
| `crates/nexus-cli` | the `nexus` command |
| `crates/nexus-protocol` | shared types and config schema |
| `dashboard/` | React 19 + Vite + Tailwind v4 dashboard (`dist/` is committed so the daemon serves it without a Node toolchain) |
| `apps/desktop` | native desktop shell (tao + wry), packaging script |
| `sidecars/` | Playwright browser (TypeScript) and WhatsApp (Go) sidecars |

## Security

The daemon binds to loopback by default and every API call needs a token. Remote access is
off until you turn it on; read the threat model in [docs/REMOTE.md](docs/REMOTE.md) before
you do. To report a vulnerability, see [SECURITY.md](SECURITY.md).

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md).

## License

[Apache-2.0](LICENSE). The mascots and the icon are original artwork under the same license.
theONEBOT is an independent project, not affiliated with Anthropic, OpenAI, Google or xAI, and
unrelated to the OneBot chat-protocol standard.

---

## Português

**Um bot para a todos governar.**

O theONEBOT roda Claude Code, Codex, Antigravity e Grok Build num painel local só, com as
assinaturas que você já tem. É um app de computador com um daemon local: ele abre as CLIs
oficiais em que você já fez login, mostra todas as sessões numa lista, o que cada agente está
fazendo, o que mudou e o que espera sua aprovação. Tudo roda no seu computador; o celular
acessa pela sua rede Tailscale, se você ligar.

### Instalar

1. Instale uma das quatro CLIs (`claude`, `codex`, `agy` ou `grok`) e entre na sua conta, como
   faria para usar no terminal.
2. Baixe o arquivo do seu sistema na [última versão](https://github.com/lucasmartins-ai/theONEBOT/releases/latest):

   | Sistema | Arquivo | Depois |
   |---|---|---|
   | macOS, Apple Silicon | `…-macos-apple-silicon.dmg` | Arraste o theONEBOT para Aplicativos |
   | macOS, Intel | `…-macos-intel.dmg` | Arraste o theONEBOT para Aplicativos |
   | Windows 10 e 11, 64 bits | `…-windows-x64-setup.exe` | Execute. Não pede administrador |
   | Debian, Ubuntu 22.04+ | `theonebot_…_amd64.deb` | `sudo apt install ./theonebot_*_amd64.deb` |
   | Outros Linux, x86_64 | `…-linux-x86_64.tar.gz` | Extraia e rode `./install.sh` |

3. Abra o theONEBOT. A tela **Começar** mostra quais CLIs estão prontas e o comando de cada passo
   que falta. Com uma delas pronta, abra o chat e mande uma mensagem.

Os pacotes ainda não são assinados pela Apple nem pela Microsoft, então o sistema avisa na
primeira vez. No macOS: **Ajustes do Sistema → Privacidade e Segurança → Abrir Mesmo Assim**. No
Windows: **Mais informações → Executar assim mesmo**. O passo a passo e a desinstalação estão em
[docs/INSTALL.md](docs/INSTALL.md#instalar-o-theonebot-app-desktop).

O idioma padrão é o inglês. Escolha português no painel e as mensagens do WhatsApp, do feed e das
notificações mudam junto.

### Rodar pelo código

Precisa do [Rust](https://rustup.rs). A primeira compilação leva alguns minutos.

```bash
git clone https://github.com/lucasmartins-ai/theONEBOT.git theonebot
cd theonebot
cargo run -p nexus-daemon
```

Abra o link que aparece no terminal: ele já entra na sua conta. Se o navegador pedir um código de
acesso, cole o que está em `runtime/.daemon-token`. Se aparecer "Nenhum assistente de código está
pronto", abra **Começar**, resolva o passo que falta, toque em **Verificar de novo** e reenvie a
mensagem.

- Acesso pelo celular: [docs/REMOTE.md](docs/REMOTE.md)
- Briefings diários e Ideias, com um script seu: [docs/SIGNALS.md](docs/SIGNALS.md)

### Privacidade

O theONEBOT não tem telemetria, estatística de uso, relatório de erro nem checagem de atualização,
e não lê os tokens de login das CLIs. Conversas, memória e ajustes ficam numa pasta do seu
computador. Vai para a internet o que você escreve para a CLI que responde, o que os agentes rodam
(comandos, scripts, navegador, servidores MCP) e o que você ligar (WhatsApp, Tailscale, modelos por
HTTP). As CLIs podem mandar dados de uso próprios: desligue nos ajustes de cada uma. A lista completa
está em [What does connect to the internet](#what-does-connect-to-the-internet), e os limites de
segurança em [SECURITY.md](SECURITY.md#known-limits).

Licença [Apache-2.0](LICENSE). Projeto independente, sem vínculo com Anthropic, OpenAI, Google ou xAI, nem
com o padrão de chat OneBot.

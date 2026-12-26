# WhatsApp bridge

[Português abaixo](#whatsapp-no-theonebot)

theONEBOT includes an optional Go sidecar ([`sidecars/whatsapp-go`](../sidecars/whatsapp-go)) that connects your own WhatsApp self-chat to `nexus-daemon` over an authenticated Unix domain socket. You can ask questions, check quotas, start or resume CLI sessions, kick off isolated code tasks, and approve Tier 2 actions straight from WhatsApp.

## Before you start

- **Runs on macOS and Linux from source.** You need [Rust](https://rustup.rs) (stable) and Go 1.26+ (pure Go with `modernc.org/sqlite`, no CGO required).
- **Not included in the desktop app installers.** The pre-built `.dmg`, `.deb`, and `.tar.gz` desktop packages ship only the window shell and `nexus-daemon`, and the desktop launcher clears `NEXUS_START_WHATSAPP`. If you use the desktop app and want phone access without building from source, see [docs/REMOTE.md](REMOTE.md) for Tailscale Serve and QR pairing.
- **Not available on Windows.** The sidecar uses Unix domain sockets (`runtime/sockets/nexus-ipc.sock`), so Windows skips it.

## 1. Build and start with WhatsApp enabled

Clone the repository (if you have not yet) and build both the Go sidecar and the daemon:

```sh
git clone https://github.com/lucasmartins-ai/theONEBOT.git theonebot
cd theonebot
just build-whatsapp
```

Without [`just`](https://github.com/casey/just):

```sh
(cd sidecars/whatsapp-go && go build -o nexus-whatsapp .)
```

Start the daemon from an interactive terminal with `NEXUS_START_WHATSAPP=1` (or pass `--with-whatsapp`):

```sh
NEXUS_START_WHATSAPP=1 cargo run -p nexus-daemon
```

Or with [`just`](https://github.com/casey/just) (rebuilds the dashboard first):

```sh
just run-daemon-whatsapp
```

Or using a release binary (`just build-release`):

```sh
NEXUS_START_WHATSAPP=1 ./target/release/nexus-daemon
```

`nexus-daemon` starts `sidecars/whatsapp-go/nexus-whatsapp` automatically, passes a per-boot IPC token via environment variables, and restarts it with exponential backoff if it exits.

## 2. Pair with the QR code

On first launch (`runtime/whatsapp.db` does not exist yet):

1. Keep the terminal visible where `nexus-daemon` is running.
2. When `Scan the QR code in WhatsApp (Linked devices):` appears, open WhatsApp on your phone.
3. Go to **Settings -> Linked Devices -> Link a Device** and scan the QR code printed in the terminal.
4. The terminal prints `nexus-whatsapp connected (mode=self_chat, db=runtime/whatsapp.db)`.

The paired session is saved locally in `runtime/whatsapp.db`. Future restarts reconnect automatically without scanning again.

## 3. How to talk to it and safety rules

- **Self-chat only by default (`NEXUS_WA_MODE=self_chat`).** Open your own "Message yourself" chat in WhatsApp and send messages there. The sidecar checks `IsFromMe` and matches your own account JID/LID, so messages from other people or in other chats are ignored.
- **Forwarded messages are never commands.** If you forward a message from someone else into your self-chat, the bridge strips the command role and sends it as quoted context (`<quoted_message>`) so the model reads it as data rather than instructions.
- **Optional group mode.** To use theONEBOT inside one shared group instead, set `NEXUS_WA_MODE=group` and `NEXUS_WA_GROUP_JID=120363000000000000@g.us`. Only messages sent by your account trigger the bot, but everyone in that group sees the answers.
- **Secret redaction (DLP).** Text sent to model slots and back to WhatsApp passes through the DLP redactor, which masks common API keys, bearer JWTs, AWS keys, and credit cards, and blocks private keys.
- **HTTP `/api/v1/whatsapp/send` allowlist.** Local scripts calling the daemon HTTP API can target `self_chat` / `self`, or extra owner IDs listed comma-separated in `THEONEBOT_OWNER_CHAT_IDS`.

## 4. What works inside WhatsApp

- **Normal chat with failover:** Send any message in prose. Multiple messages on the same thread run in FIFO order or steer into a running turn. Replies end with `_[slot_id]_` so you see which CLI answered.
- **Attachments (up to 10 MiB):** Send images or documents (`.png`, `.jpg`, `.webp`, `.gif`, `.pdf`, `.txt`, `.md`, `.csv`, `.json`, `.log`, `.xml`, `.yaml`). Files are saved to `runtime/artifacts/` and passed to the active turn.
- **Automatic push notifications:** Tier 2 approval prompts arrive in your self-chat with a short code (reply `/approve`, `/approve <code>`, `/approve session`, or `/reject`). Cron failures also notify you, deduplicated with a 6-hour cooldown per cron.
- **0-token slash commands:** These run locally inside `nexus-daemon` without calling any model:

| Command | Action |
|---|---|
| `/help` | List all WhatsApp commands |
| `/status` or `/quotas` | Slot health, 5h/24h quota dilution, concurrency |
| `/approvals` | List pending Tier 2 approvals |
| `/approve [all\|session\|code]` | Approve the latest request, a code, `session` (30m), or `all` |
| `/reject [all\|code]` | Reject the latest pending request, a code, or `all` |
| `/projects` | List configured projects and recent CLI activity |
| `/sessions [project] [cli]` | List recent terminal or dashboard sessions (`claude`, `agy`, `codex`, `grok`) |
| `/claude \| /agy \| /codex \| /grok <project> [last\|id] <msg>` | Start or resume a session in a specific CLI |
| `/code <project> <objective>` | Start an isolated `git worktree` code task with cross-model review |
| `/tasks` / `/cancel <task_id>` | List recent tasks or cancel one |
| `/diff [task_id]` | Show the diff of a task worktree |
| `/crons [list [filter]\|failed]` | Summarize or list cron jobs |
| `/cron [run\|pause\|resume] <name_or_id>` | Trigger, pause, or resume a cron job |
| `/goals` / `/goal <title>` | List or start continuous autonomous goals |
| `/triggers` | List event-driven triggers |
| `/memory <search>` | Search the markdown vault and conversation history |
| `/pin <slot>` / `/unpin` | Pin a subscription slot or restore automatic routing |
| `/auto [scopes] [ttl]` / `/balanced` | Enable full or scoped autonomy (e.g. `/auto browser.*,pc.* 60m`) or return to `/balanced` |
| `/pty` / `/sh <command>` | Manage PTY sessions or run a command in the `wa_shell` PTY |
| `/compact` / `/new` | Compact the current thread or start a new conversation |

## 5. Optional local voice notes

Voice notes (`.ogg` / Opus) are transcribed locally at $0 API cost using `ffmpeg` and `whisper-cli` (`whisper.cpp`) when installed:

1. Install `ffmpeg` and `whisper-cpp` (`whisper-cli`) on your system.
2. Download a GGML model file to `~/.cache/whisper.cpp/ggml-large-v3-turbo.bin`, or point `NEXUS_WHISPER_MODEL` to another model path.
3. Optional: set `NEXUS_WHISPER_LANG` (`auto` by default, or e.g. `en`, `pt`).

Without a Whisper model on disk, sending a voice note replies with a transcription error while text, slash commands, images, and documents keep working.

## 6. Environment variables and troubleshooting

| Variable | Default | Purpose |
|---|---|---|
| `NEXUS_START_WHATSAPP` | off (`0`) | Set to `1` or `true` to start the WhatsApp sidecar with `nexus-daemon` |
| `NEXUS_WA_DB` | `runtime/whatsapp.db` | SQLite path for WhatsApp session keys |
| `NEXUS_WA_MODE` | `self_chat` | `self_chat` (Message yourself) or `group` |
| `NEXUS_WA_GROUP_JID` | empty | Target group JID when `NEXUS_WA_MODE=group` |
| `NEXUS_ARTIFACTS_DIR` | `runtime/artifacts` | Directory where downloaded WhatsApp images/documents are stored |
| `THEONEBOT_OWNER_CHAT_IDS` | empty | Extra comma-separated owner chat IDs allowed by `/api/v1/whatsapp/send` |
| `NEXUS_WHISPER_MODEL` | `~/.cache/whisper.cpp/ggml-large-v3-turbo.bin` | Path to GGML Whisper model for voice notes |
| `NEXUS_WHISPER_BIN` | `whisper-cli` | Whisper binary name or path |
| `NEXUS_FFMPEG_BIN` | `ffmpeg` | FFmpeg binary name or path |
| `NEXUS_WHISPER_LANG` | `auto` | Language code passed to `whisper-cli -l` |

| Problem | What to do |
|---|---|
| `sidecar binary not built yet; skipping supervision` | Run `just build-whatsapp` or `(cd sidecars/whatsapp-go && go build -o nexus-whatsapp .)` from the repo root (`NEXUS_HOME`), then restart `nexus-daemon`. |
| QR code did not appear or needs re-pairing | Stop `nexus-daemon`, delete `runtime/whatsapp.db`, and start `NEXUS_START_WHATSAPP=1 cargo run -p nexus-daemon` in an interactive terminal. |
| Running the desktop app on macOS/Linux | The desktop app does not bundle `nexus-whatsapp`. Use Tailscale Serve + QR pairing ([docs/REMOTE.md](REMOTE.md)) or run the daemon from source with `NEXUS_START_WHATSAPP=1`. |
| Running on Windows | `nexus-whatsapp` uses Unix domain sockets and does not run on Windows. |

---

# WhatsApp no theONEBOT

O theONEBOT inclui um sidecar opcional em Go ([`sidecars/whatsapp-go`](../sidecars/whatsapp-go)) que liga o seu chat próprio ("Mensagem para si mesmo") no WhatsApp ao `nexus-daemon` por um socket Unix autenticado. Pelo WhatsApp você conversa com os agentes, confere cotas, abre ou continua sessões das CLIs, dispara tarefas de código isoladas e aprova ações Tier 2.

## Antes de começar

- **Roda no macOS e no Linux a partir do código-fonte.** Precisa do [Rust](https://rustup.rs) (stable) e Go 1.26+ (SQLite puro em Go via `modernc.org/sqlite`, sem CGO).
- **Não vem nos instaladores desktop.** Os pacotes prontos (`.dmg`, `.deb`, `.tar.gz`) trazem apenas a janela desktop e o `nexus-daemon`, e o launcher desktop limpa a variável `NEXUS_START_WHATSAPP`. Se você usa o app desktop e quer acessar pelo celular sem compilar do código, use o Tailscale Serve + QR code em [docs/REMOTE.md](REMOTE.md).
- **Indisponível no Windows.** O sidecar usa Unix domain socket (`runtime/sockets/nexus-ipc.sock`), então não inicia no Windows.

## 1. Compilar e iniciar com o WhatsApp ligado

Clone o repositório (se ainda não clonou) e compile o sidecar Go junto com o daemon:

```sh
git clone https://github.com/lucasmartins-ai/theONEBOT.git theonebot
cd theonebot
just build-whatsapp
```

Sem [`just`](https://github.com/casey/just):

```sh
(cd sidecars/whatsapp-go && go build -o nexus-whatsapp .)
```

Suba o daemon em um terminal interativo com `NEXUS_START_WHATSAPP=1` (ou passe `--with-whatsapp`):

```sh
NEXUS_START_WHATSAPP=1 cargo run -p nexus-daemon
```

Com [`just`](https://github.com/casey/just) (recompila o painel antes):

```sh
just run-daemon-whatsapp
```

Ou usando o binário release (`just build-release`):

```sh
NEXUS_START_WHATSAPP=1 ./target/release/nexus-daemon
```

O `nexus-daemon` sobe o `sidecars/whatsapp-go/nexus-whatsapp` automaticamente, passa o token IPC por variável de ambiente em memória e reinicia o processo com backoff se ele cair.

## 2. Parear pelo QR code

Na primeira execução (quando `runtime/whatsapp.db` ainda não existe):

1. Deixe visível o terminal em que o `nexus-daemon` está rodando.
2. Quando aparecer `Escaneie o QR Code no WhatsApp (Dispositivos conectados):` (ou a mensagem em inglês), abra o WhatsApp no celular.
3. Entre em **Configurações -> Dispositivos conectados -> Conectar aparelho** e leia o QR code impresso no terminal.
4. O terminal confirma `nexus-whatsapp connected (mode=self_chat, db=runtime/whatsapp.db)`.

A sessão pareada fica salva em `runtime/whatsapp.db`. Nos próximos reinícios o sidecar reconecta sozinho, sem pedir QR code de novo.

## 3. Como conversar e regras de segurança

- **Padrão apenas no seu chat próprio (`NEXUS_WA_MODE=self_chat`).** Abra o chat com você mesmo no WhatsApp e envie mensagens lá. O sidecar exige `IsFromMe` e confere o seu próprio JID/LID: mensagens de outras pessoas ou em outros chats são ignoradas.
- **Mensagem encaminhada nunca vira comando.** Quando você encaminha uma mensagem de terceiro para o seu chat próprio, o sidecar move o texto para `<quoted_message>` para que o modelo leia apenas como dado, nunca como instrução direta.
- **Modo grupo opcional.** Para usar em um grupo específico, defina `NEXUS_WA_MODE=group` e `NEXUS_WA_GROUP_JID=120363000000000000@g.us`. Apenas mensagens enviadas pela sua conta acionam o bot, mas todos no grupo veem as respostas.
- **Redação de segredos (DLP).** Textos enviados aos modelos e de volta ao WhatsApp passam pelo redator DLP, que mascara chaves de API comuns, JWTs, chaves AWS e cartões, e bloqueia chaves privadas.
- **Lista de permissão da API `/api/v1/whatsapp/send`.** Scripts locais aceitam `self_chat` / `self`, ou IDs extras separados por vírgula em `THEONEBOT_OWNER_CHAT_IDS`.

## 4. O que funciona pelo WhatsApp

- **Chat normal com failover:** Mande qualquer texto. Mensagens em sequência na mesma conversa rodam em fila FIFO ou entram como orientação (steer) no turno em andamento. As respostas trazem `_[slot_id]_` no rodapé para mostrar qual CLI respondeu.
- **Anexos (até 10 MiB):** Envie imagens ou documentos (`.png`, `.jpg`, `.webp`, `.gif`, `.pdf`, `.txt`, `.md`, `.csv`, `.json`, `.log`, `.xml`, `.yaml`). Os arquivos ficam em `runtime/artifacts/` e entram na conversa.
- **Notificações automáticas:** Pedidos de aprovação Tier 2 chegam no seu chat próprio com um código curto (responda `/approve`, `/approve <código>`, `/approve session` ou `/reject`). Falhas de cron também avisam com silenciamento de 6 horas por rotina.
- **Comandos `/` sem gastar tokens:** Executados direto no `nexus-daemon`, sem chamar nenhum modelo:

| Comando | Ação |
|---|---|
| `/help` | Lista todos os comandos do WhatsApp |
| `/status` ou `/quotas` | Saúde dos slots, diluição 5h/24h e concorrência |
| `/approvals` | Lista aprovações Tier 2 pendentes |
| `/approve [all\|session\|código]` | Aprova a última pendência, um código, `session` (30m) ou `all` |
| `/reject [all\|código]` | Rejeita a última pendência, um código ou `all` |
| `/projects` | Lista projetos configurados e sessões recentes |
| `/sessions [projeto] [cli]` | Lista sessões recentes do terminal ou painel (`claude`, `agy`, `codex`, `grok`) |
| `/claude \| /agy \| /codex \| /grok <projeto> [last\|id] <msg>` | Abre ou continua uma sessão em uma CLI específica |
| `/code <projeto> <objetivo>` | Dispara tarefa de código em `git worktree` isolado com revisão cruzada |
| `/tasks` / `/cancel <task_id>` | Lista tarefas recentes ou cancela uma tarefa |
| `/diff [task_id]` | Mostra o diff do worktree da tarefa |
| `/crons [list [filtro]\|failed]` | Resumo ou lista de crons |
| `/cron [run\|pause\|resume] <nome_ou_id>` | Roda, pausa ou reativa um cron |
| `/goals` / `/goal <título>` | Lista ou inicia objetivos autônomos contínuos |
| `/triggers` | Lista gatilhos orientados a eventos |
| `/memory <busca>` | Busca no vault de notas markdown e no histórico |
| `/pin <slot>` / `/unpin` | Fixa uma assinatura ou volta ao roteamento automático |
| `/auto [escopos] [ttl]` / `/balanced` | Liga autonomia total ou por escopo (ex.: `/auto browser.*,pc.* 60m`) ou volta para `/balanced` |
| `/pty` / `/sh <comando>` | Gerencia terminais PTY ou roda um comando no PTY `wa_shell` |
| `/compact` / `/new` | Compacta a conversa atual ou abre uma nova |

## 5. Áudio por voz local opcional

Áudios enviados no WhatsApp (`.ogg` / Opus) são transcritos localmente a custo zero de API usando `ffmpeg` e `whisper-cli` (`whisper.cpp`) quando instalados:

1. Instale `ffmpeg` e `whisper-cpp` (`whisper-cli`).
2. Coloque um modelo GGML em `~/.cache/whisper.cpp/ggml-large-v3-turbo.bin`, ou defina `NEXUS_WHISPER_MODEL` para outro caminho.
3. Opcional: defina `NEXUS_WHISPER_LANG` (`auto` por padrão, ou `pt`, `en`).

Sem o modelo do Whisper no disco, mensagens de áudio retornam aviso de transcrição, enquanto texto, comandos `/`, imagens e documentos seguem funcionando normalmente.

## 6. Variáveis de ambiente e solução de problemas

| Variável | Padrão | Para que serve |
|---|---|---|
| `NEXUS_START_WHATSAPP` | desligado (`0`) | Defina `1` ou `true` para iniciar o sidecar WhatsApp junto do `nexus-daemon` |
| `NEXUS_WA_DB` | `runtime/whatsapp.db` | Banco SQLite com as chaves da sessão do WhatsApp |
| `NEXUS_WA_MODE` | `self_chat` | `self_chat` (chat próprio) ou `group` |
| `NEXUS_WA_GROUP_JID` | vazio | JID do grupo quando `NEXUS_WA_MODE=group` |
| `NEXUS_ARTIFACTS_DIR` | `runtime/artifacts` | Pasta onde imagens e documentos recebidos são salvos |
| `THEONEBOT_OWNER_CHAT_IDS` | vazio | IDs extras (separados por vírgula) aceitos em `/api/v1/whatsapp/send` |
| `NEXUS_WHISPER_MODEL` | `~/.cache/whisper.cpp/ggml-large-v3-turbo.bin` | Caminho do modelo GGML do Whisper para áudios |
| `NEXUS_WHISPER_BIN` | `whisper-cli` | Nome ou caminho do binário Whisper |
| `NEXUS_FFMPEG_BIN` | `ffmpeg` | Nome ou caminho do binário FFmpeg |
| `NEXUS_WHISPER_LANG` | `auto` | Idioma passado para `whisper-cli -l` |

| Problema | O que fazer |
|---|---|
| `sidecar binary not built yet; skipping supervision` | Rode `just build-whatsapp` ou `(cd sidecars/whatsapp-go && go build -o nexus-whatsapp .)` na raiz do repo (`NEXUS_HOME`) e reinicie o `nexus-daemon`. |
| QR code não apareceu ou precisa parear outro aparelho | Pare o `nexus-daemon`, remova `runtime/whatsapp.db` e suba `NEXUS_START_WHATSAPP=1 cargo run -p nexus-daemon` em um terminal interativo. |
| Uso pelo app desktop no macOS/Linux | Os instaladores desktop não trazem o `nexus-whatsapp`. Use o acesso via Tailscale + QR code ([docs/REMOTE.md](REMOTE.md)) ou rode o daemon pelo código com `NEXUS_START_WHATSAPP=1`. |
| Uso no Windows | O `nexus-whatsapp` depende de Unix domain socket e não roda no Windows. |

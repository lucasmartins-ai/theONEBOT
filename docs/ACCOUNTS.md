# Accounts, Seats, Keys & Local Models

[Português abaixo](#portugu%C3%AAs)

Add CLI subscriptions, isolated team seats, API keys, and local models from the dashboard without touching a terminal or TOML file. Open **Get started -> Connected accounts** and click **Add account** (also linked from **Pool, Crons & Cost**). Every save writes git-ignored `config/accounts.local.toml` and `config/routing.local.toml` atomically and hot-reloads the router in place.

---

## 1. CLI Subscriptions (`$0`)

Use accounts you already pay for across Claude Code (`claude`), Codex CLI (`codex`), Antigravity (`agy`), Grok Build (`grok`), Gemini CLI (`gemini`), and Hermes.

- **Primary profile:** Uses the default CLI login on your machine.
- **Isolated extra seat:** Stores credentials in a dedicated config folder (`CLAUDE_CONFIG_DIR`, `CODEX_HOME`, `ANTIGRAVITY_HOME`, `GROK_HOME`, `GEMINI_CLI_HOME`, or `HERMES_HOME`). For example, an extra Claude Team seat with label `qa` uses `~/.claude-qa`.

### Sign in without a terminal

1. Choose **CLI Subscription ($0)** and pick the assistant.
2. Select **Primary profile** or **Isolated extra seat** (with a seat label such as `work` or `qa`).
3. Optional: enter an **Account email hint** so the OAuth screen pre-fills the right address.
4. Select which roles can route to this slot, and optionally check **Set as first choice for selected roles**.
5. Click **Add account & sign in in browser**.

Claude Code, Codex CLI (with device verification codes when shown), and Antigravity open browser OAuth directly and update card status as soon as sign-in finishes. On headless systems without a browser, the card exposes the single-use command or link to open manually.

### Share primary workspaces and memory with a second Claude seat

When adding an isolated Claude seat for QA or review workflows, keep **Share trusted projects, memories & history from your primary Claude profile** checked (or click **Sync DEV projects & memory** later on that card).

The sync operation:
- Registers trusted workspace paths into the isolated seat's `.claude.json` config.
- Symlinks per-project `memory/` folders from your primary Claude projects directory so memory stays shared without duplicating large files.
- Mirrors project session transcripts and seeds `history.jsonl` so the isolated seat sees existing workspace context while keeping its own OAuth session separate.

When multiple Claude profiles exist, account badges (`DEV`, `QA`, `WORK`) appear in the sidebar and project view so you can filter sessions or launch a new chat on a chosen profile.

---

## 2. API Keys (OS Keychain)

1. Click **Add account -> API Key**.
2. Pick a provider preset (Anthropic, Gemini, or OpenAI-compatible), enter the **Model ID**, endpoint **URL** (when custom), and optional **Daily spend limit (USD)**.
3. Paste the API key and click **Save to Keychain & test**.

theONEBOT stores the raw key inside your operating system Keychain (`nexus-security`), writes only the key reference name to `config/accounts.local.toml`, and sends one live probe request to verify connectivity. Secrets never touch TOML files or SQLite.

---

## 3. Local Models (Ollama & LM Studio)

1. Click **Add account -> Local Model (Ollama / LM Studio)**.
2. Click **Detect local Ollama / LM Studio** to scan `http://127.0.0.1:11434` and `http://127.0.0.1:1234`, or type another local OpenAI-compatible URL and model ID.
3. Click **Save local model & test**.

---

## 4. Security & Removal Rules

- **Master token required:** Account endpoints (`/api/v1/accounts*`) require the desktop/host master token and reject LAN-paired phone tokens.
- **Path & SSRF checks:** Isolated profile directories stay restricted to safe home subdirectories, API endpoints block loopback/private targets, and local endpoints validate host rules.
- **Two-step delete:** Click **Remove** then **Confirm remove** to delete the slot from config and purge its OS Keychain entry. Removal blocks if that account is the only slot assigned to a role.

---

## Português

Adicione assinaturas CLI, perfis isolados para equipe ou QA, chaves de API e modelos locais direto pelo painel, sem abrir terminal nem editar TOML. Abra **Começar -> Contas conectadas** e clique em **Nova conta** (também acessível por **Pool, Crons & Economia**). Cada alteração grava `config/accounts.local.toml` e `config/routing.local.toml` de forma atômica e recarrega o roteador na hora, sem reiniciar o daemon.

### 1. Assinaturas CLI (`$0`)

Use as contas que você já paga no Claude Code (`claude`), Codex CLI (`codex`), Antigravity (`agy`), Grok Build (`grok`), Gemini CLI (`gemini`) e Hermes.

- **Perfil principal:** Usa o login padrão da CLI na máquina.
- **Perfil isolado:** Isola credenciais e sessão em uma pasta própria (`CLAUDE_CONFIG_DIR`, `CODEX_HOME`, `ANTIGRAVITY_HOME`, `GROK_HOME`, `GEMINI_CLI_HOME` ou `HERMES_HOME`). Um perfil extra do Claude com nome `qa`, por exemplo, usa `~/.claude-qa`.

#### Login pelo navegador sem terminal

1. Escolha **Assinatura CLI ($0)** e selecione o assistente.
2. Marque **Perfil principal** ou **Perfil isolado** (definindo um nome como `trabalho` ou `qa`).
3. Opcional: preencha **E-mail da conta** para direcionar o fluxo OAuth.
4. Escolha os papéis (`roles`) que podem usar esta conta e, se quiser priorizá-la, marque **Definir como primeira opção nos papéis selecionados**.
5. Clique em **Adicionar e entrar pelo navegador**.

Claude Code, Codex CLI (com exibição de código de confirmação quando aplicável) e Antigravity abrem o login OAuth direto no navegador e atualizam o cartão assim que você conclui a autenticação. Em máquinas sem interface gráfica, o cartão mostra o link ou comando alternativo.

#### Compartilhar projetos e memória com outro perfil Claude

Ao criar um perfil Claude isolado para QA ou revisão de equipe, mantenha marcada a opção **Compartilhar projetos confiados, memórias e histórico do perfil principal Claude** (ou clique depois em **Sincronizar projetos e memória** no cartão da conta).

A sincronização:
- Registra os diretórios de projetos confiados no `.claude.json` do perfil isolado.
- Cria links simbólicos das pastas `memory/` de cada projeto para manter a memória compartilhada sem duplicar arquivos grandes.
- Espelha o histórico de sessões dos projetos e preenche o `history.jsonl` para o perfil secundário enxergar todo o contexto mantendo credenciais OAuth separadas.

Com mais de um perfil Claude ativo, filtros e etiquetas de conta aparecem na barra lateral e em **Projetos**, permitindo filtrar conversas ou iniciar novos chats escolhendo qual perfil responde.

### 2. Chaves de API (Cofre do SO)

1. Clique em **Nova conta -> Chave de API**.
2. Selecione o provedor (Anthropic, Gemini ou compatível com OpenAI), informe o **Modelo**, a **URL do endpoint** (quando aplicável) e um **Teto diário em USD** opcional.
3. Cole a chave e clique em **Salvar no Cofre e testar**.

O theONEBOT grava o segredo no Cofre do sistema operacional (`nexus-security`), salva apenas o identificador da referência em `config/accounts.local.toml` e testa a conexão na hora. Chaves não são gravadas em arquivos TOML nem no SQLite.

### 3. Modelos Locais (Ollama e LM Studio)

1. Clique em **Nova conta -> Modelo Local (Ollama / LM Studio)**.
2. Clique em **Detectar Ollama / LM Studio local** para buscar servidores ativos em `http://127.0.0.1:11434` e `http://127.0.0.1:1234`, ou preencha outra URL local compatível com OpenAI.
3. Clique em **Salvar modelo local e testar**.

### 4. Segurança e Remoção

- **Token principal obrigatório:** Os endpoints `/api/v1/accounts*` exigem o token principal do host e recusam tokens pareados via Wi-Fi local (LAN).
- **Travas de caminho e rede:** Pastas de perfil isolado ficam restritas a subdiretórios seguros do usuário, endpoints HTTP externos bloqueiam alvos privados e provedores locais validam hosts permitidos.
- **Exclusão em duas etapas:** Clique em **Remover** e depois em **Confirmar remoção** para apagar a entrada em `config/accounts.local.toml` / `config/routing.local.toml` e limpar o segredo do Cofre do SO. Se a conta for a única atribuída a um papel, a remoção é bloqueada até existir substituta.

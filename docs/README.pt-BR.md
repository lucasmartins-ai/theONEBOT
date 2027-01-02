# theONEBOT em português

[English](../README.md) · [Manual completo (em inglês)](MANUAL.md) · [Histórico de versões (em inglês)](../CHANGELOG.md)

**Um bot para a todos governar.**

O theONEBOT roda Claude Code, Codex, Antigravity e Grok Build em um painel local único, usando as assinaturas que você já paga. É um app desktop com um daemon Rust local que abre as CLIs oficiais em que você já fez login, reúne todas as sessões em uma lista, contorna limites de cota com failover, e mostra em tempo real o que cada agente está fazendo, o que alterou e o que espera sua aprovação. O theONEBOT guarda os dados no seu computador e não envia telemetria própria; as CLIs enviam seus prompts aos respectivos provedores. O celular acessa pela sua rede privada Tailscale, ou pelo WhatsApp ao rodar pelo código no macOS e no Linux.

## Principais promessas

- **Use as assinaturas que você já tem.** Roda direto nas suas CLIs logadas (`claude`, `codex`, `agy` e `grok`) com custo padrão de `$0` em APIs pagas. Chaves HTTP ficam no Cofre do sistema operacional e modelos locais Ollama/LM Studio só entram se você cadastrar.
- **Cadastre contas e perfis de equipe sem terminal.** Abra **Começar -> Contas conectadas** para adicionar novas assinaturas, perfis isolados de trabalho ou QA (`.claude-*`), fazer login OAuth pelo navegador, sincronizar projetos confiados e memórias, salvar chaves no Cofre ou detectar servidores locais ([docs/ACCOUNTS.md](ACCOUNTS.md#portugu%C3%AAs)).
- **Interface Studio limpa no computador e no celular.** Paleta neutra fosca nos modos escuro e claro, tipografia sans-serif legível (monoespaçada reservada a código, caminhos, diffs e `@handles`), margens amplas, barra superior enxuta, painel **Operações ao vivo** recolhido por padrão, família própria de ícones SVG geométricos e navegação mobile repensada do zero.
- **Orquestre o Swarm v2 e workspaces sem pasta.** Coordene até 24 workers por Swarm em um mural compartilhado com `@menções` (concorrência ativa limitada, modo leve `inherit` para auditorias/pesquisa vs `git worktree` isolado para edições paralelas, recrutamento dinâmico, troca de provedor/modelo ao vivo em pausa por cota e visualização em Grafo + Replay), crie projetos sem escolher pasta (`~/.theonebot/workspaces`), ative opcionalmente o modo **Regente -> Líderes -> 1 Agente por tarefa**, faça merge com segurança mesmo com WIP local não relacionado e recupere nós falhos com 1 clique.
- **Rode mais de 10 sessões em paralelo com organização determinística.** Suporta até 12 sessões externas simultâneas (10 por bucket de perfil/motor) com fila FIFO de 24 posições, 6 processos aquecidos do Claude Code, ordenação ativos-primeiro, arquivamento reversível de projetos e Radar de Follow-up de 0 tokens com busca fuzzy bilíngue ancorada em evidências reais.
- **Painel ágil em 4 CLIs.** Lista conversas criadas no painel e no terminal, mantém o processo do Claude Code aquecido por conversa para pular espera de boot, entrega streaming ao vivo em quadros de `60ms` e classifica mensagens ou áudios do WhatsApp sem ignorar travas de `/pin`.
- **Trava humana antes de ações arriscadas.** Separa ações em três camadas de política, executa tarefas de código em `git worktree` isolado com revisão por outra família de modelo, mascara segredos (DLP) e segura `git push`, merge na `main`, comandos externos e envios na bandeja **Aprovações** até você liberar.
- **Privacidade local real.** Histórico, memória FTS5, aprovações e cooldowns ficam no SQLite da sua máquina (`127.0.0.1` por padrão), sem telemetria, analytics, relatório automático de erro nem checagem de atualização.

## Como instalar

### 1. Instale e faça login em pelo menos uma CLI

| CLI | Instalação macOS / Linux | Instalação Windows | Login |
|---|---|---|---|
| **Claude Code** (`claude`) | `curl -fsSL https://claude.ai/install.sh \| bash` | `irm https://claude.ai/install.ps1 \| iex` | `claude` |
| **Codex** (`codex`) | `npm install -g @openai/codex` | `npm install -g @openai/codex` | `codex login` |
| **Antigravity** (`agy`) | `curl -fsSL https://antigravity.google/cli/install.sh \| bash` | `irm https://antigravity.google/cli/install.ps1 -OutFile install.ps1; powershell -ExecutionPolicy Bypass -File .\install.ps1; del install.ps1` | `agy login` |
| **Grok Build** (`grok`) | `curl -fsSL https://x.ai/cli/unified/install.sh \| bash` | `irm https://x.ai/cli/unified/install.ps1 \| iex` | `grok` |

Para tarefas de código que fazem commit, configure também `user.name` e `user.email` no `git`.

### 2. Baixe o app desktop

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

Cada release inclui `SHA256SUMS.txt`. Passo a passo completo e desinstalação em [docs/INSTALL.md](INSTALL.md#instalar-o-theonebot-app-desktop).

### 3. Abra e envie a primeira mensagem

1. Abra o **theONEBOT**. O app sobe o `nexus-daemon` ao abrir, autentica a janela e encerra o daemon ao fechar.
2. Entre em **Começar -> Contas conectadas** para verificar suas CLIs, criar perfis isolados (`.claude-*`), entrar pelo navegador, salvar chaves no Cofre do SO ou detectar Ollama / LM Studio ([docs/ACCOUNTS.md](ACCOUNTS.md#portugu%C3%AAs)).
3. Crie um **Swarm** pela barra lateral, envie uma mensagem no chat ou cadastre um repositório em **Projetos**.

## Como funciona

1. **Você envia o pedido** pelo app desktop, pelo navegador do celular pareado ([docs/REMOTE.md](REMOTE.md)) ou pelo seu chat próprio no WhatsApp ([docs/WHATSAPP.md](WHATSAPP.md)).
2. **O roteador escolhe um slot saudável.** O `nexus-daemon` chama a CLI oficial autenticada, mostra a resposta ao vivo, registra rate limits e cooldowns no SQLite (`runtime/ledger.db`), troca para outro slot da cadeia se houver falha, ou pausa a tarefa (`SUSPENDED_QUOTA`) e retoma sozinho quando a cota volta.
3. **As ações passam pelas camadas de política.** Tier 0 faz leituras automáticas (no macOS, comandos de leitura seguros rodam no sandbox do sistema sem perguntar; no Windows e no Linux todo comando pede confirmação). Tier 1 cobre edições dentro do worktree e crons script de zero tokens. Tier 2 exige aprovação em **Aprovações** (ou `/approve` no WhatsApp) para `git.push`, `git.merge_main`, comandos fora do worktree, controle de tela/PC, envios externos, remoção recursiva e ferramentas MCP fora da lista segura.
4. **Tarefas de código rodam isoladas.** O `/code` cria um `git worktree` próprio, roda testes e lint configurados no projeto, passa por revisão com outra família de modelo e só faz merge após sua aprovação.

## Como colocar no WhatsApp

A ponte de WhatsApp liga o seu chat próprio (**"Mensagem para si mesmo"**) ao `nexus-daemon` para enviar prompts, rodar comandos `/` sem gastar tokens e aprovar ações Tier 2 direto do celular.

> **Importante:** Os instaladores desktop (`.dmg`, `.deb`, `.tar.gz`, `.exe`) **não** trazem o sidecar `nexus-whatsapp`, e o recurso não funciona no Windows (depende de socket Unix). Quem usa o app desktop pronto pode acessar pelo celular usando **Tailscale Serve + QR code** em [docs/REMOTE.md](REMOTE.md). Para usar o WhatsApp no **macOS ou Linux**, rode pelo código-fonte conforme os passos abaixo.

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

Guia completo, variáveis de ambiente e solução de problemas em [docs/WHATSAPP.md](WHATSAPP.md#whatsapp-no-theonebot).

## O que faz

- **Uma lista de sessões para 4 CLIs e múltiplos perfis**, incluindo filtro por perfil Claude quando há mais de uma conta ativa e retomada direta no painel.
- **Swarm v2 (mural compartilhado, Grafo + Replay e Operações ao vivo)**, com até 24 workers por Swarm (modo leitura `inherit` ou `git worktree` isolado com `.worktreeinclude`), recrutamento dinâmico, troca de modelo em pausa por cota e aprovação explícita de merge.
- **Cadastro de contas sem terminal:** adicione assinaturas, perfis `.claude-*` com sincronização de projetos/memórias, chaves de API no Cofre do SO e servidores locais Ollama/LM Studio em **Começar -> Contas conectadas** com hot-reload instantâneo ([docs/ACCOUNTS.md](ACCOUNTS.md#portugu%C3%AAs)).
- **Processo aquecido do Claude Code e streaming rápido** em quadros de `60ms` sobre eventos reativos SSE, reduzindo latência entre turnos.
- **Roteamento com failover, retomada de cotas e intenção no WhatsApp (`wa_router`),** classificando mensagens de texto e voz para o papel adequado enquanto preserva `/pin` e trava de revisão entre famílias de modelo.
- **Tarefas de código isoladas em `git worktree`**, com detecção e execução de testes, revisão por outra família de modelo e visualização de diffs antes do merge.
- **Bandeja de aprovações (3 camadas) + redação DLP** de chaves e segredos antes de enviar ao modelo ou ao WhatsApp.
- **Memória em 3 camadas**, com notas curadas, compactação episódica automática (a cada 16 mensagens) e busca FTS5 em pasta markdown/Obsidian opcional (`config/memory.local.toml`).
- **Automações locais:** terminal PTY, crons de script (0 tokens) e de agente, metas contínuas, gatilhos por comando e servidores MCP stdio (`config/mcp.local.toml`).
- **Acesso pelo celular** via Tailscale Serve com HTTPS e QR code (ou Wi-Fi local opcional) em [docs/REMOTE.md](REMOTE.md).
- **Briefings diários e Ideias** automáticos quando você conecta seu próprio script JSON via `NEXUS_HARVESTER_SCRIPT` ([docs/SIGNALS.md](SIGNALS.md)).
- **Inglês e português:** inglês como padrão; ao mudar para português no painel, o idioma de WhatsApp, feed e notificações muda junto.

## O que não faz

- **Não coleta telemetria nem manda relatórios de erro.** Não existe analytics, crash report nem verificação remota de atualização.
- **Não lê nem copia seus tokens OAuth das CLIs.** Apenas consulta o comando de status oficial de cada CLI (lendo somente o e-mail no `.claude.json` para separar uso entre duas contas Claude).
- **Não exige chaves de API nem usa nuvem própria.** Tudo roda e fica salvo localmente na pasta do aplicativo.
- **Não burla limites das assinaturas.** Quando uma conta bate no teto de 5h ou semanal, ele coloca o slot em cooldown, troca para outro ou pausa a tarefa até o reset.
- **Não inclui WhatsApp nem navegador Playwright nos instaladores desktop nem no Windows.** Esses dois sidecars rodam no macOS e no Linux a partir do código-fonte (o Windows não tem Unix domain socket).
- **Não responde terceiros no WhatsApp.** Só escuta seu chat próprio (ou um grupo fixado onde apenas mensagens suas disparam comandos).
- **Não substitui o sandbox interno de cada CLI.** Como não há terminal interativo anexado, as CLIs rodam com flags autônomas dentro dos próprios sandboxes; abra apenas projetos confiáveis e leia [SECURITY.md](../SECURITY.md#known-limits).
- **Ainda não tem assinatura digital da Apple/Microsoft.** Na primeira execução o sistema pede confirmação; valide o download pelo `SHA256SUMS.txt`.

## No Windows

Chat, sessões, aprovações, terminal PTY e diffs funcionam no Windows, com estas diferenças atuais:

- Todo comando shell executado pelo theONEBOT pede sua aprovação (igual ao Linux).
- Os projetos precisam ficar dentro da sua pasta de usuário.
- Sidecars de WhatsApp, navegador Playwright e captura de tela ficam desabilitados.

## Rodar pelo código

Precisa do [Rust](https://rustup.rs) (stable). A pasta `dashboard/dist` já vem compilada no repositório, então você não precisa de Node/Bun só para rodar o servidor. A primeira compilação leva alguns minutos.

```bash
git clone https://github.com/lucasmartins-ai/theONEBOT.git theonebot
cd theonebot
cargo run -p nexus-daemon
```

Abra o link exibido no terminal (`http://127.0.0.1:4747/#token=...`) para entrar direto. Os dados ficam em `runtime/`.

## Se algo não funcionar

| Sintoma | O que fazer |
|---|---|
| "Nenhum assistente de código está pronto" | Abra **Começar**, instale ou faça login em uma CLI no terminal, clique em **Verificar de novo** (ou reabra o app) e reenvie. |
| O navegador pede código de acesso | Use o link completo com `#token=...` impresso ao subir o daemon, ou cole o código salvo em `runtime/.daemon-token`. |
| Porta 4747 ocupada | O app desktop escolhe a próxima porta livre sozinho e salva em `config/policies.toml` (exceto com Tailscale ligado ou `config/policies.local.toml`). Pelo código, ajuste `bind_addr` em `config/policies.local.toml`. |
| "Tarefa pausada por cota" | A CLI atingiu o limite; o theONEBOT guarda o checkpoint e retoma sozinho quando a cota reseta. |
| `sidecar binary not built yet` | Compile `(cd sidecars/whatsapp-go && go build -o nexus-whatsapp .)` antes de rodar com `NEXUS_START_WHATSAPP=1`. Veja [docs/WHATSAPP.md](WHATSAPP.md#whatsapp-no-theonebot). |

## Privacidade e guias

- Contas, perfis isolados, chaves no Cofre e Ollama: [docs/ACCOUNTS.md](ACCOUNTS.md#portugu%C3%AAs)
- Instalação desktop e pacotes: [docs/INSTALL.md](INSTALL.md#instalar-o-theonebot-app-desktop)
- Acesso pelo celular (Tailscale / Wi-Fi): [docs/REMOTE.md](REMOTE.md)
- Ponte de WhatsApp (macOS / Linux): [docs/WHATSAPP.md](WHATSAPP.md#whatsapp-no-theonebot)
- Briefings e Ideias com script próprio: [docs/SIGNALS.md](SIGNALS.md)
- Limites de segurança: [SECURITY.md](../SECURITY.md#known-limits)
- O que acessa a internet: [What does connect to the internet](MANUAL.md#what-does-connect-to-the-internet)

Licença [Apache-2.0](../LICENSE). Projeto independente, sem vínculo com Anthropic, OpenAI, Google ou xAI, nem com o padrão de chat OneBot.

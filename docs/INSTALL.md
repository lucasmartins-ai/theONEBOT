# Install theONEBOT (desktop app)

[Português abaixo](#instalar-o-theonebot-app-desktop)

The desktop app opens the theONEBOT dashboard in its own window. It starts the local daemon when it opens and stops it when it closes, with no terminal. The window uses the system's own webview (WebKit on macOS, WebView2 on Windows, WebKitGTK on Linux), so the app is small: about 1 MB for the shell and 33 MB for the daemon.

Download the package for your system from the [latest release](https://github.com/lucasmartins-ai/theONEBOT/releases/latest). Packages are not signed by Apple or Microsoft yet: see the warnings below. To check a download, compare its SHA-256 with `SHA256SUMS.txt` in the same release.

## Before you install

theONEBOT drives the CLIs you already subscribe to. Install and sign in to at least one:

- Claude Code (`claude`)
- Codex CLI (`codex`)
- Antigravity CLI (`agy`)
- Grok Build (`grok`)

The app looks for them where your terminal does. If one you just installed still shows as not
installed, close and reopen the app.

Tasks that change a repository are saved as git commits, so they also need git with your name
and email set (`git config --global user.name "…"` and `git config --global user.email "…"`).

## macOS 12 or later

1. Download `theONEBOT-<version>-macos-apple-silicon.dmg`, or `…-macos-intel.dmg` for a Mac with an Intel processor.
2. Open the `.dmg` and drag **theONEBOT** to **Applications**.
3. On first launch macOS blocks the app, because the build is not notarized by Apple. Allow it in one of these ways:
   - **System Settings → Privacy & Security** → scroll to "theONEBOT was blocked" → **Open Anyway**. Or
   - In Terminal: `xattr -dr com.apple.quarantine /Applications/theONEBOT.app`
4. Open it again. The window shows "Starting theONEBOT…" and then the dashboard.

## Windows 10 and 11 (64-bit)

1. Download `theONEBOT-<version>-windows-x64-setup.exe` and run it. It installs for your user, in `%LOCALAPPDATA%\Programs\theONEBOT`, and does not ask for an administrator.
2. SmartScreen warns "Windows protected your PC", because the installer is unsigned. Click **More info → Run anyway**.
3. The window uses Microsoft Edge WebView2, which ships with Windows 11 and up-to-date Windows 10. If it is missing, the installer offers Microsoft's download page.

Prefer no installer? Extract `…-windows-x64-portable.zip` anywhere in your user folder and run `theonebot.exe`.

## Linux (x86_64)

**Debian, Ubuntu 22.04 or later.** `apt` also installs WebKitGTK, which draws the window:

```sh
sudo apt install ./theonebot_<version>_amd64.deb
```

**Other distributions.** Install WebKitGTK 4.1 with your package manager (`webkit2gtk4.1` on Fedora, `webkit2gtk-4.1` on Arch), then:

```sh
tar -xzf theONEBOT-<version>-linux-x86_64.tar.gz
./theONEBOT-<version>-linux-x86_64/install.sh
```

The script installs for your user only, under `~/.local` (no root). Both add the app-menu entry and the `theonebot://` link.

## Where data lives

| OS | Folder |
|---|---|
| macOS | `~/Library/Application Support/theONEBOT` |
| Windows | `%LOCALAPPDATA%\theONEBOT` |
| Linux | `$XDG_DATA_HOME/theONEBOT` (default `~/.local/share/theONEBOT`) |

On first launch the app writes `config/accounts.toml`, `config/routing.toml` and `config/policies.toml`. Edit them freely: the app never overwrites an existing file, except for the port line described below. To use another folder, set `THEONEBOT_HOME`; keep it private to your user, because it holds the dashboard's sign-in code. The daemon log is `runtime/logs/desktop-daemon.log`.

## Port

The dashboard opens at `http://127.0.0.1:4747`, an address that exists only on your computer. If another program already uses port 4747, the app switches to the next free port, saves it in `config/policies.toml` and keeps using it. It does not switch, and shows the error instead, when phone access through Tailscale is on (it points to the current port) or when you use your own `config/policies.local.toml`. To choose the port yourself, edit `config/policies.toml`:

```toml
[network]
bind_addr = "127.0.0.1:4848"
```

Only loopback addresses are accepted.

## Uninstall

- macOS: delete `/Applications/theONEBOT.app` and, if you want, the data folder.
- Windows: **Settings → Apps → theONEBOT → Uninstall**. Your data folder stays; delete it if you want.
- Linux, `.deb`: `sudo apt remove theonebot`
- Linux, `.tar.gz`: `rm -r ~/.local/lib/theonebot ~/.local/bin/theonebot ~/.local/share/applications/theonebot.desktop ~/.local/share/icons/hicolor/256x256/apps/theonebot.png`

## Build a package locally

Requires Rust (stable), Bun and Python 3. On Windows also NSIS and 7-Zip, from Git Bash; on Debian and Ubuntu also `dpkg-dev`.

```sh
apps/desktop/scripts/package.sh            # this machine's target
apps/desktop/scripts/package.sh aarch64-apple-darwin
```

Output goes to `apps/desktop/dist/`. The script only builds and packages; it never publishes anything.

## Next steps

- **Add extra seats, API keys & local Ollama with clicks:** manage accounts, browser OAuth sign-in, isolated `.claude-*` seats, workspace/memory sync, OS Keychain keys, and localhost discovery in [docs/ACCOUNTS.md](ACCOUNTS.md).
- **Use from your phone (desktop app):** set up Tailscale Serve and QR pairing in [docs/REMOTE.md](REMOTE.md).
- **Use over WhatsApp (macOS and Linux from source):** desktop packages do not ship `nexus-whatsapp`; build and run with `NEXUS_START_WHATSAPP=1` following [docs/WHATSAPP.md](WHATSAPP.md).
- **Daily briefings and Ideas:** wire your own JSON signals script in [docs/SIGNALS.md](SIGNALS.md).

---

# Instalar o theONEBOT (app desktop)

O app desktop abre o painel do theONEBOT numa janela própria. Ele liga o daemon local ao abrir e desliga ao fechar, sem terminal. A janela usa o navegador embutido do sistema (WebKit no macOS, WebView2 no Windows, WebKitGTK no Linux), então o app é pequeno: o shell tem cerca de 1 MB e o daemon cerca de 33 MB.

Baixe o pacote do seu sistema na [última versão](https://github.com/lucasmartins-ai/theONEBOT/releases/latest). Os pacotes ainda não são assinados pela Apple nem pela Microsoft: veja os avisos abaixo. Para conferir um download, compare o SHA-256 dele com o `SHA256SUMS.txt` da mesma versão.

## Antes de instalar

O theONEBOT usa as CLIs que você já assina. Instale e faça login em pelo menos uma:

- Claude Code (`claude`)
- Codex CLI (`codex`)
- Antigravity CLI (`agy`)
- Grok Build (`grok`)

O app procura nos mesmos lugares que o seu terminal. Se uma CLI recém-instalada ainda aparecer
como não instalada, feche e abra o app.

Tarefas que mudam um repositório são salvas como commits do git, então também precisam do git com
seu nome e e-mail (`git config --global user.name "…"` e `git config --global user.email "…"`).

## macOS 12 ou mais novo

1. Baixe `theONEBOT-<versão>-macos-apple-silicon.dmg`, ou `…-macos-intel.dmg` se o Mac tem processador Intel.
2. Abra o `.dmg` e arraste **theONEBOT** para **Aplicativos**.
3. Na primeira abertura o macOS bloqueia o app, porque o build não é notarizado pela Apple. Libere de um destes jeitos:
   - **Ajustes do Sistema → Privacidade e Segurança** → role até "theONEBOT foi bloqueado" → **Abrir Mesmo Assim**. Ou
   - No Terminal: `xattr -dr com.apple.quarantine /Applications/theONEBOT.app`
4. Abra de novo. A janela mostra "Iniciando o theONEBOT…" e depois o painel.

## Windows 10 e 11 (64 bits)

1. Baixe `theONEBOT-<versão>-windows-x64-setup.exe` e execute. Ele instala só para o seu usuário, em `%LOCALAPPDATA%\Programs\theONEBOT`, e não pede administrador.
2. O SmartScreen avisa "O Windows protegeu o computador", porque o instalador não é assinado. Clique em **Mais informações → Executar assim mesmo**.
3. A janela usa o Microsoft Edge WebView2, que já vem no Windows 11 e no Windows 10 atualizado. Se faltar, o instalador oferece a página de download da Microsoft.

Prefere sem instalador? Extraia `…-windows-x64-portable.zip` em qualquer pasta do seu usuário e abra `theonebot.exe`.

## Linux (x86_64)

**Debian, Ubuntu 22.04 ou mais novo.** O `apt` também instala o WebKitGTK, que desenha a janela:

```sh
sudo apt install ./theonebot_<versão>_amd64.deb
```

**Outras distribuições.** Instale o WebKitGTK 4.1 pelo gerenciador de pacotes (`webkit2gtk4.1` no Fedora, `webkit2gtk-4.1` no Arch) e depois:

```sh
tar -xzf theONEBOT-<versão>-linux-x86_64.tar.gz
./theONEBOT-<versão>-linux-x86_64/install.sh
```

O script instala só para o seu usuário, em `~/.local` (sem root). Os dois criam a entrada no menu de aplicativos e registram o link `theonebot://`.

## Onde ficam os dados

| Sistema | Pasta |
|---|---|
| macOS | `~/Library/Application Support/theONEBOT` |
| Windows | `%LOCALAPPDATA%\theONEBOT` |
| Linux | `$XDG_DATA_HOME/theONEBOT` (padrão `~/.local/share/theONEBOT`) |

Na primeira abertura o app cria `config/accounts.toml`, `config/routing.toml` e `config/policies.toml`. Edite à vontade: o app nunca sobrescreve um arquivo que já existe, a não ser a linha da porta, explicada abaixo. Para usar outra pasta, defina a variável `THEONEBOT_HOME`; ela precisa ser só do seu usuário, porque guarda o código de acesso do painel. O log do daemon fica em `runtime/logs/desktop-daemon.log`.

## Porta

O painel abre em `http://127.0.0.1:4747`. Esse endereço só existe no seu computador. Se outro programa já usa a porta 4747, o app passa para a próxima porta livre, salva em `config/policies.toml` e continua nela. Ele não troca, e mostra o erro, quando o acesso pelo celular via Tailscale está ligado (ele aponta para a porta atual) ou quando você usa o seu próprio `config/policies.local.toml`. Para escolher a porta, edite `config/policies.toml`:

```toml
[network]
bind_addr = "127.0.0.1:4848"
```

Só endereços locais (loopback) são aceitos.

## Desinstalar

- macOS: apague `/Applications/theONEBOT.app` e, se quiser, a pasta de dados.
- Windows: **Configurações → Aplicativos → theONEBOT → Desinstalar**. A pasta de dados fica; apague se quiser.
- Linux, `.deb`: `sudo apt remove theonebot`
- Linux, `.tar.gz`: `rm -r ~/.local/lib/theonebot ~/.local/bin/theonebot ~/.local/share/applications/theonebot.desktop ~/.local/share/icons/hicolor/256x256/apps/theonebot.png`

## Gerar o pacote localmente

Precisa de Rust (stable), Bun e Python 3. No Windows, também NSIS e 7-Zip, pelo Git Bash; no Debian e no Ubuntu, também `dpkg-dev`.

```sh
apps/desktop/scripts/package.sh            # alvo da própria máquina
apps/desktop/scripts/package.sh aarch64-apple-darwin
```

O resultado fica em `apps/desktop/dist/`. O script só compila e empacota; não publica nada.

## Próximos passos

- **Cadastrar perfis extras, chaves de API e Ollama sem terminal:** gerencie contas, login OAuth pelo navegador, perfis isolados `.claude-*`, sincronização de projetos/memórias, chaves no Cofre do SO e detecção de servidores locais em [docs/ACCOUNTS.md](ACCOUNTS.md#portugu%C3%AAs).
- **Usar pelo celular (app desktop):** configure Tailscale Serve e pareamento por QR code em [docs/REMOTE.md](REMOTE.md).
- **Usar pelo WhatsApp (macOS e Linux pelo código):** os instaladores desktop não incluem o `nexus-whatsapp`; compile e rode com `NEXUS_START_WHATSAPP=1` seguindo [docs/WHATSAPP.md](WHATSAPP.md#whatsapp-no-theonebot).
- **Briefings diários e Ideias:** conecte seu próprio script de sinais JSON em [docs/SIGNALS.md](SIGNALS.md#script-de-sinais).

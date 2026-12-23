# Acesso pelo celular / Phone access

[Português](#português) · [English](#english)

---

## Português

O theONEBOT roda no seu computador e só escuta em `127.0.0.1:4747`. Para abrir o painel no celular há dois caminhos:

| Caminho | Funciona fora de casa | HTTPS | Recomendado |
|---|---|---|---|
| **Tailscale** (rede privada entre seus aparelhos) | Sim | Sim | Sim |
| **Wi-Fi de casa** (rede local) | Não | Não | Só se não puder usar o Tailscale |

Tudo abaixo se faz pela tela **Acesso pelo celular** (ícone de celular na barra lateral). Os comandos de terminal aparecem só como alternativa.

### 1. Primeiro uso: tela "Começar"

Na primeira vez que você abre o painel no computador, a tela **Começar** mostra quais CLIs estão instalados e com login feito (Claude Code, Codex, Antigravity, Grok). Para cada um que falta há um comando de instalação para copiar. O theONEBOT só consulta o status pelos próprios comandos de cada CLI (por exemplo `claude auth status`); ele não lê arquivos de credenciais.

### 2. Tailscale (recomendado)

O Tailscale cria uma rede privada entre os seus aparelhos. O theONEBOT usa o `tailscale serve`, que publica o painel com HTTPS **só dentro da sua rede** (tailnet). Ele não usa o Funnel, que abriria o painel para a internet.

1. **Instale o Tailscale no computador** e entre na sua conta: <https://tailscale.com/download>.
2. **Ative MagicDNS e certificados HTTPS** no painel de DNS do Tailscale: <https://login.tailscale.com/admin/dns>. O `tailscale serve` exige os certificados HTTPS ligados. A tela do theONEBOT avisa se faltar algum dos dois e traz o link.
3. **Instale o Tailscale no celular** e entre na **mesma conta**: [iPhone](https://tailscale.com/download/ios) · [Android](https://tailscale.com/download/android).
4. No computador, abra **Acesso pelo celular** e toque em **Ativar acesso pelo celular**. O theONEBOT roda o `tailscale serve` com uma lista fixa de argumentos (sem shell) e só quando você clica. A configuração continua valendo depois de reiniciar o computador.
5. Toque em **Mostrar QR code** e leia o código com a câmera do celular. O painel abre já conectado.

O endereço fica assim: `https://<nome-do-computador>.<sua-tailnet>.ts.net`. Se a porta 443 do computador já estiver em uso por outro serviço, o theONEBOT não mexe nela e usa a porta do próprio daemon: `https://<nome-do-computador>.<sua-tailnet>.ts.net:4747`.

**Prefere o terminal?** O mesmo resultado, sem o login automático pela conta do Tailscale (use o QR code da tela para entrar):

```bash
tailscale serve --bg --https=443 http://127.0.0.1:4747
```

Para desligar: botão **Desligar acesso pelo Tailscale** na tela. O theONEBOT remove só os caminhos que ele mesmo criou; outros serviços configurados no `tailscale serve` continuam como estavam. Se você configurou pelo terminal, desligue pelo terminal: `tailscale serve --https=443 off` (isso desliga tudo o que estiver na porta 443).

O theONEBOT nunca usa uma porta com Funnel ligado e não ativa nada se não conseguir ler a configuração atual do `tailscale serve`.

### 3. Adicionar à tela inicial (modo app)

Depois de abrir o link no celular:

- **iPhone (Safari):** toque em **Compartilhar** → **Adicionar à Tela de Início** → deixe **Abrir como App Web** ligado → **Adicionar**.
- **Android (Chrome):** toque em **⋮** → **Adicionar à tela inicial** → **Instalar**.

### 4. Wi-Fi de casa (menos seguro)

Sem Tailscale, abra **Sem Tailscale? Usar só no Wi-Fi de casa** na mesma tela e ative. O theONEBOT passa a escutar também no endereço do computador na rede local (por exemplo `http://192.168.0.10:4747`) até você desativar ou o daemon reiniciar.

Por que é menos seguro:

- A conexão é HTTP sem criptografia: outra pessoa no mesmo Wi-Fi pode ver o tráfego.
- Só funciona na mesma rede, nunca fora de casa.
- O modo app pode não funcionar sem HTTPS.

Para limitar o risco:

- o acesso pela rede local só aceita celulares pareados pelo QR code do Wi-Fi, e esse pareamento vale no máximo 7 dias;
- terminal, captura de tela e as telas de configuração ficam bloqueados por esse caminho; automações (gatilhos, rotinas, bots, metas, ideias, aprendizados) e o quanto um chat pode fazer sozinho podem ser vistos, mas não criados nem alterados;
- ao desligar (ou quando o daemon reinicia), as conexões abertas caem e os celulares pareados pelo Wi-Fi são desconectados.

Mesmo assim, quem capturar o tráfego pode, enquanto o acesso estiver ligado, usar o chat e os agentes como se fosse você, dar ordens às suas sessões de código, que trabalham sem perguntar, e aprovar o que os agentes pedem, inclusive uma automação nova. Use só numa rede em que você confia em todo mundo.

### 5. Segurança

- O QR code leva um **código de uso único que expira em 5 minutos**, nunca o token principal do computador.
- Cada celular pareado recebe um token próprio, válido por 90 dias (7 pelo Wi-Fi). O theONEBOT guarda só o hash dele, e você pode **desconectar** qualquer aparelho na lista da tela.
- O código tem cerca de 244 bits aleatórios: adivinhar não é viável, por isso não há bloqueio por tentativas (um bloqueio deixaria qualquer um impedir o pareamento).
- As telas de acesso remoto só funcionam no computador onde o theONEBOT está rodando. Isso é uma trava de uso, não uma barreira de segurança: um celular pareado pelo Tailscale pode abrir o terminal do computador. Pareie só aparelhos seus.
- O login automático pelo Tailscale aceita só a conta que ativou o acesso. Aparelhos com *tag* no Tailscale não enviam a identidade do usuário; nesses, entre pelo QR code.

---

## English

theONEBOT runs on your computer and only listens on `127.0.0.1:4747`. There are two ways to open the dashboard on your phone:

| Route | Works away from home | HTTPS | Recommended |
|---|---|---|---|
| **Tailscale** (private network between your devices) | Yes | Yes | Yes |
| **Home Wi-Fi** (local network) | No | No | Only if you can't use Tailscale |

Everything below happens on the **Acesso pelo celular** (phone access) screen, the phone icon in the sidebar. The interface is in Portuguese; labels are quoted as shown. Terminal commands are only an alternative.

### 1. First run: the "Começar" screen

The first time you open the dashboard on the computer, the **Começar** (get started) screen shows which CLIs are installed and signed in (Claude Code, Codex, Antigravity, Grok), with a copyable install command for each missing one. theONEBOT checks status only through each CLI's own command (for example `claude auth status`); it never reads credential files.

### 2. Tailscale (recommended)

Tailscale builds a private network between your devices. theONEBOT uses `tailscale serve`, which publishes the dashboard over HTTPS **only inside your tailnet**. It does not use Funnel, which would expose the dashboard to the internet.

1. **Install Tailscale on the computer** and sign in: <https://tailscale.com/download>.
2. **Turn on MagicDNS and HTTPS certificates** on the Tailscale DNS page: <https://login.tailscale.com/admin/dns>. `tailscale serve` requires HTTPS certificates. The theONEBOT screen tells you if either is missing and links there.
3. **Install Tailscale on the phone** and sign in to the **same account**: [iPhone](https://tailscale.com/download/ios) · [Android](https://tailscale.com/download/android).
4. On the computer, open **Acesso pelo celular** (phone access) and press **Ativar acesso pelo celular**. theONEBOT runs `tailscale serve` with a fixed argument list (no shell), only when you click. The setting survives a reboot.
5. Press **Mostrar QR code** and scan it with the phone camera. The dashboard opens already signed in.

The address looks like `https://<computer-name>.<your-tailnet>.ts.net`. If port 443 on the computer is already used by another service, theONEBOT leaves it alone and uses the daemon's port: `https://<computer-name>.<your-tailnet>.ts.net:4747`.

**Prefer the terminal?** Same result, without automatic sign-in through your Tailscale account (use the QR code on the screen to sign in):

```bash
tailscale serve --bg --https=443 http://127.0.0.1:4747
```

To turn it off: the **Desligar acesso pelo Tailscale** button. theONEBOT removes only the paths it created; other `tailscale serve` entries stay as they were. If you set it up in the terminal, turn it off there: `tailscale serve --https=443 off` (this turns off everything on port 443).

theONEBOT never uses a port with Funnel on, and changes nothing if it cannot read the current `tailscale serve` config.

### 3. Add to the home screen (app mode)

After opening the link on the phone:

- **iPhone (Safari):** tap **Share** → **Add to Home Screen** → keep **Open as Web App** on → **Add**.
- **Android (Chrome):** tap **⋮** → **Add to Home screen** → **Install**.

### 4. Home Wi-Fi (less safe)

Without Tailscale, open **Sem Tailscale? Usar só no Wi-Fi de casa** (no Tailscale? home Wi-Fi only) on the same screen and turn it on. theONEBOT then also listens on the computer's local network address (for example `http://192.168.0.10:4747`) until you turn it off or the daemon restarts.

Why it is less safe:

- The connection is plain HTTP: someone else on the same Wi-Fi can see the traffic.
- It only works on the same network, never away from home.
- App mode may not work without HTTPS.

To limit the risk:

- local-network access only accepts phones paired with the Wi-Fi QR code, and that pairing lasts at most 7 days;
- the terminal, screen capture and settings screens are blocked on this route, and automations (triggers, cron jobs, bots, goals, ideas, learnings) and how much a chat may do on its own can be read but not created or changed;
- turning it off (or a daemon restart) drops open connections and disconnects the phones paired over Wi-Fi.

Even so, someone who captures the traffic can use the chat and agents as you while it is on, send orders to your coding sessions, which work without asking, and approve what agents ask to do, a new automation included. Use it only on a network where you trust everyone.

### 5. Security

- The QR code carries a **single-use code that expires in 5 minutes**, never the computer's main token.
- Each paired phone gets its own token, valid for 90 days (7 over Wi-Fi). theONEBOT stores only its hash, and you can **disconnect** any device from the list on the screen.
- The code has about 244 random bits, so guessing is not feasible; there is no lockout on failed attempts (a lockout would let anyone block pairing).
- The remote-access screens only work on the computer running theONEBOT. This is a usage guard, not a security boundary: a phone paired through Tailscale can open the computer's terminal. Pair only your own devices.
- Automatic sign-in through Tailscale accepts only the account that turned access on. Tagged Tailscale devices don't send user identity; on those, sign in with the QR code.

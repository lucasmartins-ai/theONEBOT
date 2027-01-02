# Security

theONEBOT runs coding agents on your computer, so a bug here can mean code execution or a
leaked file. Please report vulnerabilities privately through GitHub's "Report a
vulnerability" (Security tab of the repository), not in a public issue.

What helps: the version or commit, your OS, steps to reproduce, and what an attacker gains.

## Design notes

- The daemon binds to loopback by default. Every API call needs the dashboard token
  (`runtime/.daemon-token`) or a paired-device token, except the health check and the two
  sign-in calls (pairing code and Tailscale identity).
- Remote access (Tailscale Serve, LAN mode) is off by default. Its threat model, including
  the accepted risks, is in [docs/REMOTE.md](docs/REMOTE.md).
- Tool calls go through a policy engine with three tiers; Tier 2 actions wait for your
  approval.
- theONEBOT never reads the CLIs' credential files. Sign-in state comes from each vendor's own
  status command. It does read the account e-mail in Claude Code's `.claude.json`, to keep the
  usage numbers of two accounts apart. That stays on your computer.
- There is no telemetry, crash report or update check. The
  [README](README.md#what-does-connect-to-the-internet) lists what does connect.

## Known limits

Read these before you point an agent at something you do not trust.

- **Only commands that run without asking are in a sandbox, and only on macOS.** Commands on a
  short read-only list run there without asking. They cannot write files, use the network or
  read the places on a list of well-known secrets, but they can read your other files, a hard
  link that gives one of those secrets another name included. On Windows
  and Linux every command asks. A command you approve, every command in a conversation you set
  to `/auto` or allowed with `/approve session`, and the CLIs themselves run with your user's
  permissions.
- **What an agent saves is read later.** Memory notes and goal progress are saved without
  asking and become part of later prompts.
- **The approval gate covers theONEBOT's own tools, not the ones inside each CLI.** A session
  started from theONEBOT has nobody at the terminal to answer, so the CLIs run without asking:
  Claude Code with `--permission-mode auto`, Antigravity with `--dangerously-skip-permissions`
  and its `--sandbox`, Grok with `--always-approve` and its workspace sandbox, Codex with its
  `workspace-write` sandbox. Hermes, if you add it, has no sandbox. Open only projects you trust.
- **A project can bring its own CLI settings,** hooks that run commands included. theONEBOT
  sessions load them in Claude Code only for folders you accepted there once (run `claude` in the
  folder and answer its trust question). Until then the project's `CLAUDE.md` may not load
  either. For the other CLIs, their own rules apply.
- **Code tasks run code before you review them.** A task started with `code.run_task` works in
  a separate git worktree. The project's CLI settings load and its test and lint commands run
  there. Your approval comes before the merge, not before those commands.
- **The reviewer of a code task runs commands too.** It works in a temporary copy of the task's
  files, inside the sandbox of its own CLI, and the copy is deleted afterwards. Ignored files
  and `.env*` files are not in that copy. If the task changed a tracked `.env*` file, the
  reviewer receives that change as text, after the redactor, and so does its provider.
- **The redactor is a safety net, not a guarantee.** It removes known secret formats from text
  that goes through the model router and to WhatsApp. Messages you send straight to a CLI
  session and what you type in the terminal are not redacted.
- **Other accounts on the same computer.** With Tailscale access on, the secret that links
  Tailscale to theONEBOT is part of the `tailscale serve` settings, which other accounts on
  the computer may be able to read. Antigravity takes prompts as a command argument, visible
  to other programs while it runs. On a shared computer, leave both off.
- **The installers are not signed.** Compare your download with `SHA256SUMS.txt` in the
  release.

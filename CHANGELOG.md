# Changelog

Version history, newest first. Each version links to its full notes. Downloads are on the [releases page](https://github.com/lucasmartins-ai/theONEBOT/releases).

## Unreleased

- Keep stopped swarm members retired when delayed startup events arrive.
- Validate the actual project directory for swarm operations, including symlinked worktrees.
- Update Linux D-Bus dependencies and keep test projects inside the runner profile.
- Check tests, dependencies and dashboard assets before drafting release packages.

## [0.6.0](docs/releases/v0.6.0.md)

- Calm Studio design system in dark and light. Themes tuned by hand stay untouched.
- Sans-serif interface text, with monospace kept for code, diffs, paths, branches and `@handles`.
- Custom geometric SVG icon set.
- Simpler desktop layout: at most two columns on open, and a **Tools** menu in the sidebar footer.
- Redesigned Swarms, Projects and Chat, and a phone layout with at most two slim bars before content.
- **Before a downgrade:** back up `runtime/ledger.db`, because this release adds the `studio` surface variant to UI preferences.

## [0.5.1](docs/releases/v0.5.1.md)

- Swarm v2: shared `@mention` board, up to 24 workers per swarm, `inherit` and `worktree` modes, Graph and Replay view.
- Merges no longer fail solely because of unrelated local work in the target repository.
- Merge approvals are bound to the exact reviewed commit, and re-runs replace older pending ones.
- Cross-review diff cap raised to 48 KB, and a **Retry failed** button per swarm.

## [0.5.0](docs/releases/v0.5.0.md)

- Fixed the black screen when resolving Swarm conflicts on phones, with clearer merge recovery.
- Projects without picking a folder, created under `~/.theonebot/workspaces`.
- Optional Regent -> Domain Leads -> 1 Agent per task preset.
- Calmer Projects and Swarms navigation.
- Main JS bundle cut from ~322 KB to ~185 KB gzip.

## [0.4.0](docs/releases/v0.4.0.md)

- Up to 12 external sessions at once (10 per account/engine bucket), with a 24-slot FIFO queue.
- Swarms of up to 5 nodes sharing a global pool of 6 workers.
- 0-token Project Radar with follow-up suggestions.
- Reversible project archiving and active-first sorting.

## [0.3.0](docs/releases/v0.3.0.md)

- Accounts, isolated seats, API keys and local models set up under **Get started -> Connected accounts**.
- Swarms Mission Control and the **Live operations** sidebar.
- Faster streaming, and active turns that checkpoint across clean restarts.
- WhatsApp routing by intent (`wa_router`) in Portuguese and English.
- Workspace sync fixes for Windows and Linux.

## [0.2.1](docs/releases/v0.2.1.md)

- The app switches to the next free port when 4747 is taken.
- Answers appear while the agent writes them, and sent messages no longer show twice.
- New mascots, and plain text status labels and filters.
- There is no download for 0.2.0; this version has everything in it.

## [0.1.0](docs/releases/v0.1.0.md)

- First public version: Claude Code, Codex, Antigravity and Grok Build in one local dashboard.
- Packages for macOS, Windows and Linux.

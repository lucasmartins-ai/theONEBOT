# Contributing

Thanks for helping. Small, focused pull requests are easiest to review.

## Set up

```bash
just test                                   # Rust tests
cargo clippy --workspace --all-targets      # lints
cd dashboard && bun install && bunx tsc --noEmit && bun run build
```

The dashboard build output (`dashboard/dist`) is committed so the daemon can serve it
without Node. If you change the dashboard, rebuild it in a separate commit.

## Guidelines

- Code, comments and commit messages in English. Text a person reads is
  written in both languages, English first: `tr!`/`lang::pick` in Rust, `tr` in the WhatsApp
  sidecar, `defineMessages` in the dashboard. Prompts and logs stay in English.
- Keep test fixtures neutral: `/home/dev/...` paths, `example.com` addresses, fake IDs.
  Never commit real names, paths, phone numbers, chat IDs or tokens.
- Database changes go in a new file under `crates/nexus-ledger/migrations/`; never edit one
  that has shipped.
- theONEBOT drives the vendors' own CLIs. Do not add code that reads their OAuth tokens or
  calls their APIs while presenting itself as one of those CLIs.

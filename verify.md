# Commercial release checks

Run from a clean checkout before opening a pull request.

1. Run `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo test --workspace --locked --no-fail-fast` and `cargo audit`.
2. Run `bun install --cwd dashboard --frozen-lockfile`, then `bun run --cwd dashboard typecheck`, `bun run --cwd dashboard test` and `bun run --cwd dashboard build`. Inspect the tracked dashboard bundle for differences.
3. Run `cargo test --locked --manifest-path apps/desktop/Cargo.toml`. On disposable platform runners use the packaging and smoke steps in the desktop workflow. They install, launch, check and remove the app.
4. Check every job on the same pull request revision, including both Mac architectures. Treat cancelled or missing jobs as incomplete. Do not tag a release until the checks pass.

For manual checks use a fresh OS profile with no provider credentials. Open the dashboard, confirm the onboarding screen and empty activity list, capture only synthetic data, then quit the app and verify the daemon stopped.

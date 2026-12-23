check:
    cargo check --workspace

test:
    cargo test --workspace

build-ui:
    cd dashboard && bun install --frozen-lockfile || bun install && bun run build

dev-ui:
    cd dashboard && bun run dev

run-daemon: build-ui
    cargo run -p nexus-daemon

run-daemon-whatsapp: build-ui build-whatsapp
    NEXUS_START_WHATSAPP=1 cargo run -p nexus-daemon

build-whatsapp:
    cd sidecars/whatsapp-go && go build -o nexus-whatsapp .

test-whatsapp:
    cd sidecars/whatsapp-go && go test ./...

test-browser-sidecar:
    cd sidecars/browser-ts && bun test

build-release: build-ui build-whatsapp
    cargo build --release -p nexus-daemon -p nexus-cli

reset-db:
    @if pgrep -x nexus-daemon >/dev/null; then echo "reset-db: nexus-daemon is running (WAL db open); stop it first" >&2; exit 1; fi
    rm -f runtime/ledger.db runtime/ledger.db-wal runtime/ledger.db-shm

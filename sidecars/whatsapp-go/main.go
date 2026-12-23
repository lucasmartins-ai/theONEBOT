package main

import (
	"context"
	"encoding/json"
	"log"
	"os"
	"os/signal"
	"path/filepath"
	"syscall"
)

func main() {
	socketPath := os.Getenv("NEXUS_IPC_SOCKET")
	if socketPath == "" {
		socketPath = filepath.Join("runtime", "sockets", "nexus-ipc.sock")
	}
	token := os.Getenv("NEXUS_IPC_TOKEN")
	if token == "" {
		log.Fatal("NEXUS_IPC_TOKEN is required (injected by nexus-daemon)")
	}
	dbPath := os.Getenv("NEXUS_WA_DB")
	if dbPath == "" {
		dbPath = filepath.Join("runtime", "whatsapp.db")
	}

	ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer stop()

	var bridge *Bridge
	ipc := NewIPCClient(socketPath, token, "whatsapp-go", func(method string, params json.RawMessage) {
		if bridge != nil {
			bridge.HandleDaemonNotification(method, params)
		}
	})

	if err := ipc.ConnectWithRetry(ctx); err != nil {
		log.Fatalf("failed to connect to nexus-daemon IPC: %v", err)
	}
	defer ipc.Close()

	var err error
	bridge, err = NewBridge(ctx, dbPath, ipc, DefaultTranscriber())
	if err != nil {
		log.Fatalf("whatsapp init failed: %v", err)
	}
	defer bridge.Disconnect()

	if err := bridge.Start(ctx); err != nil {
		log.Fatalf("whatsapp connect failed: %v", err)
	}
	log.Printf("nexus-whatsapp connected (mode=%s, db=%s)", bridge.listenMode, dbPath)

	<-ctx.Done()
	log.Println("nexus-whatsapp shutting down")
}

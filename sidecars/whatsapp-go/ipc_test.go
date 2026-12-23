package main

import (
	"bufio"
	"context"
	"encoding/json"
	"net"
	"path/filepath"
	"testing"
	"time"
)

func TestIPCClientHandshakeAndCall(t *testing.T) {
	sock := filepath.Join(t.TempDir(), "test.sock")
	ln, err := net.Listen("unix", sock)
	if err != nil {
		t.Fatalf("listen: %v", err)
	}
	defer ln.Close()

	notifCh := make(chan string, 1)
	go func() {
		conn, err := ln.Accept()
		if err != nil {
			return
		}
		defer conn.Close()
		sc := bufio.NewScanner(conn)
		for sc.Scan() {
			var req rpcRequest
			if err := json.Unmarshal(sc.Bytes(), &req); err != nil {
				return
			}
			switch req.Method {
			case "ipc.hello":
				_, _ = conn.Write([]byte(`{"jsonrpc":"2.0","id":"` + req.ID + `","result":{"ok":true}}` + "\n"))
				_, _ = conn.Write([]byte(`{"jsonrpc":"2.0","method":"whatsapp.send_message","params":{"text":"hello-push"}}` + "\n"))
			case "ipc.ping":
				_, _ = conn.Write([]byte(`{"jsonrpc":"2.0","id":"` + req.ID + `","result":{"pong":true}}` + "\n"))
			}
		}
	}()

	client := NewIPCClient(sock, "tok-secret", "test", func(method string, _ json.RawMessage) {
		notifCh <- method
	})
	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancel()

	if err := client.Connect(ctx); err != nil {
		t.Fatalf("connect: %v", err)
	}
	defer client.Close()

	var pong struct {
		Pong bool `json:"pong"`
	}
	if err := client.Call(ctx, "ipc.ping", nil, &pong); err != nil || !pong.Pong {
		t.Fatalf("ping failed: err=%v pong=%v", err, pong)
	}

	select {
	case m := <-notifCh:
		if m != "whatsapp.send_message" {
			t.Fatalf("unexpected notification method %q", m)
		}
	case <-time.After(2 * time.Second):
		t.Fatal("timed out waiting for server notification")
	}
}

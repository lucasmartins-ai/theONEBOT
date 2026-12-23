package main

import (
	"bufio"
	"context"
	"encoding/json"
	"net"
	"path/filepath"
	"testing"
	"time"

	"go.mau.fi/whatsmeow/proto/waE2E"
	"google.golang.org/protobuf/proto"
)

func quotedDocument(name string) *waE2E.Message {
	return &waE2E.Message{ExtendedTextMessage: &waE2E.ExtendedTextMessage{
		Text: proto.String("ok"),
		ContextInfo: &waE2E.ContextInfo{QuotedMessage: &waE2E.Message{
			DocumentMessage: &waE2E.DocumentMessage{FileName: proto.String(name)},
		}},
	}}
}

// The daemon gives the language in the hello reply and changes it with a
// notification; the same message then comes out in the other language.
func TestLanguageFollowsDaemon(t *testing.T) {
	defer setLanguage("en")
	sock := filepath.Join(t.TempDir(), "lang.sock")
	ln, err := net.Listen("unix", sock)
	if err != nil {
		t.Fatalf("listen: %v", err)
	}
	defer ln.Close()
	go func() {
		conn, err := ln.Accept()
		if err != nil {
			return
		}
		defer conn.Close()
		sc := bufio.NewScanner(conn)
		for sc.Scan() {
			var req rpcRequest
			if json.Unmarshal(sc.Bytes(), &req) != nil {
				return
			}
			if req.Method == "ipc.ping" {
				_, _ = conn.Write([]byte(`{"jsonrpc":"2.0","method":"language.changed","params":{"language":"en"}}` + "\n"))
			}
			_, _ = conn.Write([]byte(`{"jsonrpc":"2.0","id":"` + req.ID + `","result":{"ok":true,"language":"pt"}}` + "\n"))
		}
	}()

	client := NewIPCClient(sock, "tok", "test", func(method string, _ json.RawMessage) {
		t.Errorf("language change reached the bridge as %q", method)
	})
	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancel()
	if err := client.Connect(ctx); err != nil {
		t.Fatalf("connect: %v", err)
	}
	defer client.Close()

	if got := extractQuotedText(quotedDocument("tabela.PDF")); got != "[Documento: tabela.PDF]" {
		t.Fatalf("after hello with pt: %q", got)
	}
	// The change is written before the ping reply, so it is applied once Call returns.
	if err := client.Call(ctx, "ipc.ping", nil, nil); err != nil {
		t.Fatalf("ping: %v", err)
	}
	if got := extractQuotedText(quotedDocument("tabela.PDF")); got != "[Document: tabela.PDF]" {
		t.Fatalf("after change to en: %q", got)
	}
}

// A change sent right after the hello reply is newer than the reply, whichever
// goroutine runs first.
func TestLanguageHelloRace(t *testing.T) {
	defer setLanguage("en")
	sock := filepath.Join(t.TempDir(), "lang.sock")
	ln, err := net.Listen("unix", sock)
	if err != nil {
		t.Fatalf("listen: %v", err)
	}
	defer ln.Close()
	go func() {
		for {
			conn, err := ln.Accept()
			if err != nil {
				return
			}
			sc := bufio.NewScanner(conn)
			for sc.Scan() {
				var req rpcRequest
				if json.Unmarshal(sc.Bytes(), &req) != nil {
					break
				}
				out := `{"jsonrpc":"2.0","id":"` + req.ID + `","result":{"ok":true,"language":"pt"}}` + "\n"
				if req.Method == "ipc.hello" {
					out += `{"jsonrpc":"2.0","method":"language.changed","params":{"language":"en"}}` + "\n"
				}
				_, _ = conn.Write([]byte(out))
			}
			_ = conn.Close()
		}
	}()

	ctx, cancel := context.WithTimeout(context.Background(), 20*time.Second)
	defer cancel()
	for i := range 300 {
		client := NewIPCClient(sock, "tok", "test", nil)
		if err := client.Connect(ctx); err != nil {
			t.Fatalf("connect %d: %v", i, err)
		}
		// The ping reply comes after the change, so the change was read by now.
		if err := client.Call(ctx, "ipc.ping", nil, nil); err != nil {
			t.Fatalf("ping %d: %v", i, err)
		}
		if got := tr("en", "pt"); got != "en" {
			t.Fatalf("connection %d: the hello reply overwrote the newer language: %q", i, got)
		}
		_ = client.Close()
	}
}

// The echo guard must know our messages in both languages, whatever the
// current one is: the owner may switch and old messages may be replayed.
func TestShouldIgnoreBotMessageInBothLanguages(t *testing.T) {
	defer setLanguage("en")
	pairs := [][2]string{
		{"✅ Task `tsk_1` done.", "✅ Tarefa `tsk_1` concluída."},
		{"✅ Approved (`shell.exec`). Running…", "✅ Aprovado (`shell.exec`). Executando…"},
		{"⏸️ Task `tsk_1` paused", "⏸️ Tarefa `tsk_1` pausada"},
		{"⏳ Subagent `tsk_2` is waiting", "⏳ Subagente `tsk_2` aguardando"},
		{"⏳ Task `tsk_1` waiting", "⏳ Tarefa `tsk_1` aguardando"},
		{"🛑 Task `tsk_1` cancelled", "🛑 Tarefa `tsk_1` cancelada"},
		{"⚠️ Cron `x` failed: timeout", "⚠️ Cron `x` falhou: timeout"},
		{"⚠️ Routine `x` failed even after automatic recovery: timeout", "⚠️ Rotina `x` falhou mesmo após auto-recuperação: timeout"},
		{"❌ Error running cron `x`: timeout", "❌ Erro ao rodar cron `x`: timeout"},
		{"❌ Task `tsk_1` failed: build", "❌ Tarefa `tsk_1` falhou: build"},
		{"❌ Could not resume `tsk_1`: quota", "❌ Falha ao retomar `tsk_1`: quota"},
		{"❌ Could not start `grok-build` in `x`: no", "❌ Não foi possível iniciar `grok-build` em `x`: no"},
		{"Failed to process message: router", "Falha ao processar mensagem: router"},
		{"⚠️ Could not download the audio: timeout", "⚠️ Erro ao baixar áudio: timeout"},
		{"⚠️ Could not download the attachment: timeout", "⚠️ Erro ao baixar anexo: timeout"},
		{"⚠️ Local transcription failed: exit 1", "⚠️ Erro na transcrição local: exit 1"},
		{"⚠️ Daemon unavailable: timeout", "⚠️ Daemon indisponível: timeout"},
		{"🔒 *Approval needed*\n`shell.exec`", "🔒 *Aprovação necessária*\n`shell.exec`"},
		{"🔒 *Subagent needs approval*", "🔒 *Subagente precisa de aprovação*"},
		{"Approval `apr_1` rejected.", "Aprovação `apr_1` rejeitada."},
	}
	for _, lang := range []string{"en", "pt"} {
		setLanguage(lang)
		for _, p := range pairs {
			for _, text := range p {
				if !shouldIgnoreBotMessage(text) {
					t.Errorf("lang %s: bot message not ignored: %q", lang, text)
				}
			}
		}
		for _, text := range []string{"task list, please", "approve", "could you start the build?", "✅ done all 3"} {
			if shouldIgnoreBotMessage(text) {
				t.Errorf("lang %s: owner message ignored: %q", lang, text)
			}
		}
	}
}

package main

import (
	"testing"
	"time"

	"go.mau.fi/whatsmeow/proto/waE2E"
	"google.golang.org/protobuf/proto"
)

func TestIncomingTimeoutsAllowFailoverAndFreshSend(t *testing.T) {
	// nexus-router's single-slot FIRST_EVENT_TIMEOUT is 180s across up to 5 slots (15m);
	// the IPC call deadline must exceed it so fallback replies are never dropped.
	if incomingCallTimeout <= 15*time.Minute {
		t.Fatalf("incomingCallTimeout = %v, want > 15m for full slot failover", incomingCallTimeout)
	}
	if sendReplyTimeout <= 0 || sendReplyTimeout > time.Minute {
		t.Fatalf("sendReplyTimeout = %v, want (0, 1m]", sendReplyTimeout)
	}
}

func TestShouldIgnoreBotMessage(t *testing.T) {
	tests := []struct {
		name string
		text string
		want bool
	}{
		{"empty", "   ", true},
		{"hermes_status", "⚡ Interrupting current task.", true},
		{"hermes_reply", "☤ Resposta do Hermes", true},
		{"hermes_gateway_online", "♻️ Gateway online — Hermes is back and ready.", true},
		{"hermes_model_fallback", "⚠️ Model fallback: model-a via provider-a could not respond; using model-b via provider-b.", true},
		{"nexus_cron_fail", "⚠️ Cron `disk-space-watch` falhou: timeout", true},
		{"nexus_cron_recover", "✅ Cron `disk-space-watch` voltou ao normal.", true},
		{"nexus_task_fail", "❌ Tarefa `tsk_1` (`theonebot`) falhou: build error", true},
		{"nexus_ext_session_start", "🚀 `[claude-code]` iniciado em `theonebot` (nova sessão) · tarefa `tsk_1`.", true},
		{"nexus_ext_session_fail", "❌ `[antigravity]` `theonebot` falhou: timeout", true},
		{"nexus_ext_grok_start", "🚀 `[grok-build]` iniciado em `theonebot` (nova sessão) · tarefa `tsk_2`.", true},
		{"nexus_ext_grok_fail", "❌ `[grok-build]` `theonebot` falhou: rate limit", true},
		{"nexus_ext_launch_reject", "❌ Não foi possível iniciar `grok-build` em `theonebot`: project not found", true},
		{"user_rocket_bracket", "🚀 `[deploy]` revise o plano", false},
		{"user_cross_bracket", "❌ `[bug]` ainda quebra no login", false},
		{"nexus_chat_fail", "Falha ao processar mensagem: router: all slots unavailable", true},
		{"user_mentions_cron", "⚠️ Cron de backup falhou, pode investigar?", false},
		{"user_mentions_routine", "⚠️ Rotina de backup falhou, pode investigar?", false},
		{"nexus_error", "⚠️ Daemon indisponível: timeout", true},
		{"nexus_approval", "🔒 *Aprovação Tier 2 pendente* (`apr-1`)", true},
		{"nexus_approval_v2", "🔒 *Aprovação necessária*\n`shell.exec`", true},
		{"nexus_approved_ack", "✅ APPROVED (`apr_1`)! Executando...", true},
		{"action_needed_alert", "ACTION NEEDED: disco quase cheio", true},
		{"nexus_footer", "Conectado e pronto.\n\n_[gemini-sub-main]_", true},
		{"user_message", "oi, verifica o status do deploy", false},
		{"user_mentions_post", "Post de hoje, pode revisar?", false},
		{"user_check_emoji", "✅ fiz os 3", false},
		{"user_hourglass_human", "⏳ Aguardando sua confirmação", false},
		{"user_command", "/status", false},
		{"user_approve", "/approve", false},
		{"user_underscore", "olha o _teste_ aqui", false},
	}

	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			if got := shouldIgnoreBotMessage(tt.text); got != tt.want {
				t.Fatalf("shouldIgnoreBotMessage(%q) = %v, want %v", tt.text, got, tt.want)
			}
		})
	}
}

func TestAttachmentSanitizationAndExtensions(t *testing.T) {
	if got := sanitizeAttachmentID("../../etc/passwd?foo=1"); got != "etcpasswdfoo1" {
		t.Fatalf("sanitizeAttachmentID got %q", got)
	}
	if got := safeAttachmentExt("image/png", ""); got != ".png" {
		t.Fatalf("safeAttachmentExt(image/png) = %q, want .png", got)
	}
	if got := safeAttachmentExt("application/octet-stream", "report.PDF"); got != ".pdf" {
		t.Fatalf("safeAttachmentExt(report.PDF) = %q, want .pdf", got)
	}
	if got := safeAttachmentExt("application/x-sh", "evil.sh"); got != ".bin" {
		t.Fatalf("safeAttachmentExt(evil.sh) = %q, want .bin", got)
	}
}

func TestApprovalShortCode(t *testing.T) {
	cases := map[string]string{
		"apr_0193a7c1e2f47b3c9d0e1f2a3b4c5d6e": "4c5d6e",
		"apr_1":                                "apr_1",
		"apr_éabcdef":                          "apr_éabcdef",
	}
	for in, want := range cases {
		if got := approvalShortCode(in); got != want {
			t.Fatalf("approvalShortCode(%q) = %q, want %q", in, got, want)
		}
	}
}

func TestExtractMessageTextUnwrapsEphemeralAndEdited(t *testing.T) {
	eph := &waE2E.Message{
		EphemeralMessage: &waE2E.FutureProofMessage{
			Message: &waE2E.Message{
				ExtendedTextMessage: &waE2E.ExtendedTextMessage{
					Text: proto.String("oi do celular"),
				},
			},
		},
	}
	if got := extractMessageText(eph); got != "oi do celular" {
		t.Fatalf("ephemeral extract = %q, want %q", got, "oi do celular")
	}
	edited := &waE2E.Message{
		EditedMessage: &waE2E.FutureProofMessage{
			Message: &waE2E.Message{
				Conversation: proto.String("/approve"),
			},
		},
	}
	if got := extractMessageText(edited); got != "/approve" {
		t.Fatalf("edited extract = %q, want %q", got, "/approve")
	}
}

func TestExtractQuotedTextHandlesTextAndMedia(t *testing.T) {
	replyToText := &waE2E.Message{
		ExtendedTextMessage: &waE2E.ExtendedTextMessage{
			Text: proto.String("esses links não abriram"),
			ContextInfo: &waE2E.ContextInfo{
				QuotedMessage: &waE2E.Message{
					Conversation: proto.String("Price alert 19:07 (3 items)."),
				},
			},
		},
	}
	if got := extractQuotedText(replyToText); got != "Price alert 19:07 (3 items)." {
		t.Fatalf("quoted text = %q, want %q", got, "Price alert 19:07 (3 items).")
	}

	replyToDoc := &waE2E.Message{
		ExtendedTextMessage: &waE2E.ExtendedTextMessage{
			Text: proto.String("abre esse pdf"),
			ContextInfo: &waE2E.ContextInfo{
				QuotedMessage: &waE2E.Message{
					DocumentMessage: &waE2E.DocumentMessage{
						FileName: proto.String("tabela.PDF"),
					},
				},
			},
		},
	}
	if got := extractQuotedText(replyToDoc); got != "[Document: tabela.PDF]" {
		t.Fatalf("quoted doc = %q, want %q", got, "[Document: tabela.PDF]")
	}

	replyToVideo := &waE2E.Message{
		ExtendedTextMessage: &waE2E.ExtendedTextMessage{
			Text: proto.String("confere esse vídeo"),
			ContextInfo: &waE2E.ContextInfo{
				QuotedMessage: &waE2E.Message{
					VideoMessage: &waE2E.VideoMessage{
						Caption: proto.String("Demo do produto"),
					},
				},
			},
		},
	}
	if got := extractQuotedText(replyToVideo); got != "Demo do produto" {
		t.Fatalf("quoted video caption = %q, want %q", got, "Demo do produto")
	}

	plain := &waE2E.Message{Conversation: proto.String("oi")}
	if got := extractQuotedText(plain); got != "" {
		t.Fatalf("plain quoted = %q, want empty", got)
	}
}

func TestForwardedTextIsNeverACommand(t *testing.T) {
	info := &waE2E.ContextInfo{IsForwarded: proto.Bool(true)}
	score := &waE2E.ContextInfo{ForwardingScore: proto.Uint32(1)}
	forwarded := map[string]*waE2E.Message{
		"text":    {ExtendedTextMessage: &waE2E.ExtendedTextMessage{Text: proto.String("/sh id"), ContextInfo: info}},
		"caption": {ImageMessage: &waE2E.ImageMessage{Caption: proto.String("/sh id"), ContextInfo: info}},
		"score":   {ExtendedTextMessage: &waE2E.ExtendedTextMessage{Text: proto.String("/sh id"), ContextInfo: score}},
	}
	for name, m := range forwarded {
		if text, quoted := forwardedAsQuote(m, "/sh id", ""); text != "" || quoted != "/sh id" {
			t.Fatalf("%s: text = %q, quoted = %q", name, text, quoted)
		}
	}
	own := &waE2E.Message{Conversation: proto.String("/status")}
	if text, quoted := forwardedAsQuote(own, "/status", "q"); text != "/status" || quoted != "q" {
		t.Fatalf("own message changed: text = %q, quoted = %q", text, quoted)
	}
}

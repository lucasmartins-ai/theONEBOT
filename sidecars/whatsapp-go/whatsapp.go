package main

import (
	"context"
	"encoding/json"
	"fmt"
	"log"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"time"

	"github.com/mdp/qrterminal/v3"
	"go.mau.fi/whatsmeow"
	"go.mau.fi/whatsmeow/proto/waE2E"
	"go.mau.fi/whatsmeow/store/sqlstore"
	"go.mau.fi/whatsmeow/types"
	"go.mau.fi/whatsmeow/types/events"
	waLog "go.mau.fi/whatsmeow/util/log"
	"google.golang.org/protobuf/proto"
	_ "modernc.org/sqlite"
)

// Bridge owns the whatsmeow client, self-chat allowlist, anti-echo sent-ID
// ring buffer, local whisper transcriber, and IPC client.
type Bridge struct {
	client       *whatsmeow.Client
	ipc          *IPCClient
	transcriber  Transcriber
	listenMode   string // "self_chat" (default) or "group"
	groupJID     string
	artifactsDir string

	sentMu  sync.Mutex
	sentIDs map[string]time.Time
}

func NewBridge(ctx context.Context, dbPath string, ipc *IPCClient, transcriber Transcriber) (*Bridge, error) {
	if err := os.MkdirAll(filepath.Dir(dbPath), 0o700); err != nil {
		return nil, err
	}
	dsn := fmt.Sprintf("file:%s?_pragma=foreign_keys(1)&_pragma=journal_mode(WAL)&_pragma=busy_timeout(5000)", dbPath)
	container, err := sqlstore.New(ctx, "sqlite", dsn, waLog.Stdout("WA-DB", "WARN", true))
	if err != nil {
		return nil, fmt.Errorf("open whatsapp store: %w", err)
	}
	device, err := container.GetFirstDevice(ctx)
	if err != nil {
		return nil, fmt.Errorf("load whatsapp device: %w", err)
	}
	client := whatsmeow.NewClient(device, waLog.Stdout("WA", "WARN", true))

	mode := strings.ToLower(strings.TrimSpace(os.Getenv("NEXUS_WA_MODE")))
	if mode == "" {
		mode = "self_chat"
	}
	artifactsDir := strings.TrimSpace(os.Getenv("NEXUS_ARTIFACTS_DIR"))
	if artifactsDir == "" {
		artifactsDir = filepath.Join(filepath.Dir(dbPath), "artifacts")
	}
	b := &Bridge{
		client:       client,
		ipc:          ipc,
		transcriber:  transcriber,
		listenMode:   mode,
		groupJID:     strings.TrimSpace(os.Getenv("NEXUS_WA_GROUP_JID")),
		artifactsDir: artifactsDir,
		sentIDs:      make(map[string]time.Time),
	}
	client.AddEventHandler(b.handleEvent)
	return b, nil
}

func (b *Bridge) Start(ctx context.Context) error {
	if b.client.Store.ID == nil {
		qrChan, err := b.client.GetQRChannel(ctx)
		if err != nil {
			return err
		}
		if err := b.client.Connect(); err != nil {
			return err
		}
		for evt := range qrChan {
			switch evt.Event {
			case "code":
				log.Println(tr("Scan the QR code in WhatsApp (Linked devices):", "Escaneie o QR Code no WhatsApp (Dispositivos conectados):"))
				qrterminal.GenerateHalfBlock(evt.Code, qrterminal.L, os.Stdout)
			default:
				log.Printf("whatsapp qr event: %s", evt.Event)
			}
		}
		return nil
	}
	return b.client.Connect()
}

func (b *Bridge) Disconnect() {
	b.client.Disconnect()
}

func (b *Bridge) SendSelfText(ctx context.Context, text string) error {
	if b.client.Store.ID == nil {
		return fmt.Errorf("whatsapp not paired yet")
	}
	target := b.client.Store.ID.ToNonAD()
	if b.listenMode == "group" && b.groupJID != "" {
		if parsed, err := types.ParseJID(b.groupJID); err == nil {
			target = parsed
		}
	}
	return b.sendText(ctx, target, text)
}

func (b *Bridge) sendText(ctx context.Context, to types.JID, text string) error {
	msgID := b.client.GenerateMessageID()
	// Pre-register before sending so a fast self-chat echo arriving before
	// SendMessage returns is always recognized as our own bot reply.
	b.rememberSent(msgID)
	_, err := b.client.SendMessage(ctx, to, &waE2E.Message{
		Conversation: proto.String(text),
	}, whatsmeow.SendRequestExtra{ID: msgID})
	return err
}

func (b *Bridge) rememberSent(id string) {
	b.sentMu.Lock()
	defer b.sentMu.Unlock()
	now := time.Now()
	b.sentIDs[id] = now
	for k, ts := range b.sentIDs {
		if now.Sub(ts) > 10*time.Minute {
			delete(b.sentIDs, k)
		}
	}
}

func (b *Bridge) wasSentByBot(id string) bool {
	b.sentMu.Lock()
	defer b.sentMu.Unlock()
	_, ok := b.sentIDs[id]
	return ok
}

func (b *Bridge) shouldAccept(info types.MessageInfo) bool {
	if b.client.Store.ID == nil {
		return false
	}
	own := b.client.Store.ID.ToNonAD()
	ownLID := b.client.Store.LID.ToNonAD()
	if b.wasSentByBot(info.ID) {
		return false
	}
	switch b.listenMode {
	case "group":
		return b.groupJID != "" && info.Chat.String() == b.groupJID && info.IsFromMe
	default: // "self_chat"
		chat := info.Chat.ToNonAD()
		isSelf := chat == own || (!ownLID.IsEmpty() && chat == ownLID)
		return info.IsFromMe && isSelf
	}
}

func (b *Bridge) handleEvent(rawEvt any) {
	msgEvt, ok := rawEvt.(*events.Message)
	if !ok {
		return
	}
	if !b.shouldAccept(msgEvt.Info) {
		return
	}
	go b.processIncoming(msgEvt)
}

const (
	// Must exceed worst-case multi-slot failover (up to 5 slots × 180s
	// FIRST_EVENT_TIMEOUT + final model response) so fallback replies are
	// never dropped before delivery to WhatsApp.
	incomingCallTimeout = 16 * time.Minute
	sendReplyTimeout    = 30 * time.Second
	maxAttachmentBytes  = 10 << 20 // 10 MiB cap for local multimodal intake
)

func sanitizeAttachmentID(id string) string {
	var b strings.Builder
	for _, r := range id {
		if (r >= 'a' && r <= 'z') || (r >= 'A' && r <= 'Z') || (r >= '0' && r <= '9') || r == '_' || r == '-' {
			b.WriteRune(r)
		}
		if b.Len() >= 48 {
			break
		}
	}
	if b.Len() == 0 {
		return fmt.Sprintf("%d", time.Now().UnixNano())
	}
	return b.String()
}

func safeAttachmentExt(mimeType, fileName string) string {
	ext := strings.ToLower(filepath.Ext(strings.TrimSpace(fileName)))
	switch ext {
	case ".png", ".jpg", ".jpeg", ".webp", ".gif", ".pdf", ".txt", ".md", ".csv", ".json", ".log", ".xml", ".yaml", ".yml":
		return ext
	}
	mimeLower := strings.ToLower(strings.TrimSpace(strings.Split(mimeType, ";")[0]))
	switch mimeLower {
	case "image/png":
		return ".png"
	case "image/jpeg", "image/jpg":
		return ".jpg"
	case "image/webp":
		return ".webp"
	case "image/gif":
		return ".gif"
	case "application/pdf":
		return ".pdf"
	case "text/plain":
		return ".txt"
	case "text/markdown":
		return ".md"
	case "text/csv":
		return ".csv"
	case "application/json":
		return ".json"
	default:
		return ".bin"
	}
}

func (b *Bridge) downloadAttachment(ctx context.Context, msgID string, msg *waE2E.Message) (string, string, error) {
	var (
		media    whatsmeow.DownloadableMessage
		mimeType string
		fileName string
		fileLen  uint64
	)
	if img := msg.GetImageMessage(); img != nil {
		media = img
		mimeType = img.GetMimetype()
		fileLen = img.GetFileLength()
	} else if doc := msg.GetDocumentMessage(); doc != nil {
		media = doc
		mimeType = doc.GetMimetype()
		fileName = doc.GetFileName()
		fileLen = doc.GetFileLength()
	} else {
		return "", "", nil
	}

	if fileLen > maxAttachmentBytes {
		return "", "", fmt.Errorf(tr("the attachment is over the %d MB limit", "anexo excede limite de %d MB"), maxAttachmentBytes>>20)
	}
	data, err := b.client.Download(ctx, media)
	if err != nil {
		return "", "", err
	}
	if len(data) > maxAttachmentBytes {
		return "", "", fmt.Errorf(tr("the downloaded attachment is over the %d MB limit", "anexo baixado excede limite de %d MB"), maxAttachmentBytes>>20)
	}
	if err := os.MkdirAll(b.artifactsDir, 0o700); err != nil {
		return "", "", err
	}
	name := fmt.Sprintf("wa_%s%s", sanitizeAttachmentID(msgID), safeAttachmentExt(mimeType, fileName))
	outPath := filepath.Join(b.artifactsDir, name)
	if err := os.WriteFile(outPath, data, 0o600); err != nil {
		return "", "", err
	}
	return outPath, mimeType, nil
}

func (b *Bridge) sendReply(to types.JID, text string) {
	sendCtx, cancel := context.WithTimeout(context.Background(), sendReplyTimeout)
	defer cancel()
	if err := b.sendText(sendCtx, to, text); err != nil {
		log.Printf("send whatsapp reply failed: %v", err)
	}
}

func (b *Bridge) processIncoming(evt *events.Message) {
	ctx, cancel := context.WithTimeout(context.Background(), incomingCallTimeout)
	defer cancel()

	msg := unwrapMessage(evt.Message)
	text := extractUnwrappedMessageText(msg)
	quotedText := extractQuotedText(msg)
	isAudio := false
	attachmentPath := ""
	attachmentMime := ""

	if audio := msg.GetAudioMessage(); audio != nil && text == "" {
		isAudio = true
		if audio.GetFileLength() > maxAttachmentBytes {
			b.sendReply(evt.Info.Chat, fmt.Sprintf(tr("⚠️ Could not download the audio: the file is over the %d MB limit", "⚠️ Erro ao baixar áudio: arquivo excede limite de %d MB"), maxAttachmentBytes>>20))
			return
		}
		data, err := b.client.Download(ctx, audio)
		if err != nil {
			b.sendReply(evt.Info.Chat, fmt.Sprintf(tr("⚠️ Could not download the audio: %v", "⚠️ Erro ao baixar áudio: %v"), err))
			return
		}
		if len(data) > maxAttachmentBytes {
			b.sendReply(evt.Info.Chat, fmt.Sprintf(tr("⚠️ Could not download the audio: the file is over the %d MB limit", "⚠️ Erro ao baixar áudio: arquivo excede limite de %d MB"), maxAttachmentBytes>>20))
			return
		}
		transcript, err := b.transcriber.TranscribeBytes(ctx, data, ".ogg")
		if err != nil {
			b.sendReply(evt.Info.Chat, fmt.Sprintf(tr("⚠️ Local transcription failed: %v", "⚠️ Erro na transcrição local: %v"), err))
			return
		}
		text = tr("[Audio]: ", "[Áudio]: ") + transcript
	} else if msg.GetImageMessage() != nil || msg.GetDocumentMessage() != nil {
		p, m, err := b.downloadAttachment(ctx, evt.Info.ID, msg)
		if err != nil {
			b.sendReply(evt.Info.Chat, fmt.Sprintf(tr("⚠️ Could not download the attachment: %v", "⚠️ Erro ao baixar anexo: %v"), err))
			return
		}
		attachmentPath = p
		attachmentMime = m
	}

	if strings.TrimSpace(text) == "" && attachmentPath == "" {
		return
	}
	if strings.TrimSpace(text) != "" && shouldIgnoreBotMessage(text) {
		return
	}

	text, quotedText = forwardedAsQuote(msg, text, quotedText)

	var reply struct {
		Reply     string `json:"reply"`
		SlotID    string `json:"slot_id"`
		ZeroToken bool   `json:"zero_token"`
	}
	payload := map[string]any{
		"sender":   evt.Info.Sender.String(),
		"chat_id":  evt.Info.Chat.String(),
		"text":     text,
		"is_audio": isAudio,
	}
	if attachmentPath != "" {
		payload["attachment_path"] = attachmentPath
		payload["attachment_mime"] = attachmentMime
	}
	if quotedText != "" {
		payload["quoted_text"] = quotedText
	}
	log.Printf("whatsapp.incoming accepted (chat=%s len=%d audio=%v attach=%v quoted=%v)", evt.Info.Chat.ToNonAD().String(), len(text), isAudio, attachmentPath != "", quotedText != "")
	err := b.ipc.Call(ctx, "whatsapp.incoming", payload, &reply)
	if err != nil {
		log.Printf("whatsapp.incoming rpc failed: %v", err)
		b.sendReply(evt.Info.Chat, fmt.Sprintf(tr("⚠️ Daemon unavailable: %v", "⚠️ Daemon indisponível: %v"), err))
		return
	}

	out := strings.TrimSpace(reply.Reply)
	if out == "" {
		return
	}
	if !reply.ZeroToken && reply.SlotID != "" {
		out = fmt.Sprintf("%s\n\n_[%s]_", out, reply.SlotID)
	}
	b.sendReply(evt.Info.Chat, out)
}

func shouldIgnoreBotMessage(text string) bool {
	trimmed := strings.TrimSpace(text)
	if trimmed == "" {
		return true
	}
	// Ignore replies and broadcasts of a Hermes gateway that shares this chat (⚡, ☤, ♻️, model fallback).
	// Our own messages are listed in both languages: the owner may switch, and old ones may be replayed.
	for _, prefix := range []string{
		"⚡",
		"☤",
		"♻️",
		"⚠️ Model fallback:",
		"⚠️ Cron `",
		"⚠️ Routine `",
		"⚠️ Rotina `",
		"✅ Cron `",
		"✅ Task `",
		"✅ Tarefa `",
		"✅ `",
		"✅ APPROVED",
		"✅ Approved",
		"✅ Aprovado",
		"⚠️ `",
		"⏸️ Task `",
		"⏸️ Tarefa `",
		"⏳ Subagent", // also "⏳ Subagente"
		"⏳ Cron `",
		"⏳ Task `",
		"⏳ Tarefa `",
		"🛑 Task `",
		"🛑 Tarefa `",
		"❌ Cron `",
		"❌ Error running cron `",
		"❌ Erro ao rodar cron `",
		"❌ Task `",
		"❌ Tarefa `",
		"❌ Could not resume `",
		"❌ Falha ao retomar `",
		"❌ Could not start ",
		"❌ Não foi possível iniciar ",
		"❌ `[claude-code]`",
		"❌ `[antigravity]`",
		"❌ `[codex-cli]`",
		"❌ `[grok-build]`",
		"🚀 `[claude-code]`",
		"🚀 `[antigravity]`",
		"🚀 `[codex-cli]`",
		"🚀 `[grok-build]`",
		"[PC → ",
		"Failed to process message:",
		"Falha ao processar mensagem:",
		"⚠️ Could not download the audio:",
		"⚠️ Erro ao baixar áudio:",
		"⚠️ Could not download the attachment:",
		"⚠️ Erro ao baixar anexo:",
		"⚠️ Local transcription failed:",
		"⚠️ Erro na transcrição local:",
		"⚠️ Daemon unavailable:",
		"⚠️ Daemon indisponível:",
		"🔒 *Approval",
		"🔒 *Aprovação",
		"🔒 *Subagent", // also "🔒 *Subagente"
		"Approval `",
		"Aprovação `",
		"ACTION NEEDED:",
		"━━━━━━━━━━━━━━━━━━━━━━",
	} {
		if strings.HasPrefix(trimmed, prefix) {
			return true
		}
	}
	// Ignore nexus-whatsapp's own _[slot]_ footer in case sentIDs was cleared on restart.
	if idx := strings.LastIndex(trimmed, "\n"); idx != -1 {
		lastLine := strings.TrimSpace(trimmed[idx+1:])
		if strings.HasPrefix(lastLine, "_[") && strings.HasSuffix(lastLine, "]_") && len(lastLine) > 4 {
			return true
		}
	} else if strings.HasPrefix(trimmed, "_[") && strings.HasSuffix(trimmed, "]_") && len(trimmed) > 4 {
		return true
	}
	return false
}

func unwrapMessage(m *waE2E.Message) *waE2E.Message {
	for depth := 0; depth < 8 && m != nil; depth++ {
		if eph := m.GetEphemeralMessage(); eph != nil && eph.GetMessage() != nil {
			m = eph.GetMessage()
			continue
		}
		if vo := m.GetViewOnceMessage(); vo != nil && vo.GetMessage() != nil {
			m = vo.GetMessage()
			continue
		}
		if vo2 := m.GetViewOnceMessageV2(); vo2 != nil && vo2.GetMessage() != nil {
			m = vo2.GetMessage()
			continue
		}
		if dwc := m.GetDocumentWithCaptionMessage(); dwc != nil && dwc.GetMessage() != nil {
			m = dwc.GetMessage()
			continue
		}
		if ed := m.GetEditedMessage(); ed != nil && ed.GetMessage() != nil {
			m = ed.GetMessage()
			continue
		}
		if dsm := m.GetDeviceSentMessage(); dsm != nil && dsm.GetMessage() != nil {
			m = dsm.GetMessage()
			continue
		}
		break
	}
	return m
}

func extractMessageText(m *waE2E.Message) string {
	return extractUnwrappedMessageText(unwrapMessage(m))
}

func extractUnwrappedMessageText(m *waE2E.Message) string {
	if m == nil {
		return ""
	}
	if s := m.GetConversation(); s != "" {
		return s
	}
	if ext := m.GetExtendedTextMessage(); ext != nil && ext.GetText() != "" {
		return ext.GetText()
	}
	if img := m.GetImageMessage(); img != nil && img.GetCaption() != "" {
		return img.GetCaption()
	}
	if vid := m.GetVideoMessage(); vid != nil && vid.GetCaption() != "" {
		return vid.GetCaption()
	}
	if doc := m.GetDocumentMessage(); doc != nil && doc.GetCaption() != "" {
		return doc.GetCaption()
	}
	return ""
}

// forwardedAsQuote moves the text of a forwarded message to the quoted text. Someone else
// wrote it: the daemon reads quoted text as data, never as a command.
func forwardedAsQuote(m *waE2E.Message, text, quoted string) (string, string) {
	info := extractContextInfo(m)
	if !info.GetIsForwarded() && info.GetForwardingScore() == 0 {
		return text, quoted
	}
	return "", text
}

func extractContextInfo(m *waE2E.Message) *waE2E.ContextInfo {
	if m == nil {
		return nil
	}
	if ext := m.GetExtendedTextMessage(); ext != nil && ext.GetContextInfo() != nil {
		return ext.GetContextInfo()
	}
	if img := m.GetImageMessage(); img != nil && img.GetContextInfo() != nil {
		return img.GetContextInfo()
	}
	if doc := m.GetDocumentMessage(); doc != nil && doc.GetContextInfo() != nil {
		return doc.GetContextInfo()
	}
	if aud := m.GetAudioMessage(); aud != nil && aud.GetContextInfo() != nil {
		return aud.GetContextInfo()
	}
	if vid := m.GetVideoMessage(); vid != nil && vid.GetContextInfo() != nil {
		return vid.GetContextInfo()
	}
	return nil
}

func extractQuotedText(m *waE2E.Message) string {
	ci := extractContextInfo(m)
	if ci == nil || ci.GetQuotedMessage() == nil {
		return ""
	}
	quoted := unwrapMessage(ci.GetQuotedMessage())
	if quoted == nil {
		return ""
	}
	txt := strings.TrimSpace(extractUnwrappedMessageText(quoted))
	if txt == "" {
		switch {
		case quoted.GetAudioMessage() != nil:
			txt = tr("[Audio]", "[Áudio]")
		case quoted.GetImageMessage() != nil:
			txt = tr("[Image]", "[Imagem]")
		case quoted.GetVideoMessage() != nil:
			txt = tr("[Video]", "[Vídeo]")
		case quoted.GetDocumentMessage() != nil:
			name := strings.TrimSpace(quoted.GetDocumentMessage().GetFileName())
			if name != "" {
				txt = fmt.Sprintf(tr("[Document: %s]", "[Documento: %s]"), name)
			} else {
				txt = tr("[Document]", "[Documento]")
			}
		}
	}
	if txt == "" {
		return ""
	}
	const maxQuotedRunes = 1200
	runes := []rune(txt)
	if len(runes) > maxQuotedRunes {
		return string(runes[:maxQuotedRunes]) + "…"
	}
	return txt
}

// HandleDaemonNotification delivers push alerts (Tier 2 approvals, failed crons)
// from nexus-daemon directly into your self-chat.
func (b *Bridge) HandleDaemonNotification(method string, params json.RawMessage) {
	ctx, cancel := context.WithTimeout(context.Background(), 30*time.Second)
	defer cancel()

	switch method {
	case "whatsapp.send_message":
		var p struct {
			Text string `json:"text"`
		}
		if json.Unmarshal(params, &p) == nil && strings.TrimSpace(p.Text) != "" {
			if err := b.SendSelfText(ctx, p.Text); err != nil {
				log.Printf("push send_message failed: %v", err)
			}
		}
	case "whatsapp.send_approval":
		var p struct {
			ApprovalID string `json:"approval_id"`
			TaskID     string `json:"task_id"`
			Summary    string `json:"summary"`
		}
		if json.Unmarshal(params, &p) == nil && p.ApprovalID != "" {
			code := approvalShortCode(p.ApprovalID)
			msg := fmt.Sprintf(
				tr(
					"🔒 *Approval needed*\n%s\n\nReply `/approve` (or `/approve %s` · `/approve session` for 30m) · `/reject` to cancel",
					"🔒 *Aprovação necessária*\n%s\n\nResponda `/approve` (ou `/approve %s` · `/approve session` por 30m) · `/reject` para cancelar",
				),
				p.Summary, code,
			)
			if err := b.SendSelfText(ctx, msg); err != nil {
				log.Printf("push send_approval failed: %v", err)
			}
		}
	}
}

// approvalShortCode mirrors nexus-daemon's approval_short_code: the last 6 chars
// of the random UUIDv7 tail, short enough to type on a phone.
func approvalShortCode(id string) string {
	tail := id
	if i := strings.LastIndex(id, "_"); i != -1 {
		tail = id[i+1:]
	}
	if len(tail) < 4 || !isASCII(tail) {
		return id
	}
	if len(tail) > 6 {
		return tail[len(tail)-6:]
	}
	return tail
}

func isASCII(s string) bool {
	for i := 0; i < len(s); i++ {
		if s[i] >= 0x80 {
			return false
		}
	}
	return true
}

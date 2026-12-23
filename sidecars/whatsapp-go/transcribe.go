package main

import (
	"bytes"
	"context"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
)

// Transcriber converts WhatsApp voice notes (OGG/Opus) to 16 kHz mono WAV via
// ffmpeg and transcribes locally with whisper-cli ($0 API cost).
type Transcriber struct {
	FFmpegBin  string
	WhisperBin string
	ModelPath  string
	Language   string
}

func DefaultTranscriber() Transcriber {
	model := os.Getenv("NEXUS_WHISPER_MODEL")
	if model == "" {
		if home, err := os.UserHomeDir(); err == nil {
			model = filepath.Join(home, ".cache", "whisper.cpp", "ggml-large-v3-turbo.bin")
		}
	}
	ffmpegBin := os.Getenv("NEXUS_FFMPEG_BIN")
	if ffmpegBin == "" {
		ffmpegBin = "ffmpeg"
	}
	whisperBin := os.Getenv("NEXUS_WHISPER_BIN")
	if whisperBin == "" {
		whisperBin = "whisper-cli"
	}
	lang := os.Getenv("NEXUS_WHISPER_LANG")
	if lang == "" {
		lang = "auto"
	}
	return Transcriber{
		FFmpegBin:  ffmpegBin,
		WhisperBin: whisperBin,
		ModelPath:  model,
		Language:   lang,
	}
}

// TranscribeBytes writes raw WhatsApp audio bytes to temp files, runs ffmpeg ->
// whisper-cli, cleans up every temp file, and returns the trimmed transcript.
func (t Transcriber) TranscribeBytes(ctx context.Context, audioBytes []byte, ext string) (string, error) {
	if len(audioBytes) == 0 {
		return "", errors.New("empty audio payload")
	}
	if t.ModelPath == "" {
		return "", errors.New("whisper model path not configured (set NEXUS_WHISPER_MODEL)")
	}
	if _, err := os.Stat(t.ModelPath); err != nil {
		return "", fmt.Errorf("whisper model not found at %s: %w", t.ModelPath, err)
	}
	if ext == "" {
		ext = ".ogg"
	}

	tmpDir, err := os.MkdirTemp("", "nexus-wa-audio-*")
	if err != nil {
		return "", err
	}
	defer os.RemoveAll(tmpDir)

	inPath := filepath.Join(tmpDir, "voice"+ext)
	wavPath := filepath.Join(tmpDir, "voice.wav")
	if err := os.WriteFile(inPath, audioBytes, 0o600); err != nil {
		return "", err
	}

	ff := exec.CommandContext(ctx, t.FFmpegBin,
		"-y", "-hide_banner", "-loglevel", "error",
		"-i", inPath,
		"-ar", "16000", "-ac", "1", "-c:a", "pcm_s16le",
		wavPath,
	)
	var ffErr bytes.Buffer
	ff.Stderr = &ffErr
	if err := ff.Run(); err != nil {
		return "", fmt.Errorf("ffmpeg failed: %w (%s)", err, strings.TrimSpace(ffErr.String()))
	}

	wh := exec.CommandContext(ctx, t.WhisperBin,
		"-m", t.ModelPath,
		"-l", t.Language,
		"-nt", "-np",
		"-f", wavPath,
	)
	var out, whErr bytes.Buffer
	wh.Stdout = &out
	wh.Stderr = &whErr
	if err := wh.Run(); err != nil {
		return "", fmt.Errorf("whisper-cli failed: %w (%s)", err, strings.TrimSpace(whErr.String()))
	}

	text := normalizeTranscript(out.String())
	if text == "" {
		return "", errors.New("whisper produced empty transcript")
	}
	return text, nil
}

func normalizeTranscript(raw string) string {
	var parts []string
	for _, line := range strings.Split(raw, "\n") {
		s := strings.TrimSpace(line)
		if s == "" || s == "[BLANK_AUDIO]" {
			continue
		}
		parts = append(parts, s)
	}
	return strings.TrimSpace(strings.Join(parts, " "))
}

package main

import (
	"context"
	"os"
	"path/filepath"
	"testing"
)

func TestTranscriberRunsLocalPipeline(t *testing.T) {
	dir := t.TempDir()
	fakeModel := filepath.Join(dir, "ggml-test.bin")
	if err := os.WriteFile(fakeModel, []byte("model"), 0o600); err != nil {
		t.Fatal(err)
	}
	fakeFFmpeg := filepath.Join(dir, "fake-ffmpeg")
	if err := os.WriteFile(fakeFFmpeg, []byte("#!/bin/sh\nout=\"\"\nfor arg in \"$@\"; do out=\"$arg\"; done\ncp /dev/null \"$out\"\n"), 0o755); err != nil {
		t.Fatal(err)
	}
	fakeWhisper := filepath.Join(dir, "fake-whisper")
	if err := os.WriteFile(fakeWhisper, []byte("#!/bin/sh\necho \" [BLANK_AUDIO] \"\necho \"  Oi Nexus, roda o status  \"\n"), 0o755); err != nil {
		t.Fatal(err)
	}

	tr := Transcriber{
		FFmpegBin:  fakeFFmpeg,
		WhisperBin: fakeWhisper,
		ModelPath:  fakeModel,
		Language:   "auto",
	}
	got, err := tr.TranscribeBytes(context.Background(), []byte("ogg-bytes"), ".ogg")
	if err != nil {
		t.Fatalf("transcribe: %v", err)
	}
	if got != "Oi Nexus, roda o status" {
		t.Fatalf("got %q", got)
	}
}

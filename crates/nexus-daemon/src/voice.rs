//! Local speech-to-text for the dashboard microphone button.
//!
//! `POST /api/v1/voice/transcribe` takes the raw recording bytes produced by
//! the browser `MediaRecorder` (WebM/Opus or MP4/AAC), converts them to 16 kHz
//! mono WAV with ffmpeg and transcribes them locally with whisper-cli — the same
//! pipeline the WhatsApp sidecar uses for voice notes ($0 API cost).

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::LazyLock;
use std::time::Duration;

use axum::body::Bytes;
use axum::http::{HeaderMap, StatusCode, header::CONTENT_TYPE};
use axum::response::{IntoResponse, Response};
use axum::Json;
use nexus_protocol::{lang::pick, os, tr};
use serde_json::json;
use tokio::process::Command;
use tokio::sync::Semaphore;

/// Upper bound for one recording (~10 min of Opus is well under this).
pub const MAX_VOICE_BYTES: usize = 25 * 1024 * 1024;

const FFMPEG_TIMEOUT: Duration = Duration::from_secs(60);
const WHISPER_TIMEOUT: Duration = Duration::from_secs(180);

/// whisper large-v3-turbo uses ~1.5 GB; never run two at once.
static WHISPER_SLOT: LazyLock<Semaphore> = LazyLock::new(|| Semaphore::new(1));

/// Running + waiting jobs; beyond this the request is refused instead of
/// holding another upload body in memory.
static VOICE_QUEUE: LazyLock<Semaphore> = LazyLock::new(|| Semaphore::new(3));

#[derive(Debug, Clone)]
struct VoiceConfig {
    ffmpeg: PathBuf,
    whisper: PathBuf,
    model: PathBuf,
    language: String,
}

/// launchd starts the daemon with a minimal PATH, so prefer Homebrew's absolute
/// path when the binary is there.
fn resolve_bin(env_key: &str, name: &str) -> PathBuf {
    if let Ok(v) = std::env::var(env_key)
        && !v.trim().is_empty()
    {
        return PathBuf::from(v);
    }
    for dir in ["/opt/homebrew/bin", "/usr/local/bin"] {
        let p = Path::new(dir).join(name);
        if p.is_file() {
            return p;
        }
    }
    PathBuf::from(name)
}

fn voice_config() -> VoiceConfig {
    let model = std::env::var("NEXUS_WHISPER_MODEL")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let home = os::home_var().unwrap_or_default();
            Path::new(&home).join(".cache/whisper.cpp/ggml-large-v3-turbo.bin")
        });
    let language = std::env::var("NEXUS_WHISPER_LANG")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| "pt".to_string());
    VoiceConfig {
        ffmpeg: resolve_bin("NEXUS_FFMPEG_BIN", "ffmpeg"),
        whisper: resolve_bin("NEXUS_WHISPER_BIN", "whisper-cli"),
        model,
        language,
    }
}

/// Maps the recorder MIME type to `(file extension, forced ffmpeg demuxer)`.
/// The demuxer is forced so ffmpeg never probes the upload as a playlist-style
/// format (hls, concat, …) that could pull other files or URLs.
fn input_format_for(content_type: Option<&str>) -> Option<(&'static str, &'static str)> {
    let essence = content_type
        .unwrap_or("")
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    match essence.as_str() {
        "audio/webm" | "video/webm" => Some(("webm", "matroska")),
        "audio/ogg" | "audio/opus" => Some(("ogg", "ogg")),
        "audio/mp4" | "audio/x-m4a" | "video/mp4" => Some(("m4a", "mov")),
        "audio/aac" => Some(("aac", "aac")),
        "audio/wav" | "audio/x-wav" | "audio/wave" => Some(("wav", "wav")),
        "audio/mpeg" | "audio/mp3" => Some(("mp3", "mp3")),
        _ => None,
    }
}

/// Removes the per-request temp dir even when the request future is dropped
/// (client cancelled) mid-way.
struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Decoded audio is capped at this length (16 kHz mono s16 ≈ 19 MB).
const MAX_DECODED_SECS: &str = "600";
/// Hard byte cap on the WAV too, in case odd timestamps defeat `-t`.
const MAX_DECODED_BYTES: &str = "24000000";

/// Joins whisper's stdout lines, dropping blanks and `[BLANK_AUDIO]`-style
/// non-speech markers.
pub fn normalize_transcript(raw: &str) -> String {
    raw.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .filter(|l| !(l.starts_with('[') && l.ends_with(']')))
        .collect::<Vec<_>>()
        .join(" ")
        .trim()
        .to_string()
}

#[derive(Debug, thiserror::Error)]
enum VoiceError {
    #[error("{}", pick("empty audio", "áudio vazio"))]
    Empty,
    #[error("{}", tr!("whisper model not found at {}", "modelo do whisper não encontrado em {}", .0))]
    ModelMissing(String),
    #[error("{0}")]
    Tool(String),
    #[error("{}", pick("could not make out any speech in this audio", "não entendi nada nesse áudio"))]
    Silence,
    #[error("{}", tr!("unsupported audio format: {}", "formato de áudio não suportado: {}", .0))]
    Unsupported(String),
    #[error("{}", pick("other audio is already waiting for transcription; try again in a moment", "já tem áudios na fila de transcrição; tente de novo em instantes"))]
    Busy,
}

async fn run_tool(mut cmd: Command, timeout: Duration, label: &str) -> Result<String, VoiceError> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let child = cmd
        .spawn()
        .map_err(|e| VoiceError::Tool(tr!("{label} did not start: {e}", "{label} não iniciou: {e}")))?;
    // Dropped at every return: a timeout also ends what a shim started.
    let _tree = os::ProcessTree::adopt(child.id());
    let out = tokio::time::timeout(timeout, child.wait_with_output())
        .await
        .map_err(|_| VoiceError::Tool(tr!("{label} took longer than {}s", "{label} passou de {}s", timeout.as_secs())))?
        .map_err(|e| VoiceError::Tool(tr!("{label} failed: {e}", "{label} falhou: {e}")))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let tail: String = err.trim().chars().rev().take(300).collect::<Vec<_>>().into_iter().rev().collect();
        return Err(VoiceError::Tool(tr!("{label} failed ({}): {tail}", "{label} falhou ({}): {tail}", out.status)));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

async fn transcribe_bytes(
    cfg: &VoiceConfig,
    audio: &[u8],
    content_type: Option<&str>,
) -> Result<String, VoiceError> {
    if audio.is_empty() {
        return Err(VoiceError::Empty);
    }
    let (ext, demuxer) = input_format_for(content_type)
        .ok_or_else(|| VoiceError::Unsupported(content_type.unwrap_or("?").to_string()))?;
    if !cfg.model.is_file() {
        return Err(VoiceError::ModelMissing(cfg.model.display().to_string()));
    }

    // One job at a time end to end, so concurrent uploads queue here instead of
    // piling up ffmpeg runs and WAVs on disk.
    let _queued = VOICE_QUEUE.try_acquire().map_err(|_| VoiceError::Busy)?;
    let _permit = WHISPER_SLOT
        .acquire()
        .await
        .map_err(|_| VoiceError::Tool(pick("the whisper queue is closed", "fila do whisper fechada").into()))?;

    // Created synchronously (no await between create and guard) and owner-only.
    let dir = std::env::temp_dir().join(format!("nexus-voice-{}", uuid::Uuid::new_v4()));
    // Windows: the user's temp folder already has a per-user ACL.
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder
        .create(&dir)
        .map_err(|e| VoiceError::Tool(format!("tmp dir: {e}")))?;
    let _cleanup = TempDirGuard(dir.clone());

    let input = dir.join(format!("input.{ext}"));
    let wav = dir.join("decoded.wav");
    tokio::fs::write(&input, audio)
        .await
        .map_err(|e| VoiceError::Tool(format!("tmp write: {e}")))?;

    let mut ff = Command::from(os::command(&cfg.ffmpeg));
    ff.args(["-y", "-hide_banner", "-loglevel", "error"])
        .args(["-protocol_whitelist", "file", "-f", demuxer, "-i"])
        .arg(&input)
        .args(["-vn", "-t", MAX_DECODED_SECS, "-fs", MAX_DECODED_BYTES])
        .args(["-ar", "16000", "-ac", "1", "-c:a", "pcm_s16le"])
        .arg(&wav);
    run_tool(ff, FFMPEG_TIMEOUT, "ffmpeg").await?;

    let mut wh = Command::from(os::command(&cfg.whisper));
    wh.arg("-m")
        .arg(&cfg.model)
        .args(["-l", &cfg.language, "-nt", "-np", "-f"])
        .arg(&wav);
    let raw = run_tool(wh, WHISPER_TIMEOUT, "whisper-cli").await?;
    let text = normalize_transcript(&raw);
    if text.is_empty() {
        return Err(VoiceError::Silence);
    }
    Ok(text)
}

/// `POST /api/v1/voice/transcribe` — body is the raw recording; returns `{ "text": "..." }`.
pub async fn transcribe_voice(headers: HeaderMap, body: Bytes) -> Response {
    let ct = headers.get(CONTENT_TYPE).and_then(|v| v.to_str().ok());
    let cfg = voice_config();
    let started = std::time::Instant::now();
    match transcribe_bytes(&cfg, &body, ct).await {
        Ok(text) => {
            tracing::info!(
                bytes = body.len(),
                chars = text.chars().count(),
                ms = started.elapsed().as_millis() as u64,
                "voice.transcribe ok"
            );
            Json(json!({ "text": text })).into_response()
        }
        Err(e) => {
            let status = match e {
                VoiceError::Empty | VoiceError::Silence => StatusCode::UNPROCESSABLE_ENTITY,
                VoiceError::Unsupported(_) => StatusCode::UNSUPPORTED_MEDIA_TYPE,
                VoiceError::Busy => StatusCode::TOO_MANY_REQUESTS,
                VoiceError::ModelMissing(_) | VoiceError::Tool(_) => StatusCode::INTERNAL_SERVER_ERROR,
            };
            tracing::warn!(error = %e, bytes = body.len(), "voice.transcribe failed");
            (status, Json(json!({ "error": e.to_string() }))).into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_drops_blank_and_markers() {
        let raw = "\n  Oi, tudo bem?  \n[BLANK_AUDIO]\n Quero ver os crons. \n";
        assert_eq!(normalize_transcript(raw), "Oi, tudo bem? Quero ver os crons.");
        assert_eq!(normalize_transcript("[Música]\n\n"), "");
    }

    #[test]
    fn input_format_follows_mime_and_forces_demuxer() {
        assert_eq!(input_format_for(Some("audio/webm;codecs=opus")), Some(("webm", "matroska")));
        assert_eq!(input_format_for(Some("audio/mp4")), Some(("m4a", "mov")));
        assert_eq!(input_format_for(Some("audio/ogg")), Some(("ogg", "ogg")));
        assert_eq!(input_format_for(Some("audio/wav")), Some(("wav", "wav")));
        assert_eq!(input_format_for(Some("application/vnd.apple.mpegurl")), None);
        assert_eq!(input_format_for(None), None);
    }

    #[tokio::test]
    async fn bad_input_is_rejected_before_spawning_tools() {
        let cfg = VoiceConfig {
            ffmpeg: "/nonexistent/ffmpeg".into(),
            whisper: "/nonexistent/whisper".into(),
            model: "/nonexistent/model.bin".into(),
            language: "pt".into(),
        };
        let webm = Some("audio/webm");
        assert!(matches!(transcribe_bytes(&cfg, &[], webm).await, Err(VoiceError::Empty)));
        assert!(matches!(
            transcribe_bytes(&cfg, b"abc", Some("text/plain")).await,
            Err(VoiceError::Unsupported(_))
        ));
        assert!(matches!(
            transcribe_bytes(&cfg, b"abc", webm).await,
            Err(VoiceError::ModelMissing(_))
        ));
    }

    #[test]
    fn temp_dir_guard_removes_dir_on_drop() {
        let dir = std::env::temp_dir().join(format!("nexus-voice-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("x"), b"1").unwrap();
        drop(TempDirGuard(dir.clone()));
        assert!(!dir.exists());
    }

    /// Real ffmpeg + whisper run:
    /// `NEXUS_VOICE_SAMPLE=/path/sample.webm cargo test -p nexus-daemon --lib voice -- --ignored`
    #[tokio::test]
    #[ignore = "needs ffmpeg, whisper-cli, the model and NEXUS_VOICE_SAMPLE"]
    async fn transcribes_real_sample() {
        let path = std::env::var("NEXUS_VOICE_SAMPLE").expect("NEXUS_VOICE_SAMPLE");
        let bytes = std::fs::read(&path).expect("sample");
        let ct = if path.ends_with(".wav") { "audio/wav" } else { "audio/webm" };
        let text = transcribe_bytes(&voice_config(), &bytes, Some(ct))
            .await
            .expect("transcript");
        eprintln!("TRANSCRIPT: {text}");
        assert!(text.to_lowercase().contains("cron"), "{text}");
    }
}

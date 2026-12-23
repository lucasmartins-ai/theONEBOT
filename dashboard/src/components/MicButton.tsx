import { useEffect, useRef, useState } from 'react';
import { Loader2, Mic, Square, X } from 'lucide-react';
import { api, ApiError } from '../api/client';
import { translate, useT } from '../i18n';
import { micMsg } from '../i18n/messages/mic';

/** Auto-stop so a forgotten recording never grows unbounded. */
const MAX_RECORDING_SECS = 600;

const MIME_CANDIDATES = ['audio/webm;codecs=opus', 'audio/mp4', 'audio/webm', 'audio/ogg;codecs=opus'];

function pickMimeType(): string | undefined {
  if (typeof MediaRecorder === 'undefined') return undefined;
  return MIME_CANDIDATES.find((m) => MediaRecorder.isTypeSupported(m));
}

function describeError(err: unknown): string {
  if (err instanceof ApiError) {
    try {
      const parsed = JSON.parse(err.message) as { error?: string };
      if (parsed.error) return parsed.error;
    } catch {
      /* plain-text body */
    }
    return err.message;
  }
  if (err instanceof DOMException && (err.name === 'NotAllowedError' || err.name === 'SecurityError')) {
    return translate(micMsg, 'permissionDenied');
  }
  if (err instanceof DOMException && err.name === 'NotFoundError') {
    return translate(micMsg, 'noMic');
  }
  return err instanceof Error ? err.message : String(err);
}

type Phase = 'idle' | 'starting' | 'recording' | 'transcribing';

interface MicButtonProps {
  onTranscript: (text: string) => void;
  onError: (message: string | null) => void;
  disabled?: boolean;
}

/**
 * Click to record, click again to stop. The audio is transcribed locally by the
 * daemon (ffmpeg + whisper-cli) and the text lands in the composer for review —
 * nothing is sent automatically.
 */
export function MicButton({ onTranscript, onError, disabled }: MicButtonProps) {
  const t = useT(micMsg);
  const [phase, setPhase] = useState<Phase>('idle');
  const [elapsed, setElapsed] = useState(0);
  const recorderRef = useRef<MediaRecorder | null>(null);
  const streamRef = useRef<MediaStream | null>(null);
  const chunksRef = useRef<Blob[]>([]);
  const cancelledRef = useRef(false);
  const failedRef = useRef(false);
  const busyRef = useRef(false);
  const mountedRef = useRef(true);
  const timerRef = useRef<number | null>(null);

  const releaseMic = () => {
    if (timerRef.current !== null) {
      window.clearInterval(timerRef.current);
      timerRef.current = null;
    }
    streamRef.current?.getTracks().forEach((t) => t.stop());
    streamRef.current = null;
  };

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      // Unmount (e.g. switching conversation) discards any recording or
      // in-flight transcript so text never lands in another thread's draft.
      mountedRef.current = false;
      cancelledRef.current = true;
      if (recorderRef.current?.state === 'recording') recorderRef.current.stop();
      releaseMic();
    };
  }, []);

  const handleStop = async (mimeType: string) => {
    releaseMic();
    recorderRef.current = null;
    const blob = new Blob(chunksRef.current, { type: mimeType });
    chunksRef.current = [];
    if (cancelledRef.current || failedRef.current || blob.size === 0) {
      busyRef.current = false;
      if (mountedRef.current) setPhase('idle');
      return;
    }
    setPhase('transcribing');
    try {
      const { text } = await api.transcribeVoice(blob);
      if (mountedRef.current && text.trim()) onTranscript(text.trim());
    } catch (err) {
      if (mountedRef.current) onError(describeError(err));
    } finally {
      busyRef.current = false;
      if (mountedRef.current) setPhase('idle');
    }
  };

  const start = async () => {
    if (busyRef.current) return;
    onError(null);
    if (!navigator.mediaDevices?.getUserMedia || typeof MediaRecorder === 'undefined') {
      onError(t('unsupported'));
      return;
    }
    busyRef.current = true;
    setPhase('starting');
    try {
      const stream = await navigator.mediaDevices.getUserMedia({ audio: true });
      if (!mountedRef.current) {
        // Permission resolved after the composer went away: release at once.
        stream.getTracks().forEach((t) => t.stop());
        return;
      }
      streamRef.current = stream;
      const mimeType = pickMimeType();
      const recorder = new MediaRecorder(stream, mimeType ? { mimeType } : undefined);
      chunksRef.current = [];
      cancelledRef.current = false;
      failedRef.current = false;
      recorder.ondataavailable = (e) => {
        if (e.data.size > 0) chunksRef.current.push(e.data);
      };
      recorder.onerror = () => {
        failedRef.current = true;
        if (mountedRef.current) onError(t('recordingFailed'));
        if (recorder.state === 'recording') recorder.stop();
      };
      recorder.onstop = () => void handleStop(recorder.mimeType || mimeType || 'audio/webm');
      recorder.start(1000);
      recorderRef.current = recorder;
      setElapsed(0);
      setPhase('recording');
      const startedAt = Date.now();
      timerRef.current = window.setInterval(() => {
        const secs = Math.floor((Date.now() - startedAt) / 1000);
        setElapsed(secs);
        if (secs >= MAX_RECORDING_SECS && recorder.state === 'recording') recorder.stop();
      }, 250);
    } catch (err) {
      releaseMic();
      busyRef.current = false;
      if (mountedRef.current) {
        setPhase('idle');
        onError(describeError(err));
      }
    }
  };

  const stop = (cancel: boolean) => {
    const recorder = recorderRef.current;
    // Only the first Stop/Cancel counts; a second click before `onstop` fires
    // must not flip a cancel back into a send.
    if (recorder?.state !== 'recording') return;
    cancelledRef.current = cancel;
    recorder.stop();
  };

  const mmss = `${Math.floor(elapsed / 60)}:${String(elapsed % 60).padStart(2, '0')}`;

  if (phase === 'recording') {
    return (
      <div className="inline-flex items-center gap-1">
        <button
          type="button"
          onClick={() => stop(true)}
          aria-label={t('cancelRecording')}
          title={t('cancelRecording')}
          className="neu-btn inline-flex h-11 w-9 pointer-coarse:w-11 items-center justify-center"
        >
          <X className="h-4 w-4 lb-text-muted" />
        </button>
        <button
          type="button"
          onClick={() => stop(false)}
          aria-label={t('stopAndTranscribe')}
          title={t('stopAndTranscribe')}
          className="neu-btn inline-flex h-11 items-center gap-1.5 px-3 text-rose-400"
        >
          <span className="h-2 w-2 animate-pulse rounded-full bg-rose-500" />
          <span className="font-mono text-xs tabular-nums">{mmss}</span>
          <Square className="h-3.5 w-3.5 fill-current" />
        </button>
      </div>
    );
  }

  return (
    <button
      type="button"
      onClick={() => void start()}
      disabled={disabled || phase !== 'idle'}
      aria-label={phase === 'transcribing' ? t('transcribingLabel') : t('record')}
      title={phase === 'transcribing' ? t('transcribingTitle') : t('speakInstead')}
      className="neu-btn inline-flex h-11 w-11 shrink-0 items-center justify-center disabled:opacity-50"
    >
      {phase !== 'idle' ? (
        <Loader2 className="h-4 w-4 animate-spin lb-text-accent" />
      ) : (
        <Mic className="h-4 w-4 lb-text-accent" />
      )}
    </button>
  );
}

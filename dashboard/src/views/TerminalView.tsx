import { useEffect, useRef, useState } from 'react';
import { Terminal as XTerm } from '@xterm/xterm';
import { FitAddon } from '@xterm/addon-fit';
import { Lock, Play, Unlock } from 'lucide-react';
import { api, ptyWsUrl } from '../api/client';
import { useT } from '../i18n';
import { terminalMsg } from '../i18n/messages/terminal';

interface MobileKey {
  label: string;
  normal: string;
  appCursor?: string;
}

const MOBILE_KEYS: MobileKey[] = [
  { label: 'ESC', normal: '\x1b' },
  { label: 'TAB', normal: '\t' },
  { label: 'CTRL+C', normal: '\x03' },
  { label: 'CTRL+D', normal: '\x04' },
  { label: '↑', normal: '\x1b[A', appCursor: '\x1bOA' },
  { label: '↓', normal: '\x1b[B', appCursor: '\x1bOB' },
  { label: '↵', normal: '\r' },
];

interface TerminalViewProps {
  initialSessionId?: string | null;
  onConsumeInitialSession?: () => void;
}

export function TerminalView({ initialSessionId, onConsumeInitialSession }: TerminalViewProps = {}) {
  const t = useT(terminalMsg);
  const [sessions, setSessions] = useState<string[]>([]);
  const [activeId, setActiveId] = useState<string | null>(initialSessionId ?? null);
  const [interactive, setInteractive] = useState(Boolean(initialSessionId));
  const [connected, setConnected] = useState(false);

  const containerRef = useRef<HTMLDivElement | null>(null);
  const termRef = useRef<XTerm | null>(null);
  const wsRef = useRef<WebSocket | null>(null);
  const interactiveRef = useRef(interactive);
  interactiveRef.current = interactive;

  const refreshSessions = async () => {
    const r = await api.ptys();
    setSessions(r.sessions);
    setActiveId((prev) => {
      if (prev && r.sessions.includes(prev)) return prev;
      return r.sessions[0] ?? prev;
    });
  };

  useEffect(() => {
    if (!initialSessionId) return;
    setActiveId(initialSessionId);
    setInteractive(true);
    void refreshSessions();
    onConsumeInitialSession?.();
  }, [initialSessionId, onConsumeInitialSession]);

  useEffect(() => {
    refreshSessions().catch(() => {});
  }, []);

  useEffect(() => {
    if (!activeId || !containerRef.current) return;
    let disposed = false;
    const el = containerRef.current;
    const term = new XTerm({
      cursorBlink: true,
      fontSize: window.innerWidth < 640 ? 12 : 13,
      fontFamily: '"JetBrains Mono", "SF Mono", ui-monospace, monospace',
      theme: {
        background: '#0e1013',
        foreground: '#ebe9e4',
        cursor: '#eab34d',
        selectionBackground: 'rgba(234, 179, 77, 0.28)',
      },
    });
    const fit = new FitAddon();
    term.loadAddon(fit);
    term.open(el);
    fit.fit();
    termRef.current = term;

    let ws: WebSocket | null = null;
    const disp = term.onData((data) => {
      if (interactiveRef.current && ws && ws.readyState === WebSocket.OPEN) {
        ws.send(JSON.stringify({ type: 'input', data }));
      }
    });

    const onResize = () => {
      fit.fit();
      if (ws && ws.readyState === WebSocket.OPEN) {
        ws.send(JSON.stringify({ type: 'resize', rows: term.rows, cols: term.cols }));
      }
    };
    window.addEventListener('resize', onResize);
    const ro = new ResizeObserver(() => onResize());
    ro.observe(el);

    void api
      .streamTicket('pty', activeId)
      .then(({ ticket }) => {
        if (disposed) return;
        const sock = new WebSocket(ptyWsUrl(activeId, ticket));
        sock.binaryType = 'arraybuffer';
        ws = sock;
        wsRef.current = sock;

        sock.onopen = () => {
          setConnected(true);
          sock.send(JSON.stringify({ type: 'resize', rows: term.rows, cols: term.cols }));
        };
        sock.onclose = () => setConnected(false);
        sock.onmessage = (e) => {
          if (e.data instanceof ArrayBuffer) {
            term.write(new Uint8Array(e.data));
          } else if (typeof e.data === 'string') {
            term.write(e.data);
          }
        };
      })
      .catch(() => {
        if (!disposed) setConnected(false);
      });

    return () => {
      disposed = true;
      ro.disconnect();
      window.removeEventListener('resize', onResize);
      disp.dispose();
      if (ws) ws.close();
      term.dispose();
      termRef.current = null;
      wsRef.current = null;
      setConnected(false);
    };
  }, [activeId]);

  const handleSpawn = async () => {
    const r = await api.spawnPty();
    await refreshSessions();
    setActiveId(r.session_id);
    setInteractive(true);
  };

  const sendKey = (key: MobileKey) => {
    if (!interactive) return;
    const sock = wsRef.current;
    if (sock && sock.readyState === WebSocket.OPEN) {
      const useAppCursor = Boolean(termRef.current?.modes.applicationCursorKeysMode);
      const data = useAppCursor && key.appCursor ? key.appCursor : key.normal;
      sock.send(JSON.stringify({ type: 'input', data }));
    }
  };

  return (
    <div className="flex h-full w-full min-w-0 flex-col gap-2.5 overflow-hidden px-3 py-2.5 sm:px-6 sm:py-4">
      <div className="neu-card flex w-full min-w-0 shrink-0 flex-col gap-2 rounded-2xl p-3 sm:flex-row sm:flex-wrap sm:items-center sm:justify-between">
        <div className="flex w-full min-w-0 items-center gap-2 sm:w-auto sm:flex-1">
          <select
            value={activeId ?? ''}
            onChange={(e) => setActiveId(e.target.value || null)}
            aria-label={t('ptySession')}
            className="neu-well min-w-0 flex-1 rounded-xl px-3 py-2 font-mono text-xs text-[color:var(--lb-gold-hi)] focus:outline-none sm:max-w-xs"
          >
            <option value="">{t('selectSession')}</option>
            {sessions.map((id) => (
              <option key={id} value={id}>
                {id}
              </option>
            ))}
          </select>
          <button
            type="button"
            onClick={() => void handleSpawn()}
            className="neu-btn-gold inline-flex items-center gap-1.5 rounded-xl px-3.5 py-2 text-xs font-semibold"
          >
            <Play className="h-3.5 w-3.5" />
            {t('newShell')}
          </button>
        </div>

        <div className="flex items-center gap-2">
          <span
            className={`neu-well inline-flex items-center gap-1.5 rounded-xl px-2.5 py-1.5 font-mono text-2xs ${
              connected ? 'text-emerald-300' : 'text-[var(--lb-text-dim)]'
            }`}
          >
            <span
              className={`h-2 w-2 rounded-full ${
                connected ? 'bg-emerald-400 shadow-[0_0_6px_#34d399]' : 'bg-[var(--lb-border-strong)]'
              }`}
            />
            {connected ? t('live') : t('offline')}
          </span>
          <button
            type="button"
            onClick={() => setInteractive((v) => !v)}
            className={`neu-btn inline-flex items-center gap-1.5 rounded-xl px-3 py-1.5 font-mono text-xs ${
              interactive ? 'border-[color:var(--lb-accent)]/45 text-[color:var(--lb-gold-hi)]' : 'text-[var(--lb-text-muted)]'
            }`}
          >
            {interactive ? (
              <>
                <Unlock className="h-3.5 w-3.5" /> {t('controlOn')}
              </>
            ) : (
              <>
                <Lock className="h-3.5 w-3.5" /> {t('takeControl')}
              </>
            )}
          </button>
        </div>
      </div>

      <div className="neu-well min-h-0 flex-1 overflow-hidden rounded-2xl p-2.5">
        {activeId ? (
          <div ref={containerRef} className="h-full w-full" />
        ) : (
          <div className="flex h-full items-center justify-center px-4 text-center text-xs text-[var(--lb-text-dim)]">
            {t('emptyHint')}
          </div>
        )}
      </div>

      {/* Mobile Touch Hardware Keys Strip */}
      {activeId && (
        <div
          className="flex shrink-0 items-center gap-1.5 overflow-x-auto pb-1 md:hidden"
          style={{ paddingBottom: 'max(0.25rem, env(safe-area-inset-bottom))' }}
        >
          {MOBILE_KEYS.map((k) => (
            <button
              key={k.label}
              type="button"
              disabled={!interactive || !connected}
              onClick={() => sendKey(k)}
              title={interactive ? t('sendKey', { key: k.label }) : t('takeControlFirst')}
              className="neu-btn shrink-0 rounded-xl px-3 py-2 font-mono text-2xs font-semibold text-[var(--lb-text)] disabled:opacity-40"
            >
              {k.label}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}

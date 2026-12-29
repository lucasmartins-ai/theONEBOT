import { useEffect, useRef, useState } from 'react';
import { Terminal as XTerm } from '@xterm/xterm';
import { FitAddon } from '@xterm/addon-fit';
import { RefreshCw } from 'lucide-react';
import { api, ptyWsUrl } from '../../api/client';
import type { SwarmNodeStage } from '../../api/swarm';
import { useT } from '../../i18n';
import { swarmMsg } from '../../i18n/messages/swarm';
import { swarmStore } from '../../live/swarmStore';

interface WorkerPtyTabProps {
  taskId: string;
  stage: SwarmNodeStage;
  visible: boolean;
}

export function WorkerPtyTab({ taskId, stage, visible }: WorkerPtyTabProps) {
  const t = useT(swarmMsg);
  const containerRef = useRef<HTMLDivElement | null>(null);
  const fitRef = useRef<FitAddon | null>(null);
  const termRef = useRef<XTerm | null>(null);
  const wsRef = useRef<WebSocket | null>(null);
  const [activated, setActivated] = useState(visible);
  const [missingWorktree, setMissingWorktree] = useState(false);
  const [connected, setConnected] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [nonce, setNonce] = useState(0);

  const hasWorktree = stage !== 'queued';

  useEffect(() => {
    if (visible) setActivated(true);
  }, [visible]);

  useEffect(() => {
    if (!activated || !hasWorktree) return;
    let disposed = false;
    let ro: ResizeObserver | null = null;
    let onResizeRef: (() => void) | null = null;
    let disp: { dispose: () => void } | null = null;
    let ws: WebSocket | null = null;
    let term: XTerm | null = null;

    setError(null);
    setMissingWorktree(false);

    void (async () => {
      try {
        const diff = await swarmStore.prefetchNodeDiff(taskId, nonce > 0);
        if (disposed) return;
        if (diff && !diff.has_worktree) {
          setMissingWorktree(true);
          return;
        }

        const el = containerRef.current;
        if (!el) return;

        const instance = new XTerm({
          cursorBlink: true,
          fontSize: 13,
          fontFamily: '"JetBrains Mono", "SF Mono", ui-monospace, monospace',
          theme: {
            background: '#0e1013',
            foreground: '#ebe9e4',
            cursor: '#eab34d',
            selectionBackground: 'rgba(234, 179, 77, 0.28)',
          },
        });
        const fit = new FitAddon();
        instance.loadAddon(fit);
        instance.open(el);
        if (el.offsetParent !== null) {
          fit.fit();
        }
        term = instance;
        termRef.current = instance;
        fitRef.current = fit;

        disp = instance.onData((data) => {
          if (ws && ws.readyState === WebSocket.OPEN) {
            ws.send(JSON.stringify({ type: 'input', data }));
          }
        });

        const onResize = () => {
          if (el.offsetParent === null) return;
          fit.fit();
          if (ws && ws.readyState === WebSocket.OPEN) {
            ws.send(JSON.stringify({ type: 'resize', rows: instance.rows, cols: instance.cols }));
          }
        };
        onResizeRef = onResize;
        window.addEventListener('resize', onResize);
        ro = new ResizeObserver(() => onResize());
        ro.observe(el);

        const { session_id } = await api.spawnPty({ taskId });
        if (disposed) return;
        const tik = await api.streamTicket('pty', session_id);
        if (disposed) return;

        const sock = new WebSocket(ptyWsUrl(session_id, tik.ticket));
        sock.binaryType = 'arraybuffer';
        ws = sock;
        wsRef.current = sock;

        sock.onopen = () => {
          setConnected(true);
          if (el.offsetParent !== null) {
            fit.fit();
          }
          sock.send(JSON.stringify({ type: 'resize', rows: instance.rows, cols: instance.cols }));
        };
        sock.onclose = () => setConnected(false);
        sock.onmessage = (e) => {
          if (e.data instanceof ArrayBuffer) {
            instance.write(new Uint8Array(e.data));
          } else if (typeof e.data === 'string') {
            instance.write(e.data);
          }
        };
      } catch (err) {
        if (!disposed) {
          setConnected(false);
          const msg = err instanceof Error ? err.message : String(err);
          if (/has no worktree/i.test(msg)) {
            setMissingWorktree(true);
          } else {
            setError(msg);
          }
        }
      }
    })();

    return () => {
      disposed = true;
      ro?.disconnect();
      if (onResizeRef) window.removeEventListener('resize', onResizeRef);
      disp?.dispose();
      ws?.close();
      term?.dispose();
      termRef.current = null;
      fitRef.current = null;
      wsRef.current = null;
      setConnected(false);
    };
  }, [taskId, hasWorktree, activated, nonce]);

  useEffect(() => {
    const el = containerRef.current;
    if (!visible || !el || el.offsetParent === null || !fitRef.current || !termRef.current) return;
    fitRef.current.fit();
    const ws = wsRef.current;
    if (ws && ws.readyState === WebSocket.OPEN) {
      ws.send(JSON.stringify({ type: 'resize', rows: termRef.current.rows, cols: termRef.current.cols }));
    }
  }, [visible]);

  if (!hasWorktree || missingWorktree) {
    return (
      <div className="flex flex-1 items-center justify-center p-6 text-center text-xs lb-text-dim">
        {t('ptyNoWorktree')}
      </div>
    );
  }

  return (
    <div className="flex min-h-0 flex-1 flex-col gap-2 p-3">
      <div className="flex items-center justify-between gap-2">
        <div className="flex items-center gap-2 font-mono text-2xs lb-text-muted">
          <span
            className={`h-2 w-2 rounded-full ${
              connected ? 'bg-emerald-400' : 'bg-[var(--lb-border-strong)]'
            }`}
          />
          <span>{t('ptyConnectHint')}</span>
        </div>
        <button
          type="button"
          onClick={() => setNonce((n) => n + 1)}
          className="neu-btn inline-flex items-center gap-1 rounded-[var(--lb-radius-btn)] px-2.5 py-1 font-mono text-2xs lb-text-muted"
        >
          <RefreshCw className="h-3 w-3" />
          <span>{t('ptyReconnect')}</span>
        </button>
      </div>
      {error && (
        <p className="font-mono text-xs text-rose-300">{error}</p>
      )}
      <div className="neu-well min-h-0 flex-1 overflow-hidden rounded-[var(--lb-radius-card)] p-2">
        <div ref={containerRef} className="h-full w-full" />
      </div>
    </div>
  );
}

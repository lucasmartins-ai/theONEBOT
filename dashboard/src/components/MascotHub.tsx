import {
  createContext,
  useContext,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type CSSProperties,
  type ReactNode,
} from 'react';
import { createPortal } from 'react-dom';
import type { ApprovalItem, TaskItem, ThreadSummary } from '../api/client';
import { useT } from '../i18n';
import { mascotMsg } from '../i18n/messages/mascot';
import { useTaskPlaces, useTurnSteps, type TaskPlace } from '../live/liveTurns';
import { mascotStore, useMascot } from '../mascot/mascotStore';
import { approvalLine, fmtRelativePast, friendlyToolLabel } from '../utils/humanize';
import { formatElapsed, verbFor } from './AgentWatch';
import { MascotBody, MascotCaption } from './CompanionMascot';
import { ChevronRightIcon } from './icons/OnebotIcons';

/**
 * The ring as a control: it shows what the agents are doing, and a click opens the list
 * behind it (what waits for the user, what is running, what just ended), each line leading
 * to the place where it happens.
 */

export interface HubValue {
  approvals: ApprovalItem[];
  tasks: TaskItem[];
  threads: ThreadSummary[];
  healthIssues: number;
  openThread: (threadId: string) => void;
  openProject: (projectId: string) => void;
  openSession: (projectId: string, source: string, sessionId: string) => void;
  openApprovals: () => void;
  openHealth: () => void;
  openLimits: () => void;
  openLearnings: () => void;
  openLook: () => void;
}

const HubContext = createContext<HubValue | null>(null);
export const MascotHubProvider = HubContext.Provider;

interface HubRow {
  key: string;
  group: 'you' | 'now' | 'ended';
  tone: 'ask' | 'busy' | 'ok' | 'bad' | 'warn';
  title: string;
  detail: string | null;
  time: string | null;
  /** Conversation or project it belongs to. */
  where: string | null;
  open?: () => void;
}

/** Finished work stays on the list this long. */
const ENDED_S = 30 * 60;
const QUOTA_LOW = 0.1;

const firstLine = (s: string) => {
  const line = s.trim().split('\n')[0] ?? '';
  return line.length > 90 ? `${line.slice(0, 90)}…` : line;
};

/** Project turns are stored as "[engine] project · request": only the request reads well. */
const requestOf = (task: TaskItem) => {
  const m = /^\[[\w-]+\] [^\n]*? · ([^]*)$/.exec(task.objective);
  return firstLine(m?.[1] || task.objective);
};

const isRunning = (t: TaskItem) => t.status === 'RUNNING' && t.role !== 'script' && !t.parent_task_id;

function openerOf(hub: HubValue, place: TaskPlace | undefined, projectId?: string | null): (() => void) | undefined {
  const thread = place?.threadId;
  if (thread) return () => hub.openThread(thread);
  const project = place?.projectId ?? projectId;
  if (!project) return undefined;
  const { source, sessionId } = place ?? {};
  if (source && sessionId) return () => hub.openSession(project, source, sessionId);
  return () => hub.openProject(project);
}

function useHubRows(): HubRow[] {
  const hub = useContext(HubContext);
  const t = useT(mascotMsg);
  const live = useMascot();
  const places = useTaskPlaces();
  const steps = useTurnSteps();
  if (!hub) return [];

  const nowS = Date.now() / 1000;
  const threadTitle = (id: string | null | undefined) =>
    (id && hub.threads.find((x) => x.thread_id === id)?.title) || null;
  const rows: HubRow[] = hub.approvals.slice(0, 3).map((a) => ({
    key: a.approval_id,
    group: 'you',
    tone: 'ask',
    title: threadTitle(a.thread_id) ?? friendlyToolLabel(a.tool_name),
    detail: firstLine(approvalLine(a.action_summary)),
    time: null,
    where: a.thread_id ?? null,
    open: () => (a.thread_id ? hub.openThread(a.thread_id) : hub.openApprovals()),
  }));
  if (hub.healthIssues > 0) {
    rows.push({
      key: 'health',
      group: 'you',
      tone: 'warn',
      title: t('hubHealth', { n: hub.healthIssues }),
      detail: null,
      time: null,
      where: null,
      open: hub.openHealth,
    });
  }
  if (live.quotaLeft <= QUOTA_LOW) {
    rows.push({
      key: 'quota',
      group: 'you',
      tone: 'warn',
      title: t('capQuota'),
      detail: live.state === 'quota' ? live.detail : null,
      time: null,
      where: null,
      open: hub.openLimits,
    });
  }

  const titleOf = (task: TaskItem) => threadTitle(places[task.task_id]?.threadId) ?? requestOf(task);
  const whereOf = (task: TaskItem) => places[task.task_id]?.threadId ?? task.project_id ?? null;
  const asking = new Set(hub.approvals.map((a) => a.task_id));
  for (const task of hub.tasks.filter((x) => isRunning(x) && !asking.has(x.task_id)).slice(0, 5)) {
    const last = steps[task.task_id]?.at(-1);
    rows.push({
      key: task.task_id,
      group: 'now',
      tone: 'busy',
      title: titleOf(task),
      detail: last ? `${verbFor(last.tool).now}${last.target ? ` ${last.target}` : ''}` : (task.project_id ?? null),
      time: formatElapsed(nowS - task.created_at),
      where: whereOf(task),
      open: openerOf(hub, places[task.task_id], task.project_id),
    });
  }
  // Only work with a place to go back to: scheduled runs end all day long.
  const ended = hub.tasks
    .filter((x) => (x.status === 'DONE' || x.status === 'FAILED') && !x.parent_task_id)
    .filter((x) => nowS - x.updated_at < ENDED_S && (places[x.task_id]?.threadId || x.project_id))
    .sort((a, b) => b.updated_at - a.updated_at);
  const shown = new Set<string>();
  for (const task of ended) {
    const where = whereOf(task) as string;
    // One line per conversation, and none for one that is busy again.
    if (shown.has(where) || rows.some((r) => r.where === where)) continue;
    shown.add(where);
    if (shown.size > 3) break;
    rows.push({
      key: task.task_id,
      group: 'ended',
      tone: task.status === 'DONE' ? 'ok' : 'bad',
      title: titleOf(task),
      detail: task.status === 'DONE' ? (task.project_id ?? null) : t('stateError'),
      time: fmtRelativePast(task.updated_at),
      where,
      open: openerOf(hub, places[task.task_id], task.project_id),
    });
  }
  return rows;
}

/** Conversations with something going on, for marks in lists. */
export function useBusyPlaces(): { threads: Map<string, 'thinking' | 'approval'>; sessions: Set<string> } {
  const hub = useContext(HubContext);
  const places = useTaskPlaces();
  const threads = new Map<string, 'thinking' | 'approval'>();
  const sessions = new Set<string>();
  for (const task of hub?.tasks ?? []) {
    if (!isRunning(task)) continue;
    const p = places[task.task_id];
    if (p?.threadId) threads.set(p.threadId, 'thinking');
    if (p?.source && p.sessionId) sessions.add(`${p.source}:${p.sessionId}`);
  }
  for (const a of hub?.approvals ?? []) if (a.thread_id) threads.set(a.thread_id, 'approval');
  return { threads, sessions };
}

export function MascotHub({
  size,
  side,
  face,
  caption = false,
  className = '',
}: {
  size: number;
  /** Where the list opens, relative to the ring. */
  side: 'above' | 'below';
  /** Drawn in place of the ring (another state, or a member of the crew). */
  face?: ReactNode;
  /** Says beside the ring what is happening, while something is. */
  caption?: boolean;
  className?: string;
}) {
  const t = useT(mascotMsg);
  const live = useMascot();
  const [open, setOpen] = useState(false);
  const btn = useRef<HTMLButtonElement>(null);
  return (
    <>
      <button
        ref={btn}
        type="button"
        aria-haspopup="dialog"
        aria-expanded={open}
        aria-label={t('hubOpen', { caption: live.caption })}
        title={t('hubTitle')}
        onClick={() => {
          mascotStore.poke();
          setOpen((v) => !v);
        }}
        className={`lb-hub lb-tap ${className}`}
      >
        {face ?? <MascotBody state={live.state} size={size} text={live.detail} quotaLeft={live.quotaLeft} />}
        {caption && live.state !== 'idle' && (
          <MascotCaption state={live.state} caption={live.caption} className="hidden max-w-[15rem] sm:inline-flex" />
        )}
      </button>
      {open && <HubPanel anchor={btn} side={side} onClose={() => setOpen(false)} />}
    </>
  );
}

const GAP = 10;
const EDGE = 12;

function HubPanel({
  anchor,
  side,
  onClose,
}: {
  anchor: React.RefObject<HTMLButtonElement | null>;
  side: 'above' | 'below';
  onClose: () => void;
}) {
  const t = useT(mascotMsg);
  const hub = useContext(HubContext);
  const rows = useHubRows();
  const live = useMascot();
  const ref = useRef<HTMLDivElement>(null);
  const [style, setStyle] = useState<CSSProperties>({ visibility: 'hidden' });
  // Elapsed times move on while the list is open.
  const [, tick] = useState(0);

  useLayoutEffect(() => {
    const place = () => {
      const a = anchor.current?.getBoundingClientRect();
      const p = ref.current;
      if (!a || !p) return;
      const left = Math.max(EDGE, Math.min(a.left - 6, window.innerWidth - p.offsetWidth - EDGE));
      setStyle(
        side === 'above'
          ? { left, bottom: window.innerHeight - a.top + GAP, maxHeight: a.top - GAP - EDGE }
          : { left, top: a.bottom + GAP, maxHeight: window.innerHeight - a.bottom - GAP - EDGE },
      );
    };
    place();
    window.addEventListener('resize', place);
    return () => window.removeEventListener('resize', place);
  }, [anchor, side]);

  useEffect(() => {
    const id = window.setInterval(() => tick((n) => n + 1), 1000);
    return () => window.clearInterval(id);
  }, []);

  useEffect(() => {
    const back = anchor.current;
    ref.current?.focus();
    const onDown = (e: PointerEvent) => {
      const at = e.target as Node;
      if (!ref.current?.contains(at) && !back?.contains(at)) onClose();
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== 'Escape') return;
      e.stopPropagation();
      onClose();
      back?.focus();
    };
    document.addEventListener('pointerdown', onDown);
    document.addEventListener('keydown', onKey, true);
    return () => {
      document.removeEventListener('pointerdown', onDown);
      document.removeEventListener('keydown', onKey, true);
    };
    // The panel closes with its button, so these are read once.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  if (!hub) return null;
  const go = (f: () => void) => () => {
    onClose();
    f();
  };
  const groups = [
    ['you', t('hubNeedsYou')],
    ['now', t('hubNow')],
    ['ended', t('hubEnded')],
  ] as const;

  return createPortal(
    <div ref={ref} role="dialog" aria-label={t('hubTitle')} tabIndex={-1} className="lb-hub-panel neu-panel" style={style}>
      {rows.length === 0 && (
        <p className="lb-hub-quiet">
          {live.state === 'offline' ? t('capOffline') : t('hubQuiet')}
        </p>
      )}
      {groups.map(([id, label]) => {
        const list = rows.filter((r) => r.group === id);
        if (list.length === 0) return null;
        return (
          <section key={id} aria-label={label}>
            <h3>{label}</h3>
            <ul>
              {list.map((r) => {
                const body = (
                  <>
                    <i data-tone={r.tone} aria-hidden="true" />
                    <span className="min-w-0 flex-1">
                      <span className="block truncate">{r.title}</span>
                      {r.detail && <span className="block truncate text-[12px] lb-text-muted">{r.detail}</span>}
                    </span>
                    {r.time && <time>{r.time}</time>}
                  </>
                );
                return (
                  <li key={r.key}>
                    {r.open ? (
                      <button type="button" onClick={go(r.open)}>
                        {body}
                      </button>
                    ) : (
                      <div>{body}</div>
                    )}
                  </li>
                );
              })}
            </ul>
          </section>
        );
      })}
      <footer>
        <button type="button" onClick={go(hub.openLearnings)}>
          {t('hubLearnings')}
        </button>
        <button type="button" onClick={go(hub.openLook)}>
          {t('hubLook')}
        </button>
      </footer>
    </div>,
    document.body,
  );
}

/** One line over the message box about work going on somewhere else. Nothing when there is none. */
export function MascotLine({ here }: { here: string | null }) {
  const t = useT(mascotMsg);
  const rows = useHubRows().filter((r) => r.open && r.where !== here && (r.tone === 'ask' || r.tone === 'busy'));
  const first = rows[0];
  if (!first) return null;
  return (
    <button type="button" onClick={first.open} className="lb-hub-line">
      <i data-tone={first.tone} aria-hidden="true" />
      <span className="truncate">
        {t(first.tone === 'ask' ? 'lineAsk' : 'lineBusy', { title: first.title })}
        {rows.length > 1 && ` ${t('lineMore', { n: rows.length - 1 })}`}
      </span>
      <ChevronRightIcon size={14} className="shrink-0" />
    </button>
  );
}

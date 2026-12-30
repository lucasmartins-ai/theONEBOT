import { memo, useEffect, useId, useMemo, useRef, useState } from 'react';
import {
  AlertTriangle,
  Bot,
  Check,
  CheckCircle2,
  Cpu,
  GitFork,
  GitPullRequest,
  Plus,
  X,
} from 'lucide-react';
import {
  api,
  type ApprovalItem,
  type CronItem,
  type SlotStatus,
  type TaskItem,
  type ThreadSummary,
} from '../api/client';
import type {
  SwarmAttentionItem,
  SwarmListItem,
  SwarmNodePreview,
  SwarmNodeStage,
} from '../api/swarm';
import { useT } from '../i18n';
import { swarmMsg } from '../i18n/messages/swarm';
import { isStaleApprovalError } from '../utils/useApprovalDecision';
import { useActiveWritingTaskIds, useLiveTurnForTask, useTaskPlaces, useTurnSteps, type TaskPlace } from '../live/liveTurns';
import {
  useAllSwarms,
  useGlobalSwarmAttention,
  useSwarmNodeLive,
} from '../live/swarmStore';
import type { Archetype, Mood } from '../mascot/crew';
import { approvalLine, friendlyCronName, friendlyToolLabel } from '../utils/humanize';
import { formatElapsed, verbFor } from './AgentWatch';
import { Fellow } from './Fellow';
import { RingEmblem } from './RingEmblem';

type IsleFilter = 'all' | 'active' | 'needs';

const VALID_ARCHETYPES = new Set<Archetype>(['pip', 'sage', 'grak', 'wren', 'rook', 'nib']);
const RECENT_WINDOW_SECS = 45 * 60;

function safeArchetype(raw?: string | null): Archetype {
  if (raw && VALID_ARCHETYPES.has(raw as Archetype)) return raw as Archetype;
  return 'sage';
}

function stageLabelKey(stage: SwarmNodeStage) {
  switch (stage) {
    case 'queued':
      return 'stageQueued' as const;
    case 'coding':
      return 'stageCoding' as const;
    case 'verifying':
      return 'stageVerifying' as const;
    case 'reviewing':
      return 'stageReviewing' as const;
    case 'awaiting_merge':
      return 'stageAwaitingMerge' as const;
    case 'done':
      return 'stageDone' as const;
    case 'blocked':
      return 'stageBlocked' as const;
    default:
      return 'stageFailed' as const;
  }
}

function moodForStage(stage: SwarmNodeStage): Mood {
  switch (stage) {
    case 'coding':
      return 'working';
    case 'verifying':
    case 'reviewing':
      return 'thinking';
    case 'awaiting_merge':
      return 'waiting';
    case 'done':
      return 'done';
    case 'blocked':
      return 'tired';
    case 'failed':
      return 'error';
    default:
      return 'idle';
  }
}

function attentionLabelKey(kind: SwarmAttentionItem['kind']) {
  switch (kind) {
    case 'awaiting_plan':
      return 'attentionPlan' as const;
    case 'approval':
      return 'attentionApproval' as const;
    case 'blocked':
      return 'attentionBlocked' as const;
    case 'awaiting_merge':
      return 'attentionMerge' as const;
    default:
      return 'attentionFailed' as const;
  }
}

function cleanTaskObjective(obj: string): string {
  const m = /^\[[\w-]+\]\s+[^\n]*?\s+·\s+([^]*)$/.exec(obj);
  const first = (m?.[1] || obj).trim().split('\n')[0] ?? '';
  return first.length > 84 ? `${first.slice(0, 84)}…` : first;
}

function SwarmWorkerLiveRow({
  swarm,
  node,
  nowSec,
  onSelect,
}: {
  swarm: SwarmListItem;
  node: SwarmNodePreview;
  nowSec: number;
  onSelect: () => void;
}) {
  const t = useT(swarmMsg);
  const live = useSwarmNodeLive(node.task_id);
  const lastStep = live.steps.at(-1);
  const activity = lastStep
    ? `${verbFor(lastStep.tool).now}${lastStep.target ? ` ${lastStep.target}` : ''}`
    : live.turn?.text
      ? live.turn.text.trim().split('\n').at(-1)?.slice(-68) || null
      : null;
  const elapsed = formatElapsed(Math.max(0, nowSec - (node.updated_at || swarm.updated_at)));

  return (
    <button
      type="button"
      onClick={onSelect}
      className="neu-card group flex w-full items-start gap-2.5 rounded-[var(--lb-radius-btn)] p-2.5 text-left transition hover:border-[color:var(--lb-accent)]/45"
    >
      <Fellow
        archetype={safeArchetype(node.fellow)}
        mood={moodForStage(node.stage)}
        size={30}
        className="mt-0.5 shrink-0"
      />
      <div className="min-w-0 flex-1">
        <div className="flex items-center justify-between gap-2">
          <span className="truncate text-xs font-semibold lb-text">{node.title}</span>
          <span className="shrink-0 font-mono text-2xs lb-text-accent tabular-nums">{elapsed}</span>
        </div>
        <div className="mt-0.5 flex items-center gap-1.5 font-mono text-2xs lb-text-muted">
          <span className="h-1.5 w-1.5 shrink-0 animate-pulse rounded-full bg-[color:var(--lb-accent)]" />
          <span className="truncate">
            {swarm.project_id} · {t(stageLabelKey(node.stage))} · {node.preferred_source}
          </span>
        </div>
        {activity && (
          <p className="mt-1 truncate font-mono text-2xs lb-text-dim" title={activity}>
            {activity}
          </p>
        )}
      </div>
    </button>
  );
}

interface MappedDirectTask {
  task_id: string;
  title: string;
  detail: string;
  project_id: string | null;
  thread_id: string | null;
  source: string;
  session_id: string | null;
  started_at: number;
  queued: boolean;
}

function mapDirectTask(
  tk: TaskItem,
  places: Record<string, TaskPlace>,
  threads: ThreadSummary[],
  turnSteps: Record<string, { tool: string; target?: string | null }[]>,
  fallbackLabel: string,
): MappedDirectTask {
  const pl = places[tk.task_id];
  const thTitle =
    (pl?.threadId && threads.find((th) => th.thread_id === pl.threadId)?.title) || null;
  const last = turnSteps[tk.task_id]?.at(-1);
  const baseDetail = last
    ? `${verbFor(last.tool).now}${last.target ? ` ${last.target}` : ''}`
    : tk.project_id || fallbackLabel;
  const sourceHint = tk.assigned_slot || pl?.source;
  return {
    task_id: tk.task_id,
    title: thTitle || cleanTaskObjective(tk.objective),
    detail:
      sourceHint && !baseDetail.includes(sourceHint) ? `${sourceHint} · ${baseDetail}` : baseDetail,
    project_id: tk.project_id ?? pl?.projectId ?? null,
    thread_id: pl?.threadId ?? null,
    source: pl?.source ?? tk.assigned_slot ?? 'agent',
    session_id: pl?.sessionId ?? null,
    started_at: tk.created_at,
    queued: tk.status === 'QUEUED',
  };
}

function DirectTaskRow({
  tk,
  nowSec,
  queuedBadgeLabel,
  onOpenThread,
  onOpenSession,
  onOpenProject,
}: {
  tk: MappedDirectTask;
  nowSec: number;
  queuedBadgeLabel: string;
  onOpenThread: (threadId: string) => void;
  onOpenSession: (projectId: string, source: string, sessionId: string) => void;
  onOpenProject: (projectId: string) => void;
}) {
  return (
    <button
      type="button"
      onClick={() => {
        if (tk.thread_id) onOpenThread(tk.thread_id);
        else if (tk.project_id && tk.session_id)
          onOpenSession(tk.project_id, tk.source, tk.session_id);
        else if (tk.project_id) onOpenProject(tk.project_id);
      }}
      className="neu-card flex w-full items-start gap-2.5 rounded-[var(--lb-radius-btn)] p-2.5 text-left transition hover:border-[color:var(--lb-accent)]/45"
    >
      <RingEmblem className="mt-0.5 h-6 w-6 shrink-0" state={tk.queued ? 'idle' : 'thinking'} />
      <div className="min-w-0 flex-1">
        <div className="flex items-center justify-between gap-2">
          <span className="truncate text-xs font-semibold lb-text">{tk.title}</span>
          <span className="flex shrink-0 items-center gap-1.5">
            {tk.queued && (
              <span className="rounded bg-amber-500/15 px-1.5 py-0.5 font-mono text-[10px] font-semibold text-amber-300">
                {queuedBadgeLabel}
              </span>
            )}
            <span className="font-mono text-2xs lb-text-accent tabular-nums">
              {formatElapsed(Math.max(0, nowSec - tk.started_at))}
            </span>
          </span>
        </div>
        <p className="mt-0.5 truncate font-mono text-2xs lb-text-muted">{tk.detail}</p>
      </div>
    </button>
  );
}

const LiveOnlyDirectTaskRow = memo(function LiveOnlyDirectTaskRow({
  taskId,
  place,
  threads,
  nowSec,
  directChatLabel,
  onOpenThread,
  onOpenSession,
  onOpenProject,
}: {
  taskId: string;
  place?: TaskPlace;
  threads: ThreadSummary[];
  nowSec: number;
  directChatLabel: string;
  onOpenThread: (threadId: string) => void;
  onOpenSession: (projectId: string, source: string, sessionId: string) => void;
  onOpenProject: (projectId: string) => void;
}) {
  const lt = useLiveTurnForTask(taskId);
  const title =
    (lt?.threadId && threads.find((th) => th.thread_id === lt.threadId)?.title) ||
    lt?.source ||
    directChatLabel;
  const detail = lt?.text.trim().split('\n').at(-1)?.slice(-64) || lt?.source || directChatLabel;
  const threadId = lt?.threadId ?? place?.threadId ?? null;
  const projectId = place?.projectId ?? null;
  const source = place?.source ?? lt?.source ?? 'agent';
  const sessionId = place?.sessionId ?? null;
  const startedAt = Math.floor((lt?.textAt ?? Date.now()) / 1000);

  return (
    <button
      type="button"
      onClick={() => {
        if (threadId) onOpenThread(threadId);
        else if (projectId && sessionId) onOpenSession(projectId, source, sessionId);
        else if (projectId) onOpenProject(projectId);
      }}
      className="neu-card flex w-full items-start gap-2.5 rounded-[var(--lb-radius-btn)] p-2.5 text-left transition hover:border-[color:var(--lb-accent)]/45"
    >
      <RingEmblem className="mt-0.5 h-6 w-6 shrink-0" state="thinking" />
      <div className="min-w-0 flex-1">
        <div className="flex items-center justify-between gap-2">
          <span className="truncate text-xs font-semibold lb-text">{title}</span>
          <span className="shrink-0 font-mono text-2xs lb-text-accent tabular-nums">
            {formatElapsed(Math.max(0, nowSec - startedAt))}
          </span>
        </div>
        <p className="mt-0.5 truncate font-mono text-2xs lb-text-muted">{detail}</p>
      </div>
    </button>
  );
});

interface OperationsIsleProps {
  open: boolean;
  approvals: ApprovalItem[];
  tasks: TaskItem[];
  crons: CronItem[];
  slots: SlotStatus[];
  threads: ThreadSummary[];
  onClose: () => void;
  onRefresh: () => void;
  onOpenSwarm: (
    swarmId: string,
    projectId: string,
    nodeKey?: string | null,
    inspectorTab?: 'live' | 'diff' | 'pty',
  ) => void;
  onQuickNewSwarm: () => void;
  onOpenThread: (threadId: string) => void;
  onOpenSession: (projectId: string, source: string, sessionId: string) => void;
  onOpenProject: (projectId: string) => void;
  onOpenPool: () => void;
}

export function OperationsIsle({
  open,
  approvals,
  tasks,
  crons,
  slots,
  threads,
  onClose,
  onRefresh,
  onOpenSwarm,
  onQuickNewSwarm,
  onOpenThread,
  onOpenSession,
  onOpenProject,
  onOpenPool,
}: OperationsIsleProps) {
  const t = useT(swarmMsg);
  const baseId = useId();
  const panelRef = useRef<HTMLElement | null>(null);
  const closeBtnRef = useRef<HTMLButtonElement | null>(null);

  const swarms = useAllSwarms();
  const swarmAttention = useGlobalSwarmAttention();
  const writingTaskIds = useActiveWritingTaskIds();
  const turnSteps = useTurnSteps();
  const places = useTaskPlaces();

  const [filter, setFilter] = useState<IsleFilter>('all');
  const [busyApprovalId, setBusyApprovalId] = useState<string | null>(null);
  const [approvalError, setApprovalError] = useState<string | null>(null);
  const [isXl, setIsXl] = useState(() =>
    typeof window !== 'undefined' ? window.matchMedia('(min-width: 1280px)').matches : true,
  );
  const [nowSec, setNowSec] = useState(() => Math.floor(Date.now() / 1000));

  useEffect(() => {
    if (typeof window === 'undefined') return;
    const mq = window.matchMedia('(min-width: 1280px)');
    const update = () => setIsXl(mq.matches);
    update();
    mq.addEventListener('change', update);
    return () => mq.removeEventListener('change', update);
  }, []);

  // Active + queued swarm worker nodes + task index (to avoid duplicating swarm tasks in direct tasks list).
  const { activeSwarmWorkers, queuedSwarmWorkers, swarmTaskIds } = useMemo(() => {
    const workers: { swarm: SwarmListItem; node: SwarmNodePreview }[] = [];
    const queuedWorkers: { swarm: SwarmListItem; node: SwarmNodePreview }[] = [];
    const taskIds = new Set<string>();
    for (const s of swarms) {
      if (s.status !== 'PLANNING') {
        taskIds.add(s.root_task_id);
      }
      for (const n of s.nodes ?? []) {
        taskIds.add(n.task_id);
        if (s.status === 'RUNNING') {
          if (n.stage === 'coding' || n.stage === 'verifying' || n.stage === 'reviewing') {
            workers.push({ swarm: s, node: n });
          } else if (n.stage === 'queued') {
            queuedWorkers.push({ swarm: s, node: n });
          }
        }
      }
    }
    return { activeSwarmWorkers: workers, queuedSwarmWorkers: queuedWorkers, swarmTaskIds: taskIds };
  }, [swarms]);

  const { activeDirectTasks, queuedDirectTasks, liveOnlyIds } = useMemo(() => {
    const directCandidates = tasks.filter(
      (tk) =>
        (tk.status === 'RUNNING' || tk.status === 'QUEUED') &&
        tk.role !== 'script' &&
        !tk.parent_task_id &&
        !swarmTaskIds.has(tk.task_id),
    );
    const knownIds = new Set(directCandidates.map((r) => r.task_id));
    const liveIds = writingTaskIds.filter((id) => !knownIds.has(id) && !swarmTaskIds.has(id));

    const running = directCandidates
      .filter((tk) => tk.status === 'RUNNING')
      .map((tk) => mapDirectTask(tk, places, threads, turnSteps, t('opsDirectChat')));
    const queued = directCandidates
      .filter((tk) => tk.status === 'QUEUED')
      .sort((a, b) => a.created_at - b.created_at)
      .map((tk) => mapDirectTask(tk, places, threads, turnSteps, t('opsDirectChat')));

    return { activeDirectTasks: running, queuedDirectTasks: queued, liveOnlyIds: liveIds };
  }, [tasks, swarmTaskIds, writingTaskIds, threads, places, turnSteps, t]);

  const swarmMergeTaskIds = useMemo(() => {
    const ids = new Set<string>();
    for (const item of swarmAttention) {
      if (item.kind === 'awaiting_merge' && item.task_id) {
        ids.add(item.task_id);
      }
    }
    return ids;
  }, [swarmAttention]);

  // Deduplicate raw `git.merge_main` approvals already surfaced by a Swarm merge attention item
  // so the user opens the Diff & conflict inspector instead of seeing duplicate cards.
  const visibleApprovals = useMemo(
    () =>
      approvals.filter(
        (apr) => !(apr.tool_name === 'git.merge_main' && swarmMergeTaskIds.has(apr.task_id)),
      ),
    [approvals, swarmMergeTaskIds],
  );

  const activeCount = activeSwarmWorkers.length + activeDirectTasks.length + liveOnlyIds.length;
  const queuedCount = queuedSwarmWorkers.length + queuedDirectTasks.length;
  const totalInFlight = activeCount + queuedCount;
  const needsCount = visibleApprovals.length + swarmAttention.length;

  // Modal accessibility on < 1280px drawer mode: focus entrance, Escape & trigger restoration.
  useEffect(() => {
    if (!open || isXl) return;
    const prev = document.activeElement as HTMLElement | null;
    closeBtnRef.current?.focus();
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.stopPropagation();
        onClose();
      }
    };
    window.addEventListener('keydown', onKey);
    return () => {
      window.removeEventListener('keydown', onKey);
      prev?.focus();
    };
  }, [open, isXl, onClose]);

  const recentOps = useMemo(() => {
    const cutoff = nowSec - RECENT_WINDOW_SECS;
    const out: {
      id: string;
      title: string;
      meta: string;
      ok: boolean;
      ts: number;
      onOpen?: () => void;
    }[] = [];

    for (const sw of swarms) {
      if ((sw.status === 'DONE' || sw.status === 'FAILED') && sw.updated_at >= cutoff) {
        out.push({
          id: `sw_${sw.swarm_id}`,
          title: sw.title,
          meta: `${sw.project_id} · Swarm`,
          ok: sw.status === 'DONE',
          ts: sw.updated_at,
          onOpen: () => onOpenSwarm(sw.swarm_id, sw.project_id, null, 'live'),
        });
      }
    }

    for (const tk of tasks) {
      if (
        (tk.status === 'DONE' || tk.status === 'FAILED') &&
        tk.role !== 'script' &&
        !tk.parent_task_id &&
        !swarmTaskIds.has(tk.task_id) &&
        tk.updated_at >= cutoff
      ) {
        const pl = places[tk.task_id];
        out.push({
          id: `tk_${tk.task_id}`,
          title: cleanTaskObjective(tk.objective),
          meta: tk.project_id || pl?.source || t('opsDirectChat'),
          ok: tk.status === 'DONE',
          ts: tk.updated_at,
          onOpen: pl?.threadId
            ? () => onOpenThread(pl.threadId as string)
            : tk.project_id && pl?.source && pl?.sessionId
              ? () => onOpenSession(tk.project_id as string, pl.source as string, pl.sessionId as string)
              : tk.project_id
                ? () => onOpenProject(tk.project_id as string)
                : undefined,
        });
      }
    }

    for (const cr of crons) {
      if (
        (cr.last_status === 'FAILED' || cr.last_status === 'INTERRUPTED') &&
        (cr.last_run_at ?? 0) >= cutoff
      ) {
        out.push({
          id: `cr_${cr.cron_id}`,
          title: friendlyCronName(cr.name),
          meta: cr.project_id || t('opsCronFailed'),
          ok: false,
          ts: cr.last_run_at ?? cutoff,
          onOpen: cr.project_id ? () => onOpenProject(cr.project_id as string) : onOpenPool,
        });
      }
    }

    return out.sort((a, b) => b.ts - a.ts).slice(0, 6);
  }, [
    nowSec,
    swarms,
    tasks,
    crons,
    swarmTaskIds,
    places,
    onOpenSwarm,
    onOpenThread,
    onOpenSession,
    onOpenProject,
    onOpenPool,
    t,
  ]);

  const hasRecent = recentOps.length > 0;
  useEffect(() => {
    if (!open) return;
    setNowSec(Math.floor(Date.now() / 1000));
    if (totalInFlight === 0 && !hasRecent) return;
    const ms = totalInFlight > 0 ? 1_000 : 30_000;
    const timer = window.setInterval(() => {
      setNowSec(Math.floor(Date.now() / 1000));
    }, ms);
    return () => window.clearInterval(timer);
  }, [open, totalInFlight, hasRecent]);

  if (!open) return null;

  const healthySlots = slots.filter((s) => s.circuit_state === 'CLOSED').length;

  const handleApproval = async (approvalId: string, decision: 'APPROVED' | 'REJECTED') => {
    if (busyApprovalId) return;
    setBusyApprovalId(approvalId);
    setApprovalError(null);
    try {
      await api.decideApproval(approvalId, decision, false);
      onRefresh();
    } catch (err) {
      if (isStaleApprovalError(err)) {
        setApprovalError(null);
      } else {
        setApprovalError(err instanceof Error ? err.message : String(err));
      }
      onRefresh();
    } finally {
      setBusyApprovalId(null);
    }
  };

  const handleTabKeyDown = (e: React.KeyboardEvent<HTMLDivElement>) => {
    const order: IsleFilter[] = ['all', 'active', 'needs'];
    const idx = order.indexOf(filter);
    if (idx < 0) return;
    let next = -1;
    if (e.key === 'ArrowRight') next = (idx + 1) % order.length;
    else if (e.key === 'ArrowLeft') next = (idx - 1 + order.length) % order.length;
    if (next >= 0) {
      e.preventDefault();
      setFilter(order[next]);
    }
  };

  const showNeeds = filter === 'all' || filter === 'needs';
  const showActive = filter === 'all' || filter === 'active';
  const showRecent = filter === 'all';

  const body = (
    <div
      className="lb-sidebar-surface flex h-full w-full flex-col overflow-hidden"
      style={{
        paddingTop: isXl ? '0.6rem' : 'max(0.75rem, env(safe-area-inset-top))',
        paddingBottom: isXl ? '0.5rem' : 'max(0.75rem, env(safe-area-inset-bottom))',
      }}
    >
      <div className="shrink-0 border-b border-[var(--lb-border)] px-3.5 pb-2">
        <div className="flex items-center justify-between gap-2">
          <div className="min-w-0">
            <div className="flex items-center gap-2">
              <span
                aria-hidden="true"
                className={`h-2 w-2 shrink-0 rounded-full ${
                  needsCount > 0
                    ? 'bg-amber-400 shadow-[0_0_8px_#f59e0b]'
                    : activeCount > 0
                      ? 'animate-pulse bg-[color:var(--lb-accent)] shadow-[0_0_8px_var(--lb-accent)]'
                      : 'bg-emerald-400'
                }`}
              />
              <h2 className="truncate text-sm font-semibold lb-text">{t('opsTitle')}</h2>
            </div>
            <p className="mt-0.5 truncate font-mono text-2xs lb-text-dim" aria-live="polite">
              {activeCount > 0
                ? `${t('opsActiveCount', { n: activeCount })}${queuedCount > 0 ? ` · ${t('opsQueuedCount', { n: queuedCount })}` : ''}`
                : queuedCount > 0
                  ? t('opsQueuedCount', { n: queuedCount })
                  : t('opsIdle')}{' '}
              · {t('opsSubtitle')}
            </p>
          </div>
          <button
            ref={closeBtnRef}
            type="button"
            onClick={onClose}
            aria-label={t('opsClose')}
            title={t('opsClose')}
            className="neu-btn flex h-8 w-8 shrink-0 items-center justify-center rounded-[var(--lb-radius-btn)] lb-text-muted pointer-coarse:h-11 pointer-coarse:w-11"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <div
          role="tablist"
          aria-label={t('opsTitle')}
          onKeyDown={handleTabKeyDown}
          className="lb-tab-rail mt-2 flex items-center gap-4 overflow-x-auto"
        >
          {(
            [
              ['all', t('opsTabAll')],
              ['active', t('opsTabActive', { n: totalInFlight })],
              ['needs', t('opsTabNeedsYou', { n: needsCount })],
            ] as const
          ).map(([key, label]) => (
            <button
              key={key}
              id={`${baseId}-ops-${key}`}
              type="button"
              role="tab"
              aria-selected={filter === key}
              onClick={() => setFilter(key)}
              className="lb-tab-underline shrink-0 whitespace-nowrap text-xs"
            >
              {label}
            </button>
          ))}
        </div>
      </div>

      <div className="lb-ops-scroll flex-1 space-y-4 px-3 py-3">
        {needsCount === 0 && totalInFlight === 0 && recentOps.length === 0 && (
          <div className="neu-well rounded-[var(--lb-radius-card)] p-4 text-center">
            <Bot className="mx-auto h-6 w-6 lb-text-accent opacity-75" />
            <p className="mt-2 text-xs leading-relaxed lb-text-muted">{t('opsEmpty')}</p>
          </div>
        )}

        {showNeeds && needsCount > 0 && (
          <section className="space-y-2">
            <h3 className="px-0.5 font-mono text-2xs font-semibold uppercase tracking-[0.12em] lb-text-accent">
              {t('opsSectionNeedsYou')} ({needsCount})
            </h3>

            {approvalError && (
              <p className="lb-badge-err rounded-[var(--lb-radius-btn)] border px-2.5 py-1.5 font-mono text-2xs">
                {approvalError}
              </p>
            )}

            {visibleApprovals.map((apr) => {
              const busy = busyApprovalId === apr.approval_id;
              const pl = places[apr.task_id];
              const tk = tasks.find((x) => x.task_id === apr.task_id);
              const openTarget = apr.thread_id
                ? () => onOpenThread(apr.thread_id as string)
                : pl?.threadId
                  ? () => onOpenThread(pl.threadId as string)
                  : tk?.project_id && pl?.source && pl?.sessionId
                    ? () =>
                        onOpenSession(
                          tk.project_id as string,
                          pl.source as string,
                          pl.sessionId as string,
                        )
                    : tk?.project_id
                      ? () => onOpenProject(tk.project_id as string)
                      : null;
              const aprBody = (
                <>
                  <div className="flex items-center gap-1.5 font-mono text-2xs text-amber-300">
                    <AlertTriangle className="h-3 w-3 shrink-0" />
                    <span className="truncate">{friendlyToolLabel(apr.tool_name)}</span>
                  </div>
                  <p className="mt-1 line-clamp-2 text-xs lb-text">
                    {approvalLine(apr.action_summary)}
                  </p>
                </>
              );
              return (
                <div
                  key={apr.approval_id}
                  className="neu-card space-y-2 rounded-[var(--lb-radius-btn)] border-[color:var(--lb-accent)]/35 p-2.5"
                >
                  {openTarget ? (
                    <button
                      type="button"
                      onClick={openTarget}
                      className="block w-full text-left"
                    >
                      {aprBody}
                    </button>
                  ) : (
                    <div className="block w-full text-left">{aprBody}</div>
                  )}
                  <div className="flex items-center gap-1.5">
                    <button
                      type="button"
                      disabled={busy}
                      onClick={() => void handleApproval(apr.approval_id, 'APPROVED')}
                      className="neu-btn-gold inline-flex flex-1 items-center justify-center gap-1 rounded-[var(--lb-radius-btn)] px-2 py-1 text-2xs font-semibold disabled:opacity-50"
                    >
                      <Check className="h-3 w-3" />
                      <span>{t('opsApprove')}</span>
                    </button>
                    <button
                      type="button"
                      disabled={busy}
                      onClick={() => void handleApproval(apr.approval_id, 'REJECTED')}
                      className="neu-btn inline-flex items-center justify-center rounded-[var(--lb-radius-btn)] px-2.5 py-1 text-2xs text-rose-300 disabled:opacity-50"
                    >
                      {t('opsReject')}
                    </button>
                  </div>
                </div>
              );
            })}

            {swarmAttention.map((item, idx) => {
              const parentSwarm = swarms.find((s) => s.swarm_id === item.swarm_id);
              const projectId = parentSwarm?.project_id ?? '';
              return (
                <button
                  key={`${item.swarm_id}-${item.node_key ?? 'root'}-${item.kind}-${idx}`}
                  type="button"
                  onClick={() =>
                    onOpenSwarm(
                      item.swarm_id,
                      projectId,
                      item.node_key,
                      item.kind === 'awaiting_merge' ? 'diff' : 'live',
                    )
                  }
                  className="neu-card flex w-full items-start gap-2 rounded-[var(--lb-radius-btn)] p-2.5 text-left transition hover:border-[color:var(--lb-accent)]/50"
                >
                  {item.kind === 'awaiting_merge' ? (
                    <GitPullRequest className="mt-0.5 h-3.5 w-3.5 shrink-0 text-emerald-400" />
                  ) : (
                    <GitFork className="mt-0.5 h-3.5 w-3.5 shrink-0 lb-text-accent" />
                  )}
                  <div className="min-w-0 flex-1">
                    <div className="flex items-center justify-between gap-1.5 font-mono text-2xs">
                      <span className="truncate font-semibold lb-text-accent">
                        {t(attentionLabelKey(item.kind))}
                      </span>
                      <span className="inline-flex shrink-0 items-center gap-1.5">
                        {projectId && <span className="lb-text-dim">{projectId}</span>}
                        <span className="font-semibold lb-text-accent">{t('attentionFocus')} →</span>
                      </span>
                    </div>
                    <p className="mt-0.5 truncate text-xs font-medium lb-text">{item.title}</p>
                    <p className="mt-0.5 truncate text-2xs lb-text-muted">{item.detail}</p>
                  </div>
                </button>
              );
            })}
          </section>
        )}

        {showActive && (
          <>
            <section className="space-y-2">
              <h3 className="px-0.5 font-mono text-2xs font-semibold uppercase tracking-[0.12em] lb-text-dim">
                {t('opsSectionWorking')} ({activeCount})
              </h3>

              {activeCount === 0 ? (
                queuedCount === 0 ? (
                  <p className="px-1 font-mono text-2xs lb-text-dim">{t('opsIdle')}</p>
                ) : null
              ) : (
                <div className="space-y-1.5">
                  {activeSwarmWorkers.map(({ swarm, node }) => (
                    <SwarmWorkerLiveRow
                      key={`${swarm.swarm_id}:${node.node_key}`}
                      swarm={swarm}
                      node={node}
                      nowSec={nowSec}
                      onSelect={() => onOpenSwarm(swarm.swarm_id, swarm.project_id, node.node_key, 'live')}
                    />
                  ))}

                  {activeDirectTasks.map((tk) => (
                    <DirectTaskRow
                      key={tk.task_id}
                      tk={tk}
                      nowSec={nowSec}
                      queuedBadgeLabel={t('opsQueuedBadge')}
                      onOpenThread={onOpenThread}
                      onOpenSession={onOpenSession}
                      onOpenProject={onOpenProject}
                    />
                  ))}

                  {liveOnlyIds.map((taskId) => (
                    <LiveOnlyDirectTaskRow
                      key={taskId}
                      taskId={taskId}
                      place={places[taskId]}
                      threads={threads}
                      nowSec={nowSec}
                      directChatLabel={t('opsDirectChat')}
                      onOpenThread={onOpenThread}
                      onOpenSession={onOpenSession}
                      onOpenProject={onOpenProject}
                    />
                  ))}
                </div>
              )}
            </section>

            {queuedCount > 0 && (
              <section className="space-y-2">
                <h3 className="px-0.5 font-mono text-2xs font-semibold uppercase tracking-[0.12em] lb-text-dim">
                  {t('opsSectionQueued')} ({queuedCount})
                </h3>
                <div className="space-y-1.5">
                  {queuedDirectTasks.map((tk) => (
                    <DirectTaskRow
                      key={tk.task_id}
                      tk={tk}
                      nowSec={nowSec}
                      queuedBadgeLabel={t('opsQueuedBadge')}
                      onOpenThread={onOpenThread}
                      onOpenSession={onOpenSession}
                      onOpenProject={onOpenProject}
                    />
                  ))}
                  {queuedSwarmWorkers.map(({ swarm, node }) => (
                    <SwarmWorkerLiveRow
                      key={`q:${swarm.swarm_id}:${node.node_key}`}
                      swarm={swarm}
                      node={node}
                      nowSec={nowSec}
                      onSelect={() => onOpenSwarm(swarm.swarm_id, swarm.project_id, node.node_key, 'live')}
                    />
                  ))}
                </div>
              </section>
            )}
          </>
        )}

        {showRecent && recentOps.length > 0 && (
          <section className="space-y-1.5">
            <h3 className="px-0.5 font-mono text-2xs font-semibold uppercase tracking-[0.12em] lb-text-dim">
              {t('opsSectionRecent')}
            </h3>
            <div className="space-y-1">
              {recentOps.map((item) => (
                <button
                  key={item.id}
                  type="button"
                  disabled={!item.onOpen}
                  onClick={() => item.onOpen?.()}
                  className="neu-well flex w-full items-center gap-2 rounded-[var(--lb-radius-btn)] px-2.5 py-2 text-left transition hover:border-[var(--lb-border-strong)] disabled:opacity-75"
                >
                  <CheckCircle2
                    className={`h-3.5 w-3.5 shrink-0 ${item.ok ? 'text-emerald-400' : 'text-rose-400'}`}
                  />
                  <div className="min-w-0 flex-1">
                    <p className="truncate text-xs lb-text">{item.title}</p>
                    <p className="truncate font-mono text-2xs lb-text-dim">{item.meta}</p>
                  </div>
                  <span className="shrink-0 font-mono text-2xs lb-text-dim tabular-nums">
                    {formatElapsed(Math.max(0, nowSec - item.ts))}
                  </span>
                </button>
              ))}
            </div>
          </section>
        )}
      </div>

      <div className="flex shrink-0 items-center justify-between gap-2 border-t border-[var(--lb-border)] px-3 pt-2 text-2xs">
        <button
          type="button"
          onClick={onOpenPool}
          className="inline-flex items-center gap-1.5 rounded-[var(--lb-radius-btn)] px-2 py-1 font-mono lb-text-muted transition hover:bg-[var(--lb-surface-hi)] hover:lb-text"
        >
          <Cpu className="h-3.5 w-3.5 lb-text-accent" />
          <span>{t('opsSlots', { healthy: healthySlots, total: slots.length })}</span>
        </button>
        <button
          type="button"
          onClick={onQuickNewSwarm}
          className="neu-btn-gold inline-flex items-center gap-1 rounded-[var(--lb-radius-btn)] px-2.5 py-1 font-mono font-semibold"
        >
          <Plus className="h-3 w-3" />
          <span>Swarm</span>
        </button>
      </div>
    </div>
  );

  if (isXl) {
    return (
      <aside
        id="ops-isle"
        ref={panelRef}
        aria-label={t('opsTitle')}
        className="hidden h-full w-[316px] shrink-0 border-l border-[var(--lb-border)] xl:block"
      >
        {body}
      </aside>
    );
  }

  return (
    <div
      id="ops-isle"
      className="fixed inset-0 z-40 flex justify-end xl:hidden"
      role="dialog"
      aria-modal="true"
      aria-label={t('opsTitle')}
    >
      <button
        type="button"
        tabIndex={-1}
        aria-label={t('opsClose')}
        onClick={onClose}
        className="fixed inset-0 bg-black/70 backdrop-blur-[2px]"
      />
      <aside
        ref={panelRef}
        className="relative z-10 h-full w-[88vw] max-w-[340px] border-l border-[var(--lb-border)] bg-[var(--lb-surface)] shadow-2xl"
      >
        {body}
      </aside>
    </div>
  );
}

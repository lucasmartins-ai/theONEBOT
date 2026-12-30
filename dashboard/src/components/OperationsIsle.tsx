import { memo, useEffect, useId, useMemo, useRef, useState, type ReactNode } from 'react';
import { CloseIcon, PlusIcon } from './icons/OnebotIcons';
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
import { oneLine } from '../views/projects/projectHelpers';
import { formatElapsed, verbFor } from './AgentWatch';
import { Fellow } from './Fellow';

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

/** One line of work: who, what, and how long. Every section of the panel uses it. */
function OpsRow({
  face,
  title,
  detail,
  meta,
  onOpen,
}: {
  face: ReactNode;
  title: string;
  detail?: string | null;
  meta?: string | null;
  onOpen?: () => void;
}) {
  return (
    <button type="button" disabled={!onOpen} onClick={onOpen} className="lb-row !items-start px-3 py-2">
      <span className="flex h-5 w-5 shrink-0 items-center justify-center">{face}</span>
      <span className="min-w-0 flex-1">
        <span className="flex items-baseline justify-between gap-3">
          <span className="truncate text-xs lb-text">{title}</span>
          {meta && <span className="shrink-0 text-2xs lb-text-dim tabular-nums">{meta}</span>}
        </span>
        {detail && (
          <span className="mt-0.5 block truncate text-2xs lb-text-muted" title={detail}>
            {detail}
          </span>
        )}
      </span>
    </button>
  );
}

const Dot = ({ tone }: { tone?: 'busy' | 'ok' | 'ask' | 'bad' }) => (
  <span aria-hidden="true" className="lb-dot" data-tone={tone} />
);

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

  return (
    <OpsRow
      face={<Fellow archetype={safeArchetype(node.fellow)} mood={moodForStage(node.stage)} size={24} />}
      title={node.title}
      detail={activity ?? `${swarm.project_id}, ${t(stageLabelKey(node.stage)).toLocaleLowerCase()}`}
      meta={formatElapsed(Math.max(0, nowSec - (node.updated_at || swarm.updated_at)))}
      onOpen={onSelect}
    />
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
      sourceHint && !baseDetail.includes(sourceHint) ? `${sourceHint}, ${baseDetail}` : baseDetail,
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
  const elapsed = formatElapsed(Math.max(0, nowSec - tk.started_at));
  return (
    <OpsRow
      face={<Dot tone={tk.queued ? undefined : 'busy'} />}
      title={tk.title}
      detail={tk.detail}
      meta={tk.queued ? queuedBadgeLabel : elapsed}
      onOpen={() => {
        if (tk.thread_id) onOpenThread(tk.thread_id);
        else if (tk.project_id && tk.session_id) onOpenSession(tk.project_id, tk.source, tk.session_id);
        else if (tk.project_id) onOpenProject(tk.project_id);
      }}
    />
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
    <OpsRow
      face={<Dot tone="busy" />}
      title={title}
      detail={detail}
      meta={formatElapsed(Math.max(0, nowSec - startedAt))}
      onOpen={() => {
        if (threadId) onOpenThread(threadId);
        else if (projectId && sessionId) onOpenSession(projectId, source, sessionId);
        else if (projectId) onOpenProject(projectId);
      }}
    />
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
          meta: sw.project_id,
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
      document.getElementById(`${baseId}-ops-${order[next]}`)?.focus();
    }
  };

  const showNeeds = filter === 'all' || filter === 'needs';
  const showActive = filter === 'all' || filter === 'active';
  const showRecent = filter === 'all';

  const sectionTitle = (label: string, n?: number) => (
    <h3 className="flex items-baseline gap-2 px-3 pb-1 text-2xs font-medium lb-text-dim">
      {label}
      {n !== undefined && <span className="tabular-nums">{n}</span>}
    </h3>
  );

  const body = (
    <div
      className="flex h-full w-full flex-col overflow-hidden"
      style={{
        paddingTop: isXl ? undefined : 'env(safe-area-inset-top)',
        paddingBottom: isXl ? undefined : 'env(safe-area-inset-bottom)',
      }}
    >
      <div className="shrink-0 border-b border-[var(--lb-border)] px-5">
        <div className="flex min-h-[48px] items-center justify-between gap-2">
          <h2 className="truncate text-sm font-medium lb-text">{t('opsTitle')}</h2>
          <button
            ref={closeBtnRef}
            type="button"
            onClick={onClose}
            aria-label={t('opsClose')}
            title={t('opsClose')}
            className="lb-icon-btn -mr-2"
          >
            <CloseIcon size={18} />
          </button>
        </div>

        <div
          role="tablist"
          aria-label={t('opsTitle')}
          onKeyDown={handleTabKeyDown}
          className="lb-tab-rail flex items-center gap-5 overflow-x-auto"
        >
          {(
            [
              ['all', t('opsTabAll'), 0],
              ['active', t('opsTabActive'), totalInFlight],
              ['needs', t('opsTabNeedsYou'), needsCount],
            ] as const
          ).map(([key, label, n]) => (
            <button
              key={key}
              id={`${baseId}-ops-${key}`}
              type="button"
              role="tab"
              aria-selected={filter === key}
              onClick={() => setFilter(key)}
              className="lb-tab-underline shrink-0 whitespace-nowrap"
            >
              {label}
              {n > 0 && <span className="text-2xs lb-text-dim tabular-nums">{n}</span>}
            </button>
          ))}
        </div>
      </div>

      <div className="lb-ops-scroll flex-1 space-y-6 px-2 py-4">
        {!(showNeeds && needsCount > 0) && !(showActive && totalInFlight > 0) && (
          <p className="px-3 text-sm leading-relaxed lb-text-muted">
            {t(
              needsCount > 0 ? 'opsEmptyActive' : totalInFlight > 0 ? 'opsEmptyNeeds' : 'opsEmpty',
            )}
          </p>
        )}

        {showNeeds && needsCount > 0 && (
          <section>
            {sectionTitle(t('opsSectionNeedsYou'), needsCount)}

            {approvalError && (
              <p role="alert" className="px-3 pb-2 text-xs text-[var(--lb-danger)]">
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
                        onOpenSession(tk.project_id as string, pl.source as string, pl.sessionId as string)
                    : tk?.project_id
                      ? () => onOpenProject(tk.project_id as string)
                      : undefined;
              return (
                <div key={apr.approval_id} className="pb-2">
                  <OpsRow
                    face={<Dot tone="ask" />}
                    title={friendlyToolLabel(apr.tool_name)}
                    detail={approvalLine(apr.action_summary)}
                    onOpen={openTarget}
                  />
                  <div className="flex items-center gap-1 pl-[2.75rem]">
                    <button
                      type="button"
                      disabled={busy}
                      onClick={() => void handleApproval(apr.approval_id, 'APPROVED')}
                      className="lb-quiet-btn -ml-2.5 !text-[var(--lb-accent-text)]"
                    >
                      {t('opsApprove')}
                    </button>
                    <button
                      type="button"
                      disabled={busy}
                      onClick={() => void handleApproval(apr.approval_id, 'REJECTED')}
                      className="lb-quiet-btn"
                    >
                      {t('opsReject')}
                    </button>
                  </div>
                </div>
              );
            })}

            {swarmAttention.map((item, idx) => {
              const projectId = swarms.find((s) => s.swarm_id === item.swarm_id)?.project_id ?? '';
              return (
                <OpsRow
                  key={`${item.swarm_id}-${item.node_key ?? 'root'}-${item.kind}-${idx}`}
                  face={<Dot tone={item.kind === 'failed' ? 'bad' : 'ask'} />}
                  title={item.title}
                  detail={
                    item.kind === 'awaiting_plan' || !item.detail
                      ? t(attentionLabelKey(item.kind))
                      : `${t(attentionLabelKey(item.kind))}: ${oneLine(item.detail)}`
                  }
                  meta={projectId}
                  onOpen={() =>
                    onOpenSwarm(
                      item.swarm_id,
                      projectId,
                      item.node_key,
                      item.kind === 'awaiting_merge' ? 'diff' : 'live',
                    )
                  }
                />
              );
            })}
          </section>
        )}

        {showActive && activeCount > 0 && (
          <section>
            {sectionTitle(t('opsSectionWorking'), activeCount)}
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
          </section>
        )}

        {showActive && queuedCount > 0 && (
          <section>
            {sectionTitle(t('opsSectionQueued'), queuedCount)}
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
          </section>
        )}

        {showRecent && recentOps.length > 0 && (
          <section>
            {sectionTitle(t('opsSectionRecent'))}
            {recentOps.map((item) => (
              <OpsRow
                key={item.id}
                face={<Dot tone={item.ok ? 'ok' : 'bad'} />}
                title={item.title}
                detail={item.meta}
                meta={formatElapsed(Math.max(0, nowSec - item.ts))}
                onOpen={item.onOpen}
              />
            ))}
          </section>
        )}
      </div>

      <div className="flex shrink-0 items-center justify-between gap-2 border-t border-[var(--lb-border)] px-2.5 py-2">
        <button type="button" onClick={onOpenPool} className="lb-quiet-btn">
          {t('opsSlots', { healthy: healthySlots, total: slots.length })}
        </button>
        <button type="button" onClick={onQuickNewSwarm} className="lb-quiet-btn lb-text">
          <PlusIcon size={16} />
          {t('opsNewSwarm')}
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
        className="hidden h-full w-[300px] shrink-0 border-l border-[var(--lb-border)] bg-[var(--lb-sidebar)] xl:block"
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
        className="fixed inset-0 bg-black/55"
      />
      <aside
        ref={panelRef}
        className="relative z-10 h-full w-[88vw] max-w-[340px] border-l border-[var(--lb-border)] bg-[var(--lb-sidebar)]"
      >
        {body}
      </aside>
    </div>
  );
}

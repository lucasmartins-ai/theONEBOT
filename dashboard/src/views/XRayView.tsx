import { useEffect, useState } from 'react';
import {
  ArrowLeft,
  CheckCircle2,
  GitBranch,
  HardDrive,
  Rocket,
  ShieldAlert,
  XCircle,
} from 'lucide-react';
import {
  api,
  type ApprovalItem,
  type ExternalSession,
  type LedgerEvent,
  type ProjectInfo,
  type SlotStatus,
  type TaskItem,
} from '../api/client';
import { useT } from '../i18n';
import { common } from '../i18n/messages/common';
import { xrayMsg } from '../i18n/messages/xray';

interface Props {
  tasks: TaskItem[];
  projects: ProjectInfo[];
  slots: SlotStatus[];
  externalSessions: ExternalSession[];
  liveEventVersion: number;
  approvals: ApprovalItem[];
  onRefresh: () => void;
}

const STATUS_STYLE: Record<string, string> = {
  DONE: 'border-emerald-500/35 bg-emerald-500/12 text-emerald-300',
  RUNNING: 'border-[color:var(--lb-accent)]/40 bg-[color:var(--lb-accent)]/15 text-[color:var(--lb-gold-hi)]',
  WAITING_APPROVAL: 'border-amber-400/45 bg-amber-500/15 text-amber-200',
  SUSPENDED_QUOTA: 'border-orange-500/35 bg-orange-500/15 text-orange-300',
  FAILED: 'border-rose-500/35 bg-rose-500/15 text-rose-300',
  CANCELLED: 'border-[var(--lb-border)] bg-[var(--lb-surface-hi)] text-[var(--lb-text-dim)]',
  QUEUED: 'border-[var(--lb-border)] bg-[var(--lb-surface-hi)] text-[var(--lb-text)]',
};

function fmtAgo(epochSecs: number): string {
  if (!epochSecs) return '-';
  const diff = Math.max(0, Math.floor(Date.now() / 1000) - epochSecs);
  if (diff < 60) return `${diff}s`;
  if (diff < 3600) return `${Math.floor(diff / 60)}m`;
  if (diff < 86400) return `${Math.floor(diff / 3600)}h`;
  return `${Math.floor(diff / 86400)}d`;
}

export function XRayView({
  tasks,
  projects,
  slots,
  externalSessions,
  liveEventVersion,
  approvals,
  onRefresh,
}: Props) {
  const tx = useT(xrayMsg);
  const c = useT(common);
  const [selectedTaskId, setSelectedTaskId] = useState<string | null>(null);
  const [mobileDetailOpen, setMobileDetailOpen] = useState(false);
  const [selectedEvents, setSelectedEvents] = useState<LedgerEvent[]>([]);
  const [slotFilter, setSlotFilter] = useState<string>('ALL');
  const [viewMode, setViewMode] = useState<'dag' | 'external'>('dag');
  const [busyId, setBusyId] = useState<string | null>(null);
  const [approvalFeedback, setApprovalFeedback] = useState<string | null>(null);

  const [projectId, setProjectId] = useState('');
  const [objective, setObjective] = useState('');
  const [mergeGate, setMergeGate] = useState(true);
  const [launching, setLaunching] = useState(false);
  const [launchError, setLaunchError] = useState<string | null>(null);

  useEffect(() => {
    if (!projectId && projects.length > 0) {
      setProjectId(projects[0].project_id);
    }
  }, [projects, projectId]);

  const filteredTasks =
    slotFilter === 'ALL'
      ? tasks
      : tasks.filter((t) => (t.assigned_slot ?? 'unassigned') === slotFilter);

  useEffect(() => {
    if (!selectedTaskId && filteredTasks.length > 0) {
      setSelectedTaskId(filteredTasks[0].task_id);
    }
  }, [filteredTasks, selectedTaskId]);

  useEffect(() => {
    if (!selectedTaskId) return;
    let active = true;
    api
      .taskEvents(selectedTaskId)
      .then((r) => {
        if (active) setSelectedEvents(r.events);
      })
      .catch(() => {});
    return () => {
      active = false;
    };
  }, [selectedTaskId, liveEventVersion]);

  const decide = async (id: string, decision: 'APPROVED' | 'REJECTED') => {
    setBusyId(id);
    setApprovalFeedback(null);
    try {
      const res = await api.decideApproval(id, decision);
      if (res.message) {
        setApprovalFeedback(res.message);
      }
      onRefresh();
    } catch (err) {
      setApprovalFeedback(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyId(null);
    }
  };

  const cancel = async (taskId: string) => {
    setBusyId(taskId);
    try {
      await api.cancelTask(taskId);
      onRefresh();
    } finally {
      setBusyId(null);
    }
  };

  const handleLaunch = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!projectId || !objective.trim() || launching) return;
    setLaunching(true);
    setLaunchError(null);
    try {
      const res = await api.launchCodeTask(projectId, objective.trim(), mergeGate);
      setObjective('');
      setSelectedTaskId(res.task_id);
      setViewMode('dag');
      onRefresh();
    } catch (err) {
      setLaunchError(err instanceof Error ? err.message : String(err));
    } finally {
      setLaunching(false);
    }
  };

  const selectedTask = tasks.find((t) => t.task_id === selectedTaskId);

  return (
    <div className="lb-scroll-y h-full w-full min-w-0 px-3 py-4 sm:px-6 sm:py-5">
      <div className="mx-auto w-full min-w-0 max-w-6xl space-y-4">
        {approvalFeedback && (
          <div className="neu-panel flex items-center justify-between gap-2 rounded-2xl border-emerald-500/35 px-4 py-2.5 font-mono text-xs text-emerald-200">
            <span className="break-words">{approvalFeedback}</span>
            <button
              type="button"
              onClick={() => setApprovalFeedback(null)}
              className="shrink-0 text-[var(--lb-text-dim)] hover:text-[var(--lb-text)]"
            >
              ×
            </button>
          </div>
        )}

        {/* Tier 2 Approvals Banner */}
        {approvals.length > 0 && (
          <section className="neu-panel rounded-2xl border-amber-400/35 p-4">
            <div className="mb-3 flex items-center gap-2 font-mono text-xs font-semibold uppercase tracking-[0.12em] text-amber-300">
              <ShieldAlert className="h-4 w-4" />
              <span>{tx('pendingApprovals', { n: approvals.length })}</span>
            </div>
            <div className="space-y-2.5">
              {approvals.map((a) => (
                <div
                  key={a.approval_id}
                  className="neu-well flex flex-col justify-between gap-3 rounded-xl p-3.5 sm:flex-row sm:items-center"
                >
                  <div className="min-w-0">
                    <div className="flex flex-wrap items-center gap-2 font-mono text-xs text-[color:var(--lb-gold-hi)]">
                      <span>{a.tool_name}</span>
                      <span className="text-[var(--lb-text-dim)]">·</span>
                      <span className="text-[var(--lb-text-dim)]">{a.approval_id}</span>
                    </div>
                    <p className="mt-1 text-sm text-[var(--lb-text)]">{a.action_summary}</p>
                    <p className="mt-0.5 font-mono text-2xs text-[var(--lb-text-dim)]">{a.risk_reason}</p>
                  </div>
                  <div className="flex shrink-0 items-center gap-2">
                    <button
                      type="button"
                      disabled={busyId === a.approval_id}
                      onClick={() => void decide(a.approval_id, 'APPROVED')}
                      className="neu-btn-gold inline-flex items-center gap-1.5 rounded-xl px-3.5 py-2 text-xs font-semibold disabled:opacity-50"
                    >
                      <CheckCircle2 className="h-3.5 w-3.5" />
                      {c('approve')}
                    </button>
                    <button
                      type="button"
                      disabled={busyId === a.approval_id}
                      onClick={() => void decide(a.approval_id, 'REJECTED')}
                      className="neu-btn inline-flex items-center gap-1.5 rounded-xl border-rose-500/40 px-3.5 py-2 text-xs font-medium text-rose-300 disabled:opacity-50"
                    >
                      <XCircle className="h-3.5 w-3.5" />
                      {tx('reject')}
                    </button>
                  </div>
                </div>
              ))}
            </div>
          </section>
        )}

        {/* Quick Worktree Launcher */}
        {projects.length > 0 && (
          <section className="neu-card min-w-0 overflow-hidden rounded-2xl p-4">
            <form onSubmit={handleLaunch} className="flex min-w-0 flex-col gap-2.5 lg:flex-row lg:items-center">
              <div className="flex min-w-0 items-center gap-2 lg:max-w-[260px]">
                <Rocket className="h-4 w-4 shrink-0 text-[color:var(--lb-accent)]" />
                <select
                  value={projectId}
                  onChange={(e) => setProjectId(e.target.value)}
                  aria-label={tx('project')}
                  className="neu-well min-w-0 max-w-full flex-1 truncate rounded-xl px-3 py-2 font-mono text-xs text-[color:var(--lb-gold-hi)] focus:outline-none"
                >
                  {projects.map((p) => (
                    <option key={p.project_id} value={p.project_id}>
                      {p.project_id}
                    </option>
                  ))}
                </select>
              </div>
              <input
                value={objective}
                onChange={(e) => setObjective(e.target.value)}
                placeholder={tx('delegatePlaceholder')}
                className="neu-well min-w-0 w-full flex-1 rounded-xl px-3.5 py-2 text-[16px] text-[var(--lb-text)] placeholder-[#676660] focus:border-[color:var(--lb-accent)]/45 focus:outline-none sm:text-sm"
              />
              <div className="flex items-center justify-between gap-3 sm:justify-end">
                <label className="inline-flex cursor-pointer items-center gap-1.5 font-mono text-2xs text-[var(--lb-text-muted)]">
                  <input
                    type="checkbox"
                    checked={mergeGate}
                    onChange={(e) => setMergeGate(e.target.checked)}
                    className="accent-[color:var(--lb-accent)]"
                  />
                  {tx('mergeGate')}
                </label>
                <button
                  type="submit"
                  disabled={launching || !objective.trim()}
                  className="neu-btn-gold rounded-xl px-4 py-2 text-xs font-semibold disabled:opacity-45"
                >
                  {launching ? tx('starting') : tx('run')}
                </button>
              </div>
            </form>
            {launchError && <p className="mt-2 font-mono text-xs text-rose-300">{launchError}</p>}
          </section>
        )}

        {/* Mode Switcher + Slot Filter */}
        <div className="flex min-w-0 flex-wrap items-center justify-between gap-2">
          <div className="neu-well inline-flex max-w-full flex-wrap rounded-xl p-1 font-mono text-xs">
            <button
              type="button"
              onClick={() => setViewMode('dag')}
              className={`rounded-lg px-3 py-1.5 transition ${
                viewMode === 'dag' ? 'neu-active text-[color:var(--lb-gold-hi)]' : 'text-[var(--lb-text-dim)]'
              }`}
            >
              {tx('theonebotSessions', { n: tasks.length })}
            </button>
            <button
              type="button"
              onClick={() => setViewMode('external')}
              className={`inline-flex items-center gap-1.5 rounded-lg px-3 py-1.5 transition ${
                viewMode === 'external' ? 'neu-active text-[color:var(--lb-gold-hi)]' : 'text-[var(--lb-text-dim)]'
              }`}
            >
              <HardDrive className="h-3.5 w-3.5" />
              {tx('onThisMac', { n: externalSessions.length })}
            </button>
          </div>

          {viewMode === 'dag' && (
            <div className="flex w-full min-w-0 max-w-full items-center gap-1.5 overflow-x-auto pb-1 font-mono text-2xs [overscroll-behavior-x:contain] sm:w-auto">
              <button
                type="button"
                onClick={() => setSlotFilter('ALL')}
                className={`shrink-0 rounded-lg px-2.5 py-1 ${
                  slotFilter === 'ALL' ? 'neu-active text-[color:var(--lb-gold-hi)]' : 'neu-btn text-[var(--lb-text-dim)]'
                }`}
              >
                {tx('all')}
              </button>
              {slots.map((s) => (
                <button
                  key={s.slot_id}
                  type="button"
                  onClick={() => setSlotFilter(s.slot_id)}
                  className={`shrink-0 rounded-lg px-2.5 py-1 ${
                    slotFilter === s.slot_id
                      ? 'neu-active text-[color:var(--lb-gold-hi)]'
                      : 'neu-btn text-[var(--lb-text-dim)]'
                  }`}
                >
                  {s.slot_id}
                </button>
              ))}
            </div>
          )}
        </div>

        {viewMode === 'external' ? (
          <section className="neu-card min-w-0 overflow-hidden rounded-2xl p-4">
            <h2 className="mb-3 font-mono text-2xs font-semibold uppercase tracking-[0.12em] text-[var(--lb-text-dim)]">
              {tx('discoveredTitle')}
            </h2>
            <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2 xl:grid-cols-3">
              {externalSessions.map((s) => (
                <div key={`${s.source}:${s.session_id}`} className="neu-well rounded-xl p-3.5">
                  <div className="flex items-center justify-between font-mono text-2xs">
                    <span
                      className={`rounded px-1.5 py-0.5 uppercase ${
                        s.source === 'claude-code'
                          ? 'bg-[color:var(--lb-accent)]/15 text-[color:var(--lb-gold-hi)]'
                          : s.source === 'codex-cli'
                            ? 'bg-sky-500/15 text-sky-300'
                            : s.source === 'grok-build'
                              ? 'bg-violet-500/15 text-violet-300'
                              : 'bg-emerald-500/15 text-emerald-300'
                      }`}
                    >
                      {s.source}
                    </span>
                    <span className="text-[var(--lb-text-dim)] tabular-nums">{tx('ago', { ago: fmtAgo(s.updated_at) })}</span>
                  </div>
                  <p className="mt-1.5 truncate text-xs font-medium text-[var(--lb-text)]">
                    {s.title || s.project}
                  </p>
                  <p className="mt-0.5 truncate font-mono text-2xs text-[var(--lb-text-dim)]">
                    {s.project} · {s.session_id.slice(0, 12)}
                    {s.message_count
                      ? tx('steps', { n: s.message_count })
                      : s.size_bytes > 0
                        ? ` · ${Math.round(s.size_bytes / 1024)} KB`
                        : ''}
                  </p>
                </div>
              ))}
            </div>
          </section>
        ) : (
          <div className="grid grid-cols-1 gap-4 lg:grid-cols-12">
            {/* Task List (hidden on mobile when inspecting detail) */}
            <section
              className={`neu-card min-w-0 overflow-hidden rounded-2xl p-4 lg:col-span-5 ${
                mobileDetailOpen ? 'hidden lg:block' : 'block'
              }`}
            >
              <div className="mb-3 flex items-center justify-between">
                <h2 className="font-mono text-2xs font-semibold uppercase tracking-[0.12em] text-[var(--lb-text-dim)]">
                  {tx('treeTitle')}
                </h2>
                <span className="font-mono text-2xs text-[var(--lb-text-dim)] tabular-nums">
                  {tx('records', { n: filteredTasks.length })}
                </span>
              </div>
              {filteredTasks.length === 0 ? (
                <p className="neu-well rounded-xl py-8 text-center text-xs text-[var(--lb-text-dim)]">
                  {tx('noTasks')}
                </p>
              ) : (
                <div className="lb-scroll-y max-h-[60vh] space-y-2 pr-1">
                  {filteredTasks.map((t) => {
                    const isSelected = t.task_id === selectedTaskId;
                    const indentPx = Math.min(t.depth, 3) * 10;
                    return (
                      <div key={t.task_id} style={{ paddingLeft: `${indentPx}px` }} className="w-full min-w-0">
                        <button
                          type="button"
                          onClick={() => {
                            setSelectedTaskId(t.task_id);
                            setMobileDetailOpen(true);
                          }}
                          className={`block w-full min-w-0 rounded-xl p-3 text-left transition ${
                            isSelected ? 'neu-active' : 'neu-well hover:border-[var(--lb-border)]'
                          }`}
                        >
                        <div className="flex items-center justify-between gap-2">
                          <span className="truncate font-mono text-2xs text-[var(--lb-text-dim)]">
                            {t.task_id}
                          </span>
                          <span
                            className={`rounded-md border px-1.5 py-0.5 font-mono text-2xs ${
                              STATUS_STYLE[t.status] ?? 'border-[var(--lb-border-strong)] text-[var(--lb-text)]'
                            }`}
                          >
                            {t.status}
                          </span>
                        </div>
                        <p className="mt-1 line-clamp-2 text-xs text-[var(--lb-text)]">{t.objective}</p>
                        <div className="mt-1.5 flex flex-wrap items-center gap-2 font-mono text-2xs text-[var(--lb-text-dim)]">
                          <span>{t.role}</span>
                          {t.assigned_slot && (
                            <span className="text-[color:var(--lb-accent)]">{t.assigned_slot}</span>
                          )}
                          {t.project_id && <span className="text-[var(--lb-text)]">{t.project_id}</span>}
                          {t.branch_name && (
                            <span className="inline-flex items-center gap-0.5 text-emerald-300/90">
                              <GitBranch className="h-3 w-3" />
                              {t.branch_name}
                            </span>
                            )}
                          </div>
                        </button>
                      </div>
                    );
                  })}
                </div>
              )}
            </section>

            {/* Timeline Detail */}
            <section
              className={`neu-card min-w-0 overflow-hidden rounded-2xl p-4 lg:col-span-7 ${
                mobileDetailOpen ? 'block' : 'hidden lg:block'
              }`}
            >
              <div className="mb-3 flex items-center justify-between gap-2">
                <div className="min-w-0">
                  <button
                    type="button"
                    onClick={() => setMobileDetailOpen(false)}
                    className="mb-1.5 inline-flex items-center gap-1 font-mono text-2xs text-[color:var(--lb-accent)] lg:hidden"
                  >
                    <ArrowLeft className="h-3.5 w-3.5" />
                    {tx('backToTasks')}
                  </button>
                  <h2 className="truncate font-mono text-2xs font-semibold uppercase tracking-[0.12em] text-[var(--lb-text-dim)]">
                    Timeline {selectedTask ? `· ${selectedTask.task_id}` : ''}
                  </h2>
                  {selectedTask && (
                    <p className="mt-0.5 line-clamp-1 text-xs text-[var(--lb-text-muted)]">
                      {selectedTask.objective}
                    </p>
                  )}
                </div>
                {selectedTask &&
                  !['DONE', 'FAILED', 'CANCELLED'].includes(selectedTask.status) && (
                    <button
                      type="button"
                      disabled={busyId === selectedTask.task_id}
                      onClick={() => void cancel(selectedTask.task_id)}
                      className="neu-btn shrink-0 rounded-xl border-rose-500/35 px-3 py-1.5 font-mono text-xs text-rose-300"
                    >
                      {c('cancel')}
                    </button>
                  )}
              </div>

              <div className="neu-well lb-scroll-y max-h-[58vh] space-y-2 rounded-xl p-3">
                {selectedEvents.length === 0 ? (
                  <p className="py-8 text-center text-xs text-[var(--lb-text-dim)]">
                    {tx('selectTask')}
                  </p>
                ) : (
                  selectedEvents.map((ev) => (
                    <div
                      key={ev.seq_id}
                      className="neu-well p-2.5"
                    >
                      <div className="flex items-center justify-between gap-2 font-mono text-2xs">
                        <div className="flex items-center gap-2">
                          <span className="text-[var(--lb-text-dim)] tabular-nums">#{ev.seq_id}</span>
                          <span className="font-semibold text-[color:var(--lb-gold-hi)]">{ev.event_type}</span>
                        </div>
                        {(ev.tokens_in > 0 || ev.tokens_out > 0) && (
                          <span className="text-[var(--lb-text-dim)] tabular-nums">
                            {ev.tokens_in}→{ev.tokens_out}t
                          </span>
                        )}
                      </div>
                      <pre className="mt-1.5 overflow-x-auto whitespace-pre-wrap break-words font-mono text-2xs leading-relaxed text-[var(--lb-text)]">
                        {JSON.stringify(ev.payload, null, 2)}
                      </pre>
                    </div>
                  ))
                )}
              </div>
            </section>
          </div>
        )}
      </div>
    </div>
  );
}

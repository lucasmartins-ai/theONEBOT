import { useEffect, useState } from 'react';
import {
  BackIcon,
  CheckRingIcon,
  CloseRingIcon,
  ShieldAlertIcon,
} from '../components/icons/OnebotIcons';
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
import { approvalLine, approvalReason, friendlyTaskStatus } from '../utils/humanize';
import { getSourceMeta } from './projects/projectHelpers';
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
  DONE: 'lb-badge-ok',
  RUNNING: 'lb-badge-ok',
  WAITING_APPROVAL: 'lb-badge-warn',
  SUSPENDED_QUOTA: 'lb-badge-warn',
  FAILED: 'lb-badge-err',
  CANCELLED: 'lb-badge-neutral',
  QUEUED: 'lb-badge-neutral',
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
          <div className="neu-panel flex items-center justify-between gap-2 rounded-2xl px-4 py-2.5 text-xs text-[var(--lb-text-muted)]">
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
          <section className="neu-panel rounded-2xl p-4">
            <div className="mb-3 flex items-center gap-2 text-xs font-semibold text-[var(--lb-accent-text)]">
              <ShieldAlertIcon className="h-4 w-4" />
              <span>{tx('pendingApprovals', { n: approvals.length })}</span>
            </div>
            <div className="space-y-2.5">
              {approvals.map((a) => (
                <div
                  key={a.approval_id}
                  className="neu-well flex flex-col justify-between gap-3 rounded-xl p-3.5 sm:flex-row sm:items-center"
                >
                  <div className="min-w-0">
                    <p className="text-sm text-[var(--lb-text)]">{approvalLine(a.action_summary)}</p>
                    {approvalReason(a.risk_reason) && (
                      <p className="mt-0.5 text-xs text-[var(--lb-text-muted)]">
                        {approvalReason(a.risk_reason)}
                      </p>
                    )}
                  </div>
                  <div className="flex shrink-0 items-center gap-2">
                    <button
                      type="button"
                      disabled={busyId === a.approval_id}
                      onClick={() => void decide(a.approval_id, 'APPROVED')}
                      className="neu-btn-gold inline-flex items-center gap-1.5 rounded-xl px-3.5 py-2 text-xs font-semibold disabled:opacity-50"
                    >
                      <CheckRingIcon className="h-4 w-4" />
                      {c('approve')}
                    </button>
                    <button
                      type="button"
                      disabled={busyId === a.approval_id}
                      onClick={() => void decide(a.approval_id, 'REJECTED')}
                      className="neu-btn inline-flex items-center gap-1.5 rounded-xl px-3.5 py-2 text-xs font-medium text-[var(--lb-danger)] disabled:opacity-50"
                    >
                      <CloseRingIcon className="h-4 w-4" />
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
                <select
                  value={projectId}
                  onChange={(e) => setProjectId(e.target.value)}
                  aria-label={tx('project')}
                  className="lb-select flex-1"
                  data-boxed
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
                className="neu-well min-w-0 w-full flex-1 rounded-xl px-3.5 py-2 pointer-coarse:min-h-[44px] text-[16px] text-[var(--lb-text)] placeholder:text-[var(--lb-text-dim)] sm:text-sm"
              />
              <div className="flex items-center justify-between gap-3 sm:justify-end">
                <label className="inline-flex cursor-pointer items-center gap-1.5 text-2xs text-[var(--lb-text-muted)]">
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
            {launchError && <p className="mt-2 text-xs text-[var(--lb-danger)]">{launchError}</p>}
          </section>
        )}

        {/* Mode Switcher + Slot Filter */}
        <div className="flex min-w-0 flex-wrap items-center justify-between gap-2">
          <div className="lb-tabs lb-tabs-tight">
            {(
              [
                ['dag', tx('theonebotSessions', { n: tasks.length })],
                ['external', tx('onThisMac', { n: externalSessions.length })],
              ] as const
            ).map(([mode, label]) => (
              <button
                key={mode}
                type="button"
                aria-pressed={viewMode === mode}
                onClick={() => setViewMode(mode)}
                className="lb-tab tabular-nums"
              >
                {label}
              </button>
            ))}
          </div>

          {viewMode === 'dag' && (
            <select
              value={slotFilter}
              onChange={(e) => setSlotFilter(e.target.value)}
              aria-label={tx('accountFilter')}
              className="lb-select"
            >
              {['ALL', ...slots.map((s) => s.slot_id)].map((id) => (
                <option key={id} value={id}>
                  {id === 'ALL' ? tx('all') : id}
                </option>
              ))}
            </select>
          )}
        </div>

        {viewMode === 'external' ? (
          <section className="neu-card min-w-0 overflow-hidden rounded-2xl p-4">
            <h2 className="mb-3 lb-section-title">
              {tx('discoveredTitle')}
            </h2>
            <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2 xl:grid-cols-3">
              {externalSessions.map((s) => (
                <div key={`${s.source}:${s.session_id}`} className="neu-well rounded-xl p-3.5">
                  <div className="flex items-center justify-between text-2xs">
                    <span className="text-[var(--lb-text-muted)]">{getSourceMeta(s.source).label}</span>
                    <span className="text-[var(--lb-text-dim)] tabular-nums">{tx('ago', { ago: fmtAgo(s.updated_at) })}</span>
                  </div>
                  <p className="mt-1.5 truncate text-xs font-medium text-[var(--lb-text)]">
                    {s.title || s.project}
                  </p>
                  <p className="mt-0.5 truncate text-2xs text-[var(--lb-text-dim)]">
                    {s.project}
                    {s.message_count ? `, ${tx('steps', { n: s.message_count })}` : ''}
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
                <h2 className="lb-section-title">
                  {tx('treeTitle')}
                </h2>
                <span className="text-2xs text-[var(--lb-text-dim)] tabular-nums">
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
                          <span className="truncate text-2xs text-[var(--lb-text-dim)]">
                            {t.project_id || t.role}
                          </span>
                          <span
                            className={`lb-tag shrink-0 !text-2xs ${
                              STATUS_STYLE[t.status] ?? 'lb-badge-neutral'
                            }`}
                          >
                            {friendlyTaskStatus(t.status)}
                          </span>
                        </div>
                        <p className="mt-1 line-clamp-2 text-xs text-[var(--lb-text)]">{t.objective}</p>
                        {(t.assigned_slot || t.branch_name) && (
                            <div className="mt-1 flex min-w-0 flex-wrap items-center gap-x-3 text-2xs text-[var(--lb-text-dim)]">
                              {t.assigned_slot && <span>{t.assigned_slot}</span>}
                              {t.branch_name && (
                                <span className="lb-code min-w-0 truncate">{t.branch_name}</span>
                              )}
                            </div>
                          )}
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
                    className="mb-1.5 inline-flex items-center gap-1 text-2xs text-[var(--lb-text-dim)] lg:hidden"
                  >
                    <BackIcon className="h-4 w-4" />
                    {tx('backToTasks')}
                  </button>
                  <h2 className="lb-section-title">{tx('timeline')}</h2>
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
                      className="neu-btn shrink-0 rounded-xl px-3 py-1.5 text-xs text-[var(--lb-danger)]"
                    >
                      {c('cancel')}
                    </button>
                  )}
              </div>

              <div className="lb-scroll-y max-h-[62vh] divide-y divide-[var(--lb-border)]">
                {selectedEvents.length === 0 ? (
                  <p className="py-8 text-center text-xs text-[var(--lb-text-dim)]">
                    {tx('selectTask')}
                  </p>
                ) : (
                  selectedEvents.map((ev) => (
                    <div
                      key={ev.seq_id}
                      className="py-3"
                    >
                      <div className="flex items-center justify-between gap-2 text-2xs">
                        <div className="flex items-center gap-2">
                          <span className="text-[var(--lb-text-dim)] tabular-nums">#{ev.seq_id}</span>
                          <span className="font-semibold text-[var(--lb-text)]">{ev.event_type.toLowerCase().replace(/_/g, ' ')}</span>
                        </div>
                        {(ev.tokens_in > 0 || ev.tokens_out > 0) && (
                          <span className="text-[var(--lb-text-dim)] tabular-nums">
                            {tx('tokens', { n: ev.tokens_in + ev.tokens_out })}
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

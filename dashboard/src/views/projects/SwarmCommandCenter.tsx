import { useEffect, useId, useMemo, useRef, useState } from 'react';
import {
  GitFork,
  MessageSquare,
  Network,
  Pause,
  Play,
  Plus,
  RotateCcw,
  Sparkles,
  Square,
  Trash2,
  UserPlus,
  Users,
} from 'lucide-react';
import type { ProjectInfo } from '../../api/client';
import type { PlannedNodeInput, SwarmStatus } from '../../api/swarm';
import { swarmApi } from '../../api/swarm';
import { useT } from '../../i18n';
import { swarmMsg } from '../../i18n/messages/swarm';
import {
  effectiveMemberState,
  swarmStore,
  useProjectSwarms,
  useSwarmError,
  useSwarmMessages,
  useSwarmMeta,
  useSwarmNodeKeys,
  useSwarmNodes,
  useSwarmOverlaps,
} from '../../live/swarmStore';
import { SwarmBoardPanel } from './SwarmBoardPanel';
import { SwarmGraph } from './SwarmGraph';
import { SwarmMembersPanel } from './SwarmMembersPanel';
import { SwarmPlanEditor } from './SwarmPlanEditor';
import { SwarmRecruitModal } from './SwarmRecruitModal';
import { WorkerInspector, type InspectorTab } from './WorkerInspector';

type LeftWorkspaceView = 'board' | 'members' | 'graph';
type MobilePane = 'workspace' | 'worker';

function statusLabelKey(status: SwarmStatus) {
  switch (status) {
    case 'PLANNING':
      return 'statusPLANNING' as const;
    case 'AWAITING_PLAN':
      return 'statusAWAITING_PLAN' as const;
    case 'RUNNING':
      return 'statusRUNNING' as const;
    case 'PAUSED':
      return 'statusPAUSED' as const;
    case 'DONE':
      return 'statusDONE' as const;
    case 'FAILED':
      return 'statusFAILED' as const;
    default:
      return 'statusCANCELLED' as const;
  }
}

interface SwarmCommandCenterProps {
  project: ProjectInfo;
  selectedSwarmId: string | null;
  selectedNodeKey: string | null;
  inspectorTab: InspectorTab;
  composerOpen?: boolean;
  onToggleComposer?: () => void;
  onSelectSwarm: (swarmId: string) => void;
  onSelectNode: (nodeKey: string | null) => void;
  onChangeInspectorTab: (tab: InspectorTab) => void;
}

export function SwarmCommandCenter({
  project,
  selectedSwarmId,
  selectedNodeKey,
  inspectorTab,
  composerOpen = false,
  onToggleComposer,
  onSelectSwarm,
  onSelectNode,
  onChangeInspectorTab,
}: SwarmCommandCenterProps) {
  const t = useT(swarmMsg);
  const baseId = useId();
  const projectSwarms = useProjectSwarms(project.project_id);
  const activeSwarmId = selectedSwarmId ?? projectSwarms[0]?.swarm_id ?? null;

  const swarm = useSwarmMeta(activeSwarmId);
  const nodeKeys = useSwarmNodeKeys(activeSwarmId);
  const planNodes = useSwarmNodes(activeSwarmId);
  const messages = useSwarmMessages(activeSwarmId);
  const overlaps = useSwarmOverlaps(activeSwarmId);
  const error = useSwarmError(activeSwarmId);

  const [approving, setApproving] = useState(false);
  const [retryingSwarmId, setRetryingSwarmId] = useState<string | null>(null);
  const [cleanupNotice, setCleanupNotice] = useState<{ swarmId: string; text: string } | null>(null);
  const [actionError, setActionError] = useState<{ swarmId: string; text: string } | null>(null);
  const [steerDraft, setSteerDraft] = useState('');
  const [leftView, setLeftView] = useState<LeftWorkspaceView>('board');
  const [mobilePane, setMobilePane] = useState<MobilePane>(() =>
    inspectorTab === 'diff' ? 'worker' : 'workspace',
  );
  const [isNarrow, setIsNarrow] = useState<boolean>(
    () => typeof window !== 'undefined' && window.innerWidth < 820,
  );
  const [recruitOpen, setRecruitOpen] = useState(false);
  const steerInputRef = useRef<HTMLTextAreaElement | null>(null);

  useEffect(() => {
    if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return;
    const mql = window.matchMedia('(max-width: 819px)');
    const sync = () => setIsNarrow(mql.matches);
    sync();
    mql.addEventListener('change', sync);
    return () => mql.removeEventListener('change', sync);
  }, []);

  useEffect(() => {
    if (!activeSwarmId) return;
    void swarmStore.loadSwarm(activeSwarmId).catch(() => {});
  }, [activeSwarmId]);

  // Reset to Board when switching swarms, EXCEPT when landing directly on Diff (mobile conflict flow).
  useEffect(() => {
    setLeftView('board');
    setMobilePane(inspectorTab === 'diff' ? 'worker' : 'workspace');
    setRecruitOpen(false);
    setCleanupNotice(null);
    setActionError(null);
    // Intentionally keyed on activeSwarmId only so toggling inspector tabs stays smooth.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [activeSwarmId]);

  useEffect(() => {
    if (isNarrow && inspectorTab === 'diff') {
      setMobilePane('worker');
    }
  }, [isNarrow, inspectorTab]);

  useEffect(() => {
    if (nodeKeys.length === 0) return;
    if (!selectedNodeKey || !nodeKeys.includes(selectedNodeKey)) {
      onSelectNode(nodeKeys[0]);
    }
  }, [nodeKeys, selectedNodeKey, onSelectNode]);

  const isSwarmFinished = swarm?.status === 'DONE' || swarm?.status === 'CANCELLED';

  const memberStats = useMemo(() => {
    let working = 0;
    let waiting = 0;
    let pausedQuota = 0;
    let done = 0;
    for (const n of planNodes) {
      const st = effectiveMemberState(n);
      if (st === 'killed') continue;
      if (st === 'working') working += 1;
      else if (st === 'paused_quota') pausedQuota += 1;
      else if (st === 'done' || (isSwarmFinished && n.stage === 'done')) done += 1;
      else if (st === 'waiting') waiting += 1;
    }
    return { working, waiting, pausedQuota, done, total: planNodes.length };
  }, [planNodes, isSwarmFinished]);

  // Desktop keyboard triage shortcuts.
  useEffect(() => {
    if (!swarm || swarm.status === 'AWAITING_PLAN' || recruitOpen) return;
    const onKeyDown = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement | null;
      if (
        target &&
        (target.tagName === 'INPUT' ||
          target.tagName === 'TEXTAREA' ||
          target.tagName === 'SELECT' ||
          target.isContentEditable ||
          target.closest('.xterm'))
      ) {
        return;
      }
      if (e.metaKey || e.ctrlKey || e.altKey) return;

      const key = e.key.toLowerCase();
      if (key >= '1' && key <= '9') {
        const idx = Number(key) - 1;
        if (idx < nodeKeys.length) {
          e.preventDefault();
          onSelectNode(nodeKeys[idx]);
        }
        return;
      }
      if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
        if (nodeKeys.length === 0) return;
        e.preventDefault();
        const curIdx = selectedNodeKey ? nodeKeys.indexOf(selectedNodeKey) : 0;
        const nextIdx =
          e.key === 'ArrowDown'
            ? (Math.max(0, curIdx) + 1) % nodeKeys.length
            : (Math.max(0, curIdx) - 1 + nodeKeys.length) % nodeKeys.length;
        onSelectNode(nodeKeys[nextIdx]);
        return;
      }
      if (key === 'l') {
        e.preventDefault();
        onChangeInspectorTab('live');
      } else if (key === 'd') {
        e.preventDefault();
        onChangeInspectorTab('diff');
      } else if (key === 't') {
        e.preventDefault();
        onChangeInspectorTab('pty');
      } else if (key === 's') {
        e.preventDefault();
        onChangeInspectorTab('live');
        requestAnimationFrame(() => steerInputRef.current?.focus());
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [swarm, recruitOpen, nodeKeys, selectedNodeKey, onSelectNode, onChangeInspectorTab]);

  if (!activeSwarmId || !swarm) {
    return (
      <div className="flex flex-1 flex-col items-center justify-center p-8 text-center">
        <GitFork className="h-9 w-9 lb-text-accent opacity-75" />
        <h2 className="mt-3 text-sm font-semibold lb-text">{t('swarmEmptyTitle')}</h2>
        <p className="mt-1 max-w-md text-xs lb-text-muted">{t('swarmEmptyHint')}</p>
      </div>
    );
  }

  const handleApprovePlan = async (edited: PlannedNodeInput[]) => {
    setApproving(true);
    try {
      await swarmStore.approvePlan(swarm.swarm_id, edited);
    } finally {
      setApproving(false);
    }
  };

  const handleCleanupWorktrees = async () => {
    const targetSwarmId = swarm.swarm_id;
    setCleanupNotice(null);
    setActionError(null);
    try {
      const res = await swarmApi.cleanupWorktrees(targetSwarmId);
      setCleanupNotice({
        swarmId: targetSwarmId,
        text: t('swarmCleanupDone', { n: res.cleaned_task_ids.length }),
      });
      void swarmStore.loadSwarm(targetSwarmId).catch(() => {});
    } catch (err) {
      setActionError({
        swarmId: targetSwarmId,
        text: err instanceof Error ? err.message : String(err),
      });
    }
  };

  const isRetryingFailed = retryingSwarmId === swarm.swarm_id;
  const visibleActionError = actionError?.swarmId === swarm.swarm_id ? actionError.text : null;
  const visibleCleanupNotice =
    cleanupNotice?.swarmId === swarm.swarm_id ? cleanupNotice.text : null;

  const handleRetryFailed = async () => {
    const targetSwarmId = swarm.swarm_id;
    const failed = planNodes.filter(
      (n) => n.stage === 'failed' && effectiveMemberState(n) !== 'killed',
    );
    if (failed.length === 0 || retryingSwarmId === targetSwarmId) return;
    setRetryingSwarmId(targetSwarmId);
    setActionError((prev) => (prev?.swarmId === targetSwarmId ? null : prev));
    const failures: string[] = [];
    try {
      for (const n of failed) {
        try {
          await swarmStore.retryNode(targetSwarmId, n.node_key);
        } catch (err) {
          failures.push(`${n.node_key}: ${err instanceof Error ? err.message : String(err)}`);
        }
      }
      if (failures.length > 0) {
        setActionError({ swarmId: targetSwarmId, text: failures.join(' · ') });
      }
    } finally {
      setRetryingSwarmId((prev) => (prev === targetSwarmId ? null : prev));
    }
  };

  const handleSelectWorker = (key: string) => {
    onSelectNode(key);
    if (isNarrow) {
      setMobilePane('worker');
    }
  };

  const failedCount = planNodes.filter(
    (n) => n.stage === 'failed' && effectiveMemberState(n) !== 'killed',
  ).length;
  const canRecruit = swarm.status !== 'AWAITING_PLAN' && swarm.status !== 'CANCELLED';
  const canRetryFailed = failedCount > 0 && swarm.status !== 'CANCELLED';
  const canPause = swarm.status === 'RUNNING';
  const canResume = swarm.status === 'PAUSED';
  const canCancel =
    swarm.status === 'PLANNING' ||
    swarm.status === 'AWAITING_PLAN' ||
    swarm.status === 'RUNNING' ||
    swarm.status === 'PAUSED';
  const canCleanup =
    swarm.status === 'DONE' ||
    swarm.status === 'FAILED' ||
    swarm.status === 'CANCELLED' ||
    swarm.status === 'PAUSED';

  const selectLeftView = (view: LeftWorkspaceView) => {
    setLeftView(view);
    setMobilePane('workspace');
  };

  const isModeTabSelected = (view: LeftWorkspaceView) =>
    leftView === view && (!isNarrow || mobilePane === 'workspace');

  return (
    <div className="flex min-h-0 flex-1 flex-col overflow-hidden">
      <div className="flex flex-wrap items-center justify-between gap-2 border-b border-[var(--lb-border)] bg-[var(--lb-surface)] px-3 py-2 sm:px-5">
        <div className="flex min-w-0 w-full flex-wrap items-center gap-2 sm:w-auto sm:flex-1">
          {projectSwarms.length > 1 ? (
            <select
              aria-label={t('swarmSwitcher')}
              value={activeSwarmId}
              onChange={(e) => onSelectSwarm(e.target.value)}
              className="neu-well min-w-0 flex-1 truncate rounded-[var(--lb-radius-btn)] px-2.5 py-1 font-sans text-xs focus:outline-none sm:max-w-[280px] sm:flex-none sm:font-mono"
            >
              {projectSwarms.map((item) => (
                <option key={item.swarm_id} value={item.swarm_id}>
                  {item.title}
                </option>
              ))}
            </select>
          ) : (
            <span className="truncate text-xs font-semibold lb-text">{swarm.title}</span>
          )}

          <span className="inline-flex shrink-0 items-center gap-1.5 font-mono text-2xs lb-text-muted">
            <span
              className={`h-2 w-2 rounded-full ${
                swarm.status === 'RUNNING'
                  ? 'animate-pulse bg-[color:var(--lb-accent)]'
                  : swarm.status === 'DONE'
                    ? 'bg-emerald-400'
                    : swarm.status === 'FAILED'
                      ? 'bg-rose-400'
                      : 'bg-amber-400'
              }`}
            />
            <span>{t(statusLabelKey(swarm.status))}</span>
          </span>

          {memberStats.total > 0 && (
            <span className="hidden shrink-0 items-center gap-1.5 font-mono text-2xs lb-text-dim tabular-nums md:inline-flex">
              <span>{t('opsActiveCount', { n: memberStats.working })}</span>
              <span>·</span>
              <span>
                {memberStats.waiting} {t('membersStateWaiting').toLowerCase()}
              </span>
              <span>·</span>
              <span>
                {t('hubWorkerCount', { done: memberStats.done, total: memberStats.total })}
              </span>
            </span>
          )}
        </div>

        <div className="flex flex-wrap items-center gap-1.5">
          {canRecruit && (
            <button
              type="button"
              data-testid="swarm-recruit-open"
              onClick={() => setRecruitOpen(true)}
              className="neu-btn-gold inline-flex items-center gap-1 rounded-[var(--lb-radius-btn)] px-2.5 py-1 font-mono text-2xs font-semibold"
            >
              <UserPlus className="h-3 w-3" />
              <span>{t('membersRecruitButton')}</span>
            </button>
          )}
          {onToggleComposer && (
            <button
              type="button"
              aria-pressed={composerOpen}
              onClick={onToggleComposer}
              className={`inline-flex items-center gap-1 rounded-[var(--lb-radius-btn)] px-2.5 py-1 font-mono text-2xs ${
                composerOpen ? 'neu-active lb-text-accent' : 'neu-btn lb-text'
              }`}
            >
              <Plus className="h-3 w-3" />
              <span>{t('swarmNew')}</span>
            </button>
          )}
          {canRetryFailed && (
            <button
              type="button"
              disabled={isRetryingFailed}
              onClick={() => void handleRetryFailed()}
              className="neu-btn-gold inline-flex items-center gap-1 rounded-[var(--lb-radius-btn)] px-2.5 py-1 font-mono text-2xs font-semibold disabled:opacity-45"
            >
              <RotateCcw className={`h-3 w-3 ${isRetryingFailed ? 'animate-spin' : ''}`} />
              <span>{t('swarmRetryFailed', { n: failedCount })}</span>
            </button>
          )}
          {canPause && (
            <button
              type="button"
              onClick={() => void swarmStore.pauseSwarm(swarm.swarm_id)}
              className="neu-btn inline-flex items-center gap-1 rounded-[var(--lb-radius-btn)] px-2.5 py-1 font-mono text-2xs lb-text"
            >
              <Pause className="h-3 w-3" />
              <span>{t('swarmPause')}</span>
            </button>
          )}
          {canResume && (
            <button
              type="button"
              onClick={() => void swarmStore.resumeSwarm(swarm.swarm_id)}
              className="neu-btn-gold inline-flex items-center gap-1 rounded-[var(--lb-radius-btn)] px-2.5 py-1 font-mono text-2xs font-semibold"
            >
              <Play className="h-3 w-3" />
              <span>{t('swarmResume')}</span>
            </button>
          )}
          {canCancel && (
            <button
              type="button"
              onClick={() => void swarmStore.cancelSwarm(swarm.swarm_id)}
              className="neu-btn inline-flex items-center gap-1 rounded-[var(--lb-radius-btn)] px-2.5 py-1 font-mono text-2xs text-rose-300"
            >
              <Square className="h-3 w-3" />
              <span>{t('swarmCancel')}</span>
            </button>
          )}
          {canCleanup && (
            <button
              type="button"
              onClick={() => void handleCleanupWorktrees()}
              className="neu-btn inline-flex items-center gap-1 rounded-[var(--lb-radius-btn)] px-2.5 py-1 font-mono text-2xs lb-text-muted"
            >
              <Trash2 className="h-3 w-3" />
              <span>{t('swarmCleanup')}</span>
            </button>
          )}
        </div>
      </div>

      {(error || visibleActionError) && (
        <div className="lb-badge-err border-b px-4 py-2 text-xs">{visibleActionError || error}</div>
      )}
      {visibleCleanupNotice && (
        <div className="lb-badge-ok border-b px-4 py-1.5 font-mono text-2xs">{visibleCleanupNotice}</div>
      )}

      {swarm.summary_md && swarm.status === 'DONE' && (
        <div className="border-b border-[var(--lb-border)] bg-[color:rgba(16,185,129,0.06)] px-4 py-2 text-xs">
          <div className="flex items-center gap-1.5 font-mono text-2xs font-semibold text-emerald-300">
            <Sparkles className="h-3.5 w-3.5" />
            <span>{t('inspectorSummaryHeading')}</span>
          </div>
          <p className="mt-1 whitespace-pre-wrap lb-text">{swarm.summary_md}</p>
        </div>
      )}

      {swarm.status === 'AWAITING_PLAN' ? (
        <SwarmPlanEditor
          swarmId={swarm.swarm_id}
          initialNodes={planNodes}
          serverOverlaps={overlaps}
          onApprove={handleApprovePlan}
          approving={approving}
        />
      ) : (
        <div className="lb-swarm-container">
          <div className="lb-swarm-split" data-mobile-pane={mobilePane}>
            {/* Single-row Mode Tab Bar (Board | Members | Graph + Mobile Worker tab) */}
            <div
              role="tablist"
              aria-label={swarm.title}
              className="lb-swarm-mode-bar lb-tab-rail flex items-center gap-5 overflow-x-auto border-b border-[var(--lb-border)] bg-[var(--lb-surface)] px-3 sm:px-4"
            >
              <button
                id={`${baseId}-view-board`}
                type="button"
                role="tab"
                data-testid="swarm-view-board"
                aria-selected={isModeTabSelected('board')}
                onClick={() => selectLeftView('board')}
                className="lb-tab-underline shrink-0 whitespace-nowrap"
              >
                <MessageSquare className="h-3.5 w-3.5" />
                <span>{t('viewBoard')}</span>
                {messages.length > 0 && (
                  <span className="font-mono text-2xs lb-text-dim tabular-nums">
                    {messages.length}
                  </span>
                )}
              </button>

              <button
                id={`${baseId}-view-members`}
                type="button"
                role="tab"
                data-testid="swarm-view-members"
                aria-selected={isModeTabSelected('members')}
                onClick={() => selectLeftView('members')}
                className="lb-tab-underline shrink-0 whitespace-nowrap"
              >
                <Users className="h-3.5 w-3.5" />
                <span>{t('viewMembers')}</span>
                <span className="font-mono text-2xs lb-text-dim tabular-nums">
                  {planNodes.length}
                </span>
                {memberStats.pausedQuota > 0 && (
                  <span className="h-1.5 w-1.5 rounded-full bg-amber-400" aria-hidden="true" />
                )}
              </button>

              <button
                id={`${baseId}-view-graph`}
                type="button"
                role="tab"
                data-testid="swarm-view-graph"
                aria-selected={isModeTabSelected('graph')}
                onClick={() => selectLeftView('graph')}
                className="lb-tab-underline shrink-0 whitespace-nowrap"
              >
                <Network className="h-3.5 w-3.5" />
                <span>{t('viewGraph')}</span>
              </button>

              <button
                id={`${baseId}-view-worker`}
                type="button"
                role="tab"
                aria-selected={isNarrow && mobilePane === 'worker'}
                onClick={() => setMobilePane('worker')}
                className="lb-tab-underline lb-swarm-mobile-worker-tab shrink-0 whitespace-nowrap"
              >
                <span>{t('membersKindWorker')}</span>
              </button>
            </div>

            {/* Left Workspace Body: Board / Members / Graph */}
            <div className="lb-swarm-left-body">
              {leftView === 'board' && (
                <SwarmBoardPanel
                  swarmId={swarm.swarm_id}
                  selectedNodeKey={selectedNodeKey}
                  onSelectNode={handleSelectWorker}
                />
              )}
              {leftView === 'members' && (
                <SwarmMembersPanel
                  swarmId={swarm.swarm_id}
                  selectedNodeKey={selectedNodeKey}
                  onSelectNode={handleSelectWorker}
                />
              )}
              {leftView === 'graph' && (
                <SwarmGraph
                  swarmId={swarm.swarm_id}
                  selectedNodeKey={selectedNodeKey}
                  onSelectNode={handleSelectWorker}
                />
              )}
            </div>

            {/* Right Pane: Unified Worker Inspector */}
            <div className="lb-swarm-right-pane">
              <WorkerInspector
                swarmId={swarm.swarm_id}
                projectId={project.project_id}
                nodeKey={selectedNodeKey}
                activeTab={inspectorTab}
                onChangeTab={onChangeInspectorTab}
                onOpenBoard={() => selectLeftView('board')}
                steerDraft={steerDraft}
                onChangeSteerDraft={setSteerDraft}
                steerInputRef={steerInputRef}
              />
            </div>
          </div>
        </div>
      )}

      {swarm.status !== 'AWAITING_PLAN' && (
        <div className="hidden lg:flex items-center justify-end border-t border-[var(--lb-border)] bg-[var(--lb-surface)] px-4 py-1 font-mono text-2xs lb-text-dim">
          {t('shortcutsHint')}
        </div>
      )}

      <SwarmRecruitModal
        swarmId={swarm.swarm_id}
        open={recruitOpen}
        onClose={() => setRecruitOpen(false)}
        onRecruited={(firstKey) => {
          if (firstKey) onSelectNode(firstKey);
        }}
      />
    </div>
  );
}

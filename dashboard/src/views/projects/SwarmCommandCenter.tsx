import { useCallback, useEffect, useId, useMemo, useRef, useState } from 'react';
import {
  CheckRingIcon,
  ProjectsIcon,
  PauseIcon,
  PlayIcon,
  PlusIcon,
  RetryIcon,
  StopIcon,
  SwarmsIcon,
  TrashIcon,
  UserPlusIcon,
} from '../../components/icons/OnebotIcons';
import type { ProjectInfo } from '../../api/client';
import type { PlannedNodeInput, SwarmStatus } from '../../api/swarm';
import { swarmApi } from '../../api/swarm';
import { QuietMenu, type QuietMenuGroup } from '../../components/QuietMenu';
import { TopBarContent, useOperationsItem } from '../../components/TopBar';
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
import { memberTone, swarmStatusTone } from './swarmTone';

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
  /** Set when the swarm is the whole page: its title and actions go to the app bar. */
  onBack?: () => void;
  onOpenProject?: () => void;
}

/** Below this the board and the worker take turns instead of sitting side by side. */
const SPLIT_MIN_WIDTH = 820;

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
  onBack,
  onOpenProject,
}: SwarmCommandCenterProps) {
  const t = useT(swarmMsg);
  const baseId = useId();
  const operationsItem = useOperationsItem();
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
    () => typeof window !== 'undefined' && window.innerWidth < SPLIT_MIN_WIDTH,
  );
  const [toolsSlot, setToolsSlot] = useState<HTMLElement | null>(null);
  const [recruitOpen, setRecruitOpen] = useState(false);
  const steerInputRef = useRef<HTMLTextAreaElement | null>(null);

  // Follows the pane, not the window: with the sidebar open a wide window can still be narrow here.
  const splitObserver = useRef<ResizeObserver | null>(null);
  const measureSplit = useCallback((el: HTMLDivElement | null) => {
    splitObserver.current?.disconnect();
    splitObserver.current = null;
    if (!el || typeof ResizeObserver !== 'function') return;
    const sync = () => setIsNarrow(el.clientWidth < SPLIT_MIN_WIDTH);
    sync();
    splitObserver.current = new ResizeObserver(sync);
    splitObserver.current.observe(el);
  }, []);

  useEffect(() => {
    if (!activeSwarmId) return;
    void swarmStore.loadSwarm(activeSwarmId).catch(() => {});
  }, [activeSwarmId]);

  // The plan arrives after the swarm does. Poll until it is here.
  useEffect(() => {
    if (!activeSwarmId || swarm?.status !== 'PLANNING') return;
    const timer = window.setInterval(() => {
      if (!document.hidden) void swarmStore.loadSwarm(activeSwarmId).catch(() => {});
    }, 4000);
    return () => window.clearInterval(timer);
  }, [activeSwarmId, swarm?.status]);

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

  const hasPausedMember = useMemo(
    () => planNodes.some((n) => effectiveMemberState(n) === 'paused_quota'),
    [planNodes],
  );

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
        <SwarmsIcon size={28} className="lb-text-dim" />
        <h2 className="mt-4 text-base font-semibold lb-text">{t('swarmEmptyTitle')}</h2>
        <p className="mt-1.5 max-w-md text-sm leading-relaxed lb-text-muted">{t('swarmEmptyHint')}</p>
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
        setActionError({ swarmId: targetSwarmId, text: failures.join('; ') });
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
  const canRecruit =
    swarm.status !== 'PLANNING' &&
    swarm.status !== 'AWAITING_PLAN' &&
    swarm.status !== 'CANCELLED';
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

  // On a phone the worker is one step deeper than the board, so it gets the bar to itself.
  const workerFocus = Boolean(onBack) && isNarrow && mobilePane === 'worker';
  const focusedNode = workerFocus
    ? planNodes.find((n) => n.node_key === selectedNodeKey) ?? null
    : null;

  const menuGroups: QuietMenuGroup[] = [
    {
      items: [
        // On a phone the bar belongs to the title, so these two live here.
        ...(isNarrow && canResume
          ? [
              {
                key: 'resume',
                label: t('swarmResume'),
                icon: PlayIcon,
                run: () => void swarmStore.resumeSwarm(swarm.swarm_id),
              },
            ]
          : []),
        ...(isNarrow && canRecruit
          ? [
              {
                key: 'recruit',
                label: t('membersRecruitButton'),
                icon: UserPlusIcon,
                run: () => setRecruitOpen(true),
              },
            ]
          : []),
        ...(canRetryFailed
          ? [
              {
                key: 'retry',
                label: t('swarmRetryFailed', { n: failedCount }),
                icon: RetryIcon,
                disabled: isRetryingFailed,
                run: () => void handleRetryFailed(),
              },
            ]
          : []),
        ...(canPause
          ? [
              {
                key: 'pause',
                label: t('swarmPause'),
                icon: PauseIcon,
                run: () => void swarmStore.pauseSwarm(swarm.swarm_id),
              },
            ]
          : []),
        ...(onToggleComposer
          ? [
              {
                key: 'new',
                label: composerOpen ? t('swarmHideComposer') : t('swarmNew'),
                icon: PlusIcon,
                run: onToggleComposer,
              },
            ]
          : []),
        ...(onOpenProject
          ? [
              {
                key: 'project',
                label: t('hubOpenProject'),
                icon: ProjectsIcon,
                run: onOpenProject,
              },
            ]
          : []),
        ...(canCleanup
          ? [
              {
                key: 'cleanup',
                label: t('swarmCleanup'),
                icon: TrashIcon,
                run: () => void handleCleanupWorktrees(),
              },
            ]
          : []),
        ...(canCancel
          ? [
              {
                key: 'cancel',
                label: t('swarmCancel'),
                icon: StopIcon,
                danger: true,
                run: () => void swarmStore.cancelSwarm(swarm.swarm_id),
              },
            ]
          : []),
      ],
    },
    {
      label: t('swarmSwitcher'),
      items:
        projectSwarms.length > 1
          ? projectSwarms.map((item) => ({
              key: item.swarm_id,
              label: item.title,
              checked: item.swarm_id === activeSwarmId,
              run: () => onSelectSwarm(item.swarm_id),
            }))
          : [],
    },
    // Inside a project the bar belongs to the project, and its menu has this line.
    { items: onBack ? operationsItem : [] },
  ];

  // What people do most sits at the end of the tab row; the bar above keeps to the menu.
  const tabRowActions = !isNarrow && (
    <>
      {canResume && (
        <button
          type="button"
          onClick={() => void swarmStore.resumeSwarm(swarm.swarm_id)}
          className="lb-quiet-btn"
        >
          <PlayIcon size={18} />
          <span>{t('swarmResume')}</span>
        </button>
      )}
      {canRecruit && (
        <button
          type="button"
          data-testid="swarm-recruit-open"
          onClick={() => setRecruitOpen(true)}
          aria-label={t('membersRecruitButton')}
          className="lb-quiet-btn"
        >
          <UserPlusIcon size={18} />
          <span>{t('membersRecruitButton')}</span>
        </button>
      )}
    </>
  );

  const menu = (
    <QuietMenu
      label={t('swarmMore')}
      testId="swarm-more"
      groups={menuGroups}
      footer={swarm.status === 'AWAITING_PLAN' || isNarrow ? undefined : t('shortcutsHint')}
    />
  );

  const status = (
    <span className="inline-flex shrink-0 items-center gap-2 text-xs lb-text-muted">
      <span aria-hidden="true" className="lb-dot" data-tone={swarmStatusTone(swarm.status)} />
      <span className={onBack ? 'max-sm:sr-only' : swarm.status === 'AWAITING_PLAN' ? '' : 'max-md:sr-only'}>{t(statusLabelKey(swarm.status))}</span>
    </span>
  );

  return (
    <div className="flex min-h-0 flex-1 flex-col overflow-hidden">
      {onBack && (
        <TopBarContent
          onBack={workerFocus ? () => setMobilePane('workspace') : onBack}
          backLabel={workerFocus ? t('swarmBackToBoard') : t('hubBackToAll')}
          actions={menu}
        >
          <div className="flex min-w-0 items-center gap-3">
            <h1 className="min-w-0 truncate text-[15px] font-semibold lb-text">
              {focusedNode?.title ?? swarm.title}
            </h1>
            {focusedNode ? (
              <span className="lb-dot" data-tone={memberTone(effectiveMemberState(focusedNode), focusedNode.stage)} aria-hidden="true" />
            ) : (
              status
            )}
          </div>
        </TopBarContent>
      )}

      {(error || visibleActionError) && (
        <p role="alert" className="border-b border-[var(--lb-border)] px-4 py-2.5 text-sm text-[var(--lb-danger)] sm:px-6">
          {visibleActionError || error}
        </p>
      )}
      {visibleCleanupNotice && (
        <p role="status" className="border-b border-[var(--lb-border)] px-4 py-2.5 text-sm lb-text-muted sm:px-6">
          {visibleCleanupNotice}
        </p>
      )}

      {swarm.summary_md && swarm.status === 'DONE' && (
        <details className="border-b border-[var(--lb-border)] px-4 py-2.5 sm:px-6">
          <summary className="flex cursor-pointer items-center gap-2 text-sm font-medium lb-text">
            <CheckRingIcon size={18} className="lb-status-icon-ok" />
            <span>{t('inspectorSummaryHeading')}</span>
          </summary>
          <p className="mt-2 max-w-[46rem] whitespace-pre-wrap text-sm leading-relaxed lb-text-muted">
            {swarm.summary_md}
          </p>
        </details>
      )}

      {!onBack && swarm.status === 'AWAITING_PLAN' && (
        <div className="flex min-h-[44px] shrink-0 items-center justify-between gap-3 border-b border-[var(--lb-border)] pr-2.5 pl-4 sm:pr-4.5 sm:pl-6">
          {status}
          {menu}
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
        <div ref={measureSplit} className="lb-swarm-container">
          <div className="lb-swarm-split" data-mobile-pane={mobilePane} data-view={leftView}>
            {!workerFocus && (
              <div className="lb-swarm-mode-bar flex items-center gap-2 border-b border-[var(--lb-border)] px-4 sm:px-6">
                <div
                  role="tablist"
                  aria-label={swarm.title}
                  className="lb-tab-rail flex min-w-0 flex-1 items-center gap-5 overflow-x-auto sm:gap-6"
                >
                  {(
                    [
                      ['board', t('viewBoard'), messages.length],
                      ['members', t('viewMembers'), planNodes.length],
                      ['graph', t('viewGraph'), 0],
                    ] as const
                  ).map(([view, label, count]) => (
                    <button
                      key={view}
                      id={`${baseId}-view-${view}`}
                      type="button"
                      role="tab"
                      data-testid={`swarm-view-${view}`}
                      aria-selected={isModeTabSelected(view)}
                      onClick={() => selectLeftView(view)}
                      className="lb-tab-underline shrink-0 whitespace-nowrap"
                    >
                      <span>{label}</span>
                      {count > 0 && (
                        <span className="text-2xs font-normal tabular-nums lb-text-dim max-sm:hidden">
                          {count}
                        </span>
                      )}
                      {view === 'members' && hasPausedMember && (
                        <span
                          className="lb-dot"
                          data-tone="ask"
                          role="img"
                          aria-label={t('membersStatePausedQuota')}
                        />
                      )}
                    </button>
                  ))}
                  <button
                    id={`${baseId}-view-worker`}
                    type="button"
                    role="tab"
                    data-testid="swarm-view-worker"
                    aria-selected={isNarrow && mobilePane === 'worker'}
                    onClick={() => setMobilePane('worker')}
                    className="lb-tab-underline lb-swarm-mobile-worker-tab shrink-0 whitespace-nowrap"
                  >
                    <span>{t('membersKindWorker')}</span>
                  </button>
                </div>
                <div className="-mr-1.5 flex shrink-0 items-center gap-0.5">
                  <div ref={setToolsSlot} className="contents" />
                  {!onBack && status}
                  {tabRowActions}
                  {!onBack && menu}
                </div>
              </div>
            )}

            {/* Left Workspace Body: Board / Members / Graph */}
            <div className="lb-swarm-left-body">
              {leftView === 'board' && (
                <SwarmBoardPanel
                  key={swarm.swarm_id}
                  swarmId={swarm.swarm_id}
                  selectedNodeKey={selectedNodeKey}
                  onSelectNode={handleSelectWorker}
                  toolsSlot={toolsSlot}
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
                  key={swarm.swarm_id}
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
                onOpenMembers={() => selectLeftView('members')}
                steerDraft={steerDraft}
                onChangeSteerDraft={setSteerDraft}
                steerInputRef={steerInputRef}
                titleInBar={workerFocus}
              />
            </div>
          </div>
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

import { Suspense, lazy, useEffect, useId, type RefObject } from 'react';
import { EyeIcon, RetryIcon, StopIcon } from '../../components/icons/OnebotIcons';
import type { SwarmMemberState, SwarmNode, SwarmNodeStage } from '../../api/swarm';
import { Fellow } from '../../components/Fellow';
import { useT } from '../../i18n';
import { swarmMsg } from '../../i18n/messages/swarm';
import {
  effectiveMemberKind,
  effectiveMemberState,
  effectiveWorkspaceMode,
  swarmStore,
  useSwarmNode,
} from '../../live/swarmStore';
import type { Archetype, Mood } from '../../mascot/crew';
import { providerName } from './projectHelpers';
import { memberTone } from './swarmTone';
import { WorkerDiffTab } from './WorkerDiffTab';
import { WorkerLiveTab } from './WorkerLiveTab';

const WorkerPtyTab = lazy(() =>
  import('./WorkerPtyTab').then((m) => ({ default: m.WorkerPtyTab })),
);

const VALID_ARCHETYPES = new Set<Archetype>(['pip', 'sage', 'grak', 'wren', 'rook', 'nib']);
function safeArchetype(raw?: string | null): Archetype {
  return raw && VALID_ARCHETYPES.has(raw as Archetype) ? (raw as Archetype) : 'sage';
}

export type InspectorTab = 'live' | 'diff' | 'pty';

interface WorkerInspectorProps {
  swarmId: string;
  projectId: string;
  nodeKey: string | null;
  activeTab: InspectorTab;
  onChangeTab: (tab: InspectorTab) => void;
  onOpenBoard?: () => void;
  /** Where the provider of a worker is switched. */
  onOpenMembers?: () => void;
  steerDraft: string;
  onChangeSteerDraft: (v: string) => void;
  steerInputRef: RefObject<HTMLTextAreaElement | null>;
  /** The app bar already shows the worker's name (phone), so it is not repeated here. */
  titleInBar?: boolean;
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

function memberStateLabelKey(state: SwarmMemberState) {
  switch (state) {
    case 'working':
      return 'membersStateWorking' as const;
    case 'paused_quota':
      return 'membersStatePausedQuota' as const;
    case 'done':
      return 'membersStateDone' as const;
    case 'killed':
      return 'membersStateKilled' as const;
    default:
      return 'membersStateWaiting' as const;
  }
}

function moodForNode(node: SwarmNode): Mood {
  const mState = effectiveMemberState(node);
  if (mState === 'paused_quota') return 'tired';
  if (mState === 'killed') return 'idle';
  switch (node.stage) {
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
      return mState === 'working' ? 'working' : 'idle';
  }
}

export function WorkerInspector({
  swarmId,
  projectId,
  nodeKey,
  activeTab,
  onChangeTab,
  onOpenBoard,
  onOpenMembers,
  steerDraft,
  onChangeSteerDraft,
  steerInputRef,
  titleInBar = false,
}: WorkerInspectorProps) {
  const t = useT(swarmMsg);
  const baseId = useId();
  const node = useSwarmNode(swarmId, nodeKey);

  useEffect(() => {
    if (!node) return;
    if (effectiveWorkspaceMode(node) === 'inherit') return;
    if (
      node.stage === 'reviewing' ||
      node.stage === 'awaiting_merge' ||
      node.stage === 'done'
    ) {
      void swarmStore.prefetchNodeDiff(node.task_id);
    }
  }, [node?.task_id, node?.stage, node?.workspace_mode]);

  if (!node) {
    return (
      <div className="flex flex-1 items-center justify-center p-8 text-center text-sm leading-relaxed lb-text-muted">
        {t('inspectorSelectWorker')}
      </div>
    );
  }

  const wsMode = effectiveWorkspaceMode(node);
  const mState = effectiveMemberState(node);
  const mKind = effectiveMemberKind(node);
  const isInherit = wsMode === 'inherit';

  // Without quota a retry stops at the same place: the way out is another provider.
  const needsProvider = mState === 'paused_quota' && onOpenMembers !== undefined;
  const canRetry =
    !needsProvider && mState !== 'killed' && (node.stage === 'failed' || node.stage === 'blocked');
  const canStop =
    mState !== 'killed' &&
    (node.stage === 'queued' ||
      node.stage === 'coding' ||
      node.stage === 'verifying' ||
      node.stage === 'reviewing');

  const handleTabKeyDown = (e: React.KeyboardEvent<HTMLDivElement>) => {
    const order: InspectorTab[] = ['live', 'diff', 'pty'];
    const idx = order.indexOf(activeTab);
    if (idx < 0) return;
    let next = -1;
    if (e.key === 'ArrowRight') next = (idx + 1) % order.length;
    else if (e.key === 'ArrowLeft') next = (idx - 1 + order.length) % order.length;
    if (next >= 0) {
      e.preventDefault();
      onChangeTab(order[next]);
      document.getElementById(`${baseId}-tab-${order[next]}`)?.focus();
    }
  };

  const facts = (
    <p className="flex min-w-0 flex-wrap items-center gap-x-3.5 text-xs lb-text-muted">
      <span className="inline-flex items-center gap-2">
        <span aria-hidden="true" className="lb-dot" data-tone={memberTone(mState, node.stage)} />
        {!isInherit && mState !== 'killed' && mState !== 'paused_quota'
          ? t(stageLabelKey(node.stage))
          : t(memberStateLabelKey(mState))}
      </span>
      <span>{providerName(node.preferred_source, t('providerAuto'))}</span>
      {mKind === 'verifier' && <span>{t('membersKindVerifier')}</span>}
      {isInherit ? (
        <span>{t('membersWorkspaceInherit')}</span>
      ) : (
        activeTab !== 'diff' && (
          <span className="lb-code min-w-0 truncate lb-text-dim">nexus/{node.task_id}</span>
        )
      )}
    </p>
  );

  const actions = (
    <>
      {needsProvider && (
        <button type="button" onClick={onOpenMembers} className="lb-quiet-btn shrink-0">
          {t('membersSwitchModel')}
        </button>
      )}
      {canRetry && (
        <button
          type="button"
          onClick={() => void swarmStore.retryNode(swarmId, node.node_key)}
          className="lb-quiet-btn shrink-0"
        >
          <RetryIcon size={16} />
          <span>{t('inspectorRetry')}</span>
        </button>
      )}
      {canStop && (
        <button
          type="button"
          onClick={() => void swarmStore.cancelNode(swarmId, node.node_key)}
          aria-label={t('inspectorCancelWorker')}
          title={t('inspectorCancelWorker')}
          className="lb-icon-btn shrink-0 hover:!text-[var(--lb-danger)]"
        >
          <StopIcon size={18} />
        </button>
      )}
    </>
  );

  const tabs = (
    <div
      role="tablist"
      aria-label={node.title}
      onKeyDown={handleTabKeyDown}
      className="lb-tab-rail flex min-w-0 flex-1 items-center gap-5 overflow-x-auto"
    >
      {(
        [
          ['live', t('inspectorTabLive')],
          ['diff', t('inspectorTabDiff')],
          ['pty', t('inspectorTabPty')],
        ] as const
      ).map(([key, label]) => (
        <button
          key={key}
          id={`${baseId}-tab-${key}`}
          type="button"
          role="tab"
          aria-selected={activeTab === key}
          onClick={() => onChangeTab(key)}
          className="lb-tab-underline shrink-0 whitespace-nowrap"
        >
          {label}
        </button>
      ))}
    </div>
  );

  return (
    <section className="flex h-full min-h-0 flex-1 flex-col overflow-hidden">
      {titleInBar ? (
        // Name and state are in the bar above, so the phone gets one row here.
        <div className="flex shrink-0 items-center gap-2 border-b border-[var(--lb-border)] px-4">
          {tabs}
          {actions}
        </div>
      ) : (
        <div className="shrink-0 border-b border-[var(--lb-border)] px-4 pt-3 sm:px-5">
          <div className="flex items-center gap-3 pb-1.5">
            <Fellow
              archetype={safeArchetype(node.fellow)}
              mood={moodForNode(node)}
              size={32}
              className="shrink-0"
            />
            <div className="min-w-0 flex-1">
              <h2 className="truncate text-sm font-semibold lb-text">{node.title}</h2>
              {facts}
            </div>
            {actions}
          </div>
          {tabs}
        </div>
      )}

      <div
        role="tabpanel"
        aria-labelledby={`${baseId}-tab-live`}
        className={activeTab === 'live' ? 'flex min-h-0 flex-1 flex-col overflow-hidden' : 'hidden'}
      >
        {titleInBar && <div className="shrink-0 px-4 pt-4">{facts}</div>}
        <WorkerLiveTab
          swarmId={swarmId}
          projectId={projectId}
          node={node}
          steerDraft={steerDraft}
          onChangeSteerDraft={onChangeSteerDraft}
          steerInputRef={steerInputRef}
        />
      </div>

      <div
        role="tabpanel"
        aria-labelledby={`${baseId}-tab-diff`}
        className={activeTab === 'diff' ? 'flex min-h-0 flex-1 flex-col overflow-hidden' : 'hidden'}
      >
        <WorkerDiffTab
          key={node.task_id}
          swarmId={swarmId}
          projectId={projectId}
          node={node}
          onOpenLive={() => onChangeTab('live')}
          onOpenBoard={onOpenBoard}
          onRequestChange={(prefill) => {
            onChangeSteerDraft(prefill);
            onChangeTab('live');
            requestAnimationFrame(() => steerInputRef.current?.focus());
          }}
        />
      </div>

      {/* Lazy-load xterm.js on first PTY open; keep mounted across tab switches while active worker stays selected */}
      <div
        role="tabpanel"
        aria-labelledby={`${baseId}-tab-pty`}
        className={activeTab === 'pty' ? 'flex min-h-0 flex-1 flex-col overflow-hidden' : 'hidden'}
      >
        {isInherit ? (
          <div className="flex flex-1 items-center justify-center p-6">
            <div className="max-w-sm text-center">
              <EyeIcon size={24} className="mx-auto lb-text-dim" />
              <p className="mt-3 text-sm font-semibold lb-text">{t('diffInheritTitle')}</p>
              <p className="mt-1.5 text-sm leading-relaxed lb-text-muted">{t('ptyInheritNotice')}</p>
            </div>
          </div>
        ) : (
          <Suspense
            fallback={
              <div className="flex flex-1 items-center justify-center p-6 text-sm lb-text-muted">
                {t('ptyLoading')}
              </div>
            }
          >
            <WorkerPtyTab
              key={node.task_id}
              taskId={node.task_id}
              stage={node.stage}
              visible={activeTab === 'pty'}
            />
          </Suspense>
        )}
      </div>
    </section>
  );
}

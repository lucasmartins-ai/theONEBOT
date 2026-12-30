import { Suspense, lazy, useEffect, useId, type RefObject } from 'react';
import { RotateCcw, Square } from 'lucide-react';
import type { SwarmNodeStage } from '../../api/swarm';
import { Fellow } from '../../components/Fellow';
import { useT } from '../../i18n';
import { swarmMsg } from '../../i18n/messages/swarm';
import { swarmStore, useSwarmNode } from '../../live/swarmStore';
import type { Archetype, Mood } from '../../mascot/crew';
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
  steerDraft: string;
  onChangeSteerDraft: (v: string) => void;
  steerInputRef: RefObject<HTMLTextAreaElement | null>;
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

export function WorkerInspector({
  swarmId,
  projectId,
  nodeKey,
  activeTab,
  onChangeTab,
  steerDraft,
  onChangeSteerDraft,
  steerInputRef,
}: WorkerInspectorProps) {
  const t = useT(swarmMsg);
  const baseId = useId();
  const node = useSwarmNode(swarmId, nodeKey);

  useEffect(() => {
    if (!node) return;
    if (
      node.stage === 'reviewing' ||
      node.stage === 'awaiting_merge' ||
      node.stage === 'done'
    ) {
      void swarmStore.prefetchNodeDiff(node.task_id);
    }
  }, [node?.task_id, node?.stage]);

  if (!node) {
    return (
      <div className="flex flex-1 items-center justify-center p-8 text-center text-xs lb-text-dim">
        {t('inspectorSelectWorker')}
      </div>
    );
  }

  const canRetry = node.stage === 'failed' || node.stage === 'blocked';
  const canStop =
    node.stage === 'queued' ||
    node.stage === 'coding' ||
    node.stage === 'verifying' ||
    node.stage === 'reviewing';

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
    }
  };

  return (
    <section className="flex h-full min-h-0 flex-1 flex-col overflow-hidden bg-[var(--lb-surface)]">
      <div className="lb-header-surface shrink-0 border-b px-4 pt-3">
        <div className="flex flex-wrap items-center justify-between gap-2 pb-2.5">
          <div className="flex min-w-0 items-center gap-2.5">
            <Fellow
              archetype={safeArchetype(node.fellow)}
              mood={moodForStage(node.stage)}
              size={32}
              className="shrink-0"
            />
            <div className="min-w-0">
              <div className="flex items-center gap-2">
                <h3 className="truncate text-sm font-semibold lb-text">{node.title}</h3>
                <span className="font-mono text-2xs lb-text-accent">
                  {t(stageLabelKey(node.stage))}
                </span>
              </div>
              <p className="truncate font-mono text-2xs lb-text-dim">
                {node.node_key} · nexus/{node.task_id} · {node.preferred_source}
              </p>
            </div>
          </div>

          <div className="flex items-center gap-1.5">
            {canRetry && (
              <button
                type="button"
                onClick={() => void swarmStore.retryNode(swarmId, node.node_key)}
                className="neu-btn inline-flex items-center gap-1 rounded-[var(--lb-radius-btn)] px-2.5 py-1 font-mono text-2xs lb-text-accent"
              >
                <RotateCcw className="h-3 w-3" />
                <span>{t('inspectorRetry')}</span>
              </button>
            )}
            {canStop && (
              <button
                type="button"
                onClick={() => void swarmStore.cancelNode(swarmId, node.node_key)}
                className="neu-btn inline-flex items-center gap-1 rounded-[var(--lb-radius-btn)] px-2.5 py-1 font-mono text-2xs text-rose-300"
              >
                <Square className="h-3 w-3" />
                <span>{t('inspectorCancelWorker')}</span>
              </button>
            )}
          </div>
        </div>

        <div
          role="tablist"
          aria-label={node.title}
          onKeyDown={handleTabKeyDown}
          className="lb-tab-rail flex items-center gap-5 overflow-x-auto"
        >
          {(
            [
              ['live', t('inspectorTabLive'), 'L'],
              ['diff', t('inspectorTabDiff'), 'D'],
              ['pty', t('inspectorTabPty'), 'T'],
            ] as const
          ).map(([key, label, shortcut]) => (
            <button
              key={key}
              id={`${baseId}-tab-${key}`}
              type="button"
              role="tab"
              aria-selected={activeTab === key}
              onClick={() => onChangeTab(key)}
              className="lb-tab-underline shrink-0 whitespace-nowrap"
            >
              <span>{label}</span>
              <span className="hidden opacity-65 lg:inline">({shortcut})</span>
            </button>
          ))}
        </div>
      </div>

      <div
        role="tabpanel"
        aria-labelledby={`${baseId}-tab-live`}
        className={activeTab === 'live' ? 'flex min-h-0 flex-1 flex-col overflow-hidden' : 'hidden'}
      >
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
        <Suspense
          fallback={
            <div className="flex flex-1 items-center justify-center p-6 font-mono text-xs lb-text-dim">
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
      </div>
    </section>
  );
}

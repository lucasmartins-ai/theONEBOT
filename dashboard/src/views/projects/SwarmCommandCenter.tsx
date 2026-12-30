import { useEffect, useRef, useState } from 'react';
import { GitFork, Pause, Play, Plus, Sparkles, Square, Trash2 } from 'lucide-react';
import type { ProjectInfo } from '../../api/client';
import type { PlannedNodeInput, SwarmStatus } from '../../api/swarm';
import { swarmApi } from '../../api/swarm';
import { useT } from '../../i18n';
import { swarmMsg } from '../../i18n/messages/swarm';
import {
  swarmStore,
  useProjectSwarms,
  useSwarmError,
  useSwarmMeta,
  useSwarmNodeKeys,
  useSwarmNodes,
  useSwarmOverlaps,
} from '../../live/swarmStore';
import { SwarmGraph } from './SwarmGraph';
import { SwarmPlanEditor } from './SwarmPlanEditor';
import { WorkerInspector, type InspectorTab } from './WorkerInspector';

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
  const projectSwarms = useProjectSwarms(project.project_id);
  const activeSwarmId = selectedSwarmId ?? projectSwarms[0]?.swarm_id ?? null;

  const swarm = useSwarmMeta(activeSwarmId);
  const nodeKeys = useSwarmNodeKeys(activeSwarmId);
  const overlaps = useSwarmOverlaps(activeSwarmId);
  const error = useSwarmError(activeSwarmId);

  const [approving, setApproving] = useState(false);
  const [cleanupNotice, setCleanupNotice] = useState<string | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const [steerDraft, setSteerDraft] = useState('');
  const steerInputRef = useRef<HTMLTextAreaElement | null>(null);

  useEffect(() => {
    if (!activeSwarmId) return;
    void swarmStore.loadSwarm(activeSwarmId).catch(() => {});
  }, [activeSwarmId]);

  useEffect(() => {
    if (nodeKeys.length === 0) return;
    if (!selectedNodeKey || !nodeKeys.includes(selectedNodeKey)) {
      onSelectNode(nodeKeys[0]);
    }
  }, [nodeKeys, selectedNodeKey, onSelectNode]);

  // Read plan nodes from stable per-swarm store slice without hardcoded hook caps.
  const planNodes = useSwarmNodes(activeSwarmId);

  // Desktop keyboard triage shortcuts.
  useEffect(() => {
    if (!swarm || swarm.status === 'AWAITING_PLAN') return;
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
      if (key >= '1' && key <= '5') {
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
  }, [swarm, nodeKeys, selectedNodeKey, onSelectNode, onChangeInspectorTab]);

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
    setCleanupNotice(null);
    setActionError(null);
    try {
      const res = await swarmApi.cleanupWorktrees(swarm.swarm_id);
      setCleanupNotice(t('swarmCleanupDone', { n: res.cleaned_task_ids.length }));
      void swarmStore.loadSwarm(swarm.swarm_id).catch(() => {});
    } catch (err) {
      setActionError(err instanceof Error ? err.message : String(err));
    }
  };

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

  return (
    <div className="flex min-h-0 flex-1 flex-col overflow-hidden">
      <div className="flex flex-wrap items-center justify-between gap-2 border-b border-[var(--lb-border)] bg-[var(--lb-surface)] px-3 py-2 sm:px-5">
        <div className="flex min-w-0 w-full items-center gap-2 sm:w-auto sm:flex-none">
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
        </div>

        <div className="flex flex-wrap items-center gap-1.5">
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

      {(error || actionError) && (
        <div className="lb-badge-err border-b px-4 py-2 text-xs">{actionError || error}</div>
      )}
      {cleanupNotice && (
        <div className="lb-badge-ok border-b px-4 py-1.5 font-mono text-2xs">{cleanupNotice}</div>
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
          <div className="lb-swarm-split">
            <SwarmGraph
              swarmId={swarm.swarm_id}
              selectedNodeKey={selectedNodeKey}
              onSelectNode={onSelectNode}
            />
            <WorkerInspector
              swarmId={swarm.swarm_id}
              projectId={project.project_id}
              nodeKey={selectedNodeKey}
              activeTab={inspectorTab}
              onChangeTab={onChangeInspectorTab}
              steerDraft={steerDraft}
              onChangeSteerDraft={setSteerDraft}
              steerInputRef={steerInputRef}
            />
          </div>
        </div>
      )}

      {swarm.status !== 'AWAITING_PLAN' && (
        <div className="hidden lg:flex items-center justify-end border-t border-[var(--lb-border)] bg-[var(--lb-surface)] px-4 py-1 font-mono text-2xs lb-text-dim">
          {t('shortcutsHint')}
        </div>
      )}
    </div>
  );
}

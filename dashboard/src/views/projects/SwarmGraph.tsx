import { useEffect, useMemo, useState } from 'react';
import { GitBranch, Wrench } from 'lucide-react';
import type { SwarmNodeStage, SwarmStatus } from '../../api/swarm';
import { Fellow } from '../../components/Fellow';
import { useT } from '../../i18n';
import { swarmMsg } from '../../i18n/messages/swarm';
import {
  useSwarmMeta,
  useSwarmNode,
  useSwarmNodeKeys,
  useSwarmNodeLive,
  useSwarmNodes,
} from '../../live/swarmStore';
import type { Archetype, Mood } from '../../mascot/crew';
import { formatElapsed } from '../../components/AgentWatch';
import {
  computeSwarmLayout,
  type SwarmNodePosition,
} from './swarmLayout';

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

interface SwarmGraphProps {
  swarmId: string;
  selectedNodeKey: string | null;
  onSelectNode: (nodeKey: string) => void;
}

const VALID_ARCHETYPES = new Set<Archetype>(['pip', 'sage', 'grak', 'wren', 'rook', 'nib']);

function safeArchetype(raw?: string | null): Archetype {
  if (raw && VALID_ARCHETYPES.has(raw as Archetype)) return raw as Archetype;
  return 'sage';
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

function stageDotColor(stage: SwarmNodeStage): string {
  switch (stage) {
    case 'coding':
      return 'bg-[color:var(--lb-accent)] animate-pulse';
    case 'verifying':
    case 'reviewing':
      return 'bg-sky-400 animate-pulse';
    case 'awaiting_merge':
      return 'bg-emerald-400';
    case 'done':
      return 'bg-emerald-400';
    case 'blocked':
      return 'bg-amber-400';
    case 'failed':
      return 'bg-rose-400';
    default:
      return 'bg-[var(--lb-text-dim)]';
  }
}

const TRAIL_STEPS = ['coding', 'verifying', 'reviewing', 'merge'] as const;

function trailState(
  nodeStage: SwarmNodeStage,
  step: (typeof TRAIL_STEPS)[number],
): 'done' | 'active' | 'pending' | 'err' {
  const rank: Record<SwarmNodeStage, number> = {
    queued: 0,
    coding: 1,
    verifying: 2,
    reviewing: 3,
    awaiting_merge: 4,
    done: 5,
    blocked: -1,
    failed: -2,
  };
  const stepRank: Record<(typeof TRAIL_STEPS)[number], number> = {
    coding: 1,
    verifying: 2,
    reviewing: 3,
    merge: 4,
  };
  const r = rank[nodeStage];
  const sr = stepRank[step];
  if (r < 0) {
    return sr === 1 ? 'err' : 'pending';
  }
  if (r > sr) return 'done';
  if (r === sr) return 'active';
  return 'pending';
}

function SwarmNodeCard({
  swarmId,
  nodeKey,
  pos,
  index,
  nowSec,
  selected,
  onSelect,
}: {
  swarmId: string;
  nodeKey: string;
  pos: SwarmNodePosition;
  index: number;
  nowSec: number;
  selected: boolean;
  onSelect: () => void;
}) {
  const t = useT(swarmMsg);
  const node = useSwarmNode(swarmId, nodeKey);
  const live = useSwarmNodeLive(node?.task_id ?? null);

  if (!node) return null;

  const lastStep = live.steps.at(-1);
  const toolLine = lastStep
    ? `${lastStep.tool}${lastStep.target ? ` · ${lastStep.target}` : ''}`
    : live.turn?.text
      ? live.turn.text.trim().slice(-80)
      : node.owned_paths.length > 0
        ? node.owned_paths.join(', ')
        : `nexus/${node.task_id}`;

  const elapsedSec = Math.max(
    0,
    (node.stage === 'done' || node.stage === 'failed'
      ? node.updated_at
      : nowSec) - node.created_at,
  );

  const stageLabels: Record<(typeof TRAIL_STEPS)[number], string> = {
    coding: t('stageCoding'),
    verifying: t('stageVerifying'),
    reviewing: t('stageReviewing'),
    merge: t('stageAwaitingMerge'),
  };

  return (
    <button
      type="button"
      onClick={onSelect}
      style={{
        left: pos.x,
        top: pos.y,
        width: pos.width,
        height: pos.height,
      }}
      className={`absolute flex flex-col justify-between rounded-[var(--lb-radius-card)] p-2.5 text-left transition ${
        selected
          ? 'neu-active border-[color:var(--lb-accent)]/70'
          : 'neu-card hover:border-[var(--lb-border-strong)]'
      }`}
    >
      <div className="flex items-start gap-2">
        <Fellow
          archetype={safeArchetype(node.fellow)}
          mood={moodForStage(node.stage)}
          size={34}
          className="shrink-0"
        />
        <div className="min-w-0 flex-1">
          <div className="flex items-center justify-between gap-1.5">
            <span className="truncate text-xs font-semibold lb-text">{node.title}</span>
            <span className="shrink-0 font-mono text-2xs lb-text-dim tabular-nums">
              {formatElapsed(elapsedSec)} · #{index + 1}
            </span>
          </div>
          <div className="mt-0.5 flex items-center gap-1.5 font-mono text-2xs lb-text-muted">
            <span className={`h-1.5 w-1.5 shrink-0 rounded-full ${stageDotColor(node.stage)}`} />
            <GitBranch className="h-2.5 w-2.5 shrink-0" />
            <span className="truncate">
              {node.node_key} · {node.preferred_source}
            </span>
          </div>
        </div>
      </div>

      <p className="truncate font-mono text-2xs lb-text-dim" title={toolLine}>
        <Wrench className="mr-1 inline h-2.5 w-2.5 align-[-1px]" />
        {toolLine}
      </p>

      <div className="flex items-center justify-between gap-1 overflow-hidden border-t border-[var(--lb-border)] pt-1.5 font-mono text-[10px]">
        <div className="flex min-w-0 items-center gap-1.5">
          {TRAIL_STEPS.map((step) => {
            const st = trailState(node.stage, step);
            const dotCls =
              st === 'done'
                ? 'bg-emerald-400'
                : st === 'active'
                  ? 'bg-[color:var(--lb-accent)]'
                  : st === 'err'
                    ? 'bg-rose-400'
                    : 'bg-[var(--lb-border-strong)]';
            const textCls =
              st === 'done'
                ? 'text-emerald-300'
                : st === 'active'
                  ? 'lb-text-accent font-semibold'
                  : st === 'err'
                    ? 'text-rose-300'
                    : 'lb-text-dim';
            return (
              <span key={step} className={`inline-flex shrink-0 items-center gap-0.5 ${textCls}`}>
                <span className={`h-1.5 w-1.5 shrink-0 rounded-full ${dotCls}`} aria-hidden="true" />
                <span>{stageLabels[step]}</span>
              </span>
            );
          })}
        </div>
      </div>
    </button>
  );
}

function NarrowWorkerRailItem({
  swarmId,
  nodeKey,
  selected,
  onSelect,
}: {
  swarmId: string;
  nodeKey: string;
  selected: boolean;
  onSelect: () => void;
}) {
  const t = useT(swarmMsg);
  const node = useSwarmNode(swarmId, nodeKey);
  if (!node) return null;
  const needsAttention =
    node.stage === 'awaiting_merge' || node.stage === 'blocked' || node.stage === 'failed';

  return (
    <button
      type="button"
      onClick={onSelect}
      className={`flex shrink-0 items-center gap-2 rounded-[var(--lb-radius-btn)] px-2 py-1 text-left transition ${
        selected ? 'neu-active border-[color:var(--lb-accent)]/60' : 'neu-card'
      }`}
    >
      <Fellow archetype={safeArchetype(node.fellow)} mood={moodForStage(node.stage)} size={22} />
      <div className="min-w-0 max-w-[132px]">
        <p className="truncate text-xs font-medium lb-text">{node.title}</p>
        <div className="flex items-center gap-1 font-mono text-2xs lb-text-dim">
          <span className={`h-1.5 w-1.5 shrink-0 rounded-full ${stageDotColor(node.stage)}`} />
          <span className={`truncate ${needsAttention ? 'lb-text-accent font-semibold' : ''}`}>
            {t(stageLabelKey(node.stage))}
          </span>
        </div>
      </div>
    </button>
  );
}

function SwarmGraphCanvas({
  swarmId,
  nodeKeys,
  selectedNodeKey,
  onSelectNode,
}: {
  swarmId: string;
  nodeKeys: readonly string[];
  selectedNodeKey: string | null;
  onSelectNode: (nodeKey: string) => void;
}) {
  const t = useT(swarmMsg);
  const swarm = useSwarmMeta(swarmId);
  const nodes = useSwarmNodes(swarmId);
  const [nowSec, setNowSec] = useState(() => Math.floor(Date.now() / 1000));

  useEffect(() => {
    if (swarm?.status !== 'RUNNING') return;
    setNowSec(Math.floor(Date.now() / 1000));
    const timer = window.setInterval(() => {
      setNowSec(Math.floor(Date.now() / 1000));
    }, 15_000);
    return () => window.clearInterval(timer);
  }, [swarm?.status]);

  const layout = useMemo(() => computeSwarmLayout(nodes), [nodes]);
  const coordMood: Mood =
    swarm?.status === 'RUNNING'
      ? 'working'
      : swarm?.status === 'DONE'
        ? 'done'
        : swarm?.status === 'FAILED'
          ? 'error'
          : 'idle';

  return (
    <>
      <div className="lb-swarm-rail border-b border-[var(--lb-border)] bg-[var(--lb-surface)] px-3 py-2">
        <div className="lb-tab-rail flex flex-nowrap items-center gap-2 overflow-x-auto">
          {nodeKeys.map((key) => (
            <NarrowWorkerRailItem
              key={key}
              swarmId={swarmId}
              nodeKey={key}
              selected={key === selectedNodeKey}
              onSelect={() => onSelectNode(key)}
            />
          ))}
        </div>
      </div>

      <div className="lb-swarm-canvas h-full min-h-0 overflow-auto border-r border-[var(--lb-border)] bg-[var(--lb-well)] p-2">
        <div
          className="relative"
          style={{ width: layout.width, height: layout.height, minWidth: '100%' }}
        >
          <svg
            width={layout.width}
            height={layout.height}
            viewBox={`0 0 ${layout.width} ${layout.height}`}
            className="pointer-events-none absolute inset-0"
            aria-hidden="true"
          >
            {layout.edges.map((edge) => (
              <path
                key={edge.id}
                d={edge.d}
                className={edge.active ? 'lb-swarm-edge-active' : 'lb-swarm-edge'}
              />
            ))}
          </svg>

          <div
            style={{
              left: layout.coordinator.x,
              top: layout.coordinator.y,
              width: layout.coordinator.width,
              height: layout.coordinator.height,
            }}
            className="neu-panel absolute flex items-center gap-2 rounded-[var(--lb-radius-card)] p-2"
          >
            <Fellow archetype="pip" mood={coordMood} size={32} className="shrink-0" />
            <div className="min-w-0">
              <p className="truncate text-xs font-semibold lb-text">{t('swarmCoordinator')}</p>
              <p className="truncate font-mono text-2xs lb-text-dim">
                {swarm ? t(statusLabelKey(swarm.status)) : ''}
              </p>
            </div>
          </div>

          {layout.orderedKeys.map((key, idx) => {
            const pos = layout.positions[key];
            if (!pos) return null;
            return (
              <SwarmNodeCard
                key={key}
                swarmId={swarmId}
                nodeKey={key}
                pos={pos}
                index={idx}
                nowSec={nowSec}
                selected={key === selectedNodeKey}
                onSelect={() => onSelectNode(key)}
              />
            );
          })}
        </div>
      </div>
    </>
  );
}

export function SwarmGraph({ swarmId, selectedNodeKey, onSelectNode }: SwarmGraphProps) {
  const nodeKeys = useSwarmNodeKeys(swarmId);
  return (
    <SwarmGraphCanvas
      swarmId={swarmId}
      nodeKeys={nodeKeys}
      selectedNodeKey={selectedNodeKey}
      onSelectNode={onSelectNode}
    />
  );
}

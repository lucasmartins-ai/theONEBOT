import { useEffect, useMemo, useRef, useState } from 'react';
import {
  ChevronLeft,
  ChevronRight,
  Eye,
  GitBranch,
  Maximize2,
  Pause,
  Play,
  Radio,
  Wrench,
  ZoomIn,
} from 'lucide-react';
import type { SwarmMemberState, SwarmNode, SwarmNodeStage, SwarmStatus } from '../../api/swarm';
import { Fellow } from '../../components/Fellow';
import { formatElapsed } from '../../components/AgentWatch';
import { useT } from '../../i18n';
import { swarmMsg } from '../../i18n/messages/swarm';
import {
  effectiveMemberState,
  effectiveWorkspaceMode,
  useSwarmMessages,
  useSwarmMeta,
  useSwarmNode,
  useSwarmNodeLive,
  useSwarmNodes,
} from '../../live/swarmStore';
import type { Archetype, Mood } from '../../mascot/crew';
import { computeSwarmLayout, type SwarmNodePosition } from './swarmLayout';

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

function nodeDotColor(node: SwarmNode): string {
  const mState = effectiveMemberState(node);
  if (mState === 'paused_quota') return 'bg-amber-400';
  if (mState === 'killed') return 'bg-[var(--lb-text-dim)]';
  if (mState === 'done') return 'bg-emerald-400';
  if (mState === 'waiting') {
    if (node.stage === 'failed') return 'bg-rose-400';
    if (node.stage === 'awaiting_merge') return 'bg-emerald-400';
    return 'bg-sky-400';
  }
  switch (node.stage) {
    case 'coding':
      return 'bg-[color:var(--lb-accent)] animate-pulse';
    case 'verifying':
    case 'reviewing':
      return 'bg-sky-400 animate-pulse';
    case 'awaiting_merge':
    case 'done':
      return 'bg-emerald-400';
    case 'blocked':
      return 'bg-amber-400';
    case 'failed':
      return 'bg-rose-400';
    default:
      return 'bg-[color:var(--lb-accent)] animate-pulse';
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
  compact,
  swarmFinished,
  nowSec,
  selected,
  highlighted,
  onSelect,
}: {
  swarmId: string;
  nodeKey: string;
  pos: SwarmNodePosition;
  compact: boolean;
  swarmFinished: boolean;
  nowSec: number;
  selected: boolean;
  highlighted: boolean;
  onSelect: () => void;
}) {
  const t = useT(swarmMsg);
  const node = useSwarmNode(swarmId, nodeKey);
  const live = useSwarmNodeLive(node?.task_id ?? null);

  if (!node) return null;

  const rawState = effectiveMemberState(node);
  const mState: SwarmMemberState =
    swarmFinished && rawState !== 'killed' && node.stage === 'done' ? 'done' : rawState;
  const wsMode = effectiveWorkspaceMode(node);
  const isInherit = wsMode === 'inherit';

  const lastStep = live.steps.at(-1);
  const toolLine = lastStep
    ? `${lastStep.tool}${lastStep.target ? ` · ${lastStep.target}` : ''}`
    : live.turn?.text
      ? live.turn.text.trim().slice(-80)
      : node.owned_paths.length > 0
        ? node.owned_paths.join(', ')
        : isInherit
          ? node.objective
          : `nexus/${node.task_id}`;

  const elapsedSec = Math.max(
    0,
    (node.stage === 'done' || node.stage === 'failed' || mState === 'killed'
      ? node.updated_at
      : nowSec) - node.created_at,
  );

  const stageLabels: Record<(typeof TRAIL_STEPS)[number], string> = {
    coding: t('stageCoding'),
    verifying: t('stageVerifying'),
    reviewing: t('stageReviewing'),
    merge: t('stageAwaitingMerge'),
  };

  const stateBadgeText =
    isInherit ||
    mState === 'waiting' ||
    mState === 'paused_quota' ||
    mState === 'killed' ||
    mState === 'done'
      ? t(memberStateLabelKey(mState))
      : t(stageLabelKey(node.stage));

  const cardRing = selected
    ? 'neu-active z-10 bg-[var(--lb-surface-hi)] [background-image:none] border-[color:var(--lb-accent)]/75'
    : highlighted
      ? 'neu-card z-10 bg-[var(--lb-surface)] [background-image:none] border-[color:var(--lb-accent)]/60'
      : 'neu-card z-10 bg-[var(--lb-surface)] [background-image:none] hover:border-[var(--lb-border-strong)]';

  if (compact) {
    return (
      <button
        type="button"
        data-testid="swarm-graph-node"
        data-node-key={node.node_key}
        onClick={onSelect}
        style={{
          left: pos.x,
          top: pos.y,
          width: pos.width,
          height: pos.height,
        }}
        className={`absolute flex flex-col justify-between rounded-[var(--lb-radius-card)] p-2 text-left transition ${cardRing} ${
          mState === 'killed' ? 'opacity-65' : ''
        }`}
      >
        <div className="flex items-start gap-1.5">
          <Fellow
            archetype={safeArchetype(node.fellow)}
            mood={moodForNode(node)}
            size={26}
            className="shrink-0"
          />
          <div className="min-w-0 flex-1">
            <div className="flex items-center justify-between gap-1">
              <span className="truncate text-[11px] font-semibold leading-tight lb-text">
                {node.title}
              </span>
              {isInherit ? (
                <Eye
                  className="h-2.5 w-2.5 shrink-0 lb-text-accent"
                  aria-label={t('membersWorkspaceInherit')}
                />
              ) : (
                <GitBranch
                  className="h-2.5 w-2.5 shrink-0 lb-text-accent"
                  aria-label={t('membersWorkspaceWorktree')}
                />
              )}
            </div>
            <p className="mt-0.5 truncate font-mono text-[10px] lb-text-muted">
              @{node.node_key} · {node.preferred_source}
            </p>
          </div>
        </div>

        <div className="flex items-center justify-between gap-1 border-t border-[var(--lb-border)] pt-1 font-mono text-[10px]">
          <span className="inline-flex min-w-0 items-center gap-1 lb-text-muted">
            <span className={`h-1.5 w-1.5 shrink-0 rounded-full ${nodeDotColor(node)}`} />
            <span className="truncate">{stateBadgeText}</span>
          </span>
          <span className="shrink-0 lb-text-dim tabular-nums">{formatElapsed(elapsedSec)}</span>
        </div>
      </button>
    );
  }

  return (
    <button
      type="button"
      data-testid="swarm-graph-node"
      data-node-key={node.node_key}
      onClick={onSelect}
      style={{
        left: pos.x,
        top: pos.y,
        width: pos.width,
        height: pos.height,
      }}
      className={`absolute flex flex-col justify-between rounded-[var(--lb-radius-card)] p-2 text-left transition ${cardRing} ${
        mState === 'killed' ? 'opacity-65' : ''
      }`}
    >
      <div className="flex items-start gap-1.5">
        <Fellow
          archetype={safeArchetype(node.fellow)}
          mood={moodForNode(node)}
          size={28}
          className="shrink-0"
        />
        <div className="min-w-0 flex-1">
          <div className="flex items-center justify-between gap-1">
            <span className="truncate text-[11px] font-semibold leading-tight lb-text">
              {node.title}
            </span>
            <span className="shrink-0 font-mono text-[10px] lb-text-dim tabular-nums">
              {formatElapsed(elapsedSec)}
            </span>
          </div>
          <div className="mt-0.5 flex items-center gap-1 font-mono text-[10px] lb-text-muted">
            <span className={`h-1.5 w-1.5 shrink-0 rounded-full ${nodeDotColor(node)}`} />
            {isInherit ? (
              <Eye className="h-2.5 w-2.5 shrink-0 lb-text-accent" />
            ) : (
              <GitBranch className="h-2.5 w-2.5 shrink-0 lb-text-accent" />
            )}
            <span className="truncate">
              @{node.node_key} · {node.preferred_source}
            </span>
          </div>
        </div>
      </div>

      <p className="truncate font-mono text-[10px] lb-text-dim" title={toolLine}>
        <Wrench className="mr-1 inline h-2.5 w-2.5 align-[-1px]" />
        {toolLine}
      </p>

      <div className="flex items-center justify-between gap-1 overflow-hidden border-t border-[var(--lb-border)] pt-1 font-mono text-[9px]">
        {isInherit ? (
          <div className="flex min-w-0 flex-1 items-center justify-between gap-1.5">
            <span className="truncate lb-text-muted">{t('membersWorkspaceInherit')}</span>
            <span className="shrink-0 font-semibold lb-text-accent">{stateBadgeText}</span>
          </div>
        ) : (
          <div className="flex min-w-0 items-center gap-1">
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
                  <span
                    className={`h-1.5 w-1.5 shrink-0 rounded-full ${dotCls}`}
                    aria-hidden="true"
                  />
                  <span>{stageLabels[step]}</span>
                </span>
              );
            })}
          </div>
        )}
      </div>
    </button>
  );
}

export function SwarmGraph({ swarmId, selectedNodeKey, onSelectNode }: SwarmGraphProps) {
  const t = useT(swarmMsg);
  const swarm = useSwarmMeta(swarmId);
  const nodes = useSwarmNodes(swarmId);
  const messages = useSwarmMessages(swarmId);

  const [nowSec, setNowSec] = useState(() => Math.floor(Date.now() / 1000));
  const [replaySeq, setReplaySeq] = useState<number | null>(null);
  const [playing, setPlaying] = useState(false);
  const [fitToPane, setFitToPane] = useState(true);
  const [canvasSize, setCanvasSize] = useState({ width: 0, height: 0 });
  const canvasRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    const el = canvasRef.current;
    if (!el) return;
    const sync = () => setCanvasSize({ width: el.clientWidth, height: el.clientHeight });
    sync();
    if (typeof ResizeObserver !== 'function') return;
    const ro = new ResizeObserver(sync);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  useEffect(() => {
    setReplaySeq(null);
    setPlaying(false);
  }, [swarmId]);

  useEffect(() => {
    if (swarm?.status !== 'RUNNING') return;
    setNowSec(Math.floor(Date.now() / 1000));
    const timer = window.setInterval(() => {
      setNowSec(Math.floor(Date.now() / 1000));
    }, 15_000);
    return () => window.clearInterval(timer);
  }, [swarm?.status]);

  const indexedMessages = useMemo(() => {
    const decorated = messages.map((msg, idx) => ({
      msg,
      idx,
      rawSeq: msg.seq && msg.seq > 0 ? msg.seq : 0,
    }));
    decorated.sort((a, b) => {
      if (a.rawSeq !== b.rawSeq) return a.rawSeq - b.rawSeq;
      if (a.msg.created_at !== b.msg.created_at) return a.msg.created_at - b.msg.created_at;
      return a.idx - b.idx;
    });
    return decorated.map((item, idx) => ({
      msg: item.msg,
      seq: item.rawSeq > 0 ? item.rawSeq : idx + 1,
    }));
  }, [messages]);

  const maxSeq = useMemo(
    () => indexedMessages.reduce((max, item) => Math.max(max, item.seq), 0),
    [indexedMessages],
  );

  useEffect(() => {
    if (!playing) return;
    if (maxSeq <= 0) {
      setPlaying(false);
      return;
    }
    const timer = window.setInterval(() => {
      setReplaySeq((prev) => {
        const cur = prev ?? 0;
        if (cur >= maxSeq) {
          setPlaying(false);
          return null;
        }
        return cur + 1;
      });
    }, 1100);
    return () => window.clearInterval(timer);
  }, [playing, maxSeq]);

  const layout = useMemo(
    () => computeSwarmLayout(nodes, messages, replaySeq ?? undefined),
    [nodes, messages, replaySeq],
  );

  const activePost = useMemo(() => {
    if (replaySeq === null || indexedMessages.length === 0) return null;
    for (let i = indexedMessages.length - 1; i >= 0; i -= 1) {
      if (indexedMessages[i].seq <= replaySeq) return indexedMessages[i];
    }
    return indexedMessages[0];
  }, [replaySeq, indexedMessages]);

  const highlightedKeys = useMemo(() => {
    const set = new Set<string>();
    for (const edge of layout.interactionEdges) {
      if (edge.active) {
        set.add(edge.from);
        set.add(edge.to);
      }
    }
    return set;
  }, [layout.interactionEdges]);

  const coordMood: Mood =
    swarm?.status === 'RUNNING'
      ? 'working'
      : swarm?.status === 'DONE'
        ? 'done'
        : swarm?.status === 'FAILED'
          ? 'error'
          : 'idle';

  const isLive = replaySeq === null;
  const currentStep = replaySeq ?? layout.maxMessageSeq;
  const usableWidth = Math.max(0, canvasSize.width - 16);
  const usableHeight = Math.max(0, canvasSize.height - 16);
  const widthRatio = usableWidth > 0 && layout.width > 0 ? usableWidth / layout.width : 1;
  const heightRatio = usableHeight > 0 && layout.height > 0 ? usableHeight / layout.height : 1;
  const rawFitScale = Math.min(1, widthRatio, heightRatio);
  const needsFit = rawFitScale < 0.995;
  const graphScale = fitToPane && needsFit ? Math.max(0.74, rawFitScale) : 1;
  const scaledWidth = Math.ceil(layout.width * graphScale);
  const scaledHeight = Math.ceil(layout.height * graphScale);

  const stepPrev = () => {
    if (maxSeq <= 0) return;
    setPlaying(false);
    setReplaySeq((prev) => {
      if (prev === null) return Math.max(1, maxSeq - 1);
      return Math.max(1, prev - 1);
    });
  };

  const stepNext = () => {
    if (maxSeq <= 0) return;
    setPlaying(false);
    setReplaySeq((prev) => {
      if (prev === null) return null;
      if (prev + 1 >= maxSeq) return null;
      return prev + 1;
    });
  };

  const togglePlay = () => {
    if (maxSeq <= 0) return;
    if (playing) {
      setPlaying(false);
      return;
    }
    if (replaySeq === null || replaySeq >= maxSeq) {
      setReplaySeq(1);
    }
    setPlaying(true);
  };

  const goLive = () => {
    setPlaying(false);
    setReplaySeq(null);
  };

  return (
    <div className="flex min-h-0 flex-1 flex-col overflow-hidden bg-[var(--lb-well)]">
      {/* Compact Replay Bar */}
      {maxSeq > 0 ? (
        <div className="shrink-0 border-b border-[var(--lb-border)] bg-[var(--lb-surface)] px-3 py-2">
          <div className="flex flex-wrap items-center gap-1.5">
            <span className="font-mono text-2xs font-semibold uppercase tracking-[0.06em] lb-text-dim">
              {t('graphReplayLabel')}
            </span>

            <div className="inline-flex items-center gap-1">
              <button
                type="button"
                data-testid="swarm-replay-prev"
                aria-label={t('graphReplayPrev')}
                title={t('graphReplayPrev')}
                onClick={stepPrev}
                disabled={!isLive && currentStep <= 1}
                className="neu-btn inline-flex h-7 w-7 items-center justify-center rounded-[var(--lb-radius-btn)] lb-text disabled:opacity-40"
              >
                <ChevronLeft className="h-3.5 w-3.5" />
              </button>

              <button
                type="button"
                data-testid="swarm-replay-play"
                aria-label={playing ? t('graphReplayPause') : t('graphReplayPlay')}
                title={playing ? t('graphReplayPause') : t('graphReplayPlay')}
                onClick={togglePlay}
                className={`inline-flex h-7 w-7 items-center justify-center rounded-[var(--lb-radius-btn)] ${
                  playing ? 'neu-active lb-text-accent' : 'neu-btn lb-text'
                }`}
              >
                {playing ? <Pause className="h-3.5 w-3.5" /> : <Play className="h-3.5 w-3.5" />}
              </button>

              <button
                type="button"
                data-testid="swarm-replay-next"
                aria-label={t('graphReplayNext')}
                title={t('graphReplayNext')}
                onClick={stepNext}
                disabled={isLive}
                className="neu-btn inline-flex h-7 w-7 items-center justify-center rounded-[var(--lb-radius-btn)] lb-text disabled:opacity-40"
              >
                <ChevronRight className="h-3.5 w-3.5" />
              </button>
            </div>

            <input
              type="range"
              aria-label={t('graphReplayLabel')}
              min={1}
              max={Math.max(1, maxSeq)}
              value={Math.max(1, currentStep)}
              onChange={(e) => {
                const v = Number(e.target.value);
                setPlaying(false);
                setReplaySeq(v >= maxSeq ? null : v);
              }}
              className="h-1.5 min-w-[76px] flex-1 cursor-pointer accent-[color:var(--lb-accent)]"
            />

            <span className="shrink-0 font-mono text-2xs lb-text-muted tabular-nums">
              {t('graphReplayStep', { current: currentStep, total: maxSeq })}
            </span>

            <button
              type="button"
              data-testid="swarm-replay-live"
              aria-pressed={isLive}
              onClick={goLive}
              className={`inline-flex shrink-0 items-center gap-1 rounded-[var(--lb-radius-btn)] px-2 py-1 font-mono text-2xs transition ${
                isLive ? 'neu-active lb-text-accent font-semibold' : 'neu-btn lb-text-muted'
              }`}
            >
              <Radio className="h-3 w-3" />
              <span>{t('graphReplayLive')}</span>
            </button>
          </div>

          {activePost && (
            <p className="mt-1.5 truncate rounded-[var(--lb-radius-btn)] border border-[color:var(--lb-accent)]/30 bg-[var(--lb-well)] px-2 py-1 font-mono text-2xs lb-text">
              <span className="lb-text-accent font-semibold">#{activePost.seq}</span>{' '}
              <span className="font-semibold">
                {activePost.msg.from_node.toLowerCase() === 'coordinator' ||
                activePost.msg.from_node.toLowerCase() === 'regent'
                  ? t('swarmCoordinator')
                  : activePost.msg.from_node.toLowerCase() === 'monitor'
                    ? t('membersKindMonitor')
                    : activePost.msg.from_node.toLowerCase() === 'user'
                      ? t('boardSenderYou')
                      : activePost.msg.from_node}
              </span>
              <span className="lb-text-dim"> → </span>
              <span className="lb-text-accent">@{activePost.msg.to_node}</span>
              <span className="lb-text-dim">: </span>
              <span className="lb-text-muted">{activePost.msg.body}</span>
            </p>
          )}
        </div>
      ) : (
        <div className="shrink-0 border-b border-[var(--lb-border)] bg-[var(--lb-surface)] px-3 py-1.5 font-mono text-2xs lb-text-dim">
          {t('graphEmptyReplay')}
        </div>
      )}

      {/* Scrollable / Fit-to-Pane Graph Canvas */}
      <div ref={canvasRef} className="lb-swarm-canvas min-h-0 flex-1 overflow-auto p-2">
        <div
          className="relative mx-auto"
          style={{
            width: scaledWidth,
            height: scaledHeight,
          }}
        >
          <div
            className="relative"
            style={{
              width: layout.width,
              height: layout.height,
              transform: graphScale < 1 ? `scale(${graphScale})` : undefined,
              transformOrigin: 'top left',
            }}
          >
            <svg
              width={layout.width}
              height={layout.height}
              viewBox={`0 0 ${layout.width} ${layout.height}`}
              className="pointer-events-none absolute inset-0 z-0"
              aria-hidden="true"
            >
              {/* Subtle DAG Dependency Edges */}
              {layout.edges.map((edge) => (
                <path
                  key={edge.id}
                  d={edge.d}
                  className={edge.active ? 'lb-swarm-edge-active' : 'lb-swarm-edge'}
                />
              ))}

              {/* @mention Interaction Edges */}
              {layout.interactionEdges.map((edge) => {
                const strokeW = Math.min(3.75, 1.4 + edge.count * 0.5);
                return (
                  <g key={`ix-${edge.id}`}>
                    <path
                      data-testid="swarm-graph-interaction-edge"
                      d={edge.d}
                      strokeWidth={strokeW}
                      className={
                        edge.active
                          ? 'lb-swarm-interaction-edge-active'
                          : 'lb-swarm-interaction-edge'
                      }
                    />
                    <rect
                      x={edge.labelX - 9}
                      y={edge.labelY - 8}
                      width={18}
                      height={15}
                      rx={4}
                      className={
                        edge.active
                          ? 'fill-[var(--lb-accent)] stroke-[var(--lb-accent)]'
                          : 'fill-[var(--lb-surface-hi)] stroke-[var(--lb-border-strong)]'
                      }
                      strokeWidth={1}
                    />
                    <text
                      x={edge.labelX}
                      y={edge.labelY + 3}
                      textAnchor="middle"
                      className={
                        edge.active
                          ? 'fill-[var(--lb-accent-ink)] font-mono text-[9px] font-bold'
                          : 'fill-[var(--lb-text)] font-mono text-[9px] font-semibold'
                      }
                    >
                      {edge.count}
                    </text>
                  </g>
                );
              })}
            </svg>

            {/* Coordinator Box */}
            <div
              style={{
                left: layout.coordinator.x,
                top: layout.coordinator.y,
                width: layout.coordinator.width,
                height: layout.coordinator.height,
              }}
              className={`neu-panel absolute z-10 flex items-center gap-2 rounded-[var(--lb-radius-card)] bg-[var(--lb-surface)] [background-image:none] p-2 ${
                highlightedKeys.has('__coordinator__')
                  ? 'border-[color:var(--lb-accent)]/65'
                  : ''
              }`}
            >
              <Fellow archetype="pip" mood={coordMood} size={28} className="shrink-0" />
              <div className="min-w-0">
                <p className="truncate text-xs font-semibold lb-text">{t('swarmCoordinator')}</p>
                <p className="truncate font-mono text-2xs lb-text-dim">
                  {swarm ? t(statusLabelKey(swarm.status)) : ''}
                </p>
              </div>
            </div>

            {/* Worker Node Cards */}
            {layout.orderedKeys.map((key) => {
              const pos = layout.positions[key];
              if (!pos) return null;
              return (
                <SwarmNodeCard
                  key={key}
                  swarmId={swarmId}
                  nodeKey={key}
                  pos={pos}
                  compact={layout.compact}
                  swarmFinished={swarm?.status === 'DONE' || swarm?.status === 'CANCELLED'}
                  nowSec={nowSec}
                  selected={key === selectedNodeKey}
                  highlighted={highlightedKeys.has(key)}
                  onSelect={() => onSelectNode(key)}
                />
              );
            })}
          </div>
        </div>
      </div>

      {/* Legend & Fit/100% Zoom Toggle Footer */}
      <div className="flex shrink-0 flex-wrap items-center justify-between gap-2 border-t border-[var(--lb-border)] bg-[var(--lb-surface)] px-3 py-1 font-mono text-[10px] lb-text-dim">
        <div className="flex items-center gap-3">
          <span className="inline-flex items-center gap-1.5">
            <span className="h-0.5 w-3.5 bg-[color:var(--lb-accent)]" aria-hidden="true" />
            <span>{t('graphLegendMentions')}</span>
          </span>
          <span className="inline-flex items-center gap-1.5">
            <span className="h-0.5 w-3.5 bg-[var(--lb-border-strong)]" aria-hidden="true" />
            <span>{t('graphLegendDeps')}</span>
          </span>
        </div>

        {needsFit && (
          <div className="inline-flex items-center gap-1">
            <button
              type="button"
              aria-pressed={fitToPane}
              onClick={() => setFitToPane(true)}
              className={`inline-flex items-center gap-1 rounded-[var(--lb-radius-btn)] px-2 py-0.5 transition ${
                fitToPane ? 'neu-active lb-text-accent font-semibold' : 'neu-btn lb-text-muted'
              }`}
            >
              <Maximize2 className="h-2.5 w-2.5" />
              <span>{t('graphFit')}</span>
            </button>
            <button
              type="button"
              aria-pressed={!fitToPane}
              onClick={() => setFitToPane(false)}
              className={`inline-flex items-center gap-1 rounded-[var(--lb-radius-btn)] px-2 py-0.5 transition ${
                !fitToPane ? 'neu-active lb-text-accent font-semibold' : 'neu-btn lb-text-muted'
              }`}
            >
              <ZoomIn className="h-2.5 w-2.5" />
              <span>{t('graphZoom100')}</span>
            </button>
          </div>
        )}
      </div>
    </div>
  );
}

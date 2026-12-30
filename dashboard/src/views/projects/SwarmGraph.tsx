import { useEffect, useMemo, useRef, useState } from 'react';
import {
  ChevronLeftIcon,
  ChevronRightIcon,
  FitIcon,
  PauseIcon,
  PlayIcon,
  ZoomIcon,
} from '../../components/icons/OnebotIcons';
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
import { memberTone, swarmStatusTone } from './swarmTone';

/** How far the drawing may grow or shrink to fill its pane before the text stops reading well. */
const MIN_FIT = 0.86;
const MAX_FIT = 1.35;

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
  const now = lastStep
    ? `${lastStep.tool} ${lastStep.target ?? ''}`.trim()
    : live.turn?.text
      ? live.turn.text.trim().slice(-80)
      : '';

  const elapsedSec = Math.max(
    0,
    (node.stage === 'done' || node.stage === 'failed' || mState === 'killed'
      ? node.updated_at
      : nowSec) - node.created_at,
  );

  const stateBadgeText =
    isInherit ||
    mState === 'waiting' ||
    mState === 'paused_quota' ||
    mState === 'killed' ||
    mState === 'done'
      ? t(memberStateLabelKey(mState))
      : t(stageLabelKey(node.stage));

  return (
    <button
      type="button"
      data-testid="swarm-graph-node"
      data-node-key={node.node_key}
      aria-current={selected ? 'true' : undefined}
      onClick={onSelect}
      style={{ left: pos.x, top: pos.y, width: pos.width, height: pos.height }}
      className={`absolute z-10 flex flex-col justify-between rounded-[10px] border bg-[var(--lb-surface)] p-2.5 text-left transition-colors ${
        selected
          ? 'border-[var(--lb-accent)]'
          : highlighted
            ? 'border-[var(--lb-text-muted)]'
            : 'border-[var(--lb-border)] hover:border-[var(--lb-border-strong)]'
      } ${mState === 'killed' ? 'opacity-65' : ''}`}
    >
      <span className="flex min-w-0 items-start gap-2">
        <Fellow
          archetype={safeArchetype(node.fellow)}
          mood={moodForNode(node)}
          size={26}
          className="shrink-0"
        />
        <span className="line-clamp-2 min-w-0 flex-1 text-[12px] leading-[1.3] font-medium lb-text">
          {node.title}
        </span>
      </span>

      {!compact && now && (
        <span className="truncate text-[11px] lb-text-dim" title={now}>
          {now}
        </span>
      )}

      <span className="flex items-center gap-1.5 text-[11px] lb-text-muted">
        <span aria-hidden="true" className="lb-dot !h-1.5 !w-1.5" data-tone={memberTone(mState, node.stage)} />
        <span className="min-w-0 flex-1 truncate">{stateBadgeText}</span>
        <span className="shrink-0 tabular-nums lb-text-dim">{formatElapsed(elapsedSec)}</span>
      </span>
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
  const usableWidth = Math.max(0, canvasSize.width - 32);
  const usableHeight = Math.max(0, canvasSize.height - 32);
  const widthRatio = usableWidth > 0 && layout.width > 0 ? usableWidth / layout.width : 1;
  const heightRatio = usableHeight > 0 && layout.height > 0 ? usableHeight / layout.height : 1;
  const fitScale = Math.min(MAX_FIT, widthRatio, Math.max(MIN_FIT, heightRatio));
  const canFit = Math.abs(fitScale - 1) > 0.02;
  const graphScale = fitToPane && canFit ? fitScale : 1;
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

  const actorName = (raw: string) => {
    const low = raw.toLowerCase();
    if (low === 'coordinator' || low === 'regent') return t('swarmCoordinator');
    if (low === 'monitor') return t('membersKindMonitor');
    if (low === 'user') return t('boardSenderYou');
    return nodes.find((n) => n.node_key.toLowerCase() === low)?.title ?? raw;
  };

  return (
    <div className="flex min-h-0 flex-1 flex-col overflow-hidden">
      {/* Scrollable / Fit-to-Pane Graph Canvas */}
      <div ref={canvasRef} className="lb-swarm-canvas min-h-0 flex-1 overflow-auto p-4">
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
              transform: graphScale !== 1 ? `scale(${graphScale})` : undefined,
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
              {layout.interactionEdges.map((edge) => (
                <path
                  key={`ix-${edge.id}`}
                  data-testid="swarm-graph-interaction-edge"
                  d={edge.d}
                  strokeWidth={Math.min(2.5, 1 + edge.count * 0.25)}
                  className={edge.active ? 'lb-swarm-interaction-edge-active' : 'lb-swarm-interaction-edge'}
                />
              ))}

              {/* Thickness already says "more"; the number is for the lines of whoever is selected.
                  It comes after every line, so none is drawn over it. */}
              {layout.interactionEdges
                .filter(
                  (edge) =>
                    edge.count > 1 &&
                    (edge.active || edge.from === selectedNodeKey || edge.to === selectedNodeKey),
                )
                .map((edge) => (
                  <g key={`count-${edge.id}`}>
                    <rect
                      x={edge.labelX - 9}
                      y={edge.labelY - 8}
                      width={18}
                      height={15}
                      rx={4}
                      className={
                        edge.active
                          ? 'fill-[var(--lb-accent)] stroke-[var(--lb-accent)]'
                          : 'fill-[var(--lb-raised)] stroke-[var(--lb-border-strong)]'
                      }
                      strokeWidth={1}
                    />
                    <text
                      x={edge.labelX}
                      y={edge.labelY + 3}
                      textAnchor="middle"
                      className={
                        edge.active
                          ? 'fill-[var(--lb-accent-ink)] text-[10px] font-semibold'
                          : 'fill-[var(--lb-text-muted)] text-[10px] font-medium'
                      }
                    >
                      {edge.count}
                    </text>
                  </g>
                ))}
            </svg>

            {/* Coordinator Box */}
            <div
              style={{
                left: layout.coordinator.x,
                top: layout.coordinator.y,
                width: layout.coordinator.width,
                height: layout.coordinator.height,
              }}
              className={`absolute z-10 flex items-center gap-2.5 rounded-[10px] border bg-[var(--lb-surface)] p-2.5 ${
                highlightedKeys.has('__coordinator__')
                  ? 'border-[var(--lb-text-muted)]'
                  : 'border-[var(--lb-border)]'
              }`}
            >
              <Fellow archetype="pip" mood={coordMood} size={28} className="shrink-0" />
              <div className="min-w-0">
                <p className="truncate text-[12px] font-medium lb-text">{t('swarmCoordinator')}</p>
                {swarm && (
                  <p className="mt-0.5 flex items-center gap-1.5 text-[11px] lb-text-muted">
                    <span
                      aria-hidden="true"
                      className="lb-dot !h-1.5 !w-1.5"
                      data-tone={swarmStatusTone(swarm.status)}
                    />
                    {t(statusLabelKey(swarm.status))}
                  </p>
                )}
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

      <div className="shrink-0 border-t border-[var(--lb-border)] px-4 pt-2 pb-[calc(0.5rem+env(safe-area-inset-bottom,0px))] sm:px-6">
        {activePost && (
          <p className="truncate pb-1 text-[13px] lb-text-muted">
            <span className="font-medium lb-text">{actorName(activePost.msg.from_node)}</span>{' '}
            {activePost.msg.body}
          </p>
        )}
        {maxSeq > 0 ? (
          <div className="flex items-center gap-1">
            <button
              type="button"
              data-testid="swarm-replay-prev"
              aria-label={t('graphReplayPrev')}
              title={t('graphReplayPrev')}
              onClick={stepPrev}
              disabled={!isLive && currentStep <= 1}
              className="lb-icon-btn -ml-2"
            >
              <ChevronLeftIcon size={18} />
            </button>
            <button
              type="button"
              data-testid="swarm-replay-play"
              aria-label={playing ? t('graphReplayPause') : t('graphReplayPlay')}
              title={playing ? t('graphReplayPause') : t('graphReplayPlay')}
              onClick={togglePlay}
              className="lb-icon-btn"
            >
              {playing ? <PauseIcon size={18} /> : <PlayIcon size={18} />}
            </button>
            <button
              type="button"
              data-testid="swarm-replay-next"
              aria-label={t('graphReplayNext')}
              title={t('graphReplayNext')}
              onClick={stepNext}
              disabled={isLive}
              className="lb-icon-btn"
            >
              <ChevronRightIcon size={18} />
            </button>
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
              className="lb-range mx-2 min-w-[60px] flex-1"
              style={{
                ['--lb-range-fill' as string]: `${
                  maxSeq > 1 ? ((Math.max(1, currentStep) - 1) / (maxSeq - 1)) * 100 : 100
                }%`,
              }}
            />
            <span className="shrink-0 text-xs tabular-nums lb-text-muted">
              {t('graphReplayStep', { current: currentStep, total: maxSeq })}
            </span>
            <button
              type="button"
              data-testid="swarm-replay-live"
              aria-pressed={isLive}
              onClick={goLive}
              className="lb-quiet-btn ml-1"
            >
              {t('graphReplayLive')}
            </button>
          </div>
        ) : (
          <p className="py-1 text-[13px] lb-text-dim">{t('graphEmptyReplay')}</p>
        )}
        <div className="flex items-center gap-5 pt-0.5 text-xs lb-text-dim">
          <span className="inline-flex items-center gap-2">
            <svg width="18" height="4" aria-hidden="true">
              <path d="M1 2h16" className="lb-swarm-interaction-edge" strokeWidth="2" />
            </svg>
            {t('graphLegendMentions')}
          </span>
          <span className="inline-flex items-center gap-2">
            <svg width="18" height="4" aria-hidden="true">
              <path d="M1 2h16" className="lb-swarm-edge" />
            </svg>
            {t('graphLegendDeps')}
          </span>
            {canFit && (
              <button
                type="button"
                aria-pressed={fitToPane}
                aria-label={fitToPane ? t('graphZoom100') : t('graphFit')}
                title={fitToPane ? t('graphZoom100') : t('graphFit')}
                onClick={() => setFitToPane((v) => !v)}
                className="lb-icon-btn ml-auto"
              >
                {fitToPane ? <ZoomIcon size={18} /> : <FitIcon size={18} />}
              </button>
            )}
        </div>
      </div>
    </div>
  );
}

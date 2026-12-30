import { useMemo, useState } from 'react';
import {
  AlertTriangle,
  Eye,
  GitBranch,
  Plus,
  RefreshCw,
  ShieldCheck,
  UserX,
} from 'lucide-react';
import type {
  SwarmMemberKind,
  SwarmMemberState,
  SwarmNode,
  SwarmPreferredSource,
  SwarmStatus,
} from '../../api/swarm';
import { Fellow } from '../../components/Fellow';
import { useT } from '../../i18n';
import { swarmMsg } from '../../i18n/messages/swarm';
import {
  effectiveMemberKind,
  effectiveMemberState,
  effectiveWorkspaceMode,
  swarmStore,
  useSwarmMessages,
  useSwarmMeta,
  useSwarmNodes,
} from '../../live/swarmStore';
import type { Archetype, Mood } from '../../mascot/crew';

interface SwarmMembersPanelProps {
  swarmId: string;
  selectedNodeKey: string | null;
  onSelectNode: (nodeKey: string) => void;
  onOpenRecruit?: () => void;
  showRecruitTestId?: boolean;
}

const MAX_SWARM_MEMBERS = 24;
const DEFAULT_SOURCES: readonly SwarmPreferredSource[] = [
  'auto',
  'claude',
  'codex',
  'grok',
  'antigravity',
];
const VALID_ARCHETYPES = new Set<Archetype>(['pip', 'sage', 'grak', 'wren', 'rook', 'nib']);

function safeArchetype(raw?: string | null): Archetype {
  return raw && VALID_ARCHETYPES.has(raw as Archetype) ? (raw as Archetype) : 'sage';
}

function moodForMember(node: SwarmNode, memberState: SwarmMemberState): Mood {
  switch (memberState) {
    case 'working':
      return 'working';
    case 'paused_quota':
      return 'tired';
    case 'done':
      return 'done';
    case 'killed':
      return 'idle';
    default:
      return node.stage === 'failed' ? 'error' : 'waiting';
  }
}

function stateDotClass(memberState: SwarmMemberState, stage: SwarmNode['stage']): string {
  if (memberState === 'working') return 'animate-pulse bg-[color:var(--lb-accent)]';
  if (memberState === 'paused_quota') return 'bg-amber-400';
  if (memberState === 'done') return 'bg-emerald-400';
  if (memberState === 'killed') return 'bg-[var(--lb-text-dim)]';
  if (stage === 'failed') return 'bg-rose-400';
  return 'bg-sky-400';
}

function stateLabelKey(memberState: SwarmMemberState) {
  switch (memberState) {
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

function kindLabelKey(kind: SwarmMemberKind) {
  switch (kind) {
    case 'coordinator':
      return 'membersKindCoordinator' as const;
    case 'verifier':
      return 'membersKindVerifier' as const;
    case 'monitor':
      return 'membersKindMonitor' as const;
    default:
      return 'membersKindWorker' as const;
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

export function SwarmMembersPanel({
  swarmId,
  selectedNodeKey,
  onSelectNode,
  onOpenRecruit,
  showRecruitTestId = false,
}: SwarmMembersPanelProps) {
  const t = useT(swarmMsg);
  const swarm = useSwarmMeta(swarmId);
  const nodes = useSwarmNodes(swarmId);
  const messages = useSwarmMessages(swarmId);

  const [sourceDrafts, setSourceDrafts] = useState<Record<string, string>>({});
  const [overrideDrafts, setOverrideDrafts] = useState<Record<string, string>>({});
  const [switchingKey, setSwitchingKey] = useState<string | null>(null);
  const [killingKey, setKillingKey] = useState<string | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);

  const latestPostBySender = useMemo(() => {
    const map = new Map<string, number>();
    messages.forEach((m, idx) => {
      const seq = m.seq && m.seq > 0 ? m.seq : idx + 1;
      const key = m.from_node.toLowerCase();
      const prev = map.get(key) ?? 0;
      if (seq > prev) map.set(key, seq);
    });
    return map;
  }, [messages]);

  const isSwarmFinished = swarm?.status === 'DONE' || swarm?.status === 'CANCELLED';

  const groups = useMemo(() => {
    const working: SwarmNode[] = [];
    const pausedQuota: SwarmNode[] = [];
    const waiting: SwarmNode[] = [];
    const doneRetired: SwarmNode[] = [];
    for (const node of nodes) {
      const st = effectiveMemberState(node);
      if (st === 'working') working.push(node);
      else if (st === 'paused_quota') pausedQuota.push(node);
      else if (st === 'done' || st === 'killed' || (isSwarmFinished && node.stage === 'done')) {
        doneRetired.push(node);
      } else waiting.push(node);
    }
    return { working, pausedQuota, waiting, doneRetired };
  }, [nodes, isSwarmFinished]);

  const handleSwitchModel = async (node: SwarmNode) => {
    if (switchingKey === node.node_key) return;
    const state = effectiveMemberState(node);
    const chosen = sourceDrafts[node.node_key] ?? node.preferred_source ?? 'auto';
    const rawOverride =
      overrideDrafts[node.node_key] !== undefined
        ? overrideDrafts[node.node_key]
        : (node.model_override ?? '');
    const cleanOverride = rawOverride.trim();
    const wake =
      state === 'paused_quota' || node.stage === 'failed' || node.stage === 'blocked';
    setSwitchingKey(node.node_key);
    setActionError(null);
    try {
      await swarmStore.switchNodeModel(swarmId, node.node_key, {
        preferred_source: chosen,
        model_override: cleanOverride ? cleanOverride : null,
        wake,
      });
    } catch (err) {
      setActionError(err instanceof Error ? err.message : String(err));
    } finally {
      setSwitchingKey(null);
    }
  };

  const handleKill = async (nodeKey: string) => {
    if (killingKey === nodeKey) return;
    setKillingKey(nodeKey);
    setActionError(null);
    try {
      await swarmStore.killNode(swarmId, nodeKey);
    } catch (err) {
      setActionError(err instanceof Error ? err.message : String(err));
    } finally {
      setKillingKey(null);
    }
  };

  const renderMemberRow = (node: SwarmNode) => {
    const rawState = effectiveMemberState(node);
    const mState: SwarmMemberState =
      isSwarmFinished && rawState !== 'killed' && node.stage === 'done' ? 'done' : rawState;
    const wsMode = effectiveWorkspaceMode(node);
    const mKind = effectiveMemberKind(node);
    const latestSeq = latestPostBySender.get(node.node_key.toLowerCase()) ?? 0;
    const selected = node.node_key === selectedNodeKey;
    const canSwitchModel =
      !isSwarmFinished &&
      mState !== 'killed' &&
      mState !== 'done' &&
      (mState === 'waiting' ||
        mState === 'paused_quota' ||
        node.stage === 'failed' ||
        node.stage === 'blocked');
    const needsWake =
      mState === 'paused_quota' || node.stage === 'failed' || node.stage === 'blocked';
    const currentSource = sourceDrafts[node.node_key] ?? node.preferred_source ?? 'auto';
    const currentOverride =
      overrideDrafts[node.node_key] !== undefined
        ? overrideDrafts[node.node_key]
        : (node.model_override ?? '');
    const sourceOptions: string[] = DEFAULT_SOURCES.includes(
      node.preferred_source as SwarmPreferredSource,
    )
      ? [...DEFAULT_SOURCES]
      : node.preferred_source
        ? [node.preferred_source, ...DEFAULT_SOURCES]
        : [...DEFAULT_SOURCES];

    return (
      <article
        key={node.node_key}
        data-testid="swarm-member-row"
        data-node-key={node.node_key}
        className={`rounded-[var(--lb-radius-card)] p-3 transition ${
          selected
            ? 'neu-active border-[color:var(--lb-accent)]/60'
            : mState === 'paused_quota'
              ? 'neu-card border-amber-400/40'
              : 'neu-card'
        } ${mState === 'killed' ? 'opacity-65' : ''}`}
      >
        <div className="flex items-start gap-2.5">
          <button
            type="button"
            onClick={() => onSelectNode(node.node_key)}
            className="flex min-w-0 flex-1 items-start gap-2.5 text-left"
          >
            <Fellow
              archetype={safeArchetype(node.fellow)}
              mood={moodForMember(node, mState)}
              size={30}
              className="mt-0.5 shrink-0"
            />
            <div className="min-w-0 flex-1 space-y-1">
              <div className="flex flex-wrap items-center gap-1.5">
                <span className="truncate text-xs font-semibold lb-text">{node.title}</span>
                <span className="truncate font-mono text-2xs lb-text-accent">
                  @{node.node_key}
                </span>
              </div>

              <div className="flex flex-wrap items-center gap-x-1.5 gap-y-0.5 font-mono text-2xs">
                <span className="inline-flex items-center gap-1 lb-text-muted">
                  {wsMode === 'inherit' ? (
                    <Eye className="h-3 w-3 shrink-0 lb-text-accent" />
                  ) : (
                    <GitBranch className="h-3 w-3 shrink-0 lb-text-accent" />
                  )}
                  <span>
                    {wsMode === 'inherit'
                      ? t('membersWorkspaceInherit')
                      : t('membersWorkspaceWorktree')}
                  </span>
                </span>

                {mKind !== 'worker' && (
                  <>
                    <span className="lb-text-dim" aria-hidden="true">
                      ·
                    </span>
                    <span className="inline-flex items-center gap-1 text-sky-300">
                      <ShieldCheck className="h-3 w-3 shrink-0" />
                      <span>{t(kindLabelKey(mKind))}</span>
                    </span>
                  </>
                )}

                <span className="lb-text-dim" aria-hidden="true">
                  ·
                </span>
                <span className="inline-flex items-center gap-1 lb-text-muted">
                  <span
                    className={`h-1.5 w-1.5 shrink-0 rounded-full ${stateDotClass(mState, node.stage)}`}
                  />
                  <span>{t(stateLabelKey(mState))}</span>
                </span>

                <span className="lb-text-dim" aria-hidden="true">
                  ·
                </span>
                <span className="lb-text-dim tabular-nums">
                  {latestSeq > 0
                    ? t('membersLatestPost', { seq: latestSeq })
                    : t('membersNoPostsYet')}
                </span>
              </div>
            </div>
          </button>

          {mState !== 'killed' && (
            <button
              type="button"
              disabled={killingKey === node.node_key}
              onClick={() => void handleKill(node.node_key)}
              title={t('membersKill')}
              aria-label={`${t('membersKill')} ${node.node_key}`}
              className="neu-btn inline-flex h-7 w-7 shrink-0 items-center justify-center rounded-[var(--lb-radius-btn)] lb-text-muted hover:text-rose-300 disabled:opacity-40"
            >
              <UserX className="h-3.5 w-3.5" />
            </button>
          )}
        </div>

        {canSwitchModel && (
          <div className="mt-2.5 flex flex-wrap items-center gap-1.5 border-t border-[var(--lb-border)] pt-2">
            <select
              data-testid={`swarm-model-select-${node.node_key}`}
              aria-label={`${t('planFieldSource')} ${node.node_key}`}
              value={currentSource}
              onChange={(e) => {
                const nextSource = e.target.value;
                setSourceDrafts((prev) => ({ ...prev, [node.node_key]: nextSource }));
                if (nextSource !== node.preferred_source) {
                  setOverrideDrafts((prev) => ({ ...prev, [node.node_key]: '' }));
                }
              }}
              className="neu-well w-[108px] shrink-0 rounded-[var(--lb-radius-btn)] px-2 py-1 font-mono text-2xs lb-text focus:outline-none"
            >
              {sourceOptions.map((src) => (
                <option key={src} value={src}>
                  {src}
                </option>
              ))}
            </select>
            <input
              type="text"
              aria-label={`${t('membersModelOverridePlaceholder')} ${node.node_key}`}
              value={currentOverride}
              onChange={(e) =>
                setOverrideDrafts((prev) => ({ ...prev, [node.node_key]: e.target.value }))
              }
              placeholder={t('membersModelOverridePlaceholder')}
              className="neu-well min-w-[116px] flex-1 rounded-[var(--lb-radius-btn)] px-2 py-1 font-mono text-2xs lb-text placeholder:text-[var(--lb-text-dim)] focus:outline-none"
            />
            <button
              type="button"
              data-testid={`swarm-model-apply-${node.node_key}`}
              disabled={switchingKey === node.node_key}
              onClick={() => void handleSwitchModel(node)}
              className={`inline-flex shrink-0 items-center gap-1 rounded-[var(--lb-radius-btn)] px-2.5 py-1 font-mono text-2xs font-semibold disabled:opacity-45 ${
                mState === 'paused_quota' ? 'neu-btn-gold' : 'neu-btn lb-text-accent'
              }`}
            >
              <RefreshCw
                className={`h-3 w-3 ${switchingKey === node.node_key ? 'animate-spin' : ''}`}
              />
              <span>
                {needsWake ? t('membersSwitchModelAndWake') : t('membersSwitchModel')}
              </span>
            </button>
          </div>
        )}
      </article>
    );
  };

  const coordLatestSeq = latestPostBySender.get('coordinator') ?? 0;
  const coordMood: Mood =
    swarm?.status === 'RUNNING'
      ? 'working'
      : swarm?.status === 'DONE'
        ? 'done'
        : swarm?.status === 'FAILED'
          ? 'error'
          : 'idle';

  return (
    <div className="flex min-h-0 flex-1 flex-col overflow-hidden bg-[var(--lb-well)]">
      {/* Header Summary Bar */}
      <div className="flex flex-wrap items-center justify-between gap-2 border-b border-[var(--lb-border)] bg-[var(--lb-surface)] px-3 py-2">
        <div className="flex flex-wrap items-center gap-2 font-mono text-2xs">
          <span className="font-semibold lb-text tabular-nums">
            {t('membersCountLabel', { n: nodes.length, max: MAX_SWARM_MEMBERS })}
          </span>
          {groups.pausedQuota.length > 0 && (
            <>
              <span className="lb-text-dim" aria-hidden="true">
                ·
              </span>
              <span className="inline-flex items-center gap-1 text-amber-300">
                <AlertTriangle className="h-3 w-3 shrink-0" />
                <span>
                  {groups.pausedQuota.length} {t('membersStatePausedQuota')}
                </span>
              </span>
            </>
          )}
        </div>

        {onOpenRecruit && (
          <button
            type="button"
            data-testid={showRecruitTestId ? 'swarm-recruit-open' : undefined}
            onClick={onOpenRecruit}
            className="neu-btn-gold inline-flex items-center gap-1 rounded-[var(--lb-radius-btn)] px-2.5 py-1 font-mono text-2xs font-semibold"
          >
            <Plus className="h-3 w-3" />
            <span>{t('membersRecruitButton').replace(/^\+\s*/, '')}</span>
          </button>
        )}
      </div>

      {actionError && (
        <div className="lb-badge-err border-b px-3 py-1.5 font-mono text-2xs">{actionError}</div>
      )}

      {/* Grouped Member Sections */}
      <div className="lb-scroll-y flex-1 space-y-4 p-3">
        {/* 1. Coordinator */}
        <section className="space-y-1.5">
          <h3 className="px-0.5 font-mono text-2xs font-semibold uppercase tracking-[0.08em] lb-text-dim">
            {t('membersSectionCoordinator')}
          </h3>
          <div className="neu-panel flex items-center gap-2.5 rounded-[var(--lb-radius-card)] p-3">
            <Fellow archetype="pip" mood={coordMood} size={32} className="shrink-0" />
            <div className="min-w-0 flex-1">
              <div className="flex flex-wrap items-center gap-1.5">
                <span className="text-xs font-semibold lb-text">{t('swarmCoordinator')}</span>
                <span className="font-mono text-2xs lb-text-accent">@coordinator</span>
              </div>
              <div className="mt-0.5 flex flex-wrap items-center gap-1.5 font-mono text-2xs lb-text-muted">
                <span
                  className={`h-1.5 w-1.5 shrink-0 rounded-full ${
                    swarm?.status === 'RUNNING'
                      ? 'animate-pulse bg-[color:var(--lb-accent)]'
                      : swarm?.status === 'DONE'
                        ? 'bg-emerald-400'
                        : swarm?.status === 'FAILED'
                          ? 'bg-rose-400'
                          : 'bg-amber-400'
                  }`}
                />
                <span>{swarm ? t(statusLabelKey(swarm.status)) : ''}</span>
                <span className="lb-text-dim">·</span>
                <span className="lb-text-dim tabular-nums">
                  {coordLatestSeq > 0
                    ? t('membersLatestPost', { seq: coordLatestSeq })
                    : t('membersNoPostsYet')}
                </span>
              </div>
            </div>
          </div>
        </section>

        {nodes.length === 0 ? (
          <div className="neu-card rounded-[var(--lb-radius-card)] p-6 text-center text-xs lb-text-muted">
            {t('membersEmpty')}
          </div>
        ) : (
          <>
            {/* 2. Active (working) */}
            {groups.working.length > 0 && (
              <section className="space-y-1.5">
                <h3 className="flex items-center justify-between px-0.5 font-mono text-2xs font-semibold uppercase tracking-[0.08em] lb-text-accent">
                  <span>{t('membersSectionActive')}</span>
                  <span className="tabular-nums">{groups.working.length}</span>
                </h3>
                <div className="space-y-2">{groups.working.map(renderMemberRow)}</div>
              </section>
            )}

            {/* 3. Quota paused */}
            {groups.pausedQuota.length > 0 && (
              <section className="space-y-1.5">
                <h3 className="flex items-center justify-between px-0.5 font-mono text-2xs font-semibold uppercase tracking-[0.08em] text-amber-300">
                  <span className="inline-flex items-center gap-1">
                    <AlertTriangle className="h-3 w-3" />
                    <span>{t('membersSectionPausedQuota')}</span>
                  </span>
                  <span className="tabular-nums">{groups.pausedQuota.length}</span>
                </h3>
                <div className="space-y-2">{groups.pausedQuota.map(renderMemberRow)}</div>
              </section>
            )}

            {/* 4. Waiting · 0 tokens */}
            {groups.waiting.length > 0 && (
              <section className="space-y-1.5">
                <h3 className="flex items-center justify-between px-0.5 font-mono text-2xs font-semibold uppercase tracking-[0.08em] lb-text-muted">
                  <span>{t('membersSectionWaiting')}</span>
                  <span className="tabular-nums">{groups.waiting.length}</span>
                </h3>
                <div className="space-y-2">{groups.waiting.map(renderMemberRow)}</div>
              </section>
            )}

            {/* 5. Done & Retired */}
            {groups.doneRetired.length > 0 && (
              <section className="space-y-1.5">
                <h3 className="flex items-center justify-between px-0.5 font-mono text-2xs font-semibold uppercase tracking-[0.08em] lb-text-dim">
                  <span>{t('membersSectionDoneRetired')}</span>
                  <span className="tabular-nums">{groups.doneRetired.length}</span>
                </h3>
                <div className="space-y-2">{groups.doneRetired.map(renderMemberRow)}</div>
              </section>
            )}
          </>
        )}
      </div>
    </div>
  );
}

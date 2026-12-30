import { useMemo, useState } from 'react';
import { ChevronDownIcon, RefreshIcon, UserOffIcon } from '../../components/icons/OnebotIcons';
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
import { providerName } from './projectHelpers';
import { memberTone, swarmStatusTone } from './swarmTone';

interface SwarmMembersPanelProps {
  swarmId: string;
  selectedNodeKey: string | null;
  onSelectNode: (nodeKey: string) => void;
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

/** Lines up with the rows where the model can be changed: same column, no arrow. */
function MemberModel({ label }: { label: string }) {
  return (
    <span className="flex min-w-0 shrink-0 items-center gap-1.5 text-xs lb-text-dim">
      <span className="max-w-[9rem] truncate">{label}</span>
      <span aria-hidden="true" className="w-4" />
    </span>
  );
}

export function SwarmMembersPanel({
  swarmId,
  selectedNodeKey,
  onSelectNode,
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
  /** Rows whose provider controls were opened by hand; a stopped worker shows them anyway. */
  const [switchOpen, setSwitchOpen] = useState<ReadonlySet<string>>(new Set());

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

    const showSwitch = canSwitchModel && (needsWake || switchOpen.has(node.node_key));
    const modelLabel =
      node.model_override?.trim() || providerName(node.preferred_source, t('providerAuto'));

    return (
      <article
        key={node.node_key}
        data-testid="swarm-member-row"
        data-node-key={node.node_key}
        className={`group -mx-3 rounded-[10px] px-3 py-3 transition-colors ${
          selected ? 'bg-[var(--lb-hover)]' : 'hover:bg-[var(--lb-hover)]'
        } ${mState === 'killed' ? 'opacity-65' : ''}`}
      >
        <div className="flex items-center gap-3">
          <button
            type="button"
            onClick={() => onSelectNode(node.node_key)}
            aria-current={selected ? 'true' : undefined}
            className="flex min-w-0 flex-1 items-center gap-3 text-left pointer-coarse:min-h-[44px]"
          >
            <Fellow
              archetype={safeArchetype(node.fellow)}
              mood={moodForMember(node, mState)}
              size={32}
              className="shrink-0"
            />
            <span className="min-w-0 flex-1">
              <span className="flex min-w-0 items-baseline gap-2.5">
                <span className="truncate text-sm font-medium lb-text">{node.title}</span>
                {node.title.toLowerCase() !== node.node_key.toLowerCase() && (
                  <span className="lb-code min-w-0 truncate text-xs lb-text-dim max-sm:hidden">
                    @{node.node_key}
                  </span>
                )}
              </span>
              <span className="mt-0.5 flex flex-wrap items-center gap-x-3.5 text-xs lb-text-muted">
                <span className="inline-flex items-center gap-2">
                  <span
                    aria-hidden="true"
                    className="lb-dot"
                    data-tone={memberTone(mState, node.stage)}
                  />
                  {t(stateLabelKey(mState))}
                </span>
                <span>
                  {wsMode === 'inherit'
                    ? t('membersWorkspaceInherit')
                    : t('membersWorkspaceWorktree')}
                </span>
                {mKind !== 'worker' && <span>{t(kindLabelKey(mKind))}</span>}
                <span className="tabular-nums lb-text-dim max-sm:hidden">
                  {latestSeq > 0
                    ? t('membersLatestPost', { seq: latestSeq })
                    : t('membersNoPostsYet')}
                </span>
              </span>
            </span>
          </button>

          {canSwitchModel && !needsWake && (
            <button
              type="button"
              aria-expanded={showSwitch}
              aria-label={`${t('membersSwitchModel')} ${node.node_key}`}
              title={t('membersSwitchModel')}
              onClick={() =>
                setSwitchOpen((prev) => {
                  const next = new Set(prev);
                  if (!next.delete(node.node_key)) next.add(node.node_key);
                  return next;
                })
              }
              className="lb-quiet-btn -mr-2 min-w-0 !px-2 !text-xs"
            >
              <span className="max-w-[9rem] truncate">{modelLabel}</span>
              <span className="grid w-4 place-items-center">
                <ChevronDownIcon size={14} />
              </span>
            </button>
          )}
          {/* A stopped member has its model in the field below. */}
          {!canSwitchModel && <MemberModel label={modelLabel} />}
          {mState === 'killed' ? (
            <span aria-hidden="true" className="lb-member-end" />
          ) : (
            <button
              type="button"
              disabled={killingKey === node.node_key}
              onClick={() => void handleKill(node.node_key)}
              title={t('membersKill')}
              aria-label={`${t('membersKill')} ${node.node_key}`}
              className="lb-icon-btn hover:!text-[var(--lb-danger)] pointer-fine:opacity-0 pointer-fine:group-hover:opacity-100 pointer-fine:focus-visible:opacity-100"
            >
              <UserOffIcon size={18} />
            </button>
          )}
        </div>

        {showSwitch && (
          <div className="mt-2.5 flex flex-wrap items-center gap-2 sm:pl-11">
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
              className="lb-select"
              data-boxed
            >
              {sourceOptions.map((src) => (
                <option key={src} value={src}>
                  {providerName(src, t('providerAuto'))}
                </option>
              ))}
            </select>
            <div className="lb-field pointer-fine:!min-h-[32px] flex-1 basis-[150px]">
              <input
                type="text"
                aria-label={`${t('membersModelOverridePlaceholder')} ${node.node_key}`}
                value={currentOverride}
                onChange={(e) =>
                  setOverrideDrafts((prev) => ({ ...prev, [node.node_key]: e.target.value }))
                }
                placeholder={t('membersModelOverridePlaceholder')}
              />
            </div>
            <button
              type="button"
              data-testid={`swarm-model-apply-${node.node_key}`}
              disabled={switchingKey === node.node_key}
              onClick={() => void handleSwitchModel(node)}
              className="neu-btn inline-flex min-h-[32px] shrink-0 items-center gap-1.5 rounded-[8px] px-3 text-xs font-medium lb-text disabled:opacity-45"
            >
              <RefreshIcon
                size={16}
                className={switchingKey === node.node_key ? 'animate-spin' : ''}
              />
              <span>{needsWake ? t('membersSwitchModelAndWake') : t('membersSwitchModel')}</span>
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

  const renderGroup = (label: string, members: SwarmNode[]) =>
    members.length > 0 && (
      <section>
        <h2 className="flex items-baseline gap-2 pb-1 text-xs font-medium lb-text-muted">
          <span>{label}</span>
          <span className="tabular-nums lb-text-dim">{members.length}</span>
        </h2>
        <div className="space-y-0.5">{members.map(renderMemberRow)}</div>
      </section>
    );

  return (
    <div className="lb-scroll-y min-h-0 flex-1">
      <div className="mx-auto w-full max-w-[46rem] space-y-7 px-4 py-5 sm:px-6 sm:py-6">
        {actionError && (
          <p role="alert" className="text-sm text-[var(--lb-danger)]">
            {actionError}
          </p>
        )}

        <section>
          <h2 className="flex items-baseline justify-between gap-2 pb-1 text-xs font-medium lb-text-muted">
            <span>{t('membersSectionCoordinator')}</span>
            <span className="font-normal tabular-nums lb-text-dim">
              {t('membersCountLabel', { n: nodes.length, max: MAX_SWARM_MEMBERS })}
            </span>
          </h2>
          <div className="flex items-center gap-3 py-3">
            <Fellow archetype="pip" mood={coordMood} size={32} className="shrink-0" />
            <div className="min-w-0 flex-1">
              <div className="flex items-baseline gap-2.5">
                <span className="text-sm font-medium lb-text">{t('swarmCoordinator')}</span>
                <span className="lb-code text-xs lb-text-dim">@coordinator</span>
              </div>
              <div className="mt-0.5 flex flex-wrap items-center gap-x-3.5 text-xs lb-text-muted">
                {swarm && (
                  <span className="inline-flex items-center gap-2">
                    <span
                      aria-hidden="true"
                      className="lb-dot"
                      data-tone={swarmStatusTone(swarm.status)}
                    />
                    {t(statusLabelKey(swarm.status))}
                  </span>
                )}
                <span className="tabular-nums lb-text-dim">
                  {coordLatestSeq > 0
                    ? t('membersLatestPost', { seq: coordLatestSeq })
                    : t('membersNoPostsYet')}
                </span>
              </div>
            </div>
            {/* The coordinator always goes through the router. */}
            <MemberModel label={t('providerAuto')} />
            <span aria-hidden="true" className="lb-member-end" />
          </div>
        </section>

        {nodes.length === 0 ? (
          <p className="py-10 text-center text-sm lb-text-muted">{t('membersEmpty')}</p>
        ) : (
          <>
            {renderGroup(t('membersSectionPausedQuota'), groups.pausedQuota)}
            {renderGroup(t('membersSectionActive'), groups.working)}
            {renderGroup(t('membersSectionWaiting'), groups.waiting)}
            {renderGroup(t('membersSectionDoneRetired'), groups.doneRetired)}
          </>
        )}
      </div>
    </div>
  );
}

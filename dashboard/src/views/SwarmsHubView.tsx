import { useEffect, useId, useMemo, useRef, useState } from 'react';
import { ChevronDownIcon, SendIcon } from '../components/icons/OnebotIcons';
import type { ProjectInfo } from '../api/client';
import {
  swarmApi,
  type SwarmAutonomyMode,
  type SwarmHierarchyPreset,
  type SwarmListItem,
  type SwarmNodePreview,
  type SwarmNodeStage,
  type SwarmStatus,
} from '../api/swarm';
import { Fellow } from '../components/Fellow';
import { QuietMenu } from '../components/QuietMenu';
import { SwarmOptions } from './projects/SwarmOptions';
import { useT } from '../i18n';
import { swarmMsg } from '../i18n/messages/swarm';
import { swarmStore, useAllSwarms, useSwarmMeta } from '../live/swarmStore';
import type { Archetype, Mood } from '../mascot/crew';
import { sortSwarmsActiveFirst } from '../utils/projectRadar';
import { parseDelegationTokens } from './projects/ProjectComposer';
import { fmtAgo, swarmNeedsYou, swarmReadyCount } from './projects/projectHelpers';
import { SwarmCommandCenter } from './projects/SwarmCommandCenter';
import { swarmStatusTone } from './projects/swarmTone';
import type { InspectorTab } from './projects/WorkerInspector';

type HubFilter = 'all' | 'active' | 'needs';
const AUTO_PROJECT = '__auto__';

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


function isSwarmActive(s: SwarmListItem): boolean {
  return (
    s.status === 'PLANNING' ||
    s.status === 'AWAITING_PLAN' ||
    s.status === 'RUNNING' ||
    s.status === 'PAUSED'
  );
}

interface SwarmsHubViewProps {
  projects: ProjectInfo[];
  selectedSwarmId: string | null;
  selectedNodeKey: string | null;
  inspectorTab: InspectorTab;
  defaultProjectId?: string | null;
  launchNonce?: number;
  prefillGoal?: string | null;
  onConsumePrefillGoal?: () => void;
  onSelectSwarm: (swarmId: string | null, projectId?: string | null) => void;
  onSelectNode: (nodeKey: string | null) => void;
  onChangeInspectorTab: (tab: InspectorTab) => void;
  onOpenProject: (projectId: string) => void;
  onProjectsChanged?: () => void;
}

export function SwarmsHubView({
  projects,
  selectedSwarmId,
  selectedNodeKey,
  inspectorTab,
  defaultProjectId = null,
  launchNonce = 0,
  prefillGoal = null,
  onConsumePrefillGoal,
  onSelectSwarm,
  onSelectNode,
  onChangeInspectorTab,
  onOpenProject,
  onProjectsChanged,
}: SwarmsHubViewProps) {
  const t = useT(swarmMsg);
  const baseId = useId();
  const goalRef = useRef<HTMLTextAreaElement | null>(null);

  const swarms = useAllSwarms();
  const selectedMeta = useSwarmMeta(selectedSwarmId);
  const gitProjects = useMemo(
    () =>
      projects.filter(
        (p) =>
          p.is_git_repo !== false &&
          !p.project_id.startsWith('tsk_') &&
          !p.repo_path.includes('/runtime/worktrees/'),
      ),
    [projects],
  );

  // All hooks MUST stay above any early return (fixes React #310 mobile black screen).
  const orderedSwarms = useMemo(() => sortSwarmsActiveFirst(swarms), [swarms]);
  const projectNames = useMemo(
    () => new Map(projects.map((p) => [p.project_id, p.name || p.project_id])),
    [projects],
  );

  const [targetProjectId, setTargetProjectId] = useState<string>(defaultProjectId || AUTO_PROJECT);
  const [autonomyMode, setAutonomyMode] = useState<SwarmAutonomyMode>('assisted');
  const [concurrency, setConcurrency] = useState(3);
  const [goal, setGoal] = useState('');
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [dispatchNotice, setDispatchNotice] = useState<string | null>(null);
  const [filter, setFilter] = useState<HubFilter>('all');
  const [preset, setPreset] = useState<SwarmHierarchyPreset | null>(null);
  const [presetOpen, setPresetOpen] = useState(false);
  const [savingPreset, setSavingPreset] = useState(false);

  useEffect(() => {
    let active = true;
    void swarmApi
      .getHierarchyPreset()
      .then((res) => {
        if (!active) return;
        setPreset(res.preset);
        if (res.preset.default_max_concurrency >= 1 && res.preset.default_max_concurrency <= 4) {
          setConcurrency(res.preset.default_max_concurrency);
        }
      })
      .catch(() => {});
    return () => {
      active = false;
    };
  }, []);

  useEffect(() => {
    if (defaultProjectId && gitProjects.some((p) => p.project_id === defaultProjectId)) {
      setTargetProjectId(defaultProjectId);
    }
  }, [defaultProjectId, gitProjects]);

  useEffect(() => {
    if (launchNonce <= 0) return;
    requestAnimationFrame(() => goalRef.current?.focus());
  }, [launchNonce]);

  useEffect(() => {
    if (!prefillGoal) return;
    setGoal(prefillGoal);
    onConsumePrefillGoal?.();
    requestAnimationFrame(() => goalRef.current?.focus());
  }, [prefillGoal, onConsumePrefillGoal]);

  useEffect(() => {
    const el = goalRef.current;
    if (!el) return;
    el.style.height = 'auto';
    el.style.height = `${Math.min(el.scrollHeight, 200)}px`;
  }, [goal]);

  const togglePresetEnabled = async (enabled: boolean) => {
    if (!preset || savingPreset) return;
    setSavingPreset(true);
    try {
      const next: SwarmHierarchyPreset = { ...preset, enabled, suggested: false };
      const res = await swarmApi.saveHierarchyPreset(next);
      setPreset(res.preset);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setSavingPreset(false);
    }
  };

  // Focused Swarm Command Center with clear breadcrumb back to all Swarms.
  if (selectedSwarmId) {
    const listRecord = swarms.find((s) => s.swarm_id === selectedSwarmId);
    const pid =
      selectedMeta?.project_id ??
      listRecord?.project_id ??
      (targetProjectId === AUTO_PROJECT ? '' : targetProjectId);
    const projectObj: ProjectInfo = projects.find((p) => p.project_id === pid) ?? {
      project_id: pid,
      name: pid,
      repo_path: '',
      configured: true,
      is_git_repo: true,
    };

    return (
      <div className="flex h-full w-full min-w-0 flex-col overflow-hidden">
        <SwarmCommandCenter
          project={projectObj}
          selectedSwarmId={selectedSwarmId}
          selectedNodeKey={selectedNodeKey}
          inspectorTab={inspectorTab}
          onBack={() => onSelectSwarm(null)}
          onOpenProject={pid ? () => onOpenProject(pid) : undefined}
          onSelectSwarm={(sid) => {
            onSelectSwarm(sid, pid);
            onSelectNode(null);
          }}
          onSelectNode={onSelectNode}
          onChangeInspectorTab={onChangeInspectorTab}
        />
      </div>
    );
  }

  const activeSwarms = orderedSwarms.filter(isSwarmActive);
  const attentionSwarms = orderedSwarms.filter(swarmNeedsYou);
  const visibleSwarms =
    filter === 'active' ? activeSwarms : filter === 'needs' ? attentionSwarms : orderedSwarms;

  const submit = async () => {
    const parsed = parseDelegationTokens(goal);
    if (!parsed.cleanText || submitting) return;
    setError(null);
    setDispatchNotice(null);
    setSubmitting(true);
    try {
      const res = await swarmStore.dispatchSwarm({
        goal: parsed.cleanText,
        project_id: targetProjectId === AUTO_PROJECT ? 'auto' : targetProjectId,
        autonomy_mode: autonomyMode,
        max_concurrency: concurrency,
        auto_start: autonomyMode === 'auto',
        source_hint: parsed.sourceHint,
        create_workspace_if_missing: true,
      });
      setGoal('');
      if (res.created_workspace) {
        onProjectsChanged?.();
      }
      setDispatchNotice(
        t('hubMatchedNotice', {
          project: res.matched_project.name || res.matched_project.project_id,
          reason: res.created_workspace ? t('hubCreatedWorkspace') : res.match_reason,
        }),
      );
      onSelectNode(res.nodes[0]?.node_key ?? null);
      onChangeInspectorTab('live');
      onSelectSwarm(res.swarm.swarm_id, res.matched_project.project_id);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setSubmitting(false);
    }
  };

  const handleTabKeyDown = (e: React.KeyboardEvent<HTMLDivElement>) => {
    const order: HubFilter[] = ['all', 'active', 'needs'];
    const idx = order.indexOf(filter);
    if (idx < 0) return;
    let next = -1;
    if (e.key === 'ArrowRight') next = (idx + 1) % order.length;
    else if (e.key === 'ArrowLeft') next = (idx - 1 + order.length) % order.length;
    if (next >= 0) {
      e.preventDefault();
      setFilter(order[next]);
      document.getElementById(`${baseId}-hub-${order[next]}`)?.focus();
    }
  };

  return (
    <div className="lb-ops-scroll h-full w-full min-w-0">
      <div className="mx-auto w-full min-w-0 max-w-[54rem] px-4 pt-8 pb-28 sm:px-10 sm:pt-14 md:pb-16">
        <h2 className="text-[22px] leading-tight font-semibold tracking-[-0.01em] text-balance lb-text sm:text-[26px]">
          {t('hubAsk')}
        </h2>

        <form
          onSubmit={(e) => {
            e.preventDefault();
            void submit();
          }}
          className="neu-composer mt-5 rounded-[14px] p-2.5"
        >
          <textarea
            ref={goalRef}
            rows={2}
            value={goal}
            aria-label={t('hubGoalPlaceholder')}
            onChange={(e) => setGoal(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === 'Enter' && !e.shiftKey && !e.nativeEvent.isComposing) {
                e.preventDefault();
                void submit();
              }
            }}
            placeholder={t('hubGoalPlaceholder')}
            className="block max-h-[200px] min-h-[60px] w-full resize-none overflow-y-auto bg-transparent px-2 py-1.5 text-[16px] leading-[1.55] focus:outline-none sm:text-[15px]"
          />
          <div className="mt-1.5 flex items-end gap-2">
            <div className="flex min-w-0 flex-1 items-center gap-x-1">
              <QuietMenu
                label={t('hubProjectLabel')}
                iconOnly={false}
                testId="hub-project"
                triggerClassName="lb-quiet-btn min-w-0 max-sm:!gap-1 max-sm:!px-1.5"
                filterLabel={t('hubProjectFilter')}
                trigger={
                  <>
                    <span className="max-w-[200px] truncate">
                      {targetProjectId === AUTO_PROJECT
                        ? t('hubAutoProject')
                        : (projectNames.get(targetProjectId) ?? targetProjectId)}
                    </span>
                    <ChevronDownIcon size={14} className="shrink-0" />
                  </>
                }
                groups={[
                  {
                    items: [
                      {
                        key: AUTO_PROJECT,
                        label: t('hubAutoProject'),
                        checked: targetProjectId === AUTO_PROJECT,
                        run: () => setTargetProjectId(AUTO_PROJECT),
                      },
                    ],
                  },
                  {
                    items: gitProjects.map((p) => ({
                      key: p.project_id,
                      label: p.name || p.project_id,
                      checked: targetProjectId === p.project_id,
                      run: () => setTargetProjectId(p.project_id),
                    })),
                  },
                ]}
              />
              <SwarmOptions
                autonomy={autonomyMode}
                concurrency={concurrency}
                onAutonomy={setAutonomyMode}
                onConcurrency={setConcurrency}
              />
            </div>
            <button
              type="submit"
              disabled={!goal.trim() || submitting}
              aria-label={t('composerSubmitSwarm')}
              title={t('composerSubmitSwarm')}
              className="lb-send"
            >
              <SendIcon size={18} />
            </button>
          </div>
        </form>

        {error && (
          <p role="alert" className="mt-3 text-sm text-[var(--lb-danger)]">
            {error}
          </p>
        )}
        {dispatchNotice && (
          <p role="status" className="mt-3 text-sm lb-text-muted">
            {dispatchNotice}
          </p>
        )}

        {preset &&
          (preset.suggested && !preset.enabled ? (
            <div className="mt-5 flex flex-col gap-3 px-1 sm:flex-row sm:items-start sm:justify-between sm:gap-8">
              <div className="min-w-0 text-sm leading-relaxed">
                <p className="font-medium lb-text">{t('hubHierarchySuggestedTitle')}</p>
                <p className="mt-0.5 text-pretty lb-text-muted">{t('hubHierarchySuggestedBody')}</p>
              </div>
              <button
                type="button"
                disabled={savingPreset}
                onClick={() => void togglePresetEnabled(true)}
                className="neu-btn min-h-[34px] shrink-0 self-start rounded-[8px] px-3.5 text-[13px] font-medium lb-text"
              >
                {t('hubHierarchyEnable')}
              </button>
            </div>
          ) : (
            <div className="mt-2 flex flex-wrap items-center gap-x-1 px-1 text-[13px] lb-text-muted">
              <span className="mr-1.5 max-sm:basis-full">
                {preset.enabled
                  ? t('hubHierarchyActiveLabel', { n: preset.domain_leads.length })
                  : t('hubHierarchyPausedLabel')}
              </span>
              {preset.enabled && (
                <button
                  type="button"
                  aria-expanded={presetOpen}
                  onClick={() => setPresetOpen((v) => !v)}
                  className="lb-quiet-btn max-sm:-ml-2.5"
                >
                  {t('hubHierarchyConfigure')}
                </button>
              )}
              <button
                type="button"
                disabled={savingPreset}
                onClick={() => void togglePresetEnabled(!preset.enabled)}
                className={`lb-quiet-btn ${preset.enabled ? '' : 'max-sm:-ml-2.5'}`}
              >
                {preset.enabled ? t('hubHierarchyDisable') : t('hubHierarchyEnable')}
              </button>
            </div>
          ))}

        {preset && presetOpen && preset.enabled && (
          <dl className="mt-2 grid grid-cols-1 gap-x-8 gap-y-3 px-1 sm:grid-cols-3">
            {preset.domain_leads.map((lead) => {
              const displayTitle =
                lead.id === 'backend-lead'
                  ? t('leadTitleBackend')
                  : lead.id === 'frontend-lead'
                    ? t('leadTitleFrontend')
                    : lead.id === 'qa-lead'
                      ? t('leadTitleQa')
                      : lead.title;
              const displayRole =
                lead.role === 'coder'
                  ? t('leadRoleCoder')
                  : lead.role === 'reviewer'
                    ? t('leadRoleReviewer')
                    : lead.role === 'architect'
                      ? t('leadRoleArchitect')
                      : lead.role;
              const displaySource =
                lead.preferred_source === 'auto' ? t('leadSourceAuto') : lead.preferred_source;
              return (
                <div key={lead.id} className="text-[13px] leading-relaxed">
                  <dt className="font-medium lb-text">{displayTitle}</dt>
                  <dd className="lb-text-muted">
                    {t('hubHierarchyLeadSummary', { role: displayRole, source: displaySource })}
                  </dd>
                </div>
              );
            })}
          </dl>
        )}

        {swarms.length === 0 ? (
          <div className="mt-8 flex flex-col items-start gap-1">
            {[t('hubStarter1'), t('hubStarter2')].map((prompt) => (
              <button
                key={prompt}
                type="button"
                onClick={() => {
                  setGoal(prompt);
                  requestAnimationFrame(() => goalRef.current?.focus());
                }}
                className="lb-row -mx-2 !w-auto min-h-[40px] px-3 py-2 text-sm lb-text-muted hover:text-[var(--lb-text)]"
              >
                {prompt}
              </button>
            ))}
          </div>
        ) : (
          <section aria-label={t('hubListLabel')} className="mt-10 sm:mt-14">
            <div
              role="tablist"
              aria-label={t('hubListLabel')}
              onKeyDown={handleTabKeyDown}
              className="lb-tab-rail flex items-center gap-6 overflow-x-auto border-b border-[var(--lb-border)]"
            >
              {(
                [
                  ['all', t('hubFilterAll'), swarms.length],
                  ['active', t('hubFilterActive'), activeSwarms.length],
                  ['needs', t('hubFilterNeedsOk'), attentionSwarms.length],
                ] as const
              ).map(([key, label, count]) => (
                <button
                  key={key}
                  id={`${baseId}-hub-${key}`}
                  type="button"
                  role="tab"
                  aria-selected={filter === key}
                  onClick={() => setFilter(key)}
                  className="lb-tab-underline shrink-0 whitespace-nowrap"
                >
                  <span>{label}</span>
                  <span className="text-2xs font-normal tabular-nums lb-text-dim">{count}</span>
                </button>
              ))}
            </div>

            {visibleSwarms.length === 0 ? (
              <p className="py-14 text-center text-sm lb-text-muted">{t('hubEmptyFiltered')}</p>
            ) : (
              <ul className="mt-2">
                {visibleSwarms.map((sw) => (
                  <li key={sw.swarm_id}>
                    <SwarmRow
                      swarm={sw}
                      projectName={projectNames.get(sw.project_id) ?? sw.project_id}
                      onOpen={(target) => {
                        onSelectNode(target?.node_key ?? null);
                        onChangeInspectorTab(target?.stage === 'awaiting_merge' ? 'diff' : 'live');
                        onSelectSwarm(sw.swarm_id, sw.project_id);
                      }}
                    />
                  </li>
                ))}
              </ul>
            )}
          </section>
        )}
      </div>
    </div>
  );
}

/** One swarm: what it is, where, how far, and what it waits on you for. */
function SwarmRow({
  swarm: sw,
  projectName,
  onOpen,
}: {
  swarm: SwarmListItem;
  projectName: string;
  onOpen: (target: SwarmNodePreview | undefined) => void;
}) {
  const t = useT(swarmMsg);
  const live = sw.nodes?.filter((n) => n.member_state !== 'killed') ?? null;
  const finished = sw.status === 'DONE' || sw.status === 'CANCELLED';
  const isStuck = (n: SwarmNodePreview) => n.stage === 'blocked' || n.stage === 'failed';

  const merge = live
    ? live.filter((n) => n.stage === 'awaiting_merge').length
    : sw.node_counts.awaiting_merge;
  const quota = live ? live.filter((n) => n.member_state === 'paused_quota').length : 0;
  const stuck = live
    ? live.filter((n) => n.member_state !== 'paused_quota' && isStuck(n)).length
    : sw.node_counts.blocked + sw.node_counts.failed;
  const done = swarmReadyCount(sw);

  const target =
    live?.find((n) => n.stage === 'awaiting_merge') ??
    live?.find((n) => n.member_state === 'paused_quota' || isStuck(n)) ??
    live?.find((n) => n.stage === 'coding' || n.member_state === 'working') ??
    live?.[0] ??
    sw.nodes?.[0];

  const withCount = (label: string, n: number) => (n > 1 ? `${label} (${n})` : label);
  const waitsFor: string[] = [];
  if (!finished && sw.status === 'AWAITING_PLAN') waitsFor.push(t('attentionPlan'));
  else if (!finished) {
    if (merge > 0) waitsFor.push(withCount(t('attentionMerge'), merge));
    if (quota > 0) waitsFor.push(withCount(t('membersStatePausedQuota'), quota));
    if (stuck > 0) waitsFor.push(withCount(t('attentionBlocked'), stuck));
  }

  return (
    <button
      type="button"
      onClick={() => onOpen(target)}
      className="lb-row lb-card-deferred -mx-3 !w-[calc(100%+1.5rem)] !gap-4 px-3 py-3.5"
    >
      <Fellow
        archetype={safeArchetype(target?.fellow)}
        mood={target ? moodForStage(target.stage) : 'idle'}
        size={34}
        className="shrink-0"
      />
      <span className="min-w-0 flex-1">
        <span className="block truncate text-[15px] font-medium lb-text">{sw.title}</span>
        <span className="mt-0.5 flex min-w-0 flex-wrap gap-x-4 text-[13px] lb-text-muted">
          <span className="max-w-full truncate">{projectName}</span>
          {sw.node_counts.total > 0 && (
            <span className="tabular-nums lb-text-dim">
              {t('hubWorkerCount', { done, total: sw.node_counts.total })}
            </span>
          )}
          {waitsFor.map((what) => (
            <span key={what} className="lb-text-accent">
              {what}
            </span>
          ))}
        </span>
      </span>
      <span className="flex shrink-0 flex-col items-end gap-0.5 self-start text-[13px]">
        <span className="inline-flex items-center gap-2 lb-text-muted">
          <span aria-hidden="true" className="lb-dot" data-tone={swarmStatusTone(sw.status)} />
          <span className="max-sm:sr-only">{t(statusLabelKey(sw.status))}</span>
        </span>
        <span className="text-xs tabular-nums lb-text-dim">{fmtAgo(sw.updated_at)}</span>
      </span>
    </button>
  );
}

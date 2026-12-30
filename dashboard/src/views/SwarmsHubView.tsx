import { useEffect, useId, useMemo, useRef, useState } from 'react';
import {
  AlertTriangle,
  ArrowLeft,
  ArrowUp,
  ChevronRight,
  Crown,
  FolderGit2,
  GitFork,
  GitPullRequest,
  Settings2,
  Sparkles,
} from 'lucide-react';
import type { ProjectInfo } from '../api/client';
import {
  swarmApi,
  type SwarmAutonomyMode,
  type SwarmHierarchyPreset,
  type SwarmListItem,
  type SwarmNodeStage,
  type SwarmStatus,
} from '../api/swarm';
import { Fellow } from '../components/Fellow';
import { useT } from '../i18n';
import { swarmMsg } from '../i18n/messages/swarm';
import { swarmStore, useAllSwarms, useSwarmMeta } from '../live/swarmStore';
import type { Archetype, Mood } from '../mascot/crew';
import { sortSwarmsActiveFirst } from '../utils/projectRadar';
import { parseDelegationTokens } from './projects/ProjectComposer';
import { fmtAgo } from './projects/projectHelpers';
import { SwarmCommandCenter } from './projects/SwarmCommandCenter';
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

function needsAttention(s: SwarmListItem): boolean {
  if (s.status === 'DONE' || s.status === 'CANCELLED') return false;
  if (s.status === 'AWAITING_PLAN') return true;
  if (s.nodes) {
    return s.nodes.some(
      (n) =>
        n.member_state !== 'killed' &&
        (n.member_state === 'paused_quota' ||
          n.stage === 'awaiting_merge' ||
          n.stage === 'blocked' ||
          n.stage === 'failed'),
    );
  }
  return (
    s.node_counts.awaiting_merge > 0 ||
    s.node_counts.blocked > 0 ||
    s.node_counts.failed > 0
  );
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
    el.style.height = `${Math.min(el.scrollHeight, 128)}px`;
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
        <div className="lb-header-surface flex shrink-0 items-center justify-between gap-2 border-b px-3 py-2 sm:px-5">
          <div className="flex min-w-0 items-center gap-2">
            <button
              type="button"
              onClick={() => onSelectSwarm(null)}
              className="neu-btn inline-flex min-h-[34px] shrink-0 items-center gap-1.5 rounded-[var(--lb-radius-btn)] px-2.5 py-1 text-xs font-medium lb-text"
            >
              <ArrowLeft className="h-3.5 w-3.5" />
              <span>{t('hubBackToAll')}</span>
            </button>
            <span className="truncate font-mono text-xs lb-text-muted">
              {projectObj.name || projectObj.project_id}
            </span>
          </div>
          {pid && (
            <button
              type="button"
              onClick={() => onOpenProject(pid)}
              className="neu-btn inline-flex min-h-[34px] shrink-0 items-center gap-1.5 rounded-[var(--lb-radius-btn)] px-2.5 py-1 font-mono text-2xs lb-text-accent"
            >
              <FolderGit2 className="h-3.5 w-3.5" />
              <span>{t('hubOpenProject')}</span>
            </button>
          )}
        </div>

        <SwarmCommandCenter
          project={projectObj}
          selectedSwarmId={selectedSwarmId}
          selectedNodeKey={selectedNodeKey}
          inspectorTab={inspectorTab}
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
  const attentionSwarms = orderedSwarms.filter(needsAttention);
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
    }
  };

  return (
    <div className="lb-ops-scroll h-full w-full min-w-0 px-3 pt-4 pb-24 sm:px-6 sm:py-6 md:pb-8">
      <div className="mx-auto w-full min-w-0 max-w-5xl space-y-5">
        <div className="flex flex-wrap items-end justify-between gap-2">
          <div>
            <h1 className="flex items-center gap-2 text-lg font-bold tracking-tight sm:text-xl">
              <GitFork className="h-5 w-5 lb-text-accent" />
              <span>{t('hubTitle')}</span>
            </h1>
            <p className="mt-0.5 text-xs lb-text-muted sm:text-sm">{t('hubSubtitle')}</p>
          </div>
        </div>

        {/* Clean T3/Codex-inspired Swarm Composer with Auto-Repo & Regent Preset */}
        <section className="neu-panel rounded-[var(--lb-radius-card)] p-3.5 sm:p-4">
          <div className="mb-2.5 flex flex-wrap items-center justify-between gap-2">
            <select
              aria-label={t('hubProjectLabel')}
              value={targetProjectId}
              onChange={(e) => setTargetProjectId(e.target.value)}
              className="neu-well max-w-full truncate rounded-[var(--lb-radius-btn)] px-2.5 py-1.5 font-mono text-xs lb-text focus:outline-none sm:max-w-[280px]"
            >
              <option value={AUTO_PROJECT}>{t('hubAutoProject')}</option>
              {gitProjects.map((p) => (
                <option key={p.project_id} value={p.project_id}>
                  {p.name || p.project_id}
                </option>
              ))}
            </select>

            <div className="flex items-center gap-2">
              <div className="neu-well inline-flex rounded-[var(--lb-radius-btn)] p-0.5 font-mono text-2xs">
                {(
                  [
                    ['assisted', t('modeAssisted')],
                    ['auto', t('modeAuto')],
                  ] as const
                ).map(([m, label]) => (
                  <button
                    key={m}
                    type="button"
                    aria-pressed={autonomyMode === m}
                    onClick={() => setAutonomyMode(m)}
                    className={`rounded-[calc(var(--lb-radius-btn)-2px)] px-2.5 py-1 transition ${
                      autonomyMode === m ? 'neu-active lb-text-accent font-semibold' : 'lb-text-muted'
                    }`}
                  >
                    {label}
                  </button>
                ))}
              </div>

              <div className="neu-well inline-flex items-center rounded-[var(--lb-radius-btn)] p-0.5 font-mono text-2xs">
                {[1, 2, 3, 4].map((n) => (
                  <button
                    key={n}
                    type="button"
                    aria-pressed={concurrency === n}
                    onClick={() => setConcurrency(n)}
                    className={`rounded-[calc(var(--lb-radius-btn)-2px)] px-2 py-1 tabular-nums transition ${
                      concurrency === n ? 'neu-active lb-text-accent font-semibold' : 'lb-text-muted'
                    }`}
                  >
                    {n}x
                  </button>
                ))}
              </div>
            </div>
          </div>

          <form
            onSubmit={(e) => {
              e.preventDefault();
              void submit();
            }}
            className="neu-composer flex flex-col gap-2 rounded-[var(--lb-radius-card)] p-2.5 sm:flex-row sm:items-end sm:p-2"
          >
            <textarea
              ref={goalRef}
              rows={2}
              value={goal}
              onChange={(e) => setGoal(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === 'Enter' && !e.shiftKey && !e.nativeEvent.isComposing) {
                  e.preventDefault();
                  void submit();
                }
              }}
              placeholder={t('hubGoalPlaceholder')}
              className="max-h-32 min-h-[44px] w-full flex-1 resize-none overflow-y-hidden bg-transparent px-2 py-1 text-[16px] leading-snug focus:outline-none sm:text-sm"
            />
            <button
              type="submit"
              disabled={!goal.trim() || submitting}
              className="neu-btn-gold inline-flex min-h-[38px] shrink-0 items-center justify-center gap-1.5 self-end rounded-[var(--lb-radius-btn)] px-3.5 text-xs font-semibold disabled:opacity-40 sm:self-auto"
            >
              <ArrowUp className="h-3.5 w-3.5" />
              <span>{t('composerSubmitSwarm')}</span>
            </button>
          </form>

          {/* Regent -> Domain Leads -> 1 Agent/Task Preset Strip (Opt-in Suggestion on Commercial) */}
          {preset && (
            <div className="mt-3 border-t border-[var(--lb-border)] pt-2.5">
              {preset.suggested && !preset.enabled ? (
                <div className="flex flex-col gap-2 rounded-[var(--lb-radius-btn)] border border-[color:var(--lb-accent)]/30 bg-[color:rgba(var(--lb-accent-rgb),0.06)] px-3 py-2.5 sm:flex-row sm:items-center sm:justify-between">
                  <div className="min-w-0">
                    <p className="flex items-center gap-1.5 text-xs font-semibold lb-text-accent">
                      <Crown className="h-3.5 w-3.5 shrink-0" />
                      <span>{t('hubHierarchySuggestedTitle')}</span>
                    </p>
                    <p className="mt-0.5 text-2xs leading-relaxed lb-text-muted">
                      {t('hubHierarchySuggestedBody')}
                    </p>
                  </div>
                  <button
                    type="button"
                    disabled={savingPreset}
                    onClick={() => void togglePresetEnabled(true)}
                    className="neu-btn-gold shrink-0 self-start rounded-[var(--lb-radius-btn)] px-3 py-1.5 text-xs font-semibold sm:self-center"
                  >
                    {t('hubHierarchyEnable')}
                  </button>
                </div>
              ) : (
                <div className="flex flex-wrap items-center justify-between gap-2 text-2xs">
                  <div className="flex items-center gap-2 font-mono lb-text-muted">
                    <Crown
                      className={`h-3.5 w-3.5 shrink-0 ${preset.enabled ? 'lb-text-accent' : 'lb-text-dim'}`}
                    />
                    <span>
                      {preset.enabled
                        ? t('hubHierarchyActiveLabel', { n: preset.domain_leads.length })
                        : t('hubHierarchyPausedLabel')}
                    </span>
                  </div>
                  <div className="flex items-center gap-2">
                    <button
                      type="button"
                      onClick={() => setPresetOpen((v) => !v)}
                      className="inline-flex items-center gap-1 font-mono text-2xs lb-text-muted hover:lb-text"
                    >
                      <Settings2 className="h-3 w-3" />
                      <span>{t('hubHierarchyConfigure')}</span>
                    </button>
                    <button
                      type="button"
                      disabled={savingPreset}
                      onClick={() => void togglePresetEnabled(!preset.enabled)}
                      className="font-mono text-2xs lb-text-accent hover:underline"
                    >
                      {preset.enabled ? t('hubHierarchyDisable') : t('hubHierarchyEnable')}
                    </button>
                  </div>
                </div>
              )}

              {presetOpen && (
                <div className="neu-well mt-2 grid grid-cols-1 gap-2 rounded-[var(--lb-radius-btn)] p-2.5 sm:grid-cols-3">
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
                      lead.preferred_source === 'auto'
                        ? t('leadSourceAuto')
                        : lead.preferred_source;
                    return (
                      <div key={lead.id} className="space-y-0.5 text-2xs">
                        <p className="font-semibold lb-text">{displayTitle}</p>
                        <p className="font-mono lb-text-dim">
                          {t('hubHierarchyLeadSummary', {
                            role: displayRole,
                            source: displaySource,
                          })}
                        </p>
                      </div>
                    );
                  })}
                </div>
              )}
            </div>
          )}

          {dispatchNotice && (
            <p className="mt-2 font-mono text-2xs text-emerald-300">{dispatchNotice}</p>
          )}
          {error && <p className="mt-2 font-mono text-xs text-rose-300">{error}</p>}
        </section>

        {/* Single-Row Filter Tabs */}
        <div
          role="tablist"
          aria-label={t('hubTitle')}
          onKeyDown={handleTabKeyDown}
          className="lb-tab-rail flex items-center gap-6 overflow-x-auto border-b border-[var(--lb-border)]"
        >
          {(
            [
              ['all', t('hubFilterAll', { n: swarms.length })],
              ['active', t('hubFilterActive', { n: activeSwarms.length })],
              ['needs', t('hubFilterNeedsOk', { n: attentionSwarms.length })],
            ] as const
          ).map(([key, label]) => (
            <button
              key={key}
              id={`${baseId}-hub-${key}`}
              type="button"
              role="tab"
              aria-selected={filter === key}
              onClick={() => setFilter(key)}
              className="lb-tab-underline shrink-0 whitespace-nowrap"
            >
              {label}
            </button>
          ))}
        </div>

        {/* Calm, Light Swarm List */}
        {visibleSwarms.length === 0 ? (
          swarms.length > 0 ? (
            <div className="neu-well rounded-[var(--lb-radius-card)] p-8 text-center text-xs lb-text-muted">
              {t('hubEmptyFiltered')}
            </div>
          ) : (
            <div className="space-y-4">
              <div className="grid grid-cols-1 gap-3 md:grid-cols-3">
                {(
                  [
                    [t('hubHowStep1Title'), t('hubHowStep1Body')],
                    [t('hubHowStep2Title'), t('hubHowStep2Body')],
                    [t('hubHowStep3Title'), t('hubHowStep3Body')],
                  ] as const
                ).map(([title, desc]) => (
                  <div key={title} className="neu-card rounded-[var(--lb-radius-card)] p-4">
                    <h2 className="text-sm font-semibold lb-text-accent">{title}</h2>
                    <p className="mt-1 text-xs leading-relaxed lb-text-muted">{desc}</p>
                  </div>
                ))}
              </div>

              <div className="flex flex-wrap gap-2">
                {[t('hubStarter1'), t('hubStarter2')].map((prompt) => (
                  <button
                    key={prompt}
                    type="button"
                    onClick={() => {
                      setGoal(prompt);
                      requestAnimationFrame(() => goalRef.current?.focus());
                    }}
                    className="neu-well inline-flex items-center gap-1.5 rounded-[var(--lb-radius-btn)] border border-[var(--lb-border-strong)] px-3 py-1.5 text-left text-xs lb-text-muted transition hover:border-[color:var(--lb-accent)]/50 hover:lb-text"
                  >
                    <Sparkles className="h-3 w-3 shrink-0 lb-text-accent" />
                    <span>{prompt}</span>
                  </button>
                ))}
              </div>
            </div>
          )
        ) : (
          <div className="grid grid-cols-1 gap-3 md:grid-cols-2">
            {visibleSwarms.map((sw) => {
              const liveNodes = sw.nodes
                ? sw.nodes.filter((n) => n.member_state !== 'killed')
                : null;
              const mergeCount = liveNodes
                ? liveNodes.filter((n) => n.stage === 'awaiting_merge').length
                : sw.node_counts.awaiting_merge;
              const pausedQuotaCount = liveNodes
                ? liveNodes.filter((n) => n.member_state === 'paused_quota').length
                : 0;
              const blockedCount = liveNodes
                ? liveNodes.filter(
                    (n) =>
                      n.member_state !== 'paused_quota' &&
                      (n.stage === 'blocked' || n.stage === 'failed'),
                  ).length
                : Math.max(
                    0,
                    sw.node_counts.blocked + sw.node_counts.failed - pausedQuotaCount,
                  );
              const activeCount = liveNodes
                ? liveNodes.filter(
                    (n) =>
                      n.member_state === 'working' ||
                      (n.member_state !== 'paused_quota' &&
                        (n.stage === 'coding' ||
                          n.stage === 'verifying' ||
                          n.stage === 'reviewing')),
                  ).length
                : sw.node_counts.coding + sw.node_counts.verifying + sw.node_counts.reviewing;
              const isSwarmFinished = sw.status === 'DONE' || sw.status === 'CANCELLED';
              const waitingCount = liveNodes
                ? liveNodes.filter(
                    (n) =>
                      n.member_state === 'waiting' &&
                      n.stage !== 'coding' &&
                      n.stage !== 'verifying' &&
                      n.stage !== 'reviewing' &&
                      !(isSwarmFinished && n.stage === 'done'),
                  ).length
                : sw.node_counts.queued;
              const isPlanPending = sw.status === 'AWAITING_PLAN';
              const targetNode =
                liveNodes?.find((n) => n.stage === 'awaiting_merge') ??
                liveNodes?.find(
                  (n) =>
                    n.member_state === 'paused_quota' ||
                    n.stage === 'blocked' ||
                    n.stage === 'failed',
                ) ??
                liveNodes?.find(
                  (n) => n.stage === 'coding' || n.member_state === 'working',
                ) ??
                liveNodes?.[0] ??
                sw.nodes?.[0];
              const doneCount = liveNodes
                ? liveNodes.filter(
                    (n) => n.member_state === 'done' || (isSwarmFinished && n.stage === 'done'),
                  ).length
                : sw.node_counts.done;
              const progressPct =
                sw.node_counts.total > 0
                  ? Math.round((doneCount / sw.node_counts.total) * 100)
                  : 0;

              return (
                <button
                  key={sw.swarm_id}
                  type="button"
                  onClick={() => {
                    onSelectNode(targetNode?.node_key ?? null);
                    onChangeInspectorTab(targetNode?.stage === 'awaiting_merge' ? 'diff' : 'live');
                    onSelectSwarm(sw.swarm_id, sw.project_id);
                  }}
                  className="neu-card lb-card-deferred group flex flex-col justify-between gap-3 rounded-[var(--lb-radius-card)] p-4 text-left transition hover:border-[color:var(--lb-accent)]/50"
                >
                  <div className="flex items-start gap-3">
                    <Fellow
                      archetype={safeArchetype(targetNode?.fellow)}
                      mood={targetNode ? moodForStage(targetNode.stage) : 'idle'}
                      size={32}
                      className="mt-0.5 shrink-0"
                    />
                    <div className="min-w-0 flex-1">
                      <div className="flex items-center justify-between gap-2">
                        <span className="truncate font-mono text-2xs font-semibold lb-text-accent">
                          {projectNames.get(sw.project_id) ?? sw.project_id}
                        </span>
                        <span className="inline-flex shrink-0 items-center gap-1 font-mono text-2xs lb-text-dim tabular-nums">
                          <span>{fmtAgo(sw.updated_at)}</span>
                          <ChevronRight className="h-3.5 w-3.5 transition group-hover:translate-x-0.5 group-hover:text-[color:var(--lb-accent)]" />
                        </span>
                      </div>
                      <h2 className="mt-0.5 line-clamp-1 text-sm font-semibold lb-text">
                        {sw.title}
                      </h2>
                      <div className="mt-1.5 flex flex-wrap items-center gap-x-2 gap-y-0.5 font-mono text-2xs">
                        <span className="inline-flex items-center gap-1.5 lb-text-muted">
                          <span
                            className={`h-2 w-2 rounded-full ${
                              sw.status === 'RUNNING'
                                ? 'animate-pulse bg-[color:var(--lb-accent)]'
                                : sw.status === 'DONE'
                                  ? 'bg-emerald-400'
                                  : sw.status === 'FAILED'
                                    ? 'bg-rose-400'
                                    : 'bg-amber-400'
                            }`}
                          />
                          <span>{t(statusLabelKey(sw.status))}</span>
                        </span>
                        {sw.node_counts.total > 0 && (
                          <>
                            <span className="lb-text-dim" aria-hidden="true">
                              ·
                            </span>
                            <span className="lb-text-dim tabular-nums">
                              {t('hubWorkerCount', {
                                done: doneCount,
                                total: sw.node_counts.total,
                              })}
                            </span>
                          </>
                        )}
                        {activeCount > 0 && (
                          <>
                            <span className="lb-text-dim" aria-hidden="true">
                              ·
                            </span>
                            <span className="lb-text-accent tabular-nums">
                              {t('opsActiveCount', { n: activeCount })}
                            </span>
                          </>
                        )}
                        {waitingCount > 0 && sw.status === 'RUNNING' && (
                          <>
                            <span className="lb-text-dim" aria-hidden="true">
                              ·
                            </span>
                            <span className="lb-text-dim tabular-nums">
                              {waitingCount} {t('membersStateWaiting').toLowerCase()}
                            </span>
                          </>
                        )}
                      </div>
                    </div>
                  </div>

                  {sw.node_counts.total > 0 && (
                    <div className="h-1 w-full overflow-hidden rounded-[2px] bg-[var(--lb-well)]">
                      <div
                        className="h-full bg-[color:var(--lb-accent)] transition-all duration-300"
                        style={{ width: `${progressPct}%` }}
                      />
                    </div>
                  )}

                  {(isPlanPending ||
                    mergeCount > 0 ||
                    pausedQuotaCount > 0 ||
                    blockedCount > 0) && (
                    <div className="flex flex-wrap items-center gap-3 border-t border-[var(--lb-border)] pt-2 font-mono text-2xs">
                      {isPlanPending && (
                        <span className="inline-flex items-center gap-1 font-semibold lb-text-accent">
                          <GitFork className="h-3 w-3" />
                          {t('attentionPlan')}
                        </span>
                      )}
                      {mergeCount > 0 && (
                        <span className="inline-flex items-center gap-1 font-semibold text-emerald-300">
                          <GitPullRequest className="h-3 w-3" />
                          {t('attentionMerge')} ({mergeCount})
                        </span>
                      )}
                      {pausedQuotaCount > 0 && (
                        <span className="inline-flex items-center gap-1 font-semibold text-amber-300">
                          <AlertTriangle className="h-3 w-3" />
                          {t('membersStatePausedQuota')} ({pausedQuotaCount})
                        </span>
                      )}
                      {blockedCount > 0 && (
                        <span className="inline-flex items-center gap-1 font-semibold text-amber-300">
                          <AlertTriangle className="h-3 w-3" />
                          {t('attentionBlocked')} ({blockedCount})
                        </span>
                      )}
                    </div>
                  )}
                </button>
              );
            })}
          </div>
        )}
      </div>
    </div>
  );
}

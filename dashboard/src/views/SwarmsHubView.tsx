import { useEffect, useId, useMemo, useRef, useState } from 'react';
import {
  AlertTriangle,
  ArrowLeft,
  ArrowUp,
  ChevronRight,
  FolderGit2,
  GitFork,
  GitPullRequest,
  Sparkles,
} from 'lucide-react';
import type { ProjectInfo } from '../api/client';
import type {
  SwarmAutonomyMode,
  SwarmListItem,
  SwarmNodeStage,
  SwarmStatus,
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

function needsAttention(s: SwarmListItem): boolean {
  if (s.status === 'DONE' || s.status === 'CANCELLED') return false;
  return (
    s.status === 'AWAITING_PLAN' ||
    s.node_counts.awaiting_merge > 0 ||
    s.node_counts.blocked > 0 ||
    s.node_counts.failed > 0
  );
}

function isSwarmActive(s: SwarmListItem): boolean {
  return s.status === 'PLANNING' || s.status === 'AWAITING_PLAN' || s.status === 'RUNNING' || s.status === 'PAUSED';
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

  const [targetProjectId, setTargetProjectId] = useState<string>('');
  const [autonomyMode, setAutonomyMode] = useState<SwarmAutonomyMode>('assisted');
  const [concurrency, setConcurrency] = useState(3);
  const [goal, setGoal] = useState('');
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [filter, setFilter] = useState<HubFilter>('all');

  useEffect(() => {
    if (defaultProjectId && gitProjects.some((p) => p.project_id === defaultProjectId)) {
      setTargetProjectId(defaultProjectId);
      return;
    }
    if (!targetProjectId || !gitProjects.some((p) => p.project_id === targetProjectId)) {
      const sorted = [...gitProjects].sort(
        (a, b) => (b.last_activity_at ?? 0) - (a.last_activity_at ?? 0),
      );
      setTargetProjectId(sorted[0]?.project_id ?? '');
    }
  }, [defaultProjectId, gitProjects, targetProjectId]);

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

  // If a specific swarm is focused, show SwarmCommandCenter inline with breadcrumb back to all swarms.
  if (selectedSwarmId) {
    const listRecord = swarms.find((s) => s.swarm_id === selectedSwarmId);
    const pid = selectedMeta?.project_id ?? listRecord?.project_id ?? targetProjectId;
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
              className="neu-btn inline-flex items-center gap-1.5 rounded-[var(--lb-radius-btn)] px-2.5 py-1 text-xs font-medium lb-text"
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
              className="neu-btn inline-flex shrink-0 items-center gap-1 rounded-[var(--lb-radius-btn)] px-2.5 py-1 font-mono text-2xs lb-text-accent"
            >
              <FolderGit2 className="h-3 w-3" />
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

  const orderedSwarms = useMemo(() => sortSwarmsActiveFirst(swarms), [swarms]);
  const activeSwarms = orderedSwarms.filter(isSwarmActive);
  const attentionSwarms = orderedSwarms.filter(needsAttention);
  const visibleSwarms =
    filter === 'active' ? activeSwarms : filter === 'needs' ? attentionSwarms : orderedSwarms;

  const submit = async () => {
    const parsed = parseDelegationTokens(goal);
    if (!parsed.cleanText || !targetProjectId || submitting) return;
    setError(null);
    setSubmitting(true);
    try {
      const snap = await swarmStore.createSwarm(targetProjectId, {
        goal: parsed.cleanText,
        autonomy_mode: autonomyMode,
        max_concurrency: concurrency,
        auto_start: autonomyMode === 'auto',
        source_hint: parsed.sourceHint,
      });
      setGoal('');
      onSelectNode(snap.nodes[0]?.node_key ?? null);
      onChangeInspectorTab('live');
      onSelectSwarm(snap.swarm.swarm_id, targetProjectId);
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

  const projectNames = new Map(projects.map((p) => [p.project_id, p.name || p.project_id]));

  return (
    <div className="lb-ops-scroll h-full w-full min-w-0 px-3 pt-4 pb-24 sm:px-6 sm:py-5 md:pb-6">
      <div className="mx-auto w-full min-w-0 max-w-6xl space-y-5">
        <div className="flex flex-wrap items-end justify-between gap-3">
          <div>
            <h2 className="flex items-center gap-2 text-xl font-bold tracking-tight sm:text-2xl">
              <GitFork className="h-5 w-5 lb-text-accent" />
              <span>{t('hubTitle')}</span>
            </h2>
            <p className="mt-1 text-sm lb-text-muted">{t('hubSubtitle')}</p>
          </div>
        </div>

        {/* Quick Swarm Launcher */}
        <section className="neu-panel rounded-[var(--lb-radius-card)] p-3.5 sm:p-4">
          <div className="mb-2.5 flex flex-wrap items-center justify-between gap-2">
            <span className="inline-flex items-center gap-1.5 font-mono text-2xs font-semibold uppercase tracking-[0.1em] lb-text-accent">
              <Sparkles className="h-3.5 w-3.5" />
              {t('hubLaunchTitle')}
            </span>

            <div className="flex flex-wrap items-center gap-2">
              {gitProjects.length > 0 && (
                <select
                  aria-label={t('hubProjectLabel')}
                  value={targetProjectId}
                  onChange={(e) => setTargetProjectId(e.target.value)}
                  className="neu-well max-w-[220px] truncate rounded-[var(--lb-radius-btn)] px-2.5 py-1 font-mono text-xs focus:outline-none"
                >
                  {gitProjects.map((p) => (
                    <option key={p.project_id} value={p.project_id}>
                      {p.name || p.project_id}
                    </option>
                  ))}
                </select>
              )}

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
                    className={`rounded-[calc(var(--lb-radius-btn)-2px)] px-2 py-0.5 transition ${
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
                    className={`rounded-[calc(var(--lb-radius-btn)-2px)] px-2 py-0.5 tabular-nums transition ${
                      concurrency === n ? 'neu-active lb-text-accent font-semibold' : 'lb-text-muted'
                    }`}
                  >
                    {n}x
                  </button>
                ))}
              </div>
            </div>
          </div>

          {gitProjects.length === 0 ? (
            <p className="py-2 text-xs lb-text-muted">{t('hubNoGitProjects')}</p>
          ) : (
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
                className="max-h-32 min-h-[44px] w-full flex-1 resize-none overflow-y-hidden bg-transparent px-2 py-1 text-sm leading-snug focus:outline-none"
              />
              <button
                type="submit"
                disabled={!goal.trim() || !targetProjectId || submitting}
                className="neu-btn-gold inline-flex min-h-[38px] shrink-0 items-center justify-center gap-1.5 self-end rounded-[var(--lb-radius-btn)] px-3.5 text-xs font-semibold disabled:opacity-40 sm:self-auto"
              >
                <ArrowUp className="h-3.5 w-3.5" />
                <span>{t('composerSubmitSwarm')}</span>
              </button>
            </form>
          )}

          {error && <p className="mt-2 font-mono text-xs text-rose-300">{error}</p>}
        </section>

        {/* Filter Tabs */}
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

        {/* Swarms Grid or Guided Empty State */}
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
                  <div
                    key={title}
                    className="neu-card rounded-[var(--lb-radius-card)] p-4"
                  >
                    <h2 className="text-sm font-semibold lb-text-accent">{title}</h2>
                    <p className="mt-1 text-xs leading-relaxed lb-text-muted">{desc}</p>
                  </div>
                ))}
              </div>

              {gitProjects.length > 0 && (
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
              )}
            </div>
          )
        ) : (
          <div className="grid grid-cols-1 gap-3.5 md:grid-cols-2">
            {visibleSwarms.map((sw) => {
              const mergeCount = sw.node_counts.awaiting_merge;
              const blockedCount = sw.node_counts.blocked + sw.node_counts.failed;
              const isPlanPending = sw.status === 'AWAITING_PLAN';
              const targetNode =
                sw.nodes?.find(
                  (n) =>
                    n.stage === 'awaiting_merge' ||
                    n.stage === 'blocked' ||
                    n.stage === 'failed' ||
                    n.stage === 'coding',
                ) ?? sw.nodes?.[0];

              return (
                <button
                  key={sw.swarm_id}
                  type="button"
                  onClick={() => {
                    onSelectNode(targetNode?.node_key ?? null);
                    onChangeInspectorTab(targetNode?.stage === 'awaiting_merge' ? 'diff' : 'live');
                    onSelectSwarm(sw.swarm_id, sw.project_id);
                  }}
                  className="neu-card group flex flex-col justify-between gap-3 rounded-[var(--lb-radius-card)] p-4 text-left transition hover:border-[color:var(--lb-accent)]/45"
                >
                  <div>
                    <div className="flex items-start justify-between gap-2">
                      <div className="min-w-0">
                        <div className="flex items-center gap-2 font-mono text-2xs lb-text-dim">
                          <span className="truncate font-semibold lb-text-accent">
                            {projectNames.get(sw.project_id) ?? sw.project_id}
                          </span>
                          <span>·</span>
                          <span>{fmtAgo(sw.updated_at)}</span>
                        </div>
                        <h2 className="mt-1 line-clamp-1 text-base font-semibold lb-text">
                          {sw.title}
                        </h2>
                      </div>
                      <ChevronRight className="h-4 w-4 shrink-0 lb-text-dim transition group-hover:translate-x-0.5 group-hover:text-[color:var(--lb-accent)]" />
                    </div>

                    <div className="mt-2 flex flex-wrap items-center gap-3 font-mono text-2xs">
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
                        <span className="lb-text-dim tabular-nums">
                          {t('hubWorkerCount', {
                            done: sw.node_counts.done,
                            total: sw.node_counts.total,
                          })}
                        </span>
                      )}
                    </div>

                    {sw.nodes && sw.nodes.length > 0 && (
                      <div className="mt-3 grid grid-cols-1 gap-1.5 sm:grid-cols-2">
                        {sw.nodes.slice(0, 4).map((n) => (
                          <div
                            key={n.node_key}
                            className="neu-well flex items-center gap-2 rounded-[var(--lb-radius-btn)] px-2 py-1.5"
                          >
                            <Fellow
                              archetype={safeArchetype(n.fellow)}
                              mood={moodForStage(n.stage)}
                              size={22}
                              className="shrink-0"
                            />
                            <div className="min-w-0 flex-1">
                              <p className="truncate text-xs font-medium lb-text">{n.title}</p>
                              <p className="truncate font-mono text-2xs lb-text-dim">
                                {t(stageLabelKey(n.stage))} · {n.preferred_source}
                              </p>
                            </div>
                          </div>
                        ))}
                      </div>
                    )}
                  </div>

                  {(isPlanPending || mergeCount > 0 || blockedCount > 0) && (
                    <div className="flex flex-wrap items-center gap-2 border-t border-[var(--lb-border)] pt-2 font-mono text-2xs">
                      {isPlanPending && (
                        <span className="inline-flex items-center gap-1 lb-text-accent font-semibold">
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

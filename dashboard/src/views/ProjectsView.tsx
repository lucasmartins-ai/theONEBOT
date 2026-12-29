import { useEffect, useMemo, useRef, useState } from 'react';
import { Archive, ArchiveRestore, ChevronRight, FolderGit2, GitFork, Search, Sparkles } from 'lucide-react';
import {
  api,
  type ClaudeProfileInfo,
  type ExternalSession,
  type ExternalSource,
  type FollowUpSuggestionItem,
  type ProjectInfo,
  type ProjectRadarResponse,
  type TaskItem,
} from '../api/client';
import type { SwarmListItem } from '../api/swarm';
import { useBusyPlaces } from '../components/MascotHub';
import { useT } from '../i18n';
import { projectsMsg } from '../i18n/messages/projects';
import { useAllSwarms } from '../live/swarmStore';
import { filterFollowUpsFuzzy, sortProjectsActiveFirst } from '../utils/projectRadar';
import type { UiMode } from '../utils/uiMode';
import { ProjectShell, type ProjectFocusTarget } from './projects/ProjectShell';
import { fmtAgo } from './projects/projectHelpers';
import type { InspectorTab } from './projects/WorkerInspector';

function isSwarmActive(s: SwarmListItem): boolean {
  return (
    s.status === 'PLANNING' ||
    s.status === 'AWAITING_PLAN' ||
    s.status === 'RUNNING' ||
    s.status === 'PAUSED'
  );
}

function swarmNeedsAttention(s: SwarmListItem): boolean {
  if (s.status === 'DONE' || s.status === 'CANCELLED') return false;
  return (
    s.status === 'AWAITING_PLAN' ||
    s.node_counts.awaiting_merge > 0 ||
    s.node_counts.blocked > 0 ||
    s.node_counts.failed > 0
  );
}

function shortenRepoPath(raw: string): string {
  const clean = raw.replace(/\/+$/, '');
  const parts = clean.split('/').filter(Boolean);
  if (parts.length <= 2) return raw;
  return `…/${parts.slice(-2).join('/')}`;
}

interface ProjectsViewProps {
  projects: ProjectInfo[];
  activeProjectId: string | null;
  tasks: TaskItem[];
  externalSessions: ExternalSession[];
  claudeProfiles?: ClaudeProfileInfo[];
  selectedSession: { source: string; sessionId: string } | null;
  draftSource: ExternalSource;
  liveEventVersion: number;
  uiMode?: UiMode;
  listResetTick?: number;
  focusTarget?: ProjectFocusTarget | null;
  projectRadar?: ProjectRadarResponse | null;
  onSelectProject: (projectId: string | null) => void;
  onOpenSwarm?: (
    swarmId: string,
    projectId: string,
    nodeKey?: string | null,
    tab?: InspectorTab,
  ) => void;
  onToggleProjectArchive?: (projectId: string, archived: boolean, reason?: string) => void | Promise<void>;
  onDismissArchiveSuggestion?: (projectId: string) => void | Promise<void>;
  onRunFollowUp?: (item: FollowUpSuggestionItem) => void;
  onSelectSession: (session: { source: string; sessionId: string } | null) => void;
  onChangeDraftSource: (source: ExternalSource) => void;
  onStartProjectChat: (project: ProjectInfo) => void;
  onOpenProjectTerminal: (project: ProjectInfo) => void;
  onRefresh: () => void;
}

export function ProjectsView({
  projects,
  activeProjectId,
  tasks,
  externalSessions,
  claudeProfiles = [],
  selectedSession,
  draftSource,
  liveEventVersion,
  uiMode = 'advanced',
  listResetTick = 0,
  focusTarget = null,
  projectRadar = null,
  onSelectProject,
  onOpenSwarm,
  onToggleProjectArchive,
  onDismissArchiveSuggestion,
  onRunFollowUp,
  onSelectSession,
  onChangeDraftSource,
  onStartProjectChat,
  onOpenProjectTerminal,
  onRefresh,
}: ProjectsViewProps) {
  const t = useT(projectsMsg);
  const isSimple = uiMode === 'simple';
  const allSwarms = useAllSwarms();
  const busy = useBusyPlaces();

  const swarmsByProject = useMemo(() => {
    const map = new Map<string, { active: number; attention: number; total: number }>();
    for (const s of allSwarms) {
      const cur = map.get(s.project_id) ?? { active: 0, attention: 0, total: 0 };
      cur.total += 1;
      if (isSwarmActive(s)) cur.active += 1;
      if (swarmNeedsAttention(s)) cur.attention += 1;
      map.set(s.project_id, cur);
    }
    return map;
  }, [allSwarms]);

  const highlightSwarms = useMemo(
    () =>
      allSwarms.filter((s) => isSwarmActive(s) || swarmNeedsAttention(s)).slice(0, 4),
    [allSwarms],
  );
  const totalActiveSwarms = useMemo(
    () => allSwarms.filter(isSwarmActive).length,
    [allSwarms],
  );
  const totalAttentionSwarms = useMemo(
    () => allSwarms.filter(swarmNeedsAttention).length,
    [allSwarms],
  );

  const activeProject = useMemo(
    () => projects.find((p) => p.project_id === activeProjectId) ?? null,
    [projects, activeProjectId],
  );

  const [overviewSearch, setOverviewSearch] = useState('');
  const [overviewSource, setOverviewSource] = useState<
    'all' | ExternalSource | 'configured' | 'archived'
  >('all');
  const [radarQuery, setRadarQuery] = useState('');
  const [queriedRadar, setQueriedRadar] = useState<{
    query: string;
    items: FollowUpSuggestionItem[];
  } | null>(null);
  const [showAllRadar, setShowAllRadar] = useState(false);
  const radarReqSeqRef = useRef(0);

  useEffect(() => {
    const q = radarQuery.trim();
    if (!q) {
      radarReqSeqRef.current += 1;
      setQueriedRadar(null);
      return;
    }
    const seq = ++radarReqSeqRef.current;
    const timer = window.setTimeout(() => {
      void api
        .projectRadar({ q, limit: 24 })
        .then((res) => {
          if (radarReqSeqRef.current === seq) {
            setQueriedRadar({ query: q, items: res.follow_ups });
          }
        })
        .catch(() => {});
    }, 250);
    return () => window.clearTimeout(timer);
  }, [radarQuery]);

  const activeTaskByProject = useMemo(() => {
    const map = new Map<string, { active: number }>();
    for (const tk of tasks) {
      if (!tk.project_id) continue;
      if (!['DONE', 'FAILED', 'CANCELLED'].includes(tk.status)) {
        const cur = map.get(tk.project_id) ?? { active: 0 };
        cur.active += 1;
        map.set(tk.project_id, cur);
      }
    }
    return map;
  }, [tasks]);

  const busyProjectIds = useMemo(() => {
    const set = new Set<string>();
    for (const s of externalSessions) {
      if (busy.sessions.has(`${s.source}:${s.session_id}`)) {
        set.add(s.project_id);
      }
    }
    return set;
  }, [externalSessions, busy.sessions]);

  const archivedIds = useMemo(
    () => new Set(Object.keys(projectRadar?.archived ?? {})),
    [projectRadar?.archived],
  );

  const overviewProjects = useMemo(() => {
    const q = overviewSearch.trim().toLowerCase();
    return projects.filter((p) => {
      if (p.project_id.startsWith('tsk_') || p.repo_path.includes('/runtime/worktrees/')) {
        return false;
      }
      if (!isSimple) {
        if (overviewSource === 'configured' && !p.configured) return false;
        if (overviewSource === 'claude-code' && (p.counts?.claude ?? 0) === 0) return false;
        if (overviewSource === 'antigravity' && (p.counts?.antigravity ?? 0) === 0) return false;
        if (overviewSource === 'codex-cli' && (p.counts?.codex ?? 0) === 0) return false;
        if (overviewSource === 'grok-build' && (p.counts?.grok ?? 0) === 0) return false;
      }
      if (!q) return true;
      return (
        p.project_id.toLowerCase().includes(q) ||
        (p.name ?? '').toLowerCase().includes(q) ||
        (!isSimple && p.repo_path.toLowerCase().includes(q))
      );
    });
  }, [projects, overviewSearch, overviewSource, isSimple]);

  const { active: activeOverviewProjects, archived: archivedOverviewProjects } = useMemo(
    () =>
      sortProjectsActiveFirst(overviewProjects, {
        archivedIds,
        swarmByProject: swarmsByProject,
        taskByProject: activeTaskByProject,
        busyProjectIds,
      }),
    [overviewProjects, archivedIds, swarmsByProject, activeTaskByProject, busyProjectIds],
  );

  const displayedOverviewProjects =
    overviewSource === 'archived' ? archivedOverviewProjects : activeOverviewProjects;

  const displayedFollowUps = useMemo(() => {
    const q = radarQuery.trim();
    if (q) {
      if (queriedRadar && queriedRadar.query === q) {
        return queriedRadar.items;
      }
      return filterFollowUpsFuzzy(projectRadar?.follow_ups ?? [], q);
    }
    return projectRadar?.follow_ups ?? [];
  }, [radarQuery, projectRadar?.follow_ups, queriedRadar]);

  const domainMeta = (domain: string) => {
    switch (domain) {
      case 'security':
        return { label: t('domainSecurity'), cls: 'border-rose-400/35 bg-rose-500/12 text-rose-300' };
      case 'bugs':
        return { label: t('domainBugs'), cls: 'border-amber-400/35 bg-amber-500/12 text-amber-300' };
      case 'performance':
        return { label: t('domainPerformance'), cls: 'border-sky-400/35 bg-sky-500/12 text-sky-300' };
      case 'release':
        return { label: t('domainRelease'), cls: 'border-emerald-400/35 bg-emerald-500/12 text-emerald-300' };
      case 'content':
        return { label: t('domainContent'), cls: 'border-violet-400/35 bg-violet-500/12 text-violet-300' };
      default:
        return { label: t('domainFollowup'), cls: 'border-[var(--lb-border-strong)] bg-[var(--lb-surface-hi)] lb-text-accent' };
    }
  };

  if (activeProject) {
    const projectFollowUps = (projectRadar?.follow_ups ?? []).filter(
      (f) => f.project_id === activeProject.project_id,
    );
    const projectArchiveSuggestion =
      (projectRadar?.archive_suggestions ?? []).find(
        (s) => s.project_id === activeProject.project_id,
      ) ?? null;
    return (
      <ProjectShell
        project={activeProject}
        tasks={tasks}
        externalSessions={externalSessions}
        claudeProfiles={claudeProfiles}
        selectedSession={selectedSession}
        draftSource={draftSource}
        liveEventVersion={liveEventVersion}
        uiMode={uiMode}
        listResetTick={listResetTick}
        focusTarget={focusTarget}
        isArchived={archivedIds.has(activeProject.project_id)}
        archiveSuggestion={projectArchiveSuggestion}
        followUps={projectFollowUps}
        onToggleProjectArchive={onToggleProjectArchive}
        onDismissArchiveSuggestion={onDismissArchiveSuggestion}
        onRunFollowUp={onRunFollowUp}
        onSelectProject={onSelectProject}
        onSelectSession={onSelectSession}
        onChangeDraftSource={onChangeDraftSource}
        onStartProjectChat={onStartProjectChat}
        onOpenProjectTerminal={onOpenProjectTerminal}
        onRefresh={onRefresh}
      />
    );
  }

  const claudeTotal = projects.filter((p) => (p.counts?.claude ?? 0) > 0).length;
  const agyTotal = projects.filter((p) => (p.counts?.antigravity ?? 0) > 0).length;
  const codexTotal = projects.filter((p) => (p.counts?.codex ?? 0) > 0).length;
  const grokTotal = projects.filter((p) => (p.counts?.grok ?? 0) > 0).length;

  return (
    <div className="lb-scroll-y h-full w-full min-w-0 px-3 py-4 sm:px-6 sm:py-5">
      <div className="mx-auto w-full min-w-0 max-w-6xl space-y-5">
        <div className="flex flex-col gap-3 sm:flex-row sm:items-end sm:justify-between">
          <div>
            <h1 className="text-xl font-bold tracking-tight sm:text-2xl">
              {isSimple ? t('titleSimple') : t('titleDev')}
            </h1>
            <p className="mt-1 text-sm lb-text-muted">
              {isSimple ? (
                t('introSimple')
              ) : (
                <>
                  {t('introDevBefore')}
                  <code className="lb-text-accent">--resume</code>
                  {t('introDevAfter')}
                </>
              )}
            </p>
          </div>
          {(!isSimple || projects.length > 5) && (
            <div className="relative sm:w-64">
              <Search className="pointer-events-none absolute top-3 left-3 h-4 w-4 lb-text-dim" />
              <input
                value={overviewSearch}
                onChange={(e) => setOverviewSearch(e.target.value)}
                placeholder={t('filterProjects')}
                className="neu-well min-h-[42px] w-full rounded-xl py-2 pr-3 pl-9 text-[16px] focus:border-[color:var(--lb-accent)]/45 focus:outline-none sm:text-sm"
              />
            </div>
          )}
        </div>

        {!isSimple && (
          <div className="lb-tabs">
            {(
              [
                ['all', t('allCount', { n: projects.length })],
                ['claude-code', `Claude Code (${claudeTotal})`],
                ['antigravity', `Antigravity (${agyTotal})`],
                ['codex-cli', `Codex (${codexTotal})`],
                ['grok-build', `Grok (${grokTotal})`],
                ['configured', t('pinned')],
                ...(archivedOverviewProjects.length > 0
                  ? [['archived', t('archivedTab', { n: archivedOverviewProjects.length })] as const]
                  : []),
              ] as const
            ).map(([key, label]) => (
              <button
                key={key}
                type="button"
                aria-pressed={overviewSource === key}
                onClick={() => setOverviewSource(key)}
                className="lb-tab"
              >
                {label}
              </button>
            ))}
          </div>
        )}

        {(projectRadar?.follow_ups.length || radarQuery.trim().length > 0) && (
          <section className="neu-panel rounded-[var(--lb-radius-card)] p-3.5 sm:p-4">
            <div className="flex flex-col gap-2 sm:flex-row sm:items-center sm:justify-between">
              <div className="flex flex-wrap items-center gap-2">
                <Sparkles className="h-4 w-4 lb-text-accent" />
                <h2 className="text-xs font-semibold tracking-wide lb-text">{t('radarTitle')}</h2>
                <span className="rounded-[5px] border border-[var(--lb-border)] px-1.5 py-0.5 font-mono text-2xs lb-text-dim">
                  {t('radarBadge')}
                </span>
              </div>
              <div className="relative sm:w-72">
                <Search className="pointer-events-none absolute top-2.5 left-3 h-3.5 w-3.5 lb-text-dim" />
                <input
                  value={radarQuery}
                  onChange={(e) => setRadarQuery(e.target.value)}
                  placeholder={t('radarFilterPlaceholder')}
                  className="neu-well min-h-[34px] w-full rounded-xl py-1.5 pr-3 pl-8 text-xs focus:border-[color:var(--lb-accent)]/45 focus:outline-none"
                />
              </div>
            </div>

            {displayedFollowUps.length === 0 ? (
              <p className="mt-3 text-xs lb-text-muted">{t('radarEmpty')}</p>
            ) : (
              <>
                <div className="mt-3 grid grid-cols-1 gap-2.5 md:grid-cols-2">
                  {(showAllRadar ? displayedFollowUps : displayedFollowUps.slice(0, 6)).map((item) => {
                    const dm = domainMeta(item.domain);
                    const ctaLabel =
                      item.recommended_mode === 'review'
                        ? t('radarOpenReview')
                        : item.recommended_mode === 'swarm'
                          ? t('radarPrepareSwarm')
                          : t('radarContinueChat');
                    return (
                      <div
                        key={item.suggestion_id}
                        className="neu-card flex flex-col justify-between gap-2 rounded-[var(--lb-radius-btn)] p-3"
                      >
                        <div>
                          <div className="flex flex-wrap items-center justify-between gap-1.5">
                            <span
                              className={`rounded-[5px] border px-1.5 py-0.5 font-mono text-2xs font-semibold ${dm.cls}`}
                            >
                              {dm.label}
                            </span>
                            <span className="truncate font-mono text-2xs lb-text-dim">
                              {item.project_name}
                            </span>
                          </div>
                          <h3 className="mt-1.5 line-clamp-1 text-xs font-semibold lb-text">
                            {item.title}
                          </h3>
                          <p className="mt-0.5 line-clamp-2 text-2xs leading-relaxed lb-text-muted">
                            {item.reason}
                          </p>
                        </div>

                        <div className="flex flex-wrap items-center justify-between gap-2 border-t border-[var(--lb-border)] pt-2">
                          <div className="flex min-w-0 flex-wrap gap-1">
                            {item.evidence.slice(0, 3).map((ev) => (
                              <span
                                key={ev}
                                className="max-w-[140px] truncate rounded bg-[var(--lb-surface-hi)] px-1.5 py-0.5 font-mono text-[10px] lb-text-dim"
                                title={ev}
                              >
                                {ev}
                              </span>
                            ))}
                          </div>
                          <button
                            type="button"
                            onClick={() =>
                              onRunFollowUp ? onRunFollowUp(item) : onSelectProject(item.project_id)
                            }
                            className="neu-btn shrink-0 rounded-[var(--lb-radius-btn)] px-2.5 py-1 font-mono text-2xs font-semibold lb-text-accent"
                          >
                            {ctaLabel} →
                          </button>
                        </div>
                      </div>
                    );
                  })}
                </div>
                {displayedFollowUps.length > 6 && (
                  <button
                    type="button"
                    onClick={() => setShowAllRadar((v) => !v)}
                    className="mt-2.5 font-mono text-2xs lb-text-accent hover:underline"
                  >
                    {showAllRadar
                      ? t('radarShowLess')
                      : t('radarShowMore', { n: displayedFollowUps.length })}
                  </button>
                )}
              </>
            )}
          </section>
        )}

        {(projectRadar?.archive_suggestions.length ?? 0) > 0 && onToggleProjectArchive && (
          <section className="neu-panel flex flex-col gap-2 rounded-[var(--lb-radius-card)] border border-[color:var(--lb-accent)]/30 p-3.5">
            <div className="flex items-center gap-2">
              <Archive className="h-4 w-4 lb-text-accent" />
              <h2 className="text-xs font-semibold tracking-wide lb-text">
                {t('archiveBannerTitle')}
              </h2>
            </div>
            <div className="grid grid-cols-1 gap-2 sm:grid-cols-2 lg:grid-cols-3">
              {(projectRadar?.archive_suggestions ?? []).slice(0, 3).map((sug) => (
                <div
                  key={sug.project_id}
                  className="neu-card flex items-center justify-between gap-2 rounded-[var(--lb-radius-btn)] p-2.5"
                >
                  <div className="min-w-0">
                    <button
                      type="button"
                      onClick={() => onSelectProject(sug.project_id)}
                      className="truncate text-left text-xs font-semibold lb-text hover:lb-text-accent"
                    >
                      {sug.project_name}
                    </button>
                    <p className="truncate text-2xs lb-text-muted">{sug.reason}</p>
                  </div>
                  <div className="flex shrink-0 items-center gap-1">
                    <button
                      type="button"
                      onClick={() =>
                        void onToggleProjectArchive(sug.project_id, true, sug.reason_code)
                      }
                      className="neu-btn rounded-[var(--lb-radius-btn)] px-2 py-1 font-mono text-2xs font-semibold text-emerald-300"
                    >
                      {t('archiveNow')}
                    </button>
                    {onDismissArchiveSuggestion && (
                      <button
                        type="button"
                        onClick={() => void onDismissArchiveSuggestion(sug.project_id)}
                        className="rounded-[var(--lb-radius-btn)] px-2 py-1 font-mono text-2xs lb-text-dim hover:bg-[var(--lb-surface-hi)]"
                      >
                        {t('keepActive')}
                      </button>
                    )}
                  </div>
                </div>
              ))}
            </div>
          </section>
        )}

        {highlightSwarms.length > 0 && (
          <section className="neu-panel rounded-[var(--lb-radius-card)] p-3.5">
            <div className="mb-2.5 flex flex-wrap items-center justify-between gap-2">
              <div className="flex items-center gap-2">
                <GitFork className="h-4 w-4 lb-text-accent" />
                <h2 className="text-xs font-semibold tracking-wide lb-text">
                  {t('swarmsActiveBanner')}
                </h2>
              </div>
              <div className="flex items-center gap-2 font-mono text-2xs tabular-nums">
                {totalActiveSwarms > 0 && (
                  <span className="inline-flex items-center gap-1.5 rounded-[5px] border border-emerald-400/25 bg-emerald-400/10 px-2 py-0.5 text-emerald-300">
                    <span className="h-1.5 w-1.5 animate-pulse rounded-full bg-emerald-400" />
                    <span>{t('swarmRunningCount', { n: totalActiveSwarms })}</span>
                  </span>
                )}
                {totalAttentionSwarms > 0 && (
                  <span className="inline-flex items-center gap-1.5 rounded-[5px] border border-amber-400/35 bg-amber-400/10 px-2 py-0.5 text-amber-300">
                    <span className="h-1.5 w-1.5 rounded-full bg-amber-400" />
                    <span>{t('swarmNeedsOk', { n: totalAttentionSwarms })}</span>
                  </span>
                )}
              </div>
            </div>
            <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
              {highlightSwarms.map((s) => {
                const attn = swarmNeedsAttention(s);
                return (
                  <button
                    key={s.swarm_id}
                    type="button"
                    onClick={() =>
                      onOpenSwarm
                        ? onOpenSwarm(
                            s.swarm_id,
                            s.project_id,
                            null,
                            s.node_counts.awaiting_merge > 0 ? 'diff' : 'live',
                          )
                        : onSelectProject(s.project_id)
                    }
                    className="neu-card flex items-center justify-between gap-2.5 rounded-[var(--lb-radius-btn)] px-3 py-2 text-left transition hover:border-[color:var(--lb-accent)]/40"
                  >
                    <div className="min-w-0">
                      <div className="flex items-center gap-1.5">
                        <span
                          aria-hidden="true"
                          className={`h-1.5 w-1.5 shrink-0 rounded-full ${
                            attn ? 'bg-amber-400' : 'animate-pulse bg-emerald-400'
                          }`}
                        />
                        <span className="truncate text-xs font-semibold lb-text">
                          {s.project_id}
                        </span>
                        {s.node_counts.total > 0 && (
                          <span className="shrink-0 font-mono text-2xs lb-text-dim tabular-nums">
                            {s.node_counts.done}/{s.node_counts.total}
                          </span>
                        )}
                      </div>
                      <p className="mt-0.5 truncate text-xs lb-text-muted">{s.goal}</p>
                    </div>
                    <ChevronRight className="h-3.5 w-3.5 shrink-0 lb-text-dim" />
                  </button>
                );
              })}
            </div>
          </section>
        )}

        {displayedOverviewProjects.length === 0 ? (
          <div className="neu-panel rounded-2xl p-8 text-center">
            <FolderGit2 className="mx-auto h-8 w-8 lb-text-accent opacity-75" />
            <p className="mt-3 text-sm font-medium">{t('noProjects')}</p>
            <p className="mt-1 text-xs lb-text-muted">
              {isSimple ? t('emptySimple') : t('emptyDev')}
            </p>
          </div>
        ) : (
          <div className="grid grid-cols-1 gap-3.5 sm:grid-cols-2 lg:grid-cols-3">
            {displayedOverviewProjects.map((p) => {
              const pTasks = tasks.filter((tk) => tk.project_id === p.project_id);
              const activeCount = pTasks.filter(
                (tk) => !['DONE', 'FAILED', 'CANCELLED'].includes(tk.status),
              ).length;
              const claudeCnt = p.counts?.claude ?? 0;
              const agyCnt = p.counts?.antigravity ?? 0;
              const codexCnt = p.counts?.codex ?? 0;
              const grokCnt = p.counts?.grok ?? 0;
              const totalSessions = p.counts?.total ?? claudeCnt + agyCnt + codexCnt + grokCnt;
              const pSwarm = swarmsByProject.get(p.project_id);
              const isArchived = archivedIds.has(p.project_id);
              return (
                <div
                  key={p.project_id}
                  className="neu-card group relative flex min-h-[120px] flex-col justify-between rounded-2xl p-4 text-left transition hover:border-[color:var(--lb-accent)]/35"
                >
                  <button
                    type="button"
                    onClick={() => onSelectProject(p.project_id)}
                    className="flex flex-1 flex-col justify-between text-left"
                  >
                    <div>
                      <div className="flex items-start justify-between gap-2">
                        <div className="neu-well flex h-10 w-10 items-center justify-center rounded-xl lb-text-accent">
                          <FolderGit2 className="h-5 w-5" />
                        </div>
                        <div className="flex items-center gap-1.5 pr-7 font-mono text-2xs lb-text-dim">
                          {p.last_activity_at ? (
                            <span>{t('ago', { when: fmtAgo(p.last_activity_at) })}</span>
                          ) : null}
                          <ChevronRight className="h-4 w-4 lb-text-dim transition group-hover:translate-x-0.5 group-hover:text-[color:var(--lb-accent)]" />
                        </div>
                      </div>
                      <div className="mt-3 flex items-center gap-2">
                        <h2 className="truncate text-base font-semibold">
                          {p.name || p.project_id}
                        </h2>
                        {!isSimple && p.is_git_repo && (
                          <span className="shrink-0 font-mono text-2xs lb-text-dim">git</span>
                        )}
                      </div>
                      <p
                        className={`mt-0.5 text-xs lb-text-muted ${
                          isSimple ? 'line-clamp-2' : 'truncate font-mono text-2xs lb-text-dim'
                        }`}
                      >
                        {isSimple ? t('projectFallback') : shortenRepoPath(p.repo_path)}
                      </p>
                    </div>

                    {isSimple ? (
                      <div className="mt-4 flex flex-wrap items-center gap-x-4 gap-y-1 text-xs tabular-nums">
                        <span className="font-medium lb-text-accent">
                          {t('conversationCount', { n: totalSessions })}
                        </span>
                        {pSwarm && pSwarm.active > 0 && (
                          <span className="lb-tag lb-badge-ok">
                            {t('swarmRunningCount', { n: pSwarm.active })}
                          </span>
                        )}
                        {pSwarm && pSwarm.attention > 0 && (
                          <span className="lb-tag lb-badge-warn">
                            {t('swarmNeedsOk', { n: pSwarm.attention })}
                          </span>
                        )}
                        {activeCount > 0 && (
                          <span className="lb-tag lb-badge-ok">
                            {t('inProgress', { n: activeCount })}
                          </span>
                        )}
                      </div>
                    ) : (
                      <div className="mt-4 flex flex-wrap items-center gap-x-4 gap-y-1 font-mono text-2xs tabular-nums">
                        {pSwarm && pSwarm.active > 0 && (
                          <span className="inline-flex items-center gap-1 text-emerald-300">
                            <GitFork className="h-3 w-3" />
                            <span>{t('swarmRunningCount', { n: pSwarm.active })}</span>
                          </span>
                        )}
                        {pSwarm && pSwarm.attention > 0 && (
                          <span className="text-amber-300">
                            {t('swarmNeedsOk', { n: pSwarm.attention })}
                          </span>
                        )}
                        {claudeCnt > 0 && (
                          <span className="text-[color:var(--lb-gold-hi)]">Claude · {claudeCnt}</span>
                        )}
                        {agyCnt > 0 && <span className="text-emerald-300">Agy · {agyCnt}</span>}
                        {codexCnt > 0 && <span className="text-sky-300">Codex · {codexCnt}</span>}
                        {grokCnt > 0 && <span className="text-violet-300">Grok · {grokCnt}</span>}
                        {activeCount > 0 && (
                          <span className="text-emerald-200">{t('activeCount', { n: activeCount })}</span>
                        )}
                        {claudeCnt === 0 && agyCnt === 0 && codexCnt === 0 && grokCnt === 0 && (
                          <span className="text-[var(--lb-text-dim)]">
                            {t('taskCount', { n: pTasks.length })}
                          </span>
                        )}
                      </div>
                    )}
                  </button>

                  {onToggleProjectArchive && (
                    <button
                      type="button"
                      onClick={() => void onToggleProjectArchive(p.project_id, !isArchived, 'manual')}
                      title={isArchived ? t('restoreProject') : t('archiveProject')}
                      aria-label={`${isArchived ? t('restoreProject') : t('archiveProject')}: ${p.name || p.project_id}`}
                      className="absolute top-3.5 right-3.5 flex h-7 w-7 items-center justify-center rounded-lg text-[var(--lb-text-dim)] opacity-0 transition group-hover:opacity-100 focus:opacity-100 hover:bg-[var(--lb-surface-hi)] hover:text-[color:var(--lb-accent)] pointer-coarse:opacity-100"
                    >
                      {isArchived ? <ArchiveRestore className="h-3.5 w-3.5" /> : <Archive className="h-3.5 w-3.5" />}
                    </button>
                  )}
                </div>
              );
            })}
          </div>
        )}

        {archivedOverviewProjects.length > 0 && overviewSource !== 'archived' && (
          <details className="lb-disclosure border-[var(--lb-border)]">
            <summary>
              <span className="inline-flex items-center gap-2 font-medium">
                <ChevronRight className="lb-disclosure-chev h-4 w-4 lb-text-dim" />
                <Archive className="h-4 w-4 lb-text-dim" />
                <span>{t('archivedDisclosure', { n: archivedOverviewProjects.length })}</span>
              </span>
            </summary>
            <div className="grid grid-cols-1 gap-2 border-t border-[var(--lb-border)] p-3 sm:grid-cols-2 lg:grid-cols-3">
              {archivedOverviewProjects.map((p) => (
                <div
                  key={p.project_id}
                  className="neu-well flex items-center justify-between gap-2 rounded-xl px-3 py-2"
                >
                  <button
                    type="button"
                    onClick={() => onSelectProject(p.project_id)}
                    className="min-w-0 flex-1 truncate text-left text-xs font-medium lb-text hover:lb-text-accent"
                  >
                    {p.name || p.project_id}
                  </button>
                  {onToggleProjectArchive && (
                    <button
                      type="button"
                      onClick={() => void onToggleProjectArchive(p.project_id, false)}
                      className="inline-flex shrink-0 items-center gap-1 rounded-lg px-2 py-1 font-mono text-2xs text-emerald-300 hover:bg-emerald-400/15"
                    >
                      <ArchiveRestore className="h-3 w-3" />
                      <span>{t('restoreProject')}</span>
                    </button>
                  )}
                </div>
              ))}
            </div>
          </details>
        )}
      </div>
    </div>
  );
}

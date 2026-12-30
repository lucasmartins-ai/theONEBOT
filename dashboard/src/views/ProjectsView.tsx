import { useEffect, useMemo, useRef, useState } from 'react';
import { ArchiveIcon, FilterIcon, PlusIcon, RestoreIcon, SearchIcon } from '../components/icons/OnebotIcons';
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
import { NewProjectModal } from '../components/NewProjectModal';
import { QuietMenu, type QuietMenuGroup } from '../components/QuietMenu';
import { useT } from '../i18n';
import { projectsMsg } from '../i18n/messages/projects';
import { useAllSwarms } from '../live/swarmStore';
import { filterFollowUpsFuzzy, sortProjectsActiveFirst } from '../utils/projectRadar';
import type { UiMode } from '../utils/uiMode';
import { ProjectShell, type ProjectFocusTarget } from './projects/ProjectShell';
import { fmtAgo, isSettled, stoppedReasonKey, swarmNeedsYou, swarmReadyCount } from './projects/projectHelpers';
import type { InspectorTab } from './projects/WorkerInspector';

/** Projects shown before asking for the rest. */
const FIRST_PROJECTS = 12;

function isSwarmActive(s: SwarmListItem): boolean {
  return (
    s.status === 'PLANNING' ||
    s.status === 'AWAITING_PLAN' ||
    s.status === 'RUNNING' ||
    s.status === 'PAUSED'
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
  onProjectCreated?: (project: ProjectInfo) => void;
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
  onProjectCreated,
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

  const [createOpen, setCreateOpen] = useState(false);

  const swarmsByProject = useMemo(() => {
    const map = new Map<string, { active: number; attention: number; total: number }>();
    for (const s of allSwarms) {
      const cur = map.get(s.project_id) ?? { active: 0, attention: 0, total: 0 };
      cur.total += 1;
      if (isSwarmActive(s)) cur.active += 1;
      if (swarmNeedsYou(s)) cur.attention += 1;
      map.set(s.project_id, cur);
    }
    return map;
  }, [allSwarms]);

  const highlightSwarms = useMemo(
    () => allSwarms.filter((s) => isSwarmActive(s) || swarmNeedsYou(s)).slice(0, 4),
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
  const [showAllProjects, setShowAllProjects] = useState(false);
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

  /** What was last talked about in each project: more useful in a list than its folder. */
  const latestTitle = useMemo(() => {
    const newest = new Map<string, ExternalSession>();
    for (const s of externalSessions) {
      const cur = newest.get(s.project_id);
      if (!cur || s.updated_at > cur.updated_at) newest.set(s.project_id, s);
    }
    return new Map([...newest].map(([id, s]) => [id, s.title]));
  }, [externalSessions]);

  const archivedIds = useMemo(
    () => new Set(Object.keys(projectRadar?.archived ?? {})),
    [projectRadar?.archived],
  );

  const overviewProjects = useMemo(() => {
    const q = overviewSearch.trim().toLowerCase();
    return projects.filter((p) => {
      if (
        p.project_id.startsWith('tsk_') ||
        p.repo_path.includes('/runtime/worktrees') ||
        p.project_id === 'worktrees'
      ) {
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

  const openFollowUps = useMemo(
    () => (projectRadar?.follow_ups ?? []).filter((item) => !isSettled(item, allSwarms)),
    [projectRadar?.follow_ups, allSwarms],
  );

  const displayedFollowUps = useMemo(() => {
    const q = radarQuery.trim();
    if (!q) return openFollowUps;
    return queriedRadar && queriedRadar.query === q
      ? queriedRadar.items.filter((item) => !isSettled(item, allSwarms))
      : filterFollowUpsFuzzy(openFollowUps, q);
  }, [radarQuery, openFollowUps, queriedRadar, allSwarms]);

  if (activeProject) {
    const projectFollowUps = openFollowUps.filter(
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

  const radarCount = openFollowUps.length;
  const archiveCount = projectRadar?.archive_suggestions.length ?? 0;
  const hasInsights = radarCount > 0 || archiveCount > 0 || highlightSwarms.length > 0;
  const searching = overviewSearch.trim() !== '';
  const listed =
    showAllProjects || searching || overviewSource !== 'all'
      ? displayedOverviewProjects
      : displayedOverviewProjects.slice(0, FIRST_PROJECTS);
  const hiddenCount = displayedOverviewProjects.length - listed.length;

  const filterItem = (key: typeof overviewSource, label: string, n?: number) => ({
    key,
    label,
    note: n === undefined ? undefined : String(n),
    checked: overviewSource === key,
    run: () => setOverviewSource(key),
  });
  const filterMenu: QuietMenuGroup[] = [
    {
      items: [
        filterItem('all', t('filterAll'), activeOverviewProjects.length),
        filterItem('configured', t('pinned')),
        ...(archivedOverviewProjects.length > 0
          ? [filterItem('archived', t('filterArchived'), archivedOverviewProjects.length)]
          : []),
      ],
    },
    {
      label: t('filterWithAgent'),
      items: [
        filterItem('claude-code', 'Claude Code'),
        filterItem('antigravity', 'Antigravity'),
        filterItem('codex-cli', 'Codex'),
        filterItem('grok-build', 'Grok'),
      ],
    },
  ];

  /** The one thing worth saying about a project right now. */
  const projectState = (p: ProjectInfo): { text: string; tone?: 'ask' | 'busy' } => {
    const swarm = swarmsByProject.get(p.project_id);
    if (swarm && swarm.attention > 0) return { text: t('swarmNeedsOk', { n: swarm.attention }), tone: 'ask' };
    if (swarm && swarm.active > 0) return { text: t('swarmRunningCount', { n: swarm.active }), tone: 'busy' };
    const active = activeTaskByProject.get(p.project_id)?.active ?? 0;
    if (active > 0) return { text: t('activeCount', { n: active }), tone: 'busy' };
    if (busyProjectIds.has(p.project_id)) return { text: t('projectBusy'), tone: 'busy' };
    const counts = p.counts;
    const sessions =
      counts?.total ??
      (counts?.claude ?? 0) + (counts?.antigravity ?? 0) + (counts?.codex ?? 0) + (counts?.grok ?? 0);
    return { text: sessions > 0 ? t('conversationCount', { n: sessions }) : '' };
  };

  return (
    <div className="lb-ops-scroll h-full w-full min-w-0 px-4 pt-5 pb-24 sm:px-10 sm:pt-10 md:pb-12">
      <div className="mx-auto w-full min-w-0 max-w-[54rem]">
        <div className="flex items-center gap-1.5">
          <label className="lb-field min-h-[40px] flex-1">
            <SearchIcon size={18} className="shrink-0" />
            <input
              type="search"
              value={overviewSearch}
              onChange={(e) => setOverviewSearch(e.target.value)}
              aria-label={t('filterProjects')}
              placeholder={t('filterProjects')}
              className="!text-[16px] sm:!text-sm"
            />
          </label>
          {!isSimple && (
            <QuietMenu
              label={t('filterLabel')}
              groups={filterMenu}
              iconOnly
              trigger={
                <span className="relative">
                  <FilterIcon size={18} />
                  {overviewSource !== 'all' && (
                    <span aria-hidden="true" className="lb-dot absolute -top-0.5 -right-1 !h-1.5 !w-1.5" data-tone="ask" />
                  )}
                </span>
              }
              triggerClassName="lb-icon-btn"
              testId="projects-filter"
            />
          )}
          <button
            type="button"
            onClick={() => setCreateOpen(true)}
            data-testid="new-project-open"
            aria-label={t('newProjectBtn')}
            className="neu-btn inline-flex min-h-[40px] shrink-0 items-center justify-center gap-1.5 px-3.5 text-sm font-medium lb-text max-sm:w-11 max-sm:px-0 pointer-coarse:min-h-[44px]"
          >
            <PlusIcon size={18} />
            <span className="max-sm:hidden">{t('newProjectBtn')}</span>
          </button>
        </div>

        {displayedOverviewProjects.length === 0 ? (
          <div className="py-16 text-center">
            <p className="text-base lb-text">{t('noProjects')}</p>
            <p className="mt-1.5 text-sm lb-text-muted">{isSimple ? t('emptySimple') : t('emptyDev')}</p>
          </div>
        ) : (
          <ul className="-mx-3 mt-6">
            {listed.map((p) => {
              const isArchived = archivedIds.has(p.project_id);
              const state = projectState(p);
              const name = p.name || p.project_id;
              const latest = latestTitle.get(p.project_id);
              return (
                <li key={p.project_id} className="lb-row group relative !gap-0">
                  <button
                    type="button"
                    data-testid="project-row"
                    onClick={() => onSelectProject(p.project_id)}
                    title={isSimple || p.managed ? undefined : p.repo_path}
                    className="grid min-h-[60px] min-w-0 flex-1 grid-cols-[minmax(0,1fr)_auto_auto] content-center items-center gap-x-4 px-3 py-2.5 text-left sm:grid-cols-[minmax(0,1fr)_auto_2.5rem] sm:gap-x-6"
                  >
                    <span className="truncate text-[15px] leading-5 lb-text">{name}</span>
                    <span
                      className={`col-span-2 col-start-1 row-start-2 mt-0.5 truncate lb-text-dim sm:col-span-1 ${latest || p.managed || isSimple ? 'text-xs' : 'lb-code'}`}
                    >
                      {latest ??
                        (p.managed
                          ? t('managedWorkspaceLabel')
                          : isSimple
                            ? t('projectFallback')
                            : shortenRepoPath(p.repo_path))}
                    </span>
                    <span
                      className={`col-span-2 col-start-2 row-start-1 inline-flex items-center justify-end gap-2 text-xs sm:col-span-1 sm:row-span-2 ${state.tone ? 'lb-text' : 'lb-text-muted'}`}
                    >
                      {state.tone && <span aria-hidden="true" className="lb-dot" data-tone={state.tone} />}
                      {state.text}
                    </span>
                    <span
                      className={`col-start-3 row-start-2 text-right text-xs lb-text-dim tabular-nums sm:row-span-2 sm:row-start-1 ${
                        onToggleProjectArchive
                          ? 'pointer-fine:group-hover:invisible pointer-fine:group-focus-within:invisible'
                          : ''
                      } ${isArchived ? 'pointer-coarse:invisible' : ''}`}
                    >
                      {p.last_activity_at ? fmtAgo(p.last_activity_at) : ''}
                    </span>
                  </button>
                  {onToggleProjectArchive && (
                    <button
                      type="button"
                      onClick={() => void onToggleProjectArchive(p.project_id, !isArchived, 'manual')}
                      title={isArchived ? t('restoreProject') : t('archiveProject')}
                      aria-label={`${isArchived ? t('restoreProject') : t('archiveProject')}: ${name}`}
                      className={`lb-icon-btn !absolute right-1 bottom-0 opacity-0 sm:top-1/2 sm:bottom-auto sm:-translate-y-1/2 group-hover:opacity-100 focus-visible:opacity-100 ${
                        // By touch an active project is archived from its own menu; an archived one is restored right here.
                        isArchived ? 'pointer-coarse:opacity-100' : 'pointer-coarse:!hidden'
                      }`}
                    >
                      {isArchived ? <RestoreIcon size={18} /> : <ArchiveIcon size={18} />}
                    </button>
                  )}
                </li>
              );
            })}
          </ul>
        )}

        {(hiddenCount > 0 || (showAllProjects && !searching && overviewSource === 'all' && displayedOverviewProjects.length > FIRST_PROJECTS)) && (
          <button type="button" onClick={() => setShowAllProjects((v) => !v)} className="lb-quiet-btn -ml-2.5 mt-1">
            {hiddenCount > 0 ? t('showAllProjects', { n: displayedOverviewProjects.length }) : t('radarShowLess')}
          </button>
        )}

        {hasInsights && !searching && overviewSource !== 'archived' && (
          <div className="mt-12 space-y-10">
            {highlightSwarms.length > 0 && (
              <section>
                <h2 className="text-sm font-medium lb-text">{t('swarmsActiveBanner')}</h2>
                <ul className="-mx-3 mt-2">
                  {highlightSwarms.map((s) => (
                    <li key={s.swarm_id}>
                      <button
                        type="button"
                        onClick={() =>
                          onOpenSwarm
                            ? onOpenSwarm(s.swarm_id, s.project_id, null, s.node_counts.awaiting_merge > 0 ? 'diff' : 'live')
                            : onSelectProject(s.project_id)
                        }
                        className="lb-row min-h-[44px] px-3 py-2 text-sm"
                      >
                        <span
                          aria-hidden="true"
                          className="lb-dot"
                          data-tone={swarmNeedsYou(s) ? 'ask' : 'busy'}
                        />
                        <span className="min-w-0 flex-1 truncate lb-text">{s.title || s.goal}</span>
                        {s.node_counts.total > 0 && (
                          <span className="shrink-0 text-xs lb-text-dim tabular-nums">
                            {swarmReadyCount(s)}/{s.node_counts.total}
                          </span>
                        )}
                        <span className="shrink-0 text-xs lb-text-dim">{s.project_id}</span>
                      </button>
                    </li>
                  ))}
                </ul>
              </section>
            )}

            {(radarCount > 0 || radarQuery.trim().length > 0) && (
              <section>
                <div className="flex flex-wrap items-center justify-between gap-x-4 gap-y-2">
                  <h2 className="text-sm font-medium lb-text">{t('radarTitle')}</h2>
                  <label className="lb-field w-full sm:w-60">
                    <SearchIcon size={16} className="shrink-0" />
                    <input
                      type="search"
                      value={radarQuery}
                      onChange={(e) => setRadarQuery(e.target.value)}
                      aria-label={t('radarFilterPlaceholder')}
                      placeholder={t('radarFilterPlaceholder')}
                    />
                  </label>
                </div>

                {displayedFollowUps.length === 0 ? (
                  <p className="mt-3 text-sm lb-text-muted">{t('radarEmpty')}</p>
                ) : (
                  <>
                    <ul className="mt-2 divide-y divide-[var(--lb-border)]">
                      {(showAllRadar ? displayedFollowUps : displayedFollowUps.slice(0, 4)).map((item) => {
                        const stopped = stoppedReasonKey(item, allSwarms);
                        return (
                        <li
                          key={item.suggestion_id}
                          className="flex flex-col gap-x-6 gap-y-1 py-3 sm:flex-row sm:items-center"
                        >
                          <div className="min-w-0 flex-1">
                            <h3 className="text-sm lb-text">{item.title}</h3>
                            <p className="mt-0.5 line-clamp-2 text-xs leading-relaxed lb-text-muted">
                              {stopped ? t(stopped) : item.reason}
                            </p>
                            {!item.title.includes(item.project_name) && (
                              <p className="mt-1 text-xs lb-text-dim">{item.project_name}</p>
                            )}
                          </div>
                          <button
                            type="button"
                            onClick={() => (onRunFollowUp ? onRunFollowUp(item) : onSelectProject(item.project_id))}
                            className="lb-quiet-btn shrink-0 self-start lb-text max-sm:-ml-2.5 sm:self-auto"
                          >
                            {item.recommended_mode === 'review'
                              ? t('radarOpenReview')
                              : item.recommended_mode === 'swarm'
                                ? t('radarPrepareSwarm')
                                : t('radarContinueChat')}
                          </button>
                        </li>
                        );
                      })}
                    </ul>
                    {displayedFollowUps.length > 4 && (
                      <button
                        type="button"
                        onClick={() => setShowAllRadar((v) => !v)}
                        className="lb-quiet-btn -ml-2.5 mt-1"
                      >
                        {showAllRadar ? t('radarShowLess') : t('radarShowMore', { n: displayedFollowUps.length })}
                      </button>
                    )}
                  </>
                )}
              </section>
            )}

            {archiveCount > 0 && onToggleProjectArchive && (
              <section>
                <h2 className="text-sm font-medium lb-text">{t('archiveBannerTitle')}</h2>
                <ul className="mt-2 divide-y divide-[var(--lb-border)]">
                  {(projectRadar?.archive_suggestions ?? []).slice(0, 4).map((sug) => (
                    <li key={sug.project_id} className="flex flex-wrap items-center gap-x-4 gap-y-1 py-2.5">
                      <div className="min-w-0 flex-1 basis-56">
                        <button
                          type="button"
                          onClick={() => onSelectProject(sug.project_id)}
                          className="block max-w-full truncate text-left text-sm lb-text hover:underline"
                        >
                          {sug.project_name}
                        </button>
                        <p className="truncate text-xs lb-text-muted">{sug.reason}</p>
                      </div>
                      <div className="flex shrink-0 items-center max-sm:-ml-2.5">
                        <button
                          type="button"
                          onClick={() => void onToggleProjectArchive(sug.project_id, true, sug.reason_code)}
                          className="lb-quiet-btn lb-text"
                        >
                          {t('archiveNow')}
                        </button>
                        {onDismissArchiveSuggestion && (
                          <button
                            type="button"
                            onClick={() => void onDismissArchiveSuggestion(sug.project_id)}
                            className="lb-quiet-btn"
                          >
                            {t('keepActive')}
                          </button>
                        )}
                      </div>
                    </li>
                  ))}
                </ul>
              </section>
            )}
          </div>
        )}

        {archivedOverviewProjects.length > 0 && overviewSource === 'all' && !searching && (
          <button type="button" onClick={() => setOverviewSource('archived')} className="lb-quiet-btn -ml-2.5 mt-8">
            {t('archivedDisclosure', { n: archivedOverviewProjects.length })}
          </button>
        )}
        {overviewSource === 'archived' && (
          <button type="button" onClick={() => setOverviewSource('all')} className="lb-quiet-btn -ml-2.5 mt-4">
            {t('backToActive')}
          </button>
        )}
      </div>

      <NewProjectModal
        open={createOpen}
        onClose={() => setCreateOpen(false)}
        onCreated={(proj) => {
          onProjectCreated?.(proj);
          onSelectProject(proj.project_id);
        }}
      />
    </div>
  );
}

import { useEffect, useMemo, useRef, useState } from 'react';
import {
  ArchiveIcon,
  ChatIcon,
  CheckIcon,
  ChevronDownIcon,
  ChevronRightIcon,
  CloseIcon,
  ComposeIcon,
  FeedIcon,
  FilterIcon,
  GoalsIcon,
  IdeasIcon,
  LibraryIcon,
  MoonIcon,
  PhoneIcon,
  PlusIcon,
  ProjectsIcon,
  RestoreIcon,
  SearchIcon,
  SidebarIcon,
  SunIcon,
  SwarmsIcon,
  ToolsIcon,
  type OnebotIcon,
} from './icons/OnebotIcons';
import type {
  ClaudeProfileInfo,
  ExternalSession,
  ExternalSource,
  ProjectInfo,
  ProjectRadarResponse,
  TaskItem,
  ThreadSummary,
} from '../api/client';
import type { ColorMode } from '../theme/types';
import type { SwarmListItem } from '../api/swarm';
import {
  sortProjectsActiveFirst,
  sortSessionsActiveFirst,
  sortThreadsActiveFirst,
} from '../utils/projectRadar';
import type { UiMode } from '../utils/uiMode';
import { RingEmblem } from './RingEmblem';
import { MascotHub, useBusyPlaces } from './MascotHub';
import { LANGS, translate, useLang, useT, type Lang } from '../i18n';
import { chooseLang } from '../i18n/daemonLang';
import { common } from '../i18n/messages/common';
import { sidebarMsg } from '../i18n/messages/sidebar';
import { toolsMsg } from '../i18n/messages/tools';
import { swarmNeedsYou } from '../views/projects/projectHelpers';

export type WorkspaceView =
  | 'chat'
  | 'swarms'
  | 'feed'
  | 'ideas'
  | 'goals'
  | 'library'
  | 'bots'
  | 'health'
  | 'approvals'
  | 'projects'
  | 'activity'
  | 'diffs'
  | 'terminal'
  | 'pool'
  | 'studio'
  | 'setup'
  | 'remote';

interface SidebarProps {
  view: WorkspaceView;
  uiMode: UiMode;
  resolvedMode: 'dark' | 'light';
  toolsOpen: boolean;
  /** Something behind "Tools" needs a look (health, an unread note). */
  toolsAttention: boolean;
  showIdeas?: boolean;
  unreadFeedCount?: number;
  openIdeasCount?: number;
  activeGoalsCount?: number;
  mainThreadId?: string | null;
  threads: ThreadSummary[];
  activeThreadId: string | null;
  projects: ProjectInfo[];
  activeProjectId: string | null;
  externalSessions: ExternalSession[];
  claudeProfiles?: ClaudeProfileInfo[];
  activeExternalSession: { source: string; sessionId: string } | null;
  tasks: TaskItem[];
  swarms?: readonly SwarmListItem[];
  swarmAttentionCount?: number;
  projectRadar?: ProjectRadarResponse | null;
  mobileOpen: boolean;
  desktopCollapsed: boolean;
  onCloseMobile: () => void;
  onCollapseDesktop: () => void;
  onOpenCommandPalette: () => void;
  /** Gets the button's place on screen, so the menu can open right above it. */
  onToggleTools: (anchor: DOMRect) => void;
  onSelectThread: (threadId: string) => void;
  onNewThread: () => void;
  onQuickNewSwarm: (projectId?: string) => void;
  onSelectProject: (projectId: string | null) => void;
  onSelectExternalSession: (projectId: string, source: string, sessionId: string) => void;
  onStartNewExternalSession: (projectId: string, source: ExternalSource) => void;
  onSelectView: (view: WorkspaceView) => void;
  onOpenProjects: () => void;
  onChangeColorMode: (mode: ColorMode) => void;
  onToggleProjectArchive?: (projectId: string, archived: boolean, reason?: string) => void | Promise<void>;
  onDismissArchiveSuggestion?: (projectId: string) => void | Promise<void>;
}

/** Endonyms: each language is always named in itself. */
const LANG_NAMES: Record<Lang, string> = { en: 'English', pt: 'Português' };

const ENGINE_NAMES: Record<string, string> = {
  'claude-code': 'Claude Code',
  antigravity: 'Antigravity',
  'codex-cli': 'Codex',
  'grok-build': 'Grok Build',
};

const PROJECTS_SHOWN = 8;
const CHATS_SHOWN = 6;

function fmtRelative(epochSecs: number): string {
  if (!epochSecs) return '';
  const diff = Math.max(0, Math.floor(Date.now() / 1000) - epochSecs);
  if (diff < 60) return translate(sidebarMsg, 'now');
  if (diff < 3600) return `${Math.floor(diff / 60)}m`;
  if (diff < 86400) return `${Math.floor(diff / 3600)}h`;
  return `${Math.floor(diff / 86400)}d`;
}

const profileLabel = (p: ClaudeProfileInfo) => p.id.charAt(0).toUpperCase() + p.id.slice(1);

/** One look for every row of the rail: words, and a neutral step under the chosen one. */
const ROW =
  'flex min-h-[32px] pointer-coarse:min-h-[44px] w-full min-w-0 items-center gap-2.5 rounded-lg px-2.5 text-left text-[13px] transition-colors';
const rowTone = (selected: boolean) =>
  selected
    ? 'bg-[var(--lb-press)] text-[var(--lb-text)]'
    : 'text-[var(--lb-text-muted)] hover:bg-[var(--lb-hover)] hover:text-[var(--lb-text)]';

export function Sidebar({
  view,
  uiMode,
  resolvedMode,
  toolsOpen,
  toolsAttention,
  showIdeas = true,
  unreadFeedCount = 0,
  openIdeasCount = 0,
  activeGoalsCount = 0,
  mainThreadId = null,
  threads,
  activeThreadId,
  projects,
  activeProjectId,
  externalSessions,
  claudeProfiles = [],
  activeExternalSession,
  tasks,
  swarms = [],
  swarmAttentionCount = 0,
  projectRadar = null,
  mobileOpen,
  desktopCollapsed,
  onCloseMobile,
  onCollapseDesktop,
  onOpenCommandPalette,
  onToggleTools,
  onSelectThread,
  onNewThread,
  onQuickNewSwarm,
  onSelectProject,
  onSelectExternalSession,
  onStartNewExternalSession,
  onSelectView,
  onOpenProjects,
  onChangeColorMode,
  onToggleProjectArchive,
  onDismissArchiveSuggestion,
}: SidebarProps) {
  const tr = useT(sidebarMsg);
  const tt = useT(toolsMsg);
  const c = useT(common);
  const busy = useBusyPlaces();
  const lang = useLang();
  const nextLang: Lang = lang === 'en' ? 'pt' : 'en';
  const langTitle = tr('langToggle', { current: LANG_NAMES[lang], next: LANG_NAMES[nextLang] });
  const isSimple = uiMode === 'simple';
  const [projectSearch, setProjectSearch] = useState('');
  const [projectSourceFilter, setProjectSourceFilter] = useState<'all' | ExternalSource>('all');
  const [projectProfileFilter, setProjectProfileFilter] = useState<'all' | string>('all');
  const [filterOpen, setFilterOpen] = useState(false);
  const [expandedProjectIds, setExpandedProjectIds] = useState<Record<string, boolean>>({});
  const [showAllProjects, setShowAllProjects] = useState(false);
  const [showAllChats, setShowAllChats] = useState(false);
  const [threadSearch, setThreadSearch] = useState('');
  const [archiveAnnouncement, setArchiveAnnouncement] = useState('');
  const mobileDrawerRef = useRef<HTMLElement | null>(null);

  // Auto-expand the active project in the tree.
  useEffect(() => {
    if (!activeProjectId) return;
    setExpandedProjectIds((prev) =>
      prev[activeProjectId] ? prev : { ...prev, [activeProjectId]: true },
    );
  }, [activeProjectId]);

  useEffect(() => {
    if (!mobileOpen) return;
    const prevFocused = document.activeElement as HTMLElement | null;
    const firstBtn = mobileDrawerRef.current?.querySelector<HTMLElement>(
      'button:not([disabled]), input:not([disabled])',
    );
    firstBtn?.focus();

    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        onCloseMobile();
        return;
      }
      if (e.key === 'Tab' && mobileDrawerRef.current) {
        const focusables = mobileDrawerRef.current.querySelectorAll<HTMLElement>(
          'button:not([disabled]), input:not([disabled]), a[href], [tabindex]:not([tabindex="-1"])',
        );
        if (focusables.length === 0) return;
        const first = focusables[0];
        const last = focusables[focusables.length - 1];
        if (e.shiftKey && document.activeElement === first) {
          e.preventDefault();
          last.focus();
        } else if (!e.shiftKey && document.activeElement === last) {
          e.preventDefault();
          first.focus();
        }
      }
    };
    window.addEventListener('keydown', onKey);
    return () => {
      window.removeEventListener('keydown', onKey);
      prevFocused?.focus();
    };
  }, [mobileOpen, onCloseMobile]);

  useEffect(() => {
    if (!filterOpen) return;
    const onDown = (e: MouseEvent) => {
      // The rail is mounted twice while the drawer is open, so one ref could not cover both.
      if (!(e.target as Element).closest('[data-project-filter]')) setFilterOpen(false);
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== 'Escape') return;
      // Closes the filter only, not the drawer around it.
      e.stopPropagation();
      setFilterOpen(false);
    };
    document.addEventListener('mousedown', onDown);
    document.addEventListener('keydown', onKey);
    return () => {
      document.removeEventListener('mousedown', onDown);
      document.removeEventListener('keydown', onKey);
    };
  }, [filterOpen]);

  const projectTaskCounts = useMemo(() => {
    const map = new Map<string, { total: number; active: number }>();
    for (const t of tasks) {
      if (!t.project_id) continue;
      const cur = map.get(t.project_id) ?? { total: 0, active: 0 };
      cur.total += 1;
      if (!['DONE', 'FAILED', 'CANCELLED'].includes(t.status)) {
        cur.active += 1;
      }
      map.set(t.project_id, cur);
    }
    return map;
  }, [tasks]);

  const sessionsByProject = useMemo(() => {
    const map = new Map<string, ExternalSession[]>();
    for (const s of externalSessions) {
      if (projectSourceFilter !== 'all' && s.source !== projectSourceFilter) continue;
      if (projectProfileFilter !== 'all' && !(s.source === 'claude-code' && s.profile === projectProfileFilter)) {
        continue;
      }
      const arr = map.get(s.project_id);
      if (arr) {
        arr.push(s);
      } else {
        map.set(s.project_id, [s]);
      }
    }
    for (const [pid, arr] of map.entries()) {
      map.set(pid, sortSessionsActiveFirst(arr, busy.sessions));
    }
    return map;
  }, [externalSessions, projectSourceFilter, projectProfileFilter, busy.sessions]);

  const busyProjectIds = useMemo(() => {
    const set = new Set<string>();
    for (const s of externalSessions) {
      if (busy.sessions.has(`${s.source}:${s.session_id}`)) {
        set.add(s.project_id);
      }
    }
    return set;
  }, [externalSessions, busy.sessions]);

  const realProjects = useMemo(
    () =>
      projects.filter(
        (p) =>
          !p.project_id.startsWith('tsk_') &&
          !p.repo_path.includes('/runtime/worktrees') &&
          p.project_id !== 'worktrees',
      ),
    [projects],
  );

  const filteredProjects = useMemo(() => {
    const q = projectSearch.trim().toLowerCase();
    return realProjects.filter((p) => {
      if (projectProfileFilter !== 'all' && !sessionsByProject.has(p.project_id)) return false;
      if (projectSourceFilter === 'claude-code' && (p.counts?.claude ?? 0) === 0) return false;
      if (projectSourceFilter === 'antigravity' && (p.counts?.antigravity ?? 0) === 0)
        return false;
      if (projectSourceFilter === 'codex-cli' && (p.counts?.codex ?? 0) === 0) return false;
      if (projectSourceFilter === 'grok-build' && (p.counts?.grok ?? 0) === 0) return false;
      if (!q) return true;
      return (
        p.project_id.toLowerCase().includes(q) ||
        (p.name ?? '').toLowerCase().includes(q) ||
        p.repo_path.toLowerCase().includes(q)
      );
    });
  }, [realProjects, projectSearch, projectSourceFilter, projectProfileFilter, sessionsByProject]);

  const swarmStats = useMemo(() => {
    const byProject = new Map<string, { active: number; attention: number }>();
    let activeTotal = 0;
    for (const s of swarms) {
      const isActive =
        s.status === 'PLANNING' ||
        s.status === 'AWAITING_PLAN' ||
        s.status === 'RUNNING' ||
        s.status === 'PAUSED';
      if (isActive) activeTotal += 1;
      if (!s.project_id) continue;
      const cur = byProject.get(s.project_id) ?? { active: 0, attention: 0 };
      if (isActive) cur.active += 1;
      if (swarmNeedsYou(s)) cur.attention += 1;
      byProject.set(s.project_id, cur);
    }
    return { byProject, activeTotal };
  }, [swarms]);

  const archivedIds = useMemo(
    () => new Set(Object.keys(projectRadar?.archived ?? {})),
    [projectRadar?.archived],
  );

  const { active: sortedActiveProjects, archived: sortedArchivedProjects } = useMemo(
    () =>
      sortProjectsActiveFirst(filteredProjects, {
        archivedIds,
        swarmByProject: swarmStats.byProject,
        taskByProject: projectTaskCounts,
        busyProjectIds,
      }),
    [filteredProjects, archivedIds, swarmStats.byProject, projectTaskCounts, busyProjectIds],
  );

  const visibleProjects =
    showAllProjects || projectSearch.trim().length > 0
      ? sortedActiveProjects
      : sortedActiveProjects.slice(0, PROJECTS_SHOWN);

  const archiveSuggestions = useMemo(
    () => (projectRadar?.archive_suggestions ?? []).slice(0, 2),
    [projectRadar?.archive_suggestions],
  );

  const filteredThreads = useMemo(() => {
    const q = threadSearch.trim().toLowerCase();
    const base = !q
      ? threads
      : threads.filter(
          (t) =>
            (t.title ?? '').toLowerCase().includes(q) ||
            t.channel.toLowerCase().includes(q) ||
            t.thread_id.toLowerCase().includes(q),
        );
    return sortThreadsActiveFirst(base, busy.threads);
  }, [threads, threadSearch, busy.threads]);

  const toggleProjectTree = (projectId: string) => {
    setExpandedProjectIds((prev) => ({ ...prev, [projectId]: !prev[projectId] }));
  };

  const sideThreads = useMemo(
    () => filteredThreads.filter((t) => t.thread_kind !== 'main' && t.thread_id !== mainThreadId),
    [filteredThreads, mainThreadId],
  );

  const chats = isSimple ? sideThreads : filteredThreads;
  const visibleChats =
    showAllChats || threadSearch.trim().length > 0 ? chats : chats.slice(0, CHATS_SHOWN);
  const go = (run: () => void) => () => {
    run();
    onCloseMobile();
  };

  const swarmSignal: { tone: 'ask' | 'busy'; label: string } | null =
    swarmAttentionCount > 0
      ? { tone: 'ask', label: tr('waitingCount', { n: swarmAttentionCount }) }
      : swarmStats.activeTotal > 0
        ? { tone: 'busy', label: tr('runningCount', { n: swarmStats.activeTotal }) }
        : null;

  const openMain = () => {
    if (mainThreadId) onSelectThread(mainThreadId);
    else onSelectView('chat');
  };
  const onMain = view === 'chat' && (!mainThreadId || activeThreadId === mainThreadId);

  const nav: {
    key: string;
    label: string;
    icon: OnebotIcon;
    active: boolean;
    signal?: { tone: 'ask' | 'busy'; label: string } | null;
    count?: number;
    run: () => void;
  }[] = isSimple
    ? [
        { key: 'chat', label: c('navMain'), icon: ChatIcon, active: onMain, run: openMain },
        { key: 'feed', label: c('navFeed'), icon: FeedIcon, active: view === 'feed', count: unreadFeedCount, run: () => onSelectView('feed') },
        ...(showIdeas
          ? [{ key: 'ideas', label: c('navIdeas'), icon: IdeasIcon, active: view === 'ideas', count: openIdeasCount, run: () => onSelectView('ideas') }]
          : []),
        { key: 'goals', label: c('navGoals'), icon: GoalsIcon, active: view === 'goals', count: activeGoalsCount, run: () => onSelectView('goals') },
        { key: 'library', label: c('navLibrary'), icon: LibraryIcon, active: view === 'library', run: () => onSelectView('library') },
        { key: 'projects', label: tr('projects'), icon: ProjectsIcon, active: view === 'projects', run: onOpenProjects },
      ]
    : [
        { key: 'swarms', label: tr('swarms'), icon: SwarmsIcon, active: view === 'swarms', signal: swarmSignal, run: () => onSelectView('swarms') },
        { key: 'projects', label: tr('projects'), icon: ProjectsIcon, active: view === 'projects' && activeProjectId === null, run: onOpenProjects },
        { key: 'chat', label: tr('chat'), icon: ChatIcon, active: onMain, run: openMain },
      ];

  const filterLabel =
    projectProfileFilter !== 'all'
      ? projectProfileFilter.charAt(0).toUpperCase() + projectProfileFilter.slice(1)
      : projectSourceFilter !== 'all'
        ? ENGINE_NAMES[projectSourceFilter]
        : null;

  const archive = (projectId: string, name: string, reason: string) => {
    setArchiveAnnouncement(tr('archivedNotice', { name }));
    void onToggleProjectArchive?.(projectId, true, reason);
  };

  const renderSession = (p: ProjectInfo, s: ExternalSession) => {
    const selected =
      view === 'projects' &&
      activeProjectId === p.project_id &&
      activeExternalSession?.source === s.source &&
      activeExternalSession?.sessionId === s.session_id;
    const working = busy.sessions.has(`${s.source}:${s.session_id}`);
    const engine = ENGINE_NAMES[s.source] ?? s.source;
    return (
      <button
        key={`${s.source}:${s.session_id}`}
        type="button"
        title={[engine, claudeProfiles.length > 1 && s.source === 'claude-code' ? s.profile : null]
          .filter(Boolean)
          .join(', ')}
        onClick={go(() => onSelectExternalSession(p.project_id, s.source, s.session_id))}
        className={`${ROW} !min-h-[30px] pointer-coarse:!min-h-[44px] !gap-2 !pl-[30px] ${rowTone(selected)}`}
      >
        <span className="min-w-0 flex-1 truncate">{s.title || engine}</span>
        {working ? (
          <span role="img" aria-label={tr('agentWorking')} className="lb-dot" data-tone="busy" />
        ) : (
          <span className="shrink-0 text-2xs lb-text-dim tabular-nums">{fmtRelative(s.updated_at)}</span>
        )}
      </button>
    );
  };

  const renderProject = (p: ProjectInfo) => {
    const name = p.name || p.project_id;
    const selected = view === 'projects' && activeProjectId === p.project_id && !activeExternalSession;
    const open = Boolean(expandedProjectIds[p.project_id]);
    const pSessions = sessionsByProject.get(p.project_id) ?? [];
    const pSwarm = swarmStats.byProject.get(p.project_id);
    const working =
      (pSwarm?.active ?? 0) > 0 ||
      (projectTaskCounts.get(p.project_id)?.active ?? 0) > 0 ||
      busyProjectIds.has(p.project_id);
    const waiting = pSwarm?.attention ?? 0;
    return (
      <div key={p.project_id}>
        <div className={`group ${ROW} !gap-0 !px-0 ${rowTone(selected)}`}>
          <button
            type="button"
            onClick={() => toggleProjectTree(p.project_id)}
            aria-expanded={open}
            aria-label={tr('expandChatsOf', { id: name })}
            className="flex h-8 w-7 shrink-0 items-center justify-center text-[var(--lb-text-subtle)] hover:text-[var(--lb-text)] pointer-coarse:h-11 pointer-coarse:w-9"
          >
            {open ? <ChevronDownIcon size={14} /> : <ChevronRightIcon size={14} />}
          </button>
          <button
            type="button"
            onClick={go(() => {
              onSelectProject(p.project_id);
              setExpandedProjectIds((prev) => ({ ...prev, [p.project_id]: true }));
            })}
            className="flex min-h-[inherit] min-w-0 flex-1 items-center gap-2 pr-2.5 text-left"
          >
            <span className="min-w-0 flex-1 truncate">{name}</span>
            {waiting > 0 ? (
              <span role="img" aria-label={tr('waitingCount', { n: waiting })} className="lb-dot" data-tone="ask" />
            ) : working ? (
              <span role="img" aria-label={tr('agentWorking')} className="lb-dot" data-tone="busy" />
            ) : null}
          </button>
          {onToggleProjectArchive && (
            <button
              type="button"
              onClick={() => archive(p.project_id, name, 'manual')}
              title={tr('archiveProject')}
              aria-label={`${tr('archiveProject')}: ${name}`}
              className="flex h-6 w-0 shrink-0 items-center justify-center overflow-hidden rounded-md text-[var(--lb-text-subtle)] group-focus-within:mr-1 group-focus-within:w-6 group-hover:mr-1 group-hover:w-6 hover:text-[var(--lb-text)] pointer-coarse:hidden"
            >
              <ArchiveIcon size={16} />
            </button>
          )}
        </div>

        {open && (
          <div className="pb-1.5">
            {pSessions.slice(0, 5).map((s) => renderSession(p, s))}
            {pSessions.length === 0 && activeProjectId !== p.project_id && (
              <p className="py-1 pr-2 pl-[30px] text-2xs lb-text-dim">{tr('openProjectToLoad')}</p>
            )}
            <div className="flex flex-wrap items-center pl-[22px]">
              {pSessions.length > 5 && (
                <button
                  type="button"
                  onClick={go(() => onSelectProject(p.project_id))}
                  className="lb-quiet-btn !min-h-7 !px-2 !text-2xs pointer-coarse:!min-h-11"
                >
                  {tr('moreInProject', { n: pSessions.length - 5 })}
                </button>
              )}
              <button
                type="button"
                onClick={go(() =>
                  onStartNewExternalSession(
                    p.project_id,
                    projectSourceFilter === 'all' ? 'claude-code' : projectSourceFilter,
                  ),
                )}
                aria-label={`${tr('newChatHere')}: ${name}`}
                className="lb-quiet-btn !min-h-7 !px-2 !text-2xs pointer-coarse:!min-h-11"
              >
                {tr('newChatHere')}
              </button>
              {p.is_git_repo !== false && (
                <button
                  type="button"
                  onClick={go(() => onQuickNewSwarm(p.project_id))}
                  aria-label={`${tr('newSwarmHere')}: ${name}`}
                  className="lb-quiet-btn !min-h-7 !px-2 !text-2xs pointer-coarse:!min-h-11"
                >
                  {tr('newSwarmHere')}
                </button>
              )}
            </div>
          </div>
        )}
      </div>
    );
  };

  const projectsSection = (
    <section aria-label={tr('projects')}>
      <div className="mb-1 flex items-center gap-1">
        <label className="lb-field !min-h-[32px] flex-1 !bg-transparent hover:!bg-[var(--lb-hover)] focus-within:!bg-[var(--lb-hover)] pointer-coarse:!min-h-[44px]">
          <SearchIcon size={16} />
          <input
            type="search"
            value={projectSearch}
            onChange={(e) => setProjectSearch(e.target.value)}
            placeholder={tr('searchProject')}
            aria-label={tr('searchProject')}
          />
        </label>
        <div data-project-filter className="relative">
          <button
            type="button"
            onClick={() => setFilterOpen((v) => !v)}
            aria-expanded={filterOpen}
            aria-haspopup="true"
            title={tr('filter')}
            aria-label={tr('filter')}
            data-testid="project-filter"
            className="lb-icon-btn"
          >
            <FilterIcon size={16} />
            {filterLabel && <span aria-hidden="true" className="absolute top-1.5 right-1.5 h-1.5 w-1.5 rounded-full bg-[var(--lb-text)]" />}
          </button>
          {filterOpen && (
            <div className="lb-menu absolute top-full right-0 z-20 mt-1 w-52">
              <div className="lb-menu-label !pt-1">{tr('filterAgent')}</div>
              {(['all', 'claude-code', 'antigravity', 'codex-cli', 'grok-build'] as const).map((key) => {
                const on = projectSourceFilter === key && projectProfileFilter === 'all';
                return (
                  <button
                    key={key}
                    type="button"
                    aria-pressed={on}
                    onClick={() => {
                      setProjectSourceFilter(key);
                      setProjectProfileFilter('all');
                      setFilterOpen(false);
                    }}
                    className={`lb-menu-item ${on ? '!text-[var(--lb-text)]' : ''}`}
                  >
                    <span className="min-w-0 flex-1 truncate">{key === 'all' ? tr('filterAll') : ENGINE_NAMES[key]}</span>
                    {on && <CheckIcon size={16} />}
                  </button>
                );
              })}
              {claudeProfiles.length > 1 && (
                <>
                  <div className="lb-menu-sep" />
                  <div className="lb-menu-label !pt-1">{tr('filterAccount')}</div>
                  {claudeProfiles.map((prof) => {
                    const on = projectProfileFilter === prof.id;
                    return (
                      <button
                        key={prof.id}
                        type="button"
                        aria-pressed={on}
                        onClick={() => {
                          setProjectProfileFilter(prof.id);
                          setProjectSourceFilter('claude-code');
                          setFilterOpen(false);
                        }}
                        className={`lb-menu-item ${on ? '!text-[var(--lb-text)]' : ''}`}
                      >
                        <span className="min-w-0 flex-1 truncate">{profileLabel(prof)}</span>
                        {on && <CheckIcon size={16} />}
                      </button>
                    );
                  })}
                </>
              )}
            </div>
          )}
        </div>
      </div>

      {filterLabel && (
        <button
          type="button"
          onClick={() => {
            setProjectSourceFilter('all');
            setProjectProfileFilter('all');
          }}
          aria-label={tr('clearFilter')}
          className="lb-quiet-btn mb-1 !min-h-7 !text-2xs pointer-coarse:!min-h-11"
        >
          {tr('filteredBy', { what: filterLabel })}
          <CloseIcon size={14} />
        </button>
      )}

      {visibleProjects.length === 0 && sortedArchivedProjects.length === 0 ? (
        <p className="px-2.5 py-2 text-2xs lb-text-dim">{tr('noProjects')}</p>
      ) : (
        <>
          {visibleProjects.map(renderProject)}
          {projectSearch.trim().length === 0 && sortedActiveProjects.length > PROJECTS_SHOWN && (
            <button
              type="button"
              onClick={() => setShowAllProjects((v) => !v)}
              className={`${ROW} !pl-7 !text-2xs !text-[var(--lb-text-dim)] hover:!text-[var(--lb-text)]`}
            >
              {showAllProjects
                ? tr('showFewerProjects')
                : tr('showMoreProjects', { n: sortedActiveProjects.length - PROJECTS_SHOWN })}
            </button>
          )}
        </>
      )}

      {onToggleProjectArchive && archiveSuggestions.length > 0 && (
        <details className="group/arch">
          <summary className={`${ROW} cursor-pointer list-none !gap-1.5 !px-1.5 !text-2xs !text-[var(--lb-text-dim)] hover:!text-[var(--lb-text)]`}>
            <ChevronRightIcon size={14} className="transition-transform group-open/arch:rotate-90" />
            {tr('readyToArchive', { n: archiveSuggestions.length })}
          </summary>
          {archiveSuggestions.map((sug) => (
            <div key={sug.project_id} className="flex min-h-[32px] items-center gap-1 pl-7">
              <button
                type="button"
                onClick={go(() => onSelectProject(sug.project_id))}
                title={sug.reason}
                className="min-w-0 flex-1 truncate text-left text-[13px] lb-text-muted hover:text-[var(--lb-text)]"
              >
                {sug.project_name}
              </button>
              <button
                type="button"
                onClick={() => archive(sug.project_id, sug.project_name, sug.reason_code)}
                className="lb-quiet-btn !min-h-7 !px-2 !text-2xs pointer-coarse:!min-h-11"
              >
                {tr('archiveNow')}
              </button>
              {onDismissArchiveSuggestion && (
                <button
                  type="button"
                  onClick={() => {
                    setArchiveAnnouncement(tr('dismissedNotice', { name: sug.project_name }));
                    void onDismissArchiveSuggestion(sug.project_id);
                  }}
                  className="lb-quiet-btn !min-h-7 !px-2 !text-2xs pointer-coarse:!min-h-11"
                >
                  {tr('keepActive')}
                </button>
              )}
            </div>
          ))}
        </details>
      )}

      {sortedArchivedProjects.length > 0 && (
        <details className="group/arch">
          <summary className={`${ROW} cursor-pointer list-none !gap-1.5 !px-1.5 !text-2xs !text-[var(--lb-text-dim)] hover:!text-[var(--lb-text)]`}>
            <ChevronRightIcon size={14} className="transition-transform group-open/arch:rotate-90" />
            {tr('archivedSection', { n: sortedArchivedProjects.length })}
          </summary>
          {sortedArchivedProjects.map((p) => {
            const name = p.name || p.project_id;
            return (
              <div
                key={p.project_id}
                className={`${ROW} !gap-1 !pr-1 !pl-7 ${rowTone(view === 'projects' && activeProjectId === p.project_id)}`}
              >
                <button
                  type="button"
                  onClick={go(() => onSelectProject(p.project_id))}
                  className="min-w-0 flex-1 truncate text-left"
                >
                  {name}
                </button>
                {onToggleProjectArchive && (
                  <button
                    type="button"
                    onClick={() => {
                      setArchiveAnnouncement(tr('restoredNotice', { name }));
                      void onToggleProjectArchive(p.project_id, false);
                    }}
                    title={tr('restoreProject')}
                    aria-label={`${tr('restoreProject')}: ${name}`}
                    className="lb-icon-btn !h-7 !w-7 pointer-coarse:!h-11 pointer-coarse:!w-11"
                  >
                    <RestoreIcon size={16} />
                  </button>
                )}
              </div>
            );
          })}
        </details>
      )}
    </section>
  );

  const chatsSection = (
    <section aria-label={tr('chats')}>
      <h2 className="px-2.5 pb-1 text-2xs font-normal !tracking-normal lb-text-dim">{tr('chats')}</h2>
      {((isSimple ? threads.length - 1 : threads.length) > 12 || threadSearch !== '') && (
        <label className="lb-field mb-1 !min-h-[32px] !bg-transparent hover:!bg-[var(--lb-hover)] focus-within:!bg-[var(--lb-hover)] pointer-coarse:!min-h-[44px]">
          <SearchIcon size={16} />
          <input
            type="search"
            value={threadSearch}
            onChange={(e) => setThreadSearch(e.target.value)}
            placeholder={tr('searchChat')}
            aria-label={tr('searchChat')}
          />
        </label>
      )}
      {visibleChats.length === 0 ? (
        <p className="px-2.5 py-1 text-2xs lb-text-dim">
          {threadSearch.trim() ? tr('noChatsMatch') : tr('noChatsYet')}
        </p>
      ) : (
        visibleChats.map((t) => {
          const isWa = t.channel === 'whatsapp';
          const selected = view === 'chat' && activeThreadId === t.thread_id;
          const mark = busy.threads.get(t.thread_id);
          const title =
            t.thread_kind === 'main' || t.title === 'Main chat'
              ? c('navMain')
              : t.title || (isWa ? 'WhatsApp' : tr('newChat'));
          return (
            <button
              key={t.thread_id}
              type="button"
              title={t.pinned_slot ? `${title} (${t.pinned_slot})` : title}
              onClick={go(() => onSelectThread(t.thread_id))}
              className={`${ROW} ${rowTone(selected)}`}
            >
              {mark && <RingEmblem className="-mx-0.5 h-[18px] w-[18px] shrink-0" state={mark} />}
              <span className="min-w-0 flex-1 truncate">{title}</span>
              {isWa && <PhoneIcon size={16} title="WhatsApp" className="shrink-0 text-[var(--lb-text-subtle)]" />}
              <span className="shrink-0 text-2xs lb-text-dim tabular-nums">
                {mark ? tr(mark === 'approval' ? 'waitingForYou' : 'agentWorking') : fmtRelative(t.updated_at)}
              </span>
            </button>
          );
        })
      )}
      {!showAllChats && threadSearch.trim().length === 0 && chats.length > CHATS_SHOWN && (
        <button
          type="button"
          onClick={() => setShowAllChats(true)}
          className={`${ROW} !text-2xs !text-[var(--lb-text-dim)] hover:!text-[var(--lb-text)]`}
        >
          {tr('showMoreChats', { n: chats.length - CHATS_SHOWN })}
        </button>
      )}
    </section>
  );

  const rail = (
    <div
      className="lb-sidebar-surface lb-macos-titlebar-pad flex h-full w-full max-w-full flex-col overflow-x-hidden"
      style={{ paddingTop: 'env(safe-area-inset-top)' }}
    >
      <div className="flex h-[52px] shrink-0 items-center gap-2 pr-2.5 pl-4">
        <MascotHub size={26} side="below" />
        <span translate="no" className="min-w-0 flex-1 truncate text-sm font-semibold tracking-[-0.01em]">
          theONEBOT
        </span>
        <button
          type="button"
          onClick={onCollapseDesktop}
          title={tr('collapseSidebar')}
          aria-label={tr('collapseSidebar')}
          className="lb-icon-btn max-md:!hidden"
        >
          <SidebarIcon size={18} />
        </button>
        <button type="button" onClick={onCloseMobile} aria-label={tr('closeMenu')} className="lb-icon-btn md:!hidden">
          <CloseIcon size={18} />
        </button>
      </div>

      <div className="flex shrink-0 items-center gap-1.5 px-2.5 pt-1 pb-3">
        {isSimple ? (
          <button
            type="button"
            onClick={go(onNewThread)}
            className="neu-btn-gold flex min-h-[36px] min-w-0 flex-1 items-center justify-center gap-2 px-3 text-[13px] font-semibold pointer-coarse:min-h-[44px]"
          >
            <ComposeIcon size={16} />
            <span className="truncate">{tr('newChat')}</span>
          </button>
        ) : (
          <>
            <button
              type="button"
              onClick={go(() => onQuickNewSwarm())}
              className="neu-btn-gold flex min-h-[36px] min-w-0 flex-1 items-center justify-center gap-2 px-3 text-[13px] font-semibold pointer-coarse:min-h-[44px]"
            >
              <PlusIcon size={16} />
              <span className="truncate">{tr('newSwarm')}</span>
            </button>
            <button
              type="button"
              onClick={go(onNewThread)}
              title={tr('newChat')}
              aria-label={tr('newChat')}
              className="lb-icon-btn !h-9 !w-9 pointer-coarse:!h-11 pointer-coarse:!w-11"
            >
              <ComposeIcon size={18} />
            </button>
          </>
        )}
      </div>

      <nav aria-label={tr('mainMenu')} className="shrink-0 space-y-px px-2.5 pb-4">
        {nav.map((item) => {
          const Icon = item.icon;
          return (
            <button
              key={item.key}
              type="button"
              data-nav={item.key}
              aria-current={item.active ? 'page' : undefined}
              onClick={go(item.run)}
              className={`${ROW} !min-h-[34px] font-medium pointer-coarse:!min-h-[44px] ${rowTone(item.active)}`}
            >
              <Icon size={18} className="shrink-0" />
              <span className="min-w-0 flex-1 truncate">{item.label}</span>
              {(item.count ?? 0) > 0 && (
                <span className="shrink-0 text-2xs lb-text-dim tabular-nums">{item.count}</span>
              )}
              {item.signal && (
                <span role="img" aria-label={item.signal.label} title={item.signal.label} className="lb-dot" data-tone={item.signal.tone} />
              )}
            </button>
          );
        })}
      </nav>

      <div className="lb-scroll-y min-h-0 flex-1 space-y-5 px-2.5 pb-4">
        {!isSimple && projectsSection}
        {chatsSection}
        <p role="status" className="sr-only">
          {archiveAnnouncement}
        </p>
      </div>

      <div
        className="flex shrink-0 items-center gap-0.5 px-2.5 pt-2"
        style={{ paddingBottom: 'max(0.625rem, env(safe-area-inset-bottom))' }}
      >
        <button
          type="button"
          onClick={(e) => {
            const rect = e.currentTarget.getBoundingClientRect();
            onCloseMobile();
            onToggleTools(rect);
          }}
          aria-expanded={toolsOpen}
          aria-haspopup="dialog"
          data-testid="tools-trigger"
          className="lb-quiet-btn min-w-0 !flex-1 !gap-2.5"
        >
          <ToolsIcon size={18} />
          <span className="truncate">{tt('title')}</span>
          {toolsAttention && <span aria-hidden="true" className="lb-dot" data-tone="ask" />}
        </button>
        <button
          type="button"
          onClick={() => onChangeColorMode(resolvedMode === 'dark' ? 'light' : 'dark')}
          title={tt(resolvedMode === 'dark' ? 'toLight' : 'toDark')}
          aria-label={tt(resolvedMode === 'dark' ? 'toLight' : 'toDark')}
          data-testid="mode-toggle"
          className="lb-icon-btn"
        >
          {resolvedMode === 'dark' ? <SunIcon size={18} /> : <MoonIcon size={18} />}
        </button>
        <button
          type="button"
          onClick={() => chooseLang(nextLang)}
          title={langTitle}
          aria-label={langTitle}
          className="lb-icon-btn text-2xs font-medium"
        >
          {LANGS.find((l) => l.id === lang)?.short}
        </button>
        <button
          type="button"
          onClick={go(onOpenCommandPalette)}
          title={tr('commandPalette')}
          aria-label={tr('commandPalette')}
          className="lb-icon-btn text-2xs font-medium"
        >
          <span className="max-md:hidden">⌘K</span>
          <SearchIcon size={18} className="md:hidden" />
        </button>
      </div>
    </div>
  );

  return (
    <>
      {!desktopCollapsed && (
        <aside className="hidden h-full w-[252px] shrink-0 border-r border-[var(--lb-border)] md:block">
          {rail}
        </aside>
      )}

      {mobileOpen && (
        <div
          className="fixed inset-0 z-40 flex md:hidden"
          role="dialog"
          aria-modal="true"
          aria-label={tr('navLabel')}
        >
          <button
            type="button"
            tabIndex={-1}
            aria-label={tr('closeMenu')}
            onClick={onCloseMobile}
            className="fixed inset-0 bg-black/55"
          />
          <aside
            ref={mobileDrawerRef}
            className="relative z-10 h-full w-[84vw] max-w-[320px] bg-[var(--lb-sidebar)]"
          >
            {rail}
          </aside>
        </div>
      )}
    </>
  );
}

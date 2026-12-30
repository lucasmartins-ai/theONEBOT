import { useEffect, useMemo, useRef, useState } from 'react';
import {
  Activity,
  Archive,
  ArchiveRestore,
  Brain,
  Bot,
  Check,
  CheckSquare,
  ChevronDown,
  ChevronRight,
  Code2,
  Cpu,
  Database,
  FileDiff,
  FolderGit2,
  GitFork,
  HeartPulse,
  LayoutGrid,
  Lightbulb,
  Link2,
  LogOut,
  MessageSquare,
  Monitor,
  Moon,
  Newspaper,
  Palette,
  PanelLeftClose,
  Plus,
  RefreshCw,
  Search,
  ShieldAlert,
  Smartphone,
  Sparkles,
  SquarePen,
  Sun,
  Terminal,
  X,
} from 'lucide-react';
import type {
  ClaudeProfileInfo,
  ExternalSession,
  ExternalSource,
  ProjectInfo,
  ProjectRadarResponse,
  SlotStatus,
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
import { buildSimpleModeUrl, type UiMode } from '../utils/uiMode';
import { RingEmblem, type RingState } from './RingEmblem';
import { useBusyPlaces } from './MascotHub';
import { LANGS, translate, useLang, useT, type Lang } from '../i18n';
import { chooseLang } from '../i18n/daemonLang';
import { common } from '../i18n/messages/common';
import { sidebarMsg } from '../i18n/messages/sidebar';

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
  colorMode: ColorMode;
  overallHealth: 'healthy' | 'degraded' | 'critical';
  healthIssuesCount: number;
  unreadFeedCount?: number;
  openIdeasCount?: number;
  showIdeas?: boolean;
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
  slots: SlotStatus[];
  approvalsCount: number;
  swarms?: readonly SwarmListItem[];
  swarmAttentionCount?: number;
  projectRadar?: ProjectRadarResponse | null;
  sseConnected: boolean;
  ringState?: RingState;
  mobileOpen: boolean;
  desktopCollapsed: boolean;
  onCloseMobile: () => void;
  onCollapseDesktop: () => void;
  onOpenCommandPalette: () => void;
  onSelectThread: (threadId: string) => void;
  onNewThread: () => void;
  onQuickNewSwarm?: (projectId?: string) => void;
  onSelectProject: (projectId: string | null) => void;
  onSelectExternalSession: (projectId: string, source: string, sessionId: string) => void;
  onStartNewExternalSession: (projectId: string, source: ExternalSource) => void;
  onSelectView: (view: WorkspaceView) => void;
  onOpenProjects: () => void;
  onOpenLearnings?: () => void;
  onToggleUiMode: (mode: UiMode) => void;
  onChangeColorMode: (mode: ColorMode) => void;
  onOpenMemory: () => void;
  onRefresh: () => void;
  onToggleProjectArchive?: (projectId: string, archived: boolean, reason?: string) => void | Promise<void>;
  onDismissArchiveSuggestion?: (projectId: string) => void | Promise<void>;
  onLogout: () => void;
}

/** Endonyms: each language is always named in itself. */
const LANG_NAMES: Record<Lang, string> = { en: 'English', pt: 'Português' };

function fmtRelative(epochSecs: number): string {
  if (!epochSecs) return '';
  const diff = Math.max(0, Math.floor(Date.now() / 1000) - epochSecs);
  if (diff < 60) return translate(sidebarMsg, 'now');
  if (diff < 3600) return `${Math.floor(diff / 60)}m`;
  if (diff < 86400) return `${Math.floor(diff / 3600)}h`;
  return `${Math.floor(diff / 86400)}d`;
}

function sourceDot(source: string): string {
  switch (source) {
    case 'claude-code':
      return 'bg-[color:var(--lb-accent)]';
    case 'antigravity':
      return 'bg-emerald-400';
    case 'codex-cli':
      return 'bg-sky-400';
    case 'grok-build':
      return 'bg-violet-400';
    default:
      return 'bg-[var(--lb-text-dim)]';
  }
}

function sourceShortLabel(source: string): string {
  if (source === 'claude-code') return 'C';
  if (source === 'antigravity') return 'A';
  if (source === 'codex-cli') return 'X';
  if (source === 'grok-build') return 'G';
  return '?';
}

export function Sidebar({
  view,
  uiMode,
  colorMode,
  overallHealth,
  healthIssuesCount,
  unreadFeedCount = 0,
  openIdeasCount = 0,
  showIdeas = true,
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
  slots,
  approvalsCount,
  swarms = [],
  swarmAttentionCount = 0,
  projectRadar = null,
  sseConnected,
  ringState = 'idle',
  mobileOpen,
  desktopCollapsed,
  onCloseMobile,
  onCollapseDesktop,
  onOpenCommandPalette,
  onSelectThread,
  onNewThread,
  onQuickNewSwarm,
  onSelectProject,
  onSelectExternalSession,
  onStartNewExternalSession,
  onSelectView,
  onOpenProjects,
  onOpenLearnings,
  onToggleUiMode,
  onChangeColorMode,
  onOpenMemory,
  onRefresh,
  onToggleProjectArchive,
  onDismissArchiveSuggestion,
  onLogout,
}: SidebarProps) {
  const tr = useT(sidebarMsg);
  const c = useT(common);
  const busy = useBusyPlaces();
  const lang = useLang();
  const nextLang: Lang = lang === 'en' ? 'pt' : 'en';
  const langTitle = tr('langToggle', { current: LANG_NAMES[lang], next: LANG_NAMES[nextLang] });
  const isSimple = uiMode === 'simple';
  const [projectsExpanded, setProjectsExpanded] = useState(true);
  const [threadsExpanded, setThreadsExpanded] = useState(true);
  const [projectSearch, setProjectSearch] = useState('');
  const [projectSourceFilter, setProjectSourceFilter] = useState<'all' | ExternalSource>('all');
  const [projectProfileFilter, setProjectProfileFilter] = useState<'all' | string>('all');
  const [expandedProjectIds, setExpandedProjectIds] = useState<Record<string, boolean>>({});
  const [showAllProjects, setShowAllProjects] = useState(false);
  const [threadSearch, setThreadSearch] = useState('');
  const [copiedLink, setCopiedLink] = useState(false);
  const [archiveAnnouncement, setArchiveAnnouncement] = useState('');
  const mobileDrawerRef = useRef<HTMLElement | null>(null);

  const copySimpleModeLink = async () => {
    try {
      await navigator.clipboard.writeText(buildSimpleModeUrl());
      setCopiedLink(true);
      window.setTimeout(() => setCopiedLink(false), 1800);
    } catch {
      // Ignore clipboard failures in restricted contexts.
    }
  };

  // Auto-expand the active project in the T3 tree.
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

  const healthySlots = slots.filter((s) => s.circuit_state === 'CLOSED').length;
  const worktreeCount = tasks.filter((t) => Boolean(t.worktree_path || t.branch_name)).length;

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
      const needsOk =
        s.status !== 'DONE' &&
        s.status !== 'CANCELLED' &&
        (s.status === 'AWAITING_PLAN' ||
          s.node_counts.awaiting_merge > 0 ||
          s.node_counts.blocked > 0 ||
          s.node_counts.failed > 0);
      if (isActive) activeTotal += 1;
      if (!s.project_id) continue;
      const cur = byProject.get(s.project_id) ?? { active: 0, attention: 0 };
      if (isActive) cur.active += 1;
      if (needsOk) cur.attention += 1;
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
      : sortedActiveProjects.slice(0, 14);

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

  const tools: {
    id: Exclude<
      WorkspaceView,
      | 'chat'
      | 'swarms'
      | 'feed'
      | 'ideas'
      | 'goals'
      | 'library'
      | 'projects'
      | 'studio'
      | 'approvals'
      | 'setup'
      | 'remote'
    >;
    label: string;
    icon: typeof Activity;
    badge?: number | string;
    alert?: boolean;
  }[] = [
    {
      id: 'health',
      label: tr('health'),
      icon: HeartPulse,
      badge: healthIssuesCount > 0 ? healthIssuesCount : overallHealth === 'healthy' ? 'OK' : '!',
      alert: healthIssuesCount > 0 || overallHealth !== 'healthy',
    },
    {
      id: 'activity',
      label: tr('activity'),
      icon: Activity,
      badge: approvalsCount > 0 ? approvalsCount : undefined,
      alert: approvalsCount > 0,
    },
    {
      id: 'diffs',
      label: 'Diffs',
      icon: FileDiff,
      badge: worktreeCount > 0 ? worktreeCount : undefined,
    },
    { id: 'terminal', label: 'Terminal', icon: Terminal },
    { id: 'bots', label: 'Bots', icon: Bot },
    {
      id: 'pool',
      label: 'Pool',
      icon: Cpu,
      badge: slots.length > 0 ? `${healthySlots}/${slots.length}` : undefined,
    },
  ];

  const sideThreads = useMemo(
    () => filteredThreads.filter((t) => t.thread_kind !== 'main' && t.thread_id !== mainThreadId),
    [filteredThreads, mainThreadId],
  );

  const simpleRailContent = (
    <div
      className="lb-sidebar-surface lb-macos-titlebar-pad flex h-full w-full max-w-full flex-col overflow-x-hidden"
      style={{
        paddingTop: 'max(0.85rem, env(safe-area-inset-top))',
        paddingBottom: 'max(0.85rem, env(safe-area-inset-bottom))',
      }}
    >
      {/* Companion Brand Header */}
      <div className="flex items-center justify-between gap-2 px-4 pb-3">
        <button
          type="button"
          onClick={() => {
            if (mainThreadId) onSelectThread(mainThreadId);
            else onSelectView('chat');
            onCloseMobile();
          }}
          className="flex min-w-0 items-center gap-2.5 text-left"
        >
          <div className="neu-well flex h-10 w-10 shrink-0 items-center justify-center rounded-xl">
            <RingEmblem className="h-7 w-7" state={ringState} />
          </div>
          <div className="min-w-0">
            <div className="flex items-center gap-1.5">
              <span translate="no" className="lb-gold-glow truncate text-[15px] font-bold tracking-tight">
                theONEBOT
              </span>
              <span
                title={sseConnected ? tr('connected') : tr('reconnecting')}
                className={`h-2 w-2 shrink-0 rounded-full ${
                  !sseConnected
                    ? 'bg-rose-400'
                    : overallHealth === 'healthy'
                      ? 'bg-emerald-400 shadow-[0_0_7px_#34d399]'
                      : 'bg-amber-400 shadow-[0_0_7px_#f59e0b]'
                }`}
              />
            </div>
            <p className="truncate text-xs lb-text-muted">{tr('proactiveCompanion')}</p>
          </div>
        </button>

        <button
          type="button"
          onClick={() => chooseLang(nextLang)}
          title={langTitle}
          aria-label={langTitle}
          className="neu-btn ml-auto flex h-9 pointer-coarse:h-11 w-9 pointer-coarse:w-11 shrink-0 items-center justify-center rounded-lg font-mono text-2xs font-semibold lb-text-muted"
        >
          {LANGS.find((l) => l.id === lang)?.short}
        </button>
        <button
          type="button"
          onClick={onCollapseDesktop}
          title={tr('collapseSidebar')}
          className="neu-btn hidden h-9 pointer-coarse:h-11 w-9 pointer-coarse:w-11 items-center justify-center rounded-lg lb-text-muted md:flex"
        >
          <PanelLeftClose className="h-4 w-4" />
        </button>
        <button
          type="button"
          onClick={onCloseMobile}
          aria-label={tr('closeMenu')}
          className="neu-btn flex h-10 pointer-coarse:h-11 w-10 pointer-coarse:w-11 items-center justify-center rounded-xl lb-text-muted md:hidden"
        >
          <X className="h-4 w-4" />
        </button>
      </div>

      {/* Grouped Companion Navigation */}
      <div className="px-3 pb-3">
        <span className="mb-1.5 block px-2 font-mono text-2xs font-semibold tracking-[0.12em] lb-text-dim uppercase">
          Companion
        </span>
        <nav aria-label={tr('mainMenu')} className="space-y-1">
          {(
            [
              { id: 'chat', label: c('navMain'), icon: MessageSquare, badge: undefined },
              {
                id: 'swarms',
                label: tr('swarms'),
                icon: GitFork,
                badge:
                  swarmAttentionCount > 0
                    ? swarmAttentionCount
                    : swarmStats.activeTotal > 0
                      ? swarmStats.activeTotal
                      : undefined,
              },
              {
                id: 'feed',
                label: c('navFeed'),
                icon: Newspaper,
                badge: unreadFeedCount > 0 ? unreadFeedCount : undefined,
              },
              {
                id: 'ideas',
                label: c('navIdeas'),
                icon: Lightbulb,
                badge: openIdeasCount > 0 ? openIdeasCount : undefined,
              },
              {
                id: 'goals',
                label: c('navGoals'),
                icon: CheckSquare,
                badge: activeGoalsCount > 0 ? activeGoalsCount : undefined,
              },
              { id: 'library', label: c('navLibrary'), icon: LayoutGrid, badge: undefined },
              { id: 'bots', label: 'Bots', icon: Bot, badge: undefined },
            ] as const
          )
            .filter((item) => item.id !== 'ideas' || showIdeas)
            .map((item) => {
            const Icon = item.icon;
            const active =
              item.id === 'chat'
                ? view === 'chat' && (!mainThreadId || activeThreadId === mainThreadId)
                : view === item.id;
            return (
              <button
                key={item.id}
                type="button"
                onClick={() => {
                  if (item.id === 'chat' && mainThreadId) {
                    onSelectThread(mainThreadId);
                  } else {
                    onSelectView(item.id);
                  }
                  onCloseMobile();
                }}
                className={`flex min-h-[40px] pointer-coarse:min-h-[44px] w-full items-center justify-between gap-2 rounded-lg px-3 py-2 text-sm font-medium transition ${
                  active ? 'neu-active lb-text-accent' : 'lb-text-muted hover:bg-[var(--lb-surface-hi)]'
                }`}
              >
                <span className="inline-flex items-center gap-2.5">
                  <Icon className="h-4 w-4 shrink-0" />
                  <span>{item.label}</span>
                </span>
                {item.badge !== undefined && (
                  <span className="lb-tag lb-tag-bare text-xs font-semibold lb-badge-neutral font-mono tabular-nums">
                    {item.badge}
                  </span>
                )}
              </button>
            );
          })}
        </nav>
      </div>

      {/* Side chats + Collapsible Mais group (Kestrel craft) */}
      <div className="lb-scroll-y flex-1 space-y-4 border-t border-[var(--lb-border)] px-3 pt-3 pb-3">
        <div>
          <div className="mb-1.5 flex items-center justify-between px-2">
            <span className="font-mono text-2xs font-semibold tracking-[0.12em] lb-text-dim uppercase">
              {tr('chats')}
            </span>
            <button
              type="button"
              onClick={() => {
                onNewThread();
                onCloseMobile();
              }}
              aria-label={tr('newSideChat')}
              className="rounded-lg p-1 lb-text-accent hover:bg-[var(--lb-surface-hi)]"
            >
              <Plus className="h-3.5 w-3.5" />
            </button>
          </div>

          {threads.length > 6 && (
            <div className="relative mb-2">
              <Search
                aria-hidden="true"
                className="pointer-events-none absolute top-1/2 left-3 h-3.5 w-3.5 -translate-y-1/2 lb-text-dim"
              />
              <input
                type="search"
                value={threadSearch}
                onChange={(e) => setThreadSearch(e.target.value)}
                placeholder={tr('searchChat')}
                aria-label={tr('searchChatLabel')}
                className="neu-well min-h-[38px] w-full rounded-xl py-1.5 pr-3 pl-9 text-base sm:text-xs focus:outline-none"
              />
            </div>
          )}

          {sideThreads.length === 0 ? (
            <p className="px-2 py-2 text-xs leading-relaxed lb-text-dim">
              {tr('sideChatsEmpty')}
            </p>
          ) : (
            <div className="space-y-1">
              {sideThreads.map((t) => {
                const isWa = t.channel === 'whatsapp';
                const selected = view === 'chat' && activeThreadId === t.thread_id;
                return (
                  <button
                    key={t.thread_id}
                    type="button"
                    onClick={() => {
                      onSelectThread(t.thread_id);
                      onCloseMobile();
                    }}
                    className={`flex min-h-[40px] pointer-coarse:min-h-[44px] w-full items-center justify-between gap-2 rounded-xl px-3 py-1.5 text-left transition ${
                      selected ? 'neu-active' : 'lb-text-muted hover:bg-[var(--lb-surface-hi)]'
                    }`}
                  >
                    <span className="inline-flex min-w-0 items-center gap-2">
                      {isWa ? (
                        <Smartphone className="h-3.5 w-3.5 shrink-0 text-emerald-400" />
                      ) : (
                        <MessageSquare
                          className={`h-3.5 w-3.5 shrink-0 ${selected ? 'lb-text-accent' : 'lb-text-dim'}`}
                        />
                      )}
                      <span className="truncate text-xs font-medium">
                        {t.title || (isWa ? 'WhatsApp' : 'Side chat')}
                      </span>
                    </span>
                    <span className="shrink-0 font-mono text-2xs lb-text-dim tabular-nums">
                      {fmtRelative(t.updated_at)}
                    </span>
                  </button>
                );
              })}
            </div>
          )}
        </div>

        <details
          className="lb-disclosure border-[var(--lb-border)]"
          open={approvalsCount > 0 || healthIssuesCount > 0 || view === 'approvals' || view === 'health'}
        >
          <summary className="px-2.5 py-2 text-xs font-medium">
            <span className="inline-flex items-center gap-1.5">
              <ChevronRight className="lb-disclosure-chev h-3.5 w-3.5 lb-text-dim" />
              <span className="font-mono text-2xs font-semibold tracking-[0.12em] uppercase">
                {tr('more')}
              </span>
            </span>
            {(approvalsCount > 0 || healthIssuesCount > 0) && (
              <span className="lb-tag lb-tag-bare text-xs font-semibold lb-badge-warn font-mono tabular-nums">
                {approvalsCount + healthIssuesCount}
              </span>
            )}
          </summary>
          <div className="space-y-1 border-t border-[var(--lb-border)] p-1.5">
            <button
              type="button"
              onClick={() => {
                onSelectView('approvals');
                onCloseMobile();
              }}
              className={`flex min-h-[38px] pointer-coarse:min-h-[44px] w-full items-center justify-between rounded-xl px-2.5 py-1.5 text-xs font-medium transition ${
                view === 'approvals' ? 'neu-active lb-text-accent' : 'lb-text-muted hover:bg-[var(--lb-surface-hi)]'
              }`}
            >
              <span className="inline-flex items-center gap-2">
                <ShieldAlert className="h-3.5 w-3.5" />
                <span>{tr('approvals')}</span>
              </span>
              {approvalsCount > 0 && (
                <span className="lb-tag lb-tag-bare text-xs font-semibold lb-badge-warn font-mono tabular-nums">
                  {approvalsCount}
                </span>
              )}
            </button>

            <button
              type="button"
              onClick={() => {
                onSelectView('health');
                onCloseMobile();
              }}
              className={`flex min-h-[38px] pointer-coarse:min-h-[44px] w-full items-center justify-between rounded-xl px-2.5 py-1.5 text-xs font-medium transition ${
                view === 'health' ? 'neu-active lb-text-accent' : 'lb-text-muted hover:bg-[var(--lb-surface-hi)]'
              }`}
            >
              <span className="inline-flex items-center gap-2">
                <HeartPulse className="h-3.5 w-3.5" />
                <span>{tr('healthRoutines')}</span>
              </span>
              <span
                className={`h-2 w-2 rounded-full ${
                  overallHealth === 'healthy'
                    ? 'bg-emerald-400'
                    : overallHealth === 'degraded'
                      ? 'bg-amber-400'
                      : 'bg-rose-400'
                }`}
              />
            </button>

            {onOpenLearnings && (
              <button
                type="button"
                onClick={() => {
                  onCloseMobile();
                  onOpenLearnings();
                }}
                className="flex min-h-[38px] pointer-coarse:min-h-[44px] w-full items-center gap-2 rounded-xl px-2.5 py-1.5 text-xs font-medium lb-text-muted transition hover:bg-[var(--lb-surface-hi)]"
              >
                <Brain className="h-3.5 w-3.5 lb-text-accent" />
                <span>{tr('learnings')}</span>
              </button>
            )}

            <button
              type="button"
              onClick={() => {
                onOpenProjects();
                onCloseMobile();
              }}
              className="flex min-h-[38px] pointer-coarse:min-h-[44px] w-full items-center gap-2 rounded-xl px-2.5 py-1.5 text-xs font-medium lb-text-muted transition hover:bg-[var(--lb-surface-hi)]"
            >
              <Sparkles className="h-3.5 w-3.5 lb-text-accent" />
              <span>{tr('projectsSessions')}</span>
            </button>
          </div>
        </details>
      </div>

      {/* Appearance + Mode Switch + Bottom Utilities */}
      <div className="space-y-2.5 border-t border-[var(--lb-border)] px-3 pt-3">
        <div className="neu-well grid grid-cols-3 gap-1 p-1" role="group" aria-label={tr('appearance')}>
          {(
            [
              ['auto', 'Auto', Monitor],
              ['light', tr('light'), Sun],
              ['dark', tr('dark'), Moon],
            ] as const
          ).map(([modeKey, label, Icon]) => {
            const active = colorMode === modeKey;
            return (
              <button
                key={modeKey}
                type="button"
                aria-pressed={active}
                onClick={() => onChangeColorMode(modeKey)}
                className={`inline-flex min-h-[34px] pointer-coarse:min-h-[44px] items-center justify-center gap-1 rounded-lg px-2 py-1 text-xs font-medium transition ${
                  active ? 'neu-active lb-text-accent' : 'lb-text-muted'
                }`}
              >
                <Icon aria-hidden="true" className="h-3.5 w-3.5" />
                <span>{label}</span>
              </button>
            );
          })}
        </div>

        <div className="flex items-center gap-1.5">
          <button
            type="button"
            onClick={() => {
              onToggleUiMode('advanced');
              onCloseMobile();
            }}
            className="neu-btn inline-flex min-h-[40px] pointer-coarse:min-h-[44px] flex-1 items-center justify-center gap-1.5 px-3 py-2 text-xs font-medium lb-text-muted"
          >
            <Code2 aria-hidden="true" className="h-3.5 w-3.5 lb-text-accent" />
            <span>{tr('devMode')}</span>
          </button>
          <button
            type="button"
            onClick={() => {
              onSelectView('remote');
              onCloseMobile();
            }}
            title={tr('phoneAccess')}
            aria-label={tr('phoneAccess')}
            className="neu-btn flex h-[40px] w-[40px] items-center justify-center lb-text-muted"
          >
            <Smartphone className="h-4 w-4 lb-text-accent" />
          </button>
          <button
            type="button"
            onClick={() => {
              onSelectView('studio');
              onCloseMobile();
            }}
            title={tr('studioThemes')}
            aria-label={tr('studio')}
            className="neu-btn flex h-[40px] w-[40px] items-center justify-center lb-text-muted"
          >
            <Palette className="h-4 w-4 lb-text-accent" />
          </button>
          <button
            type="button"
            onClick={() => {
              onNewThread();
              onCloseMobile();
            }}
            title={tr('newSideChat')}
            aria-label={tr('newSideChat')}
            className="neu-btn flex h-[40px] w-[40px] items-center justify-center lb-text-accent"
          >
            <SquarePen className="h-4 w-4" />
          </button>
          <button
            type="button"
            onClick={() => void copySimpleModeLink()}
            title={tr('copyMobileLink')}
            aria-label={tr('copyMobileLink')}
            className="neu-btn hidden h-[40px] w-[40px] items-center justify-center sm:flex lb-text-muted"
          >
            {copiedLink ? <Check className="h-4 w-4 text-emerald-400" /> : <Link2 className="h-4 w-4" />}
          </button>
          <button
            type="button"
            onClick={onLogout}
            title={tr('logoutTitle')}
            aria-label={tr('logoutLabel')}
            className="neu-btn flex h-[40px] w-[40px] items-center justify-center lb-text-muted hover:text-rose-400"
          >
            <LogOut className="h-4 w-4" />
          </button>
        </div>
      </div>
    </div>
  );

  const railContent = (
    <div
      className="lb-sidebar-surface lb-macos-titlebar-pad flex h-full w-full max-w-full flex-col overflow-x-hidden"
      style={{
        paddingTop: 'max(0.75rem, env(safe-area-inset-top))',
        paddingBottom: 'max(0.75rem, env(safe-area-inset-bottom))',
      }}
    >
      {/* Brand Header */}
      <div className="flex items-center justify-between gap-2 px-3.5 pb-3">
        <button
          type="button"
          onClick={() => {
            onSelectView('chat');
            onCloseMobile();
          }}
          className="flex min-w-0 items-center gap-2.5 text-left"
        >
          <div className="neu-well flex h-10 w-10 shrink-0 items-center justify-center rounded-xl">
            <RingEmblem className="h-7 w-7" state={ringState} />
          </div>
          <div className="min-w-0">
            <div className="flex items-center gap-1.5">
              <span
                translate="no"
                className="lb-gold-glow truncate text-[14.5px] font-bold tracking-tight"
              >
                theONEBOT
              </span>
              <span
                title={sseConnected ? tr('connectedSse') : tr('reconnecting')}
                className={`h-1.5 w-1.5 shrink-0 rounded-full ${
                  sseConnected
                    ? 'bg-emerald-400 shadow-[0_0_7px_#34d399]'
                    : 'bg-amber-400 shadow-[0_0_7px_#f59e0b]'
                }`}
              />
            </div>
            <p className="truncate text-xs lb-text-accent">
              {c('brandTaglineShort')}
            </p>
          </div>
        </button>

        <div className="flex items-center gap-1">
          <button
            type="button"
            onClick={() => {
              onCloseMobile();
              onOpenCommandPalette();
            }}
            title={tr('commandPalette')}
            aria-label={tr('commandPalette')}
            className="neu-btn flex h-9 pointer-coarse:h-11 w-9 pointer-coarse:w-11 items-center justify-center rounded-xl lb-text-muted md:hidden"
          >
            <Search className="h-4 w-4" />
          </button>
          <button
            type="button"
            onClick={onCollapseDesktop}
            title={tr('collapseSidebar')}
            className="neu-btn hidden h-8 pointer-coarse:h-11 w-8 pointer-coarse:w-11 items-center justify-center rounded-lg lb-text-muted md:flex"
          >
            <PanelLeftClose className="h-4 w-4" />
          </button>
          <button
            type="button"
            onClick={onCloseMobile}
            aria-label={tr('closeMenu')}
            className="neu-btn flex h-9 pointer-coarse:h-11 w-9 pointer-coarse:w-11 items-center justify-center rounded-xl lb-text-muted md:hidden"
          >
            <X className="h-4 w-4" />
          </button>
        </div>
      </div>

      {/* Primary New Swarm + New Chat */}
      <div className="flex items-center gap-1.5 px-3.5 pb-3">
        <button
          type="button"
          onClick={() => {
            if (onQuickNewSwarm) onQuickNewSwarm();
            else onSelectView('swarms');
            onCloseMobile();
          }}
          className="neu-btn-gold flex min-w-0 flex-1 items-center justify-center gap-1.5 px-2.5 py-2 text-xs font-semibold tracking-wide"
        >
          <GitFork className="h-3.5 w-3.5 shrink-0 stroke-[2.2]" />
          <span className="truncate">{tr('newSwarm')}</span>
        </button>
        <button
          type="button"
          onClick={() => {
            onNewThread();
            onCloseMobile();
          }}
          className="neu-btn flex min-w-0 flex-1 items-center justify-center gap-1.5 px-2.5 py-2 text-xs font-medium lb-text"
        >
          <Plus className="h-3.5 w-3.5 shrink-0 stroke-[2.2]" />
          <span className="truncate">{tr('newChat')}</span>
        </button>
      </div>

      {/* Scrollable T3-Style Workspace + Projects Tree + Conversations */}
      <div className="lb-scroll-y flex-1 space-y-4 px-3 pb-3">
        {/* WORKSPACE ENTRY POINTS (Swarms-first) */}
        <nav aria-label={tr('workspace')} className="space-y-0.5">
          <span className="mb-1 block px-1 font-mono text-2xs font-semibold uppercase tracking-[0.14em] text-[var(--lb-text-dim)]">
            {tr('workspace')}
          </span>
          <button
            type="button"
            onClick={() => {
              onSelectView('swarms');
              onCloseMobile();
            }}
            className={`flex min-h-[34px] pointer-coarse:min-h-[44px] w-full items-center justify-between gap-2 rounded-[var(--lb-radius-btn)] px-2.5 py-1.5 text-[12.5px] font-medium transition ${
              view === 'swarms'
                ? 'neu-active text-[color:var(--lb-gold-hi)]'
                : 'text-[var(--lb-text-muted)] hover:bg-[var(--lb-surface-hi)] hover:text-[var(--lb-text)]'
            }`}
          >
            <span className="inline-flex min-w-0 items-center gap-2">
              <GitFork
                className={`h-3.5 w-3.5 shrink-0 ${
                  view === 'swarms' ? 'lb-text-accent' : 'lb-text-dim'
                }`}
              />
              <span className="truncate">{tr('swarms')}</span>
            </span>
            {(swarmAttentionCount > 0 || swarmStats.activeTotal > 0) && (
              <span
                className={`inline-flex items-center gap-1 font-mono text-2xs font-semibold tabular-nums ${
                  swarmAttentionCount > 0 ? 'text-amber-400' : 'text-emerald-300'
                }`}
              >
                <span
                  aria-hidden="true"
                  className={`h-1.5 w-1.5 rounded-full ${
                    swarmAttentionCount > 0 ? 'bg-amber-400' : 'animate-pulse bg-emerald-400'
                  }`}
                />
                <span>{swarmAttentionCount > 0 ? swarmAttentionCount : swarmStats.activeTotal}</span>
              </span>
            )}
          </button>

          <button
            type="button"
            onClick={() => {
              onOpenProjects();
              onCloseMobile();
            }}
            className={`flex min-h-[34px] pointer-coarse:min-h-[44px] w-full items-center justify-between gap-2 rounded-[var(--lb-radius-btn)] px-2.5 py-1.5 text-[12.5px] font-medium transition ${
              view === 'projects' && activeProjectId === null
                ? 'neu-active text-[color:var(--lb-gold-hi)]'
                : 'text-[var(--lb-text-muted)] hover:bg-[var(--lb-surface-hi)] hover:text-[var(--lb-text)]'
            }`}
          >
            <span className="inline-flex min-w-0 items-center gap-2">
              <FolderGit2
                className={`h-3.5 w-3.5 shrink-0 ${
                  view === 'projects' ? 'lb-text-accent' : 'lb-text-dim'
                }`}
              />
              <span className="truncate">{tr('projectsCount', { n: realProjects.length })}</span>
            </span>
          </button>

          <button
            type="button"
            onClick={() => {
              if (mainThreadId) onSelectThread(mainThreadId);
              else onSelectView('chat');
              onCloseMobile();
            }}
            className={`flex min-h-[34px] pointer-coarse:min-h-[44px] w-full items-center justify-between gap-2 rounded-[var(--lb-radius-btn)] px-2.5 py-1.5 text-[12.5px] font-medium transition ${
              view === 'chat' && (!mainThreadId || activeThreadId === mainThreadId)
                ? 'neu-active text-[color:var(--lb-gold-hi)]'
                : 'text-[var(--lb-text-muted)] hover:bg-[var(--lb-surface-hi)] hover:text-[var(--lb-text)]'
            }`}
          >
            <span className="inline-flex min-w-0 items-center gap-2">
              <MessageSquare
                className={`h-3.5 w-3.5 shrink-0 ${
                  view === 'chat' ? 'lb-text-accent' : 'lb-text-dim'
                }`}
              />
              <span className="truncate">{tr('chat')}</span>
            </span>
          </button>
        </nav>

        {/* PROJECTS TREE SECTION (T3 Code Style) */}
        <section>
          <div className="mb-1.5 flex items-center justify-between px-1">
            <button
              type="button"
              onClick={() => setProjectsExpanded((v) => !v)}
              className="inline-flex items-center gap-1 font-mono text-2xs font-semibold uppercase tracking-[0.14em] text-[var(--lb-text-dim)] transition hover:text-[var(--lb-text)]"
            >
              {projectsExpanded ? (
                <ChevronDown className="h-3 w-3" />
              ) : (
                <ChevronRight className="h-3 w-3" />
              )}
              <span>{tr('projectsCount', { n: filteredProjects.length })}</span>
            </button>
            <button
              type="button"
              onClick={() => {
                onSelectProject(null);
                onCloseMobile();
              }}
              className={`rounded-md px-1.5 py-0.5 font-mono text-2xs transition ${
                view === 'projects' && activeProjectId === null
                  ? 'text-[color:var(--lb-gold-hi)]'
                  : 'text-[var(--lb-text-dim)] hover:text-[var(--lb-text-muted)]'
              }`}
            >
              {tr('viewAll')}
            </button>
          </div>

          {projectsExpanded && (
            <div className="space-y-1.5">
              {/* Engine filter */}
              <div className="lb-tabs lb-tabs-tight px-1">
                {(
                  [
                    ['all', tr('filterAll')],
                    ['claude-code', 'Claude'],
                    ['antigravity', 'Agy'],
                    ['codex-cli', 'Codex'],
                    ['grok-build', 'Grok'],
                  ] as const
                ).map(([key, label]) => (
                  <button
                    key={key}
                    type="button"
                    onClick={() => setProjectSourceFilter(key)}
                    aria-pressed={projectSourceFilter === key}
                    className="lb-tab"
                  >
                    {label}
                  </button>
                ))}
              </div>

              {claudeProfiles.length > 1 && (
                <div aria-label={tr('filterByAccount')} className="lb-tabs lb-tabs-tight px-1">
                  <button
                    type="button"
                    onClick={() => setProjectProfileFilter('all')}
                    aria-pressed={projectProfileFilter === 'all'}
                    className="lb-tab"
                  >
                    {tr('allUsers')}
                  </button>
                  {claudeProfiles.map((prof) => (
                    <button
                      key={prof.id}
                      type="button"
                      onClick={() => {
                        setProjectProfileFilter(prof.id);
                        setProjectSourceFilter('claude-code');
                      }}
                      aria-pressed={projectProfileFilter === prof.id}
                      className="lb-tab"
                    >
                      {prof.id.toUpperCase()}
                    </button>
                  ))}
                </div>
              )}

              {projects.length > 6 && (
                <div className="relative px-0.5">
                  <Search className="pointer-events-none absolute top-2.5 left-3 h-3.5 w-3.5 text-[var(--lb-text-dim)]" />
                  <input
                    value={projectSearch}
                    onChange={(e) => setProjectSearch(e.target.value)}
                    placeholder={tr('searchProject')}
                    className="neu-well w-full rounded-lg py-1.5 pr-2.5 pl-8 text-xs text-[var(--lb-text)] placeholder-[#676660] focus:border-[color:var(--lb-accent)]/40 focus:outline-none"
                  />
                </div>
              )}

              {visibleProjects.length === 0 && sortedArchivedProjects.length === 0 ? (
                <p className="px-2 py-2 font-mono text-2xs text-[var(--lb-text-dim)]">
                  {tr('noProjects')}
                </p>
              ) : (
                <div className="space-y-0.5">
                  {archiveSuggestions.length > 0 && onToggleProjectArchive && (
                    <div className="mb-1.5 space-y-1 rounded-xl border border-[color:var(--lb-accent)]/25 bg-[color:var(--lb-accent)]/6 p-2">
                      <span className="block font-mono text-2xs font-semibold uppercase tracking-[0.1em] lb-text-accent">
                        {tr('readyToArchive')}
                      </span>
                      {archiveSuggestions.map((sug) => (
                        <div
                          key={sug.project_id}
                          className="flex items-center justify-between gap-1.5 text-2xs"
                        >
                          <button
                            type="button"
                            onClick={() => {
                              onSelectProject(sug.project_id);
                              onCloseMobile();
                            }}
                            className="min-w-0 flex-1 truncate text-left font-medium lb-text hover:lb-text-accent"
                            title={sug.reason}
                          >
                            {sug.project_name}
                          </button>
                          <div className="flex shrink-0 items-center gap-1">
                            <button
                              type="button"
                              onClick={() => {
                                setArchiveAnnouncement(tr('archivedNotice', { name: sug.project_name }));
                                void onToggleProjectArchive(sug.project_id, true, sug.reason_code);
                              }}
                              className="rounded px-1.5 py-0.5 font-mono text-2xs font-semibold text-emerald-300 transition hover:bg-emerald-400/15"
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
                                className="rounded px-1.5 py-0.5 font-mono text-2xs lb-text-dim transition hover:bg-[var(--lb-surface-hi)] hover:lb-text"
                              >
                                {tr('keepActive')}
                              </button>
                            )}
                          </div>
                        </div>
                      ))}
                    </div>
                  )}

                  {visibleProjects.map((p) => {
                    const selected = view === 'projects' && activeProjectId === p.project_id;
                    const isTreeOpen = Boolean(expandedProjectIds[p.project_id]);
                    const counts = projectTaskCounts.get(p.project_id);
                    const pSessions = sessionsByProject.get(p.project_id) ?? [];
                    const claudeCnt = p.counts?.claude ?? 0;
                    const agyCnt = p.counts?.antigravity ?? 0;
                    const codexCnt = p.counts?.codex ?? 0;
                    const grokCnt = p.counts?.grok ?? 0;

                    return (
                      <div key={p.project_id} className="rounded-xl">
                        <div
                          className={`group flex items-center gap-1 rounded-xl px-1.5 py-1.5 transition ${
                            selected
                              ? 'neu-active text-[color:var(--lb-gold-hi)]'
                              : 'text-[var(--lb-text-muted)] hover:bg-[var(--lb-surface-hi)] hover:text-[var(--lb-text)]'
                          }`}
                        >
                          <button
                            type="button"
                            onClick={() => toggleProjectTree(p.project_id)}
                            aria-label={tr('expandChatsOf', { id: p.project_id })}
                            className="flex h-6 pointer-coarse:h-11 w-5 shrink-0 items-center justify-center rounded-md text-[var(--lb-text-dim)] hover:text-[color:var(--lb-accent)]"
                          >
                            {isTreeOpen ? (
                              <ChevronDown className="h-3.5 w-3.5" />
                            ) : (
                              <ChevronRight className="h-3.5 w-3.5" />
                            )}
                          </button>

                          <button
                            type="button"
                            onClick={() => {
                              onSelectProject(p.project_id);
                              setExpandedProjectIds((prev) => ({ ...prev, [p.project_id]: true }));
                              onCloseMobile();
                            }}
                            className="flex min-w-0 flex-1 items-center justify-between gap-1.5 text-left text-[12.5px]"
                          >
                            <span className="inline-flex min-w-0 items-center gap-1.5">
                              <FolderGit2
                                className={`h-3.5 w-3.5 shrink-0 ${
                                  selected
                                    ? 'text-[color:var(--lb-accent)]'
                                    : 'text-[var(--lb-text-dim)] group-hover:text-[color:var(--lb-accent)]/80'
                                }`}
                              />
                              <span className="truncate font-medium">
                                {p.name || p.project_id}
                              </span>
                            </span>

                            <span
                              className="flex shrink-0 items-center gap-1.5"
                              title={[
                                claudeCnt > 0 ? `${claudeCnt} Claude Code` : '',
                                agyCnt > 0 ? `${agyCnt} Antigravity` : '',
                                codexCnt > 0 ? `${codexCnt} Codex` : '',
                                grokCnt > 0 ? `${grokCnt} Grok Build` : '',
                              ]
                                .filter(Boolean)
                                .join(' · ')}
                            >
                              {(() => {
                                const pSwarm = swarmStats.byProject.get(p.project_id);
                                if (pSwarm && pSwarm.attention > 0) {
                                  return (
                                    <span className="inline-flex items-center gap-1 font-mono text-2xs font-bold text-amber-400 tabular-nums">
                                      <span
                                        role="img"
                                        aria-label={tr('waitingForYou')}
                                        className="h-1.5 w-1.5 animate-pulse rounded-full bg-amber-400"
                                      />
                                      <span>{pSwarm.attention}</span>
                                    </span>
                                  );
                                }
                                if ((pSwarm && pSwarm.active > 0) || (counts && counts.active > 0)) {
                                  return (
                                    <span
                                      role="img"
                                      aria-label={tr('agentWorking')}
                                      className="h-1.5 w-1.5 animate-pulse rounded-full bg-[color:var(--lb-accent)]"
                                    />
                                  );
                                }
                                return null;
                              })()}
                            </span>
                          </button>

                          {onToggleProjectArchive && (
                            <button
                              type="button"
                              onClick={() => {
                                setArchiveAnnouncement(
                                  tr('archivedNotice', { name: p.name || p.project_id }),
                                );
                                void onToggleProjectArchive(p.project_id, true, 'manual');
                              }}
                              title={tr('archiveProject')}
                              aria-label={`${tr('archiveProject')}: ${p.name || p.project_id}`}
                              className="flex h-6 w-6 shrink-0 items-center justify-center rounded-md text-[var(--lb-text-dim)] opacity-0 transition group-hover:opacity-100 focus:opacity-100 hover:bg-[var(--lb-surface-hi)] hover:text-[color:var(--lb-accent)] pointer-coarse:opacity-100"
                            >
                              <Archive className="h-3 w-3" />
                            </button>
                          )}
                        </div>

                        {/* Nested T3 Conversations under Project */}
                        {isTreeOpen && (
                          <div className="mt-0.5 ml-3.5 space-y-0.5 border-l border-[var(--lb-border)] pl-2 pb-1">
                            <div className="flex flex-wrap items-center gap-1">
                              <button
                                type="button"
                                onClick={() => {
                                  const defaultEngine: ExternalSource =
                                    projectSourceFilter === 'all'
                                      ? 'claude-code'
                                      : projectSourceFilter;
                                  onStartNewExternalSession(p.project_id, defaultEngine);
                                  onCloseMobile();
                                }}
                                className="flex items-center gap-1 rounded-[var(--lb-radius-btn)] px-2 py-1 font-mono text-2xs text-[color:var(--lb-accent)]/90 transition hover:bg-[color:var(--lb-accent)]/10 hover:text-[color:var(--lb-gold-hi)]"
                              >
                                <Plus className="h-3 w-3" />
                                <span>{tr('newChatHere')}</span>
                              </button>
                              {p.is_git_repo !== false && (
                                <button
                                  type="button"
                                  onClick={() => {
                                    if (onQuickNewSwarm) onQuickNewSwarm(p.project_id);
                                    else onSelectProject(p.project_id);
                                    onCloseMobile();
                                  }}
                                  className="flex items-center gap-1 rounded-[var(--lb-radius-btn)] px-2 py-1 font-mono text-2xs text-emerald-300/90 transition hover:bg-emerald-400/10 hover:text-emerald-200"
                                >
                                  <GitFork className="h-3 w-3" />
                                  <span>{tr('newSwarmHere')}</span>
                                </button>
                              )}
                            </div>

                            {pSessions.length === 0 ? (
                              activeProjectId === p.project_id ? null : (
                                <p className="px-2 py-1 font-mono text-2xs text-[var(--lb-text-dim)]">
                                  {tr('openProjectToLoad')}
                                </p>
                              )
                            ) : (
                              <>
                                {pSessions.slice(0, 6).map((s) => {
                                  const isSessSelected =
                                    view === 'projects' &&
                                    activeProjectId === p.project_id &&
                                    activeExternalSession?.source === s.source &&
                                    activeExternalSession?.sessionId === s.session_id;
                                  return (
                                    <button
                                      key={`${s.source}:${s.session_id}`}
                                      type="button"
                                      onClick={() => {
                                        onSelectExternalSession(
                                          p.project_id,
                                          s.source,
                                          s.session_id,
                                        );
                                        onCloseMobile();
                                      }}
                                      className={`flex w-full items-center justify-between gap-1.5 rounded-lg px-2 py-1 text-left transition ${
                                        isSessSelected
                                          ? 'bg-[color:var(--lb-accent)]/15 text-[var(--lb-text)]'
                                          : 'text-[var(--lb-text-muted)] hover:bg-[var(--lb-surface-hi)] hover:text-[var(--lb-text)]'
                                      }`}
                                    >
                                      <span className="inline-flex min-w-0 items-center gap-1.5">
                                        <span
                                          aria-hidden="true"
                                          className={`h-1.5 w-1.5 shrink-0 rounded-full ${
                                            busy.sessions.has(`${s.source}:${s.session_id}`)
                                              ? 'animate-pulse bg-[color:var(--lb-accent)] ring-2 ring-[color:var(--lb-accent)]/35'
                                              : sourceDot(s.source)
                                          }`}
                                        />
                                        <span className="truncate text-[11.5px]">
                                          {s.title || `${sourceShortLabel(s.source)} · ${s.session_id.slice(0, 8)}`}
                                        </span>
                                      </span>
                                      <span className="inline-flex shrink-0 items-center gap-1 font-mono text-2xs text-[var(--lb-text-dim)] tabular-nums">
                                        {claudeProfiles.length > 1 &&
                                          s.source === 'claude-code' &&
                                          s.profile && (
                                            <span className="rounded-[4px] border border-[var(--lb-border-strong)] px-1 text-[9px] uppercase lb-text-muted">
                                              {s.profile.toUpperCase()}
                                            </span>
                                          )}
                                        {busy.sessions.has(`${s.source}:${s.session_id}`) ? (
                                          <span className="lb-text-accent">{tr('agentWorking')}</span>
                                        ) : (
                                          fmtRelative(s.updated_at)
                                        )}
                                      </span>
                                    </button>
                                  );
                                })}
                                {pSessions.length > 6 && (
                                  <button
                                    type="button"
                                    onClick={() => {
                                      onSelectProject(p.project_id);
                                      onCloseMobile();
                                    }}
                                    className="px-2 py-0.5 font-mono text-2xs text-[var(--lb-text-dim)] hover:text-[color:var(--lb-accent)]"
                                  >
                                    {tr('moreInProject', { n: pSessions.length - 6 })}
                                  </button>
                                )}
                              </>
                            )}
                          </div>
                        )}
                      </div>
                    );
                  })}

                  {!showAllProjects &&
                    projectSearch.trim().length === 0 &&
                    sortedActiveProjects.length > visibleProjects.length && (
                      <button
                        type="button"
                        onClick={() => setShowAllProjects(true)}
                        className="w-full rounded-lg py-1.5 text-center font-mono text-2xs text-[var(--lb-text-dim)] transition hover:bg-[var(--lb-surface-hi)] hover:text-[color:var(--lb-gold-hi)]"
                      >
                        {tr('showMoreProjects', { n: sortedActiveProjects.length - visibleProjects.length })}
                      </button>
                    )}

                  {sortedArchivedProjects.length > 0 && (
                    <details className="lb-disclosure mt-1.5 border-[var(--lb-border)]">
                      <summary className="px-2 py-1.5 text-2xs font-medium">
                        <span className="inline-flex items-center gap-1.5">
                          <ChevronRight className="lb-disclosure-chev h-3 w-3 lb-text-dim" />
                          <Archive className="h-3 w-3 lb-text-dim" />
                          <span>{tr('archivedSection', { n: sortedArchivedProjects.length })}</span>
                        </span>
                      </summary>
                      <div className="space-y-0.5 border-t border-[var(--lb-border)] p-1">
                        {sortedArchivedProjects.map((p) => {
                          const selected = view === 'projects' && activeProjectId === p.project_id;
                          return (
                            <div
                              key={p.project_id}
                              className={`flex items-center justify-between gap-1 rounded-lg px-2 py-1 text-2xs transition ${
                                selected
                                  ? 'neu-active text-[color:var(--lb-gold-hi)]'
                                  : 'text-[var(--lb-text-muted)] hover:bg-[var(--lb-surface-hi)]'
                              }`}
                            >
                              <button
                                type="button"
                                onClick={() => {
                                  onSelectProject(p.project_id);
                                  onCloseMobile();
                                }}
                                className="min-w-0 flex-1 truncate text-left"
                              >
                                {p.name || p.project_id}
                              </button>
                              {onToggleProjectArchive && (
                                <button
                                  type="button"
                                  onClick={() => {
                                    setArchiveAnnouncement(
                                      tr('restoredNotice', { name: p.name || p.project_id }),
                                    );
                                    void onToggleProjectArchive(p.project_id, false);
                                  }}
                                  title={tr('restoreProject')}
                                  aria-label={`${tr('restoreProject')}: ${p.name || p.project_id}`}
                                  className="flex h-6 w-6 shrink-0 items-center justify-center rounded-md text-[var(--lb-text-dim)] hover:text-emerald-300"
                                >
                                  <ArchiveRestore className="h-3 w-3" />
                                </button>
                              )}
                            </div>
                          );
                        })}
                      </div>
                    </details>
                  )}
                </div>
              )}
            </div>
          )}
        </section>

        <p role="status" className="sr-only">
          {archiveAnnouncement}
        </p>

        {/* THEONEBOT CONVERSATIONS SECTION */}
        <section>
          <div className="mb-1.5 flex items-center justify-between px-1">
            <button
              type="button"
              onClick={() => setThreadsExpanded((v) => !v)}
              className="inline-flex items-center gap-1 font-mono text-2xs font-semibold uppercase tracking-[0.14em] text-[var(--lb-text-dim)] transition hover:text-[var(--lb-text)]"
            >
              {threadsExpanded ? (
                <ChevronDown className="h-3 w-3" />
              ) : (
                <ChevronRight className="h-3 w-3" />
              )}
              <span>{tr('theonebotChats', { n: threads.length })}</span>
            </button>
          </div>

          {threadsExpanded && (
            <div className="space-y-1.5">
              {threads.length > 5 && (
                <div className="relative px-0.5 pb-1">
                  <Search className="pointer-events-none absolute top-2.5 left-3 h-3.5 w-3.5 text-[var(--lb-text-dim)]" />
                  <input
                    value={threadSearch}
                    onChange={(e) => setThreadSearch(e.target.value)}
                    placeholder={tr('filterChats')}
                    className="neu-well w-full rounded-lg py-1.5 pr-2.5 pl-8 text-xs text-[var(--lb-text)] placeholder-[#676660] focus:border-[color:var(--lb-accent)]/40 focus:outline-none"
                  />
                </div>
              )}

              {filteredThreads.length === 0 ? (
                <p className="px-2 py-3 text-center text-xs text-[var(--lb-text-dim)]">
                  {threads.length === 0
                    ? tr('noChatsYet')
                    : tr('noChatsMatch')}
                </p>
              ) : (
                filteredThreads.map((t) => {
                  const isWa = t.channel === 'whatsapp';
                  const selected = view === 'chat' && activeThreadId === t.thread_id;
                  const mark = busy.threads.get(t.thread_id);
                  return (
                    <button
                      key={t.thread_id}
                      type="button"
                      onClick={() => {
                        onSelectThread(t.thread_id);
                        onCloseMobile();
                      }}
                      className={`group relative block w-full rounded-xl px-2.5 py-2 text-left transition ${
                        selected
                          ? 'neu-active text-[var(--lb-text)]'
                          : 'text-[var(--lb-text-muted)] hover:bg-[var(--lb-surface-hi)] hover:text-[var(--lb-text)]'
                      }`}
                    >
                      {selected && (
                        <span
                          aria-hidden="true"
                          className="absolute top-2.5 bottom-2.5 left-0 w-[2.5px] rounded-r-full bg-[color:var(--lb-accent)] shadow-[0_0_8px_#eab34d]"
                        />
                      )}
                      <div className="flex items-center justify-between gap-2">
                        <span className="inline-flex min-w-0 items-center gap-1.5">
                          {mark ? (
                            <RingEmblem className="-my-1 -ml-0.5 h-[18px] w-[18px]" state={mark} />
                          ) : isWa ? (
                            <Smartphone className="h-3.5 w-3.5 shrink-0 text-emerald-400" />
                          ) : (
                            <MessageSquare
                              className={`h-3.5 w-3.5 shrink-0 ${
                                selected ? 'text-[color:var(--lb-accent)]' : 'text-[var(--lb-text-dim)]'
                              }`}
                            />
                          )}
                          <span className="truncate text-[13px] font-medium">
                            {t.thread_kind === 'main' || t.title === 'Main chat'
                              ? c('navMain')
                              : t.title || (isWa ? tr('whatsappContinuity') : t.thread_id)}
                          </span>
                        </span>
                        <span className="shrink-0 font-mono text-2xs text-[var(--lb-text-dim)] tabular-nums">
                          {mark ? (
                            <span className="lb-text-accent">
                              {tr(mark === 'approval' ? 'waitingForYou' : 'agentWorking')}
                            </span>
                          ) : (
                            fmtRelative(t.updated_at)
                          )}
                        </span>
                      </div>
                      {(isWa || t.pinned_slot) && (
                        <div className="mt-1 flex items-center gap-1.5 pl-5 font-mono text-2xs">
                          {isWa && (
                            <span className="text-emerald-300">
                              WhatsApp
                            </span>
                          )}
                          {t.pinned_slot && (
                            <span className="truncate text-[color:var(--lb-accent)]/80">
                              {t.pinned_slot}
                            </span>
                          )}
                        </div>
                      )}
                    </button>
                  );
                })
              )}
            </div>
          )}
        </section>
      </div>

      {/* Operations dock: one quiet row of icons; only problems get a dot */}
      <div className="border-t border-[var(--lb-border)] px-2 pb-1 pt-2">
        <div className="flex items-center justify-between">
          {tools.map((tool) => {
            const Icon = tool.icon;
            const active = view === tool.id;
            const hint =
              tool.badge !== undefined && tool.badge !== 'OK' ? `${tool.label} · ${tool.badge}` : tool.label;
            return (
              <button
                key={tool.id}
                type="button"
                title={hint}
                aria-label={hint}
                onClick={() => {
                  onSelectView(tool.id);
                  onCloseMobile();
                }}
                className={`relative flex h-9 pointer-coarse:h-11 w-9 pointer-coarse:w-11 items-center justify-center rounded-lg transition ${
                  active ? 'bg-[var(--lb-surface-hi)] lb-text' : 'lb-text-dim hover:bg-[var(--lb-surface-hi)]'
                }`}
              >
                <Icon className="h-4 w-4" />
                {tool.alert && (
                  <span aria-hidden="true" className="absolute right-1.5 top-1.5 h-1.5 w-1.5 rounded-full bg-amber-400" />
                )}
              </button>
            );
          })}
          <button
            type="button"
            title={tr('phoneAccess')}
            aria-label={tr('phoneAccess')}
            onClick={() => {
              onSelectView('remote');
              onCloseMobile();
            }}
            className={`flex h-9 pointer-coarse:h-11 w-9 pointer-coarse:w-11 items-center justify-center rounded-lg transition ${
              view === 'remote' || view === 'setup'
                ? 'bg-[var(--lb-surface-hi)] lb-text'
                : 'lb-text-dim hover:bg-[var(--lb-surface-hi)]'
            }`}
          >
            <Smartphone className="h-4 w-4" />
          </button>
          <button
            type="button"
            title={tr('studioThemesDock')}
            aria-label={tr('studioThemesDock')}
            onClick={() => {
              onSelectView('studio');
              onCloseMobile();
            }}
            className={`flex h-9 pointer-coarse:h-11 w-9 pointer-coarse:w-11 items-center justify-center rounded-lg transition ${
              view === 'studio' ? 'bg-[var(--lb-surface-hi)] lb-text' : 'lb-text-dim hover:bg-[var(--lb-surface-hi)]'
            }`}
          >
            <Palette className="h-4 w-4" />
          </button>
          <button
            type="button"
            title={tr('memory')}
            aria-label={tr('memory')}
            onClick={() => {
              onOpenMemory();
              onCloseMobile();
            }}
            className="flex h-9 pointer-coarse:h-11 w-9 pointer-coarse:w-11 items-center justify-center rounded-lg lb-text-dim transition hover:bg-[var(--lb-surface-hi)]"
          >
            <Database className="h-4 w-4" />
          </button>
        </div>
        <div className="mt-1 flex items-center gap-1 text-[11.5px] lb-text-dim">
          <button
            type="button"
            onClick={() => {
              onToggleUiMode('simple');
              onCloseMobile();
            }}
            className="inline-flex min-h-8 pointer-coarse:min-h-11 items-center gap-1.5 rounded-lg px-2 transition hover:bg-[var(--lb-surface-hi)]"
          >
            <Sparkles aria-hidden="true" className="h-3.5 w-3.5" />
            {tr('simpleMode')}
          </button>
          <span className="flex-1" />
          <button
            type="button"
            onClick={onRefresh}
            title={tr('sync')}
            aria-label={tr('sync')}
            className="flex h-8 pointer-coarse:h-11 w-8 pointer-coarse:w-11 items-center justify-center rounded-lg transition hover:bg-[var(--lb-surface-hi)]"
          >
            <RefreshCw className="h-3.5 w-3.5" />
          </button>
          <button
            type="button"
            onClick={() => chooseLang(nextLang)}
            title={langTitle}
            aria-label={langTitle}
            className="flex h-8 pointer-coarse:h-11 w-8 pointer-coarse:w-11 items-center justify-center rounded-lg font-mono text-2xs font-semibold transition hover:bg-[var(--lb-surface-hi)]"
          >
            {LANGS.find((l) => l.id === lang)?.short}
          </button>
          <button
            type="button"
            onClick={onLogout}
            title={tr('disconnect')}
            aria-label={tr('disconnect')}
            className="flex h-8 pointer-coarse:h-11 w-8 pointer-coarse:w-11 items-center justify-center rounded-lg transition hover:bg-[var(--lb-surface-hi)] hover:text-rose-400"
          >
            <LogOut className="h-3.5 w-3.5" />
          </button>
        </div>
      </div>
    </div>
  );

  const activeRail = isSimple ? simpleRailContent : railContent;

  return (
    <>
      {/* Desktop persistent left rail */}
      {!desktopCollapsed && (
        <aside className="hidden h-full w-76 shrink-0 border-r border-[var(--lb-border)] md:block">
          {activeRail}
        </aside>
      )}

      {/* Mobile slide-over drawer */}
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
            aria-label={tr('closeSideMenu')}
            onClick={onCloseMobile}
            className="fixed inset-0 bg-black/70 backdrop-blur-[2px]"
          />
          <aside
            ref={mobileDrawerRef}
            className="relative z-10 h-full w-[86vw] max-w-[330px] border-r bg-[var(--lb-surface)] border-[var(--lb-border)] shadow-2xl"
          >
            {activeRail}
          </aside>
        </div>
      )}
    </>
  );
}

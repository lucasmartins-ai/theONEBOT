import { Suspense, lazy, useCallback, useEffect, useRef, useState } from 'react';
import {
  Activity,
  ArrowUpLeft,
  CheckSquare,
  Database,
  FolderGit2,
  Gauge,
  GitFork,
  HeartPulse,
  KeyRound,
  LayoutGrid,
  Lightbulb,
  Menu,
  MessageSquare,
  Newspaper,
  PanelLeftOpen,
  PanelRightClose,
  PanelRightOpen,
  RefreshCw,
  Search,
  ShieldAlert,
} from 'lucide-react';
import {
  ApiError,
  api,
  bootstrapTokenFromUrl,
  getManualLogout,
  openLedgerStream,
  type LiveSyncFrame,
  type AssistantPartialFrame,
  saveToken,
  redeemPairCode,
  setManualLogoutFlag,
  isLocalHost,
  tailscaleLogin,
  takePairCodeFromUrl,
  type ApprovalItem,
  type ClaudeProfileInfo,
  type CompanionIdea,
  type CompanionLearning,
  type CronItem,
  type ExternalSession,
  type ExternalSource,
  type FeedItem,
  type FollowUpSuggestionItem,
  type GoalItem,
  type HarnessOverview,
  type HealthDetailsResponse,
  type LedgerEvent,
  type LibraryItem,
  type McpToolsResponse,
  type PoolUsageSummary,
  type ProjectInfo,
  type ProjectRadarResponse,
  type RoleRoute,
  type SlotStatus,
  type TaskItem,
  type ThreadSummary,
  type TokenTelemetryResponse,
  type TriggerItem,
} from './api/client';
import { ApprovalsTray } from './components/ApprovalsTray';
import { CommandPalette } from './components/CommandPalette';
import { ErrorBoundary } from './components/ErrorBoundary';
import { MascotHub, MascotHubProvider } from './components/MascotHub';
import { OperationsIsle } from './components/OperationsIsle';
import { approvalLine, friendlyToolLabel } from './utils/humanize';
import { liveTurns } from './live/liveTurns';
import { swarmStore, useAllSwarms, useGlobalSwarmAttention } from './live/swarmStore';
import { mascotStore } from './mascot/mascotStore';
import { LearningsSheet } from './components/LearningsSheet';
import { MemoryDrawer } from './components/MemoryDrawer';
import { LEVEL_LABEL, ModelLimitsPanel, worstLevel } from './components/ModelLimitsPanel';
import { RingEmblem, type RingState } from './components/RingEmblem';
import { Sidebar, type WorkspaceView } from './components/Sidebar';
import { isMacNative, postNativeNotification, postStatusUpdate } from './native/bridge';
import { translate, useT } from './i18n';
import { pulseProblemOf, type PulseProblem } from './i18n/messages/pulse';
import { appMsg } from './i18n/messages/app';
import { common } from './i18n/messages/common';
import { ThemeProvider, useTheme } from './theme/ThemeProvider';
import {
  bootstrapUiMode,
  saveUiMode,
  type UiMode,
} from './utils/uiMode';
import { ThreadsView } from './views/ThreadsView';
import type { ProjectFocusTarget } from './views/projects/ProjectShell';
import type { InspectorTab } from './views/projects/WorkerInspector';

// Secondary & heavy views are code-split so initial mobile load stays fast and light.
const ApprovalsSimpleView = lazy(() =>
  import('./views/ApprovalsSimpleView').then((m) => ({ default: m.ApprovalsSimpleView })),
);
const FeedView = lazy(() =>
  import('./views/FeedView').then((m) => ({ default: m.FeedView })),
);
const BotsView = lazy(() =>
  import('./views/BotsView').then((m) => ({ default: m.BotsView })),
);
const GoalsView = lazy(() =>
  import('./views/GoalsView').then((m) => ({ default: m.GoalsView })),
);
const HealthHubView = lazy(() =>
  import('./views/HealthHubView').then((m) => ({ default: m.HealthHubView })),
);
const IdeasView = lazy(() =>
  import('./views/IdeasView').then((m) => ({ default: m.IdeasView })),
);
const LibraryView = lazy(() =>
  import('./views/LibraryView').then((m) => ({ default: m.LibraryView })),
);
const ProjectsView = lazy(() =>
  import('./views/ProjectsView').then((m) => ({ default: m.ProjectsView })),
);
const QuotasCronsView = lazy(() =>
  import('./views/QuotasCronsView').then((m) => ({ default: m.QuotasCronsView })),
);
const SwarmsHubView = lazy(() =>
  import('./views/SwarmsHubView').then((m) => ({ default: m.SwarmsHubView })),
);
const XRayView = lazy(() =>
  import('./views/XRayView').then((m) => ({ default: m.XRayView })),
);
const TerminalView = lazy(() =>
  import('./views/TerminalView').then((m) => ({ default: m.TerminalView })),
);
const DiffsView = lazy(() =>
  import('./views/DiffsView').then((m) => ({ default: m.DiffsView })),
);
const ThemeStudioView = lazy(() => import('./views/ThemeStudioView'));
const OnboardingView = lazy(() => import('./views/OnboardingView'));
const RemoteAccessView = lazy(() => import('./views/RemoteAccessView'));

// Message keys, not text: the label is resolved at render so it follows the language.
const VIEW_TITLE_KEY: Record<WorkspaceView, keyof typeof appMsg.en | null> = {
  chat: 'viewChat',
  swarms: 'viewSwarms',
  feed: null,
  ideas: null,
  goals: null,
  library: null,
  bots: null,
  health: 'viewHealth',
  approvals: 'viewApprovals',
  projects: 'viewProjects',
  activity: 'viewActivity',
  diffs: null,
  terminal: null,
  pool: 'viewPool',
  studio: 'viewStudio',
  setup: 'viewSetup',
  remote: 'viewRemote',
};

// Views that share their name with the menu.
const NAV_TITLE_KEY: Partial<Record<WorkspaceView, keyof typeof common.en>> = {
  feed: 'navFeed',
  ideas: 'navIdeas',
  goals: 'navGoals',
  library: 'navLibrary',
  bots: 'navBots',
};

// Views whose title is the same in both languages.
const VIEW_TITLE_PLAIN: Partial<Record<WorkspaceView, string>> = {
  diffs: 'Diffs',
  terminal: 'Terminal PTY',
};

const SWR_CACHE_KEY = 'theonebot_cache_v1';

interface SwrSnapshot {
  threads?: ThreadSummary[];
  projects?: ProjectInfo[];
  slots?: SlotStatus[];
  pools?: PoolUsageSummary[];
  feed?: FeedItem[];
  ideas?: CompanionIdea[];
  goals?: GoalItem[];
  library?: LibraryItem[];
  mainThreadId?: string;
}

function readSwrSnapshot(): SwrSnapshot {
  try {
    const raw = localStorage.getItem(SWR_CACHE_KEY);
    if (!raw) return {};
    return (JSON.parse(raw) as SwrSnapshot) ?? {};
  } catch {
    return {};
  }
}

function writeSwrSnapshot(snap: SwrSnapshot, prevSerialized: string): string {
  try {
    const serialized = JSON.stringify(snap);
    if (serialized === prevSerialized) return prevSerialized;
    localStorage.setItem(SWR_CACHE_KEY, serialized);
    return serialized;
  } catch {
    // Ignore storage quota errors.
    return prevSerialized;
  }
}

function isCronScriptPayload(payload: unknown): boolean {
  if (!payload || typeof payload !== 'object') return false;
  const p = payload as { cron_id?: unknown; kind?: unknown };
  return typeof p.cron_id === 'string' && p.kind === 'script';
}

const OPS_ISLE_STORAGE_KEY = 'theonebot_ops_isle_v1';

function loadInitialOpsIsleOpen(mode: UiMode): boolean {
  if (typeof window === 'undefined' || window.innerWidth < 1280) {
    return false;
  }
  try {
    const raw = localStorage.getItem(OPS_ISLE_STORAGE_KEY);
    if (raw === '1') return true;
    if (raw === '0') return false;
  } catch {
    // Ignore storage errors.
  }
  return mode === 'advanced';
}

type DomainKey =
  | 'threads'
  | 'slots'
  | 'tasks'
  | 'approvals'
  | 'crons'
  | 'health'
  | 'projects'
  | 'swarms'
  | 'autonomy'
  | 'telemetry'
  | 'companion'
  | 'feed'
  | 'ideas'
  | 'library'
  | 'learnings';

export function App() {
  const [manualLogout, setManualLogout] = useState<boolean>(() => getManualLogout());
  const [token, setToken] = useState<string>(() =>
    getManualLogout() ? '' : bootstrapTokenFromUrl(),
  );

  return (
    <ThemeProvider token={token}>
      <AppShell
        token={token}
        setToken={setToken}
        manualLogout={manualLogout}
        setManualLogout={setManualLogout}
      />
    </ThemeProvider>
  );
}

function AppShell({
  token,
  setToken,
  manualLogout,
  setManualLogout,
}: {
  token: string;
  setToken: (t: string) => void;
  manualLogout: boolean;
  setManualLogout: (v: boolean) => void;
}) {
  const t = useT(appMsg);
  const tc = useT(common);
  const initialSwr = useRef<SwrSnapshot>(readSwrSnapshot());

  const [tokenInput, setTokenInput] = useState('');
  const [authError, setAuthError] = useState<'invalidToken' | 'noTailscale' | 'pairExpired' | null>(null);
  const [autoLoginBlocked, setAutoLoginBlocked] = useState(false);
  const [authChecking, setAuthChecking] = useState<boolean>(() => !token && !manualLogout);
  const tailscaleRefreshAttemptedRef = useRef(false);
  // Single-use pairing code from the QR (`#pair=`), read once and stripped from the URL.
  // A freshly scanned code wins over a stored (maybe revoked) token and a manual logout.
  const pendingPairRef = useRef<string | null | undefined>(undefined);
  if (pendingPairRef.current === undefined) {
    pendingPairRef.current = takePairCodeFromUrl();
  }
  const pairLoginRef = useRef<Promise<{ token: string } | null> | null>(null);
  const authEpochRef = useRef(0);

  const [uiMode, setUiMode] = useState<UiMode>(() => bootstrapUiMode());
  const [view, setView] = useState<WorkspaceView>(() =>
    bootstrapUiMode() === 'simple' ? 'chat' : 'swarms',
  );
  const [opsIsleOpen, setOpsIsleOpen] = useState<boolean>(() =>
    loadInitialOpsIsleOpen(bootstrapUiMode()),
  );
  const { config: themeConfig, setDeviceColorMode } = useTheme();
  const [mobileMenuOpen, setMobileMenuOpen] = useState(false);
  const [desktopCollapsed, setDesktopCollapsed] = useState(false);
  const [memoryOpen, setMemoryOpen] = useState(false);
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [injectedSnippet, setInjectedSnippet] = useState<{ id: number; text: string } | null>(null);
  const [viewportBox, setViewportBox] = useState<{ height: number; top: number } | null>(null);
  const [hubSwarmId, setHubSwarmId] = useState<string | null>(null);
  const [hubNodeKey, setHubNodeKey] = useState<string | null>(null);
  const [hubInspectorTab, setHubInspectorTab] = useState<InspectorTab>('live');
  const [hubProjectId, setHubProjectId] = useState<string | null>(null);
  const [hubLaunchNonce, setHubLaunchNonce] = useState(0);
  const [hubPrefillGoal, setHubPrefillGoal] = useState<string | null>(null);
  const [projectFocusTarget, setProjectFocusTarget] = useState<ProjectFocusTarget | null>(null);
  const [projectRadar, setProjectRadar] = useState<ProjectRadarResponse | null>(null);

  const allSwarms = useAllSwarms();
  const globalSwarmAttention = useGlobalSwarmAttention();

  const setOpsIsle = useCallback((next: boolean) => {
    setOpsIsleOpen(next);
    if (typeof window !== 'undefined' && window.innerWidth >= 1280) {
      try {
        localStorage.setItem(OPS_ISLE_STORAGE_KEY, next ? '1' : '0');
      } catch {
        // Ignore storage errors.
      }
    }
  }, []);

  const toggleOpsIsle = useCallback(() => {
    setOpsIsleOpen((prev) => {
      const next = !prev;
      if (typeof window !== 'undefined' && window.innerWidth >= 1280) {
        try {
          localStorage.setItem(OPS_ISLE_STORAGE_KEY, next ? '1' : '0');
        } catch {
          // Ignore storage errors.
        }
      }
      return next;
    });
  }, []);

  const closeOpsIfNarrow = useCallback(() => {
    if (typeof window !== 'undefined' && window.innerWidth < 1280) {
      setOpsIsle(false);
    }
  }, [setOpsIsle]);

  const [sseConnected, setSseConnected] = useState(false);
  const [healthDetails, setHealthDetails] = useState<HealthDetailsResponse | null>(null);
  const [threads, setThreads] = useState<ThreadSummary[]>(() => initialSwr.current.threads ?? []);
  const [activeThreadId, setActiveThreadId] = useState<string | null>(null);
  const [activeProjectId, setActiveProjectId] = useState<string | null>(null);
  const [activeExternalSession, setActiveExternalSession] = useState<{
    source: string;
    sessionId: string;
  } | null>(null);
  const [draftExternalSource, setDraftExternalSource] = useState<ExternalSource>('claude-code');
  const [projectListResetTick, setProjectListResetTick] = useState(0);
  const [pendingPtySessionId, setPendingPtySessionId] = useState<string | null>(null);

  const [slots, setSlots] = useState<SlotStatus[]>(() => initialSwr.current.slots ?? []);
  const [pools, setPools] = useState<PoolUsageSummary[]>(() => initialSwr.current.pools ?? []);
  const [limitsOpen, setLimitsOpen] = useState(false);
  const closeLimits = useCallback(() => setLimitsOpen(false), []);
  const [approvalsOpen, setApprovalsOpen] = useState(false);
  const closeApprovals = useCallback(() => setApprovalsOpen(false), []);
  // Last conversation the user was in (a theONEBOT thread or an external agent
  // session), so any other screen can be "minimized" back to it in one tap.
  const [lastConversation, setLastConversation] = useState<
    | { kind: 'thread'; threadId: string | null }
    | { kind: 'session'; projectId: string; source: string; sessionId: string; title: string | null }
    | null
  >(null);
  const [roles, setRoles] = useState<RoleRoute[]>([]);
  const [tasks, setTasks] = useState<TaskItem[]>([]);
  const [projects, setProjects] = useState<ProjectInfo[]>(() => initialSwr.current.projects ?? []);
  const [approvals, setApprovals] = useState<ApprovalItem[]>([]);
  const [crons, setCrons] = useState<CronItem[]>([]);
  const [goals, setGoals] = useState<GoalItem[]>([]);
  const [triggers, setTriggers] = useState<TriggerItem[]>([]);
  const [harness, setHarness] = useState<HarnessOverview | null>(null);
  const [telemetry, setTelemetry] = useState<TokenTelemetryResponse | null>(null);
  const [mcp, setMcp] = useState<McpToolsResponse | null>(null);
  const [extSessions, setExtSessions] = useState<ExternalSession[]>([]);
  const [claudeProfiles, setClaudeProfiles] = useState<ClaudeProfileInfo[]>([]);
  const [liveEventVersion, setLiveEventVersion] = useState(0);

  const [mainThreadId, setMainThreadId] = useState<string | null>(
    () => initialSwr.current.mainThreadId ?? null,
  );
  const [feedItems, setFeedItems] = useState<FeedItem[]>(() => initialSwr.current.feed ?? []);
  const [unreadFeedCount, setUnreadFeedCount] = useState(0);
  const [ideas, setIdeas] = useState<CompanionIdea[]>(() => initialSwr.current.ideas ?? []);
  const [libraryItems, setLibraryItems] = useState<LibraryItem[]>(
    () => initialSwr.current.library ?? [],
  );
  const [learnings, setLearnings] = useState<CompanionLearning[]>([]);
  const [lastPulseAt, setLastPulseAt] = useState<number | null>(null);
  const [signalsConfigured, setSignalsConfigured] = useState(false);
  const [pulseProblem, setPulseProblem] = useState<PulseProblem | null>(null);
  const [pulsing, setPulsing] = useState(false);
  const [learningsOpen, setLearningsOpen] = useState(false);
  const [selectedLibraryId, setSelectedLibraryId] = useState<string | null>(null);

  const initializedThreadRef = useRef(false);
  const navSeqRef = useRef(0);
  const viewRef = useRef<WorkspaceView>(view);
  viewRef.current = view;
  const lastProjectsRefreshRef = useRef(0);
  const notifiedApprovalIdsRef = useRef<Set<string>>(new Set());
  const pendingDomainsRef = useRef<Set<DomainKey>>(new Set());
  const flushTimerRef = useRef<number | null>(null);
  const swrTimerRef = useRef<number | null>(null);
  const pendingSwrSnapRef = useRef<SwrSnapshot | null>(null);
  const lastSwrJsonRef = useRef<string>('');
  const lastHealthPollAtRef = useRef<number>(0);

  useEffect(() => {
    if (view === 'chat') {
      setLastConversation({ kind: 'thread', threadId: activeThreadId });
    } else if (view === 'projects' && activeProjectId && activeExternalSession) {
      const { source, sessionId } = activeExternalSession;
      const found = extSessions.find((x) => x.session_id === sessionId)?.title ?? null;
      setLastConversation((prev) => ({
        kind: 'session',
        projectId: activeProjectId,
        source,
        sessionId,
        // Keep the title seen while inside: the session list may later hold another project.
        title:
          found ??
          (prev?.kind === 'session' && prev.sessionId === sessionId ? prev.title : null),
      }));
    }
  }, [view, activeThreadId, activeProjectId, activeExternalSession, extSessions]);

  // Global Command Palette shortcut (⌘K / Ctrl+K)
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'k') {
        e.preventDefault();
        setPaletteOpen((prev) => !prev);
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, []);

  // Track visualViewport height & offsetTop so mobile software keyboards never cover the composer or shift the shell.
  useEffect(() => {
    const vv = window.visualViewport;
    if (!vv) return;
    const syncViewport = () => {
      if (vv.height < window.innerHeight - 20) {
        setViewportBox({ height: Math.round(vv.height), top: Math.max(0, Math.round(vv.offsetTop)) });
      } else {
        setViewportBox(null);
      }
    };
    syncViewport();
    vv.addEventListener('resize', syncViewport);
    vv.addEventListener('scroll', syncViewport);
    return () => {
      vv.removeEventListener('resize', syncViewport);
      vv.removeEventListener('scroll', syncViewport);
    };
  }, []);

  // Push live Menu Bar status to native macOS shell.
  useEffect(() => {
    const healthy = slots.filter((s) => s.circuit_state === 'CLOSED').length;
    postStatusUpdate({
      approvalsCount: approvals.length,
      healthySlots: healthy,
      totalSlots: slots.length,
      sseConnected,
    });
  }, [approvals.length, slots, sseConnected]);

  // Notify macOS shell once per newly arrived Tier 2 approval.
  useEffect(() => {
    for (const apr of approvals) {
      if (!notifiedApprovalIdsRef.current.has(apr.approval_id)) {
        notifiedApprovalIdsRef.current.add(apr.approval_id);
        postNativeNotification({
          id: apr.approval_id,
          title: translate(appMsg, 'tier2Approval', { tool: friendlyToolLabel(apr.tool_name) }),
          body: approvalLine(apr.action_summary),
        });
      }
    }
  }, [approvals]);

  const handleAuth401 = useCallback(async (epoch: number) => {
    if (authEpochRef.current !== epoch) return;
    if (!tailscaleRefreshAttemptedRef.current && !isMacNative()) {
      tailscaleRefreshAttemptedRef.current = true;
      const tsAuth = await tailscaleLogin();
      if (authEpochRef.current !== epoch) return;
      if (tsAuth && tsAuth.token !== token) {
        authEpochRef.current += 1;
        saveToken(tsAuth.token);
        setToken(tsAuth.token);
        setAuthError(null);
        return;
      }
    }
    setAutoLoginBlocked(true);
    saveToken('');
    setToken('');
    setAuthError('invalidToken');
  }, [setToken, token]);

  const refreshDomains = useCallback(
    async (domains: DomainKey[]) => {
      if (!token || domains.length === 0) return;
      const epoch = authEpochRef.current;
      const set = new Set(domains);
      try {
        const jobs: Promise<void>[] = [];

        if (set.has('threads')) {
          jobs.push(
            api.threads().then((th) => {
              if (authEpochRef.current !== epoch) return;
              setThreads(th.threads);
              setActiveThreadId((prev) => {
                if (prev && th.threads.some((x) => x.thread_id === prev)) return prev;
                if (!initializedThreadRef.current && th.threads.length > 0) {
                  initializedThreadRef.current = true;
                  const main = th.threads.find((x) => x.thread_kind === 'main');
                  const wa = th.threads.find((x) => x.channel === 'whatsapp');
                  return (uiMode === 'simple' ? (main ?? wa ?? th.threads[0]) : (wa ?? th.threads[0])).thread_id;
                }
                return prev && !th.threads.some((x) => x.thread_id === prev) ? null : prev;
              });
            }),
          );
        }

        if (set.has('slots')) {
          jobs.push(
            Promise.all([api.slots(), api.routing()]).then(([s, r]) => {
              if (authEpochRef.current !== epoch) return;
              setSlots(s.slots);
              setPools(s.pools ?? []);
              setRoles(r.roles);
            }),
          );
        }

        if (set.has('tasks')) {
          jobs.push(
            api.tasks().then((t) => {
              if (authEpochRef.current !== epoch) return;
              setTasks(t.tasks);
            }),
          );
        }

        if (set.has('approvals')) {
          jobs.push(
            api.approvals().then((a) => {
              if (authEpochRef.current !== epoch) return;
              setApprovals(a.approvals);
            }),
          );
        }

        if (set.has('crons')) {
          jobs.push(
            api.crons().then((c) => {
              if (authEpochRef.current !== epoch) return;
              setCrons(c.crons);
            }),
          );
        }

        if (set.has('health')) {
          jobs.push(
            api
              .healthDetails()
              .then((h) => {
                if (authEpochRef.current !== epoch) return;
                setHealthDetails(h);
              })
              .catch(() => {}),
          );
        }

        if (set.has('projects')) {
          lastProjectsRefreshRef.current = Date.now();
          jobs.push(
            Promise.all([
              api.projects(),
              api.externalSessions(240).catch(() => ({ sessions: [], claude_profiles: [] })),
            ]).then(([p, ext]) => {
              if (authEpochRef.current !== epoch) return;
              setProjects(p.projects);
              setExtSessions(ext.sessions);
              if (ext.claude_profiles) {
                setClaudeProfiles(ext.claude_profiles);
              }
            }),
          );
          jobs.push(
            api
              .projectRadar()
              .then((radar) => {
                if (authEpochRef.current !== epoch) return;
                setProjectRadar(radar);
              })
              .catch(() => {}),
          );
        }

        if (set.has('swarms') || set.has('projects')) {
          jobs.push(
            swarmStore
              .loadAllSwarms()
              .then(() => {})
              .catch(() => {}),
          );
        }

        if (set.has('autonomy')) {
          jobs.push(
            Promise.all([
              api.goals().catch(() => ({ goals: [] })),
              api.triggers().catch(() => ({ triggers: [] })),
              api.harness().catch(() => null),
              api.mcpTools().catch(() => null),
            ]).then(([g, trg, h, m]) => {
              if (authEpochRef.current !== epoch) return;
              setGoals(g.goals);
              setTriggers(trg.triggers);
              if (h) setHarness(h);
              if (m) setMcp(m);
            }),
          );
        }

        if (set.has('telemetry')) {
          jobs.push(
            api
              .tokenTelemetry()
              .then((tel) => {
                if (authEpochRef.current !== epoch) return;
                setTelemetry(tel);
              })
              .catch(() => {}),
          );
        }

        if (set.has('companion')) {
          jobs.push(
            api
              .companionOverview()
              .then((ov) => {
                if (authEpochRef.current !== epoch) return;
                setMainThreadId(ov.main_thread_id);
                setUnreadFeedCount(ov.unread_feed_count);
                setFeedItems(ov.feed);
                setIdeas(ov.ideas);
                setGoals(ov.goals);
                setLibraryItems(ov.library);
                setLearnings(ov.learnings);
                setLastPulseAt(ov.last_pulse_at ?? null);
                setSignalsConfigured(ov.signals_configured ?? false);
                setActiveThreadId((prev) => {
                  if (prev) return prev;
                  initializedThreadRef.current = true;
                  return ov.main_thread_id;
                });
              })
              .catch(() => {}),
          );
        }

        if (set.has('feed') && !set.has('companion')) {
          jobs.push(
            api
              .feed()
              .then((r) => {
                if (authEpochRef.current !== epoch) return;
                setFeedItems(r.feed);
                setUnreadFeedCount(r.unread_count);
              })
              .catch(() => {}),
          );
        }

        if (set.has('ideas') && !set.has('companion')) {
          jobs.push(
            api
              .ideas()
              .then((r) => {
                if (authEpochRef.current !== epoch) return;
                setIdeas(r.ideas);
              })
              .catch(() => {}),
          );
        }

        if (set.has('library') && !set.has('companion')) {
          jobs.push(
            api
              .library()
              .then((r) => {
                if (authEpochRef.current !== epoch) return;
                setLibraryItems(r.items);
              })
              .catch(() => {}),
          );
        }

        if (set.has('learnings') && !set.has('companion')) {
          jobs.push(
            api
              .learnings()
              .then((r) => {
                if (authEpochRef.current !== epoch) return;
                setLearnings(r.learnings);
              })
              .catch(() => {}),
          );
        }

        await Promise.all(jobs);
        if (authEpochRef.current !== epoch) return;
        setAuthError(null);
        setAutoLoginBlocked(false);
        tailscaleRefreshAttemptedRef.current = false;
      } catch (err) {
        if (err instanceof ApiError && err.status === 401) {
          await handleAuth401(epoch);
        }
      }
    },
    [handleAuth401, token],
  );

  // Persist compact SWR snapshot (debounced & deduplicated) whenever primary lists update.
  useEffect(() => {
    if (!token) return;
    const snap: SwrSnapshot = {
      threads: threads.slice(0, 40),
      projects: projects.slice(0, 80),
      slots,
      pools,
      feed: feedItems.slice(0, 15),
      ideas: ideas.slice(0, 12),
      goals: goals.slice(0, 12),
      library: libraryItems.slice(0, 15),
      mainThreadId: mainThreadId ?? undefined,
    };
    pendingSwrSnapRef.current = snap;
    if (swrTimerRef.current !== null) {
      window.clearTimeout(swrTimerRef.current);
    }
    swrTimerRef.current = window.setTimeout(() => {
      swrTimerRef.current = null;
      if (document.hidden || !pendingSwrSnapRef.current) return;
      lastSwrJsonRef.current = writeSwrSnapshot(pendingSwrSnapRef.current, lastSwrJsonRef.current);
      pendingSwrSnapRef.current = null;
    }, 3_000);
    return () => {
      if (swrTimerRef.current !== null) {
        window.clearTimeout(swrTimerRef.current);
        swrTimerRef.current = null;
      }
    };
  }, [token, threads, projects, slots, pools, feedItems, ideas, goals, libraryItems, mainThreadId]);

  useEffect(() => {
    if (!token) return;
    const flushPendingSwr = () => {
      if (document.hidden || !pendingSwrSnapRef.current) return;
      if (swrTimerRef.current !== null) {
        window.clearTimeout(swrTimerRef.current);
        swrTimerRef.current = null;
      }
      lastSwrJsonRef.current = writeSwrSnapshot(pendingSwrSnapRef.current, lastSwrJsonRef.current);
      pendingSwrSnapRef.current = null;
    };
    document.addEventListener('visibilitychange', flushPendingSwr);
    return () => document.removeEventListener('visibilitychange', flushPendingSwr);
  }, [token]);

  const loadAll = useCallback(async () => {
    await refreshDomains([
      'threads',
      'slots',
      'tasks',
      'approvals',
      'crons',
      'health',
      'projects',
      'autonomy',
      'telemetry',
    ]);
  }, [refreshDomains]);

  // Lazy-refresh pool telemetry, goals, triggers & MCP tools when entering Pool view.
  useEffect(() => {
    if (!token || view !== 'pool') return;
    void refreshDomains(['slots', 'crons', 'health', 'autonomy', 'telemetry']);
  }, [token, view, refreshDomains]);

  // Refresh health details whenever entering Health view and gently every 30s.
  useEffect(() => {
    if (!token || view !== 'health') return;
    void refreshDomains(['health', 'crons', 'approvals']);
  }, [token, view, refreshDomains]);

  // First run on the computer running theONEBOT: open the setup checklist once.
  useEffect(() => {
    if (!token || isMacNative()) return;
    if (!isLocalHost()) return;
    try {
      if (localStorage.getItem('theonebot_onboarding_seen_v1') !== '1') setView('setup');
    } catch {
      // Storage blocked: skip the automatic checklist.
    }
  }, [token]);

  useEffect(() => {
    if (!token) return;
    const poll = () => {
      if (document.hidden) return;
      lastHealthPollAtRef.current = Date.now();
      // Crons too: the daemon emits no CRON_RUN event, so a detached manual run's
      // final status only shows up through polling.
      void refreshDomains(['health', 'crons']);
    };
    const onVis = () => {
      if (!document.hidden && Date.now() - lastHealthPollAtRef.current >= 15_000) {
        poll();
      }
    };
    const id = window.setInterval(poll, 30_000);
    document.addEventListener('visibilitychange', onVis);
    return () => {
      window.clearInterval(id);
      document.removeEventListener('visibilitychange', onVis);
    };
  }, [token, refreshDomains]);

  // Automatic zero-prompt login when accessed through private Tailscale Serve.
  useEffect(() => {
    const pairing = Boolean(pendingPairRef.current || pairLoginRef.current);
    if (!pairing && (token || manualLogout || autoLoginBlocked)) {
      setAuthChecking(false);
      return;
    }
    let cancelled = false;
    const epoch = authEpochRef.current;
    setAuthChecking(true);
    // A pairing code is single-use: keep the in-flight redeem so an effect re-run
    // (StrictMode, dependency change) awaits the same request instead of dropping it.
    const pairCode = pendingPairRef.current;
    pendingPairRef.current = null;
    if (pairCode) {
      const hadToken = Boolean(token);
      pairLoginRef.current = redeemPairCode(pairCode).then(async (tok) => {
        if (tok) return { token: tok };
        // Already signed in: keep the current session, just drop the stale code.
        if (hadToken) return null;
        setAuthError('pairExpired');
        return tailscaleLogin();
      });
    }
    const login = pairLoginRef.current ?? tailscaleLogin();
    void login.then((res) => {
      if (cancelled || authEpochRef.current !== epoch) return;
      pairLoginRef.current = null;
      if (res) {
        authEpochRef.current += 1;
        initializedThreadRef.current = false;
        setManualLogoutFlag(false);
        saveToken(res.token);
        setToken(res.token);
        setAuthError(null);
      }
      setAuthChecking(false);
    });
    return () => {
      cancelled = true;
    };
  }, [token, manualLogout, autoLoginBlocked, setToken]);

  // Initial lightweight hydration + Selective Domain SSE refresh (zero 9-request storms).
  useEffect(() => {
    if (!token) return;
    const initialDomains: DomainKey[] = [
      'threads',
      'slots',
      'tasks',
      'approvals',
      'crons',
      'health',
      'projects',
      'companion',
    ];
    void refreshDomains(initialDomains);

    // The open view reloads once per flush, not once per event in a burst.
    let viewsStale = false;
    const enqueueDomains = (domains: DomainKey[]) => {
      for (const d of domains) pendingDomainsRef.current.add(d);
      if (flushTimerRef.current !== null) return;
      flushTimerRef.current = window.setTimeout(() => {
        flushTimerRef.current = null;
        const batch = Array.from(pendingDomainsRef.current);
        pendingDomainsRef.current.clear();
        if (viewsStale) {
          viewsStale = false;
          setLiveEventVersion((n) => n + 1);
        }
        void refreshDomains(batch);
      }, 150);
    };

    const handleLedgerEvent = (ev: LedgerEvent) => {
      const t = (ev.event_type || '').toUpperCase();
      mascotStore.push({ type: t, taskId: ev.task_id, payload: ev.payload, createdAt: ev.created_at });
      swarmStore.onLedgerEvent(ev);
      if (t === 'TASK_CREATED' && ev.task_id) liveTurns.opened(ev.task_id, ev.payload);
      // Live "what is it doing" for the thread view (tool calls and external-session tool steps).
      const unseen = liveTurns.isNew(ev.seq_id);
      if (unseen && (t === 'TOOL_CALL' || t === 'THOUGHT_SUMMARY')) {
        const p = (ev.payload ?? {}) as { tool?: unknown; target?: unknown };
        if (typeof p.tool === 'string' && p.tool && ev.task_id) {
          liveTurns.tool(ev.task_id, {
            tool: p.tool,
            target: typeof p.target === 'string' ? p.target : null,
            // Replayed steps keep their own time; a clock ahead of ours must not put them in the future.
            at_ms: Math.min(Date.now(), ev.replay ? ev.created_at * 1000 : Date.now()),
          });
        }
      }
      if (unseen && t === 'TOOL_RESULT' && ev.task_id) {
        const p = (ev.payload ?? {}) as { tool?: unknown; status?: unknown };
        if (p.status === 'denied' && typeof p.tool === 'string') liveTurns.held(ev.task_id, p.tool, 'denied');
      }
      if (unseen && t === 'APPROVAL_REQ' && ev.task_id) {
        const p = (ev.payload ?? {}) as { agent_tool?: unknown };
        if (typeof p.agent_tool === 'string') liveTurns.held(ev.task_id, p.agent_tool, 'waiting');
      }
      if (unseen && t === 'APPROVAL_EXECUTED' && ev.task_id) {
        liveTurns.decided(ev.task_id, (ev.payload as { decision?: unknown } | null)?.decision !== 'REJECTED');
      }
      // Already in the data loaded on opening; only the steps above are missing from it.
      if (ev.replay) return;
      if (t.startsWith('SWARM_')) {
        enqueueDomains(['swarms']);
        return;
      }
      if (t === 'APPROVAL_REQ' || t === 'APPROVAL_EXECUTED' || t === 'APPROVAL_DECIDED') {
        viewsStale = true;
        enqueueDomains(['approvals', 'tasks', 'threads']);
      } else if (t === 'THOUGHT_SUMMARY') {
        viewsStale = true;
        enqueueDomains(['threads', 'tasks']);
      } else if (t === 'MODEL_CALL' || t === 'MEMORY_COMPACTED') {
        viewsStale = true;
        const doms: DomainKey[] = ['threads', 'slots'];
        if (viewRef.current === 'pool') doms.push('telemetry');
        enqueueDomains(doms);
      } else if (t === 'CRON_RUN') {
        enqueueDomains(['crons', 'health', 'tasks']);
      } else if (t === 'COMPANION_PULSE' || t === 'GOAL_TICK') {
        const p = ev.payload as
          | { project_archive_updated?: unknown; project_archive_dismissed?: unknown }
          | null;
        if (
          p &&
          (p.project_archive_updated !== undefined || p.project_archive_dismissed !== undefined)
        ) {
          enqueueDomains(['projects']);
        }
        enqueueDomains(['companion', 'autonomy']);
      } else if (t === 'IDEA_UPDATED') {
        enqueueDomains(['ideas', 'companion']);
      } else if (t === 'FEED_PUBLISHED') {
        enqueueDomains(['feed', 'companion']);
      } else if (t === 'LIBRARY_UPDATED') {
        enqueueDomains(['library']);
      } else if (t === 'LEARNING_UPDATED') {
        enqueueDomains(['learnings']);
      } else if (t === 'TASK_CREATED' && isCronScriptPayload(ev.payload)) {
        // Script crons start a task every few minutes (~4k/day). Bumping the live
        // version here made every open view refetch sessions, turns and events.
        enqueueDomains(['crons', 'tasks']);
      } else {
        viewsStale = true;
        const doms: DomainKey[] = ['tasks'];
        if (Date.now() - lastProjectsRefreshRef.current > 15_000) {
          doms.push('projects');
        }
        enqueueDomains(doms);
      }
    };

    const handleLiveFrame = (frame: AssistantPartialFrame | LiveSyncFrame) => {
      if (frame.event_type === 'LIVE_SYNC') {
        liveTurns.sync(frame);
        swarmStore.onLiveSync(frame);
        return;
      }
      if (!frame.done) mascotStore.push({ type: 'ASSISTANT_PARTIAL', taskId: frame.task_id });
      else if (frame.phase === 'done') mascotStore.push({ type: 'TURN_DONE', taskId: frame.task_id });
      liveTurns.frame(frame);
      swarmStore.onLiveFrame(frame);
      // No ledger event marks the end of a turn.
      if (frame.done) {
        viewsStale = true;
        enqueueDomains(['tasks', 'threads']);
      }
    };

    const stop = openLedgerStream(handleLedgerEvent, setSseConnected, handleLiveFrame, () => {
      viewsStale = true;
      enqueueDomains(initialDomains);
    });
    return () => {
      if (flushTimerRef.current !== null) {
        window.clearTimeout(flushTimerRef.current);
        flushTimerRef.current = null;
      }
      pendingDomainsRef.current.clear();
      stop();
    };
  }, [token, refreshDomains]);

  const submitToken = (e: React.FormEvent) => {
    e.preventDefault();
    const cleaned = tokenInput.trim();
    if (!cleaned) return;
    authEpochRef.current += 1;
    initializedThreadRef.current = false;
    tailscaleRefreshAttemptedRef.current = false;
    setAutoLoginBlocked(false);
    setManualLogout(false);
    setManualLogoutFlag(false);
    saveToken(cleaned);
    setToken(cleaned);
    setTokenInput('');
  };

  const handleTailscaleLogin = async () => {
    authEpochRef.current += 1;
    const epoch = authEpochRef.current;
    setAuthError(null);
    setAuthChecking(true);
    const res = await tailscaleLogin();
    if (authEpochRef.current !== epoch) return;
    if (res) {
      initializedThreadRef.current = false;
      tailscaleRefreshAttemptedRef.current = false;
      setAutoLoginBlocked(false);
      setManualLogout(false);
      setManualLogoutFlag(false);
      saveToken(res.token);
      setToken(res.token);
    } else {
      setAuthError('noTailscale');
    }
    setAuthChecking(false);
  };

  const handleLogout = () => {
    authEpochRef.current += 1;
    initializedThreadRef.current = false;
    tailscaleRefreshAttemptedRef.current = false;
    setAutoLoginBlocked(false);
    setManualLogout(true);
    setManualLogoutFlag(true);
    setAuthChecking(false);
    setAuthError(null);
    saveToken('');
    setToken('');
    setMobileMenuOpen(false);
  };

  const handleCreateThread = async (title?: string): Promise<string> => {
    const startNavSeq = navSeqRef.current;
    const r = await api.createThread(
      title || (uiMode === 'simple' ? 'Side chat' : 'theONEBOT Chat'),
      uiMode === 'simple' ? { thread_kind: 'side' } : undefined,
    );
    void refreshDomains(['threads']);
    if (navSeqRef.current === startNavSeq) {
      initializedThreadRef.current = true;
      setActiveThreadId(r.thread_id);
      setView('chat');
    }
    return r.thread_id;
  };

  const handlePulseNow = async () => {
    if (pulsing) return;
    setPulsing(true);
    setPulseProblem(null);
    try {
      if (signalsConfigured) {
        const report = await api.triggerCompanionPulse('manual', true);
        setPulseProblem(pulseProblemOf(report.status));
      }
      await refreshDomains(['companion', 'threads']);
    } catch {
      setPulseProblem('pulseFailed');
    } finally {
      setPulsing(false);
    }
  };

  const handleOpenLibraryItem = (libraryId: string) => {
    setSelectedLibraryId(libraryId);
    setView('library');
  };

  const handleDiscussLibraryItem = async (item: LibraryItem) => {
    try {
      const tid = await handleCreateThread(item.title.slice(0, 60));
      setInjectedSnippet({
        id: Date.now(),
        text: translate(appMsg, 'discussLibrary', {
          title: item.title,
          body: (item.content_md ?? item.summary).slice(0, 1500),
        }),
      });
      setActiveThreadId(tid);
      setView('chat');
    } catch {
      // ignore if offline
    }
  };

  const handleOpenGoalChat = async (goal: GoalItem) => {
    try {
      const tid = goal.thread_id || (await handleCreateThread(goal.title.slice(0, 60)));
      setActiveThreadId(tid);
      setView('chat');
    } catch {
      // ignore
    }
  };

  const handleNewBlankChat = () => {
    navSeqRef.current += 1;
    initializedThreadRef.current = true;
    setActiveThreadId(null);
    setView('chat');
  };

  const handleSelectThread = (threadId: string) => {
    navSeqRef.current += 1;
    initializedThreadRef.current = true;
    setActiveThreadId(threadId);
    setView('chat');
  };

  const handleSelectProject = (projectId: string | null) => {
    navSeqRef.current += 1;
    setActiveProjectId(projectId);
    setActiveExternalSession(null);
    setView('projects');
  };

  const handleSelectExternalSession = (projectId: string, source: string, sessionId: string) => {
    navSeqRef.current += 1;
    setActiveProjectId(projectId);
    setActiveExternalSession({ source, sessionId });
    setView('projects');
  };

  const handleStartNewExternalSession = (projectId: string, source: ExternalSource) => {
    navSeqRef.current += 1;
    setActiveProjectId(projectId);
    setActiveExternalSession(null);
    setDraftExternalSource(source);
    setView('projects');
  };

  const handleOpenProjectTerminal = async (project: ProjectInfo) => {
    navSeqRef.current += 1;
    try {
      const r = await api.spawnPty({ projectId: project.project_id });
      setPendingPtySessionId(r.session_id);
    } catch {
      // Open terminal tab even if spawn failed.
    }
    setView('terminal');
  };

  const consumePendingPty = useCallback(() => {
    setPendingPtySessionId(null);
  }, []);

  const handleSelectView = (nextView: WorkspaceView) => {
    navSeqRef.current += 1;
    setView(nextView);
  };

  const handleOpenProjects = useCallback(() => {
    navSeqRef.current += 1;
    setActiveProjectId(null);
    setActiveExternalSession(null);
    setProjectListResetTick((n) => n + 1);
    setView('projects');
  }, []);

  const handleQuickNewSwarm = useCallback((projectId?: string) => {
    navSeqRef.current += 1;
    setHubSwarmId(null);
    setHubNodeKey(null);
    setHubInspectorTab('live');
    if (projectId !== undefined) setHubProjectId(projectId);
    setHubLaunchNonce((n) => n + 1);
    setView('swarms');
  }, []);

  const handleOpenSwarmInHub = useCallback(
    (
      swarmId: string | null,
      projectId?: string | null,
      nodeKey?: string | null,
      inspectorTab: InspectorTab = 'live',
    ) => {
      navSeqRef.current += 1;
      setHubSwarmId(swarmId);
      setHubNodeKey(nodeKey ?? null);
      setHubInspectorTab(inspectorTab);
      if (projectId !== undefined) setHubProjectId(projectId);
      setView('swarms');
    },
    [],
  );

  const handleOpenSwarmInProject = useCallback(
    (
      swarmId: string,
      projectId: string,
      nodeKey?: string | null,
      tab: InspectorTab = 'live',
    ) => {
      navSeqRef.current += 1;
      setActiveProjectId(projectId);
      setActiveExternalSession(null);
      setProjectFocusTarget({
        seq: Date.now(),
        tab: 'swarms',
        swarmId,
        nodeKey: nodeKey ?? null,
        inspectorTab: tab,
      });
      setView('projects');
    },
    [],
  );

  const handleToggleProjectArchive = useCallback(
    async (projectId: string, archived: boolean, reason?: string) => {
      setProjectRadar((prev) => {
        if (!prev) return prev;
        const nextArchived = { ...prev.archived };
        if (archived) {
          nextArchived[projectId] = { archived_at: Math.floor(Date.now() / 1000), reason: reason ?? null };
        } else {
          delete nextArchived[projectId];
        }
        return {
          ...prev,
          archived: nextArchived,
          archive_suggestions: prev.archive_suggestions.filter((s) => s.project_id !== projectId),
        };
      });
      try {
        await api.setProjectArchive(projectId, archived, reason);
        const fresh = await api.projectRadar({ fresh: true });
        setProjectRadar(fresh);
      } catch {
        // Reconcile on next poll or refresh.
      }
    },
    [],
  );

  const handleDismissArchiveSuggestion = useCallback(async (projectId: string) => {
    setProjectRadar((prev) =>
      prev
        ? {
            ...prev,
            archive_suggestions: prev.archive_suggestions.filter((s) => s.project_id !== projectId),
          }
        : prev,
    );
    try {
      await api.dismissArchiveSuggestion(projectId);
      const fresh = await api.projectRadar({ fresh: true });
      setProjectRadar(fresh);
    } catch {
      // Ignore transient failures.
    }
  }, []);

  const handleRunFollowUp = useCallback(
    (item: FollowUpSuggestionItem) => {
      if (item.recommended_mode === 'review' && item.swarm_id) {
        handleOpenSwarmInProject(
          item.swarm_id,
          item.project_id,
          item.node_key ?? null,
          item.kind === 'review_merge' ? 'diff' : 'live',
        );
        return;
      }
      if (item.recommended_mode === 'swarm') {
        navSeqRef.current += 1;
        setHubSwarmId(null);
        setHubNodeKey(null);
        setHubInspectorTab('live');
        setHubProjectId(item.project_id);
        setHubPrefillGoal(item.action_prompt);
        setHubLaunchNonce((n) => n + 1);
        setView('swarms');
        return;
      }
      navSeqRef.current += 1;
      setActiveProjectId(item.project_id);
      setActiveExternalSession(null);
      setProjectFocusTarget({
        seq: Date.now(),
        tab: 'cockpit',
        draftPrompt: item.action_prompt,
      });
      setView('projects');
    },
    [handleOpenSwarmInProject],
  );

  const handleToggleUiMode = (nextMode: UiMode) => {
    saveUiMode(nextMode);
    setUiMode(nextMode);
    if (nextMode === 'simple') {
      setDraftExternalSource('claude-code');
      if (view === 'pool') {
        setView('health');
      } else if (view === 'activity') {
        setView(approvals.length > 0 ? 'approvals' : 'health');
      } else if (
        view !== 'chat' &&
        view !== 'swarms' &&
        view !== 'projects' &&
        view !== 'health' &&
        view !== 'approvals' &&
        view !== 'bots' &&
        view !== 'setup' &&
        view !== 'remote'
      ) {
        setView('chat');
      }
    } else if (view === 'approvals') {
      setView('activity');
    }
  };

  const handleStartProjectChat = async (project: ProjectInfo) => {
    try {
      await handleCreateThread(translate(appMsg, 'projectThreadTitle', { id: project.project_id }));
    } catch {
      // Handled gracefully if offline.
    }
  };

  const consumeSnippet = useCallback(() => {
    setInjectedSnippet(null);
  }, []);

  const isSimple = uiMode === 'simple';
  const openIdeasCount = ideas.filter(
    (i) => i.status === 'OPEN' || i.status === 'PREPARING' || i.status === 'READY',
  ).length;
  // Ideas only come from signals: without a script the area would stay empty for good.
  const showIdeas = signalsConfigured || ideas.length > 0 || view === 'ideas';
  const readyIdeasCount = ideas.filter((i) => i.status === 'READY').length;
  const activeGoalsCount = goals.filter((g) => g.status === 'ACTIVE').length;
  const healthIssuesCount =
    healthDetails?.issues.length ??
    crons.filter((c) => c.enabled && (c.last_status === 'FAILED' || c.last_status === 'INTERRUPTED'))
      .length;
  const overallHealth: 'healthy' | 'degraded' | 'critical' = !sseConnected
    ? 'critical'
    : healthDetails?.overall ?? (healthIssuesCount > 0 ? 'degraded' : 'healthy');

  const activeThreadObj = threads.find((t) => t.thread_id === activeThreadId) ?? null;
  const viewTitle = (v: WorkspaceView): string => {
    const nav = NAV_TITLE_KEY[v];
    if (nav) return tc(nav);
    const key = VIEW_TITLE_KEY[v];
    return key ? t(key) : (VIEW_TITLE_PLAIN[v] ?? '');
  };
  const headerTitle =
    view === 'chat'
      ? isSimple && (!activeThreadObj || activeThreadObj.thread_kind === 'main')
        ? tc('navMain')
        : activeThreadObj?.title || t('newChat')
      : view === 'projects'
        ? (projects.find((p) => p.project_id === activeProjectId)?.name || activeProjectId || t('viewProjects'))
        : viewTitle(view);

  // Keep document title synchronized with the active view for accessibility & browser tabs.
  useEffect(() => {
    const brand = 'theONEBOT';
    document.title = token ? `${headerTitle} · ${brand}` : `${brand} · ${t('signInTitle')}`;
  }, [headerTitle, token, t]);

  const inLastConversation =
    lastConversation === null ||
    (lastConversation.kind === 'thread'
      ? view === 'chat'
      : view === 'projects' &&
        (activeExternalSession === null
          ? // Project list or a new-session draft in the same project: no "return" offer.
            activeProjectId === lastConversation.projectId
          : activeExternalSession.sessionId === lastConversation.sessionId &&
            activeExternalSession.source === lastConversation.source));
  const minimizedLabel: string | null = (() => {
    if (inLastConversation || lastConversation === null) return null;
    if (lastConversation.kind === 'thread') {
      // Nothing was said there yet: nothing to go back to.
      if (lastConversation.threadId === null) return null;
      const th = lastConversation.threadId
        ? threads.find((x) => x.thread_id === lastConversation.threadId)
        : null;
      if (th) return th.title || t('conversation');
      return lastConversation.threadId === null || lastConversation.threadId === mainThreadId
        ? isSimple
          ? tc('navMain')
          : t('newChat')
        : t('conversation');
    }
    return `${lastConversation.projectId} · ${lastConversation.title || t('agentSession')}`;
  })();

  const returnToConversation = () => {
    if (!lastConversation) return;
    if (lastConversation.kind === 'thread') {
      if (lastConversation.threadId) handleSelectThread(lastConversation.threadId);
      else handleNewBlankChat();
    } else {
      handleSelectExternalSession(
        lastConversation.projectId,
        lastConversation.source,
        lastConversation.sessionId,
      );
    }
  };

  // Script crons (role `script`) run every few minutes; they are not agent work.
  const agentTasks = tasks.filter((t) => t.role !== 'script');
  const runningAgentTasks = agentTasks.filter((t) => t.status === 'RUNNING').length;
  const activeSwarmCount = allSwarms.filter(
    (s) =>
      s.status === 'PLANNING' ||
      s.status === 'AWAITING_PLAN' ||
      s.status === 'RUNNING' ||
      s.status === 'PAUSED',
  ).length;
  const opsActiveCount = runningAgentTasks + activeSwarmCount;
  const opsAttentionCount = approvals.length + globalSwarmAttention.length;
  // Ids ever seen DONE / FAILED: monotonic, so a finished task leaving the list
  // window (pushed out by newer ones) never hides another task's completion.
  const settledIds = useRef({ done: new Set<string>(), failed: new Set<string>() });
  for (const t of agentTasks) {
    if (t.status === 'DONE') settledIds.current.done.add(t.task_id);
    else if (t.status === 'FAILED') settledIds.current.failed.add(t.task_id);
  }
  const doneAgentTasks = settledIds.current.done.size;
  const failedAgentTasks = settledIds.current.failed.size;
  useEffect(() => {
    mascotStore.setContext({
      connected: sseConnected,
      approvals: approvals.length,
      running: runningAgentTasks,
      done: doneAgentTasks,
      failed: failedAgentTasks,
    });
  }, [sseConnected, approvals.length, runningAgentTasks, doneAgentTasks, failedAgentTasks]);

  const ringState: RingState = !sseConnected
    ? 'offline'
    : approvals.length > 0
      ? 'approval'
      : tasks.some((t) => t.status === 'RUNNING')
        ? 'thinking'
        : 'idle';

  // =========================================================
  // AUTH GATE (Humanized Mobile-First + Automatic Tailscale)
  // =========================================================
  if (!token) {
    // On the computer itself Tailscale cannot sign anyone in: ask for the link
    // or the code straight away.
    const local = isLocalHost();
    const codeForm = (
      <form onSubmit={submitToken} className="lb-details-body space-y-3 pt-1">
        <div>
          <label
            htmlFor="daemon-token-input"
            className="mb-1.5 block text-xs font-medium lb-text-muted"
          >
            {t('accessCode')}
          </label>
          <p id="daemon-token-hint" className="mb-2 text-xs lb-text-dim">
            {t(local ? 'accessCodeHintLocal' : 'accessCodeHint')}
          </p>
          <div className="relative">
            <KeyRound
              aria-hidden="true"
              className="pointer-events-none absolute top-1/2 left-3.5 h-4 w-4 -translate-y-1/2 lb-text-accent"
            />
            <input
              id="daemon-token-input"
              type="password"
              value={tokenInput}
              onChange={(e) => setTokenInput(e.target.value)}
              placeholder={t('pasteCode')}
              aria-describedby="daemon-token-hint"
              autoComplete="off"
              className="neu-well min-h-[44px] w-full py-2.5 pr-3.5 pl-10 font-mono text-[16px] focus:outline-none sm:text-xs"
            />
          </div>
        </div>
        <button
          type="submit"
          className={`${local ? 'neu-btn-gold' : 'neu-btn'} min-h-[44px] w-full py-2.5 text-sm font-semibold`}
        >
          {t('signInCode')}
        </button>
      </form>
    );
    return (
      <div className="lb-canvas lb-grain lb-scroll-y fixed inset-0 flex h-full w-full justify-center p-4">
        <div className="neu-panel lb-animate-in my-auto w-full max-w-md p-6 sm:p-8">
          <div className="flex flex-col items-center text-center">
            <div className="neu-well flex h-20 w-20 items-center justify-center rounded-3xl">
              <RingEmblem className="h-14 w-14" state="idle" />
            </div>
            <h1 translate="no" className="lb-gold-glow mt-4 text-2xl font-bold tracking-tight">
              {isSimple ? 'theONEBOT' : 'theONEBOT'}
            </h1>
            <p className="mt-1 text-xs font-medium lb-text-accent">
              {isSimple ? t('tagline') : tc('brandTagline')}
            </p>
          </div>

          {authChecking ? (
            <p role="status" className="mt-6 text-center text-sm lb-text-muted">
              {t('connecting')}
            </p>
          ) : (
            <div className="mt-6 space-y-4">
              {authError && (
                <p
                  role="alert"
                  className="lb-badge-err rounded-xl border px-3.5 py-2.5 text-sm leading-relaxed"
                >
                  {t(authError)}
                </p>
              )}

              {local ? (
                <>
                  <p className="text-center text-sm leading-relaxed lb-text-muted">
                    {t('signInLocal')}
                  </p>
                  <div className="neu-well p-3.5">{codeForm}</div>
                </>
              ) : (
                <>
                  <button
                    type="button"
                    onClick={() => void handleTailscaleLogin()}
                    className="neu-btn-gold min-h-[48px] w-full py-3.5 text-sm font-semibold"
                  >
                    {t('signInAuto')}
                  </button>

                  <p className="text-center text-xs leading-relaxed lb-text-muted">
                    {t('tailscaleHint')}
                  </p>

                  <details
                    className="lb-details neu-well p-3.5"
                    open={Boolean(authError) || !isSimple}
                  >
                    <summary className="text-xs font-medium lb-text-muted">
                      {t('signInWithCode')}
                    </summary>
                    {codeForm}
                  </details>
                </>
              )}
            </div>
          )}
        </div>
      </div>
    );
  }

  // =========================================================
  // MAIN WORKSPACE (Simple mode + Dev mode)
  // =========================================================
  const devMobileDockItems: {
    id: WorkspaceView;
    label: string;
    icon: typeof MessageSquare;
    badge?: number;
  }[] = [
    {
      id: 'swarms',
      label: t('dockSwarms'),
      icon: GitFork,
      badge: activeSwarmCount + globalSwarmAttention.length || undefined,
    },
    { id: 'projects', label: t('dockProjects'), icon: FolderGit2 },
    { id: 'chat', label: 'Chat', icon: MessageSquare },
    { id: 'activity', label: t('dockActivity'), icon: Activity, badge: approvals.length || undefined },
    { id: 'health', label: t('dockHealth'), icon: HeartPulse, badge: healthIssuesCount || undefined },
  ];

  const lazyFallback = (
    <div className="flex h-full items-center justify-center p-6 font-mono text-xs lb-text-muted">
      {t('loadingModule')}
    </div>
  );

  return (
    <MascotHubProvider
      value={{
        approvals,
        tasks,
        threads,
        healthIssues: healthIssuesCount,
        openThread: handleSelectThread,
        openProject: (id) => handleSelectProject(id),
        openSession: handleSelectExternalSession,
        openApprovals: () => setApprovalsOpen(true),
        openHealth: () => handleSelectView('health'),
        openLimits: () => setLimitsOpen(true),
        openLearnings: () => setLearningsOpen(true),
        openLook: () => handleSelectView('studio'),
      }}
    >
    <div
      className="lb-canvas lb-grain fixed inset-0 flex h-full w-full max-w-full overflow-hidden"
      style={
        viewportBox !== null
          ? { top: `${viewportBox.top}px`, height: `${viewportBox.height}px`, bottom: 'auto' }
          : undefined
      }
    >
      {/* Unified Left Sidebar (Desktop collapsible + Mobile slide-over drawer) */}
      <Sidebar
        view={view}
        uiMode={uiMode}
        colorMode={themeConfig.colorMode}
        overallHealth={overallHealth}
        healthIssuesCount={healthIssuesCount}
        unreadFeedCount={unreadFeedCount}
        openIdeasCount={openIdeasCount}
        showIdeas={showIdeas}
        activeGoalsCount={activeGoalsCount}
        mainThreadId={mainThreadId}
        threads={threads}
        activeThreadId={activeThreadId}
        projects={projects}
        activeProjectId={activeProjectId}
        externalSessions={extSessions}
        claudeProfiles={claudeProfiles}
        activeExternalSession={activeExternalSession}
        tasks={tasks}
        slots={slots}
        approvalsCount={approvals.length}
        swarms={allSwarms}
        swarmAttentionCount={globalSwarmAttention.length}
        projectRadar={projectRadar}
        sseConnected={sseConnected}
        ringState={ringState}
        mobileOpen={mobileMenuOpen}
        desktopCollapsed={desktopCollapsed}
        onCloseMobile={() => setMobileMenuOpen(false)}
        onCollapseDesktop={() => setDesktopCollapsed(true)}
        onOpenCommandPalette={() => setPaletteOpen(true)}
        onSelectThread={handleSelectThread}
        onNewThread={handleNewBlankChat}
        onQuickNewSwarm={handleQuickNewSwarm}
        onSelectProject={handleSelectProject}
        onSelectExternalSession={handleSelectExternalSession}
        onStartNewExternalSession={handleStartNewExternalSession}
        onSelectView={handleSelectView}
        onOpenProjects={handleOpenProjects}
        onOpenLearnings={() => setLearningsOpen(true)}
        onToggleUiMode={handleToggleUiMode}
        onChangeColorMode={setDeviceColorMode}
        onOpenMemory={() => setMemoryOpen(true)}
        onRefresh={() => void loadAll()}
        onToggleProjectArchive={handleToggleProjectArchive}
        onDismissArchiveSuggestion={handleDismissArchiveSuggestion}
        onLogout={handleLogout}
      />

      {/* Main Content Frame — strict 100% width locked column */}
      <div className="relative flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden">
        {/* Adaptive Translucent App Bar — single compact row, safe-area aware */}
        <header
          className="lb-header-surface lb-macos-header-drag flex min-h-[3.35rem] w-full shrink-0 items-center justify-between gap-2 border-b px-3 sm:px-5"
          style={{
            paddingTop: 'max(0.55rem, env(safe-area-inset-top))',
            paddingBottom: '0.55rem',
          }}
        >
          <div className="flex min-w-0 items-center gap-2.5">
            <button
              type="button"
              onClick={() => setMobileMenuOpen(true)}
              aria-label={isSimple ? t('openCompanionMenu') : t('openChatsProjects')}
              className="neu-btn flex h-10 pointer-coarse:h-11 w-10 pointer-coarse:w-11 shrink-0 items-center justify-center md:hidden"
            >
              <Menu className="h-4 w-4" />
            </button>

            {desktopCollapsed && (
              <button
                type="button"
                onClick={() => setDesktopCollapsed(false)}
                title={t('expandSidebar')}
                aria-label={t('expandSidebar')}
                className="neu-btn hidden h-9 pointer-coarse:h-11 w-9 pointer-coarse:w-11 shrink-0 items-center justify-center md:flex"
              >
                <PanelLeftOpen className="h-4 w-4" />
              </button>
            )}

            {isSimple ? (
              <button
                type="button"
                onClick={() => {
                  if (mainThreadId) handleSelectThread(mainThreadId);
                  else handleSelectView('chat');
                }}
                className="flex min-w-0 items-center gap-2 rounded-lg px-1 py-1 md:hidden"
              >
                {/* Elsewhere the ring at the other end of this bar is the one. */}
                {(view === 'chat' || view === 'projects') && <RingEmblem className="h-7 w-7" state={ringState} />}
                <span translate="no" className="truncate text-sm font-semibold">
                  theONEBOT
                </span>
              </button>
            ) : null}

            <div className={`min-w-0 ${isSimple ? 'hidden md:block' : ''}`}>
              <div className="flex items-center gap-2">
                <h1 className="truncate text-[15px] font-semibold tracking-[-0.01em] sm:text-base">
                  <span className="sm:hidden">
                    {view === 'swarms'
                      ? t('dockSwarms')
                      : headerTitle}
                  </span>
                  <span className="hidden sm:inline">{headerTitle}</span>
                </h1>
              </div>
              {!isSimple && (
                <p className="hidden truncate font-mono text-2xs lb-text-dim sm:block">
                  <span translate="no">theONEBOT</span>
                </p>
              )}
            </div>
          </div>

          <div className="flex min-w-0 shrink-0 items-center gap-1.5 sm:gap-2">
            {/* The conversation & swarm views carry live agent presence inline. */}
            {view !== 'chat' && view !== 'projects' && view !== 'swarms' && (
              <MascotHub size={38} side="below" caption />
            )}
            {/* Connection and health. On a phone the ring says it, and this shows up only when something is wrong. */}
            <button
              type="button"
              onClick={() => handleSelectView('health')}
              aria-label={t('openHealthPanel')}
              title={sseConnected && overallHealth === 'healthy' ? t('allGood') : undefined}
              className={`${isSimple || (sseConnected && overallHealth === 'healthy') ? 'hidden md:inline-flex' : 'inline-flex'} min-h-[38px] items-center gap-1.5 rounded-lg text-xs font-medium transition ${
                sseConnected && overallHealth === 'healthy'
                  ? 'min-w-[38px] justify-center hover:bg-[var(--lb-surface-hi)]'
                  : 'lb-plain px-2 hover:underline underline-offset-4'
              } ${
                sseConnected && overallHealth === 'healthy'
                  ? ''
                  : overallHealth === 'healthy'
                  ? 'lb-badge-ok'
                  : overallHealth === 'degraded'
                    ? 'lb-badge-warn'
                    : 'lb-badge-err'
              }`}
            >
              <span
                aria-hidden="true"
                className={`h-2 w-2 rounded-full ${
                  overallHealth === 'healthy'
                    ? 'bg-emerald-400'
                    : overallHealth === 'degraded'
                      ? 'bg-amber-400'
                      : 'bg-rose-400'
                }`}
              />
              <span className={`tabular-nums ${sseConnected && overallHealth === 'healthy' ? 'sr-only' : ''}`}>
                {!sseConnected
                  ? t('offline')
                  : overallHealth === 'healthy'
                    ? t('allGood')
                    : healthIssuesCount > 0
                      ? t('alerts', { n: healthIssuesCount })
                      : t('attention')}
              </span>
            </button>

            {approvals.length > 0 && (
              <button
                type="button"
                data-approvals-trigger
                onClick={() => setApprovalsOpen((v) => !v)}
                aria-label={t('pendingApprovals', { n: approvals.length })}
                aria-expanded={approvalsOpen}
                title={t('approveHere')}
                className="neu-btn inline-flex min-h-[38px] pointer-coarse:min-h-[44px] items-center gap-1.5 !rounded-lg !border-amber-400/50 px-2.5 text-2xs font-semibold text-amber-400"
              >
                <ShieldAlert className="h-3.5 w-3.5" />
                <span className="font-mono tabular-nums">{approvals.length}</span>
                <span className="hidden lg:inline">
                  {t('approvalWord', { n: approvals.length })}
                </span>
              </button>
            )}

            {isSimple && (
              <button
                type="button"
                disabled={pulsing}
                onClick={() => void handlePulseNow()}
                aria-label={t('refreshCompanion')}
                title={t('refreshSignals')}
                className="neu-btn flex h-10 pointer-coarse:h-11 w-10 pointer-coarse:w-11 items-center justify-center disabled:opacity-60"
              >
                <RefreshCw className={`h-4 w-4 lb-text-accent ${pulsing ? 'animate-spin' : ''}`} />
              </button>
            )}

            <button
              type="button"
              data-model-limits-trigger
              onClick={() => setLimitsOpen((v) => !v)}
              aria-label={
                slots.length > 0
                  ? t('modelLimitsLevel', { level: LEVEL_LABEL[worstLevel(slots)] })
                  : t('modelLimits')
              }
              aria-expanded={limitsOpen}
              title={t('modelLimits')}
              className="relative hidden h-9 pointer-coarse:h-11 w-9 pointer-coarse:w-11 items-center justify-center rounded-lg lb-text-muted transition hover:bg-[var(--lb-surface-hi)] sm:inline-flex"
            >
              <Gauge className="h-4 w-4" />
              {slots.length > 0 && (
                <span
                  aria-hidden="true"
                  className={`absolute right-1.5 top-1.5 h-1.5 w-1.5 rounded-full ${
                    { ok: 'bg-emerald-400', warn: 'bg-amber-400', err: 'bg-rose-400' }[worstLevel(slots)]
                  }`}
                />
              )}
            </button>

            <button
              type="button"
              onClick={() => setPaletteOpen(true)}
              aria-label={t('openPalette')}
              className="hidden h-9 pointer-coarse:h-11 pointer-coarse:min-w-11 items-center justify-center gap-1.5 rounded-lg border border-[var(--lb-border)] px-2.5 font-mono text-2xs lb-text-muted transition hover:bg-[var(--lb-surface-hi)] sm:inline-flex"
            >
              <Search className="h-3.5 w-3.5" />
              <span className="hidden lg:inline">⌘K</span>
            </button>

            {!isSimple && (
              <button
                type="button"
                onClick={() => setMemoryOpen(true)}
                aria-label={t('memory')}
                title={t('memory')}
                className="hidden h-9 pointer-coarse:h-11 w-9 pointer-coarse:w-11 items-center justify-center rounded-lg lb-text-muted transition hover:bg-[var(--lb-surface-hi)] md:inline-flex"
              >
                <Database className="h-4 w-4" />
              </button>
            )}

            <button
              type="button"
              onClick={toggleOpsIsle}
              aria-label={t('opsToggle')}
              aria-expanded={opsIsleOpen}
              aria-controls="ops-isle"
              title={t('opsToggle')}
              className={`relative inline-flex min-h-[38px] pointer-coarse:min-h-[44px] items-center justify-center gap-1.5 rounded-[var(--lb-radius-btn)] border px-2.5 font-mono text-2xs transition ${
                opsIsleOpen
                  ? 'border-[color:var(--lb-accent)]/45 bg-[color:var(--lb-accent)]/12 lb-text-accent'
                  : 'border-[var(--lb-border)] lb-text-muted hover:bg-[var(--lb-surface-hi)]'
              }`}
            >
              {opsIsleOpen ? (
                <PanelRightClose className="h-4 w-4 shrink-0" />
              ) : (
                <PanelRightOpen className="h-4 w-4 shrink-0" />
              )}
              {opsActiveCount > 0 && (
                <span className="font-semibold tabular-nums">{opsActiveCount}</span>
              )}
              {opsAttentionCount > 0 && (
                <span
                  aria-hidden="true"
                  className="h-2 w-2 animate-pulse rounded-full bg-amber-400"
                />
              )}
            </button>
          </div>
        </header>

        <ApprovalsTray
          open={approvalsOpen}
          approvals={approvals}
          onClose={closeApprovals}
          onRefresh={() => void refreshDomains(['approvals', 'tasks', 'health'])}
          onOpenFull={() => {
            setApprovalsOpen(false);
            handleSelectView(isSimple ? 'approvals' : 'activity');
          }}
        />

        <ModelLimitsPanel
          open={limitsOpen}
          slots={slots}
          onClose={closeLimits}
          onRefresh={() => void refreshDomains(['slots'])}
        />

        {/* Active View Canvas */}
        <main className="min-h-0 min-w-0 w-full flex-1 overflow-hidden">
          <ErrorBoundary
            resetKey={`${view}:${activeProjectId ?? ''}:${hubSwarmId ?? ''}`}
            onReset={() => {
              setHubSwarmId(null);
              setActiveProjectId(null);
            }}
          >
            <Suspense fallback={lazyFallback}>
          {view === 'chat' && (
            <ThreadsView
              activeId={activeThreadId}
              slots={slots}
              projects={projects}
              approvals={approvals}
              tasks={tasks}
              liveEventVersion={liveEventVersion}
              injectedSnippet={injectedSnippet}
              uiMode={uiMode}
              healthIssuesCount={healthIssuesCount}
              onConsumeSnippet={consumeSnippet}
              onThreadChanged={() =>
                void refreshDomains(['threads', 'slots', 'approvals', 'tasks', 'health'])
              }
              onCreateThread={handleCreateThread}
              onOpenProject={(pid) => handleSelectProject(pid)}
              onOpenMemory={() => setMemoryOpen(true)}
              onOpenHealth={() => handleSelectView('health')}
              onOpenApprovals={() => handleSelectView(isSimple ? 'approvals' : 'activity')}
              onOpenProjects={handleOpenProjects}
              onOpenSetup={() => handleSelectView('setup')}
            />
          )}

          {view === 'feed' && (
            <FeedView
              feed={feedItems}
              approvals={approvals}
              lastPulseAt={lastPulseAt}
              pulsing={pulsing}
              onPulseNow={handlePulseNow}
              signalsConfigured={signalsConfigured}
              pulseProblem={pulseProblem}
              onRefresh={() => void refreshDomains(['companion', 'approvals'])}
              onOpenIdea={() => handleSelectView('ideas')}
              onOpenLibrary={handleOpenLibraryItem}
              onOpenGoal={() => handleSelectView('goals')}
            />
          )}

          {view === 'ideas' && (
            <IdeasView
              ideas={ideas}
              pulsing={pulsing}
              onPulseNow={handlePulseNow}
              signalsConfigured={signalsConfigured}
              pulseProblem={pulseProblem}
              onRefresh={() => void refreshDomains(['ideas', 'companion'])}
              onOpenThread={(tid) => handleSelectThread(tid)}
              onOpenLibrary={handleOpenLibraryItem}
            />
          )}

          {view === 'goals' && (
            <GoalsView
              goals={goals}
              onRefresh={() => void refreshDomains(['companion', 'autonomy'])}
              onOpenLibrary={handleOpenLibraryItem}
              onCreateGoalChat={(g) => void handleOpenGoalChat(g)}
            />
          )}

          {view === 'library' && (
            <LibraryView
              items={libraryItems}
              selectedItemId={selectedLibraryId}
              onConsumeSelectedItem={() => setSelectedLibraryId(null)}
              onRefresh={() => void refreshDomains(['library', 'companion'])}
              onDiscussItem={(item) => void handleDiscussLibraryItem(item)}
            />
          )}

          {view === 'bots' && <BotsView />}

          {view === 'health' && (
            <HealthHubView
              health={healthDetails}
              crons={crons}
              approvals={approvals}
              sseConnected={sseConnected}
              uiMode={uiMode}
              onRefresh={() => void refreshDomains(['health', 'crons', 'approvals', 'slots'])}
              onOpenApprovals={() => handleSelectView(isSimple ? 'approvals' : 'activity')}
              onOpenAdvancedPool={isSimple ? undefined : () => handleSelectView('pool')}
            />
          )}

          {view === 'approvals' && (
            <ApprovalsSimpleView
              approvals={approvals}
              onRefresh={() => void refreshDomains(['approvals', 'tasks', 'health'])}
              onOpenChat={() => handleSelectView('chat')}
              onOpenHealth={() => handleSelectView('health')}
            />
          )}

          {view === 'swarms' && (
            <SwarmsHubView
              projects={projects}
              selectedSwarmId={hubSwarmId}
              selectedNodeKey={hubNodeKey}
              inspectorTab={hubInspectorTab}
              defaultProjectId={hubProjectId}
              launchNonce={hubLaunchNonce}
              prefillGoal={hubPrefillGoal}
              onConsumePrefillGoal={() => setHubPrefillGoal(null)}
              onSelectSwarm={(swarmId, projectId) => {
                navSeqRef.current += 1;
                setHubSwarmId(swarmId);
                if (projectId !== undefined) setHubProjectId(projectId);
                if (swarmId === null) {
                  setHubNodeKey(null);
                  setHubInspectorTab('live');
                }
              }}
              onSelectNode={setHubNodeKey}
              onChangeInspectorTab={setHubInspectorTab}
              onOpenProject={(pid) => handleSelectProject(pid)}
              onProjectsChanged={() => void refreshDomains(['projects'])}
            />
          )}

          {view === 'projects' && (
            <ProjectsView
              projects={projects}
              activeProjectId={activeProjectId}
              tasks={tasks}
              externalSessions={extSessions}
              claudeProfiles={claudeProfiles}
              selectedSession={activeExternalSession}
              draftSource={draftExternalSource}
              liveEventVersion={liveEventVersion}
              uiMode={uiMode}
              listResetTick={projectListResetTick}
              focusTarget={projectFocusTarget}
              projectRadar={projectRadar}
              onSelectProject={handleSelectProject}
              onProjectCreated={(proj) => {
                setProjects((prev) =>
                  prev.some((p) => p.project_id === proj.project_id) ? prev : [proj, ...prev],
                );
                void refreshDomains(['projects']);
              }}
              onOpenSwarm={handleOpenSwarmInProject}
              onToggleProjectArchive={handleToggleProjectArchive}
              onDismissArchiveSuggestion={handleDismissArchiveSuggestion}
              onRunFollowUp={handleRunFollowUp}
              onSelectSession={setActiveExternalSession}
              onChangeDraftSource={setDraftExternalSource}
              onStartProjectChat={(p) => void handleStartProjectChat(p)}
              onOpenProjectTerminal={(p) => void handleOpenProjectTerminal(p)}
              onRefresh={() => void refreshDomains(['projects', 'tasks'])}
            />
          )}

          {view === 'activity' && (
            <XRayView
              tasks={tasks}
              projects={projects}
              slots={slots}
              externalSessions={extSessions}
              liveEventVersion={liveEventVersion}
              approvals={approvals}
              onRefresh={() => void refreshDomains(['tasks', 'approvals'])}
            />
          )}

          {view === 'diffs' && (
            <Suspense fallback={lazyFallback}>
              <DiffsView tasks={tasks} />
            </Suspense>
          )}

          {view === 'terminal' && (
            <Suspense fallback={lazyFallback}>
              <TerminalView
                initialSessionId={pendingPtySessionId}
                onConsumeInitialSession={consumePendingPty}
              />
            </Suspense>
          )}

          {view === 'pool' && (
            <QuotasCronsView
              slots={slots}
              pools={pools}
              roles={roles}
              crons={crons}
              goals={goals}
              triggers={triggers}
              harness={harness}
              telemetry={telemetry}
              mcp={mcp}
              onRefresh={() =>
                void refreshDomains(['slots', 'crons', 'health', 'autonomy', 'telemetry'])
              }
              onOpenSetup={() => setView('setup')}
            />
          )}

          {view === 'studio' && (
            <Suspense fallback={lazyFallback}>
              <ThemeStudioView />
            </Suspense>
          )}

          {view === 'setup' && (
            <Suspense fallback={lazyFallback}>
              <OnboardingView
                onOpenRemote={() => setView('remote')}
                onAccountsChanged={() => void refreshDomains(['slots', 'projects'])}
              />
            </Suspense>
          )}

          {view === 'remote' && (
            <Suspense fallback={lazyFallback}>
              <RemoteAccessView />
            </Suspense>
          )}
            </Suspense>
          </ErrorBoundary>
        </main>

        {/* Minimized conversation: one tap back to where the user was talking. */}
        {minimizedLabel !== null && viewportBox === null && (
          <div className="shrink-0 px-2.5 pt-1.5 pb-1.5 sm:px-4">
            <button
              type="button"
              onClick={returnToConversation}
              className="neu-card lb-animate-in mx-auto flex min-h-[46px] w-full max-w-3xl items-center gap-2.5 px-3 py-2 text-left"
            >
              <span className="neu-well flex h-8 w-8 shrink-0 items-center justify-center !rounded-full">
                <MessageSquare aria-hidden="true" className="h-4 w-4 lb-text-accent" />
              </span>
              <span className="min-w-0 flex-1">
                <span className="block text-2xs font-medium uppercase tracking-[0.08em] lb-text-dim">
                  {t('minimizedChat')}
                </span>
                <span className="block truncate text-[13px] font-medium">{minimizedLabel}</span>
              </span>
              <span className="neu-btn-gold inline-flex h-8 shrink-0 items-center gap-1 px-3 text-xs font-semibold">
                <ArrowUpLeft aria-hidden="true" className="h-3.5 w-3.5" />
                <span>{tc('back')}</span>
              </span>
            </button>
          </div>
        )}

        {/* Pinned Native-Style Mobile Bottom Tab Bar */}
        {viewportBox === null && (
          <nav
            aria-label={t('mobileNav')}
            className="lb-floating-dock w-full shrink-0 px-2 pt-1.5 md:hidden"
            style={{ paddingBottom: 'max(0.5rem, env(safe-area-inset-bottom))' }}
          >
            {isSimple ? (
              <div className={`mx-auto grid max-w-md gap-1 px-1 ${showIdeas ? 'grid-cols-5' : 'grid-cols-4'}`}>
                <button
                  type="button"
                  onClick={() => {
                    if (mainThreadId) handleSelectThread(mainThreadId);
                    else handleSelectView('chat');
                  }}
                  aria-label="Chat"
                  className={`relative flex min-h-[50px] min-w-0 flex-col items-center justify-center gap-0.5 rounded-xl py-1.5 text-2xs font-medium transition ${
                    view === 'chat' ? 'neu-active lb-text-accent' : 'lb-text-muted'
                  }`}
                >
                  <MessageSquare className="h-5 w-5 shrink-0" />
                  <span className="truncate">Chat</span>
                </button>

                <button
                  type="button"
                  onClick={() => handleSelectView('feed')}
                  aria-label={tc('navFeed')}
                  className={`relative flex min-h-[50px] min-w-0 flex-col items-center justify-center gap-0.5 rounded-xl py-1.5 text-2xs font-medium transition ${
                    view === 'feed' ? 'neu-active lb-text-accent' : 'lb-text-muted'
                  }`}
                >
                  <Newspaper className="h-5 w-5 shrink-0" />
                  <span className="truncate">{tc('navFeed')}</span>
                  {unreadFeedCount > 0 && (
                    <span className="absolute top-1.5 right-4 h-2 w-2 rounded-full bg-amber-400" />
                  )}
                </button>

                {showIdeas && (
                <button
                  type="button"
                  onClick={() => handleSelectView('ideas')}
                  aria-label={tc('navIdeas')}
                  className={`relative flex min-h-[50px] min-w-0 flex-col items-center justify-center gap-0.5 rounded-xl py-1.5 text-2xs font-medium transition ${
                    view === 'ideas' ? 'neu-active lb-text-accent' : 'lb-text-muted'
                  }`}
                >
                  <Lightbulb className="h-5 w-5 shrink-0" />
                  <span className="truncate">{tc('navIdeas')}</span>
                  {readyIdeasCount > 0 ? (
                    <span className="absolute top-1 right-2.5 flex h-4 min-w-4 items-center justify-center rounded-[5px] bg-emerald-500 px-1 font-mono text-2xs font-bold text-black tabular-nums">
                      {readyIdeasCount}
                    </span>
                  ) : openIdeasCount > 0 ? (
                    <span className="absolute top-1.5 right-4 h-2 w-2 rounded-full bg-amber-400" />
                  ) : null}
                </button>
                )}

                <button
                  type="button"
                  onClick={() => handleSelectView('goals')}
                  aria-label={tc('navGoals')}
                  className={`relative flex min-h-[50px] min-w-0 flex-col items-center justify-center gap-0.5 rounded-xl py-1.5 text-2xs font-medium transition ${
                    view === 'goals' ? 'neu-active lb-text-accent' : 'lb-text-muted'
                  }`}
                >
                  <CheckSquare className="h-5 w-5 shrink-0" />
                  <span className="truncate">{tc('navGoals')}</span>
                </button>

                <button
                  type="button"
                  onClick={() => handleSelectView('library')}
                  aria-label={tc('navLibrary')}
                  className={`relative flex min-h-[50px] min-w-0 flex-col items-center justify-center gap-0.5 rounded-xl py-1.5 text-2xs font-medium transition ${
                    view === 'library' ? 'neu-active lb-text-accent' : 'lb-text-muted'
                  }`}
                >
                  <LayoutGrid className="h-5 w-5 shrink-0" />
                  <span className="truncate">{tc('navLibrary')}</span>
                </button>
              </div>
            ) : (
              <div className="mx-auto grid max-w-md grid-cols-5 gap-1">
                {devMobileDockItems.map((item) => {
                  const Icon = item.icon;
                  const active = view === item.id;
                  return (
                    <button
                      key={item.id}
                      type="button"
                      onClick={() => handleSelectView(item.id)}
                      className={`relative flex min-h-[48px] min-w-0 flex-col items-center justify-center gap-0.5 rounded-xl py-1.5 text-2xs font-medium transition ${
                        active ? 'neu-active lb-text-accent' : 'lb-text-muted'
                      }`}
                    >
                      <Icon className="h-4 w-4 shrink-0" />
                      <span className="truncate">{item.label}</span>
                      {item.badge !== undefined && (
                        <span className="absolute top-0.5 right-2 flex h-4 min-w-4 items-center justify-center rounded-[5px] bg-amber-500 px-1 font-mono text-2xs font-bold text-black tabular-nums">
                          {item.badge}
                        </span>
                      )}
                    </button>
                  );
                })}
              </div>
            )}
          </nav>
        )}
      </div>

      {/* Live Operations & Agents Isle (docked on xl:, drawer < xl) */}
      <OperationsIsle
        open={opsIsleOpen}
        approvals={approvals}
        tasks={tasks}
        crons={crons}
        slots={slots}
        threads={threads}
        onClose={() => setOpsIsle(false)}
        onRefresh={() => void refreshDomains(['approvals', 'tasks', 'crons', 'swarms'])}
        onOpenSwarm={(swarmId, projectId, nodeKey, inspectorTab) => {
          handleOpenSwarmInHub(swarmId, projectId, nodeKey, inspectorTab);
          closeOpsIfNarrow();
        }}
        onQuickNewSwarm={() => {
          handleQuickNewSwarm();
          closeOpsIfNarrow();
        }}
        onOpenThread={(tid) => {
          handleSelectThread(tid);
          closeOpsIfNarrow();
        }}
        onOpenSession={(projectId, source, sessionId) => {
          handleSelectExternalSession(projectId, source, sessionId);
          closeOpsIfNarrow();
        }}
        onOpenProject={(pid) => {
          handleSelectProject(pid);
          closeOpsIfNarrow();
        }}
        onOpenPool={() => {
          handleSelectView(isSimple ? 'health' : 'pool');
          closeOpsIfNarrow();
        }}
      />

      {/* Companion Behavioral Learnings Sheet */}
      <LearningsSheet
        open={learningsOpen}
        learnings={learnings}
        onClose={() => setLearningsOpen(false)}
        onRefresh={() => void refreshDomains(['learnings', 'companion'])}
      />

      {/* Notes vault FTS5 slide-over drawer (Dev mode) */}
      {!isSimple && (
        <MemoryDrawer
          open={memoryOpen}
          onClose={() => setMemoryOpen(false)}
          onInsertSnippet={(text) => {
            setInjectedSnippet({ id: Date.now(), text });
            setView('chat');
          }}
        />
      )}

      {/* Native <dialog> Command Palette (⌘K — Companion & Dev) */}
      <CommandPalette
        open={paletteOpen}
        uiMode={uiMode}
        onClose={() => setPaletteOpen(false)}
        projects={projects}
        threads={threads}
        externalSessions={extSessions}
        onSelectView={handleSelectView}
        onNewThread={handleNewBlankChat}
        onSelectThread={handleSelectThread}
        onSelectProject={(pid) => handleSelectProject(pid)}
        onSelectExternalSession={handleSelectExternalSession}
        onOpenMemory={() => setMemoryOpen(true)}
        onToggleOpsIsle={toggleOpsIsle}
        onOpenLearnings={() => setLearningsOpen(true)}
        onPulseNow={signalsConfigured ? () => void handlePulseNow() : undefined}
        showIdeas={showIdeas}
        onRefresh={() => void loadAll()}
      />
    </div>
    </MascotHubProvider>
  );
}

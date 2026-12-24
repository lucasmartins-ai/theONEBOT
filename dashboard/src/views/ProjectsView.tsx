import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import {
  ArrowLeft,
  ArrowUp,
  ChevronRight,
  FileCode2,
  FolderGit2,
  GitBranch,
  MessageSquare,
  MessageSquarePlus,
  Play,
  Plus,
  RefreshCw,
  Search,
  Sparkles,
  Terminal,
  Wrench,
  X,
} from 'lucide-react';
import {
  api,
  type ActiveExternalTurn,
  type CompletedExternalTurn,
  type ExternalMessage,
  type ExternalSession,
  type ExternalSource,
  type ExternalTranscript,
  type LedgerEvent,
  type ProjectInfo,
  type TaskDiff,
  type TaskItem,
} from '../api/client';
import { MarkdownMessage } from '../components/MarkdownMessage';
import { Fellow } from '../components/Fellow';
import { MascotHub, MascotLine } from '../components/MascotHub';
import { archetypeForSource, type Mood } from '../mascot/crew';
import { MicButton } from '../components/MicButton';
import { common } from '../i18n/messages/common';
import { projectsMsg } from '../i18n/messages/projects';
import { getLocale, translate, useT } from '../i18n';
import { AgentWatch, eyeStateFor, formatElapsed, headlineFor } from '../components/AgentWatch';
import { LiveReply } from '../live/LiveReply';
import { ToNewest } from '../live/ToNewest';
import { useLiveTurns, type LiveTurn } from '../live/liveTurns';
import { useStickToBottom } from '../live/useStickToBottom';
import {
  type UiMode,
} from '../utils/uiMode';

interface QueuedSend {
  id: string;
  projectId: string;
  source: ExternalSource;
  /** null = the "new conversation" pane of `source`. */
  sessionId: string | null;
  text: string;
  /**
   * The turn this message waits for. `null` = free to go; `'pending'` = the turn
   * ahead is still being launched (its task id arrives with the POST answer).
   * The message only goes out after that turn ends DONE; it then inherits the
   * session that turn ran in (a new conversation, or a Desktop chat moved to CLI).
   */
  afterTaskId: string | null;
  /** Turn-sync generation when `afterTaskId` was set; used to spot a lost turn. */
  syncAt: number;
  /** Parked: never sent on its own. Set when the turn ahead failed or was stopped. */
  paused?: string | null;
  /** Its POST is in flight: if the page dies now, the outcome is unknown. */
  inFlight?: boolean;
}

// Per tab (sessionStorage): survives reloads and leaving the Projects section, while
// two tabs can never both send, or overwrite, the same queue.
const QUEUE_STORAGE_KEY = 'theonebot_send_queue_v1';

function loadQueue(): QueuedSend[] {
  try {
    const raw = sessionStorage.getItem(QUEUE_STORAGE_KEY);
    const parsed: unknown = raw ? JSON.parse(raw) : [];
    if (!Array.isArray(parsed)) return [];
    return parsed
      .filter(
        (it): it is QueuedSend =>
          it && typeof it.id === 'string' && typeof it.text === 'string' && typeof it.projectId === 'string',
      )
      // A launch that was in flight when the page closed has an unknown outcome: park it.
      .map((it) =>
        it.inFlight
          ? {
              ...it,
              inFlight: false,
              afterTaskId: null,
              paused: translate(projectsMsg, 'queueUnknownSent'),
            }
          : it.afterTaskId === 'pending'
            ? { ...it, afterTaskId: null, paused: translate(projectsMsg, 'queuePrevUnconfirmed') }
            : { ...it, syncAt: 0 },
      );
  } catch {
    return [];
  }
}

const sameTarget = (
  a: { projectId: string; source: string; sessionId: string | null },
  b: { projectId: string; source: string; sessionId: string | null },
) => a.projectId === b.projectId && a.source === b.source && a.sessionId === b.sessionId;

interface ProjectsViewProps {
  projects: ProjectInfo[];
  activeProjectId: string | null;
  tasks: TaskItem[];
  externalSessions: ExternalSession[];
  selectedSession: { source: string; sessionId: string } | null;
  draftSource: ExternalSource;
  liveEventVersion: number;
  uiMode?: UiMode;
  listResetTick?: number;
  onSelectProject: (projectId: string | null) => void;
  onSelectSession: (session: { source: string; sessionId: string } | null) => void;
  onChangeDraftSource: (source: ExternalSource) => void;
  onStartProjectChat: (project: ProjectInfo) => void;
  onOpenProjectTerminal: (project: ProjectInfo) => void;
  onRefresh: () => void;
}

const STATUS_STYLE: Record<string, string> = {
  DONE: 'lb-badge-ok',
  RUNNING: 'lb-badge-accent',
  WAITING_APPROVAL: 'lb-badge-warn',
  SUSPENDED_QUOTA: 'lb-badge-warn',
  FAILED: 'lb-badge-err',
  CANCELLED: 'lb-badge-neutral',
  QUEUED: 'lb-badge-neutral',
};

interface TrackedRun {
  taskId: string;
  projectId: string;
  source: ExternalSource;
  originSessionId: string | null;
  userText: string;
}
/** The turn sent from here, kept while another screen is open: a new conversation has no other link to it yet. */
let runInProgress: TrackedRun | null = null;

const SOURCE_META: Record<
  string,
  { label: string; short: string; badge: string; dot: string; subtitle: string | { key: 'subtitleClaude' | 'subtitleExternal' } }
> = {
  'claude-code': {
    label: 'Claude Code',
    short: 'Claude',
    badge: 'border-[color:var(--lb-accent)]/35 bg-[color:var(--lb-accent)]/14 text-[color:var(--lb-gold-hi)]',
    dot: 'bg-[color:var(--lb-accent)]',
    subtitle: { key: 'subtitleClaude' },
  },
  antigravity: {
    label: 'Antigravity',
    short: 'Antigravity',
    badge: 'border-emerald-500/35 bg-emerald-500/14 text-emerald-300',
    dot: 'bg-emerald-400',
    subtitle: 'Gemini 4 Neon High',
  },
  'codex-cli': {
    label: 'Codex CLI',
    short: 'Codex',
    badge: 'border-sky-500/35 bg-sky-500/14 text-sky-300',
    dot: 'bg-sky-400',
    subtitle: 'OpenAI',
  },
  'grok-build': {
    label: 'Grok Build',
    short: 'Grok',
    badge: 'border-violet-500/35 bg-violet-500/14 text-violet-300',
    dot: 'bg-violet-400',
    subtitle: 'xAI Grok 4.7',
  },
};

function getSourceMeta(source: string) {
  return (
    SOURCE_META[source] ?? {
      label: source,
      short: source,
      badge: 'border-[var(--lb-border-strong)] bg-[var(--lb-surface-hi)] text-[var(--lb-text-muted)]',
      dot: 'bg-[var(--lb-text-dim)]',
      subtitle: { key: 'subtitleExternal' },
    }
  );
}

function fmtAgo(epochSecs?: number): string {
  if (!epochSecs) return '-';
  const diff = Math.max(0, Math.floor(Date.now() / 1000) - epochSecs);
  if (diff < 60) return `${diff}s`;
  if (diff < 3600) return `${Math.floor(diff / 60)}m`;
  if (diff < 86400) return `${Math.floor(diff / 3600)}h`;
  return `${Math.floor(diff / 86400)}d`;
}

function fmtIsoShort(iso?: string | null): string {
  if (!iso) return '';
  try {
    return new Date(iso).toLocaleTimeString(getLocale(), { hour: '2-digit', minute: '2-digit' });
  } catch {
    return '';
  }
}

export function ProjectsView({
  projects,
  activeProjectId,
  tasks,
  externalSessions,
  selectedSession,
  draftSource,
  liveEventVersion,
  uiMode = 'advanced',
  listResetTick = 0,
  onSelectProject,
  onSelectSession,
  onChangeDraftSource,
  onStartProjectChat,
  onOpenProjectTerminal,
  onRefresh,
}: ProjectsViewProps) {
  const t = useT(projectsMsg);
  const tc = useT(common);
  const isSimple = uiMode === 'simple';

  const activeProject = useMemo(
    () => projects.find((p) => p.project_id === activeProjectId) ?? null,
    [projects, activeProjectId],
  );

  // Overview filters
  const [overviewSearch, setOverviewSearch] = useState('');
  const [overviewSource, setOverviewSource] = useState<'all' | ExternalSource | 'configured'>('all');

  // Single-project state
  const [subTab, setSubTab] = useState<'conversations' | 'tasks' | 'diffs'>('conversations');
  const [sessionFilter, setSessionFilter] = useState<'all' | ExternalSource>('all');
  const [sessionSearch, setSessionSearch] = useState('');
  const [projectSessions, setProjectSessions] = useState<ExternalSession[]>([]);
  const [loadingSessions, setLoadingSessions] = useState(false);

  // Live conversation transcript & detached background runner
  const [transcript, setTranscript] = useState<ExternalTranscript | null>(null);
  const [loadingTranscript, setLoadingTranscript] = useState(false);
  const [transcriptError, setTranscriptError] = useState<string | null>(null);
  const [draftMsg, setDraftMsg] = useState('');
  // Every POST in flight, one entry per launch: a queue send in one conversation
  // and a manual send in another can overlap without erasing each other.
  const [submitting, setSubmitting] = useState<
    { id: string; projectId: string; source: ExternalSource; sessionId: string | null }[]
  >([]);
  // Turns the daemon accepted from this tab, kept until they show up finished (or
  // are lost), so a conversation stays busy even while it is not on screen.
  const [launchedTurns, setLaunchedTurns] = useState<
    { taskId: string; projectId: string; source: ExternalSource; sessionId: string | null; syncAt: number }[]
  >([]);
  const [pendingUserMsg, setPendingUserMsg] = useState<string | null>(null);
  const [sendError, setSendError] = useState<string | null>(null);
  const [mobileShowChat, setMobileShowChat] = useState(false);
  const [activeTurns, setActiveTurns] = useState<ActiveExternalTurn[]>([]);
  const [recentTurns, setRecentTurns] = useState<CompletedExternalTurn[]>([]);
  const [trackedRun, setTrackedRun] = useState<TrackedRun | null>(runInProgress);
  useEffect(() => {
    runInProgress = trackedRun;
  }, [trackedRun]);
  const [cancellingTaskId, setCancellingTaskId] = useState<string | null>(null);
  const [turnsSyncVersion, setTurnsSyncVersion] = useState(0);
  // Messages typed while a turn runs. They wait here and go out one by one, in
  // order, as soon as the pane is free, so the composer never locks.
  // Persisted so leaving the Projects section or reloading never drops a message.
  const [sendQueue, setSendQueue] = useState<QueuedSend[]>(loadQueue);
  useEffect(() => {
    try {
      if (sendQueue.length === 0) sessionStorage.removeItem(QUEUE_STORAGE_KEY);
      else sessionStorage.setItem(QUEUE_STORAGE_KEY, JSON.stringify(sendQueue));
    } catch {
      // Storage full or blocked: the in-memory queue still works for this visit.
    }
  }, [sendQueue]);
  const dispatchingRef = useRef(false);
  // The pane on screen (project + source + session), read by async turn callbacks.
  const paneOnScreenRef = useRef<{ projectId: string; source: ExternalSource; sessionId: string | null } | null>(
    null,
  );

  // Worktree task launcher state
  const [objective, setObjective] = useState('');
  const [mergeGate, setMergeGate] = useState(true);
  const [launching, setLaunching] = useState(false);
  const [launchError, setLaunchError] = useState<string | null>(null);
  const [selectedTaskId, setSelectedTaskId] = useState<string | null>(null);
  const [taskEvents, setTaskEvents] = useState<LedgerEvent[]>([]);
  const [selectedDiffId, setSelectedDiffId] = useState<string | null>(null);
  const [diff, setDiff] = useState<TaskDiff | null>(null);
  const [loadingDiff, setLoadingDiff] = useState(false);
  const [busyId, setBusyId] = useState<string | null>(null);

  const activeProjectIdRef = useRef<string | null>(activeProjectId);
  activeProjectIdRef.current = activeProjectId;
  const draftSourceRef = useRef<ExternalSource>(draftSource);
  draftSourceRef.current = draftSource;
  const externalSessionsRef = useRef<ExternalSession[]>(externalSessions);
  externalSessionsRef.current = externalSessions;
  const mountedRef = useRef(true);
  const syncReqRef = useRef(0);
  const trackedLaunchedAtSyncRef = useRef(0);
  const prevActiveIdsRef = useRef<Set<string>>(new Set());
  const handledFinishedIdsRef = useRef<Set<string>>(new Set());
  const turns = useLiveTurns();
  const { scrollRef, contentRef, away, toBottom } = useStickToBottom(
    selectedSession ? `${selectedSession.source}:${selectedSession.sessionId}` : activeProjectId,
  );
  const composerRef = useRef<HTMLTextAreaElement | null>(null);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  const projectTasks = useMemo(
    () => (activeProject ? tasks.filter((t) => t.project_id === activeProject.project_id) : []),
    [tasks, activeProject],
  );

  const projectWorktrees = useMemo(
    () => projectTasks.filter((t) => Boolean(t.worktree_path || t.branch_name)),
    [projectTasks],
  );

  // Reset per-project UI state on project switch
  useEffect(() => {
    setSubTab('conversations');
    setSessionFilter('all');
    setSessionSearch('');
    setObjective('');
    setSelectedTaskId(null);
    setSelectedDiffId(null);
    setTaskEvents([]);
    setDiff(null);
    setLaunchError(null);
    setSendError(null);
    setTranscript(null);
    setTranscriptError(null);
    setPendingUserMsg(null);
    setTrackedRun((prev) => (prev && prev.projectId === activeProjectId ? prev : null));
    setMobileShowChat(Boolean(selectedSession));
  }, [activeProjectId]);

  useEffect(() => {
    if (isSimple) {
      setSubTab('conversations');
      setSessionFilter('all');
      setOverviewSource('all');
    }
  }, [isSimple]);

  useEffect(() => {
    if (listResetTick > 0) {
      setSubTab('conversations');
      setMobileShowChat(false);
    }
  }, [listResetTick]);

  useEffect(() => {
    if (selectedSession) {
      setSubTab('conversations');
      setMobileShowChat(true);
    }
  }, [selectedSession?.source, selectedSession?.sessionId]);

  // Fetch full project sessions list directly from backend (not limited to global top-N)
  const loadProjectSessions = useCallback(async (pid: string) => {
    setLoadingSessions(true);
    try {
      const r = await api.projectSessions(pid, undefined, 150);
      if (activeProjectIdRef.current === pid) {
        setProjectSessions(r.sessions);
      }
    } catch {
      if (activeProjectIdRef.current === pid) {
        setProjectSessions(externalSessionsRef.current.filter((s) => s.project_id === pid));
      }
    } finally {
      if (activeProjectIdRef.current === pid) {
        setLoadingSessions(false);
      }
    }
  }, []);

  useEffect(() => {
    if (!activeProjectId) {
      setProjectSessions([]);
      return;
    }
    void loadProjectSessions(activeProjectId);
  }, [activeProjectId, liveEventVersion, loadProjectSessions]);

  const transcriptReqRef = useRef(0);
  const selectedSessionRef = useRef(selectedSession);
  selectedSessionRef.current = selectedSession;

  // Load full transcript whenever a session is selected
  const loadTranscript = useCallback(async (source: string, sessionId: string) => {
    const reqId = ++transcriptReqRef.current;
    setLoadingTranscript(true);
    setTranscriptError(null);
    const isCurrent = () =>
      reqId === transcriptReqRef.current &&
      selectedSessionRef.current?.source === source &&
      selectedSessionRef.current?.sessionId === sessionId;
    try {
      const res = await api.externalSessionMessages(source, sessionId);
      if (!isCurrent()) return;
      setTranscript((prev) => {
        if (
          res.messages.length === 0 &&
          prev &&
          prev.source === source &&
          prev.session_id === sessionId &&
          prev.messages.length > 0
        ) {
          return { ...res, messages: prev.messages };
        }
        return res;
      });
    } catch (err) {
      if (!isCurrent()) return;
      setTranscript((prev) =>
        prev && prev.source === source && prev.session_id === sessionId ? prev : null,
      );
      setTranscriptError(err instanceof Error ? err.message : String(err));
    } finally {
      if (isCurrent()) {
        setLoadingTranscript(false);
      }
    }
  }, []);

  useEffect(() => {
    if (!selectedSession) {
      transcriptReqRef.current += 1;
      setTranscript(null);
      setTranscriptError(null);
      setLoadingTranscript(false);
      return;
    }
    void loadTranscript(selectedSession.source, selectedSession.sessionId);
  }, [selectedSession?.source, selectedSession?.sessionId, loadTranscript]);

  // Sync active/recent background external turns (survives iPhone sleep, app switch, reconnects)
  const syncExternalTurns = useCallback(async () => {
    const reqId = ++syncReqRef.current;
    try {
      const r = await api.activeExternalTurns();
      if (!mountedRef.current || syncReqRef.current !== reqId) return;
      setActiveTurns(r.active);
      setRecentTurns(r.recent);
      setTurnsSyncVersion(reqId);
    } catch {
      // Ignore transient poll errors while offline; SSE reconnect will retry.
    }
  }, []);

  useEffect(() => {
    void syncExternalTurns();
  }, [activeProjectId, liveEventVersion, syncExternalTurns]);

  useEffect(() => {
    const queueWaiting = sendQueue.some((it) => it.afterTaskId !== null && !it.paused);
    if (activeTurns.length === 0 && !trackedRun && !queueWaiting) return;
    const pollId = window.setInterval(() => {
      void syncExternalTurns();
    }, 1000);
    return () => window.clearInterval(pollId);
  }, [activeTurns.length, trackedRun, syncExternalTurns, sendQueue]);

  // Reconcile completed/failed background turns (both locally launched and remote-reconnected)
  useEffect(() => {
    const prevIds = prevActiveIdsRef.current;
    const currentActiveIds = new Set(activeTurns.map((t) => t.task_id));
    prevActiveIdsRef.current = currentActiveIds;

    // 1. Handle explicitly tracked run launched from this composer
    if (trackedRun && !currentActiveIds.has(trackedRun.taskId)) {
      const done = recentTurns.find((r) => r.task_id === trackedRun.taskId);
      if (done && !handledFinishedIdsRef.current.has(done.task_id)) {
        handledFinishedIdsRef.current.add(done.task_id);
        const pid = trackedRun.projectId;
        const targetSource = trackedRun.source;
        const targetSid = trackedRun.originSessionId;
        const userText = trackedRun.userText;
        setTrackedRun(null);
        setPendingUserMsg(null);

        if (done.status === 'DONE') {
          const returnedSid = done.session_id || targetSid;
          const newUserTurn: ExternalMessage = {
            role: 'user',
            content: userText,
            timestamp: new Date().toISOString(),
            tools: [],
          };
          const newAssistantTurn: ExternalMessage = {
            role: 'assistant',
            content: done.reply || translate(projectsMsg, 'emptyReply'),
            timestamp: new Date().toISOString(),
            model: targetSource,
            tools: [],
          };
          if (activeProjectIdRef.current === pid) {
            const curSel = selectedSessionRef.current;
            const stillOnOrigin =
              (curSel === null && targetSid === null && draftSourceRef.current === targetSource) ||
              (curSel !== null &&
                curSel.source === targetSource &&
                (curSel.sessionId === targetSid || curSel.sessionId === returnedSid));
            if (stillOnOrigin) {
              setTranscriptError(null);
              setTranscript((prev) => {
                if (prev && returnedSid && prev.session_id === returnedSid) {
                  return {
                    ...prev,
                    messages: [...prev.messages, newUserTurn, newAssistantTurn],
                  };
                }
                return {
                  source: targetSource,
                  session_id: returnedSid || '',
                  project_id: pid,
                  repo_path: activeProject?.repo_path || '',
                  title: userText.slice(0, 80),
                  messages: [newUserTurn, newAssistantTurn],
                  truncated: false,
                };
              });
              if (returnedSid && returnedSid !== targetSid) {
                onSelectSession({ source: targetSource, sessionId: returnedSid });
              } else if (returnedSid) {
                void loadTranscript(targetSource, returnedSid);
              }
            }
            void loadProjectSessions(pid);
          }
          onRefresh();
        } else {
          // Messages queued behind this turn are parked by the queue resolver, not here.
          if (activeProjectIdRef.current === pid) {
            setSendError(done.error || translate(projectsMsg, 'sessionEnded', { status: done.status }));
            // Keep both: the text that failed and whatever was typed since.
            setDraftMsg((cur) => (cur.trim().length === 0 ? userText : `${userText}\n\n${cur}`));
          }
          onRefresh();
        }
      } else if (!done && turnsSyncVersion > trackedLaunchedAtSyncRef.current) {
        // Daemon restarted or >40 turns elapsed while offline: unlock composer and reload.
        const pid = trackedRun.projectId;
        const targetSource = trackedRun.source;
        const targetSid = trackedRun.originSessionId;
        setTrackedRun(null);
        setPendingUserMsg(null);
        if (activeProjectIdRef.current === pid) {
          void loadProjectSessions(pid);
          if (targetSid) void loadTranscript(targetSource, targetSid);
          setSendError(translate(projectsMsg, 'connectionReloaded'));
        }
        onRefresh();
      }
    }

    // 2. If ANY background turn for the currently open session just completed remotely, reload transcript
    for (const prevId of prevIds) {
      if (currentActiveIds.has(prevId)) continue;
      const done = recentTurns.find((r) => r.task_id === prevId);
      if (!done || handledFinishedIdsRef.current.has(done.task_id)) continue;
      handledFinishedIdsRef.current.add(done.task_id);
      if (activeProjectIdRef.current === done.project_id) {
        void loadProjectSessions(done.project_id);
        const curSel = selectedSessionRef.current;
        if (
          curSel &&
          curSel.source === done.source &&
          (curSel.sessionId === done.session_id || curSel.sessionId === done.handed_off_from)
        ) {
          if (done.session_id && done.session_id !== curSel.sessionId) {
            onSelectSession({ source: done.source, sessionId: done.session_id });
          } else if (done.session_id) {
            void loadTranscript(done.source, done.session_id);
          }
        }
      }
      onRefresh();
    }
  }, [
    activeTurns,
    recentTurns,
    trackedRun,
    turnsSyncVersion,
    activeProject?.repo_path,
    loadProjectSessions,
    loadTranscript,
    onRefresh,
    onSelectSession,
  ]);

  const activeRunForPane = useMemo(() => {
    if (!activeProject) return null;
    if (trackedRun && trackedRun.projectId === activeProject.project_id) {
      const byId = activeTurns.find((t) => t.task_id === trackedRun.taskId);
      if (byId) {
        const matchesSelection =
          (selectedSession === null &&
            trackedRun.originSessionId === null &&
            trackedRun.source === draftSource) ||
          (selectedSession !== null &&
            selectedSession.source === trackedRun.source &&
            (selectedSession.sessionId === trackedRun.originSessionId ||
              (Boolean(byId.session_id) && selectedSession.sessionId === byId.session_id)));
        if (matchesSelection) return byId;
      }
    }
    if (selectedSession) {
      return (
        activeTurns.find(
          (t) =>
            t.project_id === activeProject.project_id &&
            t.source === selectedSession.source &&
            (t.session_id === selectedSession.sessionId ||
              t.handed_off_from === selectedSession.sessionId),
        ) ?? null
      );
    }
    return (
      activeTurns.find(
        (t) =>
          t.project_id === activeProject.project_id &&
          t.source === draftSource &&
          (!t.session_id ||
            (!t.handed_off_from &&
              !projectSessions.some(
                (s) => s.source === t.source && s.session_id === t.session_id,
              ))),
      ) ?? null
    );
  }, [activeProject, activeTurns, trackedRun, selectedSession, draftSource, projectSessions]);

  const trackedMatchesPane =
    Boolean(trackedRun) &&
    activeProject?.project_id === trackedRun?.projectId &&
    ((selectedSession === null &&
      trackedRun?.originSessionId === null &&
      trackedRun?.source === draftSource) ||
      (selectedSession !== null &&
        selectedSession.source === trackedRun?.source &&
        selectedSession.sessionId === trackedRun?.originSessionId));

  const submittingMatchesPane = submitting.some(
    (st) =>
      activeProject?.project_id === st.projectId &&
      ((selectedSession === null && st.sessionId === null && st.source === draftSource) ||
        (selectedSession !== null &&
          selectedSession.source === st.source &&
          selectedSession.sessionId === st.sessionId)),
  );

  const showPendingInPane = Boolean(pendingUserMsg) && (trackedMatchesPane || submittingMatchesPane);
  const paneCancelTaskId =
    activeRunForPane?.task_id ?? (trackedMatchesPane ? trackedRun?.taskId ?? null : null);

  const sendingMsg = submittingMatchesPane || Boolean(activeRunForPane) || trackedMatchesPane;

  // Brief "Pronto / Falhou" in the watch panel after the pane's run ends, so the
  // finish is seen instead of the panel just vanishing.
  const [finishFlash, setFinishFlash] = useState<{
    taskId: string;
    ok: boolean;
    cancelled: boolean;
    seconds: number;
    steps: number;
    source: string;
    error?: string | null;
  } | null>(null);
  const lastPaneRunRef = useRef<ActiveExternalTurn | null>(null);
  useEffect(() => {
    if (activeRunForPane) {
      lastPaneRunRef.current = activeRunForPane;
      return;
    }
    const last = lastPaneRunRef.current;
    if (!last) return;
    // The pane moved to another project or conversation: that run's finish is not news here.
    const sel = selectedSessionRef.current;
    const fin = recentTurns.find((r) => r.task_id === last.task_id);
    const movedAway =
      activeProjectIdRef.current !== last.project_id ||
      (sel !== null &&
        (sel.source !== last.source ||
          ![last.session_id, last.handed_off_from, fin?.session_id].includes(sel.sessionId)));
    if (movedAway) {
      lastPaneRunRef.current = null;
      return;
    }
    if (!fin) return;
    lastPaneRunRef.current = null;
    setFinishFlash({
      taskId: fin.task_id,
      ok: fin.status === 'DONE',
      cancelled: fin.status === 'CANCELLED',
      seconds: Math.max(0, fin.finished_at - last.started_at),
      steps: (last.steps?.length ?? 0) + (last.steps_dropped ?? 0),
      source: last.source,
      error: fin.error,
    });
  }, [activeRunForPane, recentTurns, activeProjectId, selectedSession]);
  useEffect(() => {
    if (!finishFlash) return;
    const id = window.setTimeout(() => setFinishFlash(null), finishFlash.ok ? 4000 : 9000);
    return () => window.clearTimeout(id);
  }, [finishFlash]);

  // Auto-resize composer textarea
  useEffect(() => {
    const el = composerRef.current;
    if (!el) return;
    el.style.height = 'auto';
    el.style.height = `${Math.min(el.scrollHeight, 150)}px`;
  }, [draftMsg]);

  // Task events
  useEffect(() => {
    if (!selectedTaskId) {
      setTaskEvents([]);
      return;
    }
    let alive = true;
    api
      .taskEvents(selectedTaskId)
      .then((r) => {
        if (alive) setTaskEvents(r.events);
      })
      .catch(() => {});
    return () => {
      alive = false;
    };
  }, [selectedTaskId, liveEventVersion]);

  // Worktree diffs
  useEffect(() => {
    if (subTab !== 'diffs') return;
    if (!selectedDiffId && projectWorktrees.length > 0) {
      setSelectedDiffId(projectWorktrees[0].task_id);
      return;
    }
    if (!selectedDiffId) {
      setDiff(null);
      return;
    }
    let alive = true;
    setLoadingDiff(true);
    api
      .taskDiff(selectedDiffId)
      .then((d) => {
        if (alive) setDiff(d);
      })
      .catch(() => {
        if (alive) setDiff(null);
      })
      .finally(() => {
        if (alive) setLoadingDiff(false);
      });
    return () => {
      alive = false;
    };
  }, [subTab, selectedDiffId, projectWorktrees.length]);

  const openNew = () => {
    onSelectSession(null);
    setTranscript(null);
  };

  const paneTarget = (): { projectId: string; source: ExternalSource; sessionId: string | null } | null =>
    activeProject
      ? {
          projectId: activeProject.project_id,
          source: selectedSession
            ? (selectedSession.source as ExternalSource)
            : isSimple
              ? 'claude-code'
              : draftSource,
          sessionId: selectedSession?.sessionId ?? null,
        }
      : null;

  const curTarget = paneTarget();
  paneOnScreenRef.current = curTarget;
  // The final reply can reach the transcript a moment before the run leaves the
  // active list; hide the live preview then so the answer never shows twice.
  const lastMsg = transcript?.messages[transcript.messages.length - 1];
  // The event stream carries the text as it is written; the polled copy covers for it.
  const liveFrame = activeRunForPane ? turns[activeRunForPane.task_id] : undefined;
  const polledText = activeRunForPane?.partial_reply ?? '';
  const paneTurn: LiveTurn | null = activeRunForPane
    ? (liveFrame ??
      (polledText.trim()
        ? {
            taskId: activeRunForPane.task_id,
            threadId: null,
            source: activeRunForPane.source,
            text: polledText,
            notes: [],
            clipped: false,
            phase: 'writing',
            textAt: activeRunForPane.updated_at * 1000,
            endedAt: null,
            expired: false,
          }
        : null))
    : null;
  // The transcript already has the message this run is answering.
  const promptLanded = Boolean(
    activeRunForPane &&
      transcript?.messages.some(
        (m) =>
          m.role === 'user' &&
          m.timestamp &&
          // Whole seconds on one side, and the CLI writes it a moment after the launch.
          Date.parse(m.timestamp) >= (activeRunForPane.started_at - 2) * 1000,
      ),
  );
  const paneUserMsg = 
    (showPendingInPane ? pendingUserMsg : null) ||
    (trackedMatchesPane ? trackedRun?.userText : null) ||
    activeRunForPane?.prompt_snippet;
  const liveTail = (paneTurn?.text ?? '').trim().slice(-80);
  const finalReplyLanded = Boolean(
    activeRunForPane &&
      liveTail &&
      lastMsg?.role === 'assistant' &&
      lastMsg.timestamp &&
      Date.parse(lastMsg.timestamp) >= activeRunForPane.started_at * 1000 &&
      // Only the message that already holds what is streaming counts; an earlier
      // tool-step message from the same turn must not hide the live text.
      lastMsg.content.trim().endsWith(liveTail),
  );
  const paneQueue = curTarget ? sendQueue.filter((it) => sameTarget(it, curTarget)) : [];

  /**
   * Starts one turn on `target`. Composer sends clear the draft and show the
   * optimistic bubble; queue sends (`queueId`) never touch the draft, leave the item
   * in the queue until the daemon accepts it, and park it if the POST fails.
   * Items waiting behind on the same target are chained to the new turn.
   */
  const launchSend = async (
    text: string,
    target: { projectId: string; source: ExternalSource; sessionId: string | null },
    queueId: string | null,
  ) => {
    const { projectId: pid, source: targetSource, sessionId: targetSid } = target;
    const onScreen = (() => {
      const cur = paneOnScreenRef.current;
      return cur !== null && sameTarget(cur, target);
    })();
    setSendQueue((q) =>
      q.map((it) =>
        it.id === queueId
          ? { ...it, inFlight: true }
          : sameTarget(it, target) && !it.paused && it.afterTaskId === null
            ? { ...it, afterTaskId: 'pending' }
            : it,
      ),
    );
    const submitId = `s-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`;
    setSubmitting((cur) => [...cur, { id: submitId, ...target }]);
    if (onScreen) {
      setSendError(null);
      setTranscriptError(null);
      setPendingUserMsg(text);
      toBottom('smooth');
    }
    if (!queueId) setDraftMsg('');

    try {
      const queued = await api.sendExternalSessionAsync({
        source: targetSource,
        project_id: pid,
        session_id: targetSid,
        message: text,
      });
      const syncAt = syncReqRef.current;
      setLaunchedTurns((cur) => [...cur, { taskId: queued.task_id, ...target, syncAt }]);
      setSendQueue((q) =>
        q
          .filter((it) => it.id !== queueId)
          .map((it) =>
            sameTarget(it, target) && it.afterTaskId === 'pending'
              ? { ...it, afterTaskId: queued.task_id, syncAt }
              : it,
          ),
      );
      const stillOnScreen = paneOnScreenRef.current !== null && sameTarget(paneOnScreenRef.current, target);
      if (stillOnScreen) {
        trackedLaunchedAtSyncRef.current = syncAt;
        setTrackedRun({
          taskId: queued.task_id,
          projectId: pid,
          source: targetSource,
          originSessionId: targetSid,
          userText: text,
        });
      } else {
        setPendingUserMsg(null);
      }
      void syncExternalTurns();
      onRefresh();
    } catch (err) {
      setPendingUserMsg(null);
      const msg = err instanceof Error ? err.message : String(err);
      setSendQueue((q) =>
        q.map((it) => {
          if (it.id === queueId)
            return { ...it, inFlight: false, afterTaskId: null, paused: translate(projectsMsg, 'sendFailed', { msg }) };
          if (sameTarget(it, target) && it.afterTaskId === 'pending')
            return { ...it, afterTaskId: null, paused: translate(projectsMsg, 'prevNotSent') };
          return it;
        }),
      );
      const cur = paneOnScreenRef.current;
      if (cur !== null && sameTarget(cur, target)) {
        setSendError(msg);
        if (!queueId) setDraftMsg((d) => (d.trim().length === 0 ? text : d));
      }
    } finally {
      // Only clear our own marker: other launches may be in flight.
      setSubmitting((cur) => cur.filter((st) => st.id !== submitId));
    }
  };

  /** True when `turn` (an active external turn) runs in the conversation `t`. */
  const turnRunsIn = (
    a: ActiveExternalTurn,
    t: { projectId: string; source: string; sessionId: string | null },
  ): boolean => {
    if (a.project_id !== t.projectId || a.source !== t.source) return false;
    if (t.sessionId !== null) return a.session_id === t.sessionId || a.handed_off_from === t.sessionId;
    // "New conversation" pane: any turn here that has not settled into a listed session yet.
    if (!a.session_id) return true;
    return (
      t.projectId === activeProjectIdRef.current &&
      !a.handed_off_from &&
      !projectSessions.some((ps) => ps.source === a.source && ps.session_id === a.session_id)
    );
  };

  /** What a message for `t` must wait for right now: a launch in flight, a turn, or nothing. */
  const dependencyFor = (t: { projectId: string; source: ExternalSource; sessionId: string | null }): string | null => {
    if (submitting.some((st) => sameTarget(st, t))) return 'pending';
    const finished = new Set(recentTurns.map((r) => r.task_id));
    const launched = [...launchedTurns].reverse().find((l) => sameTarget(l, t) && !finished.has(l.taskId));
    if (launched) return launched.taskId;
    const running = activeTurns.find((a) => turnRunsIn(a, t));
    if (running) return running.task_id;
    if (
      trackedRun &&
      trackedRun.projectId === t.projectId &&
      trackedRun.source === t.source &&
      trackedRun.originSessionId === t.sessionId
    )
      return trackedRun.taskId;
    return null;
  };

  const handleSendSessionMessage = async (raw: string) => {
    const text = raw.trim();
    const target = paneTarget();
    if (!target || !text) return;
    const dep = dependencyFor(target);
    // Busy, or older messages still waiting here: queue it instead of blocking the composer.
    const waitingAhead = paneQueue.some((it) => !it.paused);
    if (sendingMsg || waitingAhead || dep !== null) {
      const afterTaskId = dep;
      setSendQueue((q) => [
        ...q,
        {
          id: `q-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`,
          ...target,
          text,
          afterTaskId,
          syncAt: syncReqRef.current,
        },
      ]);
      setDraftMsg('');
      setSendError(null);
      return;
    }
    await launchSend(text, target, null);
  };

  // Resolve what each queued message waits for: release it after a DONE turn
  // (adopting that turn's session), park it after a failed/stopped/lost turn.
  useEffect(() => {
    if (turnsSyncVersion === 0) return;
    const activeIds = new Set(activeTurns.map((t) => t.task_id));
    setSendQueue((q) => {
      let changed = false;
      const next = q.map((it) => {
        if (!it.afterTaskId || it.afterTaskId === 'pending' || activeIds.has(it.afterTaskId)) return it;
        const fin = recentTurns.find((r) => r.task_id === it.afterTaskId);
        if (fin) {
          changed = true;
          if (fin.status === 'DONE') {
            return { ...it, afterTaskId: null, sessionId: fin.session_id || it.sessionId };
          }
          return {
            ...it,
            afterTaskId: null,
            paused:
              fin.status === 'CANCELLED'
                ? translate(projectsMsg, 'prevStopped')
                : translate(projectsMsg, 'prevFailed'),
          };
        }
        if (turnsSyncVersion >= it.syncAt + 2) {
          changed = true;
          return { ...it, afterTaskId: null, paused: translate(projectsMsg, 'prevLost') };
        }
        return it;
      });
      return changed ? next : q;
    });
    setLaunchedTurns((cur) => {
      const finished = new Set(recentTurns.map((r) => r.task_id));
      const keep = cur.filter(
        (l) => !finished.has(l.taskId) && (activeIds.has(l.taskId) || turnsSyncVersion < l.syncAt + 2),
      );
      return keep.length === cur.length ? cur : keep;
    });
  }, [activeTurns, recentTurns, turnsSyncVersion]);

  // Send released messages, one launch at a time, the oldest of each conversation
  // first, only when that conversation has no turn running.
  const launchSendRef = useRef(launchSend);
  launchSendRef.current = launchSend;
  useEffect(() => {
    if (turnsSyncVersion === 0 || dispatchingRef.current || submitting.length > 0) return;
    const finished = new Set(recentTurns.map((r) => r.task_id));
    const busy = (t: QueuedSend) =>
      activeTurns.some((a) => turnRunsIn(a, t)) ||
      launchedTurns.some((l) => sameTarget(l, t) && !finished.has(l.taskId)) ||
      (trackedRun !== null &&
        trackedRun.projectId === t.projectId &&
        trackedRun.source === t.source &&
        trackedRun.originSessionId === t.sessionId);
    const seen: QueuedSend[] = [];
    let pick: QueuedSend | null = null;
    for (const it of sendQueue) {
      if (it.paused) continue;
      if (seen.some((o) => sameTarget(o, it))) continue;
      seen.push(it);
      if (it.afterTaskId === null && !busy(it)) {
        pick = it;
        break;
      }
    }
    if (!pick) return;
    const item = pick;
    dispatchingRef.current = true;
    void launchSendRef
      .current(item.text, { projectId: item.projectId, source: item.source, sessionId: item.sessionId }, item.id)
      .finally(() => {
        dispatchingRef.current = false;
      });
  }, [sendQueue, activeTurns, recentTurns, launchedTurns, trackedRun, submitting, turnsSyncVersion, projectSessions]);

  const handleCancelActiveTurn = async (taskId: string) => {
    setCancellingTaskId(taskId);
    try {
      await api.cancelTask(taskId);
      void syncExternalTurns();
      onRefresh();
    } catch (err) {
      setSendError(
        err instanceof Error
          ? translate(projectsMsg, 'cancelFailedMsg', { msg: err.message })
          : translate(projectsMsg, 'cancelFailed'),
      );
    } finally {
      setCancellingTaskId((cur) => (cur === taskId ? null : cur));
    }
  };

  const handleComposerKeyDown = (e: React.KeyboardEvent<HTMLTextAreaElement>) => {
    if (e.nativeEvent.isComposing || e.keyCode === 229) return;
    const isCoarsePointer =
      typeof window !== 'undefined' && window.matchMedia('(pointer: coarse)').matches;
    if (e.key === 'Enter' && !e.shiftKey && !isCoarsePointer) {
      e.preventDefault();
      void handleSendSessionMessage(draftMsg);
    }
  };

  const handleLaunch = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!activeProject || !objective.trim() || launching) return;
    const launchedProjectId = activeProject.project_id;
    setLaunching(true);
    setLaunchError(null);
    try {
      const res = await api.launchCodeTask(launchedProjectId, objective.trim(), mergeGate);
      if (activeProjectIdRef.current === launchedProjectId) {
        setObjective('');
        setSubTab('tasks');
        setSelectedTaskId(res.task_id);
      }
      onRefresh();
    } catch (err) {
      if (activeProjectIdRef.current === launchedProjectId) {
        setLaunchError(err instanceof Error ? err.message : String(err));
      }
    } finally {
      setLaunching(false);
    }
  };

  const handleCancel = async (taskId: string) => {
    setBusyId(taskId);
    try {
      await api.cancelTask(taskId);
      onRefresh();
    } finally {
      setBusyId(null);
    }
  };

  // Filtered projects for overview
  const overviewProjects = useMemo(() => {
    const q = overviewSearch.trim().toLowerCase();
    return projects.filter((p) => {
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

  const filteredProjectSessions = useMemo(() => {
    const q = sessionSearch.trim().toLowerCase();
    return projectSessions.filter((s) => {
      if (!isSimple && sessionFilter !== 'all' && s.source !== sessionFilter) return false;
      if (!q) return true;
      return (
        s.title.toLowerCase().includes(q) ||
        s.session_id.toLowerCase().includes(q) ||
        s.source.toLowerCase().includes(q)
      );
    });
  }, [projectSessions, sessionFilter, sessionSearch, isSimple]);

  // =========================================================================
  // ALL PROJECTS OVERVIEW (Simple list OR full Dev list)
  // =========================================================================
  if (!activeProject) {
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
                {isSimple
                  ? t('titleSimple')
                  : t('titleDev')}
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

          {/* Filters (Dev mode only) */}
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

          {overviewProjects.length === 0 ? (
            <div className="neu-panel rounded-2xl p-8 text-center">
              <FolderGit2 className="mx-auto h-8 w-8 lb-text-accent opacity-75" />
              <p className="mt-3 text-sm font-medium">{t('noProjects')}</p>
              <p className="mt-1 text-xs lb-text-muted">
                {isSimple
                  ? t('emptySimple')
                  : t('emptyDev')}
              </p>
            </div>
          ) : (
            <div className="grid grid-cols-1 gap-3.5 sm:grid-cols-2 lg:grid-cols-3">
              {overviewProjects.map((p) => {
                const pTasks = tasks.filter((t) => t.project_id === p.project_id);
                const activeCount = pTasks.filter(
                  (t) => !['DONE', 'FAILED', 'CANCELLED'].includes(t.status),
                ).length;
                const claudeCnt = p.counts?.claude ?? 0;
                const agyCnt = p.counts?.antigravity ?? 0;
                const codexCnt = p.counts?.codex ?? 0;
                const grokCnt = p.counts?.grok ?? 0;
                const totalSessions =
                  p.counts?.total ?? claudeCnt + agyCnt + codexCnt + grokCnt;
                return (
                  <button
                    key={p.project_id}
                    type="button"
                    onClick={() => onSelectProject(p.project_id)}
                    className="neu-card group flex min-h-[120px] flex-col justify-between rounded-2xl p-4 text-left transition hover:border-[color:var(--lb-accent)]/35"
                  >
                    <div>
                      <div className="flex items-start justify-between gap-2">
                        <div className="neu-well flex h-10 w-10 items-center justify-center rounded-xl lb-text-accent">
                          <FolderGit2 className="h-5 w-5" />
                        </div>
                        <div className="flex items-center gap-1.5 font-mono text-2xs lb-text-dim">
                          {p.last_activity_at ? <span>{t('ago', { when: fmtAgo(p.last_activity_at) })}</span> : null}
                          <ChevronRight className="h-4 w-4 lb-text-dim transition group-hover:translate-x-0.5 group-hover:text-[color:var(--lb-accent)]" />
                        </div>
                      </div>
                      <div className="mt-3 flex items-center gap-2">
                        <h2 className="truncate text-base font-semibold">
                          {p.name || p.project_id}
                        </h2>
                        {!isSimple && p.is_git_repo && (
                          <span className="shrink-0 font-mono text-2xs lb-text-dim">
                            git
                          </span>
                        )}
                      </div>
                      <p
                        className={`mt-0.5 text-xs lb-text-muted ${
                          isSimple ? 'line-clamp-2' : 'truncate font-mono text-2xs lb-text-dim'
                        }`}
                      >
                        {isSimple
                          ? t('projectFallback')
                          : p.repo_path}
                      </p>
                    </div>

                    {isSimple ? (
                      <div className="mt-4 flex flex-wrap items-center gap-x-4 gap-y-1 text-xs tabular-nums">
                        <span className="font-medium lb-text-accent">
                          {t('conversationCount', { n: totalSessions })}
                        </span>
                        {activeCount > 0 && (
                          <span className="lb-tag lb-badge-ok">
                            {t('inProgress', { n: activeCount })}
                          </span>
                        )}
                      </div>
                    ) : (
                      <div className="mt-4 flex flex-wrap items-center gap-x-4 gap-y-1 font-mono text-2xs tabular-nums">
                        {claudeCnt > 0 && (
                          <span className="text-[color:var(--lb-gold-hi)]">
                            Claude · {claudeCnt}
                          </span>
                        )}
                        {agyCnt > 0 && (
                          <span className="text-emerald-300">
                            Agy · {agyCnt}
                          </span>
                        )}
                        {codexCnt > 0 && (
                          <span className="text-sky-300">
                            Codex · {codexCnt}
                          </span>
                        )}
                        {grokCnt > 0 && (
                          <span className="text-violet-300">
                            Grok · {grokCnt}
                          </span>
                        )}
                        {activeCount > 0 && (
                          <span className="text-emerald-200">
                            {t('activeCount', { n: activeCount })}
                          </span>
                        )}
                        {claudeCnt === 0 && agyCnt === 0 && codexCnt === 0 && grokCnt === 0 && (
                          <span className="text-[var(--lb-text-dim)]">
                            {t('taskCount', { n: pTasks.length })}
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

  // =========================================================================
  // FOCUSED SINGLE PROJECT WORKSPACE (Simple view OR Dev split)
  // =========================================================================
  const selectedTask = projectTasks.find((t) => t.task_id === selectedTaskId) ?? null;
  const activeSourceId = selectedSession ? selectedSession.source : isSimple ? 'claude-code' : draftSource;
  const activeMeta = getSourceMeta(activeSourceId);
  const activeFellow = archetypeForSource(activeSourceId);
  const activeSessionObj = selectedSession
    ? projectSessions.find(
        (s) => s.source === selectedSession.source && s.session_id === selectedSession.sessionId,
      ) ?? null
    : null;
  const friendlyProjectName = activeProject.name || activeProject.project_id;
  const watchRun = activeRunForPane;
  const watchPending = !watchRun && showPendingInPane;
  const watchFlash = !watchRun && !watchPending ? finishFlash : null;
  const watchVisible = Boolean(watchRun || watchPending || watchFlash);
  // The composer always renders at the same tree position (only the wrapper class and the
  // head above it change), so typing, focus and an active mic recording survive a run start/end.
  const worker = (mood: Mood, source: string = activeSourceId): ReactNode => (
    <MascotHub size={60} side="above" face={<Fellow archetype={archetypeForSource(source)} mood={mood} size={60} />} />
  );
  const renderWatch = (composer: ReactNode): ReactNode => (
    <div className={watchVisible ? 'lb-watch-panel' : undefined}>
      {watchHead()}
      {composer}
    </div>
  );
  function watchHead(): ReactNode {
    if (!watchVisible) return null;
    const panel = (body: ReactNode) => body;
    if (watchRun) {
      // Older daemons only report `last_tool`; show it as a single step.
      const steps =
        watchRun.steps ??
        (watchRun.last_tool ? [{ tool: watchRun.last_tool, target: null, at_ms: watchRun.updated_at * 1000 }] : []);
      const srcShort = getSourceMeta(watchRun.source).short;
      const writing =
        paneTurn?.phase === 'writing' && !finalReplyLanded && paneTurn.textAt >= (steps.at(-1)?.at_ms ?? 0);
      const stage = writing ? 'responding' : watchRun.stage;
      return panel(
        <AgentWatch
          state={writing ? 'writing' : eyeStateFor(stage, steps.length > 0)}
          face={worker(writing || steps.length > 0 ? 'working' : 'thinking', watchRun.source)}
          headline={headlineFor(stage, steps.at(-1))}
          startedAtSec={watchRun.started_at}
          subline={`${srcShort} · ${friendlyProjectName}`}
          steps={steps}
          stepsDropped={watchRun.steps_dropped ?? 0}
          queuedCount={paneQueue.length}
          onStop={paneCancelTaskId ? () => void handleCancelActiveTurn(paneCancelTaskId) : undefined}
          stopping={cancellingTaskId === paneCancelTaskId}
        />,
      );
    }
    if (watchPending) {
      return panel(
        <AgentWatch
          state="thinking"
          face={worker('thinking')}
          headline={t('starting')}
          subline={t('runsOnMac', { source: activeMeta.short, project: friendlyProjectName })}
          queuedCount={paneQueue.length}
          onStop={paneCancelTaskId ? () => void handleCancelActiveTurn(paneCancelTaskId) : undefined}
          stopping={cancellingTaskId === paneCancelTaskId}
        />,
      );
    }
    const f = watchFlash!;
    return panel(
      <AgentWatch
        state={f.ok ? 'done' : f.cancelled ? 'idle' : 'error'}
        face={worker(f.ok ? 'done' : f.cancelled ? 'idle' : 'error', f.source)}
        headline={f.ok ? t('done') : f.cancelled ? t('stopped') : t('failed')}
        elapsedLabel={t('elapsedIn', { time: formatElapsed(f.seconds) })}
        subline={`${getSourceMeta(f.source).short} · ${t('stepCount', { n: f.steps })}`}
        tail={!f.ok && !f.cancelled ? f.error : null}
      />,
    );
  }
  const friendlyProjectSubtitle = isSimple
    ? t('syncedConversations')
    : activeProject.repo_path;

  return (
    <div className="flex h-full w-full min-w-0 flex-col overflow-hidden">
      {/* Compact Header Bar */}
      <div className="lb-header-surface w-full shrink-0 border-b px-3 py-2.5 sm:px-5">
        <div className="flex w-full min-w-0 flex-col gap-2 sm:flex-row sm:flex-wrap sm:items-center sm:justify-between">
          <div className="flex w-full min-w-0 items-center justify-between gap-2.5 sm:w-auto sm:min-w-[12rem] sm:flex-1 sm:justify-start">
            <div className="flex min-w-0 items-center gap-2.5">
              <button
                type="button"
                onClick={() => {
                  onSelectSession(null);
                  onSelectProject(null);
                }}
                aria-label={t('backToAll')}
                className={`neu-btn flex shrink-0 items-center justify-center rounded-xl lb-text-muted ${
                  isSimple ? 'h-10 w-10' : 'h-8 w-8'
                }`}
              >
                <ArrowLeft className="h-4 w-4" />
              </button>

              <div className="min-w-0">
                <div className="flex items-center gap-2">
                  <h1 className="truncate text-sm font-bold sm:text-base">{friendlyProjectName}</h1>
                  {!isSimple && activeProject.is_git_repo && (
                    <span className="hidden font-mono text-2xs lb-text-muted sm:inline">
                      git
                    </span>
                  )}
                </div>
                <p
                  className={`truncate ${
                    isSimple ? 'text-xs lb-text-muted' : 'font-mono text-2xs lb-text-dim'
                  }`}
                >
                  {friendlyProjectSubtitle}
                </p>
              </div>
            </div>

            {isSimple && (
              <button
                type="button"
                onClick={() => {
                  openNew();
                  setSubTab('conversations');
                  setMobileShowChat(true);
                }}
                className="neu-btn-gold inline-flex min-h-[40px] pointer-coarse:min-h-[44px] shrink-0 items-center gap-1.5 rounded-xl px-3.5 py-1.5 text-xs font-semibold sm:hidden"
              >
                <Plus className="h-4 w-4" />
                <span>{t('newShort')}</span>
              </button>
            )}
          </div>

          {/* Sub-tabs + Actions */}
          <div className="flex max-w-full flex-wrap items-center gap-1.5">
            {!isSimple && (
              <div className="neu-well inline-flex max-w-full gap-0.5 overflow-x-auto rounded-xl p-0.5 font-mono text-2xs [overscroll-behavior-x:contain]">
                <button
                  type="button"
                  onClick={() => setSubTab('conversations')}
                  className={`inline-flex shrink-0 items-center gap-1 rounded-lg px-2 py-1 transition sm:px-2.5 ${
                    subTab === 'conversations'
                      ? 'neu-active lb-text-accent'
                      : 'lb-text-muted'
                  }`}
                >
                  <MessageSquare className="h-3 w-3" />
                  {t('tabConversations')}
                </button>
                <button
                  type="button"
                  onClick={() => setSubTab('tasks')}
                  className={`shrink-0 rounded-lg px-2 py-1 transition sm:px-2.5 ${
                    subTab === 'tasks' ? 'neu-active lb-text-accent' : 'lb-text-muted'
                  }`}
                >
                  Worktrees
                </button>
                <button
                  type="button"
                  onClick={() => setSubTab('diffs')}
                  className={`shrink-0 rounded-lg px-2 py-1 transition sm:px-2.5 ${
                    subTab === 'diffs' ? 'neu-active lb-text-accent' : 'lb-text-muted'
                  }`}
                >
                  Diffs{projectWorktrees.length > 0 ? ` · ${projectWorktrees.length}` : ''}
                </button>
              </div>
            )}

            <button
              type="button"
              onClick={() => {
                openNew();
                setSubTab('conversations');
                setMobileShowChat(true);
              }}
              className={`neu-btn-gold items-center gap-1.5 rounded-xl text-xs font-semibold ${
                isSimple
                  ? 'hidden min-h-[40px] px-3.5 py-1.5 sm:inline-flex'
                  : 'inline-flex px-2.5 py-1.5'
              }`}
            >
              <Plus className="h-3.5 w-3.5" />
              <span className={isSimple ? '' : 'hidden sm:inline'}>
                {isSimple ? t('newConversation') : t('newShort')}
              </span>
            </button>
            {!isSimple && (
              <button
                type="button"
                onClick={() => onOpenProjectTerminal(activeProject)}
                title={t('openTerminalTitle')}
                aria-label={t('projectTerminal')}
                className="inline-flex h-8 pointer-coarse:h-11 w-8 pointer-coarse:w-11 items-center justify-center rounded-lg lb-text-muted transition hover:bg-[var(--lb-surface-hi)]"
              >
                <Terminal className="h-4 w-4" />
              </button>
            )}
            {!isSimple && (
              <button
                type="button"
                onClick={() => onStartProjectChat(activeProject)}
                title={t('openThread')}
                aria-label={t('openThread')}
                className="hidden h-8 pointer-coarse:h-11 w-8 pointer-coarse:w-11 items-center justify-center rounded-lg lb-text-muted transition hover:bg-[var(--lb-surface-hi)] lg:inline-flex"
              >
                <MessageSquarePlus className="h-4 w-4" />
              </button>
            )}
          </div>
        </div>
      </div>

      {/* =================================================================== */}
      {/* TAB 1: CONVERSATIONS SPLIT VIEW (unified history) */}
      {/* =================================================================== */}
      {subTab === 'conversations' && (
        <div className="flex min-h-0 w-full min-w-0 flex-1 overflow-hidden">
          {/* LEFT PANE: Project Conversations List */}
          <aside
            className={`lb-sidebar-surface flex h-full w-full min-w-0 flex-col overflow-hidden border-r lg:w-80 lg:shrink-0 ${
              mobileShowChat ? 'hidden lg:flex' : 'flex'
            }`}
          >
            <div className="space-y-2 border-b border-[var(--lb-border)] p-3">
              <div className="flex items-center gap-1.5">
                {!isSimple && (
                  <select
                    value={sessionFilter}
                    onChange={(e) => setSessionFilter(e.target.value as typeof sessionFilter)}
                    aria-label={t('filterByEngine')}
                    className="neu-well shrink-0 rounded-lg px-2 py-1.5 text-xs lb-text-muted focus:outline-none"
                  >
                    {(
                      [
                        ['all', t('all')],
                        ['claude-code', 'Claude'],
                        ['antigravity', 'Antigravity'],
                        ['codex-cli', 'Codex'],
                        ['grok-build', 'Grok'],
                      ] as const
                    )
                      .map(([key, label]) => {
                        const n =
                          key === 'all'
                            ? projectSessions.length
                            : projectSessions.filter((x) => x.source === key).length;
                        return [key, label, n] as const;
                      })
                      .filter(([key, , n]) => key === 'all' || n > 0 || sessionFilter === key)
                      .map(([key, label, n]) => (
                        <option key={key} value={key}>
                          {label} · {n}
                        </option>
                      ))}
                  </select>
                )}
                <div className="relative flex-1">
                  <Search
                    className={`pointer-events-none absolute left-2.5 h-3.5 w-3.5 lb-text-dim ${
                      isSimple ? 'top-3' : 'top-2'
                    }`}
                  />
                  <input
                    value={sessionSearch}
                    onChange={(e) => setSessionSearch(e.target.value)}
                    placeholder={t('searchConversations')}
                    className={`neu-well w-full rounded-lg pr-2.5 pl-8 focus:border-[color:var(--lb-accent)]/40 focus:outline-none ${
                      isSimple
                        ? 'min-h-[40px] py-2 text-[16px] sm:text-xs'
                        : 'py-1.5 text-xs'
                    }`}
                  />
                </div>
                <button
                  type="button"
                  onClick={() => void loadProjectSessions(activeProject.project_id)}
                  title={t('reloadSessions')}
                  aria-label={t('reloadConversations')}
                  className={`neu-btn flex shrink-0 items-center justify-center rounded-lg lb-text-muted ${
                    isSimple ? 'h-10 w-10' : 'h-8 w-8'
                  }`}
                >
                  <RefreshCw className={`h-3.5 w-3.5 ${loadingSessions ? 'animate-spin' : ''}`} />
                </button>
              </div>
            </div>

            <div className="lb-scroll-y flex-1 space-y-1.5 p-2.5">
              {loadingSessions && projectSessions.length === 0 ? (
                <div className="space-y-2 p-2">
                  <div className="neu-well h-14 animate-pulse rounded-xl" />
                  <div className="neu-well h-14 animate-pulse rounded-xl" />
                  <div className="neu-well h-14 animate-pulse rounded-xl" />
                </div>
              ) : filteredProjectSessions.length === 0 ? (
                <div className="neu-well rounded-xl p-5 text-center">
                  <p className="text-xs lb-text-muted">
                    {t('noConversationsFilter')}
                  </p>
                  <button
                    type="button"
                    onClick={() => {
                      openNew();
                      setMobileShowChat(true);
                    }}
                    className="neu-btn-gold mt-3 inline-flex min-h-[40px] pointer-coarse:min-h-[44px] items-center gap-1 rounded-lg px-3.5 py-2 text-xs font-semibold"
                  >
                    <Plus className="h-3.5 w-3.5" />
                    {t('startNewConversation')}
                  </button>
                </div>
              ) : (
                filteredProjectSessions.map((s) => {
                  const isSelected =
                    selectedSession?.source === s.source &&
                    selectedSession?.sessionId === s.session_id;
                  const isRunning = activeTurns.some(
                    (t) =>
                      t.project_id === activeProject.project_id &&
                      t.source === s.source &&
                      (t.session_id === s.session_id || t.handed_off_from === s.session_id),
                  );
                  const meta = getSourceMeta(s.source);
                  return (
                    <button
                      key={`${s.source}:${s.session_id}`}
                      type="button"
                      onClick={() => {
                        onSelectSession({ source: s.source, sessionId: s.session_id });
                        setMobileShowChat(true);
                      }}
                      className={`relative block w-full rounded-lg text-left transition ${
                        isSimple ? 'min-h-[56px] px-3 py-2.5' : 'px-2.5 py-2'
                      } ${isSelected ? 'bg-[var(--lb-surface-hi)]' : 'hover:bg-[var(--lb-surface-hi)]'}`}
                    >
                      {isSelected && (
                        <span aria-hidden="true" className="absolute inset-y-2 left-0 w-[2px] rounded-full bg-[color:var(--lb-accent)]" />
                      )}
                      <p
                        className={`line-clamp-2 leading-snug ${isSelected ? 'lb-text' : 'lb-text-muted'} ${
                          isSimple ? 'text-sm' : 'text-[13px]'
                        }`}
                      >
                        {s.title}
                      </p>
                      <div className="mt-1 flex items-center gap-1.5 text-2xs lb-text-dim">
                        <span
                          aria-hidden="true"
                          className={`h-1.5 w-1.5 shrink-0 rounded-full ${isRunning ? 'animate-pulse bg-[color:var(--lb-accent)]' : meta.dot}`}
                        />
                        <span>{isRunning ? t('working', { name: meta.short }) : meta.short}</span>
                        {!isSimple && s.source === 'antigravity' && s.resumable === false && <span>· Desktop</span>}
                        <span className="ml-auto tabular-nums">{fmtAgo(s.updated_at)}</span>
                      </div>
                    </button>
                  );
                })
              )}
            </div>
          </aside>

          {/* RIGHT PANE: Conversation Transcript + Native Resume Composer */}
          <section
            className={`flex min-w-0 flex-1 flex-col overflow-hidden ${
              mobileShowChat ? 'flex' : 'hidden lg:flex'
            }`}
          >
            {/* Conversation Sub-header */}
            <div className="lb-header-surface flex shrink-0 items-center justify-between gap-2 border-b px-3 py-2 sm:px-5">
              <div className="flex min-w-0 items-center gap-2">
                <button
                  type="button"
                  onClick={() => setMobileShowChat(false)}
                  className={`neu-btn inline-flex items-center gap-1 rounded-lg px-2.5 font-mono text-2xs lb-text-accent lg:hidden ${
                    isSimple ? 'min-h-[38px] py-1.5' : 'py-1'
                  }`}
                >
                  <ArrowLeft className="h-3.5 w-3.5" />
                  {t('list')}
                </button>
                <span
                  className={`lb-tag shrink-0 ${activeMeta.badge}`}
                >
                  {isSimple ? activeMeta.short : activeMeta.label}
                </span>
                <p className="truncate text-xs font-medium sm:text-sm">
                  {selectedSession
                    ? transcript?.title || activeSessionObj?.title || selectedSession.sessionId
                    : t('newConversationIn', { project: friendlyProjectName })}
                </p>
              </div>

              {selectedSession && (
                <div className="flex shrink-0 items-center gap-1.5">
                  {!isSimple && (
                    <span className="hidden font-mono text-2xs lb-text-dim sm:inline">
                      {selectedSession.sessionId.slice(0, 10)}
                    </span>
                  )}
                  <button
                    type="button"
                    onClick={() =>
                      void loadTranscript(selectedSession.source, selectedSession.sessionId)
                    }
                    title={t('refreshHistory')}
                    aria-label={t('refreshHistory')}
                    className={`neu-btn flex items-center justify-center rounded-lg lb-text-muted ${
                      isSimple ? 'h-9 w-9' : 'h-7 w-7'
                    }`}
                  >
                    <RefreshCw className={`h-3.5 w-3.5 ${loadingTranscript ? 'animate-spin' : ''}`} />
                  </button>
                </div>
              )}
            </div>

            {/* Message Stream or New Session Picker */}
            <div ref={scrollRef} className="lb-scroll-y min-w-0 flex-1 px-3 py-4 sm:px-6">
              <div ref={contentRef} className="mx-auto flex w-full min-w-0 max-w-3xl flex-col">
                {!selectedSession && !sendingMsg && !transcript?.messages.length ? (
                  <div data-welcome className="my-auto py-6 text-center">
                    {isSimple && <Fellow archetype={archetypeForSource('claude-code')} size={96} className="mx-auto" />}
                    <h2 className="text-lg font-bold">{friendlyProjectName}</h2>
                    <p className="mt-1 text-xs lb-text-muted">
                      {isSimple
                        ? t('pickSimple')
                        : t('pickDev')}
                    </p>

                    {/* Engine Selector (Dev mode only; Simple mode defaults to Claude) */}
                    {!isSimple && (
                      <div className="mt-5 grid gap-2 [grid-template-columns:repeat(auto-fit,minmax(min(100%,250px),1fr))]">
                        {(['claude-code', 'antigravity', 'codex-cli', 'grok-build'] as const).map(
                          (src) => {
                            const meta = SOURCE_META[src];
                            const chosen = draftSource === src;
                            return (
                              <button
                                key={src}
                                type="button"
                                onClick={() => onChangeDraftSource(src)}
                                aria-pressed={chosen}
                                className={`flex items-center gap-3 rounded-xl px-3 py-2 text-left transition ${
                                  chosen
                                    ? 'neu-active border-[color:var(--lb-accent)]/50'
                                    : 'neu-card hover:border-[var(--lb-border)]'
                                }`}
                              >
                                <Fellow archetype={archetypeForSource(src)} size={36} className="shrink-0" />
                                <span className="min-w-0">
                                  <span className="block text-sm font-semibold">{meta.label}</span>
                                  <span className="block truncate text-xs lb-text-muted">
                                    {typeof meta.subtitle === 'string' ? meta.subtitle : t(meta.subtitle.key)}
                                  </span>
                                </span>
                              </button>
                            );
                          },
                        )}
                      </div>
                    )}

                    {/* Quick Prompts */}
                    <div className="mt-4 grid gap-2 [grid-template-columns:repeat(auto-fit,minmax(min(100%,250px),1fr))]">
                      {(isSimple
                        ? [
                            t('promptSimple1'),
                            t('promptSimple2'),
                          ]
                        : [
                            t('promptDev1'),
                            t('promptDev2'),
                          ]
                      ).map((prompt) => (
                        <button
                          key={prompt}
                          type="button"
                          onClick={() => void handleSendSessionMessage(prompt)}
                          className="neu-card min-h-[52px] rounded-xl p-3.5 text-left text-sm leading-snug transition hover:border-[color:var(--lb-accent)]/35 sm:text-xs"
                        >
                          {prompt}
                        </button>
                      ))}
                    </div>
                  </div>
                ) : loadingTranscript && !transcript ? (
                  <div className="space-y-4 py-8">
                    <div className="neu-card ml-auto h-14 w-2/3 animate-pulse rounded-2xl" />
                    <div className="neu-well h-28 w-5/6 animate-pulse rounded-2xl" />
                  </div>
                ) : transcriptError ? (
                  <div className="neu-well rounded-2xl p-6 text-center">
                    <p className="font-mono text-xs text-rose-400">{transcriptError}</p>
                    <p className="mt-2 text-xs lb-text-muted">
                      {t('transcriptHint')}
                    </p>
                  </div>
                ) : (
                  <div className="space-y-4 pb-4">
                    {transcript?.truncated && (
                      <p className="neu-well rounded-xl px-3 py-2 text-center font-mono text-2xs lb-text-muted">
                        {t('showingLast', { n: transcript.messages.length })}
                      </p>
                    )}

                    {(transcript?.messages ?? []).length === 0 &&
                    !sendingMsg ? (
                      <p className="py-10 text-center text-xs lb-text-dim">
                        {t('noTextMessages')}
                      </p>
                    ) : (
                      (transcript?.messages ?? []).map((m, idx) => {
                        const isUser = m.role === 'user';
                        return (
                          <article
                            key={`${idx}-${m.role}`}
                            className={`flex gap-3 ${isUser ? 'justify-end' : 'justify-start'}`}
                          >
                            {!isUser && (
                              <div className="mt-0.5 flex h-8 w-8 shrink-0 items-center justify-center">
                                <Fellow archetype={activeFellow} size={32} />
                              </div>
                            )}
                            <div
                              className={`min-w-0 ${
                                isUser
                                  ? 'neu-card max-w-[88%] rounded-2xl rounded-tr-md px-4 py-3 sm:max-w-[78%]'
                                  : 'min-w-0 flex-1 overflow-hidden'
                              }`}
                            >
                              {!isUser && (
                                <div className="mb-1 flex flex-wrap items-center gap-1.5 font-mono text-2xs">
                                  <span className="font-semibold lb-text-accent">
                                    {isSimple ? activeMeta.short : activeMeta.label}
                                  </span>
                                  {!isSimple && m.model && (
                                    <span className="inline-flex items-center gap-1 lb-text-muted">
                                      <Sparkles className="h-2.5 w-2.5 lb-text-accent" />
                                      {m.model}
                                    </span>
                                  )}
                                  {!isSimple && m.tools.length > 0 && (
                                    <span className="lb-text-dim">
                                      tools: {m.tools.slice(0, 4).join(', ')}
                                      {m.tools.length > 4 ? ` +${m.tools.length - 4}` : ''}
                                    </span>
                                  )}
                                  {m.timestamp && (
                                    <span className="lb-text-dim tabular-nums">
                                      {fmtIsoShort(m.timestamp)}
                                    </span>
                                  )}
                                </div>
                              )}
                              {isUser ? (
                                <>
                                  <p className="whitespace-pre-wrap break-words text-[14px] leading-relaxed">
                                    {m.content}
                                  </p>
                                  {m.timestamp && (
                                    <div className="mt-1 text-right font-mono text-2xs lb-text-dim tabular-nums">
                                      {fmtIsoShort(m.timestamp)}
                                    </div>
                                  )}
                                </>
                              ) : (
                                <div className="lb-reply neu-well rounded-2xl px-4 py-3">
                                  {m.content ? (
                                    <MarkdownMessage content={m.content} />
                                  ) : (
                                    <p className="font-mono text-xs lb-text-muted">
                                      {isSimple
                                        ? t('ranInternalSteps')
                                        : t('ranTools', { tools: m.tools.join(', ') })}
                                    </p>
                                  )}
                                </div>
                              )}
                            </div>
                          </article>
                        );
                      })
                    )}

                    {paneUserMsg && !promptLanded && (
                      <article className="flex justify-end">
                        <div className="neu-card max-w-[86%] rounded-2xl rounded-tr-md px-4 py-3 opacity-90 sm:max-w-[76%]">
                          <p className="whitespace-pre-wrap break-words [overflow-wrap:anywhere] text-[14px] leading-relaxed">
                            {paneUserMsg}
                          </p>
                        </div>
                      </article>
                    )}
                    {paneTurn && !finalReplyLanded && (
                      <LiveReply
                        key={paneTurn.taskId}
                        turn={paneTurn}
                        avatar={
                          <div className="mt-0.5 flex h-8 w-8 shrink-0 items-center justify-center">
                            <Fellow archetype={activeFellow} mood="working" size={32} />
                          </div>
                        }
                        header={
                          <div className="mb-1 flex items-center gap-1.5 font-mono text-2xs">
                            <span className="font-semibold lb-text-accent">
                              {isSimple ? activeMeta.short : activeMeta.label}
                            </span>
                            <span className="lb-text-dim">{t('writing')}</span>
                          </div>
                        }
                        bodyClassName="lb-reply neu-well rounded-2xl px-4 py-3"
                      />
                    )}
                  </div>
                )}
              </div>
            </div>

            <ToNewest show={away} onClick={() => toBottom('smooth')} />

            {/* Native Resume / New Session Composer */}
            <div className="lb-header-surface w-full shrink-0 border-t px-3 pt-2.5 pb-2.5 sm:px-6 sm:pb-3">
              <div className="mx-auto w-full max-w-3xl">
                {sendError && (
                  <div className="lb-badge-err mb-2 rounded-xl border px-3 py-2 text-xs">
                    {sendError}
                  </div>
                )}
                {paneQueue.length > 0 && (
                  <ol aria-label={t('queuedMessages')} className="lb-queue mb-2 space-y-1.5">
                    {paneQueue.map((q, i) => (
                      <li key={q.id} className="lb-queue-item" data-paused={q.paused ? 'true' : undefined}>
                        <div className="min-w-0 flex-1">
                          <p className="m-0 line-clamp-2 whitespace-pre-wrap break-words text-[13px] leading-snug lb-text">
                            {q.text}
                          </p>
                          <p className="m-0 mt-0.5 text-2xs leading-4 lb-text-dim">
                            {q.inFlight
                              ? t('sending')
                              : q.paused
                              ? q.paused
                              : i === 0
                                ? t('queuedNext')
                                : t('queuedPos', { n: i + 1 })}
                          </p>
                        </div>
                        <div className="flex shrink-0 items-center gap-1">
                          {q.paused && (
                            <button
                              type="button"
                              className="lb-watch-chip"
                              onClick={() =>
                                {
                                  // Resumed while something still runs here: wait for it like a fresh message.
                                  const dep = dependencyFor(q);
                                  setSendQueue((cur) =>
                                    cur.map((it) =>
                                      it.id === q.id
                                        ? { ...it, paused: null, afterTaskId: dep, syncAt: syncReqRef.current }
                                        : it,
                                    ),
                                  );
                                }
                              }
                            >
                              {t('send')}
                            </button>
                          )}
                          <button
                            type="button"
                            className="lb-watch-chip"
                            disabled={q.inFlight}
                            title={t('backToField')}
                            onClick={() => {
                              setSendQueue((cur) => cur.filter((it) => it.id !== q.id));
                              setDraftMsg((d) => (d.trim() ? `${q.text}\n\n${d}` : q.text));
                              composerRef.current?.focus();
                            }}
                          >
                            {tc('edit')}
                          </button>
                          <button
                            type="button"
                            onClick={() => setSendQueue((cur) => cur.filter((it) => it.id !== q.id))}
                            disabled={q.inFlight}
                            aria-label={t('removeFromQueue')}
                            title={t('removeFromQueue')}
                            className="lb-watch-chip lb-watch-stop !px-1.5"
                          >
                            <X className="h-3.5 w-3.5" />
                          </button>
                        </div>
                      </li>
                    ))}
                  </ol>
                )}
                {renderWatch(
                <form
                  onSubmit={(e) => {
                    e.preventDefault();
                    void handleSendSessionMessage(draftMsg);
                  }}
                  className={watchVisible ? 'px-2 pb-2 pt-2.5' : 'neu-composer rounded-2xl p-2'}
                >
                  {!watchVisible && <MascotLine here={activeProject.project_id} />}
                  <div className="flex items-start gap-1">
                  {!watchVisible && (
                    <MascotHub size={44} side="above" face={<Fellow archetype={activeFellow} size={44} />} />
                  )}
                  <textarea
                    ref={composerRef}
                    rows={1}
                    value={draftMsg}
                    onChange={(e) => setDraftMsg(e.target.value)}
                    onKeyDown={handleComposerKeyDown}
                    placeholder={
                      sendingMsg
                        ? t('queuePlaceholder')
                        : selectedSession
                        ? activeSessionObj?.resumable === false
                          ? t('continueIn', { project: friendlyProjectName })
                          : t('replyHere', { project: friendlyProjectName })
                        : t('writeWhat', { project: friendlyProjectName })
                    }
                    className="max-h-36 w-full resize-none bg-transparent px-2.5 py-1.5 text-[16px] leading-relaxed focus:outline-none sm:text-sm"
                  />
                  </div>
                  <div className="mt-1 flex items-center justify-between gap-2 px-1.5 pt-1">
                    <div className="flex min-w-0 items-center gap-1.5 text-xs lb-text-dim">
                      <span className={`h-2 w-2 shrink-0 rounded-full ${activeMeta.dot}`} />
                      {isSimple ? (
                        <span className="truncate">
                          {selectedSession
                            ? t('continuesIn', { project: friendlyProjectName })
                            : t('newConvDot', { project: friendlyProjectName })}
                        </span>
                      ) : (
                        <>
                          <span className="shrink-0 font-mono text-2xs">
                            {activeMeta.label}
                          </span>
                          {activeSessionObj?.resumable === false ? (
                            <span className="truncate font-mono text-2xs lb-text-accent">
                              {t('desktopResume')}
                            </span>
                          ) : (
                            selectedSession && (
                              <span className="hidden truncate font-mono text-2xs sm:inline">· {t('nativeResume')}</span>
                            )
                          )}
                        </>
                      )}
                    </div>
                    <div className="flex shrink-0 items-center gap-1.5">
                      <MicButton
                        key={selectedSession ? `${selectedSession.source}:${selectedSession.sessionId}` : 'new'}
                        onError={setSendError}
                        onTranscript={(text) => {
                          setDraftMsg((prev) => (prev.trim() ? `${prev.trimEnd()} ${text}` : text));
                          composerRef.current?.focus();
                        }}
                      />
                      <button
                        type="submit"
                        disabled={!draftMsg.trim()}
                        aria-label={t('sendMessage')}
                        className="neu-btn-gold inline-flex min-h-[40px] pointer-coarse:min-h-[44px] items-center gap-1.5 rounded-xl px-3.5 text-xs font-semibold disabled:opacity-40"
                      >
                        <ArrowUp className="h-4 w-4 stroke-[2.5]" />
                        <span>{sendingMsg ? t('queueIt') : t('send')}</span>
                      </button>
                    </div>
                  </div>
                </form>
                )}
              </div>
            </div>
          </section>
        </div>
      )}

      {/* =================================================================== */}
      {/* TAB 2: ISOLATED GIT WORKTREE TASKS                                  */}
      {/* =================================================================== */}
      {subTab === 'tasks' && (
        <div className="lb-scroll-y min-w-0 flex-1 px-3 py-4 sm:px-6">
          <div className="mx-auto w-full min-w-0 max-w-5xl space-y-4">
            <section className="neu-panel rounded-2xl p-4">
              {(activeProject.test_cmd || activeProject.lint_cmd) && (
                <div className="mb-3 flex flex-wrap gap-2 font-mono text-2xs">
                  {activeProject.test_cmd && (
                    <span className="inline-flex items-center gap-1.5 text-[var(--lb-text-muted)]">
                      <Wrench className="h-3 w-3 text-[color:var(--lb-accent)]" />
                      test: {activeProject.test_cmd}
                    </span>
                  )}
                  {activeProject.lint_cmd && (
                    <span className="inline-flex items-center gap-1.5 text-[var(--lb-text-muted)]">
                      lint: {activeProject.lint_cmd}
                    </span>
                  )}
                </div>
              )}

              <form onSubmit={handleLaunch}>
                <label
                  htmlFor="project-objective"
                  className="mb-1.5 block font-mono text-2xs uppercase tracking-[0.12em] text-[var(--lb-text-dim)]"
                >
                  {t('delegateLabel')}
                </label>
                {activeProject.is_git_repo === false ? (
                  <p className="neu-well rounded-xl px-3.5 py-2.5 text-xs text-[var(--lb-text-dim)]">
                    {t('notGitBefore')}
                    <strong className="text-[color:var(--lb-gold-hi)]">{t('tabConversations')}</strong>
                    {t('notGitMid')}
                    <strong className="text-[color:var(--lb-gold-hi)]">{t('terminal')}</strong>
                    {t('notGitAfter')}
                  </p>
                ) : (
                  <div className="flex flex-col gap-2 sm:flex-row">
                    <input
                      id="project-objective"
                      value={objective}
                      onChange={(e) => setObjective(e.target.value)}
                      placeholder={t('describePlaceholder', { project: activeProject.project_id })}
                      className="neu-well flex-1 rounded-xl px-3.5 py-2.5 text-[16px] text-[var(--lb-text)] placeholder-[#676660] focus:border-[color:var(--lb-accent)]/45 focus:outline-none sm:text-sm"
                    />
                    <div className="flex shrink-0 items-center justify-between gap-2.5 sm:justify-end">
                      <label className="neu-well inline-flex shrink-0 cursor-pointer items-center gap-1.5 whitespace-nowrap rounded-xl px-3 py-2 font-mono text-2xs text-[var(--lb-text-muted)]">
                        <input
                          type="checkbox"
                          checked={mergeGate}
                          onChange={(e) => setMergeGate(e.target.checked)}
                          className="accent-[color:var(--lb-accent)]"
                        />
                        <span>Gate Merge</span>
                      </label>
                      <button
                        type="submit"
                        disabled={launching || !objective.trim()}
                        className="neu-btn-gold inline-flex items-center gap-1.5 rounded-xl px-4 py-2.5 text-xs font-semibold disabled:opacity-45"
                      >
                        <Play className="h-3.5 w-3.5" />
                        {launching ? t('launching') : t('run')}
                      </button>
                    </div>
                  </div>
                )}
                {launchError && (
                  <p className="mt-2 font-mono text-xs text-rose-300">{launchError}</p>
                )}
              </form>
            </section>

            <div className="grid grid-cols-1 gap-4 lg:grid-cols-12">
              <section className="neu-card min-w-0 overflow-hidden rounded-2xl p-4 lg:col-span-5">
                <h2 className="mb-3 font-mono text-2xs font-semibold uppercase tracking-[0.12em] text-[var(--lb-text-dim)]">
                  {t('executionHistory')}
                </h2>
                {projectTasks.length === 0 ? (
                  <p className="neu-well rounded-xl py-8 text-center text-xs text-[var(--lb-text-dim)]">
                    {t('noTasksFor', { project: activeProject.project_id })}
                  </p>
                ) : (
                  <div className="max-h-[52vh] space-y-2 overflow-y-auto pr-1">
                    {projectTasks.map((t) => {
                      const selected = t.task_id === selectedTaskId;
                      return (
                        <button
                          key={t.task_id}
                          type="button"
                          onClick={() => setSelectedTaskId(t.task_id)}
                          className={`block w-full rounded-xl p-3 text-left transition ${
                            selected ? 'neu-active' : 'neu-well hover:border-[var(--lb-border)]'
                          }`}
                        >
                          <div className="flex items-center justify-between gap-2">
                            <span className="truncate font-mono text-2xs text-[var(--lb-text-dim)]">
                              {t.task_id}
                            </span>
                            <span
                              className={`lb-tag shrink-0 font-mono !text-2xs ${
                                STATUS_STYLE[t.status] ?? 'lb-badge-neutral'
                              }`}
                            >
                              {t.status}
                            </span>
                          </div>
                          <p className="mt-1.5 line-clamp-2 text-xs text-[var(--lb-text)]">{t.objective}</p>
                          <div className="mt-2 flex flex-wrap items-center gap-2 font-mono text-2xs text-[var(--lb-text-dim)]">
                            <span>{t.role}</span>
                            {t.assigned_slot && (
                              <span className="text-[color:var(--lb-accent)]">{t.assigned_slot}</span>
                            )}
                            {t.branch_name && (
                              <span className="inline-flex items-center gap-0.5 text-emerald-300/90">
                                <GitBranch className="h-3 w-3" />
                                {t.branch_name}
                              </span>
                            )}
                          </div>
                        </button>
                      );
                    })}
                  </div>
                )}
              </section>

              <section className="neu-card min-w-0 overflow-hidden rounded-2xl p-4 lg:col-span-7">
                <div className="mb-3 flex items-center justify-between gap-2">
                  <h2 className="truncate font-mono text-2xs font-semibold uppercase tracking-[0.12em] text-[var(--lb-text-dim)]">
                    Timeline {selectedTask ? `· ${selectedTask.task_id}` : ''}
                  </h2>
                  {selectedTask &&
                    !['DONE', 'FAILED', 'CANCELLED'].includes(selectedTask.status) && (
                      <button
                        type="button"
                        disabled={busyId === selectedTask.task_id}
                        onClick={() => void handleCancel(selectedTask.task_id)}
                        className="neu-btn rounded-lg border-rose-500/35 px-2.5 py-1 font-mono text-2xs text-rose-300"
                      >
                        {tc('cancel')}
                      </button>
                    )}
                </div>

                <div className="neu-well max-h-[52vh] space-y-2 overflow-y-auto rounded-xl p-3">
                  {taskEvents.length === 0 ? (
                    <p className="py-8 text-center text-xs text-[var(--lb-text-dim)]">
                      {t('selectTask')}
                    </p>
                  ) : (
                    taskEvents.map((ev) => (
                      <div
                        key={ev.seq_id}
                        className="neu-well p-2.5"
                      >
                        <div className="flex items-center justify-between gap-2 font-mono text-2xs">
                          <span className="font-semibold text-[color:var(--lb-gold-hi)]">
                            #{ev.seq_id} · {ev.event_type}
                          </span>
                          {(ev.tokens_in > 0 || ev.tokens_out > 0) && (
                            <span className="text-[var(--lb-text-dim)] tabular-nums">
                              {ev.tokens_in}→{ev.tokens_out}t
                            </span>
                          )}
                        </div>
                        <pre className="mt-1.5 overflow-x-auto whitespace-pre-wrap break-words font-mono text-2xs leading-relaxed text-[var(--lb-text)]">
                          {JSON.stringify(ev.payload, null, 2)}
                        </pre>
                      </div>
                    ))
                  )}
                </div>
              </section>
            </div>
          </div>
        </div>
      )}

      {/* =================================================================== */}
      {/* TAB 3: WORKTREE DIFFS                                               */}
      {/* =================================================================== */}
      {subTab === 'diffs' && (
        <div className="lb-scroll-y min-w-0 flex-1 px-3 py-4 sm:px-6">
          <section className="neu-card mx-auto w-full min-w-0 max-w-5xl overflow-hidden rounded-2xl p-4">
            <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
              <div className="flex items-center gap-2">
                <FileCode2 className="h-4 w-4 text-[color:var(--lb-accent)]" />
                <h2 className="font-mono text-2xs font-semibold uppercase tracking-[0.12em] text-[var(--lb-text)]">
                  {t('worktreesOf', { project: activeProject.project_id })}
                </h2>
              </div>
              {projectWorktrees.length > 0 && (
                <select
                  value={selectedDiffId ?? ''}
                  onChange={(e) => setSelectedDiffId(e.target.value || null)}
                  className="neu-well min-w-0 max-w-full rounded-lg px-2.5 py-1.5 font-mono text-xs text-[color:var(--lb-gold-hi)] focus:outline-none"
                >
                  {projectWorktrees.map((t) => (
                    <option key={t.task_id} value={t.task_id}>
                      {t.branch_name || t.task_id} ({t.status})
                    </option>
                  ))}
                </select>
              )}
            </div>

            {loadingDiff ? (
              <div className="neu-well h-40 animate-pulse rounded-xl" />
            ) : !diff || !diff.patch ? (
              <p className="neu-well rounded-xl py-10 text-center text-xs text-[var(--lb-text-dim)]">
                {t('noDiff')}
              </p>
            ) : (
              <div className="neu-well max-h-[60vh] overflow-auto rounded-xl p-3 font-mono text-xs leading-5">
                {diff.patch.split('\n').map((line, i) => {
                  let cls = 'text-[var(--lb-text)]';
                  if (line.startsWith('+++') || line.startsWith('---'))
                    cls = 'font-semibold text-[color:var(--lb-gold-hi)]';
                  else if (line.startsWith('@@')) cls = 'bg-[color:var(--lb-accent)]/10 text-[color:var(--lb-accent)]';
                  else if (line.startsWith('+')) cls = 'bg-emerald-500/12 text-emerald-300';
                  else if (line.startsWith('-')) cls = 'bg-rose-500/12 text-rose-300';
                  return (
                    <div key={i} className={`whitespace-pre ${cls}`}>
                      {line || ' '}
                    </div>
                  );
                })}
              </div>
            )}
          </section>
        </div>
      )}
    </div>
  );
}

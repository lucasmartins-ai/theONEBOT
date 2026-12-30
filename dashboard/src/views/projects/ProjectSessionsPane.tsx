import { memo, useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import {
  ChatAddIcon,
  ChevronDownIcon,
  CloseIcon,
  FilterIcon,
  RefreshIcon,
  SearchIcon,
  SendIcon,
} from '../../components/icons/OnebotIcons';
import {
  api,
  type ActiveExternalTurn,
  type ClaudeProfileInfo,
  type CompletedExternalTurn,
  type ExternalMessage,
  type ExternalSession,
  type ExternalSource,
  type ExternalTranscript,
  type FollowUpSuggestionItem,
  type LedgerEvent,
  type ProjectInfo,
  type TaskDiff,
  type TaskItem,
} from '../../api/client';
import { AgentWatch, eyeStateFor, formatElapsed, headlineFor } from '../../components/AgentWatch';
import { Fellow } from '../../components/Fellow';
import { MarkdownMessage } from '../../components/MarkdownMessage';
import { MascotHub, MascotLine } from '../../components/MascotHub';
import { MicButton } from '../../components/MicButton';
import { QuietMenu, type QuietMenuGroup } from '../../components/QuietMenu';
import { translate, useT } from '../../i18n';
import { common } from '../../i18n/messages/common';
import { projectsMsg } from '../../i18n/messages/projects';
import { LiveReply } from '../../live/LiveReply';
import { ToNewest } from '../../live/ToNewest';
import { useLiveTurnForTask, type LiveTurn } from '../../live/liveTurns';
import { useAllSwarms } from '../../live/swarmStore';
import { useStickToBottom } from '../../live/useStickToBottom';
import { archetypeForSource, type Mood } from '../../mascot/crew';
import { friendlyTaskStatus } from '../../utils/humanize';
import { sortSessionsActiveFirst } from '../../utils/projectRadar';
import type { UiMode } from '../../utils/uiMode';
import {
  fmtAgo,
  fmtIsoShort,
  getSourceMeta,
  SOURCE_META,
  stoppedReasonKey,
  taskTone,
} from './projectHelpers';

interface QueuedSend {
  id: string;
  projectId: string;
  source: ExternalSource;
  sessionId: string | null;
  profile?: string;
  text: string;
  afterTaskId: string | null;
  syncAt: number;
  paused?: string | null;
  inFlight?: boolean;
}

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

const TranscriptMessageList = memo(function TranscriptMessageList({
  messages,
  speakerName,
  isSimple,
  ranInternalStepsLabel,
  ranToolsLabel,
}: {
  messages: ExternalMessage[];
  speakerName: string;
  isSimple: boolean;
  ranInternalStepsLabel: string;
  ranToolsLabel: (tools: string) => string;
}) {
  return (
    <>
      {messages.map((m, idx) => {
        if (m.role === 'user') {
          return (
            <article key={`${idx}-${m.role}`} className="lb-msg-row flex flex-col items-end gap-1">
              <div className="lb-msg-bubble">
                <p className="whitespace-pre-wrap break-words [overflow-wrap:anywhere]">{m.content}</p>
              </div>
              {m.timestamp && (
                <time className="px-1 text-2xs lb-text-dim tabular-nums">{fmtIsoShort(m.timestamp)}</time>
              )}
            </article>
          );
        }
        // The speaker is named once per run of replies; tool detail stays in the tooltip.
        const continues = idx > 0 && messages[idx - 1].role !== 'user';
        return (
          <article key={`${idx}-${m.role}`} className="lb-msg-row min-w-0">
            {!continues && (
              <header
                className="mb-1 flex min-w-0 items-baseline gap-2 text-xs"
                title={!isSimple && m.tools.length > 0 ? ranToolsLabel(m.tools.join(', ')) : undefined}
              >
                <span className="font-medium lb-text">{speakerName}</span>
                {!isSimple && m.model && <span className="min-w-0 truncate lb-text-dim">{m.model}</span>}
                {m.timestamp && (
                  <time className="shrink-0 text-2xs lb-text-dim tabular-nums">{fmtIsoShort(m.timestamp)}</time>
                )}
              </header>
            )}
            {m.content ? (
              <div className="lb-reply neu-card min-w-0 px-4 py-3">
                <MarkdownMessage content={m.content} />
              </div>
            ) : (
              <p className="text-xs lb-text-dim">
                {isSimple ? ranInternalStepsLabel : ranToolsLabel(m.tools.join(', '))}
              </p>
            )}
          </article>
        );
      })}
    </>
  );
});

interface TrackedRun {
  taskId: string;
  projectId: string;
  source: ExternalSource;
  originSessionId: string | null;
  userText: string;
}
let runInProgress: TrackedRun | null = null;

const LIST_PINNED_KEY = 'theonebot_project_list_v1';

export interface PendingExternalDispatch {
  id: number;
  text: string;
  source: ExternalSource;
}

/** What the app bar shows while a conversation is on screen. */
export interface ConversationHeader {
  title: string;
  /** Null when no saved conversation is open yet. */
  onRefresh: (() => void) | null;
  onBackToList: () => void;
  /** On a phone the conversation takes the place of the list. */
  coversList: boolean;
  onNew: () => void;
  /** Wide screens only: the list beside an open conversation is on demand. */
  listOpen: boolean;
  onToggleList: (() => void) | null;
}

interface ProjectSessionsPaneProps {
  project: ProjectInfo;
  tasks: TaskItem[];
  externalSessions: ExternalSession[];
  claudeProfiles?: ClaudeProfileInfo[];
  selectedSession: { source: string; sessionId: string } | null;
  draftSource: ExternalSource;
  liveEventVersion: number;
  uiMode?: UiMode;
  listResetTick?: number;
  surfaceMode?: 'conversations' | 'code';
  pendingDispatch?: PendingExternalDispatch | null;
  prefillDraft?: { id: number; text: string } | null;
  followUps?: FollowUpSuggestionItem[];
  onRunFollowUp?: (item: FollowUpSuggestionItem) => void;
  onConsumePrefillDraft?: () => void;
  onConsumePendingDispatch?: () => void;
  onSelectSession: (session: { source: string; sessionId: string } | null) => void;
  onChangeDraftSource: (source: ExternalSource) => void;
  onRefresh: () => void;
  onHeader?: (header: ConversationHeader | null) => void;
}

export function ProjectSessionsPane({
  project,
  tasks,
  externalSessions,
  claudeProfiles: initialProfiles = [],
  selectedSession,
  draftSource,
  liveEventVersion,
  uiMode = 'advanced',
  listResetTick = 0,
  surfaceMode = 'conversations',
  pendingDispatch = null,
  prefillDraft = null,
  followUps = [],
  onRunFollowUp,
  onConsumePrefillDraft,
  onConsumePendingDispatch,
  onSelectSession,
  onChangeDraftSource,
  onRefresh,
  onHeader,
}: ProjectSessionsPaneProps) {
  const t = useT(projectsMsg);
  const allSwarms = useAllSwarms();
  const tc = useT(common);
  const isSimple = uiMode === 'simple';
  const activeProjectId = project.project_id;

  const [codeSubTab, setCodeSubTab] = useState<'diffs' | 'tasks'>('diffs');
  const subTab: 'conversations' | 'tasks' | 'diffs' =
    surfaceMode === 'code' ? codeSubTab : 'conversations';
  const setSubTab = (next: 'conversations' | 'tasks' | 'diffs') => {
    if (next === 'tasks' || next === 'diffs') setCodeSubTab(next);
  };
  const [sessionFilter, setSessionFilter] = useState<'all' | ExternalSource>('all');
  const [profileFilter, setProfileFilter] = useState<'all' | string>('all');
  const [draftProfile, setDraftProfile] = useState<string>('');
  const [projectClaudeProfiles, setProjectClaudeProfiles] = useState<ClaudeProfileInfo[]>(initialProfiles);
  const [sessionSearch, setSessionSearch] = useState('');
  const [projectSessions, setProjectSessions] = useState<ExternalSession[]>([]);
  const [loadingSessions, setLoadingSessions] = useState(false);

  const claudeProfiles =
    projectClaudeProfiles.length > 0 ? projectClaudeProfiles : initialProfiles;

  useEffect(() => {
    if (initialProfiles.length > 0 && projectClaudeProfiles.length === 0) {
      setProjectClaudeProfiles(initialProfiles);
    }
  }, [initialProfiles, projectClaudeProfiles.length]);

  useEffect(() => {
    if (claudeProfiles.length === 0) return;
    if (!draftProfile || !claudeProfiles.some((p) => p.id === draftProfile)) {
      const preferred = claudeProfiles[0];
      if (preferred) setDraftProfile(preferred.id);
    }
  }, [claudeProfiles, draftProfile]);

  const [transcript, setTranscript] = useState<ExternalTranscript | null>(null);
  const [loadingTranscript, setLoadingTranscript] = useState(false);
  const [transcriptError, setTranscriptError] = useState<string | null>(null);
  const [draftMsg, setDraftMsg] = useState('');
  const [submitting, setSubmitting] = useState<
    { id: string; projectId: string; source: ExternalSource; sessionId: string | null }[]
  >([]);
  const [launchedTurns, setLaunchedTurns] = useState<
    { taskId: string; projectId: string; source: ExternalSource; sessionId: string | null; syncAt: number }[]
  >([]);
  const [pendingUserMsg, setPendingUserMsg] = useState<string | null>(null);
  const [sendError, setSendError] = useState<string | null>(null);
  const [mobileShowChat, setMobileShowChat] = useState(false);
  const [listPinned, setListPinned] = useState(() => {
    try {
      return localStorage.getItem(LIST_PINNED_KEY) === '1';
    } catch {
      return false;
    }
  });
  const [activeTurns, setActiveTurns] = useState<ActiveExternalTurn[]>([]);
  const [recentTurns, setRecentTurns] = useState<CompletedExternalTurn[]>([]);
  const [trackedRun, setTrackedRun] = useState<TrackedRun | null>(runInProgress);
  useEffect(() => {
    runInProgress = trackedRun;
  }, [trackedRun]);
  const [cancellingTaskId, setCancellingTaskId] = useState<string | null>(null);
  const [turnsSyncVersion, setTurnsSyncVersion] = useState(0);
  const [sendQueue, setSendQueue] = useState<QueuedSend[]>(loadQueue);
  useEffect(() => {
    try {
      if (sendQueue.length === 0) sessionStorage.removeItem(QUEUE_STORAGE_KEY);
      else sessionStorage.setItem(QUEUE_STORAGE_KEY, JSON.stringify(sendQueue));
    } catch {
      // Storage blocked: in-memory queue stays functional.
    }
  }, [sendQueue]);
  const dispatchingRef = useRef(false);
  const paneOnScreenRef = useRef<{ projectId: string; source: ExternalSource; sessionId: string | null } | null>(
    null,
  );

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

  const activeProjectIdRef = useRef<string>(activeProjectId);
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
    () => tasks.filter((t) => t.project_id === project.project_id),
    [tasks, project.project_id],
  );

  const projectWorktrees = useMemo(
    () => projectTasks.filter((t) => Boolean(t.worktree_path || t.branch_name)),
    [projectTasks],
  );

  useEffect(() => {
    setSubTab('conversations');
    setSessionFilter('all');
    setProfileFilter('all');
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
      setProfileFilter('all');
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

  const loadProjectSessions = useCallback(async (pid: string) => {
    setLoadingSessions(true);
    try {
      const r = await api.projectSessions(pid, undefined, 150);
      if (activeProjectIdRef.current === pid) {
        setProjectSessions(r.sessions);
        if (r.claude_profiles && r.claude_profiles.length > 0) {
          setProjectClaudeProfiles(r.claude_profiles);
        }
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
    void loadProjectSessions(activeProjectId);
  }, [activeProjectId, liveEventVersion, loadProjectSessions]);

  const transcriptReqRef = useRef(0);
  const selectedSessionRef = useRef(selectedSession);
  selectedSessionRef.current = selectedSession;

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

  const syncExternalTurns = useCallback(async () => {
    const reqId = ++syncReqRef.current;
    try {
      const r = await api.activeExternalTurns();
      if (!mountedRef.current || syncReqRef.current !== reqId) return;
      setActiveTurns(r.active);
      setRecentTurns(r.recent);
      setTurnsSyncVersion(reqId);
    } catch {
      // Transient offline state retries on SSE reconnect.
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

  useEffect(() => {
    const prevIds = prevActiveIdsRef.current;
    const currentActiveIds = new Set(activeTurns.map((t) => t.task_id));
    prevActiveIdsRef.current = currentActiveIds;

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
                  repo_path: project.repo_path || '',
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
          if (activeProjectIdRef.current === pid) {
            setSendError(done.error || translate(projectsMsg, 'sessionEnded', { status: done.status }));
            setDraftMsg((cur) => (cur.trim().length === 0 ? userText : `${userText}\n\n${cur}`));
          }
          onRefresh();
        }
      } else if (!done && turnsSyncVersion > trackedLaunchedAtSyncRef.current) {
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
    project.repo_path,
    loadProjectSessions,
    loadTranscript,
    onRefresh,
    onSelectSession,
  ]);

  const activeRunForPane = useMemo(() => {
    if (trackedRun && trackedRun.projectId === project.project_id) {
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
            t.project_id === project.project_id &&
            t.source === selectedSession.source &&
            (t.session_id === selectedSession.sessionId ||
              t.handed_off_from === selectedSession.sessionId),
        ) ?? null
      );
    }
    return (
      activeTurns.find(
        (t) =>
          t.project_id === project.project_id &&
          t.source === draftSource &&
          (!t.session_id ||
            (!t.handed_off_from &&
              !projectSessions.some(
                (s) => s.source === t.source && s.session_id === t.session_id,
              ))),
      ) ?? null
    );
  }, [project.project_id, activeTurns, trackedRun, selectedSession, draftSource, projectSessions]);

  const trackedMatchesPane =
    Boolean(trackedRun) &&
    project.project_id === trackedRun?.projectId &&
    ((selectedSession === null &&
      trackedRun?.originSessionId === null &&
      trackedRun?.source === draftSource) ||
      (selectedSession !== null &&
        selectedSession.source === trackedRun?.source &&
        selectedSession.sessionId === trackedRun?.originSessionId));

  const submittingMatchesPane = submitting.some(
    (st) =>
      project.project_id === st.projectId &&
      ((selectedSession === null && st.sessionId === null && st.source === draftSource) ||
        (selectedSession !== null &&
          selectedSession.source === st.source &&
          selectedSession.sessionId === st.sessionId)),
  );

  const showPendingInPane = Boolean(pendingUserMsg) && (trackedMatchesPane || submittingMatchesPane);
  const paneCancelTaskId =
    activeRunForPane?.task_id ?? (trackedMatchesPane ? trackedRun?.taskId ?? null : null);

  const sendingMsg = submittingMatchesPane || Boolean(activeRunForPane) || trackedMatchesPane;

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

  useEffect(() => {
    const el = composerRef.current;
    if (!el) return;
    el.style.height = 'auto';
    el.style.height = el.scrollHeight > 0 ? `${Math.min(el.scrollHeight, 150)}px` : '';
  }, [draftMsg, mobileShowChat, selectedSession]);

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

  const paneTarget = (overrideSource?: ExternalSource): {
    projectId: string;
    source: ExternalSource;
    sessionId: string | null;
    profile?: string;
  } => {
    const src =
      overrideSource ??
      (selectedSession ? (selectedSession.source as ExternalSource) : isSimple ? 'claude-code' : draftSource);
    const sid = selectedSession?.sessionId ?? null;
    const chosenProfile =
      !isSimple && src === 'claude-code' && !sid && draftProfile ? draftProfile : undefined;
    return {
      projectId: project.project_id,
      source: src,
      sessionId: sid,
      profile: chosenProfile,
    };
  };

  const curTarget = paneTarget();
  paneOnScreenRef.current = curTarget;

  const lastMsg = transcript?.messages[transcript.messages.length - 1];
  const liveFrame = useLiveTurnForTask(activeRunForPane?.task_id);
  const ranToolsLabel = useCallback((tools: string) => t('ranTools', { tools }), [t]);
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
  const promptLanded = Boolean(
    activeRunForPane &&
      transcript?.messages.some(
        (m) =>
          m.role === 'user' &&
          m.timestamp &&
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
      lastMsg.content.trim().endsWith(liveTail),
  );
  const paneQueue = sendQueue.filter((it) => sameTarget(it, curTarget));

  const launchSend = async (
    text: string,
    target: { projectId: string; source: ExternalSource; sessionId: string | null; profile?: string },
    queueId: string | null,
  ) => {
    const { projectId: pid, source: targetSource, sessionId: targetSid, profile: targetProfile } = target;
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
        ...(targetProfile ? { profile: targetProfile } : {}),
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
      setSubmitting((cur) => cur.filter((st) => st.id !== submitId));
    }
  };

  const turnRunsIn = (
    a: ActiveExternalTurn,
    tTarget: { projectId: string; source: string; sessionId: string | null },
  ): boolean => {
    if (a.project_id !== tTarget.projectId || a.source !== tTarget.source) return false;
    if (tTarget.sessionId !== null) return a.session_id === tTarget.sessionId || a.handed_off_from === tTarget.sessionId;
    if (!a.session_id) return true;
    return (
      tTarget.projectId === activeProjectIdRef.current &&
      !a.handed_off_from &&
      !projectSessions.some((ps) => ps.source === a.source && ps.session_id === a.session_id)
    );
  };

  const dependencyFor = (tTarget: { projectId: string; source: ExternalSource; sessionId: string | null }): string | null => {
    if (submitting.some((st) => sameTarget(st, tTarget))) return 'pending';
    const finished = new Set(recentTurns.map((r) => r.task_id));
    const launched = [...launchedTurns].reverse().find((l) => sameTarget(l, tTarget) && !finished.has(l.taskId));
    if (launched) return launched.taskId;
    const running = activeTurns.find((a) => turnRunsIn(a, tTarget));
    if (running) return running.task_id;
    if (
      trackedRun &&
      trackedRun.projectId === tTarget.projectId &&
      trackedRun.source === tTarget.source &&
      trackedRun.originSessionId === tTarget.sessionId
    )
      return trackedRun.taskId;
    return null;
  };

  const handleSendSessionMessage = async (raw: string, overrideSource?: ExternalSource) => {
    const text = raw.trim();
    if (!text) return;
    const target = paneTarget(overrideSource);
    const dep = dependencyFor(target);
    const waitingAhead = sendQueue.some((it) => sameTarget(it, target) && !it.paused);
    if (sendingMsg || waitingAhead || dep !== null) {
      setSendQueue((q) => [
        ...q,
        {
          id: `q-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`,
          ...target,
          text,
          afterTaskId: dep,
          syncAt: syncReqRef.current,
        },
      ]);
      setDraftMsg('');
      setSendError(null);
      return;
    }
    await launchSend(text, target, null);
  };

  const lastPrefillIdRef = useRef<number | null>(null);
  useEffect(() => {
    if (!prefillDraft || lastPrefillIdRef.current === prefillDraft.id) return;
    lastPrefillIdRef.current = prefillDraft.id;
    setSubTab('conversations');
    setMobileShowChat(true);
    setDraftMsg(prefillDraft.text);
    onConsumePrefillDraft?.();
    requestAnimationFrame(() => composerRef.current?.focus());
  }, [prefillDraft, onConsumePrefillDraft]);

  const lastDispatchedIdRef = useRef<number | null>(null);
  useEffect(() => {
    if (!pendingDispatch || lastDispatchedIdRef.current === pendingDispatch.id) return;
    lastDispatchedIdRef.current = pendingDispatch.id;
    setSubTab('conversations');
    setMobileShowChat(true);
    if (!selectedSession && pendingDispatch.source !== draftSource) {
      onChangeDraftSource(pendingDispatch.source);
    }
    void handleSendSessionMessage(
      pendingDispatch.text,
      selectedSession ? (selectedSession.source as ExternalSource) : pendingDispatch.source,
    );
    onConsumePendingDispatch?.();
  }, [pendingDispatch]);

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

  const launchSendRef = useRef(launchSend);
  launchSendRef.current = launchSend;
  useEffect(() => {
    if (turnsSyncVersion === 0 || dispatchingRef.current || submitting.length > 0) return;
    const finished = new Set(recentTurns.map((r) => r.task_id));
    const busy = (it: QueuedSend) =>
      activeTurns.some((a) => turnRunsIn(a, it)) ||
      launchedTurns.some((l) => sameTarget(l, it) && !finished.has(l.taskId)) ||
      (trackedRun !== null &&
        trackedRun.projectId === it.projectId &&
        trackedRun.source === it.source &&
        trackedRun.originSessionId === it.sessionId);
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
    if (!objective.trim() || launching) return;
    const launchedProjectId = project.project_id;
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

  const busySessionKeys = useMemo(() => {
    const set = new Set<string>();
    for (const t of activeTurns) {
      if (t.session_id) set.add(`${t.source}:${t.session_id}`);
      if (t.handed_off_from) set.add(`${t.source}:${t.handed_off_from}`);
    }
    return set;
  }, [activeTurns]);

  const filteredProjectSessions = useMemo(() => {
    const q = sessionSearch.trim().toLowerCase();
    const filtered = projectSessions.filter((s) => {
      if (!isSimple && sessionFilter !== 'all' && s.source !== sessionFilter) return false;
      if (
        !isSimple &&
        profileFilter !== 'all' &&
        !(s.source === 'claude-code' && s.profile === profileFilter)
      ) {
        return false;
      }
      if (!q) return true;
      return (
        s.title.toLowerCase().includes(q) ||
        s.session_id.toLowerCase().includes(q) ||
        s.source.toLowerCase().includes(q) ||
        (s.profile ?? '').toLowerCase().includes(q)
      );
    });
    return sortSessionsActiveFirst(filtered, busySessionKeys);
  }, [projectSessions, sessionFilter, profileFilter, sessionSearch, isSimple, busySessionKeys]);

  const selectedTask = projectTasks.find((tk) => tk.task_id === selectedTaskId) ?? null;
  const activeSourceId = selectedSession ? selectedSession.source : isSimple ? 'claude-code' : draftSource;
  const activeMeta = getSourceMeta(activeSourceId);
  const activeFellow = archetypeForSource(activeSourceId);
  const activeSessionObj = selectedSession
    ? projectSessions.find(
        (s) => s.source === selectedSession.source && s.session_id === selectedSession.sessionId,
      ) ?? null
    : null;
  const friendlyProjectName = project.name || project.project_id;
  const watchRun = activeRunForPane;
  const watchPending = !watchRun && showPendingInPane;
  const watchFlash = !watchRun && !watchPending ? finishFlash : null;
  const watchVisible = Boolean(watchRun || watchPending || watchFlash);

  const worker = (mood: Mood, source: string = activeSourceId): ReactNode => (
    <MascotHub size={40} side="above" face={<Fellow archetype={archetypeForSource(source)} mood={mood} size={40} />} />
  );
  const renderWatch = (composer: ReactNode): ReactNode => (
    <div className={watchVisible ? 'lb-watch-panel' : undefined}>
      {watchHead()}
      {composer}
    </div>
  );
  function watchHead(): ReactNode {
    if (!watchVisible) return null;
    if (watchRun) {
      const steps =
        watchRun.steps ??
        (watchRun.last_tool ? [{ tool: watchRun.last_tool, target: null, at_ms: watchRun.updated_at * 1000 }] : []);
      const srcShort = getSourceMeta(watchRun.source).short;
      const writing =
        paneTurn?.phase === 'writing' && !finalReplyLanded && paneTurn.textAt >= (steps.at(-1)?.at_ms ?? 0);
      const stage = writing ? 'responding' : watchRun.stage;
      return (
        <AgentWatch
          state={writing ? 'writing' : eyeStateFor(stage, steps.length > 0)}
          face={worker(writing || steps.length > 0 ? 'working' : 'thinking', watchRun.source)}
          headline={headlineFor(stage, steps.at(-1))}
          startedAtSec={watchRun.started_at}
          subline={t('workingIn', { source: srcShort, project: friendlyProjectName })}
          steps={steps}
          stepsDropped={watchRun.steps_dropped ?? 0}
          queuedCount={paneQueue.length}
          onStop={paneCancelTaskId ? () => void handleCancelActiveTurn(paneCancelTaskId) : undefined}
          stopping={cancellingTaskId === paneCancelTaskId}
        />
      );
    }
    if (watchPending) {
      return (
        <AgentWatch
          state="thinking"
          face={worker('thinking')}
          headline={t('starting')}
          subline={t('runsOnMac', { source: activeMeta.short, project: friendlyProjectName })}
          queuedCount={paneQueue.length}
          onStop={paneCancelTaskId ? () => void handleCancelActiveTurn(paneCancelTaskId) : undefined}
          stopping={cancellingTaskId === paneCancelTaskId}
        />
      );
    }
    const f = watchFlash!;
    return (
      <AgentWatch
        state={f.ok ? 'done' : f.cancelled ? 'idle' : 'error'}
        face={worker(f.ok ? 'done' : f.cancelled ? 'idle' : 'error', f.source)}
        headline={f.ok ? t('done') : f.cancelled ? t('stopped') : t('failed')}
        elapsedLabel={t('elapsedIn', { time: formatElapsed(f.seconds) })}
        subline={t('ranSteps', { source: getSourceMeta(f.source).short, steps: t('stepCount', { n: f.steps }) })}
        tail={!f.ok && !f.cancelled ? f.error : null}
      />
    );
  }

  const conversationTitle = selectedSession
    ? transcript?.title || activeSessionObj?.title || selectedSession.sessionId
    : t('newConversation');
  const startNewRef = useRef<() => void>(() => {});
  const onHeaderRef = useRef(onHeader);
  onHeaderRef.current = onHeader;
  const selectedKey = selectedSession ? `${selectedSession.source}:${selectedSession.sessionId}` : null;
  useEffect(() => {
    onHeaderRef.current?.(
      subTab !== 'conversations' || (!selectedKey && !mobileShowChat)
        ? null
        : {
            title: conversationTitle,
            coversList: mobileShowChat,
            onBackToList: () => setMobileShowChat(false),
            onNew: () => startNewRef.current(),
            listOpen: listPinned,
            onToggleList: selectedKey
              ? () =>
                  setListPinned((on) => {
                    try {
                      localStorage.setItem(LIST_PINNED_KEY, on ? '0' : '1');
                    } catch {
                      // Private window: the choice lasts until the page closes.
                    }
                    return !on;
                  })
              : null,
            onRefresh: selectedKey
              ? () => {
                  const cur = selectedSessionRef.current;
                  if (cur) void loadTranscript(cur.source, cur.sessionId);
                }
              : null,
          },
    );
  }, [subTab, selectedKey, mobileShowChat, conversationTitle, loadTranscript, listPinned]);
  useEffect(() => () => onHeaderRef.current?.(null), []);

  const startNew = () => {
    openNew();
    setMobileShowChat(true);
  };
  startNewRef.current = startNew;
  const profileLabel = (id: string) => id.toUpperCase();
  const engineLabel: Record<string, string> = {
    'claude-code': 'Claude',
    antigravity: 'Antigravity',
    'codex-cli': 'Codex',
    'grok-build': 'Grok',
  };
  const filtersOn = sessionFilter !== 'all' || profileFilter !== 'all';
  const listMenu: QuietMenuGroup[] = [
    ...(isSimple
      ? []
      : [
          {
            label: t('filterByEngine'),
            items: [
              {
                key: 'all',
                label: t('filterAll'),
                note: String(projectSessions.length),
                checked: sessionFilter === 'all',
                run: () => {
                  setSessionFilter('all');
                  setProfileFilter('all');
                },
              },
              ...(['claude-code', 'antigravity', 'codex-cli', 'grok-build'] as const)
                .map((key) => ({ key, n: projectSessions.filter((x) => x.source === key).length }))
                .filter(({ key, n }) => n > 0 || sessionFilter === key)
                .map(({ key, n }) => ({
                  key,
                  label: engineLabel[key],
                  note: String(n),
                  checked: sessionFilter === key,
                  run: () => {
                    setSessionFilter(key);
                    if (key !== 'claude-code') setProfileFilter('all');
                  },
                })),
            ],
          },
          ...(claudeProfiles.length > 1
            ? [
                {
                  label: t('filterByAccount'),
                  items: claudeProfiles.map((prof) => ({
                    key: `profile-${prof.id}`,
                    label: profileLabel(prof.id),
                    note: String(
                      projectSessions.filter((x) => x.source === 'claude-code' && x.profile === prof.id).length,
                    ),
                    checked: profileFilter === prof.id,
                    run: () => {
                      if (profileFilter === prof.id) {
                        setProfileFilter('all');
                        return;
                      }
                      setProfileFilter(prof.id);
                      setSessionFilter('claude-code');
                      setDraftProfile(prof.id);
                    },
                  })),
                },
              ]
            : []),
        ]),
    {
      items: [
        {
          key: 'reload',
          label: t('reloadConversations'),
          icon: RefreshIcon,
          disabled: loadingSessions,
          run: () => void loadProjectSessions(project.project_id),
        },
      ],
    },
  ];
  const engineMenu: QuietMenuGroup[] = [
    {
      items: (['claude-code', 'antigravity', 'codex-cli', 'grok-build'] as const).map((src) => {
        const meta = SOURCE_META[src];
        return {
          key: src,
          label: meta.label,
          note: typeof meta.subtitle === 'string' ? meta.subtitle : t(meta.subtitle.key),
          checked: draftSource === src,
          run: () => onChangeDraftSource(src),
        };
      }),
    },
  ];
  const evidenceLabel = (ev: string): string => {
    if (ev === 'done:48h') return t('evidenceDone48h');
    if (ev === 'git:pending') return t('evidenceGitPending');
    if (ev.startsWith('git:')) return t('evidenceBranch', { branch: ev.slice(4) });
    if (ev.startsWith('changed:')) return t('evidenceChanged', { n: Number(ev.slice(8)) || 0 });
    if (ev.startsWith('ahead:')) return t('evidenceAhead', { n: Number(ev.slice(6)) || 0 });
    if (ev.startsWith('merge:')) return t('evidenceMerge', { key: ev.slice(6) });
    if (ev.startsWith('swarm:')) return 'swarm';
    if (ev.startsWith('node:')) return `@${ev.split(':')[1]}`;
    if (ev.startsWith('file:')) return ev.slice(5);
    if (ev.startsWith('signal:')) return ev.slice(7);
    return ev;
  };
  const starters = isSimple
    ? [t('promptSimple1'), t('promptSimple2')]
    : [t('promptDev1'), t('promptDev2')];

  return (
    <div className="flex min-h-0 w-full flex-1 flex-col overflow-hidden">
      {subTab === 'conversations' && (
        <div className="flex min-h-0 w-full min-w-0 flex-1 overflow-hidden">
          <aside
            data-testid="project-session-list"
            className={`flex h-full w-full min-w-0 flex-col overflow-hidden border-[var(--lb-border)] lg:w-[17rem] lg:shrink-0 lg:border-r ${
              mobileShowChat ? 'hidden' : 'flex'
            } ${selectedSession && !listPinned ? 'lg:hidden' : 'lg:flex'}`}
          >
            <div className="flex items-center gap-1 px-4 pt-4 pb-2 lg:px-3 lg:pt-3">
              {projectSessions.length > 0 ? (
                <label className="lb-field flex-1">
                  <SearchIcon size={16} className="shrink-0" />
                  <input
                    type="search"
                    value={sessionSearch}
                    onChange={(e) => setSessionSearch(e.target.value)}
                    aria-label={t('searchConversations')}
                    placeholder={t('searchConversations')}
                  />
                </label>
              ) : (
                <span className="flex-1 px-1 text-xs lb-text-dim">{t('tabConversations')}</span>
              )}
              <QuietMenu
                label={t('listOptions')}
                groups={listMenu}
                iconOnly
                trigger={
                  <span className="relative">
                    <FilterIcon size={18} />
                    {filtersOn && (
                      <span aria-hidden="true" className="lb-dot absolute -top-0.5 -right-1 !h-1.5 !w-1.5" data-tone="ask" />
                    )}
                  </span>
                }
                triggerClassName="lb-icon-btn"
                testId="project-session-filter"
              />
              <button
                type="button"
                onClick={startNew}
                title={t('newConversation')}
                aria-label={t('newConversation')}
                data-testid="project-new-session"
                className="lb-icon-btn"
              >
                <ChatAddIcon size={18} />
              </button>
            </div>

            <div className="lb-scroll-y flex-1 px-2 pb-4">
              {loadingSessions && projectSessions.length === 0 ? (
                <div className="space-y-4 px-3 py-3" aria-hidden="true">
                  {[72, 88, 60].map((w) => (
                    <div key={w} className="h-4 animate-pulse rounded bg-[var(--lb-hover)]" style={{ width: `${w}%` }} />
                  ))}
                </div>
              ) : filteredProjectSessions.length === 0 ? (
                <div className="px-3 py-6">
                  <p className="text-sm lb-text-muted">
                    {projectSessions.length === 0 ? t('noConversationsYet') : t('noConversationsFilter')}
                  </p>
                  <button type="button" onClick={startNew} className="lb-quiet-btn -ml-2.5 mt-2 lb-text">
                    <ChatAddIcon size={18} />
                    {t('startNewConversation')}
                  </button>
                </div>
              ) : (
                filteredProjectSessions.map((s) => {
                  const isSelected =
                    selectedSession?.source === s.source && selectedSession?.sessionId === s.session_id;
                  const isRunning = busySessionKeys.has(`${s.source}:${s.session_id}`);
                  const meta = getSourceMeta(s.source);
                  return (
                    <button
                      key={`${s.source}:${s.session_id}`}
                      type="button"
                      data-testid="project-session-row"
                      aria-current={isSelected ? 'true' : undefined}
                      onClick={() => {
                        onSelectSession({ source: s.source, sessionId: s.session_id });
                        setMobileShowChat(true);
                      }}
                      className={`lb-row !block px-3 py-2.5 lg:py-2 ${isSelected ? '!bg-[var(--lb-press)]' : ''}`}
                    >
                      <span
                        className={`block truncate text-sm leading-5 lg:text-xs ${isSelected ? 'lb-text' : 'lb-text-muted'}`}
                        title={s.title}
                      >
                        {s.title}
                      </span>
                      <span className="mt-0.5 flex items-center gap-2 text-2xs lb-text-dim">
                        {isRunning && <span aria-hidden="true" className="lb-dot" data-tone="busy" />}
                        <span className="truncate">{isRunning ? t('working', { name: meta.short }) : meta.short}</span>
                        {!isSimple && claudeProfiles.length > 1 && s.source === 'claude-code' && s.profile && (
                          <span>{profileLabel(s.profile)}</span>
                        )}
                        {!isSimple && s.source === 'antigravity' && s.resumable === false && <span>Desktop</span>}
                        <span className="ml-auto shrink-0 tabular-nums">{fmtAgo(s.updated_at)}</span>
                      </span>
                    </button>
                  );
                })
              )}
            </div>
          </aside>

          <section
            className={`relative flex min-w-0 flex-1 flex-col overflow-hidden ${mobileShowChat ? 'flex' : 'hidden lg:flex'}`}
          >
            <div ref={scrollRef} className="lb-scroll-y lb-chat-scroll min-w-0 flex-1">
              <div ref={contentRef} className="lb-chat-col flex min-h-full flex-col">
                {!selectedSession && !sendingMsg && !transcript?.messages.length ? (
                  <div data-welcome className="my-auto py-4">
                    <Fellow
                      archetype={archetypeForSource(isSimple ? 'claude-code' : draftSource)}
                      size={64}
                      className="mx-auto"
                    />
                    <h2 className="mt-5 text-center text-xl font-semibold tracking-tight text-balance lb-text sm:text-2xl">
                      {t('welcomeTitle', { project: friendlyProjectName })}
                    </h2>

                    <div className="mx-auto mt-8 max-w-[36rem] divide-y divide-[var(--lb-border)]">
                      {followUps.slice(0, 3).map((fu) => {
                        const stopped = stoppedReasonKey(fu, allSwarms);
                        return (
                        <button
                          key={fu.suggestion_id}
                          type="button"
                          onClick={() => {
                            if (onRunFollowUp && fu.recommended_mode !== 'chat') {
                              onRunFollowUp(fu);
                            } else {
                              setDraftMsg(fu.action_prompt);
                              composerRef.current?.focus();
                            }
                          }}
                          title={fu.evidence.slice(0, 2).map(evidenceLabel).join(', ') || undefined}
                          className="lb-starter"
                        >
                          <span className="block lb-text">{fu.title.replace(/`/g, '')}</span>
                          <span className="mt-0.5 line-clamp-1 text-xs lb-text-dim">
                            {stopped ? t(stopped) : fu.reason.replace(/`/g, '')}
                          </span>
                        </button>
                        );
                      })}
                      {starters.map((prompt) => (
                        <button
                          key={prompt}
                          type="button"
                          onClick={() => void handleSendSessionMessage(prompt)}
                          className="lb-starter"
                        >
                          {prompt}
                        </button>
                      ))}
                    </div>
                  </div>
                ) : loadingTranscript && !transcript ? (
                  <div className="space-y-6 py-4" aria-hidden="true">
                    <div className="ml-auto h-12 w-1/2 animate-pulse rounded-[14px] bg-[var(--lb-hover)]" />
                    <div className="space-y-3">
                      {[92, 84, 60].map((w) => (
                        <div key={w} className="h-4 animate-pulse rounded bg-[var(--lb-hover)]" style={{ width: `${w}%` }} />
                      ))}
                    </div>
                  </div>
                ) : transcriptError ? (
                  <div className="my-auto py-6 text-center">
                    <p className="text-sm text-[var(--lb-danger)]">{transcriptError}</p>
                    <p className="mt-2 text-sm lb-text-muted">{t('transcriptHint')}</p>
                  </div>
                ) : (
                  <div className="space-y-7">
                    {transcript?.truncated && (
                      <p className="text-center text-xs lb-text-dim">
                        {t('showingLast', { n: transcript.messages.length })}
                      </p>
                    )}

                    {(transcript?.messages ?? []).length === 0 && !sendingMsg ? (
                      <p className="py-10 text-center text-sm lb-text-dim">{t('noTextMessages')}</p>
                    ) : (
                      <TranscriptMessageList
                        messages={transcript?.messages ?? []}
                        speakerName={isSimple ? activeMeta.short : activeMeta.label}
                        isSimple={isSimple}
                        ranInternalStepsLabel={t('ranInternalSteps')}
                        ranToolsLabel={ranToolsLabel}
                      />
                    )}

                    {paneUserMsg && !promptLanded && (
                      <article className="lb-msg-row flex justify-end">
                        <div className="lb-msg-bubble">
                          <p className="whitespace-pre-wrap break-words [overflow-wrap:anywhere]">{paneUserMsg}</p>
                        </div>
                      </article>
                    )}
                    {paneTurn && !finalReplyLanded && (
                      <LiveReply
                        key={paneTurn.taskId}
                        turn={paneTurn}
                        header={
                          <div className="mb-1 flex items-baseline gap-2 text-xs">
                            <span className="font-medium lb-text">
                              {isSimple ? activeMeta.short : activeMeta.label}
                            </span>
                            <span className="lb-text-dim">{t('writing')}</span>
                          </div>
                        }
                        bodyClassName="lb-reply neu-card px-4 py-3"
                      />
                    )}
                  </div>
                )}
              </div>
            </div>

            <ToNewest show={away} onClick={() => toBottom('smooth')} />

            <div className="lb-composer-dock w-full shrink-0 px-4 sm:px-6">
              <div className="lb-chat-col">
                {sendError && (
                  <p role="alert" className="mb-2 px-1 text-sm text-[var(--lb-danger)]">
                    {sendError}
                  </p>
                )}
                {paneQueue.length > 0 && (
                  <ol aria-label={t('queuedMessages')} className="lb-queue mb-2 space-y-1.5">
                    {paneQueue.map((q, i) => (
                      <li key={q.id} className="lb-queue-item" data-paused={q.paused ? 'true' : undefined}>
                        <div className="min-w-0 flex-1">
                          <p className="m-0 line-clamp-2 whitespace-pre-wrap break-words text-xs leading-snug lb-text">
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
                              onClick={() => {
                                const dep = dependencyFor(q);
                                setSendQueue((cur) =>
                                  cur.map((it) =>
                                    it.id === q.id
                                      ? { ...it, paused: null, afterTaskId: dep, syncAt: syncReqRef.current }
                                      : it,
                                  ),
                                );
                              }}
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
                            <CloseIcon size={16} />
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
                    data-testid="project-composer"
                    className={watchVisible ? 'p-2' : 'neu-composer p-2'}
                  >
                    {!watchVisible && <MascotLine here={project.project_id} />}
                    <textarea
                      ref={composerRef}
                      rows={1}
                      value={draftMsg}
                      onChange={(e) => setDraftMsg(e.target.value)}
                      onKeyDown={handleComposerKeyDown}
                      aria-label={t('messageField')}
                      placeholder={
                        sendingMsg
                          ? t('queuePlaceholder')
                          : selectedSession
                            ? activeSessionObj?.resumable === false
                              ? t('continueIn', { project: friendlyProjectName })
                              : t('replyHere')
                            : t('writeWhat', { project: friendlyProjectName })
                      }
                      className="block max-h-40 min-h-[44px] w-full resize-none bg-transparent px-2 py-2 text-[16px] leading-relaxed lb-text focus:outline-none sm:text-[15px]"
                    />
                    <div className="flex items-center justify-between gap-2">
                      <div className="flex min-w-0 items-center gap-1">
                        {!watchVisible && (
                          <MascotHub size={28} side="above" face={<Fellow archetype={activeFellow} size={28} />} />
                        )}
                        {selectedSession || isSimple ? (
                          <span
                            className="truncate px-1.5 text-xs lb-text-dim"
                            title={activeSessionObj?.resumable === false ? t('desktopResume') : t('nativeResume')}
                          >
                            {activeSessionObj?.resumable === false
                              ? t('desktopResume')
                              : isSimple
                                ? activeMeta.short
                                : activeSessionObj?.profile && claudeProfiles.length > 1 && activeSessionObj.source === 'claude-code'
                                  ? `${activeMeta.label}, ${profileLabel(activeSessionObj.profile)}`
                                  : activeMeta.label}
                          </span>
                        ) : (
                          <>
                            <QuietMenu
                              label={t('pickAgent')}
                              groups={engineMenu}
                              trigger={
                                <>
                                  <span className="truncate">{activeMeta.label}</span>
                                  <ChevronDownIcon size={16} className="shrink-0 lb-text-dim" />
                                </>
                              }
                              triggerClassName="lb-quiet-btn min-w-0 !gap-1 !px-2"
                              testId="project-engine-menu"
                            />
                            {activeSourceId === 'claude-code' && claudeProfiles.length > 1 && (
                              <select
                                value={draftProfile}
                                onChange={(e) => setDraftProfile(e.target.value)}
                                aria-label={t('newSessionAccount')}
                                className="lb-select"
                              >
                                {claudeProfiles.map((prof) => (
                                  <option key={prof.id} value={prof.id}>
                                    {profileLabel(prof.id)}
                                  </option>
                                ))}
                              </select>
                            )}
                          </>
                        )}
                      </div>
                      <div className="flex shrink-0 items-center gap-1">
                        <MicButton
                          key={selectedKey ?? 'new'}
                          onError={setSendError}
                          onTranscript={(text) => {
                            setDraftMsg((prev) => (prev.trim() ? `${prev.trimEnd()} ${text}` : text));
                            composerRef.current?.focus();
                          }}
                        />
                        <button
                          type="submit"
                          disabled={!draftMsg.trim()}
                          aria-label={sendingMsg ? t('queueIt') : t('sendMessage')}
                          title={sendingMsg ? t('queueIt') : t('sendMessage')}
                          className="lb-send"
                        >
                          <SendIcon size={18} />
                        </button>
                      </div>
                    </div>
                  </form>,
                )}
              </div>
            </div>
          </section>
        </div>
      )}

      {surfaceMode === 'code' && !isSimple && (
        <div className="lb-scroll-y min-w-0 flex-1 px-4 py-5 sm:px-10 sm:py-6">
          <div className="mx-auto w-full min-w-0 max-w-[62rem]">
            <div className="lb-tabs mb-6" role="group" aria-label={t('codeViews')}>
              <button type="button" className="lb-tab" aria-pressed={subTab === 'diffs'} onClick={() => setSubTab('diffs')}>
                {t('tabDiffs')}
                {projectWorktrees.length > 0 && (
                  <span className="lb-text-dim tabular-nums">{projectWorktrees.length}</span>
                )}
              </button>
              <button type="button" className="lb-tab" aria-pressed={subTab === 'tasks'} onClick={() => setSubTab('tasks')}>
                {t('tabRuns')}
              </button>
            </div>

            {subTab === 'tasks' && (
              <>
                <form onSubmit={handleLaunch}>
                  <label htmlFor="project-objective" className="block text-sm lb-text">
                    {t('delegateLabel')}
                  </label>
                  {project.is_git_repo === false ? (
                    <p className="mt-2 max-w-[60ch] text-sm leading-relaxed lb-text-muted">{t('notGit')}</p>
                  ) : (
                    <div className="mt-3 flex flex-col gap-2 sm:flex-row sm:items-center">
                      <div className="lb-field min-h-[40px] flex-1">
                        <input
                          id="project-objective"
                          value={objective}
                          onChange={(e) => setObjective(e.target.value)}
                          placeholder={t('describePlaceholder', { project: friendlyProjectName })}
                          className="!text-[16px] sm:!text-sm"
                        />
                      </div>
                      <div className="flex shrink-0 items-center justify-between gap-4">
                        <label className="inline-flex min-h-[40px] cursor-pointer items-center gap-2 text-xs lb-text-muted">
                          <input
                            type="checkbox"
                            checked={mergeGate}
                            onChange={(e) => setMergeGate(e.target.checked)}
                            className="accent-[color:var(--lb-accent)]"
                          />
                          {t('askBeforeMerge')}
                        </label>
                        <button
                          type="submit"
                          disabled={launching || !objective.trim()}
                          className="neu-btn-gold min-h-[36px] px-4 text-sm font-medium pointer-coarse:min-h-[44px]"
                        >
                          {launching ? t('launching') : t('run')}
                        </button>
                      </div>
                    </div>
                  )}
                  {launchError && (
                    <p role="alert" className="mt-2 text-sm text-[var(--lb-danger)]">
                      {launchError}
                    </p>
                  )}
                  {(project.test_cmd || project.lint_cmd) && (
                    <p className="mt-3 flex flex-wrap gap-x-5 gap-y-1 text-xs lb-text-dim">
                      {project.test_cmd && (
                        <span>
                          {t('testCmd')} <code className="lb-code">{project.test_cmd}</code>
                        </span>
                      )}
                      {project.lint_cmd && (
                        <span>
                          {t('lintCmd')} <code className="lb-code">{project.lint_cmd}</code>
                        </span>
                      )}
                    </p>
                  )}
                </form>

                <div className="mt-10 grid grid-cols-1 gap-x-10 gap-y-8 lg:grid-cols-[minmax(0,5fr)_minmax(0,7fr)]">
                  <section className="min-w-0">
                    <h2 className="mb-2 text-sm font-medium lb-text">{t('executionHistory')}</h2>
                    {projectTasks.length === 0 ? (
                      <p className="text-sm lb-text-muted">{t('noTasksFor', { project: friendlyProjectName })}</p>
                    ) : (
                      <div className="-mx-3 max-h-[56vh] overflow-y-auto">
                        {projectTasks.map((tk) => {
                          const selected = tk.task_id === selectedTaskId;
                          return (
                            <button
                              key={tk.task_id}
                              type="button"
                              aria-current={selected ? 'true' : undefined}
                              onClick={() => setSelectedTaskId(tk.task_id)}
                              className={`lb-row !block px-3 py-2.5 ${selected ? '!bg-[var(--lb-press)]' : ''}`}
                            >
                              <span className="line-clamp-2 text-xs leading-relaxed lb-text">{tk.objective}</span>
                              <span className="mt-1 flex flex-wrap items-center gap-x-3 gap-y-0.5 text-2xs lb-text-dim">
                                <span className="inline-flex items-center gap-1.5">
                                  <span aria-hidden="true" className="lb-dot" data-tone={taskTone(tk.status)} />
                                  {friendlyTaskStatus(tk.status)}
                                </span>
                                {tk.assigned_slot && <span>{tk.assigned_slot}</span>}
                                {tk.branch_name && <code className="lb-code truncate">{tk.branch_name}</code>}
                              </span>
                            </button>
                          );
                        })}
                      </div>
                    )}
                  </section>

                  <section className="min-w-0">
                    <div className="mb-2 flex min-h-[24px] items-center justify-between gap-2">
                      <h2 className="text-sm font-medium lb-text">{t('timeline')}</h2>
                      {selectedTask && !['DONE', 'FAILED', 'CANCELLED'].includes(selectedTask.status) && (
                        <button
                          type="button"
                          disabled={busyId === selectedTask.task_id}
                          onClick={() => void handleCancel(selectedTask.task_id)}
                          className="lb-quiet-btn !text-[var(--lb-danger)]"
                        >
                          {tc('cancel')}
                        </button>
                      )}
                    </div>
                    {taskEvents.length === 0 ? (
                      <p className="text-sm lb-text-muted">{t('selectTask')}</p>
                    ) : (
                      <ol className="max-h-[56vh] divide-y divide-[var(--lb-border)] overflow-y-auto">
                        {taskEvents.map((ev) => (
                          <li key={ev.seq_id} className="py-3 first:pt-0">
                            <div className="flex items-baseline justify-between gap-3 text-xs">
                              <span className="lb-text">{ev.event_type}</span>
                              <span className="shrink-0 text-2xs lb-text-dim tabular-nums">
                                {ev.tokens_in > 0 || ev.tokens_out > 0
                                  ? t('tokensInOut', { in: ev.tokens_in, out: ev.tokens_out })
                                  : `#${ev.seq_id}`}
                              </span>
                            </div>
                            <pre className="mt-1.5 overflow-x-auto whitespace-pre-wrap break-words font-mono text-2xs leading-relaxed lb-text-muted">
                              {JSON.stringify(ev.payload, null, 2)}
                            </pre>
                          </li>
                        ))}
                      </ol>
                    )}
                  </section>
                </div>
              </>
            )}

            {subTab === 'diffs' && (
              <section className="min-w-0">
                {projectWorktrees.length > 0 && (
                  <select
                    value={selectedDiffId ?? ''}
                    onChange={(e) => setSelectedDiffId(e.target.value || null)}
                    aria-label={t('worktreesOf', { project: friendlyProjectName })}
                    data-boxed
                    className="lb-select mb-4 font-mono"
                  >
                    {projectWorktrees.map((tk) => (
                      <option key={tk.task_id} value={tk.task_id}>
                        {tk.branch_name || tk.task_id} ({friendlyTaskStatus(tk.status)})
                      </option>
                    ))}
                  </select>
                )}

                {loadingDiff ? (
                  <div className="h-40 animate-pulse rounded-[10px] bg-[var(--lb-hover)]" />
                ) : !diff || !diff.patch ? (
                  <p className="text-sm lb-text-muted">{t('noDiff')}</p>
                ) : (
                  <div className="max-h-[70vh] overflow-auto rounded-[10px] border border-[var(--lb-border)] py-2 font-mono text-xs leading-5">
                    {diff.patch.split('\n').map((line, i) => {
                      let cls = 'lb-text-muted';
                      if (line.startsWith('+++') || line.startsWith('---')) cls = 'font-medium lb-text';
                      else if (line.startsWith('@@')) cls = 'lb-text-dim';
                      else if (line.startsWith('+')) cls = 'lb-diff-add';
                      else if (line.startsWith('-')) cls = 'lb-diff-del';
                      return (
                        <div key={i} className={`whitespace-pre px-4 ${cls}`}>
                          {line || ' '}
                        </div>
                      );
                    })}
                  </div>
                )}
              </section>
            )}
          </div>
        </div>
      )}
    </div>
  );
}

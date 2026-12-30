import { memo, useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import {
  ArrowLeft,
  ArrowUp,
  FileCode2,
  GitBranch,
  Play,
  Plus,
  RefreshCw,
  Search,
  Sparkles,
  Wrench,
  X,
} from 'lucide-react';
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
import { translate, useT } from '../../i18n';
import { common } from '../../i18n/messages/common';
import { projectsMsg } from '../../i18n/messages/projects';
import { LiveReply } from '../../live/LiveReply';
import { ToNewest } from '../../live/ToNewest';
import { useLiveTurnForTask, type LiveTurn } from '../../live/liveTurns';
import { useStickToBottom } from '../../live/useStickToBottom';
import { archetypeForSource, type Mood } from '../../mascot/crew';
import { sortSessionsActiveFirst } from '../../utils/projectRadar';
import type { UiMode } from '../../utils/uiMode';
import { fmtAgo, fmtIsoShort, getSourceMeta, SOURCE_META, STATUS_STYLE } from './projectHelpers';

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
  activeFellow,
  speakerName,
  isSimple,
  ranInternalStepsLabel,
  ranToolsLabel,
}: {
  messages: ExternalMessage[];
  activeFellow: ReturnType<typeof archetypeForSource>;
  speakerName: string;
  isSimple: boolean;
  ranInternalStepsLabel: string;
  ranToolsLabel: (tools: string) => string;
}) {
  return (
    <>
      {messages.map((m, idx) => {
        const isUser = m.role === 'user';
        return (
          <article
            key={`${idx}-${m.role}`}
            className={`lb-msg-row flex gap-3 ${isUser ? 'justify-end' : 'justify-start'}`}
          >
            {!isUser && (
              <div className="mt-0.5 flex h-8 w-8 shrink-0 items-center justify-center">
                <Fellow archetype={activeFellow} size={32} />
              </div>
            )}
            <div
              className={`min-w-0 ${
                isUser
                  ? 'neu-card lb-msg-bubble max-w-[88%] rounded-2xl rounded-tr-md px-4 py-3 sm:max-w-[78%]'
                  : 'min-w-0 flex-1 overflow-hidden'
              }`}
            >
              {!isUser && (
                <div className="mb-1 flex flex-wrap items-center gap-1.5 font-mono text-2xs">
                  <span className="font-semibold lb-text-accent">{speakerName}</span>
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
                  {m.timestamp && <span className="lb-text-dim tabular-nums">{fmtIsoShort(m.timestamp)}</span>}
                </div>
              )}
              {isUser ? (
                <>
                  <p className="whitespace-pre-wrap break-words text-[14px] leading-relaxed">{m.content}</p>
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
                      {isSimple ? ranInternalStepsLabel : ranToolsLabel(m.tools.join(', '))}
                    </p>
                  )}
                </div>
              )}
            </div>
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

export interface PendingExternalDispatch {
  id: number;
  text: string;
  source: ExternalSource;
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
}: ProjectSessionsPaneProps) {
  const t = useT(projectsMsg);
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
          subline={`${srcShort} · ${friendlyProjectName}`}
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
        subline={`${getSourceMeta(f.source).short} · ${t('stepCount', { n: f.steps })}`}
        tail={!f.ok && !f.cancelled ? f.error : null}
      />
    );
  }

  return (
    <div className="flex min-h-0 w-full flex-1 flex-col overflow-hidden">
      {!isSimple && surfaceMode === 'code' && (
        <div className="flex flex-wrap items-center justify-between gap-2 border-b border-[var(--lb-border)] px-3 py-1.5 sm:px-5">
          <div className="neu-well inline-flex max-w-full gap-0.5 overflow-x-auto rounded-[var(--lb-radius-btn)] p-0.5 font-mono text-2xs [overscroll-behavior-x:contain]">
            <button
              type="button"
              onClick={() => setSubTab('diffs')}
              className={`shrink-0 rounded-[calc(var(--lb-radius-btn)-2px)] px-2.5 py-1 transition ${
                subTab === 'diffs' ? 'neu-active lb-text-accent font-semibold' : 'lb-text-muted'
              }`}
            >
              {t('tabDiffs')}{projectWorktrees.length > 0 ? ` · ${projectWorktrees.length}` : ''}
            </button>
            <button
              type="button"
              onClick={() => setSubTab('tasks')}
              className={`shrink-0 rounded-[calc(var(--lb-radius-btn)-2px)] px-2.5 py-1 transition ${
                subTab === 'tasks' ? 'neu-active lb-text-accent font-semibold' : 'lb-text-muted'
              }`}
            >
              {t('tabWorktrees')}
            </button>
          </div>
        </div>
      )}

      {subTab === 'conversations' && (
        <div className="flex min-h-0 w-full min-w-0 flex-1 overflow-hidden">
          <aside
            className={`lb-sidebar-surface flex h-full w-full min-w-0 flex-col overflow-hidden border-r lg:w-80 lg:shrink-0 ${
              mobileShowChat ? 'hidden lg:flex' : 'flex'
            }`}
          >
            {projectSessions.length > 0 && (
              <div className="space-y-2 border-b border-[var(--lb-border)] p-3">
                <div className="flex flex-wrap items-center gap-1.5">
                  {!isSimple && (
                    <select
                      value={sessionFilter}
                      onChange={(e) => setSessionFilter(e.target.value as typeof sessionFilter)}
                      aria-label={t('filterByEngine')}
                      className="neu-well min-w-0 flex-1 rounded-lg px-2 py-1.5 text-xs lb-text-muted focus:outline-none"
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
                  {!isSimple && claudeProfiles.length > 1 && (
                    <select
                      value={profileFilter}
                      onChange={(e) => {
                        const next = e.target.value;
                        setProfileFilter(next);
                        if (next !== 'all') {
                          setSessionFilter('claude-code');
                          setDraftProfile(next);
                        }
                      }}
                      aria-label={t('filterByAccount')}
                      className="neu-well min-w-0 flex-1 rounded-lg px-2 py-1.5 font-mono text-2xs lb-text-muted focus:outline-none"
                    >
                      <option value="all">{t('allAccounts')}</option>
                      {claudeProfiles.map((prof) => {
                        const cnt = projectSessions.filter(
                          (x) => x.source === 'claude-code' && x.profile === prof.id,
                        ).length;
                        return (
                          <option key={prof.id} value={prof.id}>
                            {prof.id.toUpperCase()} · {cnt}
                          </option>
                        );
                      })}
                    </select>
                  )}
                  <button
                    type="button"
                    onClick={() => {
                      openNew();
                      setMobileShowChat(true);
                    }}
                    title={t('newConversation')}
                    aria-label={t('newConversation')}
                    className={`neu-btn-gold inline-flex shrink-0 items-center gap-1 rounded-[var(--lb-radius-btn)] px-2.5 text-xs font-semibold ${
                      isSimple ? 'h-10' : 'h-8'
                    }`}
                  >
                    <Plus className="h-3.5 w-3.5" />
                    <span>{t('newShort')}</span>
                  </button>
                  <button
                    type="button"
                    onClick={() => void loadProjectSessions(project.project_id)}
                    title={t('reloadSessions')}
                    aria-label={t('reloadConversations')}
                    className={`neu-btn flex shrink-0 items-center justify-center rounded-lg lb-text-muted ${
                      isSimple ? 'h-10 w-10' : 'h-8 w-8'
                    }`}
                  >
                    <RefreshCw className={`h-3.5 w-3.5 ${loadingSessions ? 'animate-spin' : ''}`} />
                  </button>
                </div>
                <div className="relative w-full">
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
                      isSimple ? 'min-h-[40px] py-2 text-[16px] sm:text-xs' : 'py-1.5 text-xs'
                    }`}
                  />
                </div>
              </div>
            )}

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
                    {projectSessions.length === 0 ? t('noConversationsYet') : t('noConversationsFilter')}
                  </p>
                  <button
                    type="button"
                    onClick={() => {
                      openNew();
                      setMobileShowChat(true);
                    }}
                    className="neu-btn-gold mt-3 inline-flex min-h-[38px] pointer-coarse:min-h-[44px] items-center gap-1 rounded-[var(--lb-radius-btn)] px-3.5 py-1.5 text-xs font-semibold"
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
                    (turn) =>
                      turn.project_id === project.project_id &&
                      turn.source === s.source &&
                      (turn.session_id === s.session_id || turn.handed_off_from === s.session_id),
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
                        <span aria-hidden="true" className="absolute inset-y-2 left-0 w-[2px] bg-[color:var(--lb-accent)]" />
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
                        {!isSimple &&
                          claudeProfiles.length > 1 &&
                          s.source === 'claude-code' &&
                          s.profile && (
                            <span className="rounded-[4px] border border-[var(--lb-border-strong)] px-1 font-mono text-[10px] uppercase lb-text-muted">
                              {s.profile.toUpperCase()}
                            </span>
                          )}
                        {!isSimple && s.source === 'antigravity' && s.resumable === false && <span>· Desktop</span>}
                        <span className="ml-auto tabular-nums">{fmtAgo(s.updated_at)}</span>
                      </div>
                    </button>
                  );
                })
              )}
            </div>
          </aside>

          <section
            className={`flex min-w-0 flex-1 flex-col overflow-hidden ${
              mobileShowChat ? 'flex' : 'hidden lg:flex'
            }`}
          >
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
                <span className={`lb-tag shrink-0 ${activeMeta.badge}`}>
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

            <div ref={scrollRef} className="lb-scroll-y min-w-0 flex-1 px-3 py-4 sm:px-6">
              <div ref={contentRef} className="mx-auto flex w-full min-w-0 max-w-3xl flex-col">
                {!selectedSession && !sendingMsg && !transcript?.messages.length ? (
                  <div data-welcome className="my-auto py-3 text-center">
                    {isSimple && <Fellow archetype={archetypeForSource('claude-code')} size={80} className="mx-auto" />}
                    <h2 className="text-lg font-bold">{friendlyProjectName}</h2>
                    <p className="mt-1 text-xs lb-text-muted">
                      {isSimple ? t('pickSimple') : t('pickDev')}
                    </p>

                    {!isSimple && (
                      <div className="mt-4 grid grid-cols-1 gap-2 sm:grid-cols-2">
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
                                className={`flex items-center gap-2.5 rounded-xl px-2.5 py-2 text-left transition ${
                                  chosen
                                    ? 'neu-active border-[color:var(--lb-accent)]/50'
                                    : 'neu-card hover:border-[var(--lb-border)]'
                                }`}
                              >
                                <Fellow archetype={archetypeForSource(src)} size={30} className="shrink-0" />
                                <span className="min-w-0">
                                  <span className="block truncate text-xs font-semibold">{meta.label}</span>
                                  <span className="block truncate text-2xs lb-text-muted">
                                    {typeof meta.subtitle === 'string' ? meta.subtitle : t(meta.subtitle.key)}
                                  </span>
                                </span>
                              </button>
                            );
                          },
                        )}
                      </div>
                    )}

                    {followUps.length > 0 && (
                      <div className="mt-4 text-left">
                        <p className="mb-2 font-mono text-2xs font-semibold uppercase tracking-[0.1em] lb-text-accent">
                          {t('projectFollowUpsTitle')}
                        </p>
                        <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
                          {followUps.slice(0, 3).map((fu) => (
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
                              className="neu-card flex flex-col justify-between gap-1.5 rounded-xl border border-[color:var(--lb-accent)]/25 p-3 text-left transition hover:border-[color:var(--lb-accent)]/55"
                            >
                              <span className="line-clamp-1 text-xs font-semibold lb-text">
                                {fu.title.replace(/`/g, '')}
                              </span>
                              <span className="line-clamp-2 text-2xs lb-text-muted">
                                {fu.reason.replace(/`/g, '')}
                              </span>
                              <span className="flex flex-wrap gap-1">
                                {fu.evidence.slice(0, 2).map((ev) => {
                                  let label = ev;
                                  if (ev === 'done:48h') label = t('evidenceDone48h');
                                  else if (ev === 'git:pending') label = t('evidenceGitPending');
                                  else if (ev.startsWith('git:')) label = t('evidenceBranch', { branch: ev.slice(4) });
                                  else if (ev.startsWith('changed:')) {
                                    const n = Number(ev.slice(8)) || 0;
                                    label = t('evidenceChanged', { n });
                                  } else if (ev.startsWith('ahead:')) {
                                    const n = Number(ev.slice(6)) || 0;
                                    label = t('evidenceAhead', { n });
                                  } else if (ev.startsWith('merge:')) label = t('evidenceMerge', { key: ev.slice(6) });
                                  else if (ev.startsWith('swarm:')) label = 'swarm';
                                  else if (ev.startsWith('file:')) label = ev.slice(5);
                                  else if (ev.startsWith('signal:')) label = ev.slice(7);
                                  return (
                                    <span
                                      key={ev}
                                      className="rounded bg-[var(--lb-surface-hi)] px-1.5 py-0.5 font-mono text-[10px] lb-text-dim"
                                    >
                                      {label}
                                    </span>
                                  );
                                })}
                              </span>
                            </button>
                          ))}
                        </div>
                      </div>
                    )}

                    <div className="mt-3 grid grid-cols-1 gap-2 pb-8 sm:grid-cols-2">
                      {(isSimple
                        ? [t('promptSimple1'), t('promptSimple2')]
                        : [t('promptDev1'), t('promptDev2')]
                      ).map((prompt) => (
                        <button
                          key={prompt}
                          type="button"
                          onClick={() => void handleSendSessionMessage(prompt)}
                          className="neu-card min-h-[46px] rounded-xl p-3 text-left text-sm leading-snug transition hover:border-[color:var(--lb-accent)]/35 sm:text-xs"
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
                    <p className="mt-2 text-xs lb-text-muted">{t('transcriptHint')}</p>
                  </div>
                ) : (
                  <div className="space-y-4 pb-4">
                    {transcript?.truncated && (
                      <p className="neu-well rounded-xl px-3 py-2 text-center font-mono text-2xs lb-text-muted">
                        {t('showingLast', { n: transcript.messages.length })}
                      </p>
                    )}

                    {(transcript?.messages ?? []).length === 0 && !sendingMsg ? (
                      <p className="py-10 text-center text-xs lb-text-dim">{t('noTextMessages')}</p>
                    ) : (
                      <TranscriptMessageList
                        messages={transcript?.messages ?? []}
                        activeFellow={activeFellow}
                        speakerName={isSimple ? activeMeta.short : activeMeta.label}
                        isSimple={isSimple}
                        ranInternalStepsLabel={t('ranInternalSteps')}
                        ranToolsLabel={ranToolsLabel}
                      />
                    )}

                    {paneUserMsg && !promptLanded && (
                      <article className="lb-msg-row flex justify-end">
                        <div className="neu-card lb-msg-bubble max-w-[86%] rounded-2xl rounded-tr-md px-4 py-3 opacity-90 sm:max-w-[76%]">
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
                    {!watchVisible && <MascotLine here={project.project_id} />}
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
                        className="max-h-36 min-h-[40px] w-full resize-none bg-transparent px-2.5 py-1.5 text-[16px] leading-relaxed focus:outline-none sm:text-sm"
                      />
                    </div>
                    <div className="mt-1 flex flex-wrap items-center justify-between gap-x-2 gap-y-1.5 px-1.5 pt-1">
                      <div className="flex min-w-0 flex-wrap items-center gap-1.5 text-xs lb-text-dim">
                        <span className={`h-2 w-2 shrink-0 rounded-full ${activeMeta.dot}`} />
                        {isSimple ? (
                          <span className="truncate">
                            {selectedSession
                              ? t('continuesIn', { project: friendlyProjectName })
                              : t('newConvDot', { project: friendlyProjectName })}
                          </span>
                        ) : (
                          <>
                            <span className="shrink-0 font-mono text-2xs">{activeMeta.label}</span>
                            {!selectedSession &&
                              activeSourceId === 'claude-code' &&
                              claudeProfiles.length > 1 && (
                                <select
                                  value={draftProfile}
                                  onChange={(e) => setDraftProfile(e.target.value)}
                                  aria-label={t('newSessionAccount')}
                                  className="neu-well shrink-0 rounded-[var(--lb-radius-btn)] px-1.5 py-0.5 font-mono text-2xs uppercase lb-text-accent focus:outline-none"
                                >
                                  {claudeProfiles.map((prof) => (
                                    <option key={prof.id} value={prof.id}>
                                      {prof.id.toUpperCase()}
                                    </option>
                                  ))}
                                </select>
                              )}
                            {selectedSession &&
                              claudeProfiles.length > 1 &&
                              activeSessionObj?.source === 'claude-code' &&
                              activeSessionObj.profile && (
                                <span className="rounded-[4px] border border-[var(--lb-border-strong)] px-1.5 py-0.5 font-mono text-2xs uppercase lb-text-muted">
                                  {activeSessionObj.profile.toUpperCase()}
                                </span>
                              )}
                            {activeSessionObj?.resumable === false ? (
                              <span className="truncate font-mono text-2xs lb-text-accent">
                                {t('desktopResume')}
                              </span>
                            ) : (
                              selectedSession && (
                                <span className="hidden truncate font-mono text-2xs sm:inline">
                                  · {t('nativeResume')}
                                </span>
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
                  </form>,
                )}
              </div>
            </div>
          </section>
        </div>
      )}

      {subTab === 'tasks' && (
        <div className="lb-scroll-y min-w-0 flex-1 px-3 py-4 sm:px-6">
          <div className="mx-auto w-full min-w-0 max-w-5xl space-y-4">
            <section className="neu-panel rounded-2xl p-4">
              {(project.test_cmd || project.lint_cmd) && (
                <div className="mb-3 flex flex-wrap gap-2 font-mono text-2xs">
                  {project.test_cmd && (
                    <span className="inline-flex items-center gap-1.5 text-[var(--lb-text-muted)]">
                      <Wrench className="h-3 w-3 text-[color:var(--lb-accent)]" />
                      test: {project.test_cmd}
                    </span>
                  )}
                  {project.lint_cmd && (
                    <span className="inline-flex items-center gap-1.5 text-[var(--lb-text-muted)]">
                      lint: {project.lint_cmd}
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
                {project.is_git_repo === false ? (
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
                      placeholder={t('describePlaceholder', { project: project.project_id })}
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
                    {t('noTasksFor', { project: project.project_id })}
                  </p>
                ) : (
                  <div className="max-h-[52vh] space-y-2 overflow-y-auto pr-1">
                    {projectTasks.map((tk) => {
                      const selected = tk.task_id === selectedTaskId;
                      return (
                        <button
                          key={tk.task_id}
                          type="button"
                          onClick={() => setSelectedTaskId(tk.task_id)}
                          className={`block w-full rounded-xl p-3 text-left transition ${
                            selected ? 'neu-active' : 'neu-well hover:border-[var(--lb-border)]'
                          }`}
                        >
                          <div className="flex items-center justify-between gap-2">
                            <span className="truncate font-mono text-2xs text-[var(--lb-text-dim)]">
                              {tk.task_id}
                            </span>
                            <span
                              className={`lb-tag shrink-0 font-mono !text-2xs ${
                                STATUS_STYLE[tk.status] ?? 'lb-badge-neutral'
                              }`}
                            >
                              {tk.status}
                            </span>
                          </div>
                          <p className="mt-1.5 line-clamp-2 text-xs text-[var(--lb-text)]">{tk.objective}</p>
                          <div className="mt-2 flex flex-wrap items-center gap-2 font-mono text-2xs text-[var(--lb-text-dim)]">
                            <span>{tk.role}</span>
                            {tk.assigned_slot && (
                              <span className="text-[color:var(--lb-accent)]">{tk.assigned_slot}</span>
                            )}
                            {tk.branch_name && (
                              <span className="inline-flex items-center gap-0.5 text-emerald-300/90">
                                <GitBranch className="h-3 w-3" />
                                {tk.branch_name}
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
                      <div key={ev.seq_id} className="neu-well p-2.5">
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

      {subTab === 'diffs' && (
        <div className="lb-scroll-y min-w-0 flex-1 px-3 py-4 sm:px-6">
          <section className="neu-card mx-auto w-full min-w-0 max-w-5xl overflow-hidden rounded-2xl p-4">
            <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
              <div className="flex items-center gap-2">
                <FileCode2 className="h-4 w-4 text-[color:var(--lb-accent)]" />
                <h2 className="font-mono text-2xs font-semibold uppercase tracking-[0.12em] text-[var(--lb-text)]">
                  {t('worktreesOf', { project: project.project_id })}
                </h2>
              </div>
              {projectWorktrees.length > 0 && (
                <select
                  value={selectedDiffId ?? ''}
                  onChange={(e) => setSelectedDiffId(e.target.value || null)}
                  className="neu-well min-w-0 max-w-full rounded-lg px-2.5 py-1.5 font-mono text-xs text-[color:var(--lb-gold-hi)] focus:outline-none"
                >
                  {projectWorktrees.map((tk) => (
                    <option key={tk.task_id} value={tk.task_id}>
                      {tk.branch_name || tk.task_id} ({tk.status})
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

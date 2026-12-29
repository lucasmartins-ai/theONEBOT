import { memo, useCallback, useEffect, useRef, useState } from 'react';
import {
  AlertTriangle,
  ArrowUp,
  Check,
  Copy,
  Database,
  FolderGit2,
  HeartPulse,
  Minimize2,
  Shield,
  ShieldAlert,
  SlidersHorizontal,
  Smartphone,
  Sparkles,
  Undo2,
  Zap,
} from 'lucide-react';
import {
  api,
  ApiError,
  type ApprovalItem,
  type ProjectInfo,
  type SlotStatus,
  type TaskItem,
  type ThreadMessage,
  type ThreadSummary,
} from '../api/client';
import { MascotBody } from '../components/CompanionMascot';
import { MascotHub, MascotLine } from '../components/MascotHub';
import { RingEmblem } from '../components/RingEmblem';
import { AgentWatch, eyeStateFor, headlineFor } from '../components/AgentWatch';
import { MarkdownMessage } from '../components/MarkdownMessage';
import { MicButton } from '../components/MicButton';
import { useTheme } from '../theme/ThemeProvider';
import { LiveReply } from '../live/LiveReply';
import { TurnTrail } from '../live/TurnTrail';
import { ToNewest } from '../live/ToNewest';
import {
  useLiveTurnForTask,
  useLiveTurnForThread,
  useTurnSteps,
  visibleThreadTurn,
} from '../live/liveTurns';
import { useStickToBottom } from '../live/useStickToBottom';
import { approvalOutcome, approvalParts, approvalReason, friendlyToolLabel } from '../utils/humanize';
import { newPending, unsavedMessages, wasSaved, type PendingMessage } from '../utils/pendingMessages';
import type { UiMode } from '../utils/uiMode';
import { getLocale, useT } from '../i18n';
import { common } from '../i18n/messages/common';
import { threadsMsg } from '../i18n/messages/threads';

interface ThreadsViewProps {
  activeId: string | null;
  slots: SlotStatus[];
  projects: ProjectInfo[];
  approvals: ApprovalItem[];
  tasks: TaskItem[];
  liveEventVersion: number;
  injectedSnippet: { id: number; text: string } | null;
  uiMode: UiMode;
  healthIssuesCount?: number;
  onConsumeSnippet: () => void;
  onThreadChanged: () => void;
  onCreateThread: (title?: string) => Promise<string>;
  onOpenProject: (projectId: string) => void;
  onOpenMemory: () => void;
  onOpenHealth?: () => void;
  onOpenApprovals?: () => void;
  onOpenProjects?: () => void;
  onOpenSetup?: () => void;
}

function fmtTime(epochSecs: number): string {
  if (!epochSecs) return '';
  try {
    return new Date(epochSecs * 1000).toLocaleTimeString(getLocale(), {
      hour: '2-digit',
      minute: '2-digit',
    });
  } catch {
    return '';
  }
}

const SavedAssistantTrail = memo(function SavedAssistantTrail({
  taskId,
}: {
  taskId: string;
}) {
  const stepsByTask = useTurnSteps();
  const live = useLiveTurnForTask(taskId);
  return <TurnTrail steps={stepsByTask[taskId] ?? []} notes={live?.notes ?? []} open={Boolean(live)} />;
});

const ThreadMessageRow = memo(function ThreadMessageRow({
  m,
  isSimple,
  copied,
  noTextLabel,
  copyReplyLabel,
  onCopy,
}: {
  m: ThreadMessage;
  isSimple: boolean;
  copied: boolean;
  noTextLabel: string;
  copyReplyLabel: string;
  onCopy: (msgId: number, content: string) => void;
}) {
  if (m.role === 'system') {
    return (
      <article className="lb-msg-row flex w-full min-w-0 justify-center">
        <div className="neu-well flex max-w-2xl items-start gap-2 rounded-xl border border-amber-400/25 px-3.5 py-2.5 text-xs text-amber-100/90">
          <AlertTriangle aria-hidden="true" className="mt-0.5 h-3.5 w-3.5 shrink-0 text-amber-400" />
          <div className="min-w-0 flex-1">
            <p className="whitespace-pre-wrap break-words [overflow-wrap:anywhere] leading-relaxed">
              {/* The icon beside it already says it is a warning. */}
              {m.content.replace(/^(?:❌|⚠️?)\s*/u, '')}
            </p>
            <div className="mt-1 font-mono text-2xs lb-text-dim tabular-nums">
              {fmtTime(m.created_at)}
            </div>
          </div>
        </div>
      </article>
    );
  }
  const isUser = m.role === 'user';
  return (
    <article className={`lb-msg-row flex w-full min-w-0 gap-2.5 sm:gap-3 ${isUser ? 'justify-end' : 'justify-start'}`}>
      {!isUser && (
        <div className="neu-well mt-0.5 flex h-8 w-8 shrink-0 items-center justify-center rounded-xl">
          <RingEmblem className="h-5 w-5" />
        </div>
      )}

      <div
        className={`min-w-0 ${
          isUser
            ? 'neu-card lb-msg-bubble max-w-[86%] rounded-2xl rounded-tr-md px-4 py-3 sm:max-w-[76%]'
            : 'min-w-0 flex-1 overflow-hidden'
        }`}
      >
        {!isUser && (
          <div className="mb-1.5 flex flex-wrap items-center justify-between gap-2 text-xs">
            <div className="flex flex-wrap items-center gap-2">
              <span translate="no" className="font-semibold lb-text-accent">
                theONEBOT
              </span>
              {!isSimple && m.slot_id && (
                <span className="inline-flex items-center gap-1 font-mono text-2xs">
                  <Sparkles className="h-2.5 w-2.5 lb-text-accent" />
                  {m.slot_id}
                </span>
              )}
              {!isSimple && (m.tokens_in > 0 || m.tokens_out > 0) && (
                <span className="font-mono text-2xs lb-text-dim tabular-nums">
                  {m.tokens_in}→{m.tokens_out}t
                </span>
              )}
              <span className="font-mono text-2xs lb-text-dim tabular-nums">
                {fmtTime(m.created_at)}
              </span>
            </div>

            {m.content.trim() && (
              <button
                type="button"
                onClick={() => onCopy(m.msg_id, m.content)}
                aria-label={copyReplyLabel}
                className="lb-hit inline-flex items-center gap-1 rounded-md px-1.5 py-0.5 lb-text-muted transition hover:bg-[var(--lb-surface-hi)]"
              >
                {copied ? <Check className="h-3 w-3 text-emerald-400" /> : <Copy className="h-3 w-3" />}
              </button>
            )}
          </div>
        )}

        {isUser ? (
          <>
            <p className="whitespace-pre-wrap break-words [overflow-wrap:anywhere] text-[14.5px] leading-relaxed">
              {m.content}
            </p>
            <div className="mt-1 text-right font-mono text-2xs lb-text-dim tabular-nums">
              {fmtTime(m.created_at)}
            </div>
          </>
        ) : (
          <div className="lb-reply neu-card min-w-0 max-w-full overflow-hidden px-3.5 py-3 sm:px-4">
            {m.task_id && <SavedAssistantTrail taskId={m.task_id} />}
            {m.content.trim() ? (
              <MarkdownMessage content={m.content} />
            ) : (
              <p className="font-mono text-xs italic lb-text-dim">{noTextLabel}</p>
            )}
          </div>
        )}
      </div>
    </article>
  );
});

/** Text kept while the user goes to "Get started" and back: this view unmounts. */
let carriedDraft = '';

export function ThreadsView({
  activeId,
  slots,
  projects,
  approvals,
  tasks,
  liveEventVersion,
  injectedSnippet,
  uiMode,
  healthIssuesCount = 0,
  onConsumeSnippet,
  onThreadChanged,
  onCreateThread,
  onOpenProject,
  onOpenMemory,
  onOpenHealth,
  onOpenApprovals,
  onOpenProjects,
  onOpenSetup,
}: ThreadsViewProps) {
  const t = useT(threadsMsg);
  const tc = useT(common);
  const isSimple = uiMode === 'simple';
  const [activeThread, setActiveThread] = useState<ThreadSummary | null>(null);
  const [messages, setMessages] = useState<ThreadMessage[]>([]);
  const [loadingMsgs, setLoadingMsgs] = useState(false);
  const [draft, setDraft] = useState(() => carriedDraft);
  useEffect(() => {
    carriedDraft = '';
  }, []);
  const [role, setRole] = useState<'chat' | 'architect' | 'small_task'>('chat');
  const [mirrorWhatsapp, setMirrorWhatsapp] = useState(true);
  const [lastCacheTokens, setLastCacheTokens] = useState<number | null>(null);
  // Messages on their way. The composer stays usable while a turn runs: a second
  // message is steered into the running turn by the daemon.
  const [pending, setPending] = useState<PendingMessage[]>([]);
  const sending = pending.length > 0;
  const stepsByTask = useTurnSteps();
  const threadTurn = useLiveTurnForThread(activeId);
  const [error, setError] = useState<string | null>(null);
  const [decidingApprovalId, setDecidingApprovalId] = useState<string | null>(null);
  const [approvalNotice, setApprovalNotice] = useState<string | null>(null);
  // Why the last message got no answer. Kept apart from `error`, which every
  // live refresh clears.
  const [turnNotice, setTurnNotice] = useState<{
    kind: 'error' | 'setup';
    text: string;
  } | null>(null);
  const [cancellingId, setCancellingId] = useState<string | null>(null);
  const [copiedId, setCopiedId] = useState<number | null>(null);
  const [showControls, setShowControls] = useState(false);
  const [optimizing, setOptimizing] = useState(false);
  const [undoDraft, setUndoDraft] = useState<string | null>(null);
  const [optSummary, setOptSummary] = useState<{ saved: number; method: string } | null>(null);
  const [nowTick, setNowTick] = useState(() => Math.floor(Date.now() / 1000));
  const { preferences } = useTheme();

  useEffect(() => {
    const id = window.setInterval(() => setNowTick(Math.floor(Date.now() / 1000)), 15_000);
    return () => window.clearInterval(id);
  }, []);

  const { scrollRef, contentRef, away, toBottom } = useStickToBottom(activeId);
  const messagesRef = useRef(messages);
  messagesRef.current = messages;
  const textareaRef = useRef<HTMLTextAreaElement | null>(null);
  const activeIdRef = useRef<string | null>(activeId);
  activeIdRef.current = activeId;
  const loadedThreadIdRef = useRef<string | null>(null);
  const loadedMessagesThreadRef = useRef<string | null>(null);
  const mountedRef = useRef(true);
  const msgInFlightThreadRef = useRef<string | null>(null);
  const msgQueuedRef = useRef(false);
  const msgEpochRef = useRef(0);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  // Consume injected memory snippet exactly once
  useEffect(() => {
    if (!injectedSnippet) return;
    setDraft((prev) => (prev ? `${prev}\n${injectedSnippet.text}` : injectedSnippet.text));
    onConsumeSnippet();
    textareaRef.current?.focus();
  }, [injectedSnippet, onConsumeSnippet]);

  // Immediately clear stale thread state whenever activeId switches
  useEffect(() => {
    if (loadedThreadIdRef.current !== activeId) {
      loadedMessagesThreadRef.current = null;
      setActiveThread(null);
      setMessages([]);
      setShowControls(false);
      setError(null);
      setApprovalNotice(null);
      setTurnNotice(null);
      loadedThreadIdRef.current = activeId;
    }
  }, [activeId]);

  // Fetch messages for active thread (coalesced per thread so SSE bursts never starve completion)
  useEffect(() => {
    if (!activeId) {
      msgEpochRef.current += 1;
      msgInFlightThreadRef.current = null;
      msgQueuedRef.current = false;
      loadedMessagesThreadRef.current = null;
      setActiveThread(null);
      setMessages([]);
      setLoadingMsgs(false);
      return;
    }
    const requestedId = activeId;
    if (loadedMessagesThreadRef.current !== requestedId || messagesRef.current.length === 0) {
      setLoadingMsgs(true);
    }
    if (msgInFlightThreadRef.current === requestedId) {
      msgQueuedRef.current = true;
      return;
    }
    const loadThread = (id: string, isTrailing: boolean) => {
      const epoch = isTrailing ? msgEpochRef.current : ++msgEpochRef.current;
      msgInFlightThreadRef.current = id;
      msgQueuedRef.current = false;
      api
        .threadMessages(id)
        .then((r) => {
          if (!mountedRef.current || activeIdRef.current !== id || msgEpochRef.current !== epoch) {
            return;
          }
          loadedMessagesThreadRef.current = id;
          setActiveThread(r.thread);
          setMessages(r.messages);
          setError(null);
        })
        .catch((err) => {
          if (!mountedRef.current || activeIdRef.current !== id || msgEpochRef.current !== epoch) {
            return;
          }
          setError(err instanceof Error ? err.message : String(err));
        })
        .finally(() => {
          if (mountedRef.current && activeIdRef.current === id && msgEpochRef.current === epoch) {
            setLoadingMsgs(false);
          }
          if (msgInFlightThreadRef.current === id) {
            msgInFlightThreadRef.current = null;
            if (mountedRef.current && msgQueuedRef.current && activeIdRef.current === id) {
              loadThread(id, true);
            }
          }
        });
    };
    loadThread(requestedId, false);
  }, [activeId, liveEventVersion]);

  // Auto-resize textarea cleanly without showing an empty single-line scrollbar
  useEffect(() => {
    const el = textareaRef.current;
    if (!el) return;
    el.style.height = 'auto';
    const nextH = Math.min(el.scrollHeight, 168);
    el.style.height = `${nextH}px`;
    el.style.overflowY = el.scrollHeight > 168 ? 'auto' : 'hidden';
  }, [draft]);

  const optimizeDraft = async () => {
    const text = draft.trim();
    if (!text || optimizing || sending) return;
    setOptimizing(true);
    setError(null);
    try {
      const res = await api.optimizeComposer(text);
      if (res.optimized_text && res.optimized_text !== draft) {
        setUndoDraft(draft);
        setDraft(res.optimized_text);
      }
      setOptSummary({ saved: res.estimated_tokens_saved, method: res.method });
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setOptimizing(false);
    }
  };

  // Set while a long message is being shortened or its conversation created: a second
  // Enter must not send it twice, nor open a second conversation.
  const preparingRef = useRef(false);
  const sendText = async (rawText: string) => {
    let text = rawText.trim();
    if (!text || preparingRef.current) return;
    preparingRef.current = true;
    const originatingId = activeId;
    const matchedThread =
      activeThread && activeThread.thread_id === originatingId ? activeThread : null;
    setError(null);
    setTurnNotice(null);
    setUndoDraft(null);
    setOptSummary(null);

    // Optional auto-LCC compaction (0 LLM tokens) when configured threshold is exceeded.
    const autoThresh = preferences.autoOptimizeThresholdChars;
    if (autoThresh > 0 && text.length >= autoThresh) {
      try {
        const opt = await api.optimizeComposer(text, Math.max(2000, Math.floor(autoThresh * 0.75)));
        if (opt.optimized_text.trim().length > 0 && opt.estimated_tokens_saved > 0) {
          text = opt.optimized_text.trim();
          setOptSummary({ saved: opt.estimated_tokens_saved, method: opt.method });
        }
      } catch {
        // Fail-open to original text only if optimizer itself is unavailable; DLP blocks surface clearly.
      }
    }
    if (originatingId) preparingRef.current = false;

    // Anything typed while the message was being optimized stays.
    setDraft((typed) => (typed.trim() === rawText.trim() ? '' : typed));
    let entry = newPending(
      originatingId,
      text,
      activeIdRef.current === originatingId ? messagesRef.current : [],
      watchMode === null,
    );
    setPending((list) => [...list, entry]);
    toBottom('smooth');

    let targetThreadId = originatingId;
    let delivered = false;
    let onScreen = true;
    try {
      if (!targetThreadId) {
        const title = text.length > 42 ? `${text.slice(0, 42)}…` : text;
        targetThreadId = await onCreateThread(title).finally(() => {
          preparingRef.current = false;
        });
        entry = { ...entry, threadId: targetThreadId };
        setPending((list) => list.map((p) => (p.tempId === entry.tempId ? entry : p)));
      }
      const shouldMirror = matchedThread?.channel === 'whatsapp' && mirrorWhatsapp;
      const res = await api.sendMessage(targetThreadId, text, role, shouldMirror);
      delivered = true;
      if (activeIdRef.current === targetThreadId) {
        setLastCacheTokens(res.usage?.cache_read_tokens ?? null);
        const r = await api.threadMessages(targetThreadId);
        if (activeIdRef.current === targetThreadId) {
          setActiveThread(r.thread);
          setMessages(r.messages);
        }
      }
      onThreadChanged();
    } catch (err) {
      // The connection can drop while the turn goes on (sleep, network change). When
      // the message is already saved there is nothing to send again.
      const lostConnection = !delivered && !(err instanceof ApiError) && targetThreadId !== null;
      const latest =
        lostConnection && targetThreadId ? await api.threadMessages(targetThreadId).catch(() => null) : null;
      const running = delivered || (latest !== null && wasSaved(entry, latest.messages));
      // A first message creates its thread, so the open one is the target by now.
      if (running) {
        if (latest && activeIdRef.current === targetThreadId) {
          setActiveThread(latest.thread);
          setMessages(latest.messages);
        }
        // Not read back yet: the bubble stays until the saved copy arrives.
        onScreen = latest !== null;
        onThreadChanged();
      } else if (activeIdRef.current === targetThreadId || activeIdRef.current === originatingId) {
        setTurnNotice({
          kind: err instanceof ApiError && err.status === 424 ? 'setup' : 'error',
          text: err instanceof Error ? err.message : String(err),
        });
        // Keep anything typed while the failed message was on its way.
        setDraft((typed) => (typed.trim() ? `${text}\n\n${typed}` : text));
      }
    } finally {
      if (onScreen) setPending((list) => list.filter((p) => p.tempId !== entry.tempId));
    }
  };

  const handleSubmit = (e: React.FormEvent) => {
    e.preventDefault();
    void sendText(draft);
  };

  const handleKeyDown = (e: React.KeyboardEvent<HTMLTextAreaElement>) => {
    if (e.nativeEvent.isComposing || e.keyCode === 229) return;
    // Desktop: Enter sends, Shift+Enter inserts newline. Mobile keeps soft keyboard return natural.
    const isCoarsePointer =
      typeof window !== 'undefined' && window.matchMedia('(pointer: coarse)').matches;
    if (e.key === 'Enter' && !e.shiftKey && !isCoarsePointer) {
      e.preventDefault();
      void sendText(draft);
    }
  };

  const handlePin = async (slot: string) => {
    if (!activeId) return;
    try {
      await api.patchThread(activeId, { pinned_slot: slot || null });
      const r = await api.threadMessages(activeId);
      setActiveThread(r.thread);
      onThreadChanged();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  const toggleAutonomy = async () => {
    if (!activeId || !activeThread) return;
    const next = activeThread.autonomy_mode === 'auto' ? 'balanced' : 'auto';
    try {
      await api.patchThread(activeId, { autonomy_mode: next });
      const r = await api.threadMessages(activeId);
      setActiveThread(r.thread);
      onThreadChanged();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  const copyMessage = useCallback(async (msgId: number, content: string) => {
    try {
      await navigator.clipboard.writeText(content);
      setCopiedId(msgId);
      window.setTimeout(() => setCopiedId(null), 1500);
    } catch {
      // ignore
    }
  }, []);

  const handleCopyMessage = useCallback(
    (msgId: number, content: string) => {
      void copyMessage(msgId, content);
    },
    [copyMessage],
  );

  const visibleThread =
    activeThread && activeThread.thread_id === activeId ? activeThread : null;
  const unsaved = unsavedMessages(pending, messages, activeId);
  /** Oldest message of this conversation still waiting for its answer. */
  const waiting = pending.find((p) => p.threadId === activeId) ?? null;
  const isWhatsApp = visibleThread?.channel === 'whatsapp';

  const messageTaskIds = new Set(
    messages.map((m) => m.task_id).filter((id): id is string => Boolean(id)),
  );
  const liveTurn = visibleThreadTurn(threadTurn, messages);
  const threadApprovals = activeId
    ? approvals.filter((a) => a.thread_id === activeId || messageTaskIds.has(a.task_id))
    : [];
  const runningThreadTasks = activeId
    ? tasks.filter((t) => t.status === 'RUNNING' && messageTaskIds.has(t.task_id))
    : [];

  // Vigília panel: approvals first, then the running turn (optimistic send or a resumed task).
  const watchTask = runningThreadTasks[0] ?? null;
  const watchStartSec = waiting?.createdAt ?? watchTask?.created_at ?? null;
  // A known running task of this thread wins. Until its message is saved the task id is
  // unknown: adopt the one new task whose first step came after the send; if two tasks
  // started meanwhile (another thread, WhatsApp), show none rather than the wrong one.
  const watchSteps = (() => {
    if (watchTask) return stepsByTask[watchTask.task_id] ?? [];
    if (!waiting) return [];
    const ownTask = messages.filter((m) => m.role === 'user').at(-1)?.task_id;
    if (unsaved.length === 0 && ownTask) return stepsByTask[ownTask] ?? [];
    const sentMs = waiting.createdAt * 1000 - 1000;
    const candidates = Object.entries(stepsByTask).filter(
      ([id, steps]) => !messageTaskIds.has(id) && (steps[0]?.at_ms ?? 0) >= sentMs,
    );
    return candidates.length === 1 ? candidates[0][1] : [];
  })();
  /** Turn held until an assistant is free again. */
  const parkedTask = tasks.find((t) => t.status === 'SUSPENDED_QUOTA' && messageTaskIds.has(t.task_id)) ?? null;
  const watchMode: 'approval' | 'running' | 'parked' | null =
    threadApprovals.length > 0 ? 'approval' : waiting || watchTask ? 'running' : parkedTask ? 'parked' : null;
  const lastStep = watchSteps.at(-1);
  const isWriting =
    liveTurn?.phase === 'writing' && Boolean(liveTurn.text) && liveTurn.textAt >= (lastStep?.at_ms ?? 0);
  const watchStage = isWriting ? 'responding' : lastStep ? 'tool' : 'thinking';
  const watchState =
    watchMode === 'approval'
      ? 'approval'
      : watchMode === 'parked'
        ? 'quota'
        : isWriting
          ? 'writing'
          : eyeStateFor(watchStage, watchSteps.length > 0);
  const showWelcome =
    messages.length === 0 && !waiting && !liveTurn && threadApprovals.length === 0 && !loadingMsgs;

  const approvalCards =
    threadApprovals.length > 0 ? (
      <div className="mt-1 space-y-4">
        {threadApprovals.map((a) => {
          const busy = decidingApprovalId === a.approval_id;
          const { what, where } = approvalParts(a.action_summary);
          const reason = approvalReason(a.risk_reason);
          return (
            <div key={a.approval_id}>
              <div className="flex flex-wrap items-center gap-2 text-[14px] lb-text">
                <span className="font-medium" title={a.tool_name}>
                  {friendlyToolLabel(a.tool_name)}
                  {where && <span className="font-normal lb-text-muted"> {where}</span>}
                </span>
                {a.short_code && (
                  <span className="ml-auto font-mono text-2xs lb-text-dim">#{a.short_code}</span>
                )}
              </div>
              <pre className="lb-watch-cmd">{what}</pre>
              {reason && <p className="lb-watch-risk">{reason}</p>}
              <div className="mt-3 flex flex-wrap items-center gap-2">
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => void handleApprovalDecision(a.approval_id, a.tool_name, 'APPROVED', false)}
                  className="lb-watch-yes"
                >
                  {tc('approve')}
                </button>
                {a.thread_id && (
                  <button
                    type="button"
                    disabled={busy}
                    onClick={() => void handleApprovalDecision(a.approval_id, a.tool_name, 'APPROVED', true)}
                    className="lb-watch-btn"
                    title={t('approvePlus30Title')}
                  >
                    {t('approvePlus30')}
                  </button>
                )}
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => void handleApprovalDecision(a.approval_id, a.tool_name, 'REJECTED', false)}
                  className="lb-watch-btn"
                >
                  {tc('reject')}
                </button>
              </div>
              {isWhatsApp && (
                <p className="mt-2 font-mono text-2xs lb-text-dim">
                  {t('onWhatsApp')} <code>/approve</code>, <code>/approve session</code> {t('or')} <code>/reject</code>.
                </p>
              )}
            </div>
          );
        })}
      </div>
    ) : null;

  const cancelParked = async (taskId: string) => {
    setCancellingId(taskId);
    try {
      await api.cancelTask(taskId);
      onThreadChanged();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setCancellingId(null);
    }
  };

  const handleApprovalDecision = async (
    approvalId: string,
    toolName: string,
    decision: 'APPROVED' | 'REJECTED',
    grantSession = false,
  ) => {
    setDecidingApprovalId(approvalId);
    setApprovalNotice(null);
    setError(null);
    try {
      const res = await api.decideApproval(approvalId, decision, grantSession);
      setApprovalNotice(
        decision === 'REJECTED'
          ? t('approvalRejected')
          : (approvalOutcome(res.message, toolName) ??
              (grantSession ? t('approvedGranted') : t('approvedResuming'))),
      );
      onThreadChanged();
      if (activeId) {
        const r = await api.threadMessages(activeId);
        if (activeIdRef.current === activeId) {
          setActiveThread(r.thread);
          setMessages(r.messages);
        }
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setDecidingApprovalId(null);
    }
  };

  const starterPrompts = isSimple
    ? [
        t('starterSimple1'),
        t('starterSimple2'),
        t('starterSimple3'),
      ]
    : [
        t('starterDev1'),
        t('starterDev2'),
        t('starterDev3'),
      ];

  return (
    <div className="flex h-full w-full min-w-0 flex-col overflow-hidden">
      {/* Simple-Mode Calm Attention Banner (only shown when something needs review) */}
      {isSimple && (approvals.length > 0 || healthIssuesCount > 0) && (
        <div className="lb-header-surface flex w-full shrink-0 flex-wrap items-center justify-between gap-2 border-b px-3.5 py-2 sm:px-6">
          <div className="flex min-w-0 flex-wrap items-center gap-2 text-xs font-medium">
            {approvals.length > 0 && onOpenApprovals && (
              <button
                type="button"
                onClick={onOpenApprovals}
                className="lb-badge-warn lb-plain inline-flex min-h-[34px] pointer-coarse:min-h-[44px] items-center gap-1.5 px-1 underline-offset-4 hover:underline"
              >
                <ShieldAlert aria-hidden="true" className="h-3.5 w-3.5" />
                <span>
                  {t('approvalsPending', { n: approvals.length })}
                </span>
              </button>
            )}
            {healthIssuesCount > 0 && onOpenHealth && (
              <button
                type="button"
                onClick={onOpenHealth}
                className="lb-badge-err lb-plain inline-flex min-h-[34px] pointer-coarse:min-h-[44px] items-center gap-1.5 px-1 underline-offset-4 hover:underline"
              >
                <HeartPulse aria-hidden="true" className="h-3.5 w-3.5" />
                <span>
                  {t('routinesAlert', { n: healthIssuesCount })}
                </span>
              </button>
            )}
          </div>
        </div>
      )}

      {/* Compact Thread Context Ribbon (Advanced / Dev mode only) */}
      {!isSimple && visibleThread && (
        <div className="lb-header-surface flex w-full shrink-0 flex-wrap items-center justify-between gap-2 border-b px-3 py-2 sm:px-6">
          <div className="flex min-w-0 items-center gap-2">
            {isWhatsApp && (
              <span className="inline-flex shrink-0 items-center gap-1 rounded-md px-1.5 py-0.5 font-mono text-2xs lb-text-muted">
                <Smartphone className="h-3 w-3" />
                WhatsApp
              </span>
            )}
            {visibleThread.summary && (
              <span className="hidden font-mono text-2xs text-[var(--lb-text-dim)] sm:inline">
                {t('summaryActive')}
              </span>
            )}
            {lastCacheTokens !== null && lastCacheTokens > 0 && (
              <span className="hidden font-mono text-2xs text-emerald-300/85 tabular-nums md:inline">
                KV-cache {lastCacheTokens}t
              </span>
            )}
          </div>

          <div className="flex items-center gap-1.5">
            {/* Desktop inline selectors; mobile toggles collapsible controls drawer */}
            <div className="hidden items-center gap-1.5 md:flex">
              <select
                value={role}
                onChange={(e) => setRole(e.target.value as 'chat' | 'architect' | 'small_task')}
                aria-label={t('routingMode')}
                className="neu-well rounded-lg px-2.5 py-1 font-mono text-2xs text-[color:var(--lb-gold-hi)] focus:outline-none"
              >
                <option value="chat">chat · Auto (Neon / Claude)</option>
                <option value="architect">architect · Neon XHigh</option>
                <option value="small_task">small_task · Fast (Hydrogen)</option>
              </select>

              <select
                value={visibleThread.pinned_slot ?? ''}
                onChange={(e) => handlePin(e.target.value)}
                aria-label={t('pinnedModel')}
                className="neu-well rounded-lg px-2.5 py-1 font-mono text-2xs text-[var(--lb-text)] focus:outline-none"
              >
                <option value="">Auto KV-affinity</option>
                {slots.map((s) => (
                  <option key={s.slot_id} value={s.slot_id}>
                    {s.slot_id}
                  </option>
                ))}
              </select>

              <button
                type="button"
                onClick={toggleAutonomy}
                className={`neu-btn inline-flex items-center gap-1 rounded-lg px-2.5 py-1 font-mono text-2xs ${
                  visibleThread.autonomy_mode === 'auto'
                    ? 'border-[color:var(--lb-accent)]/45 text-[color:var(--lb-gold-hi)]'
                    : 'text-[var(--lb-text-muted)]'
                }`}
              >
                {visibleThread.autonomy_mode === 'auto' ? (
                  <>
                    <Zap className="h-3 w-3" /> auto
                  </>
                ) : (
                  <>
                    <Shield className="h-3 w-3" /> balanced
                  </>
                )}
              </button>
            </div>

            <button
              type="button"
              onClick={() => setShowControls((v) => !v)}
              aria-label={t('modelAutonomyOptions')}
              className={`neu-btn inline-flex max-w-[160px] items-center gap-1 rounded-lg px-2.5 py-1.5 font-mono text-2xs md:hidden ${
                showControls ? 'neu-active lb-text-accent' : 'lb-text-muted'
              }`}
            >
              <SlidersHorizontal className="h-3.5 w-3.5 shrink-0" />
              <span className="truncate">{visibleThread.pinned_slot || role}</span>
            </button>
          </div>
        </div>
      )}

      {/* Mobile Collapsible Model / Autonomy Sheet (Advanced mode only) */}
      {!isSimple && visibleThread && showControls && (
        <div className="lb-sidebar-surface w-full shrink-0 space-y-2 border-b px-3 py-2.5 md:hidden">
          <div className="grid grid-cols-2 gap-2">
            <label className="min-w-0 space-y-1">
              <span className="block font-mono text-2xs uppercase text-[var(--lb-text-dim)]">{t('role')}</span>
              <select
                value={role}
                onChange={(e) => setRole(e.target.value as 'chat' | 'architect' | 'small_task')}
                className="neu-well min-w-0 w-full max-w-full rounded-lg px-2.5 py-2 font-mono text-xs text-[color:var(--lb-gold-hi)] focus:outline-none"
              >
                <option value="chat">chat · Auto (Neon / Claude)</option>
                <option value="architect">architect · Neon XHigh</option>
                <option value="small_task">small_task · Fast (Hydrogen)</option>
              </select>
            </label>
            <label className="min-w-0 space-y-1">
              <span className="block font-mono text-2xs uppercase text-[var(--lb-text-dim)]">{t('model')}</span>
              <select
                value={visibleThread.pinned_slot ?? ''}
                onChange={(e) => handlePin(e.target.value)}
                className="neu-well min-w-0 w-full max-w-full rounded-lg px-2.5 py-2 font-mono text-xs text-[var(--lb-text-muted)] focus:outline-none"
              >
                <option value="">Auto KV-affinity</option>
                {slots.map((s) => (
                  <option key={s.slot_id} value={s.slot_id}>
                    {s.slot_id}
                  </option>
                ))}
              </select>
            </label>
          </div>
          <div className="flex items-center justify-between gap-2 pt-0.5">
            <button
              type="button"
              onClick={toggleAutonomy}
              className={`neu-btn inline-flex items-center gap-1.5 rounded-lg px-3 py-1.5 font-mono text-xs ${
                visibleThread.autonomy_mode === 'auto'
                  ? 'border-[color:var(--lb-accent)]/45 text-[color:var(--lb-gold-hi)]'
                  : 'text-[var(--lb-text-muted)]'
              }`}
            >
              {visibleThread.autonomy_mode === 'auto' ? (
                <>
                  <Zap className="h-3.5 w-3.5" /> {t('autoMode')}
                </>
              ) : (
                <>
                  <Shield className="h-3.5 w-3.5" /> {t('balancedMode')}
                </>
              )}
            </button>
            <button
              type="button"
              onClick={onOpenMemory}
              className="neu-btn inline-flex items-center gap-1.5 rounded-lg px-3 py-1.5 font-mono text-xs text-[color:var(--lb-accent)]"
            >
              <Database className="h-3.5 w-3.5" /> {t('memory')}
            </button>
          </div>
        </div>
      )}

      {/* Main Message Stream */}
      <div ref={scrollRef} className="lb-scroll-y min-w-0 flex-1 px-3 py-4 sm:px-6">
        <div ref={contentRef} className="mx-auto flex w-full min-w-0 max-w-3xl flex-col">
          {loadingMsgs && messages.length === 0 && !waiting && !liveTurn ? (
            <div className="space-y-4 py-8">
              <div className="neu-card ml-auto h-14 w-2/3 animate-pulse rounded-2xl" />
              <div className="neu-well h-28 w-5/6 animate-pulse rounded-2xl" />
            </div>
          ) : showWelcome ? (
            /* Hero Empty State — theONEBOT Voxel Mascot in Companion, 3D ring in Dev */
            <div data-welcome className="my-auto flex flex-col items-center justify-center py-8 text-center sm:py-14">
              <MascotHub size={132} side="below" />

              <h2 translate="no" className="lb-gold-glow mt-5 text-2xl font-bold tracking-tight sm:text-3xl">
                {isSimple ? 'theONEBOT' : 'theONEBOT'}
              </h2>
              <p className="mt-1.5 font-mono text-2xs uppercase tracking-[0.18em] lb-text-accent">
                {isSimple ? t('companion') : tc('brandTagline')}
              </p>
              <p className="mt-3 max-w-md text-sm leading-relaxed lb-text-muted">
                {isSimple
                  ? t('introSimple')
                  : t('introDev')}
              </p>

              {/* Quick Starter Prompts */}
              <div className="mt-6 grid w-full max-w-2xl grid-cols-1 gap-2.5 sm:grid-cols-3">
                {starterPrompts.map((prompt) => (
                  <button
                    key={prompt}
                    type="button"
                    onClick={() => void sendText(prompt)}
                    className="neu-card min-h-[56px] min-w-0 rounded-2xl p-4 text-left text-sm leading-snug transition sm:text-xs sm:leading-relaxed"
                  >
                    {prompt}
                  </button>
                ))}
              </div>

              {/* Direct projects shortcut (Simple mode) */}
              {isSimple && onOpenProjects && (
                <div className="mt-5 w-full max-w-2xl">
                  <button
                    type="button"
                    onClick={onOpenProjects}
                    className="neu-btn flex min-h-[52px] w-full items-center justify-between gap-3 rounded-2xl px-4 py-3 text-left transition"
                  >
                    <span className="inline-flex min-w-0 items-center gap-3">
                      <span className="neu-well flex h-9 w-9 shrink-0 items-center justify-center rounded-xl">
                        <Sparkles aria-hidden="true" className="h-4 w-4 lb-text-accent" />
                      </span>
                      <span className="min-w-0">
                        <span className="block text-sm font-semibold">
                          {t('openProjects')}
                        </span>
                        <span className="block truncate text-xs lb-text-muted">
                          {t('openProjectsHint')}
                        </span>
                      </span>
                    </span>
                    <span className="shrink-0 text-xs font-semibold lb-text-accent">{t('open')}</span>
                  </button>
                </div>
              )}

              {/* Direct Project Chips (Dev mode only) */}
              {!isSimple && projects.length > 0 && (
                <div className="mt-6 w-full max-w-2xl">
                  <p className="mb-2.5 font-mono text-2xs uppercase tracking-[0.15em] lb-text-dim">
                    {t('quickProjects')}
                  </p>
                  <div className="flex flex-wrap items-center justify-center gap-2">
                    {projects.slice(0, 6).map((p) => (
                      <button
                        key={p.project_id}
                        type="button"
                        onClick={() => onOpenProject(p.project_id)}
                        className="neu-btn inline-flex max-w-full items-center gap-1.5 rounded-xl px-3 py-1.5 text-xs"
                      >
                        <FolderGit2 className="h-3.5 w-3.5 shrink-0 lb-text-accent" />
                        <span className="truncate">{p.project_id}</span>
                      </button>
                    ))}
                  </div>
                </div>
              )}
            </div>
          ) : (
            <div className="w-full min-w-0 space-y-5 pb-4">
              {messages.map((m) => (
                <ThreadMessageRow
                  key={m.msg_id}
                  m={m}
                  isSimple={isSimple}
                  copied={copiedId === m.msg_id}
                  noTextLabel={t('noTextReply')}
                  copyReplyLabel={t('copyReply')}
                  onCopy={handleCopyMessage}
                />
              ))}

              {/* On its way: gone as soon as the saved copy is in the list above */}
              {unsaved.map((p) => (
                <article key={p.tempId} className="lb-msg-row flex justify-end">
                  <div className="neu-card lb-msg-bubble max-w-[86%] rounded-2xl rounded-tr-md px-4 py-3 opacity-90 sm:max-w-[76%]">
                    <p className="whitespace-pre-wrap break-words [overflow-wrap:anywhere] text-[14.5px] leading-relaxed">
                      {p.content}
                    </p>
                  </div>
                </article>
              ))}

              {liveTurn && (
                <LiveReply
                  key={liveTurn.taskId}
                  turn={liveTurn}
                  steps={stepsByTask[liveTurn.taskId]}
                  avatar={
                    <div className="neu-well mt-0.5 flex h-8 w-8 shrink-0 items-center justify-center rounded-xl">
                      <RingEmblem className="h-5 w-5" />
                    </div>
                  }
                  bodyClassName="lb-reply neu-card min-w-0 max-w-full overflow-hidden px-3.5 py-3 sm:px-4"
                />
              )}

              {/* Inline Approval Feedback */}
              {approvalNotice && (
                <div
                  role="status"
                  className="flex items-center justify-between gap-2 border-l-2 border-emerald-500/60 py-1 pl-3 text-[13px] lb-text-muted"
                >
                  <span className="min-w-0 break-words">{approvalNotice}</span>
                  <button
                    type="button"
                    aria-label={t('dismissNotice')}
                    onClick={() => setApprovalNotice(null)}
                    className="shrink-0 rounded-md px-1.5 py-0.5 text-[var(--lb-text-dim)] hover:text-[var(--lb-text)]"
                  >
                    ×
                  </button>
                </div>
              )}
            </div>
          )}
        </div>
      </div>
      <ToNewest show={away} onClick={() => toBottom('smooth')} />

      {/* Floating Theme-Adaptive Composer with Token Saver (LCC 0-token) & KV-Cache Indicator */}
      <div className="w-full shrink-0 px-3 pt-2 pb-2.5 sm:px-6 sm:pb-3">
        <div className="mx-auto w-full max-w-3xl">
          {error && (
            <div className="mb-2 rounded-xl border border-rose-500/35 bg-rose-950/50 px-3 py-2 font-mono text-xs text-rose-200">
              {error}
            </div>
          )}

          {turnNotice && (
            <div
              role="alert"
              className={`mb-2 flex flex-wrap items-center gap-x-3 gap-y-2 rounded-xl border px-3 py-2 text-xs ${
                turnNotice.kind === 'error'
                  ? 'border-rose-500/35 bg-rose-950/50 text-rose-200'
                  : 'border-amber-500/35 bg-amber-950/50 text-amber-100'
              }`}
            >
              <span className="min-w-0 flex-1 basis-56 break-words">
                {turnNotice.kind === 'error' && <span className="block text-[13px]">{t('turnFailed')}</span>}
                <span className={turnNotice.kind === 'error' ? 'mt-0.5 block opacity-70' : undefined}>
                  {turnNotice.text}
                </span>
              </span>
              {turnNotice.kind === 'setup' && onOpenSetup && (
                <button
                  type="button"
                  onClick={() => {
                    carriedDraft = draft;
                    onOpenSetup();
                  }}
                  className="neu-btn-gold min-h-[36px] shrink-0 px-3 py-1.5 text-xs font-semibold pointer-coarse:min-h-[44px]"
                >
                  {t('openSetup')}
                </button>
              )}
              <button
                type="button"
                aria-label={t('dismissNotice')}
                onClick={() => setTurnNotice(null)}
                className="shrink-0 rounded-md px-1.5 py-0.5 opacity-70 hover:opacity-100"
              >
                ×
              </button>
            </div>
          )}

          {optSummary && (
            <div className="neu-well mb-2 flex items-center justify-between gap-2 px-3 py-1.5 font-mono text-2xs">
              <span className="text-emerald-400 tabular-nums">
                {optSummary.saved > 0
                  ? t('tokensSaved', { saved: optSummary.saved, method: optSummary.method.toUpperCase() })
                  : t('alreadyCompact', { method: optSummary.method })}
              </span>
              {undoDraft !== null && (
                <button
                  type="button"
                  onClick={() => {
                    setDraft(undoDraft);
                    setUndoDraft(null);
                    setOptSummary(null);
                  }}
                  className="inline-flex items-center gap-1 lb-text-accent hover:underline"
                >
                  <Undo2 className="h-3 w-3" />
                  {t('undo')}
                </button>
              )}
            </div>
          )}

          <div className={watchMode ? 'lb-watch-panel' : undefined}>
            {watchMode && (
                <AgentWatch
                  state={watchState}
                  face={<MascotHub size={60} side="above" face={<MascotBody state={watchState} size={60} />} />}
                  headline={
                    watchMode === 'approval'
                      ? t('needYourOk')
                      : watchMode === 'parked'
                        ? t('parkedTitle')
                        : headlineFor(watchStage, lastStep)
                  }
                  startedAtSec={watchMode === 'running' ? watchStartSec ?? undefined : undefined}
                  resumeAtSec={watchMode === 'parked' ? parkedTask?.resume_at ?? undefined : undefined}
                  onStop={watchMode === 'parked' && parkedTask ? () => void cancelParked(parkedTask.task_id) : undefined}
                  stopping={cancellingId !== null && cancellingId === parkedTask?.task_id}
                  subline={
                    watchMode === 'approval'
                      ? threadApprovals.length === 1
                        ? t('oneCommandWaiting')
                        : t('manyRequestsWaiting', { n: threadApprovals.length })
                      : watchMode === 'parked'
                        ? t('parkedLine')
                        : `theONEBOT${watchSteps.length > 0 ? ` · ${t('stepCount', { n: watchSteps.length })}` : ''}`
                  }
                  steps={watchMode === 'running' ? watchSteps : []}
                >
                  {watchMode === 'approval' ? approvalCards : null}
                </AgentWatch>
            )}
          <form onSubmit={handleSubmit} className={watchMode ? 'px-2 pb-2 pt-2.5 sm:px-2.5' : 'neu-composer p-2 sm:p-2.5'}>
            {!watchMode && !showWelcome && <MascotLine here={activeId} />}
            <div className="flex items-start gap-1">
            {!watchMode && !showWelcome && <MascotHub size={44} side="above" />}
            <textarea
              ref={textareaRef}
              rows={1}
              value={draft}
              onChange={(e) => {
                setDraft(e.target.value);
                if (optSummary) setOptSummary(null);
              }}
              onKeyDown={handleKeyDown}
              placeholder={
                isSimple
                  ? t('placeholderSimple')
                  : isWhatsApp
                    ? t('placeholderWhatsApp')
                    : t('placeholderDev')
              }
              className="max-h-40 w-full resize-none overflow-y-hidden bg-transparent px-2.5 py-2 text-[16px] leading-relaxed focus:outline-none sm:text-[14.5px]"
            />
            </div>

            <div className="mt-1 flex items-center justify-between gap-2 px-1.5 pt-1">
              <div className="flex flex-wrap items-center gap-1.5">
                {!isSimple && (
                  <button
                    type="button"
                    onClick={onOpenMemory}
                    title={t('searchMemoryTitle')}
                    className="neu-btn inline-flex items-center gap-1.5 px-2.5 py-1.5 text-2xs font-medium"
                  >
                    <Database className="h-3.5 w-3.5 lb-text-accent" />
                    <span className="hidden sm:inline">{t('memory')}</span>
                  </button>
                )}

                {!isSimple && draft.trim().length >= 240 && (
                  <button
                    type="button"
                    disabled={optimizing || sending}
                    onClick={() => void optimizeDraft()}
                    title={t('compactTitle')}
                    className="neu-btn inline-flex items-center gap-1.5 px-2.5 py-1.5 font-mono text-2xs disabled:opacity-50"
                  >
                    <Minimize2 className="h-3.5 w-3.5 text-emerald-400" />
                    <span>{optimizing ? t('compacting') : t('compactLcc')}</span>
                  </button>
                )}

                {!isSimple && draft.trim().length > 0 && (
                  <span
                    title={t('tokenEstimateTitle')}
                    className="font-mono text-2xs lb-text-muted tabular-nums"
                  >
                    ~{Math.ceil(draft.length / 4)} tok
                  </span>
                )}

                {!isSimple &&
                  (() => {
                    const lastAsst = [...messages].reverse().find((m) => m.role === 'assistant');
                    const rem = lastAsst ? 300 - Math.max(0, nowTick - lastAsst.created_at) : 0;
                    if (rem <= 0 || !lastAsst?.slot_id) return null;
                    return (
                      <span
                        title={t('kvWarmTitle', { slot: lastAsst.slot_id, sec: rem })}
                        className="hidden items-center gap-1 font-mono text-2xs text-emerald-400 tabular-nums sm:inline-flex"
                      >
                        <Zap className="h-3 w-3" />
                        KV {Math.ceil(rem / 60)}m · {lastAsst.slot_id}
                      </span>
                    );
                  })()}

                {isWhatsApp && (
                  <label className="neu-well inline-flex min-h-[36px] cursor-pointer items-center gap-1.5 px-2.5 py-1.5 text-xs text-emerald-400">
                    <input
                      type="checkbox"
                      checked={mirrorWhatsapp}
                      onChange={(e) => setMirrorWhatsapp(e.target.checked)}
                    />
                    <span>{isSimple ? t('sendOnWhatsApp') : t('mirrorWa')}</span>
                  </label>
                )}
              </div>

              <div className="flex shrink-0 items-center gap-1.5">
                <MicButton
                  key={activeId ?? 'none'}
                  disabled={sending}
                  onError={setError}
                  onTranscript={(text) => {
                    setDraft((prev) => (prev.trim() ? `${prev.trimEnd()} ${text}` : text));
                    if (optSummary) setOptSummary(null);
                    textareaRef.current?.focus();
                  }}
                />
                <button
                  type="submit"
                  disabled={!draft.trim()}
                  aria-label={t('sendMessage')}
                  className="neu-btn-gold flex h-11 w-11 shrink-0 items-center justify-center disabled:opacity-40 sm:w-auto sm:gap-1.5 sm:px-4"
                >
                  <ArrowUp className="h-4 w-4 stroke-[2.5]" />
                  <span className="hidden text-xs font-semibold sm:inline">
                    {sending ? t('sending') : t('send')}
                  </span>
                </button>
              </div>
            </div>
          </form>
          </div>
        </div>
      </div>
    </div>
  );
}

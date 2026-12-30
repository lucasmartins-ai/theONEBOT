import { memo, useCallback, useEffect, useRef, useState } from 'react';
import {
  BoltIcon,
  CheckIcon,
  ChevronDownIcon,
  CloseIcon,
  CopyIcon,
  MemoryIcon,
  SendIcon,
  ShieldIcon,
} from '../components/icons/OnebotIcons';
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
import { AgentWatch, eyeStateFor, headlineFor } from '../components/AgentWatch';
import { MarkdownMessage } from '../components/MarkdownMessage';
import { MicButton } from '../components/MicButton';
import { QuietMenu, type QuietMenuGroup } from '../components/QuietMenu';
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
  tokensLabel,
  onCopy,
}: {
  m: ThreadMessage;
  isSimple: boolean;
  copied: boolean;
  noTextLabel: string;
  copyReplyLabel: string;
  tokensLabel: (tokensIn: number, tokensOut: number) => string;
  onCopy: (msgId: number, content: string) => void;
}) {
  if (m.role === 'system') {
    return (
      <article className="lb-msg-row flex w-full min-w-0 items-baseline gap-2.5 text-sm">
        <span aria-hidden="true" className="lb-dot shrink-0 -translate-y-px" data-tone="ask" />
        <p className="min-w-0 flex-1 whitespace-pre-wrap break-words [overflow-wrap:anywhere] leading-relaxed lb-text-muted">
          {/* The dot beside it already says it is a warning. */}
          {m.content.replace(/^(?:❌|⚠️?)\s*/u, '')}
        </p>
        <time className="shrink-0 text-2xs lb-text-dim tabular-nums">{fmtTime(m.created_at)}</time>
      </article>
    );
  }
  if (m.role === 'user') {
    return (
      <article className="lb-msg-row flex w-full min-w-0 flex-col items-end gap-1">
        <div className="lb-msg-bubble">
          <p className="whitespace-pre-wrap break-words [overflow-wrap:anywhere]">{m.content}</p>
        </div>
        <time className="px-1 text-2xs lb-text-dim tabular-nums">{fmtTime(m.created_at)}</time>
      </article>
    );
  }
  return (
    <article className="lb-msg-row group/reply w-full min-w-0">
      <div className="lb-reply neu-card min-w-0 max-w-full overflow-hidden px-4 py-3">
        {m.task_id && <SavedAssistantTrail taskId={m.task_id} />}
        {m.content.trim() ? (
          <MarkdownMessage content={m.content} />
        ) : (
          <p className="text-sm lb-text-dim">{noTextLabel}</p>
        )}
      </div>
      <footer className="mt-1 flex min-h-[28px] items-center gap-3 text-2xs lb-text-dim">
        {m.content.trim() && (
          <button
            type="button"
            onClick={() => onCopy(m.msg_id, m.content)}
            aria-label={copyReplyLabel}
            title={copyReplyLabel}
            className="lb-icon-btn -ml-2"
          >
            {copied ? <CheckIcon size={16} /> : <CopyIcon size={16} />}
          </button>
        )}
        <time className="tabular-nums">{fmtTime(m.created_at)}</time>
        {!isSimple && m.slot_id && (
          <span
            className="min-w-0 truncate"
            title={m.tokens_in > 0 || m.tokens_out > 0 ? tokensLabel(m.tokens_in, m.tokens_out) : undefined}
          >
            {m.slot_id}
          </span>
        )}
      </footer>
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
                  <span className="ml-auto text-2xs lb-text-dim tabular-nums">#{a.short_code}</span>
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
                <p className="mt-2 text-xs lb-text-dim">
                  {t('onWhatsApp')} <code className="lb-code">/approve</code>,{' '}
                  <code className="lb-code">/approve session</code> {t('or')} <code className="lb-code">/reject</code>.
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

  const tokensLabel = useCallback(
    (tokensIn: number, tokensOut: number) => t('tokensInOut', { in: tokensIn, out: tokensOut }),
    [t],
  );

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

  const roles = [
    ['chat', t('roleChat'), t('roleChatHint')],
    ['architect', t('roleArchitect'), t('roleArchitectHint')],
    ['small_task', t('roleQuick'), t('roleQuickHint')],
  ] as const;
  const roleLabel = roles.find(([key]) => key === role)?.[1] ?? role;
  const pinnedSlot = visibleThread?.pinned_slot ?? null;
  const lastReply = [...messages].reverse().find((m) => m.role === 'assistant');
  const warmLeft = lastReply?.slot_id ? 300 - Math.max(0, nowTick - lastReply.created_at) : 0;
  // What used to be a row of badges: read only by whoever opens the model menu.
  const modelNotes = [
    warmLeft > 0 && lastReply?.slot_id
      ? t('cacheWarm', { slot: lastReply.slot_id, min: Math.ceil(warmLeft / 60) })
      : null,
    lastCacheTokens ? t('cacheTokens', { n: lastCacheTokens }) : null,
    visibleThread?.summary ? t('summaryActive') : null,
  ].filter((line): line is string => line !== null);
  const modelMenu: QuietMenuGroup[] = [
    {
      label: t('role'),
      items: roles.map(([key, label, hint]) => ({
        key,
        label,
        note: hint,
        checked: role === key,
        run: () => setRole(key),
      })),
    },
    ...(visibleThread
      ? [
          {
            label: t('model'),
            items: [
              {
                key: 'auto-model',
                label: t('modelAuto'),
                checked: pinnedSlot === null,
                run: () => void handlePin(''),
              },
              ...slots.map((sl) => ({
                key: `slot-${sl.slot_id}`,
                label: sl.slot_id,
                checked: pinnedSlot === sl.slot_id,
                run: () => void handlePin(sl.slot_id),
              })),
            ],
          },
        ]
      : []),
  ];
  const runsAlone = visibleThread?.autonomy_mode === 'auto';
  const autonomyMenu: QuietMenuGroup[] = [
    {
      items: [
        {
          key: 'balanced',
          label: t('balancedMode'),
          icon: ShieldIcon,
          checked: !runsAlone,
          run: () => {
            if (runsAlone) void toggleAutonomy();
          },
        },
        {
          key: 'auto',
          label: t('autoMode'),
          icon: BoltIcon,
          checked: runsAlone,
          run: () => {
            if (!runsAlone) void toggleAutonomy();
          },
        },
      ],
    },
  ];

  return (
    <div className="flex h-full w-full min-w-0 flex-col overflow-hidden">
      {/* Pending approvals are already in the bar and above the message field. */}
      {isSimple && healthIssuesCount > 0 && onOpenHealth && (
        <div className="flex w-full shrink-0 flex-wrap items-center gap-x-2 border-b border-[var(--lb-border)] px-2 py-1 sm:px-4">
          <button type="button" onClick={onOpenHealth} className="lb-quiet-btn">
            <span aria-hidden="true" className="lb-dot" data-tone="bad" />
            {t('routinesAlert', { n: healthIssuesCount })}
          </button>
        </div>
      )}

      <div ref={scrollRef} className="lb-scroll-y lb-chat-scroll min-w-0 flex-1">
        <div ref={contentRef} className="lb-chat-col flex min-h-full flex-col">
          {loadingMsgs && messages.length === 0 && !waiting && !liveTurn ? (
            <div className="space-y-6 py-4" aria-hidden="true">
              <div className="ml-auto h-12 w-1/2 animate-pulse rounded-[14px] bg-[var(--lb-hover)]" />
              <div className="space-y-3">
                {[92, 84, 60].map((w) => (
                  <div key={w} className="h-4 animate-pulse rounded bg-[var(--lb-hover)]" style={{ width: `${w}%` }} />
                ))}
              </div>
            </div>
          ) : showWelcome ? (
            <div data-welcome className="my-auto flex flex-col items-center py-4">
              <MascotHub size={88} side="below" />
              <h2 className="mt-6 text-center text-xl font-semibold tracking-tight text-balance lb-text sm:text-2xl">
                {t('welcomeTitle')}
              </h2>
              <p className="mt-2 max-w-[44ch] text-center text-sm leading-relaxed text-pretty lb-text-muted">
                {isSimple ? t('introSimple') : t('introDev')}
              </p>

              <div className="mt-8 w-full max-w-[36rem] divide-y divide-[var(--lb-border)]">
                {starterPrompts.map((prompt) => (
                  <button key={prompt} type="button" onClick={() => void sendText(prompt)} className="lb-starter">
                    {prompt}
                  </button>
                ))}
                {isSimple && onOpenProjects && (
                  <button type="button" onClick={onOpenProjects} className="lb-starter">
                    {t('openProjects')}
                    <span className="mt-0.5 block text-xs lb-text-dim">{t('openProjectsHint')}</span>
                  </button>
                )}
              </div>

              {!isSimple && projects.length > 0 && (
                <p className="mt-6 flex max-w-[36rem] flex-wrap items-center justify-center gap-x-1 text-xs lb-text-dim">
                  <span className="mr-1">{t('quickProjects')}</span>
                  {projects.slice(0, 5).map((p) => (
                    <button
                      key={p.project_id}
                      type="button"
                      onClick={() => onOpenProject(p.project_id)}
                      className="lb-quiet-btn !px-2 !text-xs"
                    >
                      {p.name || p.project_id}
                    </button>
                  ))}
                </p>
              )}
            </div>
          ) : (
            <div className="w-full min-w-0 space-y-7">
              {messages.map((m) => (
                <ThreadMessageRow
                  key={m.msg_id}
                  m={m}
                  isSimple={isSimple}
                  copied={copiedId === m.msg_id}
                  noTextLabel={t('noTextReply')}
                  copyReplyLabel={t('copyReply')}
                  tokensLabel={tokensLabel}
                  onCopy={handleCopyMessage}
                />
              ))}

              {/* On its way: gone as soon as the saved copy is in the list above */}
              {unsaved.map((p) => (
                <article key={p.tempId} className="lb-msg-row flex justify-end">
                  <div className="lb-msg-bubble">
                    <p className="whitespace-pre-wrap break-words [overflow-wrap:anywhere]">{p.content}</p>
                  </div>
                </article>
              ))}

              {liveTurn && (
                <LiveReply
                  key={liveTurn.taskId}
                  turn={liveTurn}
                  steps={stepsByTask[liveTurn.taskId]}
                  bodyClassName="lb-reply neu-card min-w-0 max-w-full overflow-hidden px-4 py-3"
                />
              )}

              {approvalNotice && (
                <div role="status" className="flex items-center gap-2.5 text-sm lb-text-muted">
                  <span aria-hidden="true" className="lb-dot" data-tone="ok" />
                  <span className="min-w-0 flex-1 break-words">{approvalNotice}</span>
                  <button
                    type="button"
                    aria-label={t('dismissNotice')}
                    onClick={() => setApprovalNotice(null)}
                    className="lb-icon-btn"
                  >
                    <CloseIcon size={16} />
                  </button>
                </div>
              )}
            </div>
          )}
        </div>
      </div>
      <ToNewest show={away} onClick={() => toBottom('smooth')} />

      <div className="lb-composer-dock w-full shrink-0 px-4 sm:px-6">
        <div className="lb-chat-col">
          {error && (
            <p role="alert" className="mb-2 px-1 text-sm text-[var(--lb-danger)]">
              {error}
            </p>
          )}

          {turnNotice && (
            <div role="alert" className="mb-2 flex flex-wrap items-center gap-x-3 gap-y-1 px-1 text-sm">
              <span
                aria-hidden="true"
                className="lb-dot"
                data-tone={turnNotice.kind === 'error' ? 'bad' : 'ask'}
              />
              <span className="min-w-0 flex-1 basis-56 break-words lb-text">
                {turnNotice.kind === 'error' && <span className="block">{t('turnFailed')}</span>}
                <span className={turnNotice.kind === 'error' ? 'block text-xs lb-text-dim' : undefined}>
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
                  className="neu-btn-gold min-h-[36px] shrink-0 px-3.5 text-sm font-medium pointer-coarse:min-h-[44px]"
                >
                  {t('openSetup')}
                </button>
              )}
              <button
                type="button"
                aria-label={t('dismissNotice')}
                onClick={() => setTurnNotice(null)}
                className="lb-icon-btn"
              >
                <CloseIcon size={16} />
              </button>
            </div>
          )}

          {optSummary && (
            <div className="mb-1 flex items-center justify-between gap-2 px-1 text-xs lb-text-muted">
              <span className="tabular-nums">
                {optSummary.saved > 0
                  ? t('tokensSaved', { saved: optSummary.saved, method: optSummary.method.toUpperCase() })
                  : t('alreadyCompact')}
              </span>
              {undoDraft !== null && (
                <button
                  type="button"
                  onClick={() => {
                    setDraft(undoDraft);
                    setUndoDraft(null);
                    setOptSummary(null);
                  }}
                  className="lb-quiet-btn"
                >
                  {t('undo')}
                </button>
              )}
            </div>
          )}

          <div className={watchMode ? 'lb-watch-panel' : undefined}>
            {watchMode && (
              <AgentWatch
                state={watchState}
                face={<MascotHub size={40} side="above" face={<MascotBody state={watchState} size={40} />} />}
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
                      : watchSteps.length > 0
                        ? t('stepCount', { n: watchSteps.length })
                        : 'theONEBOT'
                }
                steps={watchMode === 'running' ? watchSteps : []}
              >
                {watchMode === 'approval' ? approvalCards : null}
              </AgentWatch>
            )}
            <form
              onSubmit={handleSubmit}
              data-testid="chat-composer"
              className={watchMode ? 'p-2' : 'neu-composer p-2'}
            >
              {!watchMode && !showWelcome && <MascotLine here={activeId} />}
              <textarea
                ref={textareaRef}
                rows={1}
                value={draft}
                onChange={(e) => {
                  setDraft(e.target.value);
                  if (optSummary) setOptSummary(null);
                }}
                onKeyDown={handleKeyDown}
                aria-label={t('messageField')}
                placeholder={
                  isSimple
                    ? t('placeholderSimple')
                    : isWhatsApp
                      ? t('placeholderWhatsApp')
                      : t('placeholderDev')
                }
                className="block max-h-40 min-h-[44px] w-full resize-none overflow-y-hidden bg-transparent px-2 py-2 text-[16px] leading-relaxed lb-text focus:outline-none sm:text-[15px]"
              />

              <div className="flex items-center justify-between gap-2">
                <div className="flex min-w-0 items-center gap-0.5">
                  {!watchMode && !showWelcome && <MascotHub size={28} side="above" />}
                  {!isSimple && (
                    <QuietMenu
                      label={t('modelAutonomyOptions')}
                      groups={modelMenu}
                      footer={
                        modelNotes.length > 0
                          ? modelNotes.map((line) => (
                              <span key={line} className="block">
                                {line}
                              </span>
                            ))
                          : undefined
                      }
                      trigger={
                        <>
                          <span className="truncate">{pinnedSlot ?? roleLabel}</span>
                          <ChevronDownIcon size={16} className="shrink-0 lb-text-dim" />
                        </>
                      }
                      triggerClassName="lb-quiet-btn min-w-0 !gap-1 !px-2"
                      testId="chat-model-menu"
                    />
                  )}
                  {!isSimple && visibleThread && (
                    <QuietMenu
                      label={t('autonomy')}
                      groups={autonomyMenu}
                      trigger={
                        <>
                          {/* On a phone there is room for the words or the drawing: the words say more. */}
                          {runsAlone ? <BoltIcon size={16} className="shrink-0 max-sm:hidden" /> : <ShieldIcon size={16} className="shrink-0 max-sm:hidden" />}
                          <span className="truncate">{runsAlone ? t('autoMode') : t('balancedMode')}</span>
                        </>
                      }
                      triggerClassName="lb-quiet-btn min-w-0 !gap-1.5 !px-2"
                      testId="chat-autonomy-menu"
                    />
                  )}
                  {isWhatsApp && (
                    <label className="inline-flex min-h-[36px] min-w-0 cursor-pointer items-center gap-2 px-2 text-xs lb-text-muted">
                      <input
                        type="checkbox"
                        checked={mirrorWhatsapp}
                        onChange={(e) => setMirrorWhatsapp(e.target.checked)}
                        className="accent-[color:var(--lb-accent)]"
                      />
                      <span className="truncate">{t('sendOnWhatsApp')}</span>
                    </label>
                  )}
                  {!isSimple && draft.trim().length >= 240 && (
                    <button
                      type="button"
                      disabled={optimizing || sending}
                      onClick={() => void optimizeDraft()}
                      title={t('compactTitle')}
                      className="lb-quiet-btn min-w-0 !px-2"
                    >
                      <span className="truncate">
                        {optimizing ? t('compacting') : t('compactLcc', { n: Math.ceil(draft.length / 4) })}
                      </span>
                    </button>
                  )}
                </div>

                <div className="flex shrink-0 items-center gap-1">
                  {!isSimple && (
                    <button
                      type="button"
                      onClick={onOpenMemory}
                      title={t('searchMemoryTitle')}
                      aria-label={t('searchMemoryTitle')}
                      className="lb-icon-btn max-sm:!hidden"
                    >
                      <MemoryIcon size={18} />
                    </button>
                  )}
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
                    title={t('sendMessage')}
                    className="lb-send"
                  >
                    <SendIcon size={18} />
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

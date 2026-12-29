import { useSyncExternalStore } from 'react';
import type { AssistantPartialFrame, LiveSyncFrame, ThreadMessage, TurnStep } from '../api/client';

/**
 * What running turns are saying and doing right now, fed by the event stream.
 *
 * Lives outside React: leaving a conversation and coming back finds the text where it
 * was. Each frame is complete (current text plus what earlier steps said), so nothing
 * here has to be glued together and a missed frame is repaired by the next one.
 */

export type LivePhase = 'writing' | 'paused' | 'done' | 'failed';

export interface LiveTurn {
  taskId: string;
  threadId: string | null;
  source: string;
  /** Speech of the current step. */
  text: string;
  /** What earlier steps of this turn said, oldest first. */
  notes: string[];
  /** The beginning of `text` was cut by the daemon. */
  clipped: boolean;
  phase: LivePhase;
  /** Ms when `text` last changed. */
  textAt: number;
  /** Ms when it stopped writing; null while it writes. */
  endedAt: number | null;
  /** Finished a while ago and no saved reply came: nothing left to wait for. */
  expired: boolean;
}

export interface LiveState {
  turns: Record<string, LiveTurn>;
  /** Tool steps per task, oldest first. */
  steps: Record<string, TurnStep[]>;
}

const MAX_TASKS = 24;
const MAX_STEPS = 40;
/** How long a finished text waits for its saved copy. */
export const REPLY_GRACE_MS = 8_000;

export const emptyLiveState: LiveState = { turns: {}, steps: {} };

function capped<T>(map: Record<string, T>, key: string, value: T): Record<string, T> {
  const { [key]: _old, ...rest } = map;
  return { ...Object.fromEntries(Object.entries(rest).slice(-(MAX_TASKS - 1))), [key]: value };
}

export function applyFrame(s: LiveState, f: AssistantPartialFrame, now: number): LiveState {
  const cur = s.turns[f.task_id];
  const phase: LivePhase = f.phase ?? (f.done ? 'done' : 'writing');
  if (phase !== 'writing' && !f.text.trim() && !cur) return s;
  // An empty frame closes the turn; it never erases what is on screen.
  const text = f.text.trim() ? f.text : (cur?.text ?? '');
  const notes = f.notes ?? cur?.notes ?? [];
  if (!text && notes.length === 0) return s;
  const next: LiveTurn = {
    taskId: f.task_id,
    threadId: f.thread_id ?? cur?.threadId ?? null,
    source: f.source,
    text,
    notes,
    clipped: f.clipped ?? false,
    phase,
    textAt: cur && cur.text === text ? cur.textAt : now,
    // A pause that ends in the reply starts its own wait.
    endedAt: phase === 'writing' ? null : cur?.phase === phase ? (cur.endedAt ?? now) : now,
    expired: false,
  };
  // Updating in place keeps the order: the newest turn of a thread is the last one.
  return { ...s, turns: cur ? { ...s.turns, [f.task_id]: next } : capped(s.turns, f.task_id, next) };
}

/** State sent on connecting: a turn still open here that the daemon does not list has ended. */
export function applySync(s: LiveState, f: LiveSyncFrame, now: number): LiveState {
  const open = new Set(f.turns.map((t) => t.task_id));
  let turns = s.turns;
  for (const t of Object.values(s.turns)) {
    if (open.has(t.taskId) || (t.phase !== 'writing' && t.phase !== 'paused')) continue;
    turns = { ...turns, [t.taskId]: { ...t, phase: 'done', endedAt: now, expired: false } };
  }
  return f.turns.reduce((acc, t) => applyFrame(acc, t, now), turns === s.turns ? s : { ...s, turns });
}

export function applyTool(s: LiveState, taskId: string, step: TurnStep): LiveState {
  const steps = [...(s.steps[taskId] ?? []), step].slice(-MAX_STEPS);
  return { ...s, steps: s.steps[taskId] ? { ...s.steps, [taskId]: steps } : capped(s.steps, taskId, steps) };
}

/** The newest call of this tool did not run: it waits for the owner's decision, or was refused (by the owner, by a rule, or because its target does not exist). */
export function applyHeld(s: LiveState, taskId: string, tool: string, held: 'waiting' | 'denied'): LiveState {
  const steps = s.steps[taskId] ?? [];
  const at = steps.map((x) => x.tool === tool && x.held !== 'denied').lastIndexOf(true);
  if (at < 0) return s;
  return { ...s, steps: { ...s.steps, [taskId]: steps.map((x, i) => (i === at ? { ...x, held } : x)) } };
}

/** The owner decided on what this task was waiting for. */
export function applyDecision(s: LiveState, taskId: string, allowed: boolean): LiveState {
  const steps = s.steps[taskId] ?? [];
  if (!steps.some((x) => x.held === 'waiting')) return s;
  const held = allowed ? undefined : ('denied' as const);
  return {
    ...s,
    steps: { ...s.steps, [taskId]: steps.map((x) => (x.held === 'waiting' ? { ...x, held } : x)) },
  };
}

export function applyExpiry(s: LiveState, now: number): LiveState {
  let turns = s.turns;
  for (const t of Object.values(s.turns)) {
    if (t.phase === 'done' && !t.expired && t.endedAt !== null && now - t.endedAt >= REPLY_GRACE_MS) {
      turns = { ...turns, [t.taskId]: { ...t, expired: true } };
    }
  }
  return turns === s.turns ? s : { ...s, turns };
}

/**
 * The live text to show under a conversation, or null. It leaves only when something
 * takes its place: the saved reply, or a newer message of the user after a turn that
 * stopped without one.
 */
export function visibleThreadTurn(turn: LiveTurn | null, messages: ThreadMessage[]): LiveTurn | null {
  if (!turn || turn.expired) return null;
  if (messages.some((m) => m.role === 'assistant' && m.task_id === turn.taskId)) return null;
  if (turn.endedAt !== null && turn.phase !== 'done') {
    const endedSec = Math.ceil(turn.endedAt / 1000);
    if (messages.some((m) => m.role === 'user' && m.task_id !== turn.taskId && m.created_at > endedSec)) {
      return null;
    }
  }
  return turn;
}

export function liveTurnFor(
  turns: Record<string, LiveTurn>,
  threadId: string | null,
  messages: ThreadMessage[],
): LiveTurn | null {
  if (!threadId) return null;
  const turn = Object.values(turns)
    .filter((t) => t.threadId === threadId)
    .at(-1) ?? null;
  return visibleThreadTurn(turn, messages);
}

/** Where a task happens: a conversation, or a session of a project. */
export interface TaskPlace {
  threadId?: string;
  projectId?: string;
  source?: string;
  sessionId?: string;
}

const MAX_PLACES = 200;
let places: Record<string, TaskPlace> = {};

function place(taskId: string, at: TaskPlace) {
  places = Object.fromEntries([...Object.entries(places), [taskId, at] as const].slice(-MAX_PLACES));
}

/** Newest ledger event already counted: a stream that opens again resends the last ones. */
let lastSeq = 0;

let state = emptyLiveState;
let activeWritingIds: string[] = [];
let latestByThread: Record<string, LiveTurn> = {};
let expiryTimer: ReturnType<typeof globalThis.setTimeout> | null = null;
const listeners = new Set<() => void>();

function syncDerivedCaches(next: LiveState) {
  const nextActive: string[] = [];
  const nextByThread: Record<string, LiveTurn> = {};
  for (const t of Object.values(next.turns)) {
    if (t.phase === 'writing') nextActive.push(t.taskId);
    if (t.threadId) nextByThread[t.threadId] = t;
  }
  if (
    nextActive.length !== activeWritingIds.length ||
    nextActive.some((id, idx) => id !== activeWritingIds[idx])
  ) {
    activeWritingIds = nextActive;
  }
  const prevKeys = Object.keys(latestByThread);
  const nextKeys = Object.keys(nextByThread);
  if (
    prevKeys.length !== nextKeys.length ||
    nextKeys.some((k) => latestByThread[k] !== nextByThread[k])
  ) {
    latestByThread = nextByThread;
  }
}

function set(next: LiveState) {
  if (next === state) return;
  state = next;
  syncDerivedCaches(next);
  // A page opened mid-turn did not see the task start.
  for (const t of Object.values(next.turns)) {
    if (t.threadId && !places[t.taskId]) place(t.taskId, { threadId: t.threadId });
  }
  for (const l of listeners) l();
  const waiting = Object.values(state.turns)
    .filter((t) => t.phase === 'done' && !t.expired && t.endedAt !== null)
    .map((t) => (t.endedAt as number) + REPLY_GRACE_MS);
  if (expiryTimer !== null) globalThis.clearTimeout(expiryTimer);
  expiryTimer = null;
  if (waiting.length > 0) {
    expiryTimer = globalThis.setTimeout(
      () => {
        expiryTimer = null;
        set(applyExpiry(state, Date.now()));
      },
      Math.max(50, Math.min(...waiting) - Date.now() + 20),
    );
  }
}

export const liveTurns = {
  frame: (f: AssistantPartialFrame) => set(applyFrame(state, f, Date.now())),
  sync: (f: LiveSyncFrame) => set(applySync(state, f, Date.now())),
  /** False for an event that was already counted here. */
  isNew(seq: number): boolean {
    if (seq <= lastSeq) return false;
    lastSeq = seq;
    return true;
  },
  tool: (taskId: string, step: TurnStep) => set(applyTool(state, taskId, step)),
  held: (taskId: string, tool: string, held: 'waiting' | 'denied') => set(applyHeld(state, taskId, tool, held)),
  decided: (taskId: string, allowed: boolean) => set(applyDecision(state, taskId, allowed)),
  /** From the event that opens a task. */
  opened(taskId: string, payload: unknown) {
    const p = (payload ?? {}) as Record<string, unknown>;
    const text = (k: string) => (typeof p[k] === 'string' && p[k] ? (p[k] as string) : undefined);
    const at: TaskPlace = {
      threadId: text('thread_id'),
      projectId: text('project_id'),
      source: text('source'),
      sessionId: text('session_id'),
    };
    if (!at.threadId && !at.projectId) return;
    place(taskId, at);
    for (const l of listeners) l();
  },
  get: () => state,
  subscribe(l: () => void) {
    listeners.add(l);
    return () => {
      listeners.delete(l);
    };
  },
};

/** Every live turn. Changes several times a second while something is being written. */
export function useLiveTurns(): Record<string, LiveTurn> {
  const get = () => state.turns;
  return useSyncExternalStore(liveTurns.subscribe, get, get);
}

/** Focused selector for one task: re-renders only when that task changes. */
export function useLiveTurnForTask(taskId: string | null | undefined): LiveTurn | null {
  const get = () => (taskId ? (state.turns[taskId] ?? null) : null);
  return useSyncExternalStore(liveTurns.subscribe, get, get);
}

/** Focused selector for the latest turn on a thread: ignores unrelated threads. */
export function useLiveTurnForThread(threadId: string | null): LiveTurn | null {
  const get = () => (threadId ? (latestByThread[threadId] ?? null) : null);
  return useSyncExternalStore(liveTurns.subscribe, get, get);
}

/** Ordered IDs of turns currently writing (referentially stable unless set changes). */
export function useActiveWritingTaskIds(): string[] {
  const get = () => activeWritingIds;
  return useSyncExternalStore(liveTurns.subscribe, get, get);
}

/** Tool steps per task. Changes once per step. */
export function useTurnSteps(): Record<string, TurnStep[]> {
  const get = () => state.steps;
  return useSyncExternalStore(liveTurns.subscribe, get, get);
}

/** Where each known task happens. Changes when a task starts. */
export function useTaskPlaces(): Record<string, TaskPlace> {
  const get = () => places;
  return useSyncExternalStore(liveTurns.subscribe, get, get);
}

export function resetLiveTurnsForTest() {
  if (expiryTimer !== null) {
    globalThis.clearTimeout(expiryTimer);
  }
  expiryTimer = null;
  state = emptyLiveState;
  places = {};
  activeWritingIds = [];
  latestByThread = {};
  lastSeq = 0;
}

import { verbFor } from '../components/AgentWatch';
import { translate } from '../i18n';
import { mascotMsg, type MascotKey } from '../i18n/messages/mascot';

/**
 * Mascot state machine: turns the live ledger stream into what the theONEBOT eye shows.
 *
 * Pure functions only (no timers, no DOM), so the store can drive it and tests can
 * replay event sequences. Time is always passed in as epoch milliseconds.
 *
 * Priority, highest first:
 *   offline → approval → error (flash) → writing | acting | thinking (decaying) →
 *   done (flash) → thinking (a task is still RUNNING) → quota (a plan window nearly
 *   used up) → idle
 */

export type MascotState =
  | 'idle'
  | 'thinking'
  | 'writing'
  | 'acting'
  | 'approval'
  | 'done'
  | 'error'
  | 'quota'
  | 'offline';

type Activity = 'thinking' | 'writing' | 'acting';

export interface MascotInput {
  type: string;
  taskId?: string;
  payload?: unknown;
  /** Event time from the ledger (seconds or ms since epoch); omitted for live frames. */
  createdAt?: number;
}

export interface MascotContext {
  connected: boolean;
  approvals: number;
  running: number;
  /** Agent tasks the dashboard currently lists as DONE / FAILED: a rise marks how a run ended. */
  done: number;
  failed: number;
}

/** At or above this share of a subscription window used, an idle mascot shows `quota`. */
export const QUOTA_LOW_USED = 0.9;

export interface MachineState {
  ctx: MascotContext;
  activity: Activity | null;
  activityUntil: number;
  flash: 'done' | 'error' | null;
  flashUntil: number;
  /** Short detail for the caption, e.g. the tool being run; fixed phrases are stored as `msg(key)` tokens. */
  detail: string | null;
  /** Kept apart so later activity cannot overwrite what failed. */
  errorDetail: string | null;
  /** Tasks started by script crons (~4k a day of noise), and finished ones: their last events arrive late. */
  ignoredTasks: string[];
  /** Highest measured use of any subscription window, 0..1; null when unknown. */
  quotaUsed: number | null;
}

/** How long each activity is shown after its last event. */
export const TTL: Record<Activity, number> = { thinking: 12_000, writing: 2_500, acting: 9_000 };
export const FLASH_MS = { done: 2_800, error: 5_000 } as const;
/** Replayed events (the stream reopens with `tail=50`) older than this are ignored. */
export const STALE_MS = 20_000;
const MAX_IGNORED = 400;

export const initialMachine = (): MachineState => ({
  ctx: { connected: false, approvals: 0, running: 0, done: 0, failed: 0 },
  activity: null,
  activityUntil: 0,
  flash: null,
  flashUntil: 0,
  detail: null,
  errorDetail: null,
  ignoredTasks: [],
  quotaUsed: null,
});

/** Fixed detail phrases are kept as tokens so they resolve in the language at display time. */
const MSG_PREFIX = '\u0001';
const msg = (key: MascotKey): string => MSG_PREFIX + key;

/** Plain text of a detail: tokens resolve now, tool names and daemon text pass through. */
export function detailText(detail: string | null): string | null {
  if (detail && detail.startsWith(MSG_PREFIX)) return translate(mascotMsg, detail.slice(1) as MascotKey);
  return detail;
}

const toMs = (t: number) => (t < 1e12 ? t * 1000 : t);

function payloadOf(p: unknown): Record<string, unknown> {
  return p && typeof p === 'object' ? (p as Record<string, unknown>) : {};
}

const str = (v: unknown, max = 48): string | null =>
  typeof v === 'string' && v.trim() ? v.trim().slice(0, max) : null;

function isCronScript(p: Record<string, unknown>): boolean {
  return typeof p.cron_id === 'string' && p.kind === 'script';
}

/** `at` is when the event happened, so a replayed event expires on its own clock. */
function activate(s: MachineState, a: Activity, at: number, detail: string | null): MachineState {
  return { ...s, activity: a, activityUntil: at + TTL[a], detail };
}

/** Folds one stream event into the machine. Returns the same object when nothing changed. */
export function reduceEvent(s: MachineState, ev: MascotInput, now: number): MachineState {
  const t = ev.type.toUpperCase();
  const p = payloadOf(ev.payload);
  if (ev.taskId && s.ignoredTasks.includes(ev.taskId)) return s;
  // Before the stale check: an old script task still emits fresh events later.
  if (t === 'TASK_CREATED' && isCronScript(p)) {
    if (!ev.taskId) return s;
    return { ...s, ignoredTasks: [...s.ignoredTasks, ev.taskId].slice(-MAX_IGNORED) };
  }
  const at = ev.createdAt !== undefined ? Math.min(now, toMs(ev.createdAt)) : now;
  if (now - at > STALE_MS) return s;

  switch (t) {
    case 'TASK_CREATED':
      return activate(s, 'thinking', at, msg('detailStarting'));
    case 'THOUGHT_SUMMARY': {
      const tool = str(p.tool);
      if (tool) return activate(s, 'acting', at, tool);
      // `stage` values are internal ids (user_message_persisted…): no caption detail.
      return activate(s, 'thinking', at, null);
    }
    case 'TOOL_CALL':
      return activate(s, 'acting', at, str(p.tool) ?? str(p.name));
    case 'TOOL_RESULT':
      // The tool returned: the agent goes back to reading the result.
      return activate(s, 'thinking', at, msg('detailReading'));
    case 'ASSISTANT_PARTIAL':
      // Streams many frames a second: only refresh the deadline when already writing.
      if (s.activity === 'writing' && s.activityUntil - now > TTL.writing / 2) return s;
      return activate(s, 'writing', at, null);
    case 'TURN_DONE':
      return {
        ...s,
        activity: null,
        activityUntil: 0,
        flash: 'done',
        flashUntil: at + FLASH_MS.done,
        ignoredTasks: ev.taskId ? [...s.ignoredTasks, ev.taskId].slice(-MAX_IGNORED) : s.ignoredTasks,
      };
    case 'MODEL_CALL':
      return s.activity && s.activityUntil > now ? s : activate(s, 'thinking', at, null);
    case 'ERROR':
      return {
        ...s,
        flash: 'error',
        flashUntil: at + FLASH_MS.error,
        errorDetail: str(p.reason, 60) ?? str(p.message, 60),
      };
    case 'APPROVAL_EXECUTED':
      return activate(s, 'acting', at, msg('detailExecuting'));
    default:
      return s;
  }
}

/** Updates the context (connection, pending approvals, running tasks). */
export function reduceContext(s: MachineState, ctx: MascotContext, now: number): MachineState {
  const prev = s.ctx;
  if (
    prev.connected === ctx.connected &&
    prev.approvals === ctx.approvals &&
    prev.running === ctx.running &&
    prev.done === ctx.done &&
    prev.failed === ctx.failed
  ) {
    return s;
  }
  let next: MachineState = { ...s, ctx };
  // No ledger event marks a task's end. The running count dropping to zero does, and
  // the DONE / FAILED counts tell how it ended: a cancel or suspend raises neither.
  if (prev.connected && ctx.connected && prev.running > 0 && ctx.running === 0) {
    next = { ...next, activity: null, activityUntil: 0 };
    const erroring = s.flash === 'error' && s.flashUntil > now;
    if (ctx.failed > prev.failed && !erroring) {
      next = { ...next, flash: 'error', flashUntil: now + FLASH_MS.error, errorDetail: null };
    } else if (ctx.done > prev.done && !erroring) {
      next = { ...next, flash: 'done', flashUntil: now + FLASH_MS.done };
    }
  }
  return next;
}

export function deriveState(s: MachineState, now: number): MascotState {
  if (!s.ctx.connected) return 'offline';
  if (s.ctx.approvals > 0) return 'approval';
  if (s.flash === 'error' && s.flashUntil > now) return 'error';
  if (s.activity && s.activityUntil > now) return s.activity;
  if (s.flash === 'done' && s.flashUntil > now) return 'done';
  if (s.ctx.running > 0) return 'thinking';
  if (s.quotaUsed !== null && s.quotaUsed >= QUOTA_LOW_USED) return 'quota';
  return 'idle';
}

/** Next instant the derived state can change on its own (a timer must fire then). */
export function nextDeadline(s: MachineState, now: number): number | null {
  const times = [s.activityUntil, s.flashUntil].filter((t) => t > now);
  return times.length ? Math.min(...times) : null;
}

/** "Running Bash"-style verb for a tool (mirrors AgentWatch's verbFor), in the current language. */
export function toolCaption(tool: string): string {
  const now = verbFor(tool).now;
  return /^(Usando|Using) /.test(now) ? now : `${now}…`;
}

const CAPTION_KEY: Record<MascotState, MascotKey> = {
  idle: 'capIdle',
  thinking: 'capThinking',
  writing: 'capWriting',
  acting: 'capActing',
  approval: 'capApproval',
  done: 'capDone',
  error: 'capError',
  quota: 'capQuota',
  offline: 'capOffline',
};

/** Resolved at call time, in the current language. */
export const stateCaption = (state: MascotState): string => translate(mascotMsg, CAPTION_KEY[state]);

/** Caption shown beside the mascot: state plus detail where it helps. */
/** The detail that belongs to a derived state (errors keep their own). */
export function detailFor(s: MachineState, state: MascotState): string | null {
  return state === 'error' ? s.errorDetail : s.detail;
}

export function captionFor(state: MascotState, detail: string | null): string {
  if (!detail) return stateCaption(state);
  const text = detailText(detail) ?? detail;
  if (state === 'acting') return toolCaption(text);
  if (state === 'error') return translate(mascotMsg, 'capFailed', { detail: text });
  if (state === 'thinking') return translate(mascotMsg, 'capThinkingDetail', { detail: text });
  if (state === 'quota') return translate(mascotMsg, 'capQuotaDetail', { detail: text });
  return stateCaption(state);
}

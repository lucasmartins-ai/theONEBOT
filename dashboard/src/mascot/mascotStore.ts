/// <reference types="vite/client" />
import { useMemo, useSyncExternalStore } from 'react';
import { getLang, translate, useLang, type Lang } from '../i18n';
import { mascotMsg } from '../i18n/messages/mascot';
import { api, type DriverQuota } from '../api/client';
import {
  captionFor,
  deriveState,
  detailFor,
  detailText,
  initialMachine,
  nextDeadline,
  reduceContext,
  reduceEvent,
  type MascotContext,
  type MascotInput,
  type MascotState,
} from './mascotMachine';

/**
 * Module-level store for the live mascot. App feeds it stream events and context;
 * mascots subscribe with `useMascot()`. Only mascot components re-render on a state
 * change, never AppShell, and only when the shown state or caption actually changes.
 */

export interface MascotSnapshot {
  state: MascotState;
  caption: string;
  detail: string | null;
  /** True when the dev override (`?mascot=<state>`) is pinning the state. */
  pinned: boolean;
  /** Share of the fullest subscription window still left, 0..1 (the eye's dial gauge). */
  quotaLeft: number;
  /** Language the caption was resolved in. */
  lang: Lang;
}

const STATES: MascotState[] = [
  'idle',
  'thinking',
  'writing',
  'acting',
  'approval',
  'done',
  'error',
  'quota',
  'offline',
];

function readOverride(): MascotState | null {
  if (!import.meta.env.DEV || typeof window === 'undefined') return null;
  const v = new URLSearchParams(window.location.search).get('mascot');
  return v && (STATES as string[]).includes(v) ? (v as MascotState) : null;
}

let machine = initialMachine();
let override: MascotState | null = readOverride();
let poke: { until: number } | null = null;
let quotaDetail: string | null = null;
let timer: number | null = null;
const listeners = new Set<() => void>();

function compute(now: number): MascotSnapshot {
  const lang = getLang();
  const quotaLeft = machine.quotaUsed === null ? 1 : Math.max(0, 1 - machine.quotaUsed);
  if (override) {
    const detail = override === 'acting' ? 'Bash' : override === 'quota' ? 'Claude 92%' : null;
    const left = override === 'quota' ? 0.08 : quotaLeft;
    return { state: override, caption: captionFor(override, detail), detail, pinned: true, quotaLeft: left, lang };
  }
  const state = deriveState(machine, now);
  // A click on an idle mascot gets a short happy reaction.
  if (poke && poke.until > now && (state === 'idle' || state === 'quota')) {
    return { state: 'done', caption: translate(mascotMsg, 'pokeHello'), detail: null, pinned: false, quotaLeft, lang };
  }
  if (state === 'quota') {
    return { state, caption: captionFor(state, quotaDetail), detail: quotaDetail, pinned: false, quotaLeft, lang };
  }
  if (state === 'idle' || state === 'offline' || state === 'approval' || state === 'done') {
    return { state, caption: captionFor(state, null), detail: null, pinned: false, quotaLeft, lang };
  }
  const raw = detailFor(machine, state);
  return { state, caption: captionFor(state, raw), detail: detailText(raw), pinned: false, quotaLeft, lang };
}

let snapshot: MascotSnapshot = compute(Date.now());

function schedule(now: number) {
  if (timer !== null) {
    window.clearTimeout(timer);
    timer = null;
  }
  const deadlines = [nextDeadline(machine, now), poke && poke.until > now ? poke.until : null].filter(
    (t): t is number => t !== null,
  );
  if (!deadlines.length) return;
  const wait = Math.max(30, Math.min(...deadlines) - now + 10);
  timer = window.setTimeout(() => publish(), wait);
}

function publish() {
  const now = Date.now();
  const next = compute(now);
  if (
    next.state !== snapshot.state ||
    next.caption !== snapshot.caption ||
    next.pinned !== snapshot.pinned ||
    next.lang !== snapshot.lang ||
    next.detail !== snapshot.detail ||
    next.quotaLeft !== snapshot.quotaLeft
  ) {
    snapshot = next;
    for (const l of listeners) l();
  }
  schedule(now);
}

export const mascotStore = {
  push(ev: MascotInput) {
    const now = Date.now();
    const next = reduceEvent(machine, ev, now);
    if (next === machine) return;
    machine = next;
    publish();
  },
  setContext(ctx: MascotContext) {
    const next = reduceContext(machine, ctx, Date.now());
    if (next === machine) return;
    machine = next;
    publish();
  },
  poke() {
    poke = { until: Date.now() + 1_400 };
    publish();
  },
  /** Dev/test only: pins a state (null releases it). */
  pin(state: MascotState | null) {
    override = state;
    publish();
  },
  /** Highest window use (0..1) and a short label such as "Claude 92%"; null when unknown. */
  setQuota(used: number | null, detail: string | null) {
    if (used === machine.quotaUsed && detail === quotaDetail) return;
    machine = { ...machine, quotaUsed: used };
    quotaDetail = detail;
    publish();
  },
  subscribe(l: () => void) {
    listeners.add(l);
    startQuotaPolling();
    return () => listeners.delete(l);
  },
  get: () => snapshot,
  /** Same state, resolved again (language changed since the last publish). */
  refresh: () => compute(Date.now()),
};

export function useMascot(): MascotSnapshot {
  const lang = useLang();
  const snap = useSyncExternalStore(mascotStore.subscribe, mascotStore.get, mascotStore.get);
  // A language switch publishes nothing, so re-resolve the caption here.
  return useMemo(() => (snap.lang === lang ? snap : mascotStore.refresh()), [snap, lang]);
}

/** Readings older than this are not trusted to say the quota is low now. */
const QUOTA_FRESH_S = 6 * 3600;
const QUOTA_POLL_MS = 5 * 60_000;
let quotaTimer: number | null = null;
let lastQuotaPollAt = 0;
/** Epoch seconds after which the last reading no longer holds. */
let quotaUntil = 0;

/** The fullest fresh, unexpired window across drivers. Pure, for tests. */
export function fullestWindow(
  quotas: DriverQuota[],
  nowS: number,
): { used: number; detail: string; until: number } | null {
  let best: { used: number; detail: string; until: number } | null = null;
  for (const q of quotas) {
    for (const w of q.windows) {
      if (nowS - w.observed_at > QUOTA_FRESH_S) continue;
      if (w.resets_at !== null && w.resets_at <= nowS) continue;
      const used = Math.max(0, Math.min(1, w.used_percent / 100));
      if (!best || used > best.used) {
        const name = q.driver.charAt(0).toUpperCase() + q.driver.slice(1);
        // The reading stops counting at the window reset or when it goes stale.
        const until = Math.min(w.resets_at ?? Infinity, w.observed_at + QUOTA_FRESH_S);
        best = { used, detail: `${name} ${Math.floor(used * 100)}%`, until };
      }
    }
  }
  return best;
}

function pollQuota() {
  if (typeof document !== 'undefined' && document.hidden) return;
  lastQuotaPollAt = Date.now();
  api
    .quotas()
    .then((r) => {
      const f = fullestWindow(r.quotas, Date.now() / 1000);
      quotaUntil = f ? f.until : 0;
      mascotStore.setQuota(f ? f.used : null, f ? f.detail : null);
    })
    .catch(() => {
      // Unreachable daemon: keep the last reading only while it still holds.
      if (Date.now() / 1000 >= quotaUntil) mascotStore.setQuota(null, null);
    });
}

function startQuotaPolling() {
  if (quotaTimer !== null || typeof window === 'undefined') return;
  pollQuota();
  quotaTimer = window.setInterval(pollQuota, QUOTA_POLL_MS);
  if (typeof document !== 'undefined') {
    document.addEventListener('visibilitychange', () => {
      if (!document.hidden && Date.now() - lastQuotaPollAt >= 30_000) {
        pollQuota();
      }
    });
  }
}

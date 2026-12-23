import { useSyncExternalStore } from 'react';
import { DEFAULT_STYLE, EYES, METALS, type MascotStyle } from './forge/model';

/**
 * The mascot's look (metal, eye, inscription glow, personality, forge or terminal mode),
 * kept in this browser's localStorage. Kept apart from ThemeConfig on purpose: the daemon
 * validates and rewrites that payload, and a daemon without these fields would drop them.
 */

const KEY = 'lb.mascot.v3';
/** v2 had no ink ring: its metal and eye carry over, the mode resets to the new default. */
const LEGACY_KEY = 'lb.mascot.v2';
const listeners = new Set<() => void>();

const clamp01 = (n: unknown, d: number) =>
  typeof n === 'number' && Number.isFinite(n) ? Math.max(0, Math.min(1, n)) : d;

function sanitize(raw: unknown): MascotStyle {
  const r = raw && typeof raw === 'object' ? (raw as Record<string, unknown>) : {};
  return {
    mode: r.mode === 'terminal' || r.mode === 'forge' || r.mode === 'eye' || r.mode === 'ink' ? r.mode : DEFAULT_STYLE.mode,
    metal: typeof r.metal === 'string' && Object.hasOwn(METALS, r.metal) ? (r.metal as MascotStyle['metal']) : DEFAULT_STYLE.metal,
    eye: typeof r.eye === 'string' && Object.hasOwn(EYES, r.eye) ? (r.eye as MascotStyle['eye']) : DEFAULT_STYLE.eye,
    glow: clamp01(r.glow, DEFAULT_STYLE.glow),
    restless: clamp01(r.restless, DEFAULT_STYLE.restless),
  };
}

function load(): MascotStyle {
  try {
    if (typeof localStorage === 'undefined') return { ...DEFAULT_STYLE };
    const s = localStorage.getItem(KEY);
    if (s) return sanitize(JSON.parse(s));
    const old = localStorage.getItem(LEGACY_KEY);
    return old ? sanitize({ ...JSON.parse(old), mode: DEFAULT_STYLE.mode }) : { ...DEFAULT_STYLE };
  } catch {
    return { ...DEFAULT_STYLE };
  }
}

let current = load();

export const mascotPrefs = {
  get: () => current,
  set(patch: Partial<MascotStyle>) {
    current = sanitize({ ...current, ...patch });
    try {
      localStorage.setItem(KEY, JSON.stringify(current));
    } catch {
      // Private mode or full storage: the choice still applies for this visit.
    }
    for (const l of listeners) l();
  },
  reset() {
    mascotPrefs.set({ ...DEFAULT_STYLE });
  },
  subscribe(l: () => void) {
    listeners.add(l);
    return () => {
      listeners.delete(l);
    };
  },
};

// Another tab changed the look: follow it.
if (typeof window !== 'undefined') {
  window.addEventListener('storage', (e) => {
    if (e.key !== KEY && e.key !== null) return; // null: the other tab cleared storage
    current = load();
    for (const l of listeners) l();
  });
}

export function useMascotStyle(): MascotStyle {
  return useSyncExternalStore(mascotPrefs.subscribe, mascotPrefs.get, mascotPrefs.get);
}

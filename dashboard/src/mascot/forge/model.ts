/**
 * Shared model for the Forja mascot: states, the user's style choices, colour helpers
 * and the pose engine (where the eye looks, how open it is). The two renderers
 * (forge.ts, terminal.ts) are pure functions of (size, pose, style).
 */
import { translate } from '../../i18n';
import { mascotMsg, type MascotKey } from '../../i18n/messages/mascot';

export type ForgeState =
  | 'idle'
  | 'thinking'
  | 'writing'
  | 'acting'
  | 'approval'
  | 'done'
  | 'error'
  | 'quota'
  | 'offline';

export const FORGE_STATES: ForgeState[] = [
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

const STATE_KEY: Record<ForgeState, MascotKey> = {
  idle: 'stateIdle',
  thinking: 'stateThinking',
  writing: 'stateWriting',
  acting: 'stateActing',
  approval: 'stateApproval',
  done: 'stateDone',
  error: 'stateError',
  quota: 'stateQuota',
  offline: 'stateOffline',
};

/** Resolved at call time: a component showing it must call `useLang()`. */
export const stateLabel = (s: ForgeState): string => translate(mascotMsg, STATE_KEY[s]);

export const METALS = {
  gold: { stops: ['#2a1803', '#7a4d0f', '#d99a34', '#ffe3a0'] },
  rose: { stops: ['#2c120e', '#83432f', '#df9277', '#ffe0d2'] },
  silver: { stops: ['#15181c', '#555e68', '#c2cad3', '#ffffff'] },
  obsidian: { stops: ['#040406', '#17171e', '#43434f', '#a9a9c4'] },
} as const;
export type MetalKey = keyof typeof METALS;

export const EYES = {
  amber: { hex: '#f2a33a' },
  green: { hex: '#5fd39b' },
  blue: { hex: '#6fa8ff' },
  violet: { hex: '#b18cff' },
} as const;
export type EyeKey = keyof typeof EYES;

/** ink: the hand-inked ring (default); eye: pixel art; forge: the painted ring; terminal: ASCII. */
export type RenderMode = 'ink' | 'eye' | 'forge' | 'terminal';

export interface MascotStyle {
  mode: RenderMode;
  metal: MetalKey;
  eye: EyeKey;
  /** Inscription glow, 0..1. */
  glow: number;
  /** Personality, 0 calm .. 1 restless: saccade speed, scan and blink rate. */
  restless: number;
}

export const DEFAULT_STYLE: MascotStyle = {
  mode: 'ink',
  metal: 'gold',
  eye: 'amber',
  glow: 0.6,
  restless: 0.35,
};

export interface Pose {
  state: ForgeState;
  look: { x: number; y: number };
  open: number;
  hover: boolean;
  /** Seconds (animation clock); 0 when not animating. */
  t: number;
  /** Seconds since the state changed. */
  since: number;
  /** Seconds since the current loop began: the state changed, or the pointer went quiet. */
  loop: number;
  /** The eye is on the pointer right now. */
  following: boolean;
  /** 1 right after a click, decays to 0. */
  bounce: number;
  animate: boolean;
  /** Quota left, 0..1 (the dial gauge in the `quota` state). */
  quota: number;
  /** Inscription text: the live task, or null for the state's own word. */
  text: string | null;
}

export const STATE_TEXT: Record<ForgeState, string> = {
  idle: 'look for one',
  thinking: 'thinking',
  writing: 'writing',
  acting: 'working',
  approval: 'awaiting you',
  done: 'done',
  error: 'failed',
  quota: 'quota low',
  offline: 'offline',
};

export const BASE_OPEN: Record<ForgeState, number> = {
  idle: 1,
  thinking: 0.45,
  writing: 0.6,
  acting: 0.75,
  approval: 1,
  done: 0.9,
  error: 0.6,
  quota: 0.5,
  offline: 0.08,
};

export function hexRgb(h: string): [number, number, number] {
  return [parseInt(h.slice(1, 3), 16), parseInt(h.slice(3, 5), 16), parseInt(h.slice(5, 7), 16)];
}
export function rgba(h: string, a: number): string {
  const [r, g, b] = hexRgb(h);
  return `rgba(${r},${g},${b},${a})`;
}
export function mix(h1: string, h2: string, k: number): string {
  const a = hexRgb(h1);
  const b = hexRgb(h2);
  return `rgb(${a.map((v, i) => Math.round(v + (b[i] - v) * k)).join(',')})`;
}

export function eyeHex(state: ForgeState, style: MascotStyle): string {
  if (state === 'error') return '#ff5a4a';
  if (state === 'approval') return '#7fb2ff';
  if (state === 'offline') return '#77706a';
  return EYES[style.eye].hex;
}

/** A still pose for exports, sheets and reduced motion. */
export function stillPose(state: ForgeState, quota = 0.18, text: string | null = null): Pose {
  return {
    state,
    look: restLook(state),
    open: BASE_OPEN[state],
    hover: false,
    t: 0,
    since: 1,
    loop: 0,
    following: false,
    bounce: 0,
    animate: false,
    quota,
    text,
  };
}

function restLook(state: ForgeState): { x: number; y: number } {
  switch (state) {
    case 'thinking':
      return { x: -0.45, y: -0.55 };
    case 'writing':
      return { x: 0, y: 0.45 };
    case 'acting':
      return { x: 0.75, y: 0.55 };
    case 'error':
      return { x: 0.1, y: 0.45 };
    case 'quota':
      return { x: 0, y: 0.5 };
    default:
      return { x: 0, y: 0 };
  }
}

/** Drives look, blink, hover and click reactions frame by frame. */
export class PoseEngine {
  pose: Pose = stillPose('idle');
  actTarget = { x: 0.75, y: 0.55 };
  private stateAt = 0;
  private loopAt = 0;
  private scan = { x: 0, y: 0 };
  private nextScan = 0;
  private nextBlink = 1.2;
  private blinkStart = -1;
  private clickAt = -10;
  private pointer: { x: number; y: number; at: number } | null = null;

  setState(s: ForgeState, t: number) {
    if (s !== this.pose.state) {
      this.pose.state = s;
      this.stateAt = t;
      this.loopAt = t;
    }
  }
  onPointer(x: number, y: number) {
    this.pointer = { x, y, at: performance.now() };
  }
  onClick(t: number) {
    this.clickAt = t;
  }

  private isFollowing(rect: DOMRect | null): boolean {
    return this.pose.state === 'idle' && !!rect && !!this.pointer && performance.now() - this.pointer.at < 2500;
  }

  private target(t: number, rect: DOMRect | null, restless: number) {
    const p = this.pose;
    switch (p.state) {
      case 'approval':
        return { x: 0, y: 0.1 };
      case 'thinking':
        return { x: -0.5 + 0.15 * Math.sin(t * 0.7), y: -0.6 };
      case 'acting':
        return { x: this.actTarget.x + 0.15 * Math.sin(t * 3.1), y: this.actTarget.y };
      case 'writing': {
        // Reads along a line left to right, then snaps back to the next one.
        const line = (t * 0.55) % 1;
        const row = Math.floor(t * 0.55) % 3;
        return { x: -0.75 + 1.5 * line, y: 0.25 + 0.15 * row };
      }
      case 'idle':
        break;
      default:
        return restLook(p.state);
    }
    if (this.isFollowing(rect) && this.pointer && rect) {
      const reach = Math.max(rect.width * 3, 360);
      return {
        x: Math.max(-1, Math.min(1, (this.pointer.x - (rect.left + rect.width / 2)) / reach)),
        y: Math.max(-1, Math.min(1, (this.pointer.y - (rect.top + rect.height / 2)) / reach)),
      };
    }
    if (t > this.nextScan) {
      this.nextScan = t + (3.6 - 2.6 * restless) * (0.6 + Math.random());
      this.scan = { x: (Math.random() * 2 - 1) * 0.9, y: (Math.random() * 2 - 1) * 0.6 };
    }
    return this.scan;
  }

  step(t: number, dt: number, animate: boolean, restless: number, rect: DOMRect | null) {
    const p = this.pose;
    p.animate = animate;
    if (!animate) {
      const s = stillPose(p.state, p.quota, p.text);
      s.look = p.state === 'acting' ? { ...this.actTarget } : s.look;
      s.hover = p.hover;
      this.pose = s;
      return;
    }
    const following = this.isFollowing(rect);
    if (p.following && !following) this.loopAt = t;
    p.following = following;
    const tg = this.target(t, rect, restless);
    const k = Math.min(1, dt * (8 + 10 * restless));
    p.look.x += (tg.x - p.look.x) * k;
    p.look.y += (tg.y - p.look.y) * k;
    let open = BASE_OPEN[p.state];
    if (p.hover && p.state === 'idle') open = 1.08;
    if (p.state !== 'offline' && p.state !== 'error') {
      if (t > this.nextBlink) {
        this.blinkStart = t;
        this.nextBlink = t + (5.5 - 3.5 * restless) * (0.6 + Math.random() * 0.8);
      }
      const b = (t - this.blinkStart) / 0.18;
      if (this.blinkStart >= 0 && b < 1) open *= Math.abs(1 - 2 * b) ** 0.7;
    }
    const sinceClick = t - this.clickAt;
    if (sinceClick < 0.5) open *= 0.35 + 0.65 * (sinceClick / 0.5); // squint on a poke
    p.open = open;
    p.t = t;
    p.since = t - this.stateAt;
    p.loop = t - this.loopAt;
    p.bounce = Math.max(0, 1 - sinceClick / 0.6);
  }
}

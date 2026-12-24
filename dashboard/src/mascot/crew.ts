/**
 * The crew: the signet ring mascot and six original fantasy archetypes
 * (halfling, wizard, orc, elf, ranger, goblin). Their pictures live in ./fellows.
 */
import { translate } from '../i18n';
import { mascotMsg, type MascotKey } from '../i18n/messages/mascot';
import type { ForgeState } from './forge/model';

export type Mood = 'idle' | 'thinking' | 'working' | 'waiting' | 'done' | 'tired' | 'error' | 'asleep';
export type Archetype = 'pip' | 'sage' | 'grak' | 'wren' | 'rook' | 'nib';

export const ARCHETYPES: Archetype[] = ['sage', 'wren', 'rook', 'grak', 'pip', 'nib'];

/** Proper names and hues; `kind` and `blurb` follow the language, see `archetypeKind` / `archetypeBlurb`. */
export const ARCHETYPE_INFO: Record<Archetype, { name: string; hue: number }> = {
  pip: { name: 'Pip', hue: 42 },
  sage: { name: 'Sage', hue: 228 },
  grak: { name: 'Grak', hue: 8 },
  wren: { name: 'Wren', hue: 160 },
  rook: { name: 'Rook', hue: 95 },
  nib: { name: 'Nib', hue: 270 },
};

const KIND_KEY: Record<Archetype, MascotKey> = {
  pip: 'kindPip',
  sage: 'kindSage',
  grak: 'kindGrak',
  wren: 'kindWren',
  rook: 'kindRook',
  nib: 'kindNib',
};
const BLURB_KEY: Record<Archetype, MascotKey> = {
  pip: 'blurbPip',
  sage: 'blurbSage',
  grak: 'blurbGrak',
  wren: 'blurbWren',
  rook: 'blurbRook',
  nib: 'blurbNib',
};

/** Resolved at call time: a component showing it must call `useLang()`. */
export const archetypeKind = (a: Archetype): string => translate(mascotMsg, KIND_KEY[a]);
export const archetypeBlurb = (a: Archetype): string => translate(mascotMsg, BLURB_KEY[a]);

/** Default face for each CLI the daemon drives. */
export function archetypeForSource(source: string): Archetype {
  switch (source) {
    case 'claude-code':
      return 'sage';
    case 'codex-cli':
      return 'wren';
    case 'antigravity':
      return 'rook';
    case 'grok-build':
      return 'grak';
    default:
      return 'pip';
  }
}

export function moodForState(s: ForgeState): Mood {
  switch (s) {
    case 'thinking':
      return 'thinking';
    case 'writing':
    case 'acting':
      return 'working';
    case 'approval':
      return 'waiting';
    case 'done':
      return 'done';
    case 'error':
      return 'error';
    case 'quota':
      return 'tired';
    case 'offline':
      return 'asleep';
    default:
      return 'idle';
  }
}

export const cleanHue = (h: unknown): number => {
  const n = typeof h === 'number' && Number.isFinite(h) ? Math.round(h) : 0;
  return ((n % 360) + 360) % 360;
};

/** Below this size the figure is cropped to a head portrait. */
export const PORTRAIT_MAX = 56;

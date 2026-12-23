import type { BotKind, BotLook } from '../api/bots';
import { ARCHETYPES, type Archetype } from '../mascot/crew';
import { useEffect, useRef } from 'react';
import { DEFAULT_STYLE, stillPose } from '../mascot/forge/model';
import { drawPixelEye } from '../mascot/forge/pixeleye';
import { Fellow } from './Fellow';

/** Archetype that stands in for a legacy look (orb, pixel, bloom), by the bot's kind. */
const LEGACY_BY_KIND: Record<BotKind, Archetype> = {
  assistant: 'pip',
  researcher: 'rook',
  coder: 'wren',
  writer: 'sage',
  monitor: 'nib',
  custom: 'sage',
};

export function archetypeOf(look: BotLook, kind: BotKind = 'custom'): Archetype | 'ring' {
  if (look === 'ring') return 'ring';
  return (ARCHETYPES as string[]).includes(look) ? (look as Archetype) : LEGACY_BY_KIND[kind];
}

/**
 * A bot's face: the signet ring (hue-shifted) or one of the six crew archetypes,
 * whose clothing takes the bot's hue. Idle motion comes from `.lb-bot-avatar` in index.css.
 */
export function BotAvatar({
  look,
  hue,
  size = 56,
  kind,
}: {
  look: BotLook;
  hue: number;
  size?: number;
  kind?: BotKind;
}) {
  const a = archetypeOf(look, kind);
  if (a === 'ring') {
    // The gold ring sits near 40°: rotate from there to the chosen hue.
    return (
      <span className="inline-flex" style={{ filter: `hue-rotate(${hue - 40}deg)` }}>
        <StillRing size={size} />
      </span>
    );
  }
  return <Fellow archetype={a} hue={hue} size={size} />;
}

/**
 * The ring-eye drawn once in gold, whatever the user's mascot metal, so each bot's hue
 * shift lands on the same base colour. Static: no animation loop per avatar.
 */
function StillRing({ size }: { size: number }) {
  const ref = useRef<HTMLCanvasElement>(null);
  useEffect(() => {
    const cv = ref.current;
    const ctx = cv?.getContext('2d');
    if (!cv || !ctx) return;
    const px = Math.round(size * Math.min(2, window.devicePixelRatio || 1));
    cv.width = cv.height = px;
    ctx.clearRect(0, 0, px, px);
    drawPixelEye(ctx, px, stillPose('idle'), { ...DEFAULT_STYLE, metal: 'gold' });
  }, [size]);
  return <canvas ref={ref} aria-hidden="true" style={{ width: size, height: size }} />;
}

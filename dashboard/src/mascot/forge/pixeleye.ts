import { inscriptionText } from './forge';
import { METALS, eyeHex, hexRgb, type ForgeState, type MascotStyle, type Pose } from './model';

/**
 * The main mascot in pixel art: a gold ring seen face-on, its band engraved all the way
 * round with the inscription, and one living eye filling the hole. The eye follows the
 * pointer (PoseEngine), blinks, and its pupil, lids and colour carry the state.
 *
 * Built on a small grid (32 px, or 20 px for tiny sizes) and scaled up by whole pixels,
 * so edges stay crisp. Runes are the ring cipher reduced to 3x3 bitmaps: each letter of
 * the live text always draws the same glyph. Original script.
 */

type RGB = [number, number, number];

const SPIN: Partial<Record<ForgeState, number>> = { idle: 1, thinking: 5, writing: 2, acting: 9, approval: 0.5 };
/** Pupil radius as a share of the iris radius. */
const PUPIL: Record<ForgeState, number> = {
  idle: 0.45,
  thinking: 0.3,
  writing: 0.38,
  acting: 0.4,
  approval: 0.68,
  done: 0.5,
  error: 0.26,
  quota: 0.42,
  offline: 0.45,
};
/** How strongly the runes glow in each state, before the user's glow setting. */
const RUNE_GLOW: Record<ForgeState, number> = {
  idle: 0.35,
  thinking: 1,
  writing: 0.9,
  acting: 0.8,
  approval: 0.85,
  done: 1,
  error: 0.5,
  quota: 0.3,
  offline: 0,
};

const SCLERA: RGB = [236, 227, 210];
const SCLERA_SHADE: RGB = [196, 184, 166];
const SCLERA_EDGE: RGB = [150, 138, 122];
const INK: RGB = [14, 10, 8];

const lerp = (a: RGB, b: RGB, k: number): RGB => [
  Math.round(a[0] + (b[0] - a[0]) * k),
  Math.round(a[1] + (b[1] - a[1]) * k),
  Math.round(a[2] + (b[2] - a[2]) * k),
];
const rgb = (hex: string): RGB => hexRgb(hex);

function parseColor(c: string): RGB {
  if (c.startsWith('#')) return rgb(c);
  const m = c.match(/\d+/g);
  return m ? [Number(m[0]), Number(m[1]), Number(m[2])] : [255, 255, 255];
}

/** A 3x3 rune for one character, stable per character; null for a space. */
const runeCache = new Map<string, number>();
function rune(ch: string): number {
  const hit = runeCache.get(ch);
  if (hit !== undefined) return hit;
  let h = 2166136261 ^ ch.charCodeAt(0);
  h = Math.imul(h ^ (h >>> 13), 1597334677);
  h ^= h >>> 16;
  // A full stem down the middle and one or two side twigs: reads as a carved letter,
  // stays sparse enough that neighbours do not run together.
  const twigs = [0b100_000_000, 0b001_000_000, 0b000_100_000, 0b000_001_000, 0b000_000_100, 0b000_000_001];
  let bits = 0b010_010_010 | twigs[(h >>> 3) % 6];
  if (h & 1) bits |= twigs[(h >>> 7) % 6];
  runeCache.set(ch, bits);
  return bits;
}

interface Grid {
  n: number;
  r: number;
  ri: number;
  /** Rune band: first row radius and row count. */
  r0: number;
  rows: number;
  /** Rune cell width along the band, gap included. */
  cell: number;
  iris: number;
}

const BIG: Grid = { n: 32, r: 15.7, ri: 9.2, r0: 11, rows: 3, cell: 4, iris: 4.3 };
const SMALL: Grid = { n: 20, r: 9.8, ri: 5.6, r0: 7, rows: 1, cell: 2, iris: 2.8 };

/** The grid that draws largest at a whole-pixel scale (32 px wins from 64 px up). */
function gridFor(S: number): Grid {
  return Math.floor(S / 32) * 32 >= Math.floor(S / 20) * 20 && S >= 32 ? BIG : SMALL;
}

let scratch: HTMLCanvasElement | null = null;

export function drawPixelEye(ctx: CanvasRenderingContext2D, S: number, p: Pose, style: MascotStyle) {
  const g = gridFor(S);
  const { n } = g;
  if (!scratch) scratch = document.createElement('canvas');
  if (scratch.width !== n) scratch.width = scratch.height = n;
  const sctx = scratch.getContext('2d');
  if (!sctx) return;
  const img = sctx.createImageData(n, n);
  const data = img.data;

  const offline = p.state === 'offline';
  const stops = METALS[style.metal].stops.map(rgb) as RGB[];
  const eye = parseColor(eyeHex(p.state, style));
  const glowK = Math.min(1, RUNE_GLOW[p.state] * (0.35 + style.glow));
  const c = n / 2;

  // Inscription laid round the band, one cell per character, a dot between words.
  const text = ` ${inscriptionText(p)} `;
  const mid = g.r0 + g.rows / 2;
  const circ = 2 * Math.PI * mid;
  const cells = Math.max(1, Math.floor(circ / g.cell));
  const shift = p.animate ? Math.floor(p.t * (SPIN[p.state] ?? 0)) : 0;

  // Eye geometry, in whole pixels so the pupil moves one pixel at a time.
  const reach = g.ri - g.iris - 1.2;
  const ix = c + Math.round(Math.max(-1, Math.min(1, p.look.x)) * reach);
  const iy = c + Math.round(Math.max(-1, Math.min(1, p.look.y)) * reach * 0.8);
  const pupil = Math.max(1, g.iris * PUPIL[p.state] * (p.hover && p.state === 'idle' ? 1.15 : 1));
  const open = Math.max(0, Math.min(1.08, p.open));
  const top = -open * g.ri;
  // Content and done states push the lower lid up: a smiling eye.
  const bottom = (p.state === 'done' ? 0.45 : 1) * Math.max(open, 0.08) * g.ri;

  for (let y = 0; y < n; y++) {
    for (let x = 0; x < n; x++) {
      const dx = x + 0.5 - c;
      const dy = y + 0.5 - c;
      const d = Math.hypot(dx, dy);
      let col: RGB | null = null;

      if (d < g.r && d >= g.ri) {
        // Band: a torus lit from the upper left, quantised to the metal's four stops.
        const half = (g.r - g.ri) / 2;
        const nr = (d - (g.ri + half)) / half;
        const ux = dx / d;
        const uy = dy / d;
        const nz = Math.sqrt(Math.max(0, 1 - nr * nr));
        const lum = -0.55 * ux * nr - 0.6 * uy * nr + 0.6 * nz;
        const tone = lum > 0.78 ? 3 : lum > 0.42 ? 2 : lum > 0.05 ? 1 : 0;
        col = stops[tone];
        if (d >= g.r - 0.9) col = lerp(stops[Math.max(0, tone - 1)], INK, 0.35);

        // Engraving: a dark channel cut into the band, the runes standing in it.
        const row = Math.floor(d - g.r0);
        if (row >= 0 && row < g.rows) {
          col = lerp(stops[0], INK, 0.25 + (uy < 0 ? 0 : 0.2));
          const a = (Math.atan2(dy, dx) + Math.PI / 2 + 2 * Math.PI) % (2 * Math.PI);
          const along = Math.floor((a / (2 * Math.PI)) * cells * g.cell) + shift;
          // Index the text itself, not the cell, so a long inscription scrolls through in full.
          const ci = Math.floor(along / g.cell);
          const cx = along % g.cell;
          const ch = text[ci % text.length];
          let on = false;
          if (g.rows === 3) {
            if (cx < 3) {
              on = ch === ' ' ? row === 1 && cx === 1 : ((rune(ch) >> (8 - ((2 - row) * 3 + cx))) & 1) === 1;
            }
          } else {
            on = cx === 0 && ch !== ' ';
          }
          if (on) {
            const gold = stops[uy < -0.3 ? 3 : 2];
            col = offline ? stops[1] : lerp(gold, lerp(eye, [255, 244, 214], 0.3), glowK * 0.85);
          }
        }
      } else if (d < g.ri) {
        // The eye. The band's inner wall throws a dark ring onto it.
        if (d >= g.ri - 0.9) col = lerp(stops[0], INK, 0.4);
        else {
          const ly = dy;
          if (ly < top || ly > bottom) {
            // Lids: dark metal, a lighter edge where they meet the eye.
            const edge = ly < top ? top - ly < 1 : ly - bottom < 1;
            col = edge ? stops[0] : lerp(stops[1], stops[0], 0.35 + (dy > 0 ? 0.25 : 0));
          } else {
            const shade = (dx + dy) / (2 * g.ri);
            col = lerp(SCLERA, SCLERA_SHADE, Math.max(0, Math.min(1, 0.15 + shade * 1.4)));
            if (d >= g.ri - 1.9) col = lerp(col, SCLERA_EDGE, 0.6);
            const di = Math.hypot(x + 0.5 - ix, y + 0.5 - iy);
            if (di < g.iris) {
              const rim = di >= g.iris - 1;
              const lower = (y + 0.5 - iy) / g.iris;
              col = rim ? lerp(eye, INK, 0.55) : lerp(lerp(eye, INK, 0.25), eye, Math.max(0, Math.min(1, 0.4 + lower)));
              if (di < pupil) col = INK;
              // Catchlights.
              const hx = x - Math.round(ix - g.iris * 0.45);
              const hy = y - Math.round(iy - g.iris * 0.5);
              if (hx >= 0 && hx < (n > 20 ? 2 : 1) && hy >= 0 && hy < (n > 20 ? 2 : 1)) col = [255, 252, 240];
              if (n > 20 && x === Math.round(ix + g.iris * 0.35) && y === Math.round(iy + g.iris * 0.3)) {
                col = lerp(col, [255, 252, 240], 0.6);
              }
            }
            // Shadow under the upper lid.
            if (ly - top < 1.2 && open < 1.05) col = lerp(col, INK, 0.3);
          }
        }
      }

      if (!col) continue;
      if (offline) {
        const l = Math.round(col[0] * 0.3 + col[1] * 0.55 + col[2] * 0.15);
        col = lerp(col, [l, l, l], 0.75);
      }
      const o = (y * n + x) * 4;
      data[o] = col[0];
      data[o + 1] = col[1];
      data[o + 2] = col[2];
      data[o + 3] = 255;
    }
  }
  sctx.putImageData(img, 0, 0);

  // Whole-pixel scale when it fits, centred.
  const k = S >= n ? Math.floor(S / n) : S / n;
  const w = n * k;
  const off = Math.floor((S - w) / 2);
  ctx.save();
  ctx.imageSmoothingEnabled = false;
  ctx.drawImage(scratch, off, off, w, w);
  ctx.restore();
}

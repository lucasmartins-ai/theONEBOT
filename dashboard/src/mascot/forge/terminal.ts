import { inscriptionText } from './forge';
import { METALS, eyeHex, hexRgb, type ForgeState, type MascotStyle, type Pose } from './model';

/**
 * Terminal mode: the same ring and eye as a luminance field mapped to characters, with
 * the inscription as plain readable text. Below 120 px it draws square pixels instead.
 * Also produces an ANSI (24-bit colour) file that `cat` prints in any modern terminal.
 */

type RGB = [number, number, number];
type Cell = [string, RGB];

const RAMP = ' .,:;-=+*x#%@';
const SPIN: Partial<Record<ForgeState, number>> = { idle: 0.04, thinking: 0.15, acting: 0.3, writing: 0.05 };
const APERTURE: Record<ForgeState, number> = {
  idle: 0.36,
  thinking: 0.14,
  writing: 0.2,
  acting: 0.24,
  approval: 0.5,
  done: 0.3,
  error: 0.22,
  quota: 0.3,
  offline: 0.3,
};
const INSCRIPTION_GLOW: Partial<Record<ForgeState, number>> = {
  thinking: 1,
  writing: 1,
  acting: 0.9,
  approval: 0.8,
  done: 1,
};

const inEl = (u: number, v: number, cx: number, cy: number, rx: number, ry: number) =>
  ((u - cx) / rx) ** 2 + ((v - cy) / ry) ** 2;
const lerp = (a: RGB, b: RGB, k: number): RGB =>
  [0, 1, 2].map((i) => Math.round(a[i] + (b[i] - a[i]) * k)) as RGB;

function metalAt(stops: readonly string[], l: number): RGB {
  const x = Math.max(0, Math.min(0.999, l)) * 3;
  const i = Math.floor(x);
  return lerp(hexRgb(stops[i]), hexRgb(stops[i + 1]), x - i);
}

/** Rows of [char, rgb] cells. `cols` sets the resolution. */
export function field(p: Pose, style: MascotStyle, cols: number, withText: boolean): Cell[][] {
  const rows = withText ? Math.round(cols * 0.6) : cols;
  const M = METALS[style.metal].stops;
  const eye = hexRgb(eyeHex(p.state, style));
  const t = p.animate ? p.t : 0;
  const open = Math.max(0.03, p.open);
  const ex = 0.5 + p.look.x * 0.11;
  const ey = 0.555 + p.look.y * 0.045;
  const Ri = 0.135;
  const ap = p.hover && p.state === 'idle' ? 0.5 : APERTURE[p.state];
  const out: Cell[][] = [];
  for (let r = 0; r < rows; r++) {
    const row: Cell[] = [];
    const v = (r + 0.5) / rows;
    for (let c = 0; c < cols; c++) {
      const u = (c + 0.5) / cols;
      let lum = 0;
      let col: RGB = [0, 0, 0];
      let ch: string | null = null;
      const top = inEl(u, v, 0.5, 0.55, 0.46, 0.3);
      const side = inEl(u, v, 0.5, 0.6, 0.46, 0.3);
      const back = inEl(u, v, 0.5, 0.5, 0.355, 0.19);
      const hole = inEl(u, v, 0.5, 0.555, 0.34, 0.165);
      if (hole < 1) {
        const x = (u - 0.5) / 0.3;
        const hh = 0.15 * open;
        let topY = 0.555 - hh * (1 - x * x) * (p.state === 'quota' ? 0.6 : 1);
        let botY = 0.555 + hh * (1 - x * x);
        if (p.state === 'done') botY = 0.555 - hh * 0.35 * (1 - x * x);
        if (p.state === 'error') topY += 0.02 * (1 - x);
        if (Math.abs(x) < 1 && v > topY && v < botY) {
          const d = Math.hypot(u - ex, (v - ey) / 0.6) / Ri;
          if (d < 1) {
            const a = Math.atan2(v - ey, u - ex);
            const blades = Math.cos(3 * (a - (p.state === 'thinking' ? t * 1.5 : 0.3)));
            if (d < ap * (0.92 + 0.08 * blades)) {
              col = [8, 6, 5];
              ch = ' ';
            } else {
              let ring = d > 0.8 ? 0.55 : 1 - d * 0.6;
              if (p.state === 'quota' && d > 0.8) ring = ((a / Math.PI + 1) / 2 + 0.25) % 1 < p.quota ? 1 : 0.15;
              if (p.state === 'thinking' && d > 0.8) ring = 0.2 + 0.8 * Math.max(0, Math.cos(a - t * 3)) ** 6;
              lum = 0.5 + 0.5 * ring;
              col = lerp(eye, [255, 248, 230], Math.max(0, 0.5 - d) * 0.8);
            }
            if (Math.hypot(u - (ex - Ri * 0.4), v - (ey - Ri * 0.25)) < Ri * 0.14) {
              lum = 1;
              col = [255, 255, 255];
              ch = null;
            }
          } else {
            lum = 0.1 * (1 - Math.abs(x));
            col = lerp([0, 0, 0], eye, 0.6);
          }
        } else {
          lum = 0.07;
          col = metalAt(M, 0.3);
        }
      } else if (back < 1 && v < 0.555) {
        lum = 0.2 + 0.7 * ((v - 0.31) / 0.2);
        col = metalAt(M, lum);
      } else if (top < 1) {
        const a = Math.atan2((v - 0.55) / 0.3, (u - 0.5) / 0.46);
        lum = 0.55 + 0.35 * Math.cos(a + 2.4) + (Math.abs(a - 2.25) < 0.18 ? 0.35 : 0);
        col = metalAt(M, lum);
      } else if (side < 1) {
        lum = 0.08 + 0.18 * (1 - Math.abs(u - 0.45) / 0.46);
        col = metalAt(M, 0.1);
      }
      if (ch === null) ch = RAMP[Math.max(0, Math.min(RAMP.length - 1, Math.round(lum * (RAMP.length - 1))))];
      row.push([ch, col]);
    }
    out.push(row);
  }
  if (withText) {
    // Inscription: real letters, one per slot along the front of the band.
    const text = inscriptionText(p).toUpperCase() + '  ';
    const spin = (SPIN[p.state] ?? 0) * t;
    const a = 0.405 * cols;
    const b = 0.245 * rows;
    const slots = Math.floor(Math.PI * (3 * (a + b) - Math.sqrt((3 * a + b) * (a + 3 * b))) * 0.62);
    const g = style.glow * (INSCRIPTION_GLOW[p.state] ?? 0.35);
    const color = lerp(metalAt(M, 0.15), [255, 236, 180], 0.4 + 0.6 * g);
    const reveal = p.state === 'writing' && p.animate ? Math.floor(p.since * 9) % (text.length + 6) : Infinity;
    const used = new Set<number>();
    for (let k = 0; k < slots; k++) {
      const th = (1 - k / slots) * Math.PI * 2 + spin;
      if (Math.sin(th) < 0.12 || k % text.length >= reveal) continue;
      const c = Math.round(0.5 * cols + a * Math.cos(th) - 0.5);
      const r = Math.round(0.565 * rows + b * Math.sin(th) - 0.5);
      const key = r * 1000 + c;
      if (used.has(key) || !out[r]?.[c]) continue;
      used.add(key);
      out[r][c] = [text[k % text.length], color];
    }
  }
  return out;
}

let scratch: HTMLCanvasElement | null = null;

/** Draws the terminal mascot into a square of side S (CSS px times DPR). */
export function drawTerminal(ctx: CanvasRenderingContext2D, S: number, p: Pose, style: MascotStyle, dpr = 1) {
  const css = S / dpr;
  const withText = css >= 120;
  // Fewer, larger characters on mid sizes, so the letters stay readable.
  const cols = withText ? Math.round(Math.min(66, Math.max(36, css / 4.5))) : Math.max(10, Math.round(css / 3));
  const F = field(p, style, cols, withText);
  const rows = F.length;
  scratch ??= document.createElement('canvas');
  scratch.width = scratch.height = Math.ceil(S);
  const o = scratch.getContext('2d');
  if (!o) return;
  o.clearRect(0, 0, S, S);
  const cw = S / cols;
  const chh = S / rows;
  const t = p.animate ? p.t : 0;
  const shake = p.animate && p.state === 'error' && p.since < 0.4 ? Math.round(Math.sin(t * 80)) * cw : 0;
  const jump = Math.round(Math.sin(p.bounce * Math.PI) * 1.5) * chh;
  o.font = `${Math.floor(chh * 0.95)}px ui-monospace, "SF Mono", Menlo, monospace`;
  o.textAlign = 'center';
  o.textBaseline = 'middle';
  for (let r = 0; r < rows; r++) {
    for (let c = 0; c < cols; c++) {
      const [glyph, [R, G, B]] = F[r][c];
      if (glyph === ' ') continue;
      o.fillStyle = `rgb(${R},${G},${B})`;
      if (withText) o.fillText(glyph, (c + 0.5) * cw + shake, (r + 0.5) * chh - jump);
      else o.fillRect(c * cw + shake, r * chh - jump, Math.ceil(cw), Math.ceil(chh));
    }
  }
  if (withText) {
    // Phosphor bloom (a blurred copy under the sharp one).
    ctx.save();
    ctx.filter = `blur(${Math.max(1, S / 90)}px)`; // a no-op where ctx.filter is unsupported
    ctx.globalAlpha = 0.7;
    ctx.drawImage(scratch, 0, 0);
    ctx.restore();
  }
  ctx.drawImage(scratch, 0, 0);
}

/** ANSI 24-bit colour art of a pose, for `cat` in a terminal. */
export function toAnsi(p: Pose, style: MascotStyle, cols = 66): string {
  return (
    field(p, style, cols, true)
      .map((row) => row.map(([c, [r, g, b]]) => (c === ' ' ? ' ' : `\x1b[38;2;${r};${g};${b}m${c}`)).join('') + '\x1b[0m')
      .join('\n') + '\n'
  );
}

/** Plain-text art of a pose (no colour), for pasting anywhere. */
export function toText(p: Pose, style: MascotStyle, cols = 66): string {
  return field(p, style, cols, true)
    .map((row) => row.map((c) => c[0]).join('').trimEnd())
    .join('\n');
}

/**
 * The crew's pictures, inked in Blender (apps/desktop/icons/source/crew.py) and packed by
 * build.py: one sheet per character, a mood per column, the figure on top and its cloth
 * below. The cloth is grey, so it is dyed here with the bot's hue, once per hue and mood.
 */
import type { Archetype, Mood } from '../crew';

export type FellowFrame = Mood | 'blink';

const CELL = 256;
const FRAMES: FellowFrame[] = ['idle', 'blink', 'thinking', 'working', 'waiting', 'done', 'tired', 'error', 'asleep'];

const url: Record<Archetype, string> = {
  sage: new URL('./sage.webp', import.meta.url).href,
  wren: new URL('./wren.webp', import.meta.url).href,
  rook: new URL('./rook.webp', import.meta.url).href,
  grak: new URL('./grak.webp', import.meta.url).href,
  pip: new URL('./pip.webp', import.meta.url).href,
  nib: new URL('./nib.webp', import.meta.url).href,
};

/** The head, for small sizes: middle and side of a square, in parts of the cell. */
const PORTRAIT: Record<Archetype, [x: number, y: number, side: number]> = {
  sage: [0.47, 0.46, 0.46],
  wren: [0.5, 0.44, 0.42],
  rook: [0.49, 0.4, 0.42],
  grak: [0.5, 0.4, 0.44],
  pip: [0.5, 0.36, 0.4],
  nib: [0.5, 0.4, 0.46],
};

const ready = new Map<Archetype, HTMLImageElement>();
const loading = new Map<Archetype, Promise<boolean>>();

export function loadFellow(who: Archetype): Promise<boolean> {
  let p = loading.get(who);
  if (!p) {
    const img = new Image();
    img.src = url[who];
    p = img.decode().then(
      () => {
        ready.set(who, img);
        return true;
      },
      () => {
        loading.delete(who); // offline or evicted: the next draw asks again
        return false;
      },
    );
    loading.set(who, p);
  }
  return p;
}

type RGB = [number, number, number];

const toLinear = (v: number) => (v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4);
const toSrgb = (v: number) => (v <= 0.0031308 ? v * 12.92 : 1.055 * v ** (1 / 2.4) - 0.055);

/** Lightness, chroma and angle (OKLCH) of a vivid colour of this hue. */
function vivid(hue: number): RGB {
  const f = (n: number) => {
    const k = (n + hue / 30) % 12;
    return toLinear(0.5 - 0.38 * Math.max(-1, Math.min(k - 3, 9 - k, 1)));
  };
  const [r, g, b] = [f(0), f(8), f(4)];
  const l = Math.cbrt(0.4122 * r + 0.5363 * g + 0.0515 * b);
  const m = Math.cbrt(0.2119 * r + 0.6807 * g + 0.1074 * b);
  const s = Math.cbrt(0.0883 * r + 0.2817 * g + 0.63 * b);
  const A = 1.978 * l - 2.4286 * m + 0.4506 * s;
  const B = 0.0259 * l + 0.7828 * m - 0.8087 * s;
  return [0.2105 * l + 0.7936 * m - 0.0041 * s, Math.hypot(A, B), Math.atan2(B, A)];
}

function fromOklch(L: number, C: number, h: number): RGB {
  const [A, B] = [C * Math.cos(h), C * Math.sin(h)];
  const l = (L + 0.3963 * A + 0.2158 * B) ** 3;
  const m = (L - 0.1056 * A - 0.0639 * B) ** 3;
  const s = (L - 0.0895 * A - 1.2915 * B) ** 3;
  const out = (v: number) => 255 * toSrgb(Math.max(0, Math.min(1, v)));
  return [
    out(4.0767 * l - 3.3077 * m + 0.231 * s),
    out(-1.2685 * l + 2.6098 * m - 0.3413 * s),
    out(-0.0042 * l - 0.7034 * m + 1.7076 * s),
  ];
}

/** Cloth from shadow to shine. Every hue gets the same weight, and shadows lean to violet. */
function dye(hue: number): Float32Array {
  const [L, C, h] = vivid(hue);
  const mid = Math.max(0.5, Math.min(0.72, 0.6 + (L - 0.62) * 0.5));
  const c = Math.min(C, 0.17);
  const lean = Math.atan2(Math.sin(4.9 - h), Math.cos(4.9 - h));
  const stops = [
    fromOklch(mid - 0.3, c * 0.62, h + lean * 0.22),
    fromOklch(mid - 0.13, c * 0.92, h + lean * 0.09),
    fromOklch(mid, c, h),
    fromOklch(mid + 0.2, c * 0.62, h),
  ];
  const ramp = new Float32Array(256 * 3);
  for (let i = 0; i < 256; i++) {
    // The four tones sit at 0.1, 0.4, 0.7 and 1 of the grey (crew.py, `shoot`).
    const at = Math.max(0, Math.min(2.999, ((i / 255 - 0.1) / 0.9) * 3));
    const k = Math.floor(at);
    for (let j = 0; j < 3; j++) ramp[i * 3 + j] = stops[k][j] + (stops[k + 1][j] - stops[k][j]) * (at - k);
  }
  return ramp;
}

/** Newest last. Bounded: dragging the hue slider asks for hundreds of colours. */
const dyed = new Map<string, HTMLCanvasElement>();
const MAX_DYED = 72;

function dyedCell(img: HTMLImageElement, who: Archetype, hue: number, frame: FellowFrame): HTMLCanvasElement | null {
  const key = `${who}/${hue}/${frame}`;
  const hit = dyed.get(key);
  if (hit) {
    dyed.delete(key);
    dyed.set(key, hit);
    return hit;
  }
  const cell = document.createElement('canvas');
  cell.width = cell.height = CELL;
  const ctx = cell.getContext('2d', { willReadFrequently: true });
  if (!ctx) return null;
  const read = (row: number) => {
    ctx.clearRect(0, 0, CELL, CELL);
    ctx.drawImage(img, FRAMES.indexOf(frame) * CELL, row * CELL, CELL, CELL, 0, 0, CELL, CELL);
    return ctx.getImageData(0, 0, CELL, CELL);
  };
  const cloth = read(1).data;
  const out = read(0);
  const px = out.data;
  const ramp = dye(hue);
  for (let i = 0; i < px.length; i += 4) {
    const much = cloth[i + 3] / 255;
    if (much === 0) continue;
    const tone = cloth[i] * 3;
    for (let j = 0; j < 3; j++) px[i + j] += ramp[tone + j] * much;
  }
  ctx.putImageData(out, 0, 0);
  dyed.set(key, cell);
  if (dyed.size > MAX_DYED) dyed.delete(dyed.keys().next().value as string);
  return cell;
}

/** Draws a character over the whole canvas, `S` device px wide. False until its sheet loads. */
export function drawFellow(
  ctx: CanvasRenderingContext2D,
  S: number,
  who: Archetype,
  hue: number,
  frame: FellowFrame,
  portrait: boolean,
): boolean {
  const img = ready.get(who);
  const cell = img && dyedCell(img, who, hue, frame);
  if (!cell) return false;
  const [x, y, side] = portrait ? PORTRAIT[who] : [0.5, 0.5, 1];
  ctx.clearRect(0, 0, S, S);
  ctx.imageSmoothingQuality = 'high';
  ctx.drawImage(cell, (x - side / 2) * CELL, (y - side / 2) * CELL, side * CELL, side * CELL, 0, 0, S, S);
  return true;
}

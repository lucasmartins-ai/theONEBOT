/**
 * ring cipher: an original script for the ring inscription.
 *
 * Every character maps to 3-4 strokes on a 2x3 node grid, seeded by its char code, so
 * the same letter always draws the same glyph. Strokes use a broad nib held at a fixed
 * angle, which gives a calligraphic thick/thin without borrowing any existing alphabet.
 * The inscription spells real text (the live task).
 */

type Node = readonly [number, number];

const NODES: readonly Node[] = [
  [0, 0],
  [1, 0],
  [0, 1],
  [1, 1],
  [0, 2],
  [1, 2],
];
const EDGES: readonly (readonly [number, number])[] = [
  [0, 2], [2, 4], [1, 3], [3, 5], // verticals
  [0, 1], [2, 3], [4, 5], // horizontals
  [0, 3], [1, 2], [2, 5], [3, 4], // diagonals
];

export interface Glyph {
  edges: (readonly [number, number])[];
  /** Node index of an accent dot, or -1. */
  dot: number;
}

function rng(seed: number): () => number {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

const cache = new Map<string, Glyph | null>();

export function glyph(ch: string): Glyph | null {
  const c = ch.toLowerCase();
  const hit = cache.get(c);
  if (hit !== undefined) return hit;
  if (c === ' ') {
    cache.set(c, null);
    return null;
  }
  const r = rng(c.charCodeAt(0) * 2654435761);
  const n = 3 + (r() < 0.45 ? 1 : 0);
  const pool = EDGES.map((_, i) => i);
  // One vertical stroke anchors every glyph, so a line of them reads as a script.
  const picked = [pool.splice(Math.floor(r() * 4), 1)[0]];
  while (picked.length < n) picked.push(pool.splice(Math.floor(r() * pool.length), 1)[0]);
  const g: Glyph = { edges: picked.map((i) => EDGES[i]), dot: r() < 0.3 ? Math.floor(r() * 6) : -1 };
  cache.set(c, g);
  return g;
}

/**
 * Draws one glyph with its baseline-left corner at the origin of the current transform.
 * `h` is the glyph height in px. Returns the advance width.
 */
export function drawGlyph(ctx: CanvasRenderingContext2D, ch: string, h: number, nibAngle = -0.6): number {
  const g = glyph(ch);
  if (!g) return h * 0.35;
  const w = h * 0.5;
  const skew = 0.28;
  const P = ([x, y]: Node): [number, number] => [x * w + (2 - y) * h * 0.5 * skew * 0.5, -h + y * h * 0.5];
  const base = Math.max(1, h * 0.14);
  ctx.lineCap = 'round';
  for (const [a, b] of g.edges) {
    const [x1, y1] = P(NODES[a]);
    const [x2, y2] = P(NODES[b]);
    const ang = Math.atan2(y2 - y1, x2 - x1);
    ctx.lineWidth = base * (0.3 + 0.7 * Math.abs(Math.sin(ang - nibAngle)));
    ctx.beginPath();
    ctx.moveTo(x1, y1);
    // A slight curve so it reads as handwriting, not a wireframe.
    const mx = (x1 + x2) / 2 + (y2 - y1) * 0.12;
    const my = (y1 + y2) / 2 - (x2 - x1) * 0.12;
    ctx.quadraticCurveTo(mx, my, x2, y2);
    ctx.stroke();
  }
  if (g.dot >= 0) {
    const [dx, dy] = P(NODES[g.dot]);
    ctx.beginPath();
    ctx.arc(dx + w * 0.25, dy - h * 0.18, base * 0.6, 0, Math.PI * 2);
    ctx.fill();
  }
  return w + h * 0.22;
}

/** Width of a line of text at height h. */
export function measure(text: string, h: number): number {
  let w = 0;
  for (const ch of text) w += glyph(ch) ? h * 0.72 : h * 0.35;
  return w;
}

/**
 * The ink mascot: a hand-inked gold ring with one living eye and a stone that takes the
 * colour of the state. Frames are drawn in Blender (apps/desktop/icons/source/mascot.py)
 * and packed by build.py; this file only picks which one to show. Twelve drawings a
 * second, like hand animation. Sheets load the first time a state shows.
 */
import type { ForgeState, Pose } from '../forge/model';

const CELL = 240;
const FPS = 12;
const LOOK_COLS = 7;
const LOOK_ROWS = 5;

const url = {
  idle: new URL('./idle.webp', import.meta.url).href,
  thinking: new URL('./thinking.webp', import.meta.url).href,
  writing: new URL('./writing.webp', import.meta.url).href,
  working: new URL('./working.webp', import.meta.url).href,
  waiting: new URL('./waiting.webp', import.meta.url).href,
  done: new URL('./done.webp', import.meta.url).href,
  error: new URL('./error.webp', import.meta.url).href,
  quota: new URL('./quota.webp', import.meta.url).href,
  offline: new URL('./offline.webp', import.meta.url).href,
  look: new URL('./look.webp', import.meta.url).href,
  stills: new URL('./stills.webp', import.meta.url).href,
  poster: new URL('./poster.webp', import.meta.url).href,
};
type SheetName = keyof typeof url;

const LOOP: Record<ForgeState, { sheet: SheetName; frames: number }> = {
  idle: { sheet: 'idle', frames: 48 },
  thinking: { sheet: 'thinking', frames: 36 },
  writing: { sheet: 'writing', frames: 24 },
  acting: { sheet: 'working', frames: 24 },
  approval: { sheet: 'waiting', frames: 36 },
  done: { sheet: 'done', frames: 30 },
  error: { sheet: 'error', frames: 36 },
  quota: { sheet: 'quota', frames: 48 },
  offline: { sheet: 'offline', frames: 36 },
};
/** Order of the pictures in stills.webp (one row) and poster.webp (three by three). */
const STILL_ORDER: ForgeState[] = ['idle', 'thinking', 'writing', 'acting', 'approval', 'done', 'error', 'quota', 'offline'];

const ready = new Map<SheetName, HTMLImageElement>();
const loading = new Map<SheetName, Promise<HTMLImageElement | null>>();

export function loadInk(name: SheetName): Promise<HTMLImageElement | null> {
  let p = loading.get(name);
  if (!p) {
    const img = new Image();
    img.src = url[name];
    p = img.decode().then(
      () => {
        ready.set(name, img);
        return img;
      },
      () => {
        loading.delete(name); // offline or evicted: the next draw asks again
        return null;
      },
    );
    loading.set(name, p);
  }
  return p;
}

function sheet(name: SheetName): HTMLImageElement | null {
  const img = ready.get(name);
  if (!img) void loadInk(name);
  return img ?? null;
}

/** The job is done once: jump the first time round, then keep smiling. */
function doneFrame(n: number, frames: number): number {
  if (n < frames - 4) return n;
  const k = (n - (frames - 4)) % 12;
  return 20 + (k < 6 ? k : 12 - k);
}

/** One close-cut picture of a state, for rows, headers and reduced motion. False until loaded. */
export function drawInkStill(ctx: CanvasRenderingContext2D, S: number, state: ForgeState): boolean {
  const img = sheet('stills');
  if (!img) return false;
  const side = img.naturalHeight;
  ctx.imageSmoothingQuality = 'high';
  ctx.drawImage(img, STILL_ORDER.indexOf(state) * side, 0, side, side, 0, 0, S, S);
  return true;
}

/** One large picture of a state, for the PNG exports. */
export async function drawInkPoster(ctx: CanvasRenderingContext2D, S: number, state: ForgeState): Promise<void> {
  const img = await loadInk('poster');
  if (!img) return;
  const side = img.naturalWidth / 3;
  const i = STILL_ORDER.indexOf(state);
  ctx.imageSmoothingQuality = 'high';
  ctx.drawImage(img, (i % 3) * side, Math.floor(i / 3) * side, side, side, 0, 0, S, S);
}

export function drawInk(ctx: CanvasRenderingContext2D, S: number, pose: Pose): void {
  const loop = LOOP[pose.state];
  const following = pose.state === 'idle' && pose.following;
  const img = pose.animate ? sheet(following ? 'look' : loop.sheet) : null;
  if (!img) {
    // Stills are cut close: inset one that stands in for a loading loop, or it pops in size.
    const k = pose.animate ? 0.83 : 1;
    ctx.save();
    ctx.translate((S * (1 - k)) / 2, S * (1 - k) * 0.35);
    drawInkStill(ctx, S * k, pose.state);
    ctx.restore();
    return;
  }
  let frame: number;
  let cols = 8;
  if (following) {
    cols = LOOK_COLS;
    const at = (v: number, n: number) => Math.round(((Math.max(-1, Math.min(1, v)) + 1) / 2) * (n - 1));
    frame = at(pose.look.y, LOOK_ROWS) * LOOK_COLS + at(pose.look.x, LOOK_COLS);
  } else {
    const n = Math.floor(pose.loop * FPS);
    frame = pose.state === 'done' ? doneFrame(n, loop.frames) : n % loop.frames;
  }
  // Squash hides the cut between two loops; a poke makes it wobble.
  const cut = pose.since < 0.24 ? Math.sin((Math.PI * pose.since) / 0.24) * 0.12 : 0;
  const poke = Math.sin(pose.bounce * Math.PI * 3) * pose.bounce * 0.12;
  const q = 1 - cut - poke;
  ctx.save();
  ctx.imageSmoothingQuality = 'high';
  ctx.translate(S / 2, S * 0.88);
  ctx.scale(1 + (1 - q) * 0.7, q);
  ctx.drawImage(img, (frame % cols) * CELL, Math.floor(frame / cols) * CELL, CELL, CELL, -S / 2, -S * 0.88, S, S);
  ctx.restore();
}

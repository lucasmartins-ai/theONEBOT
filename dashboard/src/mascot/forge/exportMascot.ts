import { drawForge } from './forge';
import { FORGE_STATES, stateLabel, stillPose, type ForgeState, type MascotStyle } from './model';
import { drawPixelEye } from './pixeleye';
import { drawTerminal, toAnsi, toText } from './terminal';
import { drawInkPoster } from '../ink/ink';

/** Exports of the mascot: PNG, a sheet of every state, ANSI art and plain text. */

async function draw(ctx: CanvasRenderingContext2D, S: number, state: ForgeState, style: MascotStyle) {
  if (style.mode === 'ink') return drawInkPoster(ctx, S, state);
  const pose = stillPose(state);
  if (style.mode === 'terminal') drawTerminal(ctx, S, pose, style);
  else if (style.mode === 'eye') drawPixelEye(ctx, S, pose, style);
  else drawForge(ctx, S, pose, style);
}

function save(blob: Blob, name: string) {
  const url = URL.createObjectURL(blob);
  const a = document.createElement('a');
  a.href = url;
  a.download = name;
  document.body.appendChild(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}

function savePng(canvas: HTMLCanvasElement, name: string) {
  canvas.toBlob((b) => b && save(b, name), 'image/png');
}

export async function exportPng(state: ForgeState, style: MascotStyle, size = 512) {
  const c = document.createElement('canvas');
  c.width = c.height = size;
  const ctx = c.getContext('2d');
  if (!ctx) return;
  await draw(ctx, size, state, style);
  savePng(c, `theonebot-${state}.png`);
}

/** Every state in a grid, each labelled, on a dark plate. */
export async function exportSheet(style: MascotStyle, tile = 256) {
  const cols = 3;
  const rows = Math.ceil(FORGE_STATES.length / cols);
  const label = Math.round(tile * 0.12);
  const c = document.createElement('canvas');
  c.width = cols * tile;
  c.height = rows * (tile + label);
  const ctx = c.getContext('2d');
  if (!ctx) return;
  ctx.fillStyle = '#0d0b09';
  ctx.fillRect(0, 0, c.width, c.height);
  for (const [i, s] of FORGE_STATES.entries()) {
    const x = (i % cols) * tile;
    const y = Math.floor(i / cols) * (tile + label);
    ctx.save();
    ctx.translate(x, y);
    await draw(ctx, tile, s, style);
    ctx.restore();
    ctx.fillStyle = '#b9ad9b';
    ctx.font = `${Math.round(label * 0.5)}px ui-sans-serif, system-ui, sans-serif`;
    ctx.textAlign = 'center';
    ctx.fillText(stateLabel(s), x + tile / 2, y + tile + label * 0.55);
  }
  savePng(c, `theonebot-estados-${style.mode}.png`);
}

export function exportAnsi(state: ForgeState, style: MascotStyle) {
  save(new Blob([toAnsi(stillPose(state), style)], { type: 'text/plain' }), `theonebot-${state}.ans`);
}

export function asciiText(state: ForgeState, style: MascotStyle): string {
  return toText(stillPose(state), style);
}

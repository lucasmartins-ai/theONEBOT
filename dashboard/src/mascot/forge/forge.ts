import { drawGlyph, measure } from './cipher';
import {
  METALS,
  STATE_TEXT,
  eyeHex,
  mix,
  rgba,
  type ForgeState,
  type MascotStyle,
  type Pose,
} from './model';

/**
 * Concept A, "Forja": a forged ring with a lens-like eye. The pupil is a camera aperture,
 * the iris carries a dial of ticks that doubles as a gauge (quota left, thinking sweep),
 * and the inscription is the ring cipher spelling what the agent is doing.
 * Draws into a square of side S at the context's current origin.
 */

const SPIN: Partial<Record<ForgeState, number>> = { idle: 0.03, thinking: 0.12, acting: 0.25, writing: 0.04 };
const GLOW: Record<ForgeState, number> = {
  idle: 0.25,
  thinking: 0.9,
  writing: 0.85,
  acting: 0.7,
  approval: 0.8,
  done: 1,
  error: 0.15,
  quota: 0.3,
  offline: 0,
};
const APERTURE: Record<ForgeState, number> = {
  idle: 0.38,
  thinking: 0.16,
  writing: 0.22,
  acting: 0.26,
  approval: 0.55,
  done: 0.3,
  error: 0.22,
  quota: 0.3,
  offline: 0.3,
};

function ellipse(ctx: CanvasRenderingContext2D, x: number, y: number, rx: number, ry: number) {
  ctx.beginPath();
  ctx.ellipse(x, y, rx, ry, 0, 0, Math.PI * 2);
}

export function inscriptionText(p: Pose): string {
  return (p.text ?? STATE_TEXT[p.state]).toLowerCase().replace(/[^a-z0-9 ]+/g, ' ').trim() || STATE_TEXT[p.state];
}

interface Band {
  c: [number, number];
  rx: number;
  ry: number;
  from: number;
  to: number;
  h: number;
  alpha: number;
  glow: number;
  col: string;
}

function inscription(ctx: CanvasRenderingContext2D, S: number, p: Pose, text: string, b: Band) {
  const unit = text + '   ';
  const unitW = measure(unit, b.h);
  const circ = Math.PI * (b.rx + b.ry) * S;
  const reps = Math.max(1, Math.round(circ / unitW));
  const line = unit.repeat(reps);
  const step = (Math.PI * 2) / line.length;
  const spin = (SPIN[p.state] ?? 0) * (p.animate ? p.t : 0);
  // writing: each repetition is inscribed glyph by glyph, then starts over.
  const reveal = p.state === 'writing' && p.animate ? Math.floor(p.since * 9) % (unit.length + 6) : Infinity;
  let i = 0;
  for (const ch of line) {
    const k = i % unit.length;
    const th = (i++ * step + spin) % (Math.PI * 2);
    if (th < b.from || th > b.to || k >= reveal) continue;
    const x = (b.c[0] + b.rx * Math.cos(th)) * S;
    const y = (b.c[1] + b.ry * Math.sin(th)) * S;
    const fore = Math.abs(Math.sin(th)) ** 0.6;
    ctx.save();
    ctx.translate(x, y);
    ctx.rotate(Math.atan2(b.ry * Math.cos(th), -b.rx * Math.sin(th)) + (b.from > Math.PI ? Math.PI : 0) + Math.PI);
    ctx.scale(fore, 1);
    ctx.globalAlpha = b.alpha * (k === reveal - 1 ? 0.5 + 0.5 * Math.sin(p.t * 20) : 1);
    ctx.strokeStyle = b.col;
    ctx.fillStyle = b.col;
    if (b.glow > 0.02) {
      ctx.shadowColor = rgba('#ffd27a', Math.min(1, b.glow));
      ctx.shadowBlur = b.h * 0.6;
    }
    drawGlyph(ctx, ch, b.h);
    ctx.restore();
  }
}

/** `dpr` is device pixels per CSS pixel: detail (inscription, dial) follows the CSS size. */
export function drawForge(ctx: CanvasRenderingContext2D, S: number, p: Pose, style: MascotStyle, dpr = 1) {
  const M = METALS[style.metal].stops;
  const eye = eyeHex(p.state, style);
  const text = inscriptionText(p);
  const css = S / dpr;
  const detailed = css >= 120;
  ctx.save();
  const shake = p.animate && p.state === 'error' && p.since < 0.4 ? Math.sin(p.t * 80) * S * 0.006 : 0;
  const bounce = 1 + 0.035 * Math.sin(p.bounce * Math.PI);
  ctx.translate(S / 2 + shake, S / 2);
  ctx.scale(bounce, bounce);
  ctx.translate(-S / 2, -S / 2);

  // Contact shadow.
  const sh = ctx.createRadialGradient(S * 0.5, S * 0.9, 0, S * 0.5, S * 0.9, S * 0.45);
  sh.addColorStop(0, 'rgba(0,0,0,0.55)');
  sh.addColorStop(1, 'rgba(0,0,0,0)');
  ctx.fillStyle = sh;
  ellipse(ctx, S * 0.5, S * 0.9, S * 0.45, S * 0.06);
  ctx.fill();

  // Side wall: gives the band its height.
  const sw = ctx.createLinearGradient(S * 0.04, 0, S * 0.96, 0);
  sw.addColorStop(0, M[0]);
  sw.addColorStop(0.3, M[1]);
  sw.addColorStop(0.55, M[2]);
  sw.addColorStop(1, M[0]);
  ctx.fillStyle = sw;
  ellipse(ctx, S * 0.5, S * 0.6, S * 0.46, S * 0.3);
  ctx.fill();

  // Outer band.
  const g = ctx.createLinearGradient(S * 0.08, S * 0.25, S * 0.92, S * 0.85);
  g.addColorStop(0, M[2]);
  g.addColorStop(0.22, M[3]);
  g.addColorStop(0.5, M[1]);
  g.addColorStop(0.78, M[2]);
  g.addColorStop(1, M[0]);
  ctx.fillStyle = g;
  ellipse(ctx, S * 0.5, S * 0.55, S * 0.46, S * 0.3);
  ctx.fill();

  // Inner back wall (the crescent seen through the hole).
  const w = ctx.createLinearGradient(0, S * 0.31, 0, S * 0.45);
  w.addColorStop(0, M[0]);
  w.addColorStop(0.7, M[2]);
  w.addColorStop(1, M[3]);
  ctx.fillStyle = w;
  ellipse(ctx, S * 0.5, S * 0.5, S * 0.355, S * 0.19);
  ctx.fill();

  if (detailed) {
    inscription(ctx, S, p, text, {
      c: [0.5, 0.525],
      rx: 0.35,
      ry: 0.175,
      from: Math.PI * 1.12,
      to: Math.PI * 1.88,
      h: S * 0.032,
      alpha: 0.55,
      glow: GLOW[p.state] * style.glow * 0.6,
      col: M[0],
    });
  }

  // The opening: lids are metal shutters, the eye sits in an almond between them.
  ctx.save();
  ellipse(ctx, S * 0.5, S * 0.555, S * 0.34, S * 0.165);
  ctx.clip();
  const lid = ctx.createLinearGradient(0, S * 0.39, 0, S * 0.72);
  lid.addColorStop(0, M[1]);
  lid.addColorStop(0.5, M[0]);
  lid.addColorStop(1, M[1]);
  ctx.fillStyle = lid;
  ctx.fillRect(0, 0, S, S);

  const cy = S * 0.555;
  const hw = S * 0.3;
  const hh = S * 0.15 * Math.max(0.02, p.open);
  let topY = cy - 2 * hh;
  let botY = cy + 2 * hh;
  let lEnd = cy;
  const rEnd = cy;
  if (p.state === 'done') botY = cy - hh * 0.6; // the lower lid rises: a smiling eye
  if (p.state === 'error') {
    lEnd = cy + S * 0.02; // worried tilt
    topY = cy - 1.4 * hh;
  }
  if (p.state === 'quota') topY = cy - 1.2 * hh; // heavy lid, tired
  const almond = () => {
    ctx.beginPath();
    ctx.moveTo(S * 0.5 - hw, lEnd);
    ctx.quadraticCurveTo(S * 0.5, topY, S * 0.5 + hw, rEnd);
    ctx.quadraticCurveTo(S * 0.5, botY, S * 0.5 - hw, lEnd);
    ctx.closePath();
  };
  almond();
  ctx.save();
  ctx.clip();
  const scl = ctx.createRadialGradient(S * 0.5, cy, 0, S * 0.5, cy, hw);
  scl.addColorStop(0, mix(eye, '#000000', 0.7));
  scl.addColorStop(1, mix(eye, '#000000', 0.93));
  ctx.fillStyle = scl;
  ctx.fillRect(0, 0, S, S);

  const ex = S * 0.5 + p.look.x * S * 0.11;
  const ey = cy + p.look.y * S * 0.045;
  const Ri = S * 0.105;
  const ir = ctx.createRadialGradient(ex, ey, Ri * 0.2, ex, ey, Ri);
  ir.addColorStop(0, mix(eye, '#ffffff', 0.35));
  ir.addColorStop(0.55, eye);
  ir.addColorStop(1, mix(eye, '#000000', 0.6));
  ctx.fillStyle = ir;
  ellipse(ctx, ex, ey, Ri, Ri);
  ctx.fill();

  // Dial ticks: a gauge for quota, a sweep while thinking.
  if (css >= 40) {
    const N = detailed ? 48 : 16;
    const t = p.animate ? p.t : 0;
    ctx.lineWidth = Math.max(1, S * 0.004);
    for (let i = 0; i < N; i++) {
      const a = (i / N) * Math.PI * 2 - Math.PI / 2;
      let lit = 0.35;
      if (p.state === 'quota') lit = i / N < p.quota ? 1 : 0.12;
      if (p.state === 'thinking') lit = 0.2 + 0.8 * Math.max(0, Math.cos(a - t * 3)) ** 6;
      if (p.state === 'writing') lit = (i + Math.floor(t * 12)) % 4 === 0 ? 0.9 : 0.25;
      if (p.state === 'approval') lit = 0.5 + 0.5 * Math.sin(t * 5);
      ctx.strokeStyle = rgba('#fff3d6', lit * 0.8);
      ctx.beginPath();
      ctx.moveTo(ex + Math.cos(a) * Ri * 0.8, ey + Math.sin(a) * Ri * 0.8);
      ctx.lineTo(ex + Math.cos(a) * Ri * 0.94, ey + Math.sin(a) * Ri * 0.94);
      ctx.stroke();
    }
  }

  // Aperture pupil.
  const ap = p.hover && p.state === 'idle' ? 0.5 : APERTURE[p.state];
  const Rp = Ri * ap;
  const rot = p.state === 'thinking' && p.animate ? p.t * 1.5 : 0.3;
  ctx.fillStyle = '#050304';
  ctx.beginPath();
  for (let i = 0; i < 6; i++) {
    const a = rot + (i / 6) * Math.PI * 2;
    if (i) ctx.lineTo(ex + Math.cos(a) * Rp, ey + Math.sin(a) * Rp);
    else ctx.moveTo(ex + Math.cos(a) * Rp, ey + Math.sin(a) * Rp);
  }
  ctx.closePath();
  ctx.fill();
  if (css >= 40) {
    ctx.strokeStyle = 'rgba(0,0,0,0.45)';
    ctx.lineWidth = Math.max(0.6, S * 0.002);
    for (let i = 0; i < 6; i++) {
      const a = rot + (i / 6) * Math.PI * 2;
      ctx.beginPath();
      ctx.moveTo(ex + Math.cos(a) * Rp, ey + Math.sin(a) * Rp);
      ctx.lineTo(ex + Math.cos(a + 1) * Ri * 0.78, ey + Math.sin(a + 1) * Ri * 0.78);
      ctx.stroke();
    }
  }
  ctx.fillStyle = 'rgba(255,255,255,0.75)';
  ellipse(ctx, ex - Ri * 0.38, ey - Ri * 0.42, Ri * 0.12, Ri * 0.08);
  ctx.fill();
  ctx.restore();

  ctx.strokeStyle = rgba(M[3], 0.35);
  ctx.lineWidth = Math.max(1, S * 0.004);
  almond();
  ctx.stroke(); // lid edge
  ctx.restore();

  // Bloom spilling over the metal.
  ctx.globalCompositeOperation = 'lighter';
  const bl = ctx.createRadialGradient(ex, ey, 0, ex, ey, S * 0.28);
  const bright =
    p.state === 'done' ? 1 + Math.max(0, 1 - p.since / 0.6) : p.state === 'offline' ? 0.2 : 1;
  bl.addColorStop(0, rgba(eye, 0.22 * bright));
  bl.addColorStop(1, rgba(eye, 0));
  ctx.fillStyle = bl;
  ctx.fillRect(0, 0, S, S);
  ctx.globalCompositeOperation = 'source-over';

  // Front edge of the opening and a specular on the band.
  ctx.strokeStyle = rgba(M[3], 0.55);
  ctx.lineWidth = Math.max(1, S * 0.005);
  ctx.beginPath();
  ctx.ellipse(S * 0.5, S * 0.555, S * 0.34, S * 0.165, 0, 0.05 * Math.PI, 0.95 * Math.PI);
  ctx.stroke();
  ctx.strokeStyle = 'rgba(255,255,255,0.35)';
  ctx.lineWidth = S * 0.012;
  ctx.lineCap = 'round';
  ctx.beginPath();
  ctx.ellipse(S * 0.5, S * 0.55, S * 0.43, S * 0.275, 0, 0.62 * Math.PI, 0.82 * Math.PI);
  ctx.stroke();

  if (detailed) {
    inscription(ctx, S, p, text, {
      c: [0.5, 0.565],
      rx: 0.405,
      ry: 0.245,
      from: Math.PI * 0.08,
      to: Math.PI * 0.92,
      h: S * 0.05,
      alpha: 0.9,
      glow: GLOW[p.state] * style.glow,
      col: M[0],
    });
  }
  ctx.restore();
}

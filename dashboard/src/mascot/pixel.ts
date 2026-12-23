/**
 * Pixel renderer for the crew. Each mascot is a handful of simple volumes (spheres,
 * cones, a torus) lit by one fixed light from the upper left and rendered straight at
 * sprite resolution, then quantised to short hue-shifted ramps (shadows lean blue-violet,
 * highlights lean warm), outlined with a dark tint of each material and cleaned of stray
 * pixels. Faces are hand-placed pixel stamps. The same model renders at any grid, so the
 * dashboard can always show it at a whole-number scale (see `pixelGrid`).
 *
 * Craft references: Slynyrd's Pixelblog ramps and
 * knight/goblin sheets (light first in bold clusters, hue-shifted ramps, dark tinted outline)
 * and Dead Cells' 3D-to-pixel pipeline (model once, render small).
 *
 * Pure and deterministic: inputs are enums and clamped numbers, output is SVG markup.
 */

export type PxMood = 'idle' | 'thinking' | 'working' | 'waiting' | 'done' | 'tired' | 'error' | 'asleep';
export type PxFigure = 'ring' | 'pip' | 'sage' | 'grak' | 'wren' | 'rook' | 'nib';

// ---------------------------------------------------------------- colour

const clamp = (v: number, a = 0, b = 1) => (v < a ? a : v > b ? b : v);

function hslHex(h: number, s: number, l: number): string {
  h = ((h % 360) + 360) % 360;
  s = clamp(s);
  l = clamp(l);
  const c = (1 - Math.abs(2 * l - 1)) * s;
  const x = c * (1 - Math.abs(((h / 60) % 2) - 1));
  const m = l - c / 2;
  const [r, g, b] =
    h < 60 ? [c, x, 0] : h < 120 ? [x, c, 0] : h < 180 ? [0, c, x] : h < 240 ? [0, x, c] : h < 300 ? [x, 0, c] : [c, 0, x];
  const hex = (v: number) => Math.round((v + m) * 255).toString(16).padStart(2, '0');
  return `#${hex(r)}${hex(g)}${hex(b)}`;
}

function hexRgb(hex: string): [number, number, number] {
  const n = parseInt(hex.slice(1), 16);
  return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
}

function mixHex(a: string, b: string, t: number): string {
  const A = hexRgb(a);
  const B = hexRgb(b);
  const hex = (i: number) => Math.round(A[i] + (B[i] - A[i]) * t).toString(16).padStart(2, '0');
  return `#${hex(0)}${hex(1)}${hex(2)}`;
}

/** Move hue `h` toward `target` by at most `amount` degrees. */
function towards(h: number, target: number, amount: number): number {
  const d = ((target - h + 540) % 360) - 180;
  return h + Math.sign(d) * Math.min(Math.abs(d), amount);
}

/**
 * A ramp of `n` colours, darkest first. Shadows drift toward blue-violet and gain
 * saturation; highlights drift toward warm yellow and lose a little.
 */
export function ramp(h: number, s: number, l: number, n = 5, spread = 0.52): string[] {
  const out: string[] = [];
  for (let i = 0; i < n; i++) {
    const t = i / (n - 1);
    const hue = t < 0.5 ? towards(h, 258, (0.5 - t) * 2 * 22) : towards(h, 52, (t - 0.5) * 2 * 22);
    const sat = s * (t < 0.5 ? 1 + (0.5 - t) * 0.25 : 1 - (t - 0.5) * 0.4);
    const lig = clamp(l + (t - 0.55) * spread, 0.05, 0.95);
    out.push(hslHex(hue, sat, lig));
  }
  return out;
}

/** Six-step metal ramp from a METALS entry (four stops, dark to light). */
const HEX6 = /^#[0-9a-f]{6}$/i;
const GOLD = ['#2a1803', '#7a4d0f', '#d99a34', '#ffe3a0'];

// Colours end up inside SVG markup, so only plain #rrggbb stops get through; anything else is gold.
function safeStops(stops: readonly string[]): readonly string[] {
  return stops.length === 4 && stops.every((s) => HEX6.test(s)) ? stops : GOLD;
}

function metalRamp(stops: readonly string[]): string[] {
  const [a, b, c, d] = stops;
  return [mixHex(a, b, 0.35), b, mixHex(b, c, 0.5), c, mixHex(c, d, 0.55), d];
}

const INK = '#170f1d';

// ---------------------------------------------------------------- SDF volumes

type Sdf = (x: number, y: number, z: number) => number;
type V3 = [number, number, number];

const sphere =
  ([cx, cy, cz]: V3, r: number): Sdf =>
  (x, y, z) =>
    Math.hypot(x - cx, y - cy, z - cz) - r;

const ellipsoid =
  ([cx, cy, cz]: V3, [rx, ry, rz]: V3): Sdf =>
  (x, y, z) => {
    const px = (x - cx) / rx;
    const py = (y - cy) / ry;
    const pz = (z - cz) / rz;
    const k0 = Math.hypot(px, py, pz);
    const k1 = Math.hypot(px / rx, py / ry, pz / rz);
    return k1 === 0 ? -Math.min(rx, ry, rz) : (k0 * (k0 - 1)) / k1;
  };

const capsule =
  ([ax, ay, az]: V3, [bx, by, bz]: V3, r: number): Sdf =>
  (x, y, z) => {
    const pax = x - ax;
    const pay = y - ay;
    const paz = z - az;
    const bax = bx - ax;
    const bay = by - ay;
    const baz = bz - az;
    const h = clamp((pax * bax + pay * bay + paz * baz) / (bax * bax + bay * bay + baz * baz));
    return Math.hypot(pax - bax * h, pay - bay * h, paz - baz * h) - r;
  };

/** Cone with round ends from a (radius r1) to b (radius r2), after Inigo Quilez. */
const roundCone =
  ([ax, ay, az]: V3, [bx, by, bz]: V3, r1: number, r2: number): Sdf => {
    const bax = bx - ax;
    const bay = by - ay;
    const baz = bz - az;
    const l2 = bax * bax + bay * bay + baz * baz;
    const rr = r1 - r2;
    const a2 = l2 - rr * rr;
    const il2 = 1 / l2;
    return (x, y, z) => {
      const pax = x - ax;
      const pay = y - ay;
      const paz = z - az;
      const yy = pax * bax + pay * bay + paz * baz;
      const zz = yy - l2;
      const qx = pax * l2 - bax * yy;
      const qy = pay * l2 - bay * yy;
      const qz = paz * l2 - baz * yy;
      const x2 = qx * qx + qy * qy + qz * qz;
      const y2 = yy * yy * l2;
      const z2 = zz * zz * l2;
      const k = Math.sign(rr) * rr * rr * x2;
      if (Math.sign(zz) * a2 * z2 > k) return Math.sqrt(x2 + z2) * il2 - r2;
      if (Math.sign(yy) * a2 * y2 < k) return Math.sqrt(x2 + y2) * il2 - r1;
      return (Math.sqrt(x2 * a2 * il2) + yy * rr) * il2 - r1;
    };
  };

/** Torus whose hole faces the viewer, tipped back by `tilt` radians around x. */
const torus =
  ([cx, cy, cz]: V3, R: number, r: number, tilt: number): Sdf => {
    const c = Math.cos(tilt);
    const s = Math.sin(tilt);
    return (x, y, z) => {
      const px = x - cx;
      const py0 = y - cy;
      const pz0 = z - cz;
      const py = c * py0 - s * pz0;
      const pz = s * py0 + c * pz0;
      return Math.hypot(Math.hypot(px, py) - R, pz) - r;
    };
  };

const roundBox =
  ([cx, cy, cz]: V3, [bx, by, bz]: V3, r: number): Sdf =>
  (x, y, z) => {
    const qx = Math.abs(x - cx) - bx + r;
    const qy = Math.abs(y - cy) - by + r;
    const qz = Math.abs(z - cz) - bz + r;
    return Math.hypot(Math.max(qx, 0), Math.max(qy, 0), Math.max(qz, 0)) + Math.min(Math.max(qx, qy, qz), 0) - r;
  };

/** Rounded cylinder whose flat faces look at the viewer (axis along z). */
const disc =
  ([cx, cy, cz]: V3, [rx, ry]: [number, number], h: number, r: number): Sdf =>
  (x, y, z) => {
    const px = (x - cx) / rx;
    const py = (y - cy) / ry;
    const dx = (Math.hypot(px, py) - 1) * Math.min(rx, ry) + r;
    const dz = Math.abs(z - cz) - h + r;
    return Math.min(Math.max(dx, dz), 0) + Math.hypot(Math.max(dx, 0), Math.max(dz, 0)) - r;
  };

const smin = (k: number, ...fs: Sdf[]): Sdf => (x, y, z) => {
  let d = fs[0](x, y, z);
  for (let i = 1; i < fs.length; i++) {
    const b = fs[i](x, y, z);
    const h = clamp(0.5 + (0.5 * (b - d)) / k);
    d = b + (d - b) * h - k * h * (1 - h);
  }
  return d;
};
const cut = (a: Sdf, b: Sdf): Sdf => (x, y, z) => Math.max(a(x, y, z), -b(x, y, z));
const above = (a: Sdf, y0: number): Sdf => (x, y, z) => Math.max(a(x, y, z), y0 - y);
/** Mirror on x: both sides of the figure from one definition. */
const mirror = (f: Sdf): Sdf => (x, y, z) => f(Math.abs(x), y, z);

// ---------------------------------------------------------------- scene

interface Mat {
  ramp: string[];
  /** matte: lit by the sun; metal: reflects a sky/ground band; glow: lit from inside. */
  kind: 'matte' | 'metal' | 'glow';
}

interface Prim {
  d: Sdf;
  m: number;
}

interface Face {
  eyes: [V3, V3];
  mouth: V3 | null;
  /** Eye stamp scale; Nib's eyes are big. */
  eyeScale: number;
  blush: boolean;
  /** Where mood marks (dots, z, !) float, in model space. */
  mark: V3;
}

interface Scene {
  mats: Mat[];
  prims: Prim[];
  face: Face;
  /** Full figure window: centre and half-extent in model units. */
  view: [number, number, number];
  /** Head-and-shoulders window for small sizes. */
  portrait: [number, number, number];
  shadow: boolean;
  light: number;
}

const SKIN = {
  pip: ramp(26, 0.5, 0.66, 5, 0.42),
  sage: ramp(24, 0.42, 0.66, 5, 0.42),
  wren: ramp(28, 0.4, 0.72, 5, 0.4),
  rook: ramp(24, 0.4, 0.6, 5, 0.42),
  grak: ramp(92, 0.3, 0.5, 5, 0.46),
  nib: ramp(96, 0.14, 0.66, 5, 0.5),
};

function glowFor(mood: PxMood, calm: string): string[] {
  const c = mood === 'error' ? '#ff6250' : mood === 'working' ? '#ffd65a' : mood === 'asleep' ? '#7d86a8' : calm;
  return [mixHex(c, INK, 0.45), mixHex(c, INK, 0.2), c, mixHex(c, '#ffffff', 0.45), mixHex(c, '#ffffff', 0.8)];
}

/** Common chibi body: robe, arms, feet. Head is left to each figure. */
function body(robe: number, skin: number, feet: number, prims: Prim[], opts: { wide?: number; belt?: number } = {}) {
  const w = opts.wide ?? 1;
  prims.push({ d: roundCone([0, -0.8, 0], [0, -0.12, 0], 0.4 * w, 0.2), m: robe });
  prims.push({ d: mirror(capsule([0.24 * w, -0.18, 0.02], [0.36 * w, -0.5, 0.12], 0.085)), m: robe });
  prims.push({ d: mirror(sphere([0.37 * w, -0.56, 0.14], 0.085)), m: skin });
  prims.push({ d: mirror(ellipsoid([0.17, -0.9, 0.1], [0.14, 0.08, 0.17])), m: feet });
  if (opts.belt !== undefined) prims.push({ d: torus([0, -0.42, 0.0], 0.3 * w, 0.05, Math.PI / 2), m: opts.belt });
}

function buildScene(fig: PxFigure, hue: number, mood: PxMood, stops: readonly string[]): Scene {
  const mats: Mat[] = [];
  const mat = (r: string[], kind: Mat['kind'] = 'matte') => mats.push({ ramp: r, kind }) - 1;
  const prims: Prim[] = [];
  const light = mood === 'asleep' ? 0.72 : 1;
  const view: [number, number, number] = [0, -0.02, 1.06];

  if (fig === 'ring') {
    stops = safeStops(stops);
    const gold = mat(metalRamp(stops), 'metal');
    const [a, b, c, d] = stops;
    const satin = mat([b, mixHex(b, c, 0.5), c, mixHex(c, d, 0.35), mixHex(c, d, 0.7)]);
    // The band stands facing us; the signet plate on top carries the face on its flat front.
    prims.push({ d: torus([0, -0.38, 0], 0.48, 0.15, 0.42), m: gold });
    prims.push({ d: roundBox([0, 0.06, -0.02], [0.24, 0.14, 0.16], 0.07), m: gold });
    prims.push({ d: disc([0, 0.38, -0.02], [0.62, 0.4], 0.2, 0.09), m: gold });
    prims.push({ d: disc([0, 0.38, 0.06], [0.5, 0.29], 0.16, 0.03), m: satin });
    void a;
    return {
      mats,
      prims,
      face: { eyes: [[-0.2, 0.44, 0.24], [0.2, 0.44, 0.24]], mouth: [0, 0.27, 0.24], eyeScale: 1, blush: true, mark: [0.72, 0.86, 0.2] },
      view: [0, -0.02, 1.02],
      portrait: [0, -0.02, 1.02],
      shadow: true,
      light,
    };
  }

  const robeHue = (s: number, l: number, n = 5) => ramp(hue, s, l, n);
  const face: Face = {
    eyes: [[-0.15, 0.27, 0.37], [0.15, 0.27, 0.37]],
    mouth: [0, 0.12, 0.38],
    eyeScale: 1,
    blush: false,
    mark: [0.62, 0.9, 0.2],
  };
  let portrait: [number, number, number] = [0, 0.26, 0.6];

  switch (fig) {
    case 'sage': {
      const skin = mat(SKIN.sage);
      const robe = mat(robeHue(0.5, 0.36));
      const hat = mat(ramp(hue, 0.55, 0.3));
      const beard = mat(ramp(40, 0.18, 0.86, 4, 0.36));
      const wood = mat(ramp(28, 0.45, 0.34, 4));
      const orb = mat(glowFor(mood, '#9fd8ff'), 'glow');
      const boot = mat(ramp(20, 0.3, 0.24, 4));
      const rope = mat(ramp(42, 0.55, 0.55, 4));
      body(robe, skin, boot, prims, { belt: rope });
      prims.push({ d: sphere([0, 0.26, 0], 0.38), m: skin });
      prims.push({ d: ellipsoid([0, 0.0, 0.2], [0.3, 0.36, 0.2]), m: beard });
      prims.push({ d: mirror(ellipsoid([0.15, 0.36, 0.31], [0.11, 0.035, 0.06])), m: beard });
      prims.push({ d: ellipsoid([0, 0.5, 0], [0.62, 0.07, 0.56]), m: hat });
      prims.push({ d: roundCone([0, 0.56, -0.02], [0.18, 1.04, -0.1], 0.36, 0.035), m: hat });
      prims.push({ d: capsule([0.6, -0.94, 0.14], [0.56, 0.36, 0.14], 0.045), m: wood });
      prims.push({ d: sphere([0.56, 0.46, 0.14], 0.12), m: orb });
      face.mouth = null;
      face.mark = [-0.66, 0.84, 0.2];
      view[1] = 0.02;
      view[2] = 1.08;
      portrait = [0.02, 0.36, 0.68];
      break;
    }
    case 'wren': {
      const skin = mat(SKIN.wren);
      const cloak = mat(robeHue(0.38, 0.34));
      const hair = mat(ramp(222, 0.22, 0.2, 4, 0.36));
      const gem = mat(glowFor(mood, hslHex(hue, 0.7, 0.62)), 'glow');
      const gold = mat(metalRamp(['#2a1803', '#7a4d0f', '#d99a34', '#ffe3a0']), 'metal');
      const boot = mat(ramp(30, 0.25, 0.22, 4));
      body(cloak, skin, boot, prims, { belt: gold });
      prims.push({ d: ellipsoid([0, 0.26, 0], [0.36, 0.4, 0.36]), m: skin });
      prims.push({ d: mirror(roundCone([0.32, 0.3, -0.02], [0.68, 0.56, -0.08], 0.085, 0.02)), m: skin });
      prims.push({ d: ellipsoid([0, 0.14, -0.14], [0.42, 0.56, 0.3]), m: hair });
      prims.push({ d: above(sphere([0, 0.28, -0.03], 0.405), 0.4), m: hair });
      prims.push({ d: sphere([0, 0.47, 0.35], 0.05), m: gem });
      prims.push({ d: sphere([0, -0.2, 0.25], 0.065), m: gold });
      face.eyes = [[-0.14, 0.26, 0.35], [0.14, 0.26, 0.35]];
      face.mouth = [0, 0.1, 0.35];
      break;
    }
    case 'rook': {
      const skin = mat(SKIN.rook);
      const cloak = mat(ramp(hue, 0.3, 0.3));
      const scarf = mat(ramp((hue + 180) % 360, 0.34, 0.42, 4));
      const hair = mat(ramp(26, 0.35, 0.26, 4));
      const leather = mat(ramp(26, 0.42, 0.32, 4));
      body(cloak, skin, leather, prims, { wide: 1.12, belt: leather });
      prims.push({ d: capsule([-0.36, -0.5, -0.24], [0.14, 0.62, -0.3], 0.08), m: leather });
      prims.push({ d: sphere([0, 0.24, 0], 0.36), m: skin });
      prims.push({ d: above(ellipsoid([0, 0.3, 0.02], [0.36, 0.3, 0.34]), 0.4), m: hair });
      prims.push({ d: cut(sphere([0, 0.3, -0.06], 0.5), sphere([0, 0.22, 0.24], 0.44)), m: cloak });
      prims.push({ d: capsule([-0.24, -0.1, 0.16], [0.24, -0.1, 0.16], 0.1), m: scarf });
      face.eyes = [[-0.14, 0.25, 0.34], [0.14, 0.25, 0.34]];
      face.mouth = [0, 0.1, 0.35];
      portrait = [0, 0.24, 0.64];
      break;
    }
    case 'grak': {
      const skin = mat(SKIN.grak);
      const tunic = mat(robeHue(0.4, 0.32));
      const iron = mat(metalRamp(['#121418', '#3c434c', '#8792a0', '#dfe6ee']), 'metal');
      const bone = mat(ramp(46, 0.42, 0.7, 4, 0.34));
      const hair = mat(ramp(24, 0.25, 0.16, 4, 0.3));
      const strap = mat(ramp(28, 0.4, 0.26, 4));
      body(tunic, skin, hair, prims, { wide: 1.18, belt: strap });
      prims.push({ d: mirror(sphere([0.36, -0.14, 0], 0.18)), m: iron });
      prims.push({
        d: smin(0.12, ellipsoid([0, 0.28, 0], [0.44, 0.38, 0.38]), ellipsoid([0, 0.1, 0.06], [0.4, 0.24, 0.34]), ellipsoid([0, 0.36, 0.22], [0.34, 0.07, 0.16])),
        m: skin,
      });
      prims.push({ d: mirror(roundCone([0.38, 0.3, -0.02], [0.68, 0.42, -0.06], 0.08, 0.02)), m: skin });
      prims.push({ d: mirror(roundCone([0.17, 0.02, 0.37], [0.2, 0.12, 0.4], 0.055, 0.03)), m: bone });
      prims.push({ d: above(ellipsoid([0, 0.34, -0.06], [0.4, 0.36, 0.36]), 0.52), m: hair });
      face.eyes = [[-0.15, 0.26, 0.36], [0.15, 0.26, 0.36]];
      face.mouth = [0, 0.06, 0.4];
      break;
    }
    case 'pip': {
      const skin = mat(SKIN.pip);
      const vest = mat(robeHue(0.55, 0.4));
      const shirt = mat(ramp(44, 0.5, 0.82, 4, 0.34));
      const hair = mat(ramp(18, 0.6, 0.4, 5));
      const sash = mat(ramp(28, 0.45, 0.3, 4));
      body(vest, skin, skin, prims, { belt: sash });
      prims.push({ d: mirror(ellipsoid([0.18, -0.9, 0.14], [0.16, 0.08, 0.22])), m: skin });
      prims.push({ d: ellipsoid([0, -0.26, 0.2], [0.13, 0.18, 0.12]), m: shirt });
      prims.push({ d: sphere([0, 0.24, 0], 0.38), m: skin });
      prims.push({ d: mirror(roundCone([0.36, 0.24, -0.02], [0.5, 0.4, -0.04], 0.07, 0.02)), m: skin });
      prims.push({
        d: smin(
          0.06,
          sphere([-0.22, 0.48, 0.06], 0.17),
          sphere([0.02, 0.56, 0.04], 0.19),
          sphere([0.24, 0.48, 0.06], 0.17),
          sphere([-0.34, 0.32, -0.08], 0.14),
          sphere([0.34, 0.32, -0.08], 0.14),
          sphere([0, 0.36, -0.22], 0.3),
        ),
        m: hair,
      });
      face.eyes = [[-0.14, 0.24, 0.36], [0.14, 0.24, 0.36]];
      face.mouth = [0, 0.1, 0.36];
      face.blush = true;
      break;
    }
    case 'nib': {
      const skin = mat(SKIN.nib);
      const rag = mat(ramp(hue, 0.25, 0.3, 4));
      const lamp = mat(glowFor(mood, hslHex(hue, 0.75, 0.68)), 'glow');
      const iron = mat(ramp(230, 0.1, 0.3, 4));
      prims.push({ d: ellipsoid([0, -0.6, 0], [0.38, 0.34, 0.3]), m: skin });
      prims.push({ d: ellipsoid([0, -0.72, 0.04], [0.36, 0.18, 0.3]), m: rag });
      prims.push({ d: mirror(ellipsoid([0.18, -0.92, 0.1], [0.14, 0.07, 0.17])), m: skin });
      prims.push({ d: capsule([0.56, -0.3, 0.2], [0.56, -0.44, 0.2], 0.025), m: iron });
      prims.push({ d: sphere([0.56, -0.56, 0.2], 0.12), m: lamp });
      prims.push({ d: capsule([0.3, -0.5, 0.2], [0.5, -0.36, 0.2], 0.07), m: skin });
      prims.push({ d: ellipsoid([0, 0.14, 0], [0.5, 0.44, 0.42]), m: skin });
      prims.push({ d: mirror(roundCone([0.42, 0.22, -0.04], [0.95, 0.5, -0.1], 0.14, 0.03)), m: skin });
      face.eyes = [[-0.2, 0.17, 0.42], [0.2, 0.17, 0.42]];
      face.mouth = [0, -0.06, 0.42];
      face.eyeScale = 2;
      portrait = [0, 0.14, 0.66];
      break;
    }
  }
  return { mats, prims, face, view, portrait, shadow: true, light };
}

// ---------------------------------------------------------------- render

const L: V3 = (() => {
  const v: V3 = [-0.55, 0.68, 0.5];
  const n = Math.hypot(...v);
  return [v[0] / n, v[1] / n, v[2] / n];
})();

interface Buffer {
  n: number;
  /** Colour per pixel, null for transparent. */
  px: (string | null)[];
  mat: Int16Array;
  depth: Float32Array;
}

function march(scene: Scene, x: number, y: number): { z: number; m: number } | null {
  let z = 1.6;
  for (let i = 0; i < 96 && z > -1.6; i++) {
    let d = Infinity;
    let m = -1;
    for (const p of scene.prims) {
      const v = p.d(x, y, z);
      if (v < d) {
        d = v;
        m = p.m;
      }
    }
    if (d < 0.003) return { z, m };
    z -= Math.max(d * 0.85, 0.004);
  }
  return null;
}

function field(scene: Scene, x: number, y: number, z: number): number {
  let d = Infinity;
  for (const p of scene.prims) d = Math.min(d, p.d(x, y, z));
  return d;
}

function shade(scene: Scene, x: number, y: number, z: number, m: number): number {
  const mat = scene.mats[m];
  const e = 0.006;
  let nx = field(scene, x + e, y, z) - field(scene, x - e, y, z);
  let ny = field(scene, x, y + e, z) - field(scene, x, y - e, z);
  let nz = field(scene, x, y, z + e) - field(scene, x, y, z - e);
  const nl = Math.hypot(nx, ny, nz) || 1;
  nx /= nl;
  ny /= nl;
  nz /= nl;
  const R = mat.ramp.length;
  if (mat.kind === 'glow') {
    const facing = clamp(nz * 0.7 + (nx * L[0] + ny * L[1]) * 0.3);
    return Math.min(R - 1, 2 + Math.floor(facing * 2.2));
  }
  // Hard shadow toward the light.
  let lit = 1;
  let t = 0.04;
  for (let i = 0; i < 40 && t < 2; i++) {
    const d = field(scene, x + nx * 0.02 + L[0] * t, y + ny * 0.02 + L[1] * t, z + nz * 0.02 + L[2] * t);
    if (d < 0.004) {
      lit = 0;
      break;
    }
    t += Math.max(d, 0.01);
  }
  // Ambient occlusion: how buried the point is.
  let occ = 0;
  for (let k = 1; k <= 4; k++) {
    const h = 0.05 * k;
    occ += (h - field(scene, x + nx * h, y + ny * h, z + nz * h)) / 2 ** k;
  }
  const ao = clamp(1 - occ * 3.2);
  const diff = Math.max(0, nx * L[0] + ny * L[1] + nz * L[2]) * lit;
  if (mat.kind === 'metal') {
    // Reflect the view ray (0,0,-1): sky above is bright, ground below dark.
    const ry = 2 * nz * ny;
    const rx = 2 * nz * nx;
    const rz = -1 + 2 * nz * nz;
    const env = ry > 0.35 ? 1 : ry > 0.08 ? 0.7 : ry > -0.22 ? 0.12 : 0.42;
    const spec = Math.max(0, rx * L[0] + ry * L[1] + rz * L[2]);
    let v = (0.72 * env + 0.28 * diff) * scene.light * (0.55 + 0.45 * ao);
    if (spec > 0.9 && lit) v = 1.2;
    return clamp(Math.floor(v * (R - 0.6)), 0, R - 1);
  }
  // Bounce light from below-right keeps shadow sides from going flat.
  const bounce = Math.max(0, nx * 0.6 - ny * 0.5 + nz * 0.2) * 0.16;
  const v = (0.1 + 0.9 * diff + bounce) * scene.light * (0.5 + 0.5 * ao);
  const steps = [0.2, 0.42, 0.66, 0.9];
  let i = 0;
  while (i < steps.length && v > steps[i]) i++;
  // Rim light on the far right edge separates the silhouette from a dark surface.
  if (nx > 0.62 && nz < 0.5 && ny > -0.35) i = Math.max(i, Math.min(R - 2, i + 2));
  return Math.min(i, R - 1);
}

function render(scene: Scene, n: number, win: [number, number, number]): Buffer {
  const [cx, cy, hw] = win;
  const px: (string | null)[] = new Array(n * n).fill(null);
  const mat = new Int16Array(n * n).fill(-1);
  const depth = new Float32Array(n * n).fill(-9);
  const tone = new Int16Array(n * n).fill(-1);
  const step = (2 * hw) / n;
  for (let j = 0; j < n; j++) {
    for (let i = 0; i < n; i++) {
      const x = cx - hw + (i + 0.5) * step;
      const y = cy + hw - (j + 0.5) * step;
      const hit = march(scene, x, y);
      if (!hit) continue;
      const k = j * n + i;
      mat[k] = hit.m;
      depth[k] = hit.z;
      tone[k] = shade(scene, x, y, hit.z, hit.m);
    }
  }
  // Stray pixels: a lone tone surrounded by one other tone of the same material takes it.
  for (let j = 1; j < n - 1; j++) {
    for (let i = 1; i < n - 1; i++) {
      const k = j * n + i;
      if (mat[k] < 0) continue;
      const ns = [k - 1, k + 1, k - n, k + n];
      if (ns.some((q) => mat[q] !== mat[k])) continue;
      const t = ns.map((q) => tone[q]);
      if (t.every((v) => v !== tone[k]) && t.every((v) => v === t[0])) tone[k] = t[0];
    }
  }
  for (let k = 0; k < n * n; k++) if (mat[k] >= 0) px[k] = scene.mats[mat[k]].ramp[tone[k]];
  // Inner contour: where a nearer surface overlaps a farther one, the far side gets its darkest tone.
  const contour = Math.max(0.12, step * 1.6);
  for (let j = 0; j < n; j++) {
    for (let i = 0; i < n; i++) {
      const k = j * n + i;
      if (mat[k] < 0) continue;
      const ns = [i > 0 ? k - 1 : -1, i < n - 1 ? k + 1 : -1, j > 0 ? k - n : -1, j < n - 1 ? k + n : -1];
      for (const q of ns) {
        if (q < 0 || mat[q] < 0) continue;
        if (depth[q] - depth[k] > contour && (mat[q] !== mat[k] || depth[q] - depth[k] > contour * 2.5)) {
          px[k] = scene.mats[mat[k]].ramp[0];
          break;
        }
      }
    }
  }
  return { n, px, mat, depth };
}

/** Outer outline, one pixel, in a dark tint of the material it touches. */
function outline(buf: Buffer, scene: Scene) {
  const { n, px, mat } = buf;
  const out = px.slice();
  for (let j = 0; j < n; j++) {
    for (let i = 0; i < n; i++) {
      const k = j * n + i;
      if (mat[k] >= 0) continue;
      const ns = [i > 0 ? k - 1 : -1, i < n - 1 ? k + 1 : -1, j > 0 ? k - n : -1, j < n - 1 ? k + n : -1];
      const q = ns.find((v) => v >= 0 && mat[v] >= 0);
      if (q === undefined) continue;
      out[k] = mixHex(scene.mats[mat[q]].ramp[0], INK, 0.72);
    }
  }
  buf.px = out;
}

// ---------------------------------------------------------------- face stamps

type Stamp = string[];

/** Eye stamps for grids under 28 (S) and at 28 and up (M). `#` ink, `o` catch light. */
const EYES: Record<PxMood, { s: Stamp; m: Stamp; l: Stamp; dy?: number; dx?: number }> = {
  idle: { s: ['#', '#'], m: ['o#', '##'], l: ['.##.', '#o##', '####', '.##.'] },
  thinking: { s: ['#'], m: ['#o', '##'], l: ['.##.', '##o#', '####', '.##.'], dy: -1, dx: 1 },
  working: { s: ['##'], m: ['###'], l: ['####', '.##.'] },
  waiting: { s: ['#', '#'], m: ['o#', '##', '##'], l: ['.##.', '#o##', '####', '####', '.##.'] },
  done: { s: ['.#.', '#.#'], m: ['.#.', '#.#'], l: ['.##.', '#..#', '#..#'] },
  tired: { s: ['##'], m: ['###', '.#.'], l: ['####', '####', '.##.'], dy: 1 },
  error: { s: ['#.#', '.#.', '#.#'], m: ['#.#', '.#.', '#.#'], l: ['#..#', '.##.', '.##.', '#..#'] },
  asleep: { s: ['#.#', '.#.'], m: ['#.#', '.#.'], l: ['#..#', '.##.'], dy: 1 },
};

const MOUTH: Record<PxMood, { s: Stamp; m: Stamp; l: Stamp }> = {
  idle: { s: ['##'], m: ['#..#', '.##.'], l: ['#....#', '.####.'] },
  thinking: { s: ['#'], m: ['.##'], l: ['..###'] },
  working: { s: ['##'], m: ['##'], l: ['###'] },
  waiting: { s: ['#'], m: ['.#.', '#.#', '.#.'], l: ['.##.', '#..#', '#..#', '.##.'] },
  done: { s: ['#.#', '.#.'], m: ['#..#', '.##.'], l: ['#....#', '#....#', '.####.'] },
  tired: { s: ['##'], m: ['###'], l: ['.####.', '#....#'] },
  error: { s: ['.#.', '#.#'], m: ['.##.', '#..#'], l: ['.####.', '#....#'] },
  asleep: { s: ['#'], m: ['.#'], l: ['.##.'] },
};

/** Marks that float near the figure, drawn in a light tone. */
const MARKS: Partial<Record<PxMood, { stamp: Stamp; color: string }>> = {
  thinking: { stamp: ['#.#.#'], color: '#e9e2d4' },
  waiting: { stamp: ['#', '#', '.', '#'], color: '#ffcf5a' },
  done: { stamp: ['.#.', '###', '.#.'], color: '#fff1b0' },
  tired: { stamp: ['.#', '##', '##'], color: '#8fd0ff' },
  error: { stamp: ['#.#', '.#.', '#.#'], color: '#ff6a55' },
  asleep: { stamp: ['###', '.#.', '###'], color: '#b9c2e6' },
};


function project(p: V3, n: number, win: [number, number, number]): [number, number] {
  const [cx, cy, hw] = win;
  return [Math.floor(((p[0] - (cx - hw)) / (2 * hw)) * n), Math.floor(((cy + hw - p[1]) / (2 * hw)) * n)];
}

function stamp(px: (string | null)[], n: number, s: Stamp, x: number, y: number, scale: number, ink: string, hi: string) {
  const w = s[0].length;
  const h = s.length;
  const x0 = x - Math.floor((w * scale) / 2);
  const y0 = y - Math.floor((h * scale) / 2);
  for (let r = 0; r < h; r++) {
    for (let c = 0; c < w; c++) {
      const ch = s[r][c];
      if (ch === '.') continue;
      for (let a = 0; a < scale; a++) {
        for (let b = 0; b < scale; b++) {
          const xx = x0 + c * scale + b;
          const yy = y0 + r * scale + a;
          if (xx < 0 || yy < 0 || xx >= n || yy >= n) continue;
          px[yy * n + xx] = ch === 'o' ? hi : ink;
        }
      }
    }
  }
}

// ---------------------------------------------------------------- sprite and SVG

export interface PxSprite {
  n: number;
  base: (string | null)[];
  /** Pixels that change on a blink frame, and the colour they take. */
  blink: Map<number, string>;
  /** Pixels of floating marks (animated separately). */
  marks: Map<number, string>;
}

const cache = new Map<string, PxSprite>();

/**
 * Render one figure at an `n`×`n` grid. `portrait` crops to head and shoulders.
 * Cached by every input.
 */
export function pxSprite(
  fig: PxFigure,
  hue: number,
  mood: PxMood,
  n: number,
  portrait = false,
  stops: readonly string[] = GOLD,
): PxSprite {
  const key = `${fig}|${hue}|${mood}|${n}|${portrait ? 1 : 0}|${stops.join(',')}`;
  const hit = cache.get(key);
  if (hit) return hit;
  const scene = buildScene(fig, hue, mood, stops);
  const win = portrait ? scene.portrait : scene.view;
  const buf = render(scene, n, win);
  outline(buf, scene);
  const px = buf.px;

  // Ground shadow: a flat dark cluster under the feet, behind everything.
  if (scene.shadow && !portrait && n >= 24) {
    const [sx, sy] = project([0, -0.99, 0], n, win);
    const rw = Math.round(n * 0.22);
    for (let i = -rw; i <= rw; i++) {
      for (const dy of [0, 1]) {
        const xx = sx + i;
        const yy = sy + dy;
        if (xx < 0 || yy < 0 || xx >= n || yy >= n) continue;
        if (dy === 1 && Math.abs(i) > rw - 2) continue;
        const k = yy * n + xx;
        if (px[k] === null) px[k] = '#0c0910';
      }
    }
  }

  const big = n >= 28;
  const size: 's' | 'm' | 'l' = n >= 48 ? 'l' : big ? 'm' : 's';
  const f = scene.face;
  const ink = INK;
  const hi = '#fff8ea';
  const u = Math.max(1, Math.round(n / 64));
  const eye = EYES[mood];
  const eyeScale = u * (f.eyeScale > 1 && n >= 24 ? f.eyeScale : 1);
  const eyePos = f.eyes.map((p) => project(p, n, win));
  // Blink frame (idle only): the face before eyes, with a closed lid line.
  const closed = mood === 'idle' ? px.slice() : null;
  const eyeBoxes: [number, number, number, number][] = [];
  for (const [ex, ey] of eyePos) {
    const st = eye[size];
    const cx = ex + (eye.dx ?? 0) * u;
    const cy = ey + (eye.dy ?? 0) * u;
    stamp(px, n, st, cx, cy, eyeScale, ink, hi);
    const w = st[0].length * eyeScale;
    const h = st.length * eyeScale;
    eyeBoxes.push([cx - Math.floor(w / 2), cy - Math.floor(h / 2), w, h]);
    if (closed) stamp(closed, n, ['#'.repeat(st[0].length)], cx, cy + Math.ceil(h / 2) - 1, eyeScale, ink, hi);
  }
  const blink = new Map<number, string>();
  if (closed) {
    for (const [x0, y0, w, h] of eyeBoxes) {
      for (let a = 0; a < h; a++) {
        for (let b = 0; b < w; b++) {
          const x = x0 + b;
          const y = y0 + a;
          if (x < 0 || y < 0 || x >= n || y >= n) continue;
          const k = y * n + x;
          const c = closed[k];
          if (c && c !== px[k]) blink.set(k, c);
        }
      }
    }
  }
  if (f.blush && big && (mood === 'idle' || mood === 'done')) {
    for (const [ex, ey] of eyePos) {
      const side = ex < n / 2 ? -1 : 1;
      stamp(px, n, ['##'], ex + side * u, ey + 3 * u, u, '#e8826a', hi);
    }
  }
  if (f.mouth) {
    const [mx, my] = project(f.mouth, n, win);
    stamp(px, n, MOUTH[mood][size], mx, my, u, mixHex(INK, '#5a1f2a', 0.5), hi);
  }

  const marks = new Map<number, string>();
  const mark = MARKS[mood];
  if (mark && n >= 20) {
    const [mx, my] = project(f.mark, n, win);
    const tmp: (string | null)[] = new Array(n * n).fill(null);
    stamp(tmp, n, mark.stamp, mx, my, u, mark.color, mark.color);
    tmp.forEach((c, k) => {
      if (c) marks.set(k, c);
    });
  }

  const sprite = { n, base: px, blink, marks };
  if (cache.size > 400) cache.clear();
  cache.set(key, sprite);
  return sprite;
}

/** Horizontal runs grouped by colour: one path per colour. */
function paths(cells: Iterable<[number, string]>, n: number): string {
  const byColour = new Map<string, number[]>();
  for (const [k, c] of cells) {
    let list = byColour.get(c);
    if (!list) byColour.set(c, (list = []));
    list.push(k);
  }
  let out = '';
  for (const [c, ks] of byColour) {
    ks.sort((a, b) => a - b);
    let d = '';
    for (let i = 0; i < ks.length; ) {
      const k = ks[i];
      const y = Math.floor(k / n);
      let w = 1;
      while (i + w < ks.length && ks[i + w] === k + w && Math.floor((k + w) / n) === y) w++;
      d += `M${k % n} ${y}h${w}v1h-${w}z`;
      i += w;
    }
    out += `<path fill="${c}" d="${d}"/>`;
  }
  return out;
}

/** SVG body (no outer <svg>) for a sprite in an `n`×`n` viewBox. */
export function pxSvg(s: PxSprite, animated = true): string {
  const base: [number, number, string][] = [];
  s.base.forEach((c, k) => {
    if (c) base.push([k, 0, c]);
  });
  let out = paths(
    base.map(([k, , c]) => [k, c] as [number, string]),
    s.n,
  );
  // The blink frame only makes sense with the dashboard's CSS; a still export would show it shut.
  if (animated && s.blink.size) out += `<g class="lb-px-blink">${paths(s.blink, s.n)}</g>`;
  if (s.marks.size) out += `<g class="lb-px-mark">${paths(s.marks, s.n)}</g>`;
  return out;
}

/**
 * Pick a grid for a box of `size` CSS px so each sprite pixel is a whole number of CSS px.
 * Small boxes get one CSS px per sprite pixel; large ones aim for about 56 pixels across.
 */
export function pixelGrid(size: number): { s: number; n: number; k: number; pad: number } {
  const s = pixelBox(size);
  const target = s >= 120 ? 56 : 34;
  const k = Math.max(1, Math.round(s / target));
  const n = Math.floor(s / k);
  // Whole CSS px of padding; an odd leftover pixel goes to the right/bottom edge.
  return { s, n, k, pad: Math.floor((s - n * k) / 2) };
}

/** The whole-pixel box a sprite is drawn in: at least 8 px, any bad input falls back to 8. */
function pixelBox(size: number): number {
  return Number.isFinite(size) ? Math.max(8, Math.round(size)) : 8;
}

import type { SwarmMessage, SwarmNode, SwarmNodeStage } from '../../api/swarm';

export interface SwarmLayoutBox {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface SwarmNodePosition extends SwarmLayoutBox {
  node_key: string;
  wave: number;
  subColumn: number;
  row: number;
}

export interface SwarmLayoutEdge {
  id: string;
  from: string;
  to: string;
  d: string;
  active: boolean;
}

export interface SwarmInteractionEdge {
  id: string;
  from: string;
  to: string;
  d: string;
  labelX: number;
  labelY: number;
  count: number;
  lastSeq: number;
  active: boolean;
}

export interface SwarmLayoutResult {
  width: number;
  height: number;
  compact: boolean;
  coordinator: SwarmLayoutBox;
  positions: Record<string, SwarmNodePosition>;
  orderedKeys: string[];
  edges: SwarmLayoutEdge[];
  interactionEdges: SwarmInteractionEdge[];
  maxMessageSeq: number;
  activeMessageSeq: number | null;
}

/** Portrait-friendly 2-column vertical canvas dimensions (fits 430px desktop pane at ~1.0x). */
export const CANVAS_WIDTH = 420;
export const COORD_WIDTH = 178;
export const COORD_HEIGHT = 60;
export const NODE_WIDTH = 178;
export const NODE_HEIGHT = 104;
export const COMPACT_THRESHOLD = 5;
export const COMPACT_NODE_WIDTH = 178;
export const COMPACT_NODE_HEIGHT = 86;

const MAX_CARDS_PER_ROW = 2;
const GUTTER_X = 22; // 22 + 178 + 20 + 178 + 22 = 420
const CARD_GAP_X = 20;
const ROW_GAP_Y = 26;
const WAVE_GAP_Y = 34;
const PAD_Y = 16;

const LEFT_IX_GUTTER_X = 11;
const RIGHT_IX_GUTTER_X = CANVAS_WIDTH - 11;
const LEFT_DEP_GUTTER_X = 6;
const RIGHT_DEP_GUTTER_X = CANVAS_WIDTH - 6;

const BADGE_HALF_W = 9;
const BADGE_HALF_H = 8;

const ACTIVE_STAGES = new Set<SwarmNodeStage>(['coding', 'verifying', 'reviewing']);
const MENTION_RE = /(?:^|[^a-zA-Z0-9_.-])@([a-zA-Z0-9_-]+)/g;
const COORDINATOR_ALIASES = new Set(['coordinator', 'regent', 'user', 'system', '__coordinator__']);

interface PlacedMeta {
  id: string;
  box: SwarmLayoutBox;
  row: number;
  slot: 'left' | 'right' | 'center';
}

interface PlacedBadge {
  x: number;
  y: number;
}

function clamp(v: number, min: number, max: number): number {
  return Math.max(min, Math.min(max, v));
}

function extractBodyMentions(body: string): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const match of body.matchAll(MENTION_RE)) {
    const token = match[1]?.toLowerCase();
    if (token && !seen.has(token)) {
      seen.add(token);
      out.push(token);
    }
  }
  return out;
}

function resolveSender(rawFrom: string, keyByLower: Map<string, string>): string | null {
  const norm = rawFrom.trim().replace(/^@/, '').toLowerCase();
  if (!norm) return null;
  const exact = keyByLower.get(norm);
  if (exact) return exact;
  if (COORDINATOR_ALIASES.has(norm) || norm === 'monitor') {
    return '__coordinator__';
  }
  return null;
}

function resolveMentionTargets(
  tokens: readonly string[],
  fromId: string,
  orderedKeys: readonly string[],
  keyByLower: Map<string, string>,
): string[] {
  const out: string[] = [];
  const seen = new Set<string>();
  const add = (id: string) => {
    if (id === fromId || seen.has(id)) return;
    seen.add(id);
    out.push(id);
  };

  for (const rawTok of tokens) {
    const tok = rawTok.trim().replace(/^@/, '').toLowerCase();
    if (!tok) continue;
    if (tok === 'all') {
      for (const k of orderedKeys) add(k);
      continue;
    }
    const exact = keyByLower.get(tok);
    if (exact) {
      add(exact);
      continue;
    }
    if (tok === 'coordinator' || tok === 'regent' || tok === '__coordinator__') {
      add('__coordinator__');
      continue;
    }
    // Group prefix match for sharded workers: `@audit` -> `audit-1`, `audit-2`, ...
    const shardPrefix = `${tok}-`;
    for (const k of orderedKeys) {
      const lowerK = k.toLowerCase();
      if (lowerK.startsWith(shardPrefix) && /^\d+$/.test(lowerK.slice(shardPrefix.length))) {
        add(k);
      }
    }
  }
  return out;
}

function roundedOrthogonalPath(rawPoints: readonly [number, number][], radius = 8): string {
  const pts: [number, number][] = [];
  for (const pt of rawPoints) {
    const rx = Math.round(pt[0]);
    const ry = Math.round(pt[1]);
    const prev = pts[pts.length - 1];
    if (prev && prev[0] === rx && prev[1] === ry) continue;
    pts.push([rx, ry]);
  }
  if (pts.length === 0) return '';
  if (pts.length === 1) return `M ${pts[0][0]} ${pts[0][1]}`;
  if (pts.length === 2) {
    return `M ${pts[0][0]} ${pts[0][1]} L ${pts[1][0]} ${pts[1][1]}`;
  }

  let d = `M ${pts[0][0]} ${pts[0][1]}`;
  for (let i = 1; i < pts.length - 1; i += 1) {
    const prev = pts[i - 1];
    const cur = pts[i];
    const next = pts[i + 1];

    const dx1 = cur[0] - prev[0];
    const dy1 = cur[1] - prev[1];
    const len1 = Math.hypot(dx1, dy1);

    const dx2 = next[0] - cur[0];
    const dy2 = next[1] - cur[1];
    const len2 = Math.hypot(dx2, dy2);

    if (len1 < 0.5 || len2 < 0.5) continue;

    // Collinear check: skip redundant midpoint.
    const cross = Math.abs((dx1 / len1) * (dy2 / len2) - (dy1 / len1) * (dx2 / len2));
    if (cross < 0.01) continue;

    const r = Math.min(radius, len1 / 2, len2 / 2);
    const ax = Math.round(cur[0] - (dx1 / len1) * r);
    const ay = Math.round(cur[1] - (dy1 / len1) * r);
    const bx = Math.round(cur[0] + (dx2 / len2) * r);
    const by = Math.round(cur[1] + (dy2 / len2) * r);

    d += ` L ${ax} ${ay} Q ${cur[0]} ${cur[1]}, ${bx} ${by}`;
  }

  const last = pts[pts.length - 1];
  d += ` L ${last[0]} ${last[1]}`;
  return d;
}

function chooseGutterSide(
  from: PlacedMeta,
  to: PlacedMeta,
  bidirectional: boolean,
): 'left' | 'right' {
  let side: 'left' | 'right';
  if (from.slot === 'left' && to.slot !== 'right') {
    side = 'left';
  } else if (from.slot === 'right' && to.slot !== 'left') {
    side = 'right';
  } else if (from.slot === 'left') {
    side = 'left';
  } else if (from.slot === 'right') {
    side = 'right';
  } else if (to.slot === 'left') {
    side = 'left';
  } else if (to.slot === 'right') {
    side = 'right';
  } else {
    side = from.row <= to.row ? 'right' : 'left';
  }

  // Flip opposite direction of bidirectional pairs so the two edges separate cleanly.
  if (bidirectional && from.id > to.id) {
    side = side === 'left' ? 'right' : 'left';
  }
  return side;
}

function badgeCollidesAnyCard(x: number, y: number, cards: readonly SwarmLayoutBox[]): boolean {
  const bx1 = x - BADGE_HALF_W;
  const bx2 = x + BADGE_HALF_W;
  const by1 = y - BADGE_HALF_H;
  const by2 = y + BADGE_HALF_H;
  for (const c of cards) {
    if (bx1 < c.x + c.width && bx2 > c.x && by1 < c.y + c.height && by2 > c.y) {
      return true;
    }
  }
  return false;
}

function badgeCollidesPlaced(x: number, y: number, placed: readonly PlacedBadge[]): boolean {
  for (const p of placed) {
    if (Math.abs(x - p.x) < BADGE_HALF_W * 2 + 2 && Math.abs(y - p.y) < BADGE_HALF_H * 2 + 2) {
      return true;
    }
  }
  return false;
}

function pickGutterLabelY(
  gutterX: number,
  preferredY: number,
  minY: number,
  maxY: number,
  placed: readonly PlacedBadge[],
  cards: readonly SwarmLayoutBox[],
): number {
  const lo = Math.min(minY, maxY);
  const hi = Math.max(minY, maxY);
  const base = Math.round(clamp(preferredY, lo, hi));
  if (!badgeCollidesPlaced(gutterX, base, placed) && !badgeCollidesAnyCard(gutterX, base, cards)) {
    return base;
  }
  for (let step = 1; step <= 24; step += 1) {
    const delta = step * 18;
    for (const candidate of [base + delta, base - delta]) {
      if (candidate < lo || candidate > hi) continue;
      if (
        !badgeCollidesPlaced(gutterX, candidate, placed) &&
        !badgeCollidesAnyCard(gutterX, candidate, cards)
      ) {
        return candidate;
      }
    }
  }
  return base;
}

function pickGapLabelX(
  preferredX: number,
  gapY: number,
  minX: number,
  maxX: number,
  placed: readonly PlacedBadge[],
  cards: readonly SwarmLayoutBox[],
): number {
  const lo = Math.min(minX, maxX);
  const hi = Math.max(minX, maxX);
  const base = Math.round(clamp(preferredX, lo, hi));
  if (!badgeCollidesPlaced(base, gapY, placed) && !badgeCollidesAnyCard(base, gapY, cards)) {
    return base;
  }
  for (let step = 1; step <= 12; step += 1) {
    const delta = step * 22;
    for (const candidate of [base + delta, base - delta]) {
      if (candidate < lo || candidate > hi) continue;
      if (
        !badgeCollidesPlaced(candidate, gapY, placed) &&
        !badgeCollidesAnyCard(candidate, gapY, cards)
      ) {
        return candidate;
      }
    }
  }
  return base;
}

function routeEdge(
  from: PlacedMeta,
  to: PlacedMeta,
  options: {
    bidirectional: boolean;
    leftGutterX: number;
    rightGutterX: number;
    rowTops: readonly number[];
    rowBottoms: readonly number[];
    canvasWidth: number;
    canvasHeight: number;
    placedBadges: readonly PlacedBadge[];
    allCards: readonly SwarmLayoutBox[];
  },
): { d: string; labelX: number; labelY: number } {
  const {
    bidirectional,
    leftGutterX,
    rightGutterX,
    rowTops,
    rowBottoms,
    canvasWidth,
    canvasHeight,
    placedBadges,
    allCards,
  } = options;

  const gapBelow = (r: number) => Math.round((rowBottoms[r] + rowTops[r + 1]) / 2);
  const gapAbove = (r: number) => Math.round((rowBottoms[r - 1] + rowTops[r]) / 2);

  // Case 1: Side-by-side on the same row — cross the center card-free corridor.
  if (from.row === to.row) {
    const leftToRight = from.box.x < to.box.x;
    const x1 = leftToRight ? from.box.x + from.box.width : from.box.x;
    const x2 = leftToRight ? to.box.x : to.box.x + to.box.width;
    const midX = Math.round((x1 + x2) / 2);
    const centerY = Math.round(from.box.y + from.box.height / 2);
    const y = bidirectional ? (leftToRight ? centerY - 12 : centerY + 12) : centerY;
    return {
      d: `M ${x1} ${y} L ${x2} ${y}`,
      labelX: midX,
      labelY: y,
    };
  }

  // Case 2: Adjacent rows — smooth vertical S-curve strictly inside the horizontal row gap.
  if (Math.abs(from.row - to.row) === 1) {
    const goingDown = from.row < to.row;
    const gapY = goingDown ? gapBelow(from.row) : gapAbove(from.row);
    const xOffset = bidirectional ? (goingDown ? -18 : 18) : 0;
    const x1 = Math.round(
      clamp(
        from.box.x + from.box.width / 2 + xOffset,
        from.box.x + 16,
        from.box.x + from.box.width - 16,
      ),
    );
    const x2 = Math.round(
      clamp(
        to.box.x + to.box.width / 2 + xOffset,
        to.box.x + 16,
        to.box.x + to.box.width - 16,
      ),
    );
    const y1 = goingDown ? from.box.y + from.box.height : from.box.y;
    const y2 = goingDown ? to.box.y : to.box.y + to.box.height;

    const labelX = pickGapLabelX(
      Math.round((x1 + x2) / 2),
      gapY,
      GUTTER_X + BADGE_HALF_W,
      canvasWidth - GUTTER_X - BADGE_HALF_W,
      placedBadges,
      allCards,
    );

    return {
      d: `M ${x1} ${y1} C ${x1} ${gapY}, ${x2} ${gapY}, ${x2} ${y2}`,
      labelX,
      labelY: gapY,
    };
  }

  // Case 3: Non-adjacent rows — route cleanly along card-free outer left/right gutter.
  const goingDown = from.row < to.row;
  const side = chooseGutterSide(from, to, bidirectional);
  const gutterX = side === 'left' ? leftGutterX : rightGutterX;

  const canDirectExit =
    (side === 'left' && from.slot !== 'right') || (side === 'right' && from.slot !== 'left');
  const canDirectEnter =
    (side === 'left' && to.slot !== 'right') || (side === 'right' && to.slot !== 'left');

  const waypoints: [number, number][] = [];
  let gutterStartY: number;
  let gutterEndY: number;

  if (canDirectExit) {
    const startX = side === 'left' ? from.box.x : from.box.x + from.box.width;
    gutterStartY = Math.round(from.box.y + from.box.height / 2 + (goingDown ? 8 : -8));
    gutterStartY = Math.round(clamp(gutterStartY, from.box.y + 12, from.box.y + from.box.height - 12));
    waypoints.push([startX, gutterStartY], [gutterX, gutterStartY]);
  } else {
    const exitAnchorX = Math.round(from.box.x + from.box.width / 2);
    const exitEdgeY = goingDown ? from.box.y + from.box.height : from.box.y;
    gutterStartY = goingDown ? gapBelow(from.row) : gapAbove(from.row);
    waypoints.push([exitAnchorX, exitEdgeY], [exitAnchorX, gutterStartY], [gutterX, gutterStartY]);
  }

  if (canDirectEnter) {
    const endX = side === 'left' ? to.box.x : to.box.x + to.box.width;
    gutterEndY = Math.round(to.box.y + to.box.height / 2 + (goingDown ? -8 : 8));
    gutterEndY = Math.round(clamp(gutterEndY, to.box.y + 12, to.box.y + to.box.height - 12));
    waypoints.push([gutterX, gutterEndY], [endX, gutterEndY]);
  } else {
    const entryAnchorX = Math.round(to.box.x + to.box.width / 2);
    const entryEdgeY = goingDown ? to.box.y : to.box.y + to.box.height;
    gutterEndY = goingDown ? gapAbove(to.row) : gapBelow(to.row);
    waypoints.push([gutterX, gutterEndY], [entryAnchorX, gutterEndY], [entryAnchorX, entryEdgeY]);
  }

  const minSpanY = Math.max(BADGE_HALF_H + 2, Math.min(gutterStartY, gutterEndY) + 10);
  const maxSpanY = Math.min(canvasHeight - BADGE_HALF_H - 2, Math.max(gutterStartY, gutterEndY) - 10);
  const preferredY = Math.round((gutterStartY + gutterEndY) / 2);
  const labelY = pickGutterLabelY(gutterX, preferredY, minSpanY, maxSpanY, placedBadges, allCards);

  return {
    d: roundedOrthogonalPath(waypoints, 8),
    labelX: gutterX,
    labelY,
  };
}

/**
 * Computes deterministic portrait-friendly top-to-bottom DAG coordinates `(x, y)` from worker
 * `depends_on` edges and optional `@mention` interaction edges sliced up to `maxSeq` for Graph Replay.
 * Wave 0 Coordinator sits centered at top; each wave below wraps into rows of at most 2 cards
 * (card width 178px, total canvas width 420px) and routes long edges along clean outer gutters so
 * no card, line, or count badge ever overlaps a card body.
 */
export function computeSwarmLayout(
  nodes: readonly SwarmNode[],
  messages?: readonly SwarmMessage[],
  maxSeq?: number,
): SwarmLayoutResult {
  const ordered = [...nodes].sort((a, b) => a.sort_order - b.sort_order);
  const orderedKeys = ordered.map((n) => n.node_key);
  const byKey = new Map<string, SwarmNode>(ordered.map((n) => [n.node_key, n]));
  const keyByLower = new Map<string, string>(
    ordered.map((n) => [n.node_key.toLowerCase(), n.node_key]),
  );

  const compact = ordered.length > COMPACT_THRESHOLD;
  const nodeW = compact ? COMPACT_NODE_WIDTH : NODE_WIDTH;
  const nodeH = compact ? COMPACT_NODE_HEIGHT : NODE_HEIGHT;
  const width = CANVAS_WIDTH;

  const memoWave = new Map<string, number>();
  const computeWave = (key: string, visiting: Set<string>): number => {
    const cached = memoWave.get(key);
    if (cached !== undefined) return cached;
    if (visiting.has(key)) return 1;
    const node = byKey.get(key);
    if (!node || node.depends_on.length === 0) {
      memoWave.set(key, 1);
      return 1;
    }
    visiting.add(key);
    let maxDep = 0;
    for (const dep of node.depends_on) {
      if (byKey.has(dep)) {
        maxDep = Math.max(maxDep, computeWave(dep, visiting));
      }
    }
    visiting.delete(key);
    const wave = maxDep + 1;
    memoWave.set(key, wave);
    return wave;
  };

  for (const n of ordered) {
    computeWave(n.node_key, new Set());
  }

  const waves = new Map<number, SwarmNode[]>();
  let maxWave = 0;
  for (const n of ordered) {
    const w = memoWave.get(n.node_key) ?? 1;
    maxWave = Math.max(maxWave, w);
    const list = waves.get(w) ?? [];
    list.push(n);
    waves.set(w, list);
  }

  const coordinator: SwarmLayoutBox = {
    x: Math.round((width - COORD_WIDTH) / 2),
    y: PAD_Y,
    width: COORD_WIDTH,
    height: COORD_HEIGHT,
  };

  const rowTops: number[] = [coordinator.y];
  const rowBottoms: number[] = [coordinator.y + coordinator.height];
  const metaById = new Map<string, PlacedMeta>([
    [
      '__coordinator__',
      { id: '__coordinator__', box: coordinator, row: 0, slot: 'center' },
    ],
  ]);

  const positions: Record<string, SwarmNodePosition> = {};
  let cursorY = coordinator.y + coordinator.height;
  let currentRow = 0;

  for (let w = 1; w <= maxWave; w += 1) {
    const waveNodes = waves.get(w);
    if (!waveNodes || waveNodes.length === 0) continue;

    for (let offset = 0; offset < waveNodes.length; offset += MAX_CARDS_PER_ROW) {
      const slice = waveNodes.slice(offset, offset + MAX_CARDS_PER_ROW);
      cursorY += offset === 0 ? WAVE_GAP_Y : ROW_GAP_Y;
      currentRow += 1;
      rowTops.push(cursorY);
      rowBottoms.push(cursorY + nodeH);

      if (slice.length === 1) {
        const n = slice[0];
        const x = Math.round((width - nodeW) / 2);
        const pos: SwarmNodePosition = {
          node_key: n.node_key,
          wave: w,
          subColumn: 0,
          row: currentRow,
          x,
          y: cursorY,
          width: nodeW,
          height: nodeH,
        };
        positions[n.node_key] = pos;
        metaById.set(n.node_key, { id: n.node_key, box: pos, row: currentRow, slot: 'center' });
      } else {
        slice.forEach((n, colIdx) => {
          const x = GUTTER_X + colIdx * (nodeW + CARD_GAP_X);
          const pos: SwarmNodePosition = {
            node_key: n.node_key,
            wave: w,
            subColumn: colIdx,
            row: currentRow,
            x,
            y: cursorY,
            width: nodeW,
            height: nodeH,
          };
          positions[n.node_key] = pos;
          metaById.set(n.node_key, {
            id: n.node_key,
            box: pos,
            row: currentRow,
            slot: colIdx === 0 ? 'left' : 'right',
          });
        });
      }

      cursorY += nodeH;
    }
  }

  const height = Math.max(180, cursorY + PAD_Y);
  const allCards: SwarmLayoutBox[] = [coordinator, ...Object.values(positions)];

  const edges: SwarmLayoutEdge[] = [];
  const coordMeta = metaById.get('__coordinator__')!;

  for (const n of ordered) {
    const targetMeta = metaById.get(n.node_key);
    if (!targetMeta) continue;
    const validDeps = n.depends_on.filter((d) => metaById.has(d));
    if (validDeps.length === 0) {
      const routed = routeEdge(coordMeta, targetMeta, {
        bidirectional: false,
        leftGutterX: LEFT_DEP_GUTTER_X,
        rightGutterX: RIGHT_DEP_GUTTER_X,
        rowTops,
        rowBottoms,
        canvasWidth: width,
        canvasHeight: height,
        placedBadges: [],
        allCards,
      });
      edges.push({
        id: `__coordinator__->${n.node_key}`,
        from: '__coordinator__',
        to: n.node_key,
        d: routed.d,
        active: ACTIVE_STAGES.has(n.stage),
      });
    } else {
      for (const dep of validDeps) {
        const depMeta = metaById.get(dep)!;
        const depNode = byKey.get(dep);
        const routed = routeEdge(depMeta, targetMeta, {
          bidirectional: false,
          leftGutterX: LEFT_DEP_GUTTER_X,
          rightGutterX: RIGHT_DEP_GUTTER_X,
          rowTops,
          rowBottoms,
          canvasWidth: width,
          canvasHeight: height,
          placedBadges: [],
          allCards,
        });
        const active =
          ACTIVE_STAGES.has(n.stage) ||
          (depNode?.stage === 'done' && n.stage === 'queued');
        edges.push({
          id: `${dep}->${n.node_key}`,
          from: dep,
          to: n.node_key,
          d: routed.d,
          active,
        });
      }
    }
  }

  // Compute @mention interaction edges with optional Replay slicing up to maxSeq.
  const rawMessages = messages ?? [];
  const indexedMsgs = rawMessages.map((msg, idx) => ({
    msg,
    idx,
    rawSeq: msg.seq && msg.seq > 0 ? msg.seq : 0,
  }));
  indexedMsgs.sort((a, b) => {
    if (a.rawSeq !== b.rawSeq) return a.rawSeq - b.rawSeq;
    if (a.msg.created_at !== b.msg.created_at) return a.msg.created_at - b.msg.created_at;
    return a.idx - b.idx;
  });

  const normalizedMsgs = indexedMsgs.map((entry, sortedIdx) => ({
    msg: entry.msg,
    seq: entry.rawSeq > 0 ? entry.rawSeq : sortedIdx + 1,
  }));

  const maxMessageSeq = normalizedMsgs.reduce((max, item) => Math.max(max, item.seq), 0);
  const includedMsgs =
    maxSeq === undefined ? normalizedMsgs : normalizedMsgs.filter((item) => item.seq <= maxSeq);
  const activeMessageSeq =
    includedMsgs.length > 0
      ? includedMsgs.reduce((max, item) => Math.max(max, item.seq), 0)
      : null;

  const aggMap = new Map<string, { from: string; to: string; count: number; lastSeq: number }>();

  for (const { msg, seq } of includedMsgs) {
    const fromId = resolveSender(msg.from_node, keyByLower);
    if (!fromId) continue;

    const explicitMentions =
      Array.isArray(msg.mentions) && msg.mentions.length > 0
        ? msg.mentions
        : extractBodyMentions(msg.body);
    const mentionTokens =
      explicitMentions.length > 0
        ? explicitMentions
        : msg.to_node && msg.to_node.trim()
          ? [msg.to_node]
          : [];

    const targets = resolveMentionTargets(mentionTokens, fromId, orderedKeys, keyByLower);
    for (const toId of targets) {
      const id = `${fromId}->${toId}`;
      const existing = aggMap.get(id);
      if (existing) {
        existing.count += 1;
        existing.lastSeq = Math.max(existing.lastSeq, seq);
      } else {
        aggMap.set(id, { from: fromId, to: toId, count: 1, lastSeq: seq });
      }
    }
  }

  const placedBadges: PlacedBadge[] = [];
  const interactionEdges: SwarmInteractionEdge[] = [];

  for (const [id, agg] of aggMap.entries()) {
    const fromMeta = metaById.get(agg.from);
    const toMeta = metaById.get(agg.to);
    if (!fromMeta || !toMeta) continue;
    const bidirectional = aggMap.has(`${agg.to}->${agg.from}`);
    const routed = routeEdge(fromMeta, toMeta, {
      bidirectional,
      leftGutterX: LEFT_IX_GUTTER_X,
      rightGutterX: RIGHT_IX_GUTTER_X,
      rowTops,
      rowBottoms,
      canvasWidth: width,
      canvasHeight: height,
      placedBadges,
      allCards,
    });
    placedBadges.push({ x: routed.labelX, y: routed.labelY });
    interactionEdges.push({
      id,
      from: agg.from,
      to: agg.to,
      d: routed.d,
      labelX: routed.labelX,
      labelY: routed.labelY,
      count: agg.count,
      lastSeq: agg.lastSeq,
      active: activeMessageSeq !== null && agg.lastSeq === activeMessageSeq,
    });
  }

  return {
    width,
    height,
    compact,
    coordinator,
    positions,
    orderedKeys,
    edges,
    interactionEdges,
    maxMessageSeq,
    activeMessageSeq,
  };
}

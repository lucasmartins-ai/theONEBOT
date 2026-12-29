import type { SwarmNode, SwarmNodeStage } from '../../api/swarm';

export interface SwarmLayoutBox {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface SwarmNodePosition extends SwarmLayoutBox {
  node_key: string;
  wave: number;
}

export interface SwarmLayoutEdge {
  id: string;
  from: string;
  to: string;
  d: string;
  active: boolean;
}

export interface SwarmLayoutResult {
  width: number;
  height: number;
  coordinator: SwarmLayoutBox;
  positions: Record<string, SwarmNodePosition>;
  orderedKeys: string[];
  edges: SwarmLayoutEdge[];
}

export const COORD_WIDTH = 124;
export const COORD_HEIGHT = 82;
export const NODE_WIDTH = 222;
export const NODE_HEIGHT = 112;
const COL_GAP = 28;
const ROW_GAP = 20;
const PAD_X = 10;
const PAD_Y = 16;

const ACTIVE_STAGES = new Set<SwarmNodeStage>(['coding', 'verifying', 'reviewing']);

/**
 * Computes deterministic layered DAG coordinates `(x, y)` from worker `depends_on`
 * edges. Coordinator sits on wave 0 at the left; workers are grouped into waves 1..N
 * and vertically centered within each column.
 */
export function computeSwarmLayout(nodes: readonly SwarmNode[]): SwarmLayoutResult {
  const ordered = [...nodes].sort((a, b) => a.sort_order - b.sort_order);
  const orderedKeys = ordered.map((n) => n.node_key);
  const byKey = new Map<string, SwarmNode>(ordered.map((n) => [n.node_key, n]));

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

  const columns = new Map<number, SwarmNode[]>();
  let maxWave = 1;
  for (const n of ordered) {
    const w = memoWave.get(n.node_key) ?? 1;
    maxWave = Math.max(maxWave, w);
    const list = columns.get(w) ?? [];
    list.push(n);
    columns.set(w, list);
  }

  let maxColHeight = COORD_HEIGHT;
  for (const col of columns.values()) {
    const h = col.length * NODE_HEIGHT + Math.max(0, col.length - 1) * ROW_GAP;
    if (h > maxColHeight) maxColHeight = h;
  }

  const height = Math.max(220, PAD_Y * 2 + maxColHeight);
  const coordinator: SwarmLayoutBox = {
    x: PAD_X,
    y: Math.round(PAD_Y + (maxColHeight - COORD_HEIGHT) / 2),
    width: COORD_WIDTH,
    height: COORD_HEIGHT,
  };

  const positions: Record<string, SwarmNodePosition> = {};
  for (let w = 1; w <= maxWave; w += 1) {
    const col = columns.get(w) ?? [];
    if (col.length === 0) continue;
    const colHeight = col.length * NODE_HEIGHT + Math.max(0, col.length - 1) * ROW_GAP;
    const startY = PAD_Y + (maxColHeight - colHeight) / 2;
    const x = PAD_X + COORD_WIDTH + COL_GAP + (w - 1) * (NODE_WIDTH + COL_GAP);
    col.forEach((n, idx) => {
      positions[n.node_key] = {
        node_key: n.node_key,
        wave: w,
        x,
        y: Math.round(startY + idx * (NODE_HEIGHT + ROW_GAP)),
        width: NODE_WIDTH,
        height: NODE_HEIGHT,
      };
    });
  }

  const totalCols = ordered.length === 0 ? 0 : maxWave;
  const width =
    ordered.length === 0
      ? PAD_X * 2 + COORD_WIDTH
      : PAD_X * 2 + COORD_WIDTH + totalCols * (COL_GAP + NODE_WIDTH);

  const edges: SwarmLayoutEdge[] = [];
  const makePath = (fromX: number, fromY: number, toX: number, toY: number) => {
    const dx = Math.max(22, (toX - fromX) * 0.5);
    return `M ${fromX} ${fromY} C ${fromX + dx} ${fromY}, ${toX - dx} ${toY}, ${toX} ${toY}`;
  };

  for (const n of ordered) {
    const targetPos = positions[n.node_key];
    if (!targetPos) continue;
    const validDeps = n.depends_on.filter((d) => Boolean(positions[d]));
    if (validDeps.length === 0) {
      const fromX = coordinator.x + coordinator.width;
      const fromY = Math.round(coordinator.y + coordinator.height / 2);
      const toX = targetPos.x;
      const toY = Math.round(targetPos.y + targetPos.height / 2);
      edges.push({
        id: `__coordinator__->${n.node_key}`,
        from: '__coordinator__',
        to: n.node_key,
        d: makePath(fromX, fromY, toX, toY),
        active: ACTIVE_STAGES.has(n.stage),
      });
    } else {
      for (const dep of validDeps) {
        const depPos = positions[dep];
        const depNode = byKey.get(dep);
        const fromX = depPos.x + depPos.width;
        const fromY = Math.round(depPos.y + depPos.height / 2);
        const toX = targetPos.x;
        const toY = Math.round(targetPos.y + targetPos.height / 2);
        const active =
          ACTIVE_STAGES.has(n.stage) ||
          (depNode?.stage === 'done' && n.stage === 'queued');
        edges.push({
          id: `${dep}->${n.node_key}`,
          from: dep,
          to: n.node_key,
          d: makePath(fromX, fromY, toX, toY),
          active,
        });
      }
    }
  }

  return { width, height, coordinator, positions, orderedKeys, edges };
}

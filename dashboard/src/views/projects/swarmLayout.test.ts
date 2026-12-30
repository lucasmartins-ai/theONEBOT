import { describe, expect, it } from 'bun:test';
import type { SwarmMessage, SwarmNode } from '../../api/swarm';
import {
  CANVAS_WIDTH,
  COMPACT_NODE_HEIGHT,
  COMPACT_NODE_WIDTH,
  computeSwarmLayout,
  type SwarmLayoutBox,
} from './swarmLayout';

function mkNode(
  node_key: string,
  depends_on: string[],
  sort_order: number,
  stage: SwarmNode['stage'] = 'queued',
): SwarmNode {
  return {
    swarm_id: 'swm_1',
    task_id: `tsk_${node_key}`,
    node_key,
    role: 'coder',
    fellow: 'sage',
    title: node_key,
    objective: `Do ${node_key}`,
    owned_paths: [],
    depends_on,
    preferred_source: 'auto',
    stage,
    summary_md: null,
    sort_order,
    created_at: 1000,
    updated_at: 1000,
  };
}

function mkMsg(
  seq: number,
  from_node: string,
  to_node: string,
  body: string,
  mentions?: string[],
): SwarmMessage {
  return {
    msg_id: `msg_${seq}`,
    swarm_id: 'swm_1',
    from_node,
    to_node,
    kind: 'handoff',
    body,
    seq,
    mentions,
    created_at: 1000 + seq * 10,
  };
}

function boxesOverlap(a: SwarmLayoutBox, b: SwarmLayoutBox): boolean {
  return (
    a.x < b.x + b.width &&
    a.x + a.width > b.x &&
    a.y < b.y + b.height &&
    a.y + a.height > b.y
  );
}

function assertNoOverlaps(boxes: SwarmLayoutBox[], width: number, height: number) {
  for (let i = 0; i < boxes.length; i += 1) {
    const a = boxes[i];
    expect(a.x).toBeGreaterThanOrEqual(0);
    expect(a.y).toBeGreaterThanOrEqual(0);
    expect(a.x + a.width).toBeLessThanOrEqual(width);
    expect(a.y + a.height).toBeLessThanOrEqual(height);
    for (let j = i + 1; j < boxes.length; j += 1) {
      expect(boxesOverlap(a, boxes[j])).toBe(false);
    }
  }
}

function assertBadgesClearCards(
  badges: { labelX: number; labelY: number }[],
  cards: SwarmLayoutBox[],
  width: number,
  height: number,
) {
  for (const b of badges) {
    const badgeBox: SwarmLayoutBox = {
      x: b.labelX - 9,
      y: b.labelY - 8,
      width: 18,
      height: 15,
    };
    expect(badgeBox.x).toBeGreaterThanOrEqual(0);
    expect(badgeBox.y).toBeGreaterThanOrEqual(0);
    expect(badgeBox.x + badgeBox.width).toBeLessThanOrEqual(width);
    expect(badgeBox.y + badgeBox.height).toBeLessThanOrEqual(height);
    for (const card of cards) {
      expect(boxesOverlap(badgeBox, card)).toBe(false);
    }
  }
}

function pointStrictlyInsideCard(x: number, y: number, card: SwarmLayoutBox): boolean {
  return (
    x > card.x + 1 &&
    x < card.x + card.width - 1 &&
    y > card.y + 1 &&
    y < card.y + card.height - 1
  );
}

function assertPathsAvoidCardInteriors(paths: { d: string }[], cards: SwarmLayoutBox[]) {
  const tokenRe = /([MLCQ])|(-?\d+(?:\.\d+)?)/g;
  for (const { d } of paths) {
    const tokens = [...d.matchAll(tokenRe)].map((m) => m[0]);
    let i = 0;
    let cx = 0;
    let cy = 0;
    while (i < tokens.length) {
      const cmd = tokens[i++];
      if (cmd === 'M') {
        cx = Number(tokens[i++]);
        cy = Number(tokens[i++]);
      } else if (cmd === 'L') {
        const nx = Number(tokens[i++]);
        const ny = Number(tokens[i++]);
        for (let s = 1; s < 10; s += 1) {
          const t = s / 10;
          const px = cx + (nx - cx) * t;
          const py = cy + (ny - cy) * t;
          for (const card of cards) {
            expect(pointStrictlyInsideCard(px, py, card)).toBe(false);
          }
        }
        cx = nx;
        cy = ny;
      } else if (cmd === 'Q') {
        const qx = Number(tokens[i++]);
        const qy = Number(tokens[i++]);
        const nx = Number(tokens[i++]);
        const ny = Number(tokens[i++]);
        for (let s = 1; s < 10; s += 1) {
          const t = s / 10;
          const mt = 1 - t;
          const px = mt * mt * cx + 2 * mt * t * qx + t * t * nx;
          const py = mt * mt * cy + 2 * mt * t * qy + t * t * ny;
          for (const card of cards) {
            expect(pointStrictlyInsideCard(px, py, card)).toBe(false);
          }
        }
        cx = nx;
        cy = ny;
      } else if (cmd === 'C') {
        const x1 = Number(tokens[i++]);
        const y1 = Number(tokens[i++]);
        const x2 = Number(tokens[i++]);
        const y2 = Number(tokens[i++]);
        const nx = Number(tokens[i++]);
        const ny = Number(tokens[i++]);
        for (let s = 1; s < 10; s += 1) {
          const t = s / 10;
          const mt = 1 - t;
          const px =
            mt * mt * mt * cx +
            3 * mt * mt * t * x1 +
            3 * mt * t * t * x2 +
            t * t * t * nx;
          const py =
            mt * mt * mt * cy +
            3 * mt * mt * t * y1 +
            3 * mt * t * t * y2 +
            t * t * t * ny;
          for (const card of cards) {
            expect(pointStrictlyInsideCard(px, py, card)).toBe(false);
          }
        }
        cx = nx;
        cy = ny;
      }
    }
  }
}

describe('computeSwarmLayout', () => {
  it('places coordinator centered at top and flows waves top-to-bottom in portrait 2-column rows', () => {
    const nodes = [
      mkNode('api', [], 0, 'done'),
      mkNode('ui', [], 1, 'coding'),
      mkNode('tests', ['api', 'ui'], 2, 'queued'),
    ];
    const layout = computeSwarmLayout(nodes);

    expect(layout.width).toBeLessThanOrEqual(420);
    expect(layout.width).toBe(CANVAS_WIDTH);
    expect(layout.positions.api.wave).toBe(1);
    expect(layout.positions.ui.wave).toBe(1);
    expect(layout.positions.tests.wave).toBe(2);

    // Wave 1 sits below Coordinator in a single 2-card row; Wave 2 sits below Wave 1.
    expect(layout.positions.api.y).toBe(layout.positions.ui.y);
    expect(layout.positions.api.y).toBeGreaterThan(layout.coordinator.y + layout.coordinator.height);
    expect(layout.positions.ui.x).toBeGreaterThan(layout.positions.api.x + layout.positions.api.width);
    expect(layout.positions.tests.y).toBeGreaterThan(layout.positions.api.y + layout.positions.api.height);
    expect(layout.positions.api.width).toBeGreaterThanOrEqual(175);

    const edgeToUi = layout.edges.find((e) => e.id === '__coordinator__->ui');
    expect(edgeToUi?.active).toBe(true);
    expect(edgeToUi?.d.startsWith('M ')).toBe(true);
    expect(layout.edges.some((e) => e.id === 'api->tests')).toBe(true);
    expect(layout.edges.some((e) => e.id === 'ui->tests')).toBe(true);

    assertNoOverlaps(
      [layout.coordinator, ...Object.values(layout.positions)],
      layout.width,
      layout.height,
    );
  });

  it('guards against accidental cycles without infinite recursion', () => {
    const cyclic = [mkNode('a', ['b'], 0), mkNode('b', ['a'], 1)];
    const layout = computeSwarmLayout(cyclic);
    expect(layout.orderedKeys).toEqual(['a', 'b']);
    expect(Object.keys(layout.positions).sort()).toEqual(['a', 'b']);
    expect(layout.edges.length).toBe(2);
  });

  it('scales to 10+ and 24 nodes with readable >=175px cards, <=420px portrait width, and zero overlap', () => {
    // 10-node swarm: 7 parallel audits in wave 1, 2 fixers in wave 2, 1 verifier in wave 3.
    const tenNodes = [
      ...Array.from({ length: 7 }, (_, i) => mkNode(`audit-${i + 1}`, [], i, 'coding')),
      mkNode('fix-api', ['audit-1', 'audit-2'], 7, 'queued'),
      mkNode('fix-ui', ['audit-3', 'audit-4'], 8, 'queued'),
      mkNode('verifier', ['fix-api', 'fix-ui'], 9, 'queued'),
    ];
    const layout10 = computeSwarmLayout(tenNodes);
    expect(layout10.compact).toBe(true);
    expect(layout10.width).toBeLessThanOrEqual(420);
    expect(layout10.positions['audit-1'].width).toBe(COMPACT_NODE_WIDTH);
    expect(layout10.positions['audit-1'].width).toBeGreaterThanOrEqual(175);
    expect(layout10.positions['audit-1'].height).toBe(COMPACT_NODE_HEIGHT);

    // Every row has at most 2 cards wide.
    const rowsByNumber = new Map<number, number>();
    for (const pos of Object.values(layout10.positions)) {
      rowsByNumber.set(pos.row, (rowsByNumber.get(pos.row) ?? 0) + 1);
    }
    for (const count of rowsByNumber.values()) {
      expect(count).toBeLessThanOrEqual(2);
    }

    // Wave 2 starts strictly below Wave 1's bottom-most row.
    const maxWave1Bottom = Math.max(
      ...Array.from(
        { length: 7 },
        (_, i) =>
          layout10.positions[`audit-${i + 1}`].y + layout10.positions[`audit-${i + 1}`].height,
      ),
    );
    expect(layout10.positions['fix-api'].y).toBeGreaterThan(maxWave1Bottom);
    expect(layout10.positions.verifier.y).toBeGreaterThan(
      layout10.positions['fix-api'].y + layout10.positions['fix-api'].height,
    );

    assertNoOverlaps(
      [layout10.coordinator, ...Object.values(layout10.positions)],
      layout10.width,
      layout10.height,
    );

    // Stress test: 24 parallel wave-1 nodes.
    const twentyFour = Array.from({ length: 24 }, (_, i) => mkNode(`worker-${i + 1}`, [], i));
    const layout24 = computeSwarmLayout(twentyFour);
    expect(layout24.compact).toBe(true);
    expect(layout24.width).toBeLessThanOrEqual(420);
    expect(Object.keys(layout24.positions)).toHaveLength(24);
    assertNoOverlaps(
      [layout24.coordinator, ...Object.values(layout24.positions)],
      layout24.width,
      layout24.height,
    );
  });

  it('routes @mention interaction edges via outer gutters/gaps with zero card badge overlap and supports Replay slicing', () => {
    const nodes = [
      mkNode('audit-1', [], 0, 'done'),
      mkNode('audit-2', [], 1, 'done'),
      mkNode('audit-3', [], 2, 'done'),
      mkNode('audit-4', [], 3, 'done'),
      mkNode('audit-5', [], 4, 'done'),
      mkNode('audit-6', [], 5, 'done'),
      mkNode('audit-7', [], 6, 'done'),
      mkNode('fix-scripts', ['audit-1'], 7, 'coding'),
      mkNode('fix-ui', ['audit-2'], 8, 'coding'),
      mkNode('verifier', ['fix-scripts', 'fix-ui'], 9, 'verifying'),
    ];

    const messages: SwarmMessage[] = [
      // #1: coordinator broadcasts to @audit sharded group (expands to audit-1..audit-7)
      mkMsg(1, 'coordinator', 'all', '@audit start read-only scan', ['audit']),
      // #2: audit-1 reports to @verifier (non-adjacent multi-row jump -> outer gutter!)
      mkMsg(2, 'audit-1', 'verifier', '@verifier scan clean', ['verifier']),
      // #3: audit-1 sends a second report to @verifier (count -> 2)
      mkMsg(3, 'audit-1', 'verifier', '@verifier attached checksums', ['verifier']),
      // #4: verifier asks @fix-scripts to patch (parsed from body when mentions omitted)
      mkMsg(4, 'verifier', 'fix-scripts', '@fix-scripts patch timeout handling'),
      // #5: fix-scripts replies back to @verifier (bidirectional curve)
      mkMsg(5, 'fix-scripts', 'verifier', '@verifier patched and tested', ['verifier']),
      // #6: audit-1 pings side-by-side peer @audit-2
      mkMsg(6, 'audit-1', 'audit-2', '@audit-2 cross-check findings', ['audit-2']),
      // #7: audit-2 replies to @audit-1 (bidirectional same-row pair)
      mkMsg(7, 'audit-2', 'audit-1', '@audit-1 confirmed', ['audit-1']),
      // #8: cross-column multi-row jump (audit-2 right -> fix-scripts left)
      mkMsg(8, 'audit-2', 'fix-scripts', '@fix-scripts check cross-column jump', ['fix-scripts']),
    ];

    const live = computeSwarmLayout(nodes, messages);
    expect(live.maxMessageSeq).toBe(8);
    expect(live.activeMessageSeq).toBe(8);

    const allCards = [live.coordinator, ...Object.values(live.positions)];
    assertNoOverlaps(allCards, live.width, live.height);
    assertBadgesClearCards(live.interactionEdges, allCards, live.width, live.height);
    assertPathsAvoidCardInteriors(live.edges, allCards);
    assertPathsAvoidCardInteriors(live.interactionEdges, allCards);

    const coordToAudit1 = live.interactionEdges.find((e) => e.id === '__coordinator__->audit-1');
    const coordToAudit7 = live.interactionEdges.find((e) => e.id === '__coordinator__->audit-7');
    expect(coordToAudit1?.count).toBe(1);
    expect(coordToAudit7?.count).toBe(1);
    // Multi-row jump uses outer gutter x near 11 or width - 11.
    expect(
      coordToAudit7 && (coordToAudit7.labelX <= 15 || coordToAudit7.labelX >= live.width - 15),
    ).toBe(true);

    const audit1ToVerifier = live.interactionEdges.find((e) => e.id === 'audit-1->verifier');
    expect(audit1ToVerifier?.count).toBe(2);
    expect(audit1ToVerifier?.lastSeq).toBe(3);
    expect(audit1ToVerifier?.active).toBe(false);
    expect(audit1ToVerifier?.labelX).toBeLessThanOrEqual(15);

    const verifierToFix = live.interactionEdges.find((e) => e.id === 'verifier->fix-scripts');
    const fixToVerifier = live.interactionEdges.find((e) => e.id === 'fix-scripts->verifier');
    expect(verifierToFix?.count).toBe(1);
    expect(fixToVerifier?.count).toBe(1);
    expect(verifierToFix?.d).not.toBe(fixToVerifier?.d);
    expect(
      verifierToFix?.labelX !== fixToVerifier?.labelX ||
        verifierToFix?.labelY !== fixToVerifier?.labelY,
    ).toBe(true);

    const sameRowA = live.interactionEdges.find((e) => e.id === 'audit-1->audit-2');
    const sameRowB = live.interactionEdges.find((e) => e.id === 'audit-2->audit-1');
    expect(sameRowA?.active).toBe(false);
    expect(sameRowB?.active).toBe(false);
    expect(sameRowA?.labelY).not.toBe(sameRowB?.labelY);
    expect(
      live.interactionEdges.find((e) => e.id === 'audit-2->fix-scripts')?.active,
    ).toBe(true);

    // Replay at maxSeq = 2: only posts #1 and #2 counted; #2 edge is active.
    const replay2 = computeSwarmLayout(nodes, messages, 2);
    expect(replay2.maxMessageSeq).toBe(8);
    expect(replay2.activeMessageSeq).toBe(2);
    expect(replay2.interactionEdges.find((e) => e.id === 'audit-1->verifier')?.count).toBe(1);
    expect(replay2.interactionEdges.find((e) => e.id === 'audit-1->verifier')?.active).toBe(true);
    expect(replay2.interactionEdges.find((e) => e.id === 'verifier->fix-scripts')).toBeUndefined();

    // Replay at maxSeq = 0: empty interaction graph, maxMessageSeq preserved.
    const replay0 = computeSwarmLayout(nodes, messages, 0);
    expect(replay0.maxMessageSeq).toBe(8);
    expect(replay0.activeMessageSeq).toBeNull();
    expect(replay0.interactionEdges).toHaveLength(0);
  });
});

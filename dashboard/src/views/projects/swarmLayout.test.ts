import { describe, expect, it } from 'bun:test';
import type { SwarmNode } from '../../api/swarm';
import { computeSwarmLayout } from './swarmLayout';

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

describe('computeSwarmLayout', () => {
  it('places parallel wave 1 nodes from coordinator and advances dependent waves to the right', () => {
    const nodes = [
      mkNode('api', [], 0, 'done'),
      mkNode('ui', [], 1, 'coding'),
      mkNode('tests', ['api', 'ui'], 2, 'queued'),
    ];
    const layout = computeSwarmLayout(nodes);

    expect(layout.positions.api.wave).toBe(1);
    expect(layout.positions.ui.wave).toBe(1);
    expect(layout.positions.tests.wave).toBe(2);

    expect(layout.positions.api.x).toBe(layout.positions.ui.x);
    expect(layout.positions.api.x).toBeGreaterThan(layout.coordinator.x + layout.coordinator.width);
    expect(layout.positions.tests.x).toBeGreaterThan(layout.positions.api.x);
    expect(layout.positions.ui.y).toBeGreaterThan(layout.positions.api.y);

    const edgeToUi = layout.edges.find((e) => e.id === '__coordinator__->ui');
    expect(edgeToUi?.active).toBe(true);
    expect(edgeToUi?.d.startsWith('M ')).toBe(true);
    expect(layout.edges.some((e) => e.id === 'api->tests')).toBe(true);
    expect(layout.edges.some((e) => e.id === 'ui->tests')).toBe(true);
  });

  it('guards against accidental cycles without infinite recursion', () => {
    const cyclic = [mkNode('a', ['b'], 0), mkNode('b', ['a'], 1)];
    const layout = computeSwarmLayout(cyclic);
    expect(layout.orderedKeys).toEqual(['a', 'b']);
    expect(Object.keys(layout.positions).sort()).toEqual(['a', 'b']);
    expect(layout.edges.length).toBe(2);
  });
});

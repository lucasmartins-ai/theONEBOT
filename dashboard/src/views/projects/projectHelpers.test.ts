import { describe, expect, it } from 'bun:test';
import type { SwarmListItem } from '../../api/swarm';
import { isSettled, repeatsSummary, stoppedReasonKey, swarmNeedsYou, swarmReadyCount } from './projectHelpers';

describe('repeatsSummary', () => {
  const summary = 'Network audit clean:\n no conflicts.';

  it('matches the same text behind handles and a status tag', () => {
    expect(repeatsSummary('Network audit clean: no conflicts.', summary)).toBe(true);
    expect(repeatsSummary('@verifier @coordinator [done] Network audit clean: no conflicts.', summary)).toBe(true);
  });

  it('keeps a message whose bracket is an instruction, not a finished tag', () => {
    expect(repeatsSummary('@coordinator [concluído] Network audit clean: no conflicts.', summary)).toBe(true);
    expect(repeatsSummary('[do not merge] Network audit clean: no conflicts.', summary)).toBe(false);
    expect(repeatsSummary('[Não faça merge] Network audit clean: no conflicts.', summary)).toBe(false);
  });

  it('keeps a message that says anything more, and everything when there is no summary', () => {
    expect(repeatsSummary('Network audit clean: no conflicts. Please merge.', summary)).toBe(false);
    expect(repeatsSummary('', summary)).toBe(false);
    expect(repeatsSummary('', '')).toBe(false);
    expect(repeatsSummary('anything', null)).toBe(false);
  });
});

describe('stoppedReasonKey', () => {
  const item = {
    kind: 'unblock_swarm',
    swarm_id: 'swm_1',
    node_key: 'disk',
    evidence: ['swarm:swm_1', 'node:disk:blocked'],
  };
  const withState = (member_state: string) =>
    [{ swarm_id: 'swm_1', nodes: [{ node_key: 'disk', member_state }] }] as unknown as SwarmListItem[];

  it('says quota when the member is paused by it', () => {
    expect(stoppedReasonKey(item, withState('paused_quota'))).toBe('radarWorkerNoQuota');
  });

  it('falls back to the stage the daemon sent', () => {
    expect(stoppedReasonKey(item, [])).toBe('radarWorkerBlocked');
    expect(stoppedReasonKey({ ...item, evidence: ['node:disk:failed'] }, withState('waiting'))).toBe(
      'radarWorkerFailed',
    );
  });

  it('leaves every other suggestion alone', () => {
    expect(stoppedReasonKey({ ...item, kind: 'review_merge' }, [])).toBeNull();
    expect(stoppedReasonKey({ ...item, node_key: null }, [])).toBeNull();
    expect(stoppedReasonKey({ ...item, evidence: [] }, [])).toBeNull();
  });
});

describe('isSettled', () => {
  const swarm = (status: string, node: Record<string, string>) =>
    [{ swarm_id: 'swm_1', status, nodes: [{ node_key: 'disk', ...node }] }] as unknown as SwarmListItem[];
  const unblock = { kind: 'unblock_swarm', swarm_id: 'swm_1', node_key: 'disk' };
  const merge = { ...unblock, kind: 'review_merge' };

  it('keeps a suggestion while the worker is still stopped or waiting for its merge', () => {
    expect(isSettled(unblock, swarm('RUNNING', { stage: 'blocked', member_state: 'waiting' }))).toBe(false);
    expect(isSettled(unblock, swarm('RUNNING', { stage: 'queued', member_state: 'paused_quota' }))).toBe(false);
    expect(isSettled(merge, swarm('RUNNING', { stage: 'awaiting_merge', member_state: 'waiting' }))).toBe(false);
  });

  it('drops it once the live Swarm moved on', () => {
    expect(isSettled(unblock, swarm('RUNNING', { stage: 'coding', member_state: 'working' }))).toBe(true);
    expect(isSettled(merge, swarm('RUNNING', { stage: 'done', member_state: 'done' }))).toBe(true);
    expect(isSettled(unblock, swarm('CANCELLED', { stage: 'blocked', member_state: 'waiting' }))).toBe(true);
  });

  it('follows the Swarm itself when the suggestion is about its plan', () => {
    const plan = { ...unblock, node_key: null };
    expect(isSettled(plan, swarm('AWAITING_PLAN', { stage: 'queued' }))).toBe(false);
    expect(isSettled(plan, swarm('RUNNING', { stage: 'coding' }))).toBe(true);
  });

  it('keeps what it cannot check, and every other kind', () => {
    expect(isSettled(unblock, [])).toBe(false);
    expect(isSettled({ ...unblock, node_key: 'other' }, swarm('RUNNING', { stage: 'coding' }))).toBe(false);
    expect(isSettled({ ...unblock, kind: 'fix_failure' }, swarm('DONE', { stage: 'done' }))).toBe(false);
  });
});

describe('swarmReadyCount', () => {
  const nodes = [
    { stage: 'done', member_state: 'done' },
    { stage: 'done', member_state: 'waiting' },
    { stage: 'done', member_state: 'killed' },
  ];
  const swarm = (status: string, withNodes = true) =>
    ({ status, nodes: withNodes ? nodes : undefined, node_counts: { done: 3 } }) as unknown as SwarmListItem;

  it('counts who is ready, not every stage marked done', () => {
    expect(swarmReadyCount(swarm('RUNNING'))).toBe(1);
    expect(swarmReadyCount(swarm('DONE'))).toBe(2);
    expect(swarmReadyCount(swarm('RUNNING', false))).toBe(3);
  });
});

describe('swarmNeedsYou', () => {
  const swarm = (status: string, node?: Record<string, string>) =>
    ({
      status,
      nodes: node && [{ node_key: 'disk', ...node }],
      node_counts: { awaiting_merge: 0, blocked: 0, failed: 0 },
    }) as unknown as SwarmListItem;

  it('counts a worker out of quota, whatever stage it stopped in', () => {
    expect(swarmNeedsYou(swarm('RUNNING', { stage: 'coding', member_state: 'paused_quota' }))).toBe(true);
    expect(swarmNeedsYou(swarm('RUNNING', { stage: 'coding', member_state: 'working' }))).toBe(false);
  });

  it('ignores removed workers and finished Swarms', () => {
    expect(swarmNeedsYou(swarm('RUNNING', { stage: 'failed', member_state: 'killed' }))).toBe(false);
    expect(swarmNeedsYou(swarm('DONE', { stage: 'blocked', member_state: 'waiting' }))).toBe(false);
    expect(swarmNeedsYou(swarm('AWAITING_PLAN'))).toBe(true);
  });
});

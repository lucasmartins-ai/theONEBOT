import { afterEach, beforeEach, describe, expect, it, mock } from 'bun:test';
import { swarmApi, type SwarmSnapshot } from '../api/swarm';
import {
  flushPendingSwarmUpdates,
  resetSwarmStoreForTest,
  swarmStore,
} from './swarmStore';

function makeSnapshot(): SwarmSnapshot {
  return {
    swarm: {
      swarm_id: 'swm_test',
      project_id: 'proj_demo',
      root_task_id: 'tsk_root',
      title: 'Test Swarm',
      goal: 'Implement A and B',
      autonomy_mode: 'assisted',
      status: 'RUNNING',
      max_concurrency: 2,
      created_at: 1000,
      updated_at: 1000,
    },
    nodes: [
      {
        swarm_id: 'swm_test',
        task_id: 'tsk_a',
        node_key: 'node_a',
        role: 'coder',
        fellow: 'sage',
        title: 'API worker',
        objective: 'Build API',
        owned_paths: ['src/api'],
        depends_on: [],
        preferred_source: 'claude',
        stage: 'coding',
        summary_md: null,
        sort_order: 0,
        created_at: 1000,
        updated_at: 1000,
      },
      {
        swarm_id: 'swm_test',
        task_id: 'tsk_b',
        node_key: 'node_b',
        role: 'coder',
        fellow: 'wren',
        title: 'UI worker',
        objective: 'Build UI',
        owned_paths: ['src/ui'],
        depends_on: [],
        preferred_source: 'codex',
        stage: 'awaiting_merge',
        summary_md: 'Ready to merge',
        sort_order: 1,
        created_at: 1000,
        updated_at: 1000,
      },
    ],
    messages: [],
    overlaps: [],
    attention: [
      {
        kind: 'awaiting_merge',
        swarm_id: 'swm_test',
        node_key: 'node_b',
        task_id: 'tsk_b',
        approval_id: 'apr_b',
        title: 'UI worker',
        detail: 'Ready to merge',
      },
    ],
  };
}

describe('swarmStore', () => {
  const origGetSwarm = swarmApi.getSwarm;
  const origListAllSwarms = swarmApi.listAllSwarms;
  const origSteerNode = swarmApi.steerNode;
  const origApprovePlan = swarmApi.approvePlan;

  beforeEach(() => {
    resetSwarmStoreForTest();
  });

  afterEach(() => {
    swarmApi.getSwarm = origGetSwarm;
    swarmApi.listAllSwarms = origListAllSwarms;
    swarmApi.steerNode = origSteerNode;
    swarmApi.approvePlan = origApprovePlan;
  });

  it('coalesces rapid partial frames and isolates node slice references', async () => {
    const snap = makeSnapshot();
    swarmApi.getSwarm = mock(async () => snap);
    await swarmStore.loadSwarm('swm_test');

    const beforeNodeB = swarmStore.getState().nodesByComposite['swm_test::node_b'];
    const beforeLiveB = swarmStore.getState().liveByTask['tsk_b'];
    let notifications = 0;
    const unsub = swarmStore.subscribe(() => {
      notifications += 1;
    });

    swarmStore.onLiveFrame({
      event_type: 'ASSISTANT_PARTIAL',
      task_id: 'tsk_a',
      thread_id: null,
      swarm_id: 'swm_test',
      node_key: 'node_a',
      source: 'claude',
      text: 'chunk 1 ',
      done: false,
    });
    swarmStore.onLiveFrame({
      event_type: 'ASSISTANT_PARTIAL',
      task_id: 'tsk_a',
      thread_id: null,
      swarm_id: 'swm_test',
      node_key: 'node_a',
      source: 'claude',
      text: 'chunk 1 chunk 2',
      done: false,
    });
    swarmStore.onLedgerEvent({
      seq_id: 10,
      task_id: 'tsk_a',
      event_type: 'SWARM_STAGE',
      payload: {
        swarm_id: 'swm_test',
        node_key: 'node_a',
        task_id: 'tsk_a',
        stage: 'verifying',
      },
      tokens_in: 0,
      tokens_out: 0,
      created_at: 1001,
    });

    flushPendingSwarmUpdates();
    unsub();

    // All three updates flushed in a single coalesced notification.
    expect(notifications).toBe(1);
    expect(swarmStore.getState().liveByTask['tsk_a']?.turn?.text).toBe('chunk 1 chunk 2');
    expect(swarmStore.getState().nodesByComposite['swm_test::node_a']?.stage).toBe('verifying');
    // Unrelated node B slice references are untouched.
    expect(swarmStore.getState().nodesByComposite['swm_test::node_b']).toBe(beforeNodeB);
    expect(swarmStore.getState().liveByTask['tsk_b']).toBe(beforeLiveB);
    expect(swarmStore.getState().attentionByProject['proj_demo']?.length).toBe(1);
  });

  it('rolls back optimistic steer and plan approval on API error', async () => {
    const snap = makeSnapshot();
    snap.swarm.status = 'AWAITING_PLAN';
    swarmApi.getSwarm = mock(async () => snap);
    await swarmStore.loadSwarm('swm_test');

    swarmApi.steerNode = mock(async () => {
      throw new Error('network down');
    });

    await expect(swarmStore.steerNode('swm_test', 'node_a', 'fix edge case')).rejects.toThrow(
      'network down',
    );
    expect(swarmStore.getState().messagesBySwarm['swm_test']).toHaveLength(0);
    expect(swarmStore.getState().errorsBySwarm['swm_test']).toBe('network down');

    swarmApi.approvePlan = mock(async () => {
      throw new Error('cycle detected');
    });
    await expect(swarmStore.approvePlan('swm_test')).rejects.toThrow('cycle detected');
    expect(swarmStore.getState().swarmMeta['swm_test']?.status).toBe('AWAITING_PLAN');
  });

  it('hydrates allSwarms, project grouping, and global attention from loadAllSwarms', async () => {
    swarmApi.listAllSwarms = mock(async () => ({
      swarms: [
        {
          swarm_id: 'swm_plan',
          project_id: 'proj_a',
          root_task_id: 'tsk_pa',
          title: 'Plan Pending',
          goal: 'Plan auth',
          autonomy_mode: 'assisted',
          status: 'AWAITING_PLAN',
          max_concurrency: 2,
          created_at: 2000,
          updated_at: 2000,
          node_counts: {
            total: 1,
            queued: 1,
            coding: 0,
            verifying: 0,
            reviewing: 0,
            awaiting_merge: 0,
            done: 0,
            failed: 0,
            blocked: 0,
          },
          nodes: [
            {
              node_key: 'auth',
              task_id: 'tsk_auth',
              fellow: 'sage',
              title: 'Auth worker',
              stage: 'queued',
              preferred_source: 'claude',
              updated_at: 2000,
            },
          ],
        },
        {
          swarm_id: 'swm_run',
          project_id: 'proj_b',
          root_task_id: 'tsk_pb',
          title: 'Active Swarm',
          goal: 'Build feature',
          autonomy_mode: 'auto',
          status: 'RUNNING',
          max_concurrency: 2,
          created_at: 3000,
          updated_at: 3000,
          node_counts: {
            total: 1,
            queued: 0,
            coding: 0,
            verifying: 0,
            reviewing: 0,
            awaiting_merge: 1,
            done: 0,
            failed: 0,
            blocked: 0,
          },
          nodes: [
            {
              node_key: 'ui',
              task_id: 'tsk_ui',
              fellow: 'wren',
              title: 'UI merge ready',
              stage: 'awaiting_merge',
              preferred_source: 'codex',
              updated_at: 3000,
            },
          ],
        },
      ],
    }));

    await swarmStore.loadAllSwarms();
    const st = swarmStore.getState();
    expect(st.allSwarms.map((s) => s.swarm_id)).toEqual(['swm_run', 'swm_plan']);
    expect(st.swarmsByProject['proj_a']?.length).toBe(1);
    expect(st.swarmsByProject['proj_b']?.length).toBe(1);
    expect(st.globalAttention.map((a) => `${a.kind}:${a.swarm_id}`)).toEqual([
      'awaiting_merge:swm_run',
      'awaiting_plan:swm_plan',
    ]);

    // Clears resolved cached blockers when newer global list shows coding stage,
    // and preserves older per-project entries already loaded via loadProjectSwarms.
    const olderProjASwarm = {
      ...st.allSwarms[1],
      swarm_id: 'swm_old_a',
      title: 'Older A',
      updated_at: 500,
    };
    swarmApi.listProjectSwarms = mock(async () => ({ swarms: [st.allSwarms[1], olderProjASwarm] }));
    await swarmStore.loadProjectSwarms('proj_a');
    swarmApi.listAllSwarms = mock(async () => ({
      swarms: [
        {
          ...st.allSwarms[0],
          node_counts: { ...st.allSwarms[0].node_counts, awaiting_merge: 0, coding: 1 },
          nodes: [{ ...st.allSwarms[0].nodes![0], stage: 'coding' }],
          updated_at: 3010,
        },
      ],
    }));
    await swarmStore.loadAllSwarms();
    const st2 = swarmStore.getState();
    expect(st2.swarmsByProject['proj_a']?.map((s) => s.swarm_id)).toEqual(['swm_plan', 'swm_old_a']);
    expect(st2.globalAttention.some((a) => a.swarm_id === 'swm_run')).toBe(false);

    // Ignores stale out-of-order swarm updates with older updated_at.
    swarmApi.listAllSwarms = mock(async () => ({
      swarms: [{ ...st2.allSwarms[0], status: 'FAILED', updated_at: 2999 }],
    }));
    await swarmStore.loadAllSwarms();
    expect(swarmStore.getState().allSwarms[0]?.status).toBe('RUNNING');
  });
});

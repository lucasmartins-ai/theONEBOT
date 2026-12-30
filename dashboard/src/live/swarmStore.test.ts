import { afterEach, beforeEach, describe, expect, it, mock } from 'bun:test';
import { swarmApi, type SwarmNode, type SwarmSnapshot } from '../api/swarm';
import {
  effectiveMemberKind,
  effectiveMemberState,
  effectiveWorkspaceMode,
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
  const origListProjectSwarms = swarmApi.listProjectSwarms;
  const origSteerNode = swarmApi.steerNode;
  const origApprovePlan = swarmApi.approvePlan;
  const origPostBoardMessage = swarmApi.postBoardMessage;
  const origRecruitWorkers = swarmApi.recruitWorkers;
  const origSwitchNodeModel = swarmApi.switchNodeModel;
  const origKillNode = swarmApi.killNode;

  beforeEach(() => {
    resetSwarmStoreForTest();
  });

  afterEach(() => {
    swarmApi.getSwarm = origGetSwarm;
    swarmApi.listAllSwarms = origListAllSwarms;
    swarmApi.listProjectSwarms = origListProjectSwarms;
    swarmApi.steerNode = origSteerNode;
    swarmApi.approvePlan = origApprovePlan;
    swarmApi.postBoardMessage = origPostBoardMessage;
    swarmApi.recruitWorkers = origRecruitWorkers;
    swarmApi.switchNodeModel = origSwitchNodeModel;
    swarmApi.killNode = origKillNode;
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

  it('derives effectiveMemberState, effectiveWorkspaceMode, and effectiveMemberKind for v2 and legacy nodes', () => {
    const base: SwarmNode = makeSnapshot().nodes[0];

    // Legacy row (no v2 fields) defaults to worktree/worker and derives state from stage.
    expect(effectiveWorkspaceMode(base)).toBe('worktree');
    expect(effectiveMemberKind(base)).toBe('worker');
    expect(effectiveMemberState({ ...base, stage: 'coding' })).toBe('working');
    expect(effectiveMemberState({ ...base, stage: 'done' })).toBe('done');
    expect(effectiveMemberState({ ...base, stage: 'queued' })).toBe('waiting');

    // Explicit v2 fields take precedence.
    expect(effectiveWorkspaceMode({ ...base, workspace_mode: 'inherit' })).toBe('inherit');
    expect(effectiveMemberKind({ ...base, member_kind: 'verifier' })).toBe('verifier');
    expect(effectiveMemberState({ ...base, member_state: 'paused_quota', stage: 'blocked' })).toBe(
      'paused_quota',
    );
    expect(effectiveMemberState({ ...base, member_state: 'killed', stage: 'failed' })).toBe(
      'killed',
    );
    expect(effectiveMemberState({ ...base, member_state: 'waiting', stage: 'queued' })).toBe(
      'waiting',
    );
    // Active execution stage overrides stale default 'waiting' from migrated rows.
    expect(effectiveMemberState({ ...base, member_state: 'waiting', stage: 'verifying' })).toBe(
      'working',
    );
  });

  it('optimistically posts board messages and rolls back on failure', async () => {
    const snap = makeSnapshot();
    swarmApi.getSwarm = mock(async () => snap);
    await swarmStore.loadSwarm('swm_test');

    let resolvePost!: (s: SwarmSnapshot) => void;
    swarmApi.postBoardMessage = mock(
      () =>
        new Promise<SwarmSnapshot>((res) => {
          resolvePost = res;
        }),
    );

    const pending = swarmStore.postBoardMessage('swm_test', {
      body: '@coordinator check @node_a status',
      kind: 'steer',
    });

    // Optimistic message immediately visible with seq & parsed mentions.
    const optMsgs = swarmStore.getState().messagesBySwarm['swm_test'] ?? [];
    expect(optMsgs).toHaveLength(1);
    expect(optMsgs[0].seq).toBe(1);
    expect(optMsgs[0].mentions).toEqual(['coordinator', 'node_a']);

    const confirmed: SwarmSnapshot = {
      ...snap,
      swarm: { ...snap.swarm, updated_at: 1005 },
      messages: [
        {
          msg_id: 'msg_1',
          swarm_id: 'swm_test',
          from_node: 'user',
          to_node: 'all',
          kind: 'steer',
          body: '@coordinator check @node_a status',
          seq: 1,
          mentions: ['coordinator', 'node_a'],
          created_at: 1005,
        },
      ],
    };
    resolvePost(confirmed);
    await pending;
    expect(swarmStore.getState().messagesBySwarm['swm_test']?.[0]?.msg_id).toBe('msg_1');

    // Error rollback removes optimistic post and preserves earlier messages.
    swarmApi.postBoardMessage = mock(async () => {
      throw new Error('board offline');
    });
    await expect(
      swarmStore.postBoardMessage('swm_test', { body: '@all retry' }),
    ).rejects.toThrow('board offline');
    expect(swarmStore.getState().messagesBySwarm['swm_test']).toHaveLength(1);
    expect(swarmStore.getState().errorsBySwarm['swm_test']).toBe('board offline');
  });

  it('recruits sharded workers optimistically, applies server snapshot, and rolls back on failure', async () => {
    const snap = makeSnapshot();
    swarmApi.getSwarm = mock(async () => snap);
    await swarmStore.loadSwarm('swm_test');

    let resolveRecruit!: (s: SwarmSnapshot) => void;
    swarmApi.recruitWorkers = mock(
      () =>
        new Promise<SwarmSnapshot>((res) => {
          resolveRecruit = res;
        }),
    );

    const pending = swarmStore.recruitWorkers('swm_test', {
      name: 'audit',
      title: 'Audit',
      brief: 'Inspect modules',
      tasks: ['Check auth', 'Check storage'],
      workspace_mode: 'inherit',
      member_kind: 'worker',
    });

    // Optimistic sharded workers audit-1 and audit-2 appear right away.
    expect(swarmStore.getState().nodeKeysBySwarm['swm_test']).toEqual([
      'node_a',
      'node_b',
      'audit-1',
      'audit-2',
    ]);
    expect(
      swarmStore.getState().nodesByComposite['swm_test::audit-1']?.workspace_mode,
    ).toBe('inherit');

    const addedNodes: SwarmNode[] = [
      {
        ...snap.nodes[0],
        task_id: 'tsk_audit_1',
        node_key: 'audit-1',
        title: 'Audit #1',
        objective: 'Check auth',
        workspace_mode: 'inherit',
        member_kind: 'worker',
        member_state: 'waiting',
        stage: 'queued',
        sort_order: 2,
      },
      {
        ...snap.nodes[0],
        task_id: 'tsk_audit_2',
        node_key: 'audit-2',
        title: 'Audit #2',
        objective: 'Check storage',
        workspace_mode: 'inherit',
        member_kind: 'worker',
        member_state: 'waiting',
        stage: 'queued',
        sort_order: 3,
      },
    ];
    resolveRecruit({
      ...snap,
      swarm: { ...snap.swarm, updated_at: 1010 },
      nodes: [...snap.nodes, ...addedNodes],
    });
    await pending;
    expect(swarmStore.getState().nodesByComposite['swm_test::audit-2']?.task_id).toBe(
      'tsk_audit_2',
    );

    // Error rollback removes failed optimistic recruitment cleanly.
    swarmApi.recruitWorkers = mock(async () => {
      throw new Error('max 24 workers reached');
    });
    await expect(
      swarmStore.recruitWorkers('swm_test', {
        name: 'extra',
        brief: 'Too many',
        workspace_mode: 'inherit',
      }),
    ).rejects.toThrow('max 24 workers reached');
    expect(swarmStore.getState().nodeKeysBySwarm['swm_test']).not.toContain('extra');
    expect(swarmStore.getState().nodesByComposite['swm_test::extra']).toBeUndefined();
    expect(swarmStore.getState().errorsBySwarm['swm_test']).toBe('max 24 workers reached');
  });

  it('switches node provider/model and kills nodes with optimistic updates and error rollback', async () => {
    const snap = makeSnapshot();
    snap.nodes[0] = {
      ...snap.nodes[0],
      stage: 'blocked',
      member_state: 'paused_quota',
      workspace_mode: 'inherit',
      member_kind: 'worker',
    };
    swarmApi.getSwarm = mock(async () => snap);
    await swarmStore.loadSwarm('swm_test');

    let resolveSwitch!: (s: SwarmSnapshot) => void;
    swarmApi.switchNodeModel = mock(
      () =>
        new Promise<SwarmSnapshot>((res) => {
          resolveSwitch = res;
        }),
    );

    const switchPending = swarmStore.switchNodeModel('swm_test', 'node_a', {
      preferred_source: 'codex',
      model_override: 'gpt-5',
      wake: true,
    });

    const optNode = swarmStore.getState().nodesByComposite['swm_test::node_a'];
    expect(optNode?.preferred_source).toBe('codex');
    expect(optNode?.model_override).toBe('gpt-5');
    expect(optNode?.member_state).toBe('working');

    resolveSwitch({
      ...snap,
      swarm: { ...snap.swarm, updated_at: 1020 },
      nodes: [
        {
          ...snap.nodes[0],
          preferred_source: 'codex',
          model_override: 'gpt-5',
          member_state: 'working',
          stage: 'coding',
          updated_at: 1020,
        },
        snap.nodes[1],
      ],
    });
    await switchPending;
    expect(swarmStore.getState().nodesByComposite['swm_test::node_a']?.stage).toBe('coding');

    // Rollback on switchNodeModel failure.
    swarmApi.switchNodeModel = mock(async () => {
      throw new Error('slot unavailable');
    });
    await expect(
      swarmStore.switchNodeModel('swm_test', 'node_a', { preferred_source: 'grok' }),
    ).rejects.toThrow('slot unavailable');
    expect(swarmStore.getState().nodesByComposite['swm_test::node_a']?.preferred_source).toBe(
      'codex',
    );
    expect(swarmStore.getState().errorsBySwarm['swm_test']).toBe('slot unavailable');

    // Kill node optimistic + error rollback + commit.
    swarmApi.killNode = mock(async () => {
      throw new Error('cannot retire');
    });
    await expect(swarmStore.killNode('swm_test', 'node_b')).rejects.toThrow('cannot retire');
    expect(swarmStore.getState().nodesByComposite['swm_test::node_b']?.member_state).toBeUndefined();

    swarmApi.killNode = mock(async () => ({
      ...snap,
      swarm: { ...snap.swarm, updated_at: 1030 },
      nodes: [
        snap.nodes[0],
        { ...snap.nodes[1], member_state: 'killed', updated_at: 1030 },
      ],
      attention: [],
    }));
    await swarmStore.killNode('swm_test', 'node_b');
    expect(swarmStore.getState().nodesByComposite['swm_test::node_b']?.member_state).toBe('killed');
  });

  it('handles SWARM_MESSAGE and SWARM_MEMBER_ADDED SSE events cleanly', async () => {
    const snap = makeSnapshot();
    const getSwarmMock = mock(async () => ({
      ...snap,
      swarm: { ...snap.swarm, updated_at: 1050 },
    }));
    swarmApi.getSwarm = getSwarmMock;
    swarmApi.listAllSwarms = mock(async () => ({ swarms: [] }));
    await swarmStore.loadSwarm('swm_test');
    getSwarmMock.mockClear();

    // Live SWARM_MESSAGE immediately appends the board post and refreshes snapshot.
    swarmStore.onLedgerEvent({
      seq_id: 20,
      task_id: 'tsk_a',
      event_type: 'SWARM_MESSAGE',
      payload: {
        swarm_id: 'swm_test',
        msg_id: 'msg_sse_1',
        from_node: 'node_a',
        to_node: 'node_b',
        kind: 'handoff',
        body: '@node_b API contract is ready',
        seq: 4,
        mentions: ['node_b'],
        created_at: 1040,
      },
      tokens_in: 0,
      tokens_out: 0,
      created_at: 1040,
    });

    const msgs = swarmStore.getState().messagesBySwarm['swm_test'] ?? [];
    expect(msgs.some((m) => m.msg_id === 'msg_sse_1' && m.seq === 4)).toBe(true);
    expect(getSwarmMock).toHaveBeenCalledTimes(1);

    // Duplicate seq is ignored without double-inserting.
    swarmStore.onLedgerEvent({
      seq_id: 21,
      task_id: 'tsk_a',
      event_type: 'SWARM_MESSAGE',
      replay: true,
      payload: {
        swarm_id: 'swm_test',
        msg_id: 'msg_sse_1_dup',
        from_node: 'node_a',
        to_node: 'node_b',
        kind: 'handoff',
        body: '@node_b API contract is ready',
        seq: 4,
        mentions: ['node_b'],
        created_at: 1040,
      },
      tokens_in: 0,
      tokens_out: 0,
      created_at: 1040,
    });
    expect(
      (swarmStore.getState().messagesBySwarm['swm_test'] ?? []).filter((m) => m.seq === 4),
    ).toHaveLength(1);
    // Replay events do not trigger redundant snapshot fetches.
    expect(getSwarmMock).toHaveBeenCalledTimes(1);

    // Live SWARM_MEMBER_ADDED refreshes the swarm snapshot immediately.
    swarmStore.onLedgerEvent({
      seq_id: 22,
      task_id: 'tsk_root',
      event_type: 'SWARM_MEMBER_ADDED',
      payload: {
        swarm_id: 'swm_test',
        node_key: 'verifier',
      },
      tokens_in: 0,
      tokens_out: 0,
      created_at: 1045,
    });
    expect(getSwarmMock).toHaveBeenCalledTimes(2);

    // SWARM_STAGE carrying member_state updates node state on flush.
    swarmStore.onLedgerEvent({
      seq_id: 23,
      task_id: 'tsk_a',
      event_type: 'SWARM_STAGE',
      replay: true,
      payload: {
        swarm_id: 'swm_test',
        node_key: 'node_a',
        stage: 'blocked',
        member_state: 'paused_quota',
      },
      tokens_in: 0,
      tokens_out: 0,
      created_at: 1046,
    });
    flushPendingSwarmUpdates();
    expect(swarmStore.getState().nodesByComposite['swm_test::node_a']?.member_state).toBe(
      'paused_quota',
    );
  });
});

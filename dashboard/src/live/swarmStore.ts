import { useSyncExternalStore } from 'react';
import {
  api,
  type AssistantPartialFrame,
  type LedgerEvent,
  type LiveSyncFrame,
  type TaskDiff,
  type TurnStep,
} from '../api/client';
import {
  swarmApi,
  type PathOverlapWarning,
  type PlannedNodeInput,
  type SwarmAttentionItem,
  type SwarmListItem,
  type SwarmMessage,
  type SwarmNode,
  type SwarmNodeCounts,
  type SwarmNodeStage,
  type SwarmRecord,
  type SwarmSnapshot,
} from '../api/swarm';
import type { LiveTurn } from './liveTurns';

const EMPTY_SWARMS: readonly SwarmListItem[] = [];
const EMPTY_KEYS: readonly string[] = [];
const EMPTY_NODES: readonly SwarmNode[] = [];
const EMPTY_MESSAGES: readonly SwarmMessage[] = [];
const EMPTY_OVERLAPS: readonly PathOverlapWarning[] = [];
const EMPTY_ATTENTION: readonly SwarmAttentionItem[] = [];
const EMPTY_STEPS: readonly TurnStep[] = [];
const MAX_STEPS = 40;
const COALESCE_WINDOW_MS = 60;
const GLOBAL_REFRESH_COALESCE_MS = 320;

export interface SwarmNodeLiveSlice {
  turn: LiveTurn | null;
  steps: readonly TurnStep[];
}

const EMPTY_NODE_LIVE: SwarmNodeLiveSlice = { turn: null, steps: EMPTY_STEPS };

export interface SwarmDiffSlice {
  diff: TaskDiff | null;
  loading: boolean;
  error: string | null;
}

const EMPTY_DIFF_SLICE: SwarmDiffSlice = { diff: null, loading: false, error: null };

interface SwarmState {
  allSwarms: readonly SwarmListItem[];
  swarmsByProject: Record<string, readonly SwarmListItem[]>;
  swarmMeta: Record<string, SwarmRecord>;
  nodeKeysBySwarm: Record<string, readonly string[]>;
  nodesBySwarm: Record<string, readonly SwarmNode[]>;
  nodesByComposite: Record<string, SwarmNode>;
  messagesBySwarm: Record<string, readonly SwarmMessage[]>;
  overlapsBySwarm: Record<string, readonly PathOverlapWarning[]>;
  attentionBySwarm: Record<string, readonly SwarmAttentionItem[]>;
  attentionByProject: Record<string, readonly SwarmAttentionItem[]>;
  globalAttention: readonly SwarmAttentionItem[];
  liveByTask: Record<string, SwarmNodeLiveSlice>;
  diffByTask: Record<string, SwarmDiffSlice>;
  errorsBySwarm: Record<string, string | null>;
}

const compositeKey = (swarmId: string, nodeKey: string) => `${swarmId}::${nodeKey}`;

function nodesForSwarmList(
  swarmId: string,
  nodeKeysBySwarm: Record<string, readonly string[]>,
  nodesByComposite: Record<string, SwarmNode>,
): readonly SwarmNode[] {
  const keys = nodeKeysBySwarm[swarmId] ?? EMPTY_KEYS;
  return keys.map((k) => nodesByComposite[compositeKey(swarmId, k)]).filter(Boolean);
}

function deriveCounts(nodes: readonly SwarmNode[]): SwarmNodeCounts {
  const counts: SwarmNodeCounts = {
    total: nodes.length,
    queued: 0,
    coding: 0,
    verifying: 0,
    reviewing: 0,
    awaiting_merge: 0,
    done: 0,
    failed: 0,
    blocked: 0,
  };
  for (const n of nodes) {
    counts[n.stage] = (counts[n.stage] ?? 0) + 1;
  }
  return counts;
}

function attentionForListItem(s: SwarmListItem, st: SwarmState): SwarmAttentionItem[] {
  if (s.status === 'DONE' || s.status === 'CANCELLED') return [];
  const perSwarm = st.attentionBySwarm[s.swarm_id];
  if (!s.nodes) {
    if (perSwarm && perSwarm.length > 0) return [...perSwarm];
    if (s.status === 'AWAITING_PLAN') {
      return [
        {
          kind: 'awaiting_plan',
          swarm_id: s.swarm_id,
          node_key: null,
          task_id: s.root_task_id,
          approval_id: null,
          title: s.title,
          detail: `${s.node_counts.total} worker(s)`,
        },
      ];
    }
    return [];
  }

  const cachedByKey = new Map<string, SwarmAttentionItem>();
  for (const item of perSwarm ?? EMPTY_ATTENTION) {
    cachedByKey.set(`${item.kind}::${item.node_key ?? ''}`, item);
  }
  const out: SwarmAttentionItem[] = [];
  if (s.status === 'AWAITING_PLAN') {
    const cached = cachedByKey.get('awaiting_plan::');
    out.push(
      cached ?? {
        kind: 'awaiting_plan',
        swarm_id: s.swarm_id,
        node_key: null,
        task_id: s.root_task_id,
        approval_id: null,
        title: s.title,
        detail: `${s.node_counts.total} worker(s)`,
      },
    );
  }
  for (const n of s.nodes) {
    if (n.stage === 'awaiting_merge' || n.stage === 'blocked' || n.stage === 'failed') {
      const kind = n.stage === 'awaiting_merge' ? 'awaiting_merge' : n.stage;
      const cached = cachedByKey.get(`${kind}::${n.node_key}`);
      out.push(
        cached ?? {
          kind,
          swarm_id: s.swarm_id,
          node_key: n.node_key,
          task_id: n.task_id,
          approval_id: null,
          title: n.title,
          detail: s.title,
        },
      );
    }
  }
  return out;
}

function buildProjectAttention(
  projectId: string,
  st: SwarmState,
): readonly SwarmAttentionItem[] {
  const list = st.swarmsByProject[projectId] ?? EMPTY_SWARMS;
  const items: SwarmAttentionItem[] = [];
  for (const s of list) {
    items.push(...attentionForListItem(s, st));
  }
  return items.length === 0 ? EMPTY_ATTENTION : items;
}

function buildGlobalAttention(st: SwarmState): readonly SwarmAttentionItem[] {
  const items: SwarmAttentionItem[] = [];
  for (const s of st.allSwarms) {
    items.push(...attentionForListItem(s, st));
  }
  return items.length === 0 ? EMPTY_ATTENTION : items;
}

function deriveSwarmAttentionFromSlice(
  swarm: SwarmRecord,
  nodes: readonly SwarmNode[],
  messages: readonly SwarmMessage[],
): readonly SwarmAttentionItem[] {
  const items: SwarmAttentionItem[] = [];
  if (swarm.status === 'AWAITING_PLAN') {
    items.push({
      kind: 'awaiting_plan',
      swarm_id: swarm.swarm_id,
      node_key: null,
      task_id: swarm.root_task_id,
      approval_id: null,
      title: swarm.title,
      detail: `${nodes.length} worker(s)`,
    });
  }
  for (const n of nodes) {
    if (n.stage === 'awaiting_merge' || n.stage === 'blocked' || n.stage === 'failed') {
      const kind = n.stage === 'awaiting_merge' ? 'awaiting_merge' : n.stage;
      const blocker = [...messages]
        .reverse()
        .find((m) => (m.to_node === n.node_key || m.from_node === n.node_key) && m.kind === 'blocker');
      items.push({
        kind,
        swarm_id: swarm.swarm_id,
        node_key: n.node_key,
        task_id: n.task_id,
        approval_id: null,
        title: n.title,
        detail: blocker?.body ?? n.summary_md ?? n.objective,
      });
    }
  }
  return items.length === 0 ? EMPTY_ATTENTION : items;
}

let state: SwarmState = {
  allSwarms: EMPTY_SWARMS,
  swarmsByProject: {},
  swarmMeta: {},
  nodeKeysBySwarm: {},
  nodesBySwarm: {},
  nodesByComposite: {},
  messagesBySwarm: {},
  overlapsBySwarm: {},
  attentionBySwarm: {},
  attentionByProject: {},
  globalAttention: EMPTY_ATTENTION,
  liveByTask: {},
  diffByTask: {},
  errorsBySwarm: {},
};

const listeners = new Set<() => void>();
const inFlightDiffs = new Map<string, Promise<TaskDiff | null>>();
const pendingFrames: AssistantPartialFrame[] = [];
const pendingStagePatches: {
  swarmId: string;
  nodeKey?: string;
  taskId?: string;
  stage?: SwarmNodeStage;
  status?: SwarmRecord['status'];
}[] = [];
let flushScheduled = false;
let flushTimer: ReturnType<typeof setTimeout> | null = null;
let flushRaf: number | null = null;
let lastFlushAt = 0;
let globalRefreshTimer: ReturnType<typeof setTimeout> | null = null;

function toNodePreviews(nodes: readonly SwarmNode[]) {
  return nodes.map((n) => ({
    node_key: n.node_key,
    task_id: n.task_id,
    fellow: n.fellow,
    title: n.title,
    stage: n.stage,
    preferred_source: n.preferred_source,
    updated_at: n.updated_at,
  }));
}

function upsertSwarmList(
  list: readonly SwarmListItem[],
  item: SwarmListItem,
): readonly SwarmListItem[] {
  const idx = list.findIndex((x) => x.swarm_id === item.swarm_id);
  if (idx >= 0 && list[idx].updated_at > item.updated_at) {
    return list;
  }
  const next = idx >= 0 ? list.map((x, i) => (i === idx ? item : x)) : [item, ...list];
  return [...next].sort((a, b) => b.updated_at - a.updated_at);
}

function scheduleGlobalRefresh() {
  if (globalRefreshTimer !== null) return;
  globalRefreshTimer = setTimeout(() => {
    globalRefreshTimer = null;
    void swarmStore.loadAllSwarms().catch(() => {});
  }, GLOBAL_REFRESH_COALESCE_MS);
}

function notify() {
  for (const l of listeners) l();
}

function scheduleFlush() {
  if (flushScheduled) return;
  flushScheduled = true;
  const elapsed = Date.now() - lastFlushAt;
  const wait = elapsed >= COALESCE_WINDOW_MS ? 0 : COALESCE_WINDOW_MS - elapsed;
  if (typeof window !== 'undefined' && typeof window.requestAnimationFrame === 'function' && wait === 0) {
    flushRaf = window.requestAnimationFrame(() => {
      flushRaf = null;
      flushPending();
    });
  } else {
    flushTimer = setTimeout(() => {
      flushTimer = null;
      if (typeof window !== 'undefined' && typeof window.requestAnimationFrame === 'function') {
        flushRaf = window.requestAnimationFrame(() => {
          flushRaf = null;
          flushPending();
        });
      } else {
        flushPending();
      }
    }, Math.max(16, wait));
  }
}

export function flushPendingSwarmUpdates() {
  if (flushTimer !== null) {
    clearTimeout(flushTimer);
    flushTimer = null;
  }
  if (flushRaf !== null && typeof window !== 'undefined') {
    window.cancelAnimationFrame(flushRaf);
    flushRaf = null;
  }
  flushPending();
}

function applyPartialIntoLive(
  liveByTask: Record<string, SwarmNodeLiveSlice>,
  f: AssistantPartialFrame,
  now: number,
): Record<string, SwarmNodeLiveSlice> {
  const prev = liveByTask[f.task_id] ?? EMPTY_NODE_LIVE;
  const phase = f.phase ?? (f.done ? 'done' : 'writing');
  const nextText = f.text.trim() ? f.text : (prev.turn?.text ?? '');
  const notes = f.notes ?? prev.turn?.notes ?? [];
  if (!nextText && notes.length === 0 && phase === 'writing') return liveByTask;
  const prevTurn = prev.turn;
  const turn: LiveTurn = {
    taskId: f.task_id,
    threadId: null,
    source: f.source,
    text: nextText,
    notes,
    clipped: f.clipped ?? false,
    phase,
    textAt: prevTurn && prevTurn.text === nextText ? prevTurn.textAt : now,
    endedAt: phase === 'writing' ? null : (prevTurn?.endedAt ?? now),
    expired: false,
  };
  return {
    ...liveByTask,
    [f.task_id]: {
      turn,
      steps: prev.steps,
    },
  };
}

function flushPending() {
  flushScheduled = false;
  lastFlushAt = Date.now();
  if (pendingFrames.length === 0 && pendingStagePatches.length === 0) return;

  const frames = pendingFrames.splice(0, pendingFrames.length);
  const patches = pendingStagePatches.splice(0, pendingStagePatches.length);

  let next = state;
  let liveByTask = next.liveByTask;
  const now = Date.now();
  for (const f of frames) {
    liveByTask = applyPartialIntoLive(liveByTask, f, now);
  }
  if (liveByTask !== next.liveByTask) {
    next = { ...next, liveByTask };
  }

  let nodesByComposite = next.nodesByComposite;
  let swarmMeta = next.swarmMeta;
  const dirtySwarms = new Set<string>();
  const dirtyProjects = new Set<string>();

  for (const p of patches) {
    const existingSwarm = swarmMeta[p.swarmId];
    if (p.status && existingSwarm && existingSwarm.status !== p.status) {
      swarmMeta = {
        ...swarmMeta,
        [p.swarmId]: { ...existingSwarm, status: p.status, updated_at: Math.floor(now / 1000) },
      };
      dirtySwarms.add(p.swarmId);
      dirtyProjects.add(existingSwarm.project_id);
    }
    if (p.nodeKey && p.stage) {
      const ck = compositeKey(p.swarmId, p.nodeKey);
      const prevNode = nodesByComposite[ck];
      if (prevNode && prevNode.stage !== p.stage) {
        nodesByComposite = {
          ...nodesByComposite,
          [ck]: { ...prevNode, stage: p.stage, updated_at: Math.floor(now / 1000) },
        };
        dirtySwarms.add(p.swarmId);
        if (existingSwarm) dirtyProjects.add(existingSwarm.project_id);
      }
    }
  }

  if (swarmMeta !== next.swarmMeta || nodesByComposite !== next.nodesByComposite) {
    let attentionBySwarm = next.attentionBySwarm;
    let swarmsByProject = next.swarmsByProject;
    let attentionByProject = next.attentionByProject;
    let nodesBySwarm = next.nodesBySwarm;
    let allSwarms = next.allSwarms;

    for (const sid of dirtySwarms) {
      const sw = swarmMeta[sid];
      if (!sw) continue;
      const keys = next.nodeKeysBySwarm[sid] ?? EMPTY_KEYS;
      const nodes = keys.map((k) => nodesByComposite[compositeKey(sid, k)]).filter(Boolean);
      nodesBySwarm = { ...nodesBySwarm, [sid]: nodes };
      const msgs = next.messagesBySwarm[sid] ?? EMPTY_MESSAGES;
      attentionBySwarm = {
        ...attentionBySwarm,
        [sid]: deriveSwarmAttentionFromSlice(sw, nodes, msgs),
      };
      const curList = swarmsByProject[sw.project_id] ?? EMPTY_SWARMS;
      const counts = deriveCounts(nodes);
      const previews = toNodePreviews(nodes);
      swarmsByProject = {
        ...swarmsByProject,
        [sw.project_id]: curList.map((item) =>
          item.swarm_id === sid
            ? { ...item, ...sw, node_counts: counts, nodes: previews }
            : item,
        ),
      };
      allSwarms = allSwarms.map((item) =>
        item.swarm_id === sid
          ? { ...item, ...sw, node_counts: counts, nodes: previews }
          : item,
      );
      dirtyProjects.add(sw.project_id);
    }
    next = {
      ...next,
      allSwarms,
      swarmMeta,
      nodesBySwarm,
      nodesByComposite,
      attentionBySwarm,
      swarmsByProject,
    };
    for (const pid of dirtyProjects) {
      attentionByProject = {
        ...attentionByProject,
        [pid]: buildProjectAttention(pid, next),
      };
    }
    next = {
      ...next,
      attentionByProject,
      globalAttention: buildGlobalAttention(next),
    };
  }

  if (next !== state) {
    state = next;
    notify();
  }
}

function applySnapshot(snap: SwarmSnapshot): SwarmSnapshot {
  const sid = snap.swarm.swarm_id;
  const pid = snap.swarm.project_id;
  const existingMeta = state.swarmMeta[sid];
  if (existingMeta && existingMeta.updated_at > snap.swarm.updated_at) {
    return snap;
  }
  const keys = snap.nodes.map((n) => n.node_key);
  const prevKeys = state.nodeKeysBySwarm[sid];
  const sameKeys =
    prevKeys && prevKeys.length === keys.length && prevKeys.every((k, i) => k === keys[i]);

  const nextNodesByComposite = { ...state.nodesByComposite };
  for (const n of snap.nodes) {
    const ck = compositeKey(sid, n.node_key);
    const prev = nextNodesByComposite[ck];
    const unchanged =
      prev &&
      prev.updated_at === n.updated_at &&
      prev.stage === n.stage &&
      prev.summary_md === n.summary_md &&
      prev.objective === n.objective &&
      prev.preferred_source === n.preferred_source &&
      prev.title === n.title;
    if (!unchanged) {
      nextNodesByComposite[ck] = n;
    }
  }

  const prevList = state.swarmsByProject[pid] ?? EMPTY_SWARMS;
  const listItem: SwarmListItem = {
    ...snap.swarm,
    node_counts: deriveCounts(snap.nodes),
    nodes: toNodePreviews(snap.nodes),
  };
  const nextList = upsertSwarmList(prevList, listItem);
  const nextAll = upsertSwarmList(state.allSwarms, listItem);

  const nextState: SwarmState = {
    ...state,
    allSwarms: nextAll,
    swarmMeta: { ...state.swarmMeta, [sid]: snap.swarm },
    nodeKeysBySwarm: sameKeys ? state.nodeKeysBySwarm : { ...state.nodeKeysBySwarm, [sid]: keys },
    nodesBySwarm: {
      ...state.nodesBySwarm,
      [sid]: keys.map((k) => nextNodesByComposite[compositeKey(sid, k)]).filter(Boolean),
    },
    nodesByComposite: nextNodesByComposite,
    messagesBySwarm: { ...state.messagesBySwarm, [sid]: snap.messages },
    overlapsBySwarm: { ...state.overlapsBySwarm, [sid]: snap.overlaps },
    attentionBySwarm: { ...state.attentionBySwarm, [sid]: snap.attention },
    swarmsByProject: { ...state.swarmsByProject, [pid]: nextList },
    errorsBySwarm: { ...state.errorsBySwarm, [sid]: null },
    attentionByProject: state.attentionByProject,
    globalAttention: state.globalAttention,
  };
  nextState.attentionByProject = {
    ...state.attentionByProject,
    [pid]: buildProjectAttention(pid, nextState),
  };
  nextState.globalAttention = buildGlobalAttention(nextState);
  state = nextState;
  notify();
  return snap;
}

function setSwarmError(swarmId: string, err: unknown) {
  const msg = err instanceof Error ? err.message : String(err);
  state = {
    ...state,
    errorsBySwarm: { ...state.errorsBySwarm, [swarmId]: msg },
  };
  notify();
}

export function resetSwarmStoreForTest() {
  pendingFrames.length = 0;
  pendingStagePatches.length = 0;
  if (flushTimer !== null) clearTimeout(flushTimer);
  if (flushRaf !== null && typeof window !== 'undefined') window.cancelAnimationFrame(flushRaf);
  if (globalRefreshTimer !== null) clearTimeout(globalRefreshTimer);
  flushTimer = null;
  flushRaf = null;
  globalRefreshTimer = null;
  flushScheduled = false;
  lastFlushAt = 0;
  inFlightDiffs.clear();
  state = {
    allSwarms: EMPTY_SWARMS,
    swarmsByProject: {},
    swarmMeta: {},
    nodeKeysBySwarm: {},
    nodesBySwarm: {},
    nodesByComposite: {},
    messagesBySwarm: {},
    overlapsBySwarm: {},
    attentionBySwarm: {},
    attentionByProject: {},
    globalAttention: EMPTY_ATTENTION,
    liveByTask: {},
    diffByTask: {},
    errorsBySwarm: {},
  };
  notify();
}

export const swarmStore = {
  getState: () => state,

  subscribe(l: () => void) {
    listeners.add(l);
    return () => {
      listeners.delete(l);
    };
  },

  clearError(swarmId: string) {
    if (!state.errorsBySwarm[swarmId]) return;
    state = { ...state, errorsBySwarm: { ...state.errorsBySwarm, [swarmId]: null } };
    notify();
  },

  async loadAllSwarms() {
    const res = await swarmApi.listAllSwarms();
    const sorted = [...res.swarms].sort((a, b) => b.updated_at - a.updated_at);
    const nextMeta = { ...state.swarmMeta };
    const nextByProject: Record<string, readonly SwarmListItem[]> = { ...state.swarmsByProject };
    let nextAll = state.allSwarms;
    for (const item of sorted) {
      if (!nextMeta[item.swarm_id] || nextMeta[item.swarm_id].updated_at <= item.updated_at) {
        nextMeta[item.swarm_id] = item;
      }
      nextAll = upsertSwarmList(nextAll, item);
      nextByProject[item.project_id] = upsertSwarmList(
        nextByProject[item.project_id] ?? EMPTY_SWARMS,
        item,
      );
    }
    const nextState: SwarmState = {
      ...state,
      allSwarms: nextAll,
      swarmsByProject: nextByProject,
      swarmMeta: nextMeta,
      attentionByProject: state.attentionByProject,
      globalAttention: state.globalAttention,
    };
    const nextProjectAtt: Record<string, readonly SwarmAttentionItem[]> = {};
    for (const pid of Object.keys(nextByProject)) {
      nextProjectAtt[pid] = buildProjectAttention(pid, nextState);
    }
    nextState.attentionByProject = nextProjectAtt;
    nextState.globalAttention = buildGlobalAttention(nextState);
    state = nextState;
    notify();
    return sorted;
  },

  async loadProjectSwarms(projectId: string) {
    const res = await swarmApi.listProjectSwarms(projectId);
    const nextMeta = { ...state.swarmMeta };
    let nextAll = state.allSwarms.filter((s) => s.project_id !== projectId);
    nextAll = [...res.swarms, ...nextAll].sort((a, b) => b.updated_at - a.updated_at);
    for (const item of res.swarms) {
      if (!nextMeta[item.swarm_id] || nextMeta[item.swarm_id].updated_at <= item.updated_at) {
        nextMeta[item.swarm_id] = item;
      }
    }
    const nextState: SwarmState = {
      ...state,
      allSwarms: nextAll,
      swarmsByProject: { ...state.swarmsByProject, [projectId]: res.swarms },
      swarmMeta: nextMeta,
      attentionByProject: state.attentionByProject,
      globalAttention: state.globalAttention,
    };
    nextState.attentionByProject = {
      ...state.attentionByProject,
      [projectId]: buildProjectAttention(projectId, nextState),
    };
    nextState.globalAttention = buildGlobalAttention(nextState);
    state = nextState;
    notify();
    return res.swarms;
  },

  async loadSwarm(swarmId: string) {
    const snap = await swarmApi.getSwarm(swarmId);
    return applySnapshot(snap);
  },

  async createSwarm(
    projectId: string,
    input: Parameters<typeof swarmApi.createSwarm>[1],
  ): Promise<SwarmSnapshot> {
    const snap = await swarmApi.createSwarm(projectId, input);
    return applySnapshot(snap);
  },

  async dispatchSwarm(
    input: Parameters<typeof swarmApi.dispatchSwarm>[0],
  ) {
    const res = await swarmApi.dispatchSwarm(input);
    applySnapshot(res);
    return res;
  },

  async approvePlan(swarmId: string, nodes?: PlannedNodeInput[]): Promise<SwarmSnapshot> {
    const prevMeta = state.swarmMeta[swarmId];
    const prevError = state.errorsBySwarm[swarmId];
    if (prevMeta) {
      state = {
        ...state,
        swarmMeta: { ...state.swarmMeta, [swarmId]: { ...prevMeta, status: 'RUNNING' } },
        errorsBySwarm: { ...state.errorsBySwarm, [swarmId]: null },
      };
      notify();
    }
    try {
      const snap = await swarmApi.approvePlan(swarmId, nodes);
      return applySnapshot(snap);
    } catch (err) {
      if (prevMeta) {
        state = {
          ...state,
          swarmMeta: { ...state.swarmMeta, [swarmId]: prevMeta },
          errorsBySwarm: {
            ...state.errorsBySwarm,
            [swarmId]: err instanceof Error ? err.message : String(err),
          },
        };
        notify();
      } else if (prevError !== undefined) {
        setSwarmError(swarmId, err);
      }
      throw err;
    }
  },

  async steerNode(swarmId: string, nodeKey: string, message: string): Promise<SwarmSnapshot> {
    const prevMsgs = state.messagesBySwarm[swarmId] ?? EMPTY_MESSAGES;
    const optimisticMsg: SwarmMessage = {
      msg_id: `opt_${Date.now()}`,
      swarm_id: swarmId,
      from_node: 'user',
      to_node: nodeKey,
      kind: 'steer',
      body: message,
      created_at: Math.floor(Date.now() / 1000),
    };
    state = {
      ...state,
      messagesBySwarm: { ...state.messagesBySwarm, [swarmId]: [...prevMsgs, optimisticMsg] },
      errorsBySwarm: { ...state.errorsBySwarm, [swarmId]: null },
    };
    notify();

    try {
      const snap = await swarmApi.steerNode(swarmId, nodeKey, message);
      return applySnapshot(snap);
    } catch (err) {
      state = {
        ...state,
        messagesBySwarm: { ...state.messagesBySwarm, [swarmId]: prevMsgs },
        errorsBySwarm: {
          ...state.errorsBySwarm,
          [swarmId]: err instanceof Error ? err.message : String(err),
        },
      };
      notify();
      throw err;
    }
  },

  async mergeNode(swarmId: string, nodeKey: string): Promise<SwarmSnapshot> {
    const ck = compositeKey(swarmId, nodeKey);
    const prevNode = state.nodesByComposite[ck];
    if (prevNode) {
      const nextNodesByComposite = {
        ...state.nodesByComposite,
        [ck]: { ...prevNode, stage: 'done' as const },
      };
      state = {
        ...state,
        nodesByComposite: nextNodesByComposite,
        nodesBySwarm: {
          ...state.nodesBySwarm,
          [swarmId]: nodesForSwarmList(swarmId, state.nodeKeysBySwarm, nextNodesByComposite),
        },
        errorsBySwarm: { ...state.errorsBySwarm, [swarmId]: null },
      };
      notify();
    }
    try {
      const snap = await swarmApi.mergeNode(swarmId, nodeKey);
      return applySnapshot(snap);
    } catch (err) {
      if (prevNode) {
        const nextNodesByComposite = { ...state.nodesByComposite, [ck]: prevNode };
        state = {
          ...state,
          nodesByComposite: nextNodesByComposite,
          nodesBySwarm: {
            ...state.nodesBySwarm,
            [swarmId]: nodesForSwarmList(swarmId, state.nodeKeysBySwarm, nextNodesByComposite),
          },
          errorsBySwarm: {
            ...state.errorsBySwarm,
            [swarmId]: err instanceof Error ? err.message : String(err),
          },
        };
        notify();
      } else {
        setSwarmError(swarmId, err);
      }
      void swarmApi.getSwarm(swarmId).then(applySnapshot).catch(() => {});
      throw err;
    }
  },

  async retryNode(swarmId: string, nodeKey: string): Promise<SwarmSnapshot> {
    const ck = compositeKey(swarmId, nodeKey);
    const prevNode = state.nodesByComposite[ck];
    if (prevNode) {
      const nextNodesByComposite = {
        ...state.nodesByComposite,
        [ck]: { ...prevNode, stage: 'queued' as const },
      };
      state = {
        ...state,
        nodesByComposite: nextNodesByComposite,
        nodesBySwarm: {
          ...state.nodesBySwarm,
          [swarmId]: nodesForSwarmList(swarmId, state.nodeKeysBySwarm, nextNodesByComposite),
        },
      };
      notify();
    }
    try {
      return applySnapshot(await swarmApi.retryNode(swarmId, nodeKey));
    } catch (err) {
      if (prevNode) {
        const nextNodesByComposite = { ...state.nodesByComposite, [ck]: prevNode };
        state = {
          ...state,
          nodesByComposite: nextNodesByComposite,
          nodesBySwarm: {
            ...state.nodesBySwarm,
            [swarmId]: nodesForSwarmList(swarmId, state.nodeKeysBySwarm, nextNodesByComposite),
          },
        };
      }
      setSwarmError(swarmId, err);
      throw err;
    }
  },

  async cancelNode(swarmId: string, nodeKey: string): Promise<SwarmSnapshot> {
    try {
      return applySnapshot(await swarmApi.cancelNode(swarmId, nodeKey));
    } catch (err) {
      setSwarmError(swarmId, err);
      throw err;
    }
  },

  async pauseSwarm(swarmId: string): Promise<SwarmSnapshot> {
    const prevMeta = state.swarmMeta[swarmId];
    if (prevMeta) {
      state = {
        ...state,
        swarmMeta: { ...state.swarmMeta, [swarmId]: { ...prevMeta, status: 'PAUSED' } },
      };
      notify();
    }
    try {
      return applySnapshot(await swarmApi.pauseSwarm(swarmId));
    } catch (err) {
      if (prevMeta) {
        state = { ...state, swarmMeta: { ...state.swarmMeta, [swarmId]: prevMeta } };
      }
      setSwarmError(swarmId, err);
      throw err;
    }
  },

  async resumeSwarm(swarmId: string): Promise<SwarmSnapshot> {
    const prevMeta = state.swarmMeta[swarmId];
    if (prevMeta) {
      state = {
        ...state,
        swarmMeta: { ...state.swarmMeta, [swarmId]: { ...prevMeta, status: 'RUNNING' } },
      };
      notify();
    }
    try {
      return applySnapshot(await swarmApi.resumeSwarm(swarmId));
    } catch (err) {
      if (prevMeta) {
        state = { ...state, swarmMeta: { ...state.swarmMeta, [swarmId]: prevMeta } };
      }
      setSwarmError(swarmId, err);
      throw err;
    }
  },

  async cancelSwarm(swarmId: string): Promise<SwarmSnapshot> {
    try {
      return applySnapshot(await swarmApi.cancelSwarm(swarmId));
    } catch (err) {
      setSwarmError(swarmId, err);
      throw err;
    }
  },

  async prefetchNodeDiff(taskId: string, force = false): Promise<TaskDiff | null> {
    if (!taskId) return null;
    const cur = state.diffByTask[taskId];
    if (!force) {
      const pending = inFlightDiffs.get(taskId);
      if (pending) return pending;
      if (cur?.diff) return cur.diff;
    }
    state = {
      ...state,
      diffByTask: {
        ...state.diffByTask,
        [taskId]: { diff: cur?.diff ?? null, loading: true, error: null },
      },
    };
    notify();
    let job: Promise<TaskDiff | null> | null = null;
    job = (async () => {
      try {
        const diff = await api.taskDiff(taskId);
        state = {
          ...state,
          diffByTask: {
            ...state.diffByTask,
            [taskId]: { diff, loading: false, error: null },
          },
        };
        notify();
        return diff;
      } catch (err) {
        state = {
          ...state,
          diffByTask: {
            ...state.diffByTask,
            [taskId]: {
              diff: cur?.diff ?? null,
              loading: false,
              error: err instanceof Error ? err.message : String(err),
            },
          },
        };
        notify();
        return null;
      } finally {
        if (inFlightDiffs.get(taskId) === job) {
          inFlightDiffs.delete(taskId);
        }
      }
    })();
    inFlightDiffs.set(taskId, job);
    return job;
  },

  onLiveFrame(frame: AssistantPartialFrame) {
    if (!frame.swarm_id) return;
    pendingFrames.push(frame);
    scheduleFlush();
  },

  onLiveSync(frame: LiveSyncFrame) {
    let added = false;
    for (const t of frame.turns) {
      if (t.swarm_id) {
        pendingFrames.push(t);
        added = true;
      }
    }
    if (added) scheduleFlush();
  },

  onLedgerEvent(ev: LedgerEvent) {
    const t = (ev.event_type || '').toUpperCase();
    const p = (ev.payload ?? {}) as Record<string, unknown>;
    const swarmId = typeof p.swarm_id === 'string' ? p.swarm_id : null;
    if (!swarmId) return;

    const nodeKey = typeof p.node_key === 'string' ? p.node_key : undefined;
    if (t === 'TOOL_CALL' && ev.task_id && typeof p.tool === 'string') {
      const prev = state.liveByTask[ev.task_id] ?? EMPTY_NODE_LIVE;
      const step: TurnStep = {
        tool: p.tool,
        target: typeof p.target === 'string' ? p.target : null,
        at_ms: Math.min(Date.now(), ev.replay ? ev.created_at * 1000 : Date.now()),
      };
      state = {
        ...state,
        liveByTask: {
          ...state.liveByTask,
          [ev.task_id]: {
            turn: prev.turn,
            steps: [...prev.steps, step].slice(-MAX_STEPS),
          },
        },
      };
      notify();
      return;
    }

    if (t === 'SWARM_STAGE') {
      pendingStagePatches.push({
        swarmId,
        nodeKey,
        taskId: typeof p.task_id === 'string' ? p.task_id : ev.task_id,
        stage: typeof p.stage === 'string' ? (p.stage as SwarmNodeStage) : undefined,
        status: typeof p.status === 'string' ? (p.status as SwarmRecord['status']) : undefined,
      });
      scheduleFlush();
      // When a node finishes coding or review, refresh full snapshot so summary & messages land.
      if (
        !ev.replay &&
        (p.stage === 'awaiting_merge' || p.stage === 'done' || p.stage === 'failed' || p.status)
      ) {
        void this.loadSwarm(swarmId).catch(() => {});
        scheduleGlobalRefresh();
      }
    } else if (!ev.replay && (t === 'SWARM_PLANNED' || t === 'SWARM_MESSAGE' || t === 'SWARM_STEER')) {
      void this.loadSwarm(swarmId).catch(() => {});
      if (t === 'SWARM_PLANNED') scheduleGlobalRefresh();
    }
  },
};

// Narrow hooks (re-render only when the selected slice changes).

export function useAllSwarms(): readonly SwarmListItem[] {
  return useSyncExternalStore(
    swarmStore.subscribe,
    () => state.allSwarms,
    () => EMPTY_SWARMS,
  );
}

export function useGlobalSwarmAttention(): readonly SwarmAttentionItem[] {
  return useSyncExternalStore(
    swarmStore.subscribe,
    () => state.globalAttention,
    () => EMPTY_ATTENTION,
  );
}

export function useProjectSwarms(projectId: string | null): readonly SwarmListItem[] {
  return useSyncExternalStore(
    swarmStore.subscribe,
    () => (projectId ? (state.swarmsByProject[projectId] ?? EMPTY_SWARMS) : EMPTY_SWARMS),
    () => EMPTY_SWARMS,
  );
}

export function useSwarmMeta(swarmId: string | null): SwarmRecord | null {
  return useSyncExternalStore(
    swarmStore.subscribe,
    () => (swarmId ? (state.swarmMeta[swarmId] ?? null) : null),
    () => null,
  );
}

export function useSwarmNodeKeys(swarmId: string | null): readonly string[] {
  return useSyncExternalStore(
    swarmStore.subscribe,
    () => (swarmId ? (state.nodeKeysBySwarm[swarmId] ?? EMPTY_KEYS) : EMPTY_KEYS),
    () => EMPTY_KEYS,
  );
}

export function useSwarmNodes(swarmId: string | null): readonly SwarmNode[] {
  return useSyncExternalStore(
    swarmStore.subscribe,
    () => (swarmId ? (state.nodesBySwarm[swarmId] ?? EMPTY_NODES) : EMPTY_NODES),
    () => EMPTY_NODES,
  );
}

export function useSwarmNode(swarmId: string | null, nodeKey: string | null): SwarmNode | null {
  return useSyncExternalStore(
    swarmStore.subscribe,
    () =>
      swarmId && nodeKey
        ? (state.nodesByComposite[compositeKey(swarmId, nodeKey)] ?? null)
        : null,
    () => null,
  );
}

export function useSwarmNodeLive(taskId: string | null): SwarmNodeLiveSlice {
  return useSyncExternalStore(
    swarmStore.subscribe,
    () => (taskId ? (state.liveByTask[taskId] ?? EMPTY_NODE_LIVE) : EMPTY_NODE_LIVE),
    () => EMPTY_NODE_LIVE,
  );
}

export function useSwarmMessages(swarmId: string | null): readonly SwarmMessage[] {
  return useSyncExternalStore(
    swarmStore.subscribe,
    () => (swarmId ? (state.messagesBySwarm[swarmId] ?? EMPTY_MESSAGES) : EMPTY_MESSAGES),
    () => EMPTY_MESSAGES,
  );
}

export function useSwarmOverlaps(swarmId: string | null): readonly PathOverlapWarning[] {
  return useSyncExternalStore(
    swarmStore.subscribe,
    () => (swarmId ? (state.overlapsBySwarm[swarmId] ?? EMPTY_OVERLAPS) : EMPTY_OVERLAPS),
    () => EMPTY_OVERLAPS,
  );
}

export function useSwarmDiff(taskId: string | null): SwarmDiffSlice {
  return useSyncExternalStore(
    swarmStore.subscribe,
    () => (taskId ? (state.diffByTask[taskId] ?? EMPTY_DIFF_SLICE) : EMPTY_DIFF_SLICE),
    () => EMPTY_DIFF_SLICE,
  );
}

export function useProjectAttention(projectId: string | null): readonly SwarmAttentionItem[] {
  return useSyncExternalStore(
    swarmStore.subscribe,
    () => (projectId ? (state.attentionByProject[projectId] ?? EMPTY_ATTENTION) : EMPTY_ATTENTION),
    () => EMPTY_ATTENTION,
  );
}

export function useSwarmError(swarmId: string | null): string | null {
  return useSyncExternalStore(
    swarmStore.subscribe,
    () => (swarmId ? (state.errorsBySwarm[swarmId] ?? null) : null),
    () => null,
  );
}

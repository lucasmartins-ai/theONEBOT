import { ApiError, getToken } from './client';

export type SwarmStatus =
  | 'PLANNING'
  | 'AWAITING_PLAN'
  | 'RUNNING'
  | 'PAUSED'
  | 'DONE'
  | 'FAILED'
  | 'CANCELLED';

export type SwarmAutonomyMode = 'assisted' | 'auto';

export type SwarmNodeStage =
  | 'queued'
  | 'coding'
  | 'verifying'
  | 'reviewing'
  | 'awaiting_merge'
  | 'done'
  | 'failed'
  | 'blocked';

export type SwarmMessageKind = 'plan' | 'handoff' | 'steer' | 'blocker' | 'review' | 'summary';

export type SwarmPreferredSource = 'auto' | 'claude' | 'codex' | 'grok' | 'antigravity';

export type SwarmWorkspaceMode = 'inherit' | 'worktree';

export type SwarmMemberKind = 'coordinator' | 'worker' | 'verifier' | 'monitor';

export type SwarmMemberState = 'working' | 'waiting' | 'paused_quota' | 'done' | 'killed';

export interface SwarmRecord {
  swarm_id: string;
  project_id: string;
  root_task_id: string;
  title: string;
  goal: string;
  autonomy_mode: SwarmAutonomyMode;
  status: SwarmStatus;
  max_concurrency: number;
  plan_json?: string | null;
  summary_md?: string | null;
  created_at: number;
  updated_at: number;
}

export interface SwarmNodeCounts {
  total: number;
  queued: number;
  coding: number;
  verifying: number;
  reviewing: number;
  awaiting_merge: number;
  done: number;
  failed: number;
  blocked: number;
}

export interface SwarmNodePreview {
  node_key: string;
  task_id: string;
  fellow: string;
  title: string;
  stage: SwarmNodeStage;
  preferred_source: string;
  workspace_mode?: SwarmWorkspaceMode;
  member_kind?: SwarmMemberKind;
  member_state?: SwarmMemberState;
  updated_at: number;
}

export interface SwarmListItem extends SwarmRecord {
  node_counts: SwarmNodeCounts;
  nodes?: SwarmNodePreview[];
}

export interface SwarmNode {
  swarm_id: string;
  task_id: string;
  node_key: string;
  role: string;
  fellow: string;
  title: string;
  objective: string;
  owned_paths: string[];
  depends_on: string[];
  preferred_source: string;
  stage: SwarmNodeStage;
  workspace_mode?: SwarmWorkspaceMode;
  member_kind?: SwarmMemberKind;
  member_state?: SwarmMemberState;
  model_override?: string | null;
  last_read_seq?: number;
  summary_md?: string | null;
  sort_order: number;
  created_at: number;
  updated_at: number;
}

export interface SwarmMessage {
  msg_id: string;
  swarm_id: string;
  from_node: string;
  to_node: string;
  kind: SwarmMessageKind;
  body: string;
  seq?: number;
  mentions?: string[];
  created_at: number;
}

export interface PathOverlapWarning {
  node_a: string;
  node_b: string;
  path_a: string;
  path_b: string;
}

export interface SwarmAttentionItem {
  kind: 'awaiting_plan' | 'approval' | 'blocked' | 'awaiting_merge' | 'failed';
  swarm_id: string;
  node_key: string | null;
  task_id: string | null;
  approval_id: string | null;
  title: string;
  detail: string;
}

export interface SwarmSnapshot {
  swarm: SwarmRecord;
  nodes: SwarmNode[];
  messages: SwarmMessage[];
  overlaps: PathOverlapWarning[];
  attention: SwarmAttentionItem[];
}

export interface PlannedNodeInput {
  node_key: string;
  role: string;
  fellow?: string | null;
  title: string;
  objective: string;
  owned_paths: string[];
  depends_on: string[];
  preferred_source: string;
  workspace_mode?: SwarmWorkspaceMode;
  member_kind?: SwarmMemberKind;
}

export interface PostBoardMessageInput {
  body: string;
  to_node?: string;
  kind?: SwarmMessageKind;
  from_node?: string;
}

export interface RecruitWorkersInput {
  name: string;
  title?: string;
  role?: string;
  brief: string;
  tasks?: string[];
  workspace_mode?: SwarmWorkspaceMode;
  member_kind?: SwarmMemberKind;
  preferred_source?: string;
  owned_paths?: string[];
  depends_on?: string[];
}

export interface SwitchNodeModelInput {
  preferred_source: string;
  model_override?: string | null;
  wake?: boolean;
}

export interface CreateSwarmInput {
  goal: string;
  autonomy_mode: SwarmAutonomyMode;
  max_concurrency: number;
  auto_start: boolean;
  source_hint?: string | null;
}

export interface DomainLeadRule {
  id: string;
  title: string;
  role: string;
  preferred_source: string;
  path_hints: string[];
}

export interface SwarmHierarchyPreset {
  enabled: boolean;
  auto_match_repo: boolean;
  auto_create_workspace: boolean;
  regent_role: string;
  default_max_concurrency: number;
  domain_leads: DomainLeadRule[];
  suggested: boolean;
}

export interface DispatchSwarmInput {
  goal: string;
  project_id?: string | null;
  autonomy_mode?: SwarmAutonomyMode;
  max_concurrency?: number;
  auto_start?: boolean;
  source_hint?: string | null;
  create_workspace_if_missing?: boolean;
}

export interface DispatchSwarmResponse extends SwarmSnapshot {
  matched_project: {
    project_id: string;
    name: string;
    repo_path: string;
    managed?: boolean;
    is_git_repo?: boolean;
  };
  created_workspace: boolean;
  match_reason: string;
}

export interface ProjectRulesInfo {
  path: string;
  filename: string;
  exists: boolean;
  line_count: number;
  over_80_lines: boolean;
  content: string;
}

async function call<T>(path: string, init?: RequestInit): Promise<T> {
  const headers = new Headers(init?.headers);
  const token = getToken();
  if (token) headers.set('Authorization', `Bearer ${token}`);
  if (init?.body) headers.set('Content-Type', 'application/json');
  const res = await fetch(path, { ...init, headers });
  if (!res.ok) {
    const text = await res.text();
    throw new ApiError(res.status, text || `HTTP ${res.status}`);
  }
  return (await res.json()) as T;
}

export const swarmApi = {
  listAllSwarms: () => call<{ swarms: SwarmListItem[] }>('/api/v1/swarms'),

  listProjectSwarms: (projectId: string) =>
    call<{ swarms: SwarmListItem[] }>(`/api/v1/projects/${encodeURIComponent(projectId)}/swarms`),

  createSwarm: (projectId: string, body: CreateSwarmInput) =>
    call<SwarmSnapshot>(`/api/v1/projects/${encodeURIComponent(projectId)}/swarms`, {
      method: 'POST',
      headers: { Prefer: 'respond-async' },
      body: JSON.stringify(body),
    }),

  dispatchSwarm: (body: DispatchSwarmInput) =>
    call<DispatchSwarmResponse>('/api/v1/swarms/dispatch', {
      method: 'POST',
      headers: { Prefer: 'respond-async' },
      body: JSON.stringify(body),
    }),

  getHierarchyPreset: () =>
    call<{ preset: SwarmHierarchyPreset; available_roles: string[] }>(
      '/api/v1/swarms/hierarchy-preset',
    ),

  saveHierarchyPreset: (preset: SwarmHierarchyPreset) =>
    call<{ preset: SwarmHierarchyPreset }>('/api/v1/swarms/hierarchy-preset', {
      method: 'PUT',
      body: JSON.stringify(preset),
    }),

  getSwarm: (swarmId: string) =>
    call<SwarmSnapshot>(`/api/v1/swarms/${encodeURIComponent(swarmId)}`),

  approvePlan: (swarmId: string, nodes?: PlannedNodeInput[]) =>
    call<SwarmSnapshot>(`/api/v1/swarms/${encodeURIComponent(swarmId)}/plan/approve`, {
      method: 'POST',
      body: JSON.stringify({ nodes: nodes ?? null }),
    }),

  postBoardMessage: (swarmId: string, body: PostBoardMessageInput) =>
    call<SwarmSnapshot>(`/api/v1/swarms/${encodeURIComponent(swarmId)}/board`, {
      method: 'POST',
      body: JSON.stringify(body),
    }),

  recruitWorkers: (swarmId: string, body: RecruitWorkersInput) =>
    call<SwarmSnapshot>(`/api/v1/swarms/${encodeURIComponent(swarmId)}/workers`, {
      method: 'POST',
      body: JSON.stringify(body),
    }),

  switchNodeModel: (swarmId: string, nodeKey: string, body: SwitchNodeModelInput) =>
    call<SwarmSnapshot>(
      `/api/v1/swarms/${encodeURIComponent(swarmId)}/nodes/${encodeURIComponent(nodeKey)}/model`,
      { method: 'POST', body: JSON.stringify(body) },
    ),

  killNode: (swarmId: string, nodeKey: string) =>
    call<SwarmSnapshot>(
      `/api/v1/swarms/${encodeURIComponent(swarmId)}/nodes/${encodeURIComponent(nodeKey)}/kill`,
      { method: 'POST' },
    ),

  steerNode: (swarmId: string, nodeKey: string, message: string) =>
    call<SwarmSnapshot>(
      `/api/v1/swarms/${encodeURIComponent(swarmId)}/nodes/${encodeURIComponent(nodeKey)}/steer`,
      { method: 'POST', body: JSON.stringify({ message }) },
    ),

  retryNode: (swarmId: string, nodeKey: string) =>
    call<SwarmSnapshot>(
      `/api/v1/swarms/${encodeURIComponent(swarmId)}/nodes/${encodeURIComponent(nodeKey)}/retry`,
      { method: 'POST' },
    ),

  cancelNode: (swarmId: string, nodeKey: string) =>
    call<SwarmSnapshot>(
      `/api/v1/swarms/${encodeURIComponent(swarmId)}/nodes/${encodeURIComponent(nodeKey)}/cancel`,
      { method: 'POST' },
    ),

  mergeNode: (swarmId: string, nodeKey: string) =>
    call<SwarmSnapshot & { ok: boolean; message: string }>(
      `/api/v1/swarms/${encodeURIComponent(swarmId)}/nodes/${encodeURIComponent(nodeKey)}/merge`,
      { method: 'POST' },
    ),

  pauseSwarm: (swarmId: string) =>
    call<SwarmSnapshot>(`/api/v1/swarms/${encodeURIComponent(swarmId)}/pause`, { method: 'POST' }),

  resumeSwarm: (swarmId: string) =>
    call<SwarmSnapshot>(`/api/v1/swarms/${encodeURIComponent(swarmId)}/resume`, { method: 'POST' }),

  cancelSwarm: (swarmId: string) =>
    call<SwarmSnapshot>(`/api/v1/swarms/${encodeURIComponent(swarmId)}/cancel`, { method: 'POST' }),

  cleanupWorktrees: (swarmId: string) =>
    call<{ cleaned_task_ids: string[] }>(
      `/api/v1/swarms/${encodeURIComponent(swarmId)}/cleanup-worktrees`,
      { method: 'POST' },
    ),

  getProjectRules: (projectId: string) =>
    call<ProjectRulesInfo>(`/api/v1/projects/${encodeURIComponent(projectId)}/rules`),

  appendProjectRule: (projectId: string, rule: string, target?: 'AGENTS.md' | 'CLAUDE.md') =>
    call<ProjectRulesInfo>(`/api/v1/projects/${encodeURIComponent(projectId)}/rules`, {
      method: 'POST',
      body: JSON.stringify({ rule, target: target ?? null }),
    }),
};

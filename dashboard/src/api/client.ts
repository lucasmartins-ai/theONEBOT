import { getNativeBootstrap } from '../native/bridge';
import { translate, type Lang } from '../i18n';
import { onboardingMsg } from '../i18n/messages/onboarding';
import type { UiPreferencesPayload } from '../theme/types';

export interface HealthInfo {
  status: string;
  overall?: 'healthy' | 'degraded' | 'critical';
  uptime_secs?: number;
  last_tick_age_secs?: number;
  slots: number;
  ready_slots?: number;
  pending_approvals: number;
  enabled_crons: number;
  failing_crons?: number;
  overdue_crons?: number;
  whatsapp_enabled?: boolean;
  whatsapp_connected?: boolean;
}

export interface HealEventItem {
  ts: number;
  source: 'daemon' | 'watchdog' | 'manual' | string;
  kind: string;
  target: string;
  outcome: 'healed' | 'scheduled' | 'failed' | 'alert' | 'skipped' | string;
  message: string;
}

export interface HealthIssueItem {
  cron_id: string;
  name: string;
  status: 'FAILED' | 'INTERRUPTED' | 'OVERDUE' | string;
  failure_kind: 'auth_manual' | 'transient' | 'permanent' | string;
  severity: 'action_required' | 'warning' | 'info' | string;
  auto_retry_pending: boolean;
  can_auto_retry: boolean;
  summary: string;
  suggested_action: string;
  last_run_at?: number | null;
  next_run_at?: number | null;
  raw_preview?: string;
}

export interface HealthDetailsResponse {
  status: string;
  overall: 'healthy' | 'degraded' | 'critical';
  checked_at: number;
  uptime_secs: number;
  pending_approvals: number;
  daemon: {
    pid: number;
    started_at: number;
    last_tick_at: number;
    tick_age_secs: number;
    last_sweep_at: number;
    watchdog_active: boolean;
    watchdog_last_seen?: number | null;
  };
  scheduler: {
    enabled: number;
    ok: number;
    running: number;
    failing: number;
    interrupted: number;
    overdue: number;
    scheduled: number;
    in_flight: number;
    pending_retries: number;
  };
  whatsapp: {
    enabled: boolean;
    connected: boolean;
    disconnected_secs: number;
  };
  slots_summary: {
    ready: number;
    cooldown: number;
    open: number;
    total: number;
  };
  issues: HealthIssueItem[];
  recent_heals: HealEventItem[];
}

export interface TriggerHealResponse {
  actions: HealEventItem[];
  health: HealthDetailsResponse;
}

export interface SlotStatus {
  slot_id: string;
  provider_kind: string;
  driver?: string | null;
  model_family: string;
  model: string;
  quota_pool?: string;
  weight?: number;
  max_concurrency?: number;
  in_flight?: number;
  window_5h_call_cap?: number | null;
  daily_call_cap?: number | null;
  daily_token_cap?: number | null;
  calls_5h?: number;
  tokens_5h?: number;
  calls_24h?: number;
  tokens_24h?: number;
  spent_today_usd?: number;
  daily_cap_usd?: number | null;
  circuit_state: 'CLOSED' | 'COOLDOWN' | 'HALF_OPEN' | 'OPEN';
  cooldown_until?: number | null;
  cooldown_remaining_secs?: number | null;
  failure_streak: number;
  last_used_at?: number | null;
  last_error?: string | null;
}

export interface PoolUsageSummary {
  quota_pool: string;
  slot_count: number;
  in_flight: number;
  calls_5h: number;
  tokens_5h: number;
  calls_24h: number;
  tokens_24h: number;
  cost_24h_usd: number;
}

/** One measured subscription window (read from the harness itself, never estimated). */
export interface QuotaWindow {
  window: string;
  used_percent: number;
  resets_at: number | null;
  source: string;
  observed_at: number;
}

export interface DriverQuota {
  driver: string;
  /** Account the reading belongs to (Claude profile e-mail); null when the CLI has one account. */
  account?: string | null;
  windows: QuotaWindow[];
}

export interface GoalItem {
  goal_id: string;
  title: string;
  description: string;
  status: 'ACTIVE' | 'PAUSED' | 'DONE' | 'FAILED';
  project_id?: string | null;
  thread_id?: string | null;
  role_profile: string;
  check_interval_secs: number;
  next_check_at: number;
  last_check_at?: number | null;
  milestones: unknown[];
  state: Record<string, unknown>;
  last_summary?: string | null;
  notify_whatsapp: boolean;
  category?: string;
  icon_key?: string;
  next_action?: string | null;
  library_item_id?: string | null;
  space_id?: string | null;
  pinned?: boolean;
  updated_at: number;
}

export type CompanionCategory = 'sales' | 'content' | 'product' | 'ops' | 'personal' | 'learning';

export interface CompanionIdea {
  idea_id: string;
  title: string;
  summary: string;
  category: CompanionCategory | string;
  icon_key: string;
  action_prompt: string;
  source_refs: string[];
  confidence: number;
  status: 'OPEN' | 'PREPARING' | 'READY' | 'ACCEPTED' | 'SNOOZED' | 'DISMISSED' | 'EXPIRED';
  library_item_id?: string | null;
  thread_id?: string | null;
  goal_id?: string | null;
  space_id?: string | null;
  feedback_note?: string | null;
  snoozed_until?: number | null;
  expires_at: number;
  created_at: number;
  updated_at: number;
}

export interface FeedItem {
  item_id: string;
  kind: 'recap_morning' | 'recap_evening' | 'insight' | 'alert' | 'milestone' | 'learning';
  title: string;
  body_md: string;
  category: string;
  icon_key: string;
  priority: 'normal' | 'high' | string;
  linked_goal_id?: string | null;
  linked_idea_id?: string | null;
  linked_library_id?: string | null;
  linked_approval_id?: string | null;
  space_id?: string | null;
  read_at?: number | null;
  pinned: boolean;
  created_at: number;
}

export interface LibraryItem {
  item_id: string;
  title: string;
  kind: 'draft' | 'script' | 'decision_sheet' | 'briefing' | 'plan' | 'audit' | 'note';
  category: string;
  summary: string;
  content_md?: string;
  last_edited_diff?: string | null;
  source: 'companion' | 'external' | 'chat' | string;
  source_path?: string | null;
  status: 'DRAFT' | 'READY' | 'APPROVED' | 'ARCHIVED';
  goal_id?: string | null;
  idea_id?: string | null;
  thread_id?: string | null;
  space_id?: string | null;
  pinned: boolean;
  created_at: number;
  updated_at: number;
}

export interface CompanionLearning {
  learning_id: string;
  kind: 'preference' | 'voice_rule' | 'priority' | 'anti_pattern' | 'rhythm';
  statement: string;
  evidence: string;
  category: string;
  confidence: number;
  weight: number;
  active: boolean;
  created_at: number;
  updated_at: number;
}

export interface SpaceItem {
  space_id: string;
  name: string;
  icon_key: string;
  description: string;
  sort_order: number;
}

export interface CompanionOverviewResponse {
  main_thread_id: string;
  unread_feed_count: number;
  open_ideas_count: number;
  ready_ideas_count: number;
  pending_approvals_count: number;
  active_goals_count: number;
  last_pulse_at?: number | null;
  /** False until the owner sets a signals script: no briefings and no Ideas without one. */
  signals_configured?: boolean;
  feed: FeedItem[];
  ideas: CompanionIdea[];
  goals: GoalItem[];
  library: LibraryItem[];
  learnings: CompanionLearning[];
  spaces: SpaceItem[];
}

export interface PulseReportResponse {
  status: string;
  kind: string;
  harvested_sources: number;
  library_mirrored: number;
  ideas_created: number;
  feed_published: boolean;
  goals_updated: number;
}

export interface IdeaActionOutcome {
  idea_id: string;
  status: CompanionIdea['status'];
  library_item_id?: string | null;
  thread_id?: string | null;
  learning_created: boolean;
}

export interface TriggerItem {
  trigger_id: string;
  name: string;
  kind: 'webhook' | 'command_watch';
  config: Record<string, unknown>;
  action_prompt: string;
  role_profile: string;
  goal_id?: string | null;
  cooldown_secs: number;
  last_fired_at?: number | null;
  enabled: boolean;
}

export interface RoleRoute {
  role: string;
  strategy: string;
  chain: string[];
}

export interface TaskItem {
  task_id: string;
  root_task_id: string;
  parent_task_id?: string | null;
  project_id?: string | null;
  role: string;
  objective: string;
  assigned_slot?: string | null;
  author_family?: string | null;
  status: string;
  depth: number;
  worktree_path?: string | null;
  branch_name?: string | null;
  review_round: number;
  resume_at?: number | null;
  created_at: number;
  updated_at: number;
}

export interface LedgerEvent {
  seq_id: number;
  task_id: string;
  event_type: string;
  payload: unknown;
  tokens_in: number;
  tokens_out: number;
  created_at: number;
  /** Sent again for context on the first connection: do not reload data for it. */
  replay?: boolean;
}

/** Ephemeral live frame from the `live` SSE event (never persisted in the ledger). */
export interface AssistantPartialFrame {
  event_type: 'ASSISTANT_PARTIAL';
  task_id: string;
  thread_id: string | null;
  swarm_id?: string | null;
  node_key?: string | null;
  source: string;
  /** Speech so far in the current model step, DLP-redacted, tail-clipped. */
  text: string;
  /** The turn stopped writing; `phase` says how. */
  done: boolean;
  phase?: 'writing' | 'paused' | 'done' | 'failed';
  step?: number;
  /** What earlier steps of the turn said, oldest first. */
  notes?: string[];
  /** The beginning of `text` was cut. */
  clipped?: boolean;
}

/** Sent on connecting: every turn being written right now, with its text so far. */
export interface LiveSyncFrame {
  event_type: 'LIVE_SYNC';
  turns: AssistantPartialFrame[];
}

export interface TaskDiff {
  task_id: string;
  has_worktree: boolean;
  worktree_path?: string;
  branch_name?: string | null;
  files_changed: string[];
  patch: string;
  truncated: boolean;
}

export interface ApprovalItem {
  approval_id: string;
  short_code?: string;
  task_id: string;
  thread_id?: string | null;
  tool_name: string;
  action_summary: string;
  args_redacted: string;
  risk_reason: string;
  decision: string;
  created_at: number;
}

export interface ThreadSummary {
  thread_id: string;
  channel: string;
  title?: string | null;
  pinned_slot?: string | null;
  autonomy_mode: 'balanced' | 'auto';
  thread_kind?: 'main' | 'side';
  space_id?: string | null;
  pinned?: boolean;
  summary: string;
  updated_at: number;
}

export interface ThreadMessage {
  msg_id: number;
  role: 'user' | 'assistant' | 'system';
  content: string;
  slot_id?: string | null;
  task_id?: string | null;
  tokens_in: number;
  tokens_out: number;
  created_at: number;
}

export interface MemoryHit {
  doc_id: string;
  scope: string;
  title: string;
  snippet: string;
  score: number;
}

export interface CronItem {
  cron_id: string;
  name: string;
  kind: 'script' | 'agent';
  schedule_expr: string;
  project_id?: string | null;
  role_profile: string;
  enabled: boolean;
  last_status?: string | null;
  last_output_preview?: string | null;
  last_run_at?: number | null;
  next_run_at: number;
}

export interface ProjectCounts {
  claude: number;
  antigravity: number;
  codex: number;
  grok?: number;
  total: number;
}

export interface ProjectInfo {
  project_id: string;
  name?: string;
  repo_path: string;
  configured?: boolean;
  is_git_repo?: boolean;
  managed?: boolean;
  test_cmd?: string | null;
  lint_cmd?: string | null;
  last_activity_at?: number;
  counts?: ProjectCounts;
  sources?: string[];
}

export interface ArchivedProjectEntry {
  archived_at: number;
  reason?: string | null;
}

export interface ArchiveSuggestionItem {
  project_id: string;
  project_name: string;
  reason_code: 'finished_clean' | 'stale_clean' | string;
  reason: string;
  evidence: string[];
  last_activity_at: number;
  completed_swarms: number;
  completed_tasks: number;
}

export type FollowUpDomain =
  | 'security'
  | 'bugs'
  | 'performance'
  | 'release'
  | 'content'
  | 'followup';

export interface FollowUpSuggestionItem {
  suggestion_id: string;
  project_id: string;
  project_name: string;
  kind: string;
  domain: FollowUpDomain | string;
  recommended_mode: 'review' | 'swarm' | 'chat' | string;
  swarm_id?: string | null;
  node_key?: string | null;
  title: string;
  reason: string;
  action_prompt: string;
  evidence: string[];
  matched_keywords: string[];
  base_score: number;
  fuzzy_score: number;
  final_score: number;
  updated_at: number;
}

export interface ProjectRadarResponse {
  generated_at: number;
  query?: string | null;
  archived: Record<string, ArchivedProjectEntry>;
  archive_suggestions: ArchiveSuggestionItem[];
  follow_ups: FollowUpSuggestionItem[];
}

export interface HarnessOverview {
  harness_md_present: boolean;
  skills_count: number;
  sample_skills: string[];
  tools: { name: string; available: boolean; path?: string | null }[];
  cache_policy: {
    stable_system_prefix: boolean;
    thread_affinity_ttl_secs: number;
    lcc_enabled: boolean;
  };
}

export type ExternalSource = 'claude-code' | 'antigravity' | 'codex-cli' | 'grok-build';

export interface ClaudeProfileInfo {
  id: string;
  dir_name: string;
}

export interface ExternalSession {
  source: ExternalSource | string;
  session_id: string;
  project_id: string;
  project: string;
  repo_path: string;
  title: string;
  updated_at: number;
  size_bytes: number;
  message_count?: number | null;
  resumable?: boolean;
  profile?: string | null;
}

export interface ExternalMessage {
  role: 'user' | 'assistant' | 'system' | string;
  content: string;
  timestamp?: string | null;
  model?: string | null;
  tools: string[];
}

export interface ExternalTranscript {
  source: string;
  session_id: string;
  project_id: string;
  repo_path: string;
  title: string;
  messages: ExternalMessage[];
  truncated: boolean;
}

export interface ExternalTurnResponse {
  task_id: string;
  source: string;
  session_id: string;
  handed_off_from?: string | null;
  project_id: string;
  repo_path: string;
  reply: string;
  usage?: {
    input_tokens: number;
    output_tokens: number;
    cache_read_tokens: number;
  };
}

export interface ExternalTurnQueuedResponse {
  task_id: string;
  status: string;
  queued?: boolean;
  source: string;
  session_id?: string | null;
  handed_off_from?: string | null;
  project_id: string;
  repo_path: string;
}

export interface ExternalTurnCapacity {
  max_concurrent: number;
  max_per_bucket: number;
  max_queued: number;
  active: number;
  queued: number;
  available: number;
}

export interface ActiveExternalTurn {
  task_id: string;
  source: string;
  project_id: string;
  session_id?: string | null;
  handed_off_from?: string | null;
  prompt_snippet: string;
  stage: string;
  bucket?: string | null;
  last_tool?: string | null;
  /** Newest tool steps, oldest first (daemon caps the list; see steps_dropped). */
  steps?: TurnStep[];
  steps_dropped?: number;
  partial_reply?: string | null;
  started_at: number;
  updated_at: number;
}

export interface TurnStep {
  tool: string;
  /** Short DLP-redacted target: file name, command head or quoted pattern. */
  target?: string | null;
  at_ms: number;
  /** Set here for a call that did not run: held for the owner's decision, or refused. */
  held?: 'waiting' | 'denied';
}

export interface CompletedExternalTurn {
  task_id: string;
  source: string;
  project_id: string;
  session_id?: string | null;
  handed_off_from?: string | null;
  status: 'DONE' | 'FAILED' | 'CANCELLED' | string;
  reply?: string | null;
  error?: string | null;
  finished_at: number;
}

export interface TokenWindowTelemetry {
  calls: number;
  tokens_in: number;
  tokens_out: number;
  cache_read_tokens: number;
  cache_write_tokens?: number;
  cache_hit_ratio: number;
  cost_usd: number;
}

export interface TokenTelemetryResponse {
  window_24h: TokenWindowTelemetry;
  window_7d: TokenWindowTelemetry;
  crons_summary: {
    script_total: number;
    script_enabled: number;
    agent_total: number;
    agent_enabled: number;
    zero_token_runs_24h: number;
  };
  by_pool: {
    quota_pool: string;
    calls_5h: number;
    tokens_5h: number;
    calls_24h: number;
    tokens_24h: number;
    cost_24h_usd: number;
  }[];
  cache_policy: {
    stable_system_prefix: boolean;
    thread_affinity_ttl_secs: number;
    lcc_available: boolean;
  };
}

export interface ComposerOptimizeResponse {
  optimized_text: string;
  original_chars: number;
  optimized_chars: number;
  estimated_tokens_before: number;
  estimated_tokens_after: number;
  estimated_tokens_saved: number;
  method: 'lcc' | 'prune' | 'unchanged';
}

export interface McpToolItem {
  server?: string;
  name: string;
  description?: string;
}

export interface McpToolsResponse {
  servers: string[];
  tools: McpToolItem[];
}

const TOKEN_KEY = 'theonebot_daemon_token';
const LEGACY_TOKEN_KEY = 'nexus_daemon_token';
const MANUAL_LOGOUT_KEY = 'theonebot_manual_logout';

// In-memory override used only when `localStorage` rejects writes so an old
// value in `localStorage` can never shadow a freshly saved or cleared token.
let inMemoryToken: string | null = null;

function clearSessionCopies(): void {
  try {
    sessionStorage.removeItem(TOKEN_KEY);
    sessionStorage.removeItem(LEGACY_TOKEN_KEY);
  } catch {
    // Ignore storage cleanup errors.
  }
}

function readStoredToken(): string {
  if (inMemoryToken !== null) return inMemoryToken;

  // Native macOS WKWebView injects the local daemon token into memory strictly for 127.0.0.1:4747.
  const nativeTok = getNativeBootstrap()?.token?.trim();
  if (nativeTok) {
    return nativeTok;
  }

  let persistent: string | null = null;
  let legacyPersistent: string | null = null;
  try {
    persistent = localStorage.getItem(TOKEN_KEY);
    if (!persistent) {
      legacyPersistent = localStorage.getItem(LEGACY_TOKEN_KEY);
    }
  } catch {
    // Fall back to sessionStorage if localStorage is blocked.
  }

  if (persistent) {
    // Remove any stale per-tab sessionStorage copy so another tab's logout
    // cannot be resurrected by an older session copy.
    clearSessionCopies();
    return persistent;
  }

  if (legacyPersistent) {
    try {
      localStorage.setItem(TOKEN_KEY, legacyPersistent);
      localStorage.removeItem(LEGACY_TOKEN_KEY);
    } catch {
      // Keep returning the valid legacy token even if localStorage is full.
    }
    clearSessionCopies();
    return legacyPersistent;
  }

  try {
    const session = sessionStorage.getItem(TOKEN_KEY) ?? sessionStorage.getItem(LEGACY_TOKEN_KEY);
    if (session) {
      try {
        localStorage.setItem(TOKEN_KEY, session);
        clearSessionCopies();
      } catch {
        // Keep session value if localStorage is unavailable or full.
      }
      return session;
    }
  } catch {
    // Ignore storage read errors.
  }
  return '';
}

export function bootstrapTokenFromUrl(): string {
  // Accept token only from URL fragment (`#token=...`) which browsers never send
  // to HTTP servers or reverse proxies, then immediately strip it from history.
  const hash = window.location.hash.replace(/^#/, '');
  if (hash) {
    const params = new URLSearchParams(hash);
    const hashToken = params.get('token')?.trim();
    if (hashToken) {
      saveToken(hashToken);
      params.delete('token');
      const rest = params.toString();
      const nextUrl = `${window.location.pathname}${window.location.search}${rest ? `#${rest}` : ''}`;
      window.history.replaceState({}, '', nextUrl);
      return hashToken;
    }
  }
  return readStoredToken();
}

export function saveToken(token: string): void {
  const clean = token.trim();
  inMemoryToken = null;
  try {
    localStorage.removeItem(LEGACY_TOKEN_KEY);
    if (clean) {
      localStorage.setItem(TOKEN_KEY, clean);
    } else {
      localStorage.removeItem(TOKEN_KEY);
    }
    clearSessionCopies();
    return;
  } catch {
    // localStorage rejected the write (e.g. quota exceeded or strict privacy).
    // Clear any stale localStorage keys so they cannot shadow the fallback,
    // and pin the new value in memory for this tab.
    inMemoryToken = clean;
    try {
      localStorage.removeItem(TOKEN_KEY);
      localStorage.removeItem(LEGACY_TOKEN_KEY);
    } catch {
      // Ignore cleanup failure; `inMemoryToken` still takes precedence.
    }
    try {
      sessionStorage.removeItem(LEGACY_TOKEN_KEY);
      if (clean) {
        sessionStorage.setItem(TOKEN_KEY, clean);
      } else {
        sessionStorage.removeItem(TOKEN_KEY);
      }
    } catch {
      // Ignore sessionStorage write errors; `inMemoryToken` retains the state.
    }
  }
}

export function getToken(): string {
  return readStoredToken();
}

export function getManualLogout(): boolean {
  try {
    return sessionStorage.getItem(MANUAL_LOGOUT_KEY) === '1';
  } catch {
    return false;
  }
}

export function setManualLogoutFlag(loggedOut: boolean): void {
  try {
    if (loggedOut) {
      sessionStorage.setItem(MANUAL_LOGOUT_KEY, '1');
    } else {
      sessionStorage.removeItem(MANUAL_LOGOUT_KEY);
    }
  } catch {
    // Ignore sessionStorage errors.
  }
}

export interface TailscaleAuthResult {
  token: string;
  user: string;
  name?: string | null;
  via: string;
}

/** True when the page is open on the computer that runs the daemon. */
export function isLocalHost(host = window.location.hostname): boolean {
  return (
    host === 'localhost' ||
    host.endsWith('.localhost') ||
    host === '[::1]' ||
    /^127(\.\d{1,3}){3}$/.test(host)
  );
}

export async function tailscaleLogin(timeoutMs = 4000): Promise<TailscaleAuthResult | null> {
  const controller = new AbortController();
  const timer = window.setTimeout(() => controller.abort(), timeoutMs);
  try {
    const res = await fetch('/api/v1/auth/tailscale', {
      method: 'POST',
      headers: { 'X-Theonebot-Auth': 'tailscale' },
      cache: 'no-store',
      signal: controller.signal,
    });
    if (!res.ok) return null;
    const data = (await res.json()) as Partial<TailscaleAuthResult>;
    if (typeof data.token === 'string' && data.token.trim().length > 0) {
      return {
        token: data.token.trim(),
        user: typeof data.user === 'string' ? data.user : '',
        name: data.name ?? null,
        via: typeof data.via === 'string' ? data.via : 'tailscale',
      };
    }
    return null;
  } catch {
    return null;
  } finally {
    window.clearTimeout(timer);
  }
}

// --- First-run checklist and remote access ---------------------------------

export type CliLoginState = 'logged_in' | 'logged_out' | 'unknown';

export interface OnboardingCli {
  id: string;
  name: string;
  binary: string;
  docs_url: string;
  install_cmd: string;
  login_cmd: string;
  installed: boolean;
  version?: string | null;
  login: CliLoginState;
}

export interface OnboardingStatus {
  clis: OnboardingCli[];
  os: string;
}

export interface LoginSessionView {
  status: 'running' | 'succeeded' | 'failed';
  auth_url?: string | null;
  device_code?: string | null;
  error?: string | null;
}

export type AccountKind = 'cli_sub' | 'http_api' | 'local';
export type AccountProvider = 'anthropic' | 'gemini' | 'openai-compat';

export interface AccountSummary {
  id: string;
  kind: AccountKind;
  driver?: string | null;
  provider?: AccountProvider | null;
  model: string;
  model_family: string;
  binary?: string | null;
  profile_dir?: string | null;
  base_url?: string | null;
  key_ref?: string | null;
  secret_configured?: boolean | null;
  quota_pool: string;
  weight: number;
  max_concurrency?: number | null;
  daily_cap_usd?: number | null;
  window_5h_call_cap?: number | null;
  daily_call_cap?: number | null;
  roles: string[];
  removable: boolean;
  login_cmd?: string | null;
  supports_browser_login: boolean;
  supports_project_sync: boolean;
  trusted_workspaces?: number | null;
  linked_memories?: number | null;
  login_session?: LoginSessionView | null;
  circuit_state: SlotStatus['circuit_state'];
  failure_streak: number;
  last_error?: string | null;
}

export interface AccountsListResponse {
  accounts: AccountSummary[];
  available_roles: string[];
}

export interface CreateAccountPayload {
  id?: string;
  kind: AccountKind;
  driver?: string;
  binary?: string;
  profile_mode?: 'default' | 'isolated';
  profile_slug?: string;
  profile_dir?: string;
  share_from_default?: boolean;
  provider?: AccountProvider;
  model_family?: string;
  model?: string;
  base_url?: string;
  api_key?: string;
  quota_pool?: string;
  weight?: number;
  max_concurrency?: number;
  daily_cap_usd?: number;
  window_5h_call_cap?: number;
  daily_call_cap?: number;
  roles?: string[];
  make_primary?: boolean;
}

export interface CreateAccountResponse {
  ok: boolean;
  id: string;
  kind: AccountKind;
  roles: string[];
  synced?: {
    trusted_workspaces: number;
    linked_memories: number;
    history_seeded: boolean;
  } | null;
}

export interface CheckAccountResponse {
  id: string;
  kind: AccountKind;
  ok: boolean;
  status: string;
  installed?: boolean;
  version?: string | null;
  login?: CliLoginState;
  login_cmd?: string;
  supports_browser_login?: boolean;
  models?: string[];
  http_status?: number;
  detail?: string | null;
}

export interface LoginAccountResponse {
  started: boolean;
  completed?: boolean;
  supports_browser_login?: boolean;
  auth_url?: string | null;
  device_code?: string | null;
  login_cmd?: string;
  error?: string;
}

export interface SyncAccountProjectsResponse {
  ok: boolean;
  id: string;
  trusted_workspaces: number;
  linked_memories: number;
  history_seeded: boolean;
}

export interface LocalServerDiscovery {
  preset: 'ollama' | 'lmstudio';
  name: string;
  base_url: string;
  reachable: boolean;
  models: string[];
}

export interface DiscoverLocalResponse {
  servers: LocalServerDiscovery[];
}

export interface PairedDevice {
  id: string;
  label: string;
  created_at: number;
  expires_at: number;
  via: string;
}

export interface RemoteStatus {
  tailscale: {
    installed: boolean;
    running: boolean;
    logged_in: boolean;
    backend_state: string | null;
    login_url: string | null;
    magic_dns: boolean;
    https_enabled: boolean;
    https_admin_url: string;
    dns_name: string | null;
    serve_enabled: boolean;
    /** theONEBOT added the Serve mounts itself (so it may remove them). */
    serve_managed: boolean;
    serve_port: number | null;
    funnel_warning: boolean;
    no_free_port: boolean;
    auto_login: boolean;
    url: string | null;
    error: string | null;
  };
  lan: { enabled: boolean; url: string | null; candidate_ip: string | null };
  devices: PairedDevice[];
  daemon_port: number;
}

export interface PairResponse {
  url: string;
  link: string;
  qr_svg: string | null;
  expires_in: number;
}

/** Error body from remote-access routes: `{error, action_url?}`. */
export function parseRemoteError(e: unknown): { message: string; actionUrl: string | null } {
  if (e instanceof ApiError) {
    try {
      const body = JSON.parse(e.message) as { error?: string; action_url?: string | null };
      return { message: body.error ?? e.message, actionUrl: body.action_url ?? null };
    } catch {
      return { message: e.message, actionUrl: null };
    }
  }
  return { message: e instanceof Error ? e.message : String(e), actionUrl: null };
}

/**
 * Reads a single-use pairing code from the URL fragment (`#pair=...`, from the
 * QR code) and strips it from history right away.
 */
export function takePairCodeFromUrl(): string | null {
  const hash = window.location.hash.replace(/^#/, '');
  if (!hash) return null;
  const params = new URLSearchParams(hash);
  const code = params.get('pair')?.trim();
  if (!code) return null;
  params.delete('pair');
  const rest = params.toString();
  window.history.replaceState(
    {},
    '',
    `${window.location.pathname}${window.location.search}${rest ? `#${rest}` : ''}`,
  );
  return code;
}

function deviceLabel(): string {
  const ua = navigator.userAgent;
  if (/iPhone/i.test(ua)) return 'iPhone';
  if (/iPad/i.test(ua)) return 'iPad';
  if (/Android/i.test(ua)) return 'Android';
  return translate(onboardingMsg, 'browserDevice');
}

export async function redeemPairCode(code: string): Promise<string | null> {
  try {
    const res = await fetch('/api/v1/auth/pair', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json', 'X-Theonebot-Auth': 'pair' },
      body: JSON.stringify({ code, label: deviceLabel() }),
      cache: 'no-store',
    });
    if (!res.ok) return null;
    const data = (await res.json()) as { token?: string };
    return typeof data.token === 'string' && data.token ? data.token : null;
  } catch {
    return null;
  }
}

export class ApiError extends Error {
  status: number;
  constructor(status: number, message: string) {
    super(message);
    this.status = status;
  }
}

async function request<T>(path: string, init?: RequestInit): Promise<T> {
  const token = getToken();
  const headers = new Headers(init?.headers);
  if (token) {
    headers.set('Authorization', `Bearer ${token}`);
  }
  if (init?.body && !headers.has('Content-Type')) {
    headers.set('Content-Type', 'application/json');
  }
  const res = await fetch(path, { ...init, headers });
  if (!res.ok) {
    const text = await res.text();
    throw new ApiError(res.status, text || `HTTP ${res.status}`);
  }
  return (await res.json()) as T;
}

export const api = {
  onboarding: () => request<OnboardingStatus>('/api/v1/onboarding/status'),
  accounts: () => request<AccountsListResponse>('/api/v1/accounts'),
  createAccount: (payload: CreateAccountPayload) =>
    request<CreateAccountResponse>('/api/v1/accounts', {
      method: 'POST',
      body: JSON.stringify(payload),
    }),
  deleteAccount: (id: string) =>
    request<{ ok: boolean; deleted: string }>(`/api/v1/accounts/${encodeURIComponent(id)}`, {
      method: 'DELETE',
    }),
  checkAccount: (id: string) =>
    request<CheckAccountResponse>(`/api/v1/accounts/${encodeURIComponent(id)}/check`, {
      method: 'POST',
    }),
  loginAccount: (id: string, body?: { email?: string; device_auth?: boolean }) =>
    request<LoginAccountResponse>(`/api/v1/accounts/${encodeURIComponent(id)}/login`, {
      method: 'POST',
      body: JSON.stringify(body ?? {}),
    }),
  syncAccountProjects: (id: string) =>
    request<SyncAccountProjectsResponse>(`/api/v1/accounts/${encodeURIComponent(id)}/sync-projects`, {
      method: 'POST',
      body: JSON.stringify({}),
    }),
  discoverLocalModels: () =>
    request<DiscoverLocalResponse>('/api/v1/accounts/discover-local', {
      method: 'POST',
    }),
  remoteStatus: () => request<RemoteStatus>('/api/v1/remote/status'),
  remoteTailscaleEnable: () =>
    request<RemoteStatus>('/api/v1/remote/tailscale/enable', { method: 'POST' }),
  remoteTailscaleDisable: () =>
    request<RemoteStatus>('/api/v1/remote/tailscale/disable', { method: 'POST' }),
  remotePair: (via: 'tailscale' | 'lan') =>
    request<PairResponse>('/api/v1/remote/pair', {
      method: 'POST',
      body: JSON.stringify({ via }),
    }),
  remoteRevokeDevice: (id: string) =>
    request<{ ok: boolean }>(`/api/v1/remote/devices/${encodeURIComponent(id)}`, {
      method: 'DELETE',
    }),
  remoteLanEnable: () =>
    request<{ enabled: boolean; url: string }>('/api/v1/remote/lan/enable', { method: 'POST' }),
  remoteLanDisable: () =>
    request<{ enabled: boolean }>('/api/v1/remote/lan/disable', { method: 'POST' }),
  health: () => request<HealthInfo>('/api/v1/health'),
  healthDetails: () => request<HealthDetailsResponse>('/api/v1/health/details'),
  triggerHeal: () =>
    request<TriggerHealResponse>('/api/v1/health/heal', {
      method: 'POST',
    }),
  slots: () => request<{ slots: SlotStatus[]; pools?: PoolUsageSummary[] }>('/api/v1/slots'),
  quotas: () => request<{ quotas: DriverQuota[] }>('/api/v1/quotas'),
  /** Re-measures stale Claude accounts (one tiny request each, server-throttled), then returns quotas. */
  probeQuotas: () =>
    request<{ quotas: DriverQuota[]; measured?: string[] }>('/api/v1/quotas/probe', { method: 'POST' }),
  resetSlot: (id: string) =>
    request<{ slot_id: string }>(`/api/v1/slots/${encodeURIComponent(id)}/reset`, {
      method: 'POST',
    }),
  routing: () =>
    request<{
      global: { max_delegation_depth: number; max_review_rounds: number; default_task_budget_usd: number };
      roles: RoleRoute[];
    }>('/api/v1/routing'),
  projects: () => request<{ projects: ProjectInfo[]; active_worktrees: string[] }>('/api/v1/projects'),
  createProject: (body: {
    name: string;
    repo_path?: string;
    init_git?: boolean;
    test_cmd?: string;
    lint_cmd?: string;
  }) =>
    request<{ project: ProjectInfo }>('/api/v1/projects', {
      method: 'POST',
      body: JSON.stringify(body),
    }),
  deleteCustomProject: (projectId: string) =>
    request<{ deleted: string }>(`/api/v1/projects/${encodeURIComponent(projectId)}`, {
      method: 'DELETE',
    }),
  projectRadar: (params?: { q?: string; projectId?: string; limit?: number; fresh?: boolean }) => {
    const qs = new URLSearchParams();
    if (params?.q) qs.set('q', params.q);
    if (params?.projectId) qs.set('project_id', params.projectId);
    if (params?.limit) qs.set('limit', String(params.limit));
    if (params?.fresh) qs.set('fresh', 'true');
    const suffix = qs.toString() ? `?${qs.toString()}` : '';
    return request<ProjectRadarResponse>(`/api/v1/projects/radar${suffix}`);
  },
  setProjectArchive: (projectId: string, archived: boolean, reason?: string) =>
    request<{ project_id: string; archived: boolean }>(
      `/api/v1/projects/${encodeURIComponent(projectId)}/archive`,
      {
        method: 'POST',
        body: JSON.stringify({ archived, reason }),
      },
    ),
  dismissArchiveSuggestion: (projectId: string, days?: number) =>
    request<{ project_id: string; dismissed_until: number }>(
      `/api/v1/projects/${encodeURIComponent(projectId)}/archive-suggestion/dismiss`,
      {
        method: 'POST',
        body: JSON.stringify({ days }),
      },
    ),
  projectSessions: (projectId: string, source?: string, limit = 120, profile?: string) => {
    const params = new URLSearchParams({ limit: String(limit) });
    if (source) params.set('source', source);
    if (profile) params.set('profile', profile);
    return request<{
      project: ProjectInfo;
      sessions: ExternalSession[];
      claude_profiles?: ClaudeProfileInfo[];
    }>(
      `/api/v1/projects/${encodeURIComponent(projectId)}/sessions?${params.toString()}`,
    );
  },
  harness: () => request<HarnessOverview>('/api/v1/harness'),
  externalSessions: (limit = 200, projectId?: string, source?: string, profile?: string) => {
    const params = new URLSearchParams({ limit: String(limit) });
    if (projectId) params.set('project_id', projectId);
    if (source) params.set('source', source);
    if (profile) params.set('profile', profile);
    return request<{
      sessions: ExternalSession[];
      claude_profiles?: ClaudeProfileInfo[];
    }>(`/api/v1/sessions/external?${params.toString()}`);
  },
  externalSessionMessages: (source: string, sessionId: string) =>
    request<ExternalTranscript>(
      `/api/v1/sessions/external/${encodeURIComponent(source)}/${encodeURIComponent(sessionId)}/messages`,
    ),
  sendExternalSession: (body: {
    source: ExternalSource;
    project_id: string;
    session_id?: string | null;
    message: string;
    notify_whatsapp?: boolean;
    profile?: string;
  }) =>
    request<ExternalTurnResponse>('/api/v1/sessions/external/send', {
      method: 'POST',
      body: JSON.stringify(body),
    }),
  sendExternalSessionAsync: (body: {
    source: ExternalSource;
    project_id: string;
    session_id?: string | null;
    message: string;
    notify_whatsapp?: boolean;
    profile?: string;
  }) =>
    request<ExternalTurnQueuedResponse>('/api/v1/sessions/external/send', {
      method: 'POST',
      body: JSON.stringify({ ...body, background: true }),
    }),
  activeExternalTurns: () =>
    request<{
      active: ActiveExternalTurn[];
      recent: CompletedExternalTurn[];
      capacity?: ExternalTurnCapacity;
    }>('/api/v1/sessions/external/active'),
  tasks: () => request<{ tasks: TaskItem[] }>('/api/v1/tasks'),
  launchCodeTask: (projectId: string, objective: string, requireMergeApproval = true) =>
    request<{ task_id: string; project_id: string; status: string }>('/api/v1/tasks/code', {
      method: 'POST',
      body: JSON.stringify({
        project_id: projectId,
        objective,
        require_merge_approval: requireMergeApproval,
      }),
    }),
  taskEvents: (id: string) =>
    request<{ task_id: string; events: LedgerEvent[] }>(`/api/v1/tasks/${encodeURIComponent(id)}/events`),
  taskDiff: (id: string) => request<TaskDiff>(`/api/v1/tasks/${encodeURIComponent(id)}/diff`),
  cancelTask: (id: string) =>
    request<{ cancelled_count: number }>(`/api/v1/tasks/${encodeURIComponent(id)}/cancel`, {
      method: 'POST',
    }),
  approvals: () => request<{ approvals: ApprovalItem[] }>('/api/v1/approvals'),
  decideApproval: (id: string, decision: 'APPROVED' | 'REJECTED', grantSession = false) =>
    request<{ approval_id: string; decision: string; message?: string }>(
      `/api/v1/approvals/${encodeURIComponent(id)}`,
      {
        method: 'POST',
        body: JSON.stringify({ decision, via: 'dashboard', grant_session: grantSession }),
      },
    ),
  goals: () => request<{ goals: GoalItem[] }>('/api/v1/goals'),
  createGoal: (body: {
    title: string;
    description?: string;
    project_id?: string | null;
    check_interval_secs?: number;
    notify_whatsapp?: boolean;
  }) =>
    request<{ goal_id: string; status: string }>('/api/v1/goals', {
      method: 'POST',
      body: JSON.stringify(body),
    }),
  patchGoal: (
    id: string,
    body: { status?: GoalItem['status']; run_now?: boolean; summary?: string },
  ) =>
    request<{ goal_id: string; updated: boolean }>(`/api/v1/goals/${encodeURIComponent(id)}`, {
      method: 'PATCH',
      body: JSON.stringify(body),
    }),
  triggers: () => request<{ triggers: TriggerItem[] }>('/api/v1/triggers'),
  createTrigger: (body: {
    name: string;
    kind: 'webhook' | 'command_watch';
    config?: Record<string, unknown>;
    action_prompt: string;
    cooldown_secs?: number;
  }) =>
    request<{ trigger_id: string; webhook_url: string }>('/api/v1/triggers', {
      method: 'POST',
      body: JSON.stringify(body),
    }),
  patchTrigger: (id: string, enabled: boolean) =>
    request<{ trigger_id: string; enabled: boolean }>(
      `/api/v1/triggers/${encodeURIComponent(id)}`,
      {
        method: 'PATCH',
        body: JSON.stringify({ enabled }),
      },
    ),
  fireTrigger: (id: string, payload?: Record<string, unknown>) =>
    request<{ trigger_id: string; task_id: string; status: string }>(
      `/api/v1/triggers/${encodeURIComponent(id)}/fire`,
      {
        method: 'POST',
        body: JSON.stringify(payload ?? {}),
      },
    ),
  threads: () => request<{ threads: ThreadSummary[] }>('/api/v1/threads'),
  mainThread: () => request<{ thread: ThreadSummary }>('/api/v1/threads/main'),
  createThread: (
    title?: string,
    opts?: { thread_kind?: 'main' | 'side'; space_id?: string | null },
  ) =>
    request<{ thread_id: string; thread_kind?: 'main' | 'side' }>('/api/v1/threads', {
      method: 'POST',
      body: JSON.stringify({ title, ...opts }),
    }),
  patchThread: (id: string, body: { pinned_slot?: string | null; autonomy_mode?: 'balanced' | 'auto' }) =>
    request<{ thread_id: string }>(`/api/v1/threads/${encodeURIComponent(id)}`, {
      method: 'PATCH',
      body: JSON.stringify(body),
    }),
  threadMessages: (id: string) =>
    request<{ thread: ThreadSummary; messages: ThreadMessage[]; has_more?: boolean }>(
      `/api/v1/threads/${encodeURIComponent(id)}/messages?limit=150`,
    ),
  sendMessage: (id: string, message: string, role = 'chat', mirrorWhatsapp = false) =>
    request<{
      task_id: string;
      slot_id: string;
      reply: string;
      waiting_approval_id?: string | null;
      /** Set when the turn is parked (quota) and will resume by itself. */
      suspended_resume_at?: number | null;
      compacted: boolean;
      usage?: { input_tokens: number; output_tokens: number; cache_read_tokens: number };
    }>(`/api/v1/threads/${encodeURIComponent(id)}/message`, {
      method: 'POST',
      body: JSON.stringify({ message, role, mirror_whatsapp: mirrorWhatsapp }),
    }),
  searchMemory: (q: string) =>
    request<{ hits: MemoryHit[] }>(`/api/v1/memory/search?q=${encodeURIComponent(q)}&limit=10`),
  crons: () => request<{ crons: CronItem[] }>('/api/v1/crons'),
  runCron: (id: string) =>
    request<{ cron_id: string; started: boolean }>(
      `/api/v1/crons/${encodeURIComponent(id)}/run`,
      { method: 'POST' },
    ),
  ptys: () => request<{ sessions: string[] }>('/api/v1/pty'),
  spawnPty: (opts?: string | { taskId?: string; projectId?: string; sessionId?: string }) => {
    const payload =
      typeof opts === 'string'
        ? { task_id: opts }
        : {
            task_id: opts?.taskId,
            project_id: opts?.projectId,
            session_id: opts?.sessionId,
          };
    return request<{ session_id: string; cwd: string }>('/api/v1/pty/spawn', {
      method: 'POST',
      body: JSON.stringify(payload),
    });
  },
  streamTicket: (scope: 'stream' | 'pty', sessionId?: string) =>
    request<{ ticket: string; ttl_secs: number }>('/api/v1/stream-ticket', {
      method: 'POST',
      body: JSON.stringify({ scope, session_id: sessionId }),
    }),
  preferences: () =>
    request<{ preferences: UiPreferencesPayload; updated_at: number }>('/api/v1/preferences'),
  savePreferences: (payload: UiPreferencesPayload) =>
    request<{ preferences: UiPreferencesPayload; updated_at: number }>('/api/v1/preferences', {
      method: 'PUT',
      body: JSON.stringify(payload),
    }),
  language: () => request<{ language: Lang; chosen: boolean }>('/api/v1/language'),
  saveLanguage: (language: Lang) =>
    request<{ language: Lang; chosen: boolean }>('/api/v1/language', {
      method: 'PUT',
      body: JSON.stringify({ language }),
    }),
  tokenTelemetry: () => request<TokenTelemetryResponse>('/api/v1/telemetry/tokens'),
  optimizeComposer: (text: string, maxChars?: number) =>
    request<ComposerOptimizeResponse>('/api/v1/composer/optimize', {
      method: 'POST',
      body: JSON.stringify({ text, max_chars: maxChars }),
    }),
  transcribeVoice: (audio: Blob) =>
    request<{ text: string }>('/api/v1/voice/transcribe', {
      method: 'POST',
      headers: { 'Content-Type': audio.type || 'application/octet-stream' },
      body: audio,
    }),
  mcpTools:() => request<McpToolsResponse>('/api/v1/mcp/tools'),
  companionOverview: () => request<CompanionOverviewResponse>('/api/v1/companion/overview'),
  triggerCompanionPulse: (kind: 'manual' | 'morning' | 'midday' | 'evening' = 'manual', force = true) =>
    request<PulseReportResponse>('/api/v1/companion/pulse', {
      method: 'POST',
      body: JSON.stringify({ kind, force }),
    }),
  ideas: (status?: string, category?: string) => {
    const qs = new URLSearchParams();
    if (status) qs.set('status', status);
    if (category) qs.set('category', category);
    const suffix = qs.toString() ? `?${qs.toString()}` : '';
    return request<{ ideas: CompanionIdea[] }>(`/api/v1/ideas${suffix}`);
  },
  actOnIdea: (
    id: string,
    body: {
      action: 'prepare' | 'accept' | 'open_chat' | 'snooze' | 'dismiss';
      note?: string;
      snooze_hours?: number;
    },
  ) =>
    request<IdeaActionOutcome>(`/api/v1/ideas/${encodeURIComponent(id)}/act`, {
      method: 'POST',
      body: JSON.stringify(body),
    }),
  deleteIdea: (id: string) =>
    request<{ idea_id: string; deleted: boolean }>(`/api/v1/ideas/${encodeURIComponent(id)}`, {
      method: 'DELETE',
    }),
  feed: (kind?: string, unreadOnly = false) => {
    const qs = new URLSearchParams();
    if (kind) qs.set('kind', kind);
    if (unreadOnly) qs.set('unread_only', 'true');
    const suffix = qs.toString() ? `?${qs.toString()}` : '';
    return request<{ unread_count: number; feed: FeedItem[] }>(`/api/v1/feed${suffix}`);
  },
  markFeedRead: (id: string) =>
    request<{ item_id: string; read: boolean }>(`/api/v1/feed/${encodeURIComponent(id)}/read`, {
      method: 'POST',
    }),
  pinFeedItem: (id: string, pinned: boolean) =>
    request<{ item_id: string; pinned: boolean }>(`/api/v1/feed/${encodeURIComponent(id)}/pin`, {
      method: 'POST',
      body: JSON.stringify({ pinned }),
    }),
  library: (params?: { kind?: string; category?: string; source?: string; q?: string }) => {
    const qs = new URLSearchParams();
    if (params?.kind) qs.set('kind', params.kind);
    if (params?.category) qs.set('category', params.category);
    if (params?.source) qs.set('source', params.source);
    if (params?.q) qs.set('q', params.q);
    const suffix = qs.toString() ? `?${qs.toString()}` : '';
    return request<{ items: LibraryItem[] }>(`/api/v1/library${suffix}`);
  },
  libraryItem: (id: string) =>
    request<{ item: LibraryItem }>(`/api/v1/library/${encodeURIComponent(id)}`),
  createLibraryItem: (body: {
    title: string;
    kind?: LibraryItem['kind'];
    category?: string;
    content_md: string;
    summary?: string;
    status?: LibraryItem['status'];
    goal_id?: string | null;
    idea_id?: string | null;
    thread_id?: string | null;
  }) =>
    request<{ item_id: string }>('/api/v1/library', {
      method: 'POST',
      body: JSON.stringify(body),
    }),
  updateLibraryItem: (
    id: string,
    body: {
      title?: string;
      content_md?: string;
      status?: LibraryItem['status'];
      category?: string;
      pinned?: boolean;
    },
  ) =>
    request<{ item_id: string; updated: boolean }>(`/api/v1/library/${encodeURIComponent(id)}`, {
      method: 'PATCH',
      body: JSON.stringify(body),
    }),
  deleteLibraryItem: (id: string) =>
    request<{ item_id: string; deleted: boolean }>(`/api/v1/library/${encodeURIComponent(id)}`, {
      method: 'DELETE',
    }),
  learnings: () => request<{ learnings: CompanionLearning[] }>('/api/v1/learnings'),
  createLearning: (body: {
    kind?: CompanionLearning['kind'];
    statement: string;
    evidence?: string;
    category?: string;
  }) =>
    request<{ learning_id: string }>('/api/v1/learnings', {
      method: 'POST',
      body: JSON.stringify(body),
    }),
  updateLearning: (
    id: string,
    body: { statement?: string; active?: boolean; category?: string; weight?: number },
  ) =>
    request<{ learning_id: string; updated: boolean }>(
      `/api/v1/learnings/${encodeURIComponent(id)}`,
      {
        method: 'PATCH',
        body: JSON.stringify(body),
      },
    ),
  deleteLearning: (id: string) =>
    request<{ learning_id: string; deleted: boolean }>(
      `/api/v1/learnings/${encodeURIComponent(id)}`,
      { method: 'DELETE' },
    ),
  checkGoalNow: (id: string) =>
    request<{ goal_id: string; scheduled: boolean }>(
      `/api/v1/goals/${encodeURIComponent(id)}/check`,
      { method: 'POST' },
    ),
  planGoal: (category: string, prompt: string) =>
    request<{ goal_id: string; status: string }>('/api/v1/goals/plan', {
      method: 'POST',
      body: JSON.stringify({ category, prompt }),
    }),
};

export function openLedgerStream(
  onEvent: (ev: LedgerEvent) => void,
  onStatus: (connected: boolean) => void,
  onLive?: (frame: AssistantPartialFrame | LiveSyncFrame) => void,
  /** The stream opened too late to vouch for data loaded at the start: load it again. */
  onLateStart?: () => void,
): () => void {
  const startedAt = Date.now();
  let closed = false;
  let es: EventSource | null = null;
  let retryTimer: number | null = null;
  let retryMs = 1000;
  let lastSeqId: number | null = null;

  const scheduleReconnect = () => {
    if (closed) return;
    retryTimer = window.setTimeout(() => {
      void connect();
    }, retryMs);
    retryMs = Math.min(retryMs * 2, 8000);
  };

  const connect = async () => {
    if (closed || !getToken()) {
      onStatus(false);
      return;
    }
    try {
      const { ticket } = await api.streamTicket('stream');
      if (closed) return;
      const resuming = lastSeqId !== null;
      const cursorParam = resuming ? `&after=${lastSeqId}` : '&tail=50';
      const source = new EventSource(
        `/api/v1/stream?ticket=${encodeURIComponent(ticket)}${cursorParam}`,
      );
      es = source;
      source.onopen = () => {
        retryMs = 1000;
        onStatus(true);
        // Without a cursor the server marks events older than 5 s as replay.
        if (!resuming && Date.now() - startedAt > 4000) onLateStart?.();
      };
      source.addEventListener('ledger', (e) => {
        try {
          const parsed = JSON.parse((e as MessageEvent<string>).data) as LedgerEvent;
          if (typeof parsed.seq_id === 'number') {
            lastSeqId = Math.max(lastSeqId ?? 0, parsed.seq_id);
          }
          onEvent(parsed);
        } catch {
          // ignore malformed frames
        }
      });
      source.addEventListener('live', (e) => {
        if (!onLive) return;
        try {
          const frame = JSON.parse((e as MessageEvent<string>).data) as
            | AssistantPartialFrame
            | LiveSyncFrame;
          const isPartial = (f: AssistantPartialFrame) =>
            typeof f?.task_id === 'string' && typeof f.text === 'string';
          if (frame?.event_type === 'ASSISTANT_PARTIAL' && isPartial(frame)) {
            onLive(frame);
          } else if (frame?.event_type === 'LIVE_SYNC' && Array.isArray(frame.turns)) {
            onLive({ ...frame, turns: frame.turns.filter(isPartial) });
          }
        } catch {
          // ignore malformed frames
        }
      });
      source.onerror = () => {
        source.close();
        if (es === source) es = null;
        onStatus(false);
        scheduleReconnect();
      };
    } catch {
      onStatus(false);
      scheduleReconnect();
    }
  };

  void connect();

  return () => {
    closed = true;
    if (retryTimer !== null) window.clearTimeout(retryTimer);
    if (es) es.close();
    onStatus(false);
  };
}

export function ptyWsUrl(sessionId: string, ticket: string): string {
  const proto = window.location.protocol === 'https:' ? 'wss:' : 'ws:';
  return `${proto}//${window.location.host}/api/v1/tasks/${encodeURIComponent(sessionId)}/pty?ticket=${encodeURIComponent(ticket)}`;
}

import type {
  ExternalSession,
  FollowUpSuggestionItem,
  ProjectInfo,
  ThreadSummary,
} from '../api/client';
import type { SwarmListItem } from '../api/swarm';
import type { RingState } from '../components/RingEmblem';

export interface ProjectSortContext {
  archivedIds: ReadonlySet<string>;
  swarmByProject: ReadonlyMap<string, { active: number; attention: number }>;
  taskByProject: ReadonlyMap<string, { active: number }>;
  busyProjectIds: ReadonlySet<string>;
}

function projectTier(p: ProjectInfo, ctx: ProjectSortContext): { tier: number; urgencyCount: number } {
  const sw = ctx.swarmByProject.get(p.project_id);
  const tk = ctx.taskByProject.get(p.project_id);
  const attention = sw?.attention ?? 0;
  if (attention > 0) {
    return { tier: 0, urgencyCount: attention };
  }
  const activeCount = (sw?.active ?? 0) + (tk?.active ?? 0) + (ctx.busyProjectIds.has(p.project_id) ? 1 : 0);
  if (activeCount > 0) {
    return { tier: 1, urgencyCount: activeCount };
  }
  return { tier: 2, urgencyCount: 0 };
}

function compareProjectsByUrgency(a: ProjectInfo, b: ProjectInfo, ctx: ProjectSortContext): number {
  const ra = projectTier(a, ctx);
  const rb = projectTier(b, ctx);
  if (ra.tier !== rb.tier) return ra.tier - rb.tier;
  if (ra.urgencyCount !== rb.urgencyCount) return rb.urgencyCount - ra.urgencyCount;
  const tsDiff = (b.last_activity_at ?? 0) - (a.last_activity_at ?? 0);
  if (tsDiff !== 0) return tsDiff;
  return a.project_id.localeCompare(b.project_id);
}

/**
 * Splits projects into `active` and `archived`, keeping currently active or
 * attention-needing projects pinned first. Archived projects with live activity
 * remain visible inside `active` so live work is never hidden.
 */
export function sortProjectsActiveFirst(
  projects: readonly ProjectInfo[],
  ctx: ProjectSortContext,
): { active: ProjectInfo[]; archived: ProjectInfo[] } {
  const active: ProjectInfo[] = [];
  const archived: ProjectInfo[] = [];
  for (const p of projects) {
    const { tier } = projectTier(p, ctx);
    if (ctx.archivedIds.has(p.project_id) && tier === 2) {
      archived.push(p);
    } else {
      active.push(p);
    }
  }
  active.sort((a, b) => compareProjectsByUrgency(a, b, ctx));
  archived.sort((a, b) => {
    const tsDiff = (b.last_activity_at ?? 0) - (a.last_activity_at ?? 0);
    if (tsDiff !== 0) return tsDiff;
    return a.project_id.localeCompare(b.project_id);
  });
  return { active, archived };
}

function threadTier(state?: RingState): number {
  if (state === 'approval') return 0;
  if (state && state !== 'idle' && state !== 'offline') return 1;
  return 2;
}

export function sortThreadsActiveFirst(
  threads: readonly ThreadSummary[],
  busyThreads: ReadonlyMap<string, RingState>,
): ThreadSummary[] {
  return [...threads].sort((a, b) => {
    const ta = threadTier(busyThreads.get(a.thread_id));
    const tb = threadTier(busyThreads.get(b.thread_id));
    if (ta !== tb) return ta - tb;
    const tsDiff = b.updated_at - a.updated_at;
    if (tsDiff !== 0) return tsDiff;
    return a.thread_id.localeCompare(b.thread_id);
  });
}

export function sortSessionsActiveFirst(
  sessions: readonly ExternalSession[],
  busySessions: ReadonlySet<string>,
): ExternalSession[] {
  return [...sessions].sort((a, b) => {
    const ba = busySessions.has(`${a.source}:${a.session_id}`) ? 0 : 1;
    const bb = busySessions.has(`${b.source}:${b.session_id}`) ? 0 : 1;
    if (ba !== bb) return ba - bb;
    const tsDiff = b.updated_at - a.updated_at;
    if (tsDiff !== 0) return tsDiff;
    return a.session_id.localeCompare(b.session_id);
  });
}

function isSwarmAttention(s: SwarmListItem): boolean {
  if (s.status === 'DONE' || s.status === 'CANCELLED') return false;
  return (
    s.status === 'AWAITING_PLAN' ||
    s.node_counts.awaiting_merge > 0 ||
    s.node_counts.blocked > 0 ||
    s.node_counts.failed > 0
  );
}

function isSwarmRunningOrPending(s: SwarmListItem): boolean {
  return (
    s.status === 'PLANNING' ||
    s.status === 'AWAITING_PLAN' ||
    s.status === 'RUNNING' ||
    s.status === 'PAUSED'
  );
}

export function sortSwarmsActiveFirst(swarms: readonly SwarmListItem[]): SwarmListItem[] {
  return [...swarms].sort((a, b) => {
    const ta = isSwarmAttention(a) ? 0 : isSwarmRunningOrPending(a) ? 1 : 2;
    const tb = isSwarmAttention(b) ? 0 : isSwarmRunningOrPending(b) ? 1 : 2;
    if (ta !== tb) return ta - tb;
    const tsDiff = b.updated_at - a.updated_at;
    if (tsDiff !== 0) return tsDiff;
    return a.swarm_id.localeCompare(b.swarm_id);
  });
}

const ACCENT_MAP: Record<string, string> = {
  á: 'a',
  à: 'a',
  â: 'a',
  ã: 'a',
  ä: 'a',
  å: 'a',
  é: 'e',
  è: 'e',
  ê: 'e',
  ë: 'e',
  í: 'i',
  ì: 'i',
  î: 'i',
  ï: 'i',
  ó: 'o',
  ò: 'o',
  ô: 'o',
  õ: 'o',
  ö: 'o',
  ø: 'o',
  ú: 'u',
  ù: 'u',
  û: 'u',
  ü: 'u',
  ç: 'c',
  ñ: 'n',
};

const STOPWORDS = new Set([
  'de', 'da', 'do', 'dos', 'das', 'para', 'com', 'que', 'por', 'em', 'no', 'na',
  'os', 'as', 'um', 'uma', 'the', 'and', 'for', 'with', 'from', 'this', 'that',
]);

const DOMAIN_LEXICON: Readonly<Record<string, readonly string[]>> = {
  security: [
    'seguranca', 'ciberseguranca', 'security', 'auth', 'oauth', 'token',
    'secret', 'vuln', 'audit', 'rls', 'jwt', 'xss', 'csrf', 'dlp', 'cve',
  ],
  bugs: [
    'bug', 'bugs', 'erro', 'error', 'falha', 'fail', 'crash', 'fix',
    'corrigir', 'quebrado', 'teste', 'test', 'ci', 'regressao', 'panic',
  ],
  performance: [
    'perf', 'performance', 'lento', 'slow', 'velocidade', 'speed', 'latencia',
    'latency', 'memoria', 'memory', 'travando', 'lag', 'cache', 'otimiz', 'bundle', 'stream',
  ],
  release: [
    'release', 'deploy', 'pr', 'merge', 'tag', 'build', 'publicar', 'publish',
    'versao', 'version', 'installer', 'dmg', 'spotlight',
  ],
  content: [
    'marketing', 'social', 'post', 'reel', 'reels', 'video', 'conteudo',
    'content', 'copy', 'thread', 'threads', 'linkedin', 'instagram', 'youtube', 'ads',
  ],
  followup: [
    'followup', 'follow', 'continuar', 'pendente', 'pending', 'todo', 'proximo',
    'next', 'revisar', 'review', 'validar', 'qa', 'terminar', 'finish', 'arquivar', 'archive',
  ],
};

export function foldAccentsAscii(raw: string): string {
  let out = '';
  for (const ch of raw.toLowerCase()) {
    out += ACCENT_MAP[ch] ?? ch;
  }
  return out;
}

export function tokenizeFuzzy(raw: string): string[] {
  return foldAccentsAscii(raw)
    .split(/[^a-z0-9]+/)
    .filter((tok) => tok.length >= 2 && !STOPWORDS.has(tok));
}

export function damerauLevenshtein(a: string, b: string): number {
  const n = a.length;
  const m = b.length;
  if (n === 0) return m;
  if (m === 0) return n;
  const d: number[][] = Array.from({ length: n + 1 }, () => Array<number>(m + 1).fill(0));
  for (let i = 0; i <= n; i++) d[i][0] = i;
  for (let j = 0; j <= m; j++) d[0][j] = j;
  for (let i = 1; i <= n; i++) {
    for (let j = 1; j <= m; j++) {
      const cost = a.charCodeAt(i - 1) === b.charCodeAt(j - 1) ? 0 : 1;
      let best = Math.min(d[i - 1][j] + 1, d[i][j - 1] + 1, d[i - 1][j - 1] + cost);
      if (
        i > 1 &&
        j > 1 &&
        a.charCodeAt(i - 1) === b.charCodeAt(j - 2) &&
        a.charCodeAt(i - 2) === b.charCodeAt(j - 1)
      ) {
        best = Math.min(best, d[i - 2][j - 2] + 1);
      }
      d[i][j] = best;
    }
  }
  return d[n][m];
}

function trigramJaccard(a: string, b: string): number {
  if (a.length < 3 || b.length < 3) return 0;
  const ta = new Set<string>();
  const tb = new Set<string>();
  for (let i = 0; i <= a.length - 3; i++) ta.add(a.slice(i, i + 3));
  for (let i = 0; i <= b.length - 3; i++) tb.add(b.slice(i, i + 3));
  let inter = 0;
  for (const g of ta) {
    if (tb.has(g)) inter += 1;
  }
  const union = ta.size + tb.size - inter;
  return union === 0 ? 0 : inter / union;
}

export function fuzzyWordSimilarity(a: string, b: string): number {
  if (a === b) return 1;
  const minLen = Math.min(a.length, b.length);
  const maxLen = Math.max(a.length, b.length);
  if (minLen === 0) return 0;
  if (minLen >= 4 && (a.startsWith(b) || b.startsWith(a))) return 0.9;
  if (maxLen <= 32) {
    const dist = damerauLevenshtein(a, b);
    if (dist === 1 && minLen >= 4) return 0.85;
    if (dist === 2 && minLen >= 7) return 0.72;
  }
  if (minLen >= 5) {
    const jac = trigramJaccard(a, b);
    if (jac >= 0.45) return 0.6 * jac;
  }
  return 0;
}

export function filterFollowUpsFuzzy(
  items: readonly FollowUpSuggestionItem[],
  query: string,
): FollowUpSuggestionItem[] {
  const qTokens = tokenizeFuzzy(query);
  if (qTokens.length === 0) return [...items];

  const ranked: { item: FollowUpSuggestionItem; score: number }[] = [];
  for (const item of items) {
    const candTokens = tokenizeFuzzy(
      `${item.project_id} ${item.project_name} ${item.title} ${item.reason} ${item.domain} ${item.evidence.join(' ')}`,
    );
    const hitScores: number[] = [];
    for (const qt of qTokens) {
      let best = 0;
      for (const ct of candTokens) {
        best = Math.max(best, fuzzyWordSimilarity(qt, ct));
      }
      for (const [dom, syns] of Object.entries(DOMAIN_LEXICON)) {
        let domSim = 0;
        for (const syn of syns) domSim = Math.max(domSim, fuzzyWordSimilarity(qt, syn));
        if (domSim >= 0.8 && dom === item.domain) {
          best = Math.max(best, domSim * 0.95);
        }
      }
      if (best >= 0.45) hitScores.push(best);
    }
    if (hitScores.length === 0) continue;
    hitScores.sort((a, b) => b - a);
    const top = hitScores.slice(0, 3);
    const avgTop = top.reduce((acc, s) => acc + s, 0) / top.length;
    const coverage = Math.min(1, hitScores.length / Math.min(6, qTokens.length));
    const qScore = 0.7 * avgTop + 0.3 * coverage;
    if (qScore < 0.25) continue;
    ranked.push({ item, score: 0.7 * qScore + 0.3 * item.base_score });
  }

  ranked.sort((a, b) => {
    if (b.score !== a.score) return b.score - a.score;
    const tsDiff = b.item.updated_at - a.item.updated_at;
    if (tsDiff !== 0) return tsDiff;
    return a.item.suggestion_id.localeCompare(b.item.suggestion_id);
  });
  return ranked.map((r) => r.item);
}

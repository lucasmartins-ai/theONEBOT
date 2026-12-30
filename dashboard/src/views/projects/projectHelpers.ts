import type { FollowUpSuggestionItem } from '../../api/client';
import type { SwarmListItem } from '../../api/swarm';
import { getLocale } from '../../i18n';

/** Dot colour of a task status; idle states get the neutral dot. */
export function taskTone(status: string): 'busy' | 'ok' | 'ask' | 'bad' | undefined {
  if (status === 'RUNNING') return 'busy';
  if (status === 'DONE') return 'ok';
  if (status === 'WAITING_APPROVAL' || status === 'SUSPENDED_QUOTA') return 'ask';
  if (status === 'FAILED') return 'bad';
  return undefined;
}

export const SOURCE_META: Record<
  string,
  {
    label: string;
    short: string;
    subtitle: string | { key: 'subtitleClaude' | 'subtitleExternal' };
  }
> = {
  'claude-code': {
    label: 'Claude Code',
    short: 'Claude',
    subtitle: { key: 'subtitleClaude' },
  },
  antigravity: {
    label: 'Antigravity',
    short: 'Antigravity',
    subtitle: 'Gemini 4 Neon High',
  },
  'codex-cli': {
    label: 'Codex CLI',
    short: 'Codex',
    subtitle: 'OpenAI',
  },
  'grok-build': {
    label: 'Grok Build',
    short: 'Grok',
    subtitle: 'xAI Grok 4.7',
  },
};

export function getSourceMeta(source: string) {
  return (
    SOURCE_META[source] ?? {
      label: source,
      short: source,
      subtitle: { key: 'subtitleExternal' },
    }
  );
}

export function fmtAgo(epochSecs?: number): string {
  if (!epochSecs) return '-';
  const diff = Math.max(0, Math.floor(Date.now() / 1000) - epochSecs);
  if (diff < 60) return `${diff}s`;
  if (diff < 3600) return `${Math.floor(diff / 60)}m`;
  if (diff < 86400) return `${Math.floor(diff / 3600)}h`;
  return `${Math.floor(diff / 86400)}d`;
}

export function fmtIsoShort(iso?: string | null): string {
  if (!iso) return '';
  try {
    return new Date(iso).toLocaleTimeString(getLocale(), { hour: '2-digit', minute: '2-digit' });
  } catch {
    return '';
  }
}

const PROVIDER_NAMES: Record<string, string> = {
  claude: 'Claude',
  codex: 'Codex',
  grok: 'Grok',
  antigravity: 'Antigravity',
  gemini: 'Gemini',
};

/** The provider as people write it; `auto` takes the label of the current language. */
export function providerName(source: string | null | undefined, autoLabel: string): string {
  if (!source || source === 'auto') return autoLabel;
  return PROVIDER_NAMES[source] ?? source;
}

const flatText = (raw: string) => raw.replace(/\s+/g, ' ').trim();

const LEADING_HANDLES_RE = /^(?:@[\w-]+ )+/;
/** Only a tag that means "finished": any other bracket is part of what was said. */
const DONE_TAG_RE = /^\[(?:conclu[ií]d[oa]|pronto|feito|done|completed|finished)\] /i;

/** A board message as one line, without the people it is addressed to. */
export const oneLine = (raw: string) => flatText(raw).replace(LEADING_HANDLES_RE, '');

/** True when a board message says exactly what the worker's summary says, handles and tag aside. */
export function repeatsSummary(body: string, summary: string | null | undefined): boolean {
  const wanted = flatText(summary ?? '');
  if (!wanted) return false;
  return oneLine(body).replace(DONE_TAG_RE, '') === wanted;
}

type StoppedReasonKey = 'radarWorkerNoQuota' | 'radarWorkerBlocked' | 'radarWorkerFailed';

/** The daemon names the raw stage of a stopped worker; people get a sentence instead. */
export function stoppedReasonKey(
  item: Pick<FollowUpSuggestionItem, 'kind' | 'swarm_id' | 'node_key' | 'evidence'>,
  swarms: readonly Pick<SwarmListItem, 'swarm_id' | 'nodes'>[],
): StoppedReasonKey | null {
  if (item.kind !== 'unblock_swarm' || !item.node_key) return null;
  const node = swarms
    .find((s) => s.swarm_id === item.swarm_id)
    ?.nodes?.find((n) => n.node_key === item.node_key);
  if (node?.member_state === 'paused_quota') return 'radarWorkerNoQuota';
  const tag = item.evidence.find((ev) => ev.startsWith(`node:${item.node_key}:`));
  if (tag?.endsWith(':blocked')) return 'radarWorkerBlocked';
  if (tag?.endsWith(':failed')) return 'radarWorkerFailed';
  return null;
}

/**
 * The radar is read once in a while and the Swarm moves on in between: true when the live
 * Swarm says the worker is no longer stopped, or no longer waiting for its merge.
 */
export function isSettled(
  item: Pick<FollowUpSuggestionItem, 'kind' | 'swarm_id' | 'node_key'>,
  swarms: readonly Pick<SwarmListItem, 'swarm_id' | 'status' | 'nodes'>[],
): boolean {
  if (item.kind !== 'unblock_swarm' && item.kind !== 'review_merge') return false;
  const swarm = swarms.find((s) => s.swarm_id === item.swarm_id);
  if (!swarm) return false;
  if (swarm.status === 'DONE' || swarm.status === 'CANCELLED') return true;
  if (!item.node_key) return swarm.status !== 'AWAITING_PLAN';
  const node = swarm.nodes?.find((n) => n.node_key === item.node_key);
  if (!node) return false;
  if (node.member_state === 'killed') return true;
  if (item.kind === 'review_merge') return node.stage !== 'awaiting_merge';
  return (
    node.stage !== 'blocked' && node.stage !== 'failed' && node.member_state !== 'paused_quota'
  );
}

/** One rule for every screen: a plan, a merge, a stopped worker or one out of quota waits for a person. */
export function swarmNeedsYou(s: SwarmListItem): boolean {
  if (s.status === 'DONE' || s.status === 'CANCELLED') return false;
  if (s.status === 'AWAITING_PLAN') return true;
  if (s.nodes) {
    return s.nodes.some(
      (n) =>
        n.member_state !== 'killed' &&
        (n.member_state === 'paused_quota' ||
          n.stage === 'awaiting_merge' ||
          n.stage === 'blocked' ||
          n.stage === 'failed'),
    );
  }
  return (
    s.node_counts.awaiting_merge > 0 ||
    s.node_counts.blocked > 0 ||
    s.node_counts.failed > 0
  );
}

/** Workers that read "Ready" on the Members screen. A worker's stage may say done while it still waits for more. */
export function swarmReadyCount(s: SwarmListItem): number {
  if (!s.nodes) return s.node_counts.done;
  const finished = s.status === 'DONE' || s.status === 'CANCELLED';
  return s.nodes.filter(
    (n) => n.member_state === 'done' || (finished && n.member_state !== 'killed' && n.stage === 'done'),
  ).length;
}

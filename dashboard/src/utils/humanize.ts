import type { CronItem } from '../api/client';
import { getLocale, translate } from '../i18n';
import { humanizeMsg } from '../i18n/messages/humanize';

type HumanizeKey = keyof typeof humanizeMsg.en;
const tr = (key: HumanizeKey, vars?: Record<string, string | number>) => translate(humanizeMsg, key, vars);

export type RoutineCategory = 'marketing' | 'whatsapp' | 'system';

const MARKETING_KEYWORDS = [
  'ig-',
  'instagram',
  'meta',
  'tiktok',
  'youtube',
  'video',
  'reel',
  'ads',
  'x-',
  '-x-',
  'linkedin',
  'threads',
  'content',
  'social',
  'post',
];

const WHATSAPP_KEYWORDS = [
  'whatsapp',
  'followup',
  'follow-up',
  'briefing',
  'crm',
  'lead',
  'inbox',
  'reply',
];

export function categorizeCron(c: Pick<CronItem, 'name'>): RoutineCategory {
  const key = c.name.trim().toLowerCase();
  // `wa` only as a whole word: "disk-watch" is not a WhatsApp routine.
  if (/(^|[^a-z])wa([^a-z]|$)/.test(key) || WHATSAPP_KEYWORDS.some((k) => key.includes(k))) return 'whatsapp';
  if (MARKETING_KEYWORDS.some((k) => key.includes(k))) return 'marketing';
  return 'system';
}

export function friendlyCronName(rawName: string): string {
  const stripped = rawName
    .replace(/^hermes[-_]/i, '')
    .replace(/[-_]+/g, ' ')
    .trim();

  if (!stripped) return rawName;
  return stripped
    .split(/\s+/)
    .map((w) => {
      const low = w.toLowerCase();
      if (low === 'ig') return 'Instagram';
      if (low === 'wa') return 'WhatsApp';
      if (low === 'dm') return 'DM';
      if (low === 'crm') return 'CRM';
      if (low === 'x') return 'X';
      return w.charAt(0).toUpperCase() + w.slice(1);
    })
    .join(' ');
}

export function friendlyCategoryLabel(cat: RoutineCategory): string {
  if (cat === 'marketing') return tr('catMarketing');
  if (cat === 'whatsapp') return tr('catWhatsapp');
  return tr('catSystem');
}

export function friendlyToolLabel(toolName: string): string {
  const t = toolName.trim().toLowerCase();
  if (t.includes('cron')) return tr('toolCron');
  if (t.includes('whatsapp')) return tr('toolWhatsapp');
  if (t.includes('git.push') || t.includes('git.merge')) return tr('toolGitPublish');
  if (t.includes('browser')) return tr('toolBrowser');
  if (t.includes('shell')) return tr('toolShell');
  if (t.includes('fs.delete')) return tr('toolFsDelete');
  if (t.includes('pc.')) return tr('toolPc');
  return tr('toolDefault');
}

/**
 * What an approval is about, for people. The daemon writes shell calls as
 * "shell `command` in `folder`"; anything that is not exactly that stays as it came,
 * so nothing the person is about to allow is ever left out.
 */
export function approvalParts(summary: string): { what: string; where: string | null } {
  const m = /^shell `([^]*)` in `([^`]*)`\s*$/.exec(summary);
  if (!m) return { what: summary, where: null };
  const dir = m[2].replace(/^\/(?:Users|home)\/[^/]+(?=\/|$)/, '~');
  return { what: m[1], where: tr('inFolder', { dir }) };
}

/** The same in one line, stripping stray markdown backticks on plain summaries. */
export function approvalLine(summary: string): string {
  const { what, where } = approvalParts(summary);
  if (where) return `${what}, ${where}`;
  return what.replace(/`([^`]+)`/g, '$1');
}

/** The reason, unless it only repeats that this tool always asks. */
export function approvalReason(reason: string | null | undefined): string | null {
  const r = reason?.trim();
  return r && !/^tool `[^`]*` requires Tier \d approval$/.test(r) ? r : null;
}

/** The daemon's answer to a yes, when it says more than "approved, going on". */
export function approvalOutcome(message: string | undefined, toolName: string): string | null {
  const m = message?.trim();
  if (!m) return null;
  return m.startsWith('✅') && toolName !== 'git.merge_main' ? null : m;
}

export function friendlyCronStatus(status?: string | null): {
  label: string;
  tone: 'ok' | 'running' | 'error' | 'warn' | 'idle';
} {
  switch (status) {
    case 'DONE':
      return { label: tr('statusDone'), tone: 'ok' };
    case 'RUNNING':
      return { label: tr('statusRunning'), tone: 'running' };
    case 'FAILED':
      return { label: tr('statusFailed'), tone: 'error' };
    case 'INTERRUPTED':
      return { label: tr('statusInterrupted'), tone: 'warn' };
    default:
      return { label: tr('statusScheduled'), tone: 'idle' };
  }
}

const TASK_STATUS: Record<string, HumanizeKey> = {
  QUEUED: 'taskQueued',
  RUNNING: 'taskRunning',
  WAITING_APPROVAL: 'taskAsking',
  WAITING_CHILDREN: 'taskWaitingTeam',
  AWAITING_PLAN: 'taskAsking',
  INTERRUPTED: 'statusInterrupted',
  SUSPENDED_QUOTA: 'taskQuota',
  DONE: 'taskDone',
  FAILED: 'taskFailed',
  CANCELLED: 'taskCancelled',
};

export function friendlyTaskStatus(status: string): string {
  const key = TASK_STATUS[status];
  return key ? tr(key) : status;
}

export function fmtUptime(secs?: number | null): string {
  if (!secs || secs < 0) return tr('starting');
  if (secs < 60) return `${secs}s`;
  const mins = Math.floor(secs / 60);
  if (mins < 60) return `${mins} min`;
  const hrs = Math.floor(mins / 60);
  const remMins = mins % 60;
  if (hrs < 24) return remMins > 0 ? `${hrs}h ${remMins}m` : `${hrs}h`;
  const days = Math.floor(hrs / 24);
  const remHrs = hrs % 24;
  return remHrs > 0 ? `${days}d ${remHrs}h` : `${days}d`;
}

export function fmtRelativePast(epochSecs?: number | null): string {
  if (!epochSecs) return tr('neverRan');
  const diff = Math.max(0, Math.floor(Date.now() / 1000) - epochSecs);
  if (diff < 45) return tr('now');
  if (diff < 3600) return tr('agoMin', { n: Math.floor(diff / 60) });
  if (diff < 86400) return tr('agoHours', { n: Math.floor(diff / 3600) });
  return tr('agoDays', { n: Math.floor(diff / 86400) });
}

export function fmtUpcoming(epochSecs?: number | null): string {
  if (!epochSecs) return '—';
  const now = Math.floor(Date.now() / 1000);
  const diff = epochSecs - now;
  if (diff < -300) return tr('overdue');
  if (diff <= 60) return tr('soon');
  if (diff < 3600) return tr('inMin', { n: Math.ceil(diff / 60) });
  try {
    const dt = new Date(epochSecs * 1000);
    const today = new Date();
    const isToday =
      dt.getDate() === today.getDate() &&
      dt.getMonth() === today.getMonth() &&
      dt.getFullYear() === today.getFullYear();
    const hm = dt.toLocaleTimeString(getLocale(), { hour: '2-digit', minute: '2-digit' });
    if (isToday) return tr('todayAt', { hm });
    return dt.toLocaleString(getLocale(), {
      day: '2-digit',
      month: '2-digit',
      hour: '2-digit',
      minute: '2-digit',
    });
  } catch {
    return '—';
  }
}

export function friendlyHealSource(source: string): string {
  if (source === 'watchdog') return tr('healWatchdog');
  if (source === 'manual') return tr('healManual');
  return tr('healAuto');
}

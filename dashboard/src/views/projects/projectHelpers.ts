import { getLocale } from '../../i18n';

export const STATUS_STYLE: Record<string, string> = {
  DONE: 'lb-badge-ok',
  RUNNING: 'lb-badge-accent',
  WAITING_APPROVAL: 'lb-badge-warn',
  SUSPENDED_QUOTA: 'lb-badge-warn',
  FAILED: 'lb-badge-err',
  CANCELLED: 'lb-badge-neutral',
  QUEUED: 'lb-badge-neutral',
};

export const SOURCE_META: Record<
  string,
  {
    label: string;
    short: string;
    badge: string;
    dot: string;
    subtitle: string | { key: 'subtitleClaude' | 'subtitleExternal' };
  }
> = {
  'claude-code': {
    label: 'Claude Code',
    short: 'Claude',
    badge: 'border-[color:var(--lb-accent)]/35 bg-[color:var(--lb-accent)]/14 text-[color:var(--lb-gold-hi)]',
    dot: 'bg-[color:var(--lb-accent)]',
    subtitle: { key: 'subtitleClaude' },
  },
  antigravity: {
    label: 'Antigravity',
    short: 'Antigravity',
    badge: 'border-emerald-500/35 bg-emerald-500/14 text-emerald-300',
    dot: 'bg-emerald-400',
    subtitle: 'Gemini 4 Neon High',
  },
  'codex-cli': {
    label: 'Codex CLI',
    short: 'Codex',
    badge: 'border-sky-500/35 bg-sky-500/14 text-sky-300',
    dot: 'bg-sky-400',
    subtitle: 'OpenAI',
  },
  'grok-build': {
    label: 'Grok Build',
    short: 'Grok',
    badge: 'border-violet-500/35 bg-violet-500/14 text-violet-300',
    dot: 'bg-violet-400',
    subtitle: 'xAI Grok 4.7',
  },
};

export function getSourceMeta(source: string) {
  return (
    SOURCE_META[source] ?? {
      label: source,
      short: source,
      badge: 'border-[var(--lb-border-strong)] bg-[var(--lb-surface-hi)] text-[var(--lb-text-muted)]',
      dot: 'bg-[var(--lb-text-dim)]',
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

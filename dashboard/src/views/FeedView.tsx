import { useMemo, useState } from 'react';
import {
  AlertTriangle,
  Brain,
  Check,
  CheckCircle2,
  ChevronRight,
  FileText,
  Lightbulb,
  Moon,
  Pin,
  RefreshCw,
  ShieldAlert,
  Sparkles,
  Sun,
  Target,
  XCircle,
} from 'lucide-react';
import { api, type ApprovalItem, type FeedItem } from '../api/client';
import { CompanionMascot } from '../components/CompanionMascot';
import { MarkdownMessage } from '../components/MarkdownMessage';
import type { RingState } from '../components/RingEmblem';
import { fmtRelativePast, friendlyToolLabel } from '../utils/humanize';
import { useT } from '../i18n';
import { pulseMsg, type PulseProblem } from '../i18n/messages/pulse';
import { common } from '../i18n/messages/common';
import { feedMsg, type FeedKey } from '../i18n/messages/feed';

interface FeedViewProps {
  feed: FeedItem[];
  approvals: ApprovalItem[];
  lastPulseAt?: number | null;
  pulsing: boolean;
  ringState?: RingState;
  onPulseNow: () => Promise<void>;
  signalsConfigured: boolean;
  pulseProblem: PulseProblem | null;
  onRefresh: () => void;
  onOpenIdea: (ideaId: string) => void;
  onOpenLibrary: (libraryId: string) => void;
  onOpenGoal: () => void;
  onOpenLearnings?: () => void;
}

type FeedFilter = 'all' | 'recaps' | 'alerts' | 'learnings';

function kindMeta(kind: FeedItem['kind']) {
  switch (kind) {
    case 'recap_morning':
      return { label: 'kindMorning' as FeedKey, icon: Sun, tone: 'lb-badge-warn' };
    case 'recap_evening':
      return { label: 'kindEvening' as FeedKey, icon: Moon, tone: 'lb-badge-neutral' };
    case 'alert':
      return { label: 'kindAlert' as FeedKey, icon: AlertTriangle, tone: 'lb-badge-err' };
    case 'learning':
      return { label: 'kindLearning' as FeedKey, icon: Brain, tone: 'lb-badge-ok' };
    case 'milestone':
      return { label: 'kindMilestone' as FeedKey, icon: Target, tone: 'lb-badge-ok' };
    default:
      return { label: 'kindSignal' as FeedKey, icon: Sparkles, tone: 'lb-badge-neutral' };
  }
}

export function FeedView({
  feed,
  approvals,
  lastPulseAt,
  pulsing,
  ringState = 'idle',
  onPulseNow,
  signalsConfigured,
  pulseProblem,
  onRefresh,
  onOpenIdea,
  onOpenLibrary,
  onOpenGoal,
  onOpenLearnings,
}: FeedViewProps) {
  const t = useT(feedMsg);
  const c = useT(common);
  const p = useT(pulseMsg);
  const [filter, setFilter] = useState<FeedFilter>('all');
  const [busyId, setBusyId] = useState<string | null>(null);

  const visibleFeed = useMemo(() => {
    return feed.filter((item) => {
      if (filter === 'recaps') {
        return item.kind === 'recap_morning' || item.kind === 'recap_evening';
      }
      if (filter === 'alerts') return item.kind === 'alert' || item.priority === 'high';
      if (filter === 'learnings') return item.kind === 'learning';
      return true;
    });
  }, [feed, filter]);

  const { primaryFeed, earlierReadFeed } = useMemo(() => {
    if (filter !== 'all') {
      return { primaryFeed: visibleFeed, earlierReadFeed: [] as FeedItem[] };
    }
    const fresh = visibleFeed.filter((it) => !it.read_at || it.pinned || it.priority === 'high');
    const read = visibleFeed.filter((it) => Boolean(it.read_at) && !it.pinned && it.priority !== 'high');
    if (fresh.length === 0) {
      return { primaryFeed: visibleFeed, earlierReadFeed: [] as FeedItem[] };
    }
    return { primaryFeed: fresh, earlierReadFeed: read };
  }, [visibleFeed, filter]);

  const decideApproval = async (approvalId: string, decision: 'APPROVED' | 'REJECTED') => {
    setBusyId(approvalId);
    try {
      await api.decideApproval(approvalId, decision, false);
      onRefresh();
    } finally {
      setBusyId(null);
    }
  };

  const markRead = async (id: string) => {
    setBusyId(id);
    try {
      await api.markFeedRead(id);
      onRefresh();
    } finally {
      setBusyId(null);
    }
  };

  const togglePin = async (item: FeedItem) => {
    setBusyId(item.item_id);
    try {
      await api.pinFeedItem(item.item_id, !item.pinned);
      onRefresh();
    } finally {
      setBusyId(null);
    }
  };

  const renderFeedCard = (item: FeedItem) => {
    const meta = kindMeta(item.kind);
    const Icon = meta.icon;
    const unread = !item.read_at;
    return (
      <li
        key={item.item_id}
        className={`neu-panel lb-animate-in p-4 transition ${
          unread ? 'border-amber-400/30' : ''
        }`}
      >
        <div className="flex items-start justify-between gap-2">
          <div className="flex flex-wrap items-center gap-2">
            <span
              className={`${meta.tone} inline-flex items-center gap-1 rounded-full border px-2.5 py-0.5 text-2xs font-medium`}
            >
              <Icon className="h-3 w-3" />
              <span>{t(meta.label)}</span>
            </span>
            {unread && <span className="h-2 w-2 rounded-full bg-amber-400" title={t('unread')} />}
            {item.pinned && <span className="text-2xs font-medium lb-text-accent">{t('pinned')}</span>}
          </div>
          <span className="shrink-0 text-xs lb-text-dim tabular-nums">
            {fmtRelativePast(item.created_at)}
          </span>
        </div>

        <h3 className="mt-2.5 text-[15px] font-semibold leading-snug">{item.title}</h3>

        <div className="mt-2 text-sm leading-relaxed lb-text-muted">
          <MarkdownMessage content={item.body_md} />
        </div>

        <div className="mt-3 flex flex-wrap items-center gap-2 border-t border-[var(--lb-border)] pt-2.5">
          {item.linked_library_id && (
            <button
              type="button"
              onClick={() => onOpenLibrary(item.linked_library_id!)}
              className="neu-btn inline-flex min-h-[38px] pointer-coarse:min-h-[44px] items-center gap-1.5 px-3 py-1.5 text-xs font-medium lb-text-accent"
            >
              <FileText className="h-3.5 w-3.5" />
              <span>{t('openInLibrary')}</span>
            </button>
          )}
          {item.linked_idea_id && (
            <button
              type="button"
              onClick={() => onOpenIdea(item.linked_idea_id!)}
              className="neu-btn inline-flex min-h-[38px] pointer-coarse:min-h-[44px] items-center gap-1.5 px-3 py-1.5 text-xs font-medium"
            >
              <Lightbulb className="h-3.5 w-3.5 lb-text-accent" />
              <span>{t('viewIdea')}</span>
            </button>
          )}
          {item.linked_goal_id && (
            <button
              type="button"
              onClick={onOpenGoal}
              className="neu-btn inline-flex min-h-[38px] pointer-coarse:min-h-[44px] items-center gap-1.5 px-3 py-1.5 text-xs font-medium"
            >
              <Target className="h-3.5 w-3.5 lb-text-accent" />
              <span>{t('viewGoal')}</span>
            </button>
          )}

          <div className="ml-auto flex items-center gap-1.5">
            <button
              type="button"
              disabled={busyId === item.item_id}
              onClick={() => void togglePin(item)}
              aria-label={item.pinned ? t('unpin') : t('pin')}
              className={`neu-btn flex h-9 pointer-coarse:h-11 w-9 pointer-coarse:w-11 items-center justify-center rounded-xl ${
                item.pinned ? 'lb-text-accent' : 'lb-text-dim'
              }`}
            >
              <Pin className="h-3.5 w-3.5" />
            </button>
            {unread && (
              <button
                type="button"
                disabled={busyId === item.item_id}
                onClick={() => void markRead(item.item_id)}
                aria-label={t('markRead')}
                className="neu-btn inline-flex h-9 pointer-coarse:h-11 items-center gap-1 px-2.5 text-xs lb-text-muted"
              >
                <Check className="h-3.5 w-3.5 text-emerald-400" />
                <span>{t('read')}</span>
              </button>
            )}
          </div>
        </div>
      </li>
    );
  };

  return (
    <div className="lb-scroll-y h-full w-full min-w-0 px-3.5 py-4 pb-24 sm:px-6 sm:py-6 md:pb-8">
      <div className="mx-auto w-full min-w-0 max-w-2xl space-y-4">
        <CompanionMascot variant="medallion" state={ringState} onClick={onOpenLearnings} />

        <div className="flex items-start justify-between gap-3 px-0.5">
          <div>
            <h2 className="text-xl font-semibold tracking-[-0.025em]">{c('navFeed')}</h2>
            <p className="mt-0.5 text-xs lb-text-muted tabular-nums">
              {lastPulseAt
                ? t('lastRead', { when: fmtRelativePast(lastPulseAt) })
                : t('subtitle')}
            </p>
          </div>
          <button
            type="button"
            disabled={pulsing}
            onClick={() => void onPulseNow()}
            className="lb-cta-ivory inline-flex min-h-[42px] pointer-coarse:min-h-[44px] shrink-0 items-center gap-1.5 px-4 py-2 text-xs font-semibold disabled:opacity-60"
          >
            <RefreshCw className={`h-3.5 w-3.5 ${pulsing ? 'animate-spin' : 'lb-cta-icon'}`} />
            <span>{pulsing ? t('refreshing') : t('refresh')}</span>
          </button>
        </div>

        {pulseProblem && (
          <p role="status" className="lb-badge-warn rounded-xl border px-4 py-2.5 text-xs font-medium">
            {p(pulseProblem)}
          </p>
        )}

        {/* Filter pills */}
        <div className="flex flex-wrap gap-1.5" role="group" aria-label={t('filterLabel')}>
          {(
            [
              { id: 'all', label: t('filterAll') },
              { id: 'recaps', label: t('filterRecaps') },
              { id: 'alerts', label: t('filterAlerts') },
              { id: 'learnings', label: t('filterLearnings') },
            ] as const
          ).map((f) => (
            <button
              key={f.id}
              type="button"
              onClick={() => setFilter(f.id)}
              className={`min-h-[38px] pointer-coarse:min-h-[44px] rounded-full px-3.5 py-1.5 text-xs font-medium transition ${
                filter === f.id ? 'neu-active lb-text-accent' : 'neu-btn lb-text-muted'
              }`}
            >
              {f.label}
            </button>
          ))}
        </div>

        {/* Pending Tier 2 Approvals right inside Feed */}
        {approvals.length > 0 && (
          <section className="space-y-2.5" aria-label={t('pendingApprovals')}>
            {approvals.map((a) => {
              const busy = busyId === a.approval_id;
              return (
                <div
                  key={a.approval_id}
                  className="neu-panel lb-animate-in border-amber-400/40 p-4"
                >
                  <div className="flex items-center justify-between gap-2">
                    <span className="lb-badge-warn inline-flex items-center gap-1.5 rounded-full border px-2.5 py-0.5 text-xs font-medium">
                      <ShieldAlert className="h-3.5 w-3.5" />
                      <span>{t('approvalLabel', { tool: friendlyToolLabel(a.tool_name) })}</span>
                    </span>
                    <span className="text-xs lb-text-dim tabular-nums">
                      {fmtRelativePast(a.created_at)}
                    </span>
                  </div>
                  <p className="mt-2.5 break-words text-sm font-medium leading-relaxed">
                    {a.action_summary}
                  </p>
                  <div className="mt-3 flex flex-wrap gap-2">
                    <button
                      type="button"
                      disabled={busy}
                      onClick={() => void decideApproval(a.approval_id, 'APPROVED')}
                      className="neu-btn-gold inline-flex min-h-[42px] pointer-coarse:min-h-[44px] items-center gap-1.5 px-4 py-2 text-xs font-semibold disabled:opacity-50"
                    >
                      <CheckCircle2 className="h-3.5 w-3.5" />
                      <span>{c('approve')}</span>
                    </button>
                    <button
                      type="button"
                      disabled={busy}
                      onClick={() => void decideApproval(a.approval_id, 'REJECTED')}
                      className="neu-btn inline-flex min-h-[42px] pointer-coarse:min-h-[44px] items-center gap-1.5 px-3.5 py-2 text-xs font-medium text-rose-400 disabled:opacity-50"
                    >
                      <XCircle className="h-3.5 w-3.5" />
                      <span>{c('reject')}</span>
                    </button>
                  </div>
                </div>
              );
            })}
          </section>
        )}

        {visibleFeed.length === 0 ? (
          <section className="neu-panel lb-animate-in flex flex-col items-center px-5 py-12 text-center">
            <div className="neu-well flex h-12 w-12 items-center justify-center rounded-2xl">
              <Sparkles className="h-6 w-6 lb-text-accent" />
            </div>
            <h3 className="mt-4 text-base font-semibold">{t('emptyTitle')}</h3>
            <p className="mt-1.5 max-w-sm text-sm leading-relaxed lb-text-muted">
              {t(signalsConfigured ? 'emptyBody' : 'emptyBodyNoSignals')}
            </p>
            {signalsConfigured && (
            <button
              type="button"
              disabled={pulsing}
              onClick={() => void onPulseNow()}
              className="lb-cta-ivory mt-5 inline-flex min-h-[46px] items-center gap-2 px-5 py-2.5 text-sm font-semibold disabled:opacity-60"
            >
              <RefreshCw className={`h-4 w-4 ${pulsing ? 'animate-spin' : 'lb-cta-icon'}`} />
              <span>{pulsing ? t('readingSignals') : t('generateFirst')}</span>
            </button>
            )}
          </section>
        ) : (
          <div className="space-y-3">
            <ul role="list" className="space-y-3">
              {primaryFeed.map((item) => renderFeedCard(item))}
            </ul>

            {earlierReadFeed.length > 0 && (
              <details className="lb-disclosure">
                <summary>
                  <span className="inline-flex items-center gap-2">
                    <ChevronRight className="lb-disclosure-chev h-4 w-4 lb-text-dim" />
                    <span className="font-medium">{t('readEarlier')}</span>
                  </span>
                  <span className="font-mono text-xs lb-text-dim tabular-nums">
                    {t('itemCount', { n: earlierReadFeed.length })}
                  </span>
                </summary>
                <ul role="list" className="space-y-2.5 border-t border-[var(--lb-border)] p-3">
                  {earlierReadFeed.map((item) => renderFeedCard(item))}
                </ul>
              </details>
            )}
          </div>
        )}
      </div>
    </div>
  );
}

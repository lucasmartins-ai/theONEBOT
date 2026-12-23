import { useMemo, useState } from 'react';
import {
  Activity,
  Brain,
  Briefcase,
  CheckCircle2,
  Clock,
  FileText,
  Film,
  Heart,
  Lightbulb,
  Loader2,
  MessageSquare,
  RefreshCw,
  Sparkles,
  X,
} from 'lucide-react';
import { api, type CompanionIdea } from '../api/client';
import { CompanionMascot } from '../components/CompanionMascot';
import type { RingState } from '../components/RingEmblem';
import { useT } from '../i18n';
import { pulseMsg, type PulseProblem } from '../i18n/messages/pulse';
import { common } from '../i18n/messages/common';
import { ideasMsg, type IdeasKey } from '../i18n/messages/ideas';

interface IdeasViewProps {
  ideas: CompanionIdea[];
  pulsing: boolean;
  ringState?: RingState;
  onPulseNow: () => Promise<void>;
  signalsConfigured: boolean;
  pulseProblem: PulseProblem | null;
  onRefresh: () => void;
  onOpenThread: (threadId: string) => void;
  onOpenLibrary: (libraryId: string) => void;
  onOpenLearnings?: () => void;
}

const CATEGORY_META: Record<
  string,
  { label: IdeasKey; icon: typeof Briefcase; badgeBg: string }
> = {
  sales: {
    label: 'catSales',
    icon: Briefcase,
    badgeBg: 'bg-amber-500/15 text-amber-400 border-amber-400/25',
  },
  content: {
    label: 'catContent',
    icon: Film,
    badgeBg: 'bg-sky-500/15 text-sky-400 border-sky-400/25',
  },
  product: {
    label: 'catProduct',
    icon: Sparkles,
    badgeBg: 'bg-violet-500/15 text-violet-400 border-violet-400/25',
  },
  personal: {
    label: 'catPersonal',
    icon: Heart,
    badgeBg: 'bg-rose-500/15 text-rose-400 border-rose-400/25',
  },
  learning: {
    label: 'catLearning',
    icon: Brain,
    badgeBg: 'bg-emerald-500/15 text-emerald-400 border-emerald-400/25',
  },
  ops: {
    label: 'catOps',
    icon: Activity,
    badgeBg: 'bg-emerald-500/15 text-emerald-400 border-emerald-400/25',
  },
};

export function IdeasView({
  ideas,
  pulsing,
  ringState = 'idle',
  onPulseNow,
  signalsConfigured,
  pulseProblem,
  onRefresh,
  onOpenThread,
  onOpenLibrary,
  onOpenLearnings,
}: IdeasViewProps) {
  const t = useT(ideasMsg);
  const c = useT(common);
  const p = useT(pulseMsg);
  const [busyId, setBusyId] = useState<string | null>(null);
  const [dismissTarget, setDismissTarget] = useState<string | null>(null);
  const [dismissNote, setDismissNote] = useState('');
  const [notice, setNotice] = useState<string | null>(null);

  const grouped = useMemo(() => {
    const map = new Map<string, CompanionIdea[]>();
    for (const idea of ideas) {
      const cat = idea.category || 'ops';
      const arr = map.get(cat);
      if (arr) arr.push(idea);
      else map.set(cat, [idea]);
    }
    return Array.from(map.entries());
  }, [ideas]);

  const act = async (
    idea: CompanionIdea,
    action: 'prepare' | 'accept' | 'open_chat' | 'snooze' | 'dismiss',
    note?: string,
  ) => {
    if (busyId) return;
    setBusyId(idea.idea_id);
    setNotice(null);
    try {
      const res = await api.actOnIdea(idea.idea_id, {
        action,
        note,
        snooze_hours: action === 'snooze' ? 24 : undefined,
      });
      if (action === 'open_chat' && res.thread_id) {
        onOpenThread(res.thread_id);
        return;
      }
      if (action === 'prepare') {
        setNotice(t('preparingNotice'));
      } else if (action === 'dismiss' && res.learning_created) {
        setNotice(t('dismissedNotice'));
      }
      setDismissTarget(null);
      setDismissNote('');
      onRefresh();
    } catch (err) {
      setNotice(err instanceof Error ? err.message : t('actionError'));
    } finally {
      setBusyId(null);
    }
  };

  return (
    <div className="lb-scroll-y h-full w-full min-w-0 px-3.5 py-4 pb-24 sm:px-6 sm:py-6 md:pb-8">
      <div className="mx-auto w-full min-w-0 max-w-2xl space-y-5">
        <CompanionMascot variant="medallion" state={ringState} onClick={onOpenLearnings} />

        <div className="flex items-start justify-between gap-3 px-0.5">
          <div>
            <h2 className="text-xl font-semibold tracking-[-0.025em]">{c('navIdeas')}</h2>
            <p className="mt-0.5 text-xs lb-text-muted">
              {t('subtitle')}
            </p>
          </div>
          <button
            type="button"
            disabled={pulsing}
            onClick={() => void onPulseNow()}
            className="neu-btn inline-flex min-h-[42px] pointer-coarse:min-h-[44px] shrink-0 items-center gap-1.5 px-3.5 py-2 text-xs font-semibold disabled:opacity-60"
          >
            <RefreshCw className={`h-3.5 w-3.5 lb-text-accent ${pulsing ? 'animate-spin' : ''}`} />
            <span>{pulsing ? t('analyzing') : t('refresh')}</span>
          </button>
        </div>

        {pulseProblem && (
          <p role="status" className="lb-badge-warn rounded-xl border px-4 py-2.5 text-xs font-medium">
            {p(pulseProblem)}
          </p>
        )}

        {notice && (
          <div
            role="status"
            aria-live="polite"
            className="lb-badge-ok rounded-xl border px-4 py-2.5 text-xs font-medium"
          >
            {notice}
          </div>
        )}

        {grouped.length === 0 ? (
          <section className="neu-panel lb-animate-in flex flex-col items-center px-5 py-12 text-center">
            <div className="neu-well flex h-12 w-12 items-center justify-center rounded-2xl">
              <Lightbulb className="h-6 w-6 lb-text-accent" />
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
              <Sparkles className="lb-cta-icon h-4 w-4" />
              <span>{pulsing ? t('searchingSignals') : t('findIdeas')}</span>
            </button>
            )}
          </section>
        ) : (
          <div className="space-y-6">
            {grouped.map(([category, items]) => {
              const meta = CATEGORY_META[category] ?? CATEGORY_META.ops;
              const CatIcon = meta.icon;
              return (
                <section key={category} className="space-y-2.5">
                  <h3 className="px-1 text-xs font-semibold tracking-wide lb-text-dim">
                    {t(meta.label)}
                  </h3>
                  <ul role="list" className="divide-y divide-[var(--lb-border)] neu-panel overflow-hidden">
                    {items.map((idea) => {
                      const busy = busyId === idea.idea_id;
                      const isPreparing = idea.status === 'PREPARING';
                      const isReady = idea.status === 'READY' && Boolean(idea.library_item_id);
                      const showingDismiss = dismissTarget === idea.idea_id;

                      return (
                        <li key={idea.idea_id} className="p-4 transition hover:bg-[var(--lb-surface-hi)]">
                          <div className="flex items-start gap-3.5">
                            <div
                              className={`flex h-10 w-10 shrink-0 items-center justify-center rounded-2xl border ${meta.badgeBg}`}
                              aria-hidden="true"
                            >
                              <CatIcon className="h-5 w-5" />
                            </div>
                            <div className="min-w-0 flex-1">
                              <div className="flex flex-wrap items-center gap-2">
                                <h4 className="text-[15px] font-semibold leading-snug">
                                  {idea.title}
                                </h4>
                                {isPreparing && (
                                  <span className="lb-badge-warn inline-flex items-center gap-1 rounded-full border px-2 py-0.5 text-2xs font-medium">
                                    <Loader2 className="h-3 w-3 animate-spin" />
                                    <span>{t('preparing')}</span>
                                  </span>
                                )}
                                {isReady && (
                                  <span className="lb-badge-ok inline-flex items-center gap-1 rounded-full border px-2 py-0.5 text-2xs font-medium">
                                    <CheckCircle2 className="h-3 w-3" />
                                    <span>{t('readyInLibrary')}</span>
                                  </span>
                                )}
                              </div>

                              <p className="mt-1.5 text-[13.5px] leading-relaxed lb-text-muted">
                                {idea.summary}
                              </p>

                              {idea.feedback_note && (
                                <p className="mt-1 text-xs lb-text-dim">{idea.feedback_note}</p>
                              )}

                              <div className="mt-3 flex flex-wrap items-center gap-2">
                                {isReady ? (
                                  <button
                                    type="button"
                                    onClick={() => onOpenLibrary(idea.library_item_id!)}
                                    className="lb-cta-ivory inline-flex min-h-[40px] pointer-coarse:min-h-[44px] items-center gap-1.5 px-3.5 py-1.5 text-xs font-semibold"
                                  >
                                    <FileText className="lb-cta-icon h-3.5 w-3.5" />
                                    <span>{t('viewInLibrary')}</span>
                                  </button>
                                ) : (
                                  <button
                                    type="button"
                                    disabled={busy || isPreparing}
                                    onClick={() => void act(idea, 'prepare')}
                                    className="lb-cta-ivory inline-flex min-h-[40px] pointer-coarse:min-h-[44px] items-center gap-1.5 px-3.5 py-1.5 text-xs font-semibold disabled:opacity-55"
                                  >
                                    {isPreparing ? (
                                      <Loader2 className="h-3.5 w-3.5 animate-spin" />
                                    ) : (
                                      <Sparkles className="lb-cta-icon h-3.5 w-3.5" />
                                    )}
                                    <span>{isPreparing ? t('preparing') : t('prepare')}</span>
                                  </button>
                                )}

                                <button
                                  type="button"
                                  disabled={busy}
                                  onClick={() => void act(idea, 'open_chat')}
                                  className="neu-btn inline-flex min-h-[40px] pointer-coarse:min-h-[44px] items-center gap-1.5 px-3 py-1.5 text-xs font-medium"
                                >
                                  <MessageSquare className="h-3.5 w-3.5 lb-text-accent" />
                                  <span>{t('sideChat')}</span>
                                </button>

                                <button
                                  type="button"
                                  disabled={busy}
                                  onClick={() => void act(idea, 'snooze')}
                                  title={t('snooze24')}
                                  className="neu-btn inline-flex min-h-[40px] pointer-coarse:min-h-[44px] items-center gap-1 px-2.5 py-1.5 text-xs lb-text-muted"
                                >
                                  <Clock className="h-3.5 w-3.5" />
                                  <span>24h</span>
                                </button>

                                <button
                                  type="button"
                                  disabled={busy}
                                  onClick={() =>
                                    setDismissTarget(showingDismiss ? null : idea.idea_id)
                                  }
                                  aria-label={t('dismissIdea')}
                                  className="neu-btn ml-auto inline-flex min-h-[40px] pointer-coarse:min-h-[44px] items-center gap-1 px-2.5 py-1.5 text-xs lb-text-dim hover:text-rose-400"
                                >
                                  <X className="h-3.5 w-3.5" />
                                  <span>{t('dismiss')}</span>
                                </button>
                              </div>

                              {showingDismiss && (
                                <div className="mt-2.5 flex flex-wrap items-center gap-2 rounded-xl border border-[var(--lb-border)] p-2.5">
                                  <input
                                    type="text"
                                    value={dismissNote}
                                    onChange={(e) => setDismissNote(e.target.value)}
                                    placeholder={t('reasonPlaceholder')}
                                    className="neu-well min-h-[38px] flex-1 rounded-lg px-3 py-1.5 text-base sm:text-xs focus:outline-none"
                                  />
                                  <button
                                    type="button"
                                    disabled={busy}
                                    onClick={() =>
                                      void act(idea, 'dismiss', dismissNote.trim() || undefined)
                                    }
                                    className="neu-btn min-h-[38px] pointer-coarse:min-h-[44px] px-3 py-1.5 text-xs font-semibold text-rose-400"
                                  >
                                    {t('confirm')}
                                  </button>
                                </div>
                              )}
                            </div>
                          </div>
                        </li>
                      );
                    })}
                  </ul>
                </section>
              );
            })}
          </div>
        )}
      </div>
    </div>
  );
}

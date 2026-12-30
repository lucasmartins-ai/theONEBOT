import { useMemo, useState, type ComponentType } from 'react';
import { Briefcase, Film, Heart } from 'lucide-react';
import {
  ActivityIcon,
  ChatIcon,
  CheckRingIcon,
  ClockIcon,
  CloseIcon,
  FileTextIcon,
  IdeasIcon,
  LearningIcon,
  LoaderIcon,
  RefreshIcon,
} from '../components/icons/OnebotIcons';
import { api, type CompanionIdea } from '../api/client';
import { MascotBody } from '../components/CompanionMascot';
import { useT } from '../i18n';
import { pulseMsg, type PulseProblem } from '../i18n/messages/pulse';
import { ideasMsg, type IdeasKey } from '../i18n/messages/ideas';

interface IdeasViewProps {
  ideas: CompanionIdea[];
  pulsing: boolean;
  onPulseNow: () => Promise<void>;
  signalsConfigured: boolean;
  pulseProblem: PulseProblem | null;
  onRefresh: () => void;
  onOpenThread: (threadId: string) => void;
  onOpenLibrary: (libraryId: string) => void;
}

const CATEGORY_META: Record<
  string,
  { label: IdeasKey; icon: ComponentType<{ className?: string }> }
> = {
  sales: {
    label: 'catSales',
    icon: Briefcase,
  },
  content: {
    label: 'catContent',
    icon: Film,
  },
  product: {
    label: 'catProduct',
    icon: IdeasIcon,
  },
  personal: {
    label: 'catPersonal',
    icon: Heart,
  },
  learning: {
    label: 'catLearning',
    icon: LearningIcon,
  },
  ops: {
    label: 'catOps',
    icon: ActivityIcon,
  },
};

export function IdeasView({
  ideas,
  pulsing,
  onPulseNow,
  signalsConfigured,
  pulseProblem,
  onRefresh,
  onOpenThread,
  onOpenLibrary,
}: IdeasViewProps) {
  const t = useT(ideasMsg);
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
        <div className="flex items-start justify-between gap-3 px-0.5">
          <p className="self-center text-sm lb-text-muted">
              {t('subtitle')}
            </p>
          <button
            type="button"
            disabled={pulsing}
            onClick={() => void onPulseNow()}
            className="neu-btn inline-flex min-h-[42px] pointer-coarse:min-h-[44px] shrink-0 items-center gap-1.5 px-3.5 py-2 text-xs font-semibold disabled:opacity-60"
          >
            <RefreshIcon className={`h-4 w-4 lb-text-dim ${pulsing ? 'animate-spin' : ''}`} />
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
            <MascotBody state={pulsing ? 'thinking' : 'idle'} size={96} />
            <h3 className="mt-4 text-base font-semibold">{t('emptyTitle')}</h3>
            <p className="mt-1.5 max-w-sm text-sm leading-relaxed lb-text-muted">
              {t(signalsConfigured ? 'emptyBody' : 'emptyBodyNoSignals')}
            </p>
            {signalsConfigured && (
            <button
              type="button"
              disabled={pulsing}
              onClick={() => void onPulseNow()}
              className="neu-btn-gold mt-5 inline-flex min-h-[46px] items-center gap-2 px-5 py-2.5 text-sm font-semibold disabled:opacity-60"
            >
              <IdeasIcon className="h-4 w-4" />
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
                  <h3 className="text-xs font-medium lb-text-muted">
                    {t(meta.label)}
                  </h3>
                  <ul role="list" className="divide-y divide-[var(--lb-border)] neu-panel overflow-hidden">
                    {items.map((idea) => {
                      const busy = busyId === idea.idea_id;
                      const isPreparing = idea.status === 'PREPARING';
                      const isReady = idea.status === 'READY' && Boolean(idea.library_item_id);
                      const showingDismiss = dismissTarget === idea.idea_id;

                      return (
                        <li key={idea.idea_id} className="py-4">
                          <div className="flex items-start gap-3.5">
                            <CatIcon aria-hidden="true" className="mt-0.5 h-[18px] w-[18px] shrink-0 lb-text-dim" />
                            <div className="min-w-0 flex-1">
                              <div className="flex flex-wrap items-center gap-2">
                                <h4 className="text-[15px] font-semibold leading-snug">
                                  {idea.title}
                                </h4>
                                {isPreparing && (
                                  <span className="lb-tag lb-badge-warn">
                                    <LoaderIcon className="h-4 w-4 animate-spin" />
                                    <span>{t('preparing')}</span>
                                  </span>
                                )}
                                {isReady && (
                                  <span className="lb-tag lb-badge-ok">
                                    <CheckRingIcon className="h-4 w-4" />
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
                                    className="neu-btn inline-flex min-h-[36px] pointer-coarse:min-h-[44px] items-center gap-1.5 px-3 text-xs font-medium"
                                  >
                                    <FileTextIcon className="h-4 w-4" />
                                    <span>{t('viewInLibrary')}</span>
                                  </button>
                                ) : (
                                  <button
                                    type="button"
                                    disabled={busy || isPreparing}
                                    onClick={() => void act(idea, 'prepare')}
                                    className="neu-btn inline-flex min-h-[36px] pointer-coarse:min-h-[44px] items-center gap-1.5 px-3 text-xs font-medium disabled:opacity-55"
                                  >
                                    {isPreparing ? (
                                      <LoaderIcon className="h-4 w-4 animate-spin" />
                                    ) : (
                                      <IdeasIcon className="h-4 w-4" />
                                    )}
                                    <span>{isPreparing ? t('preparing') : t('prepare')}</span>
                                  </button>
                                )}

                                <button
                                  type="button"
                                  disabled={busy}
                                  onClick={() => void act(idea, 'open_chat')}
                                  className="lb-quiet-btn"
                                >
                                  <ChatIcon className="h-4 w-4" />
                                  <span>{t('sideChat')}</span>
                                </button>

                                <button
                                  type="button"
                                  disabled={busy}
                                  onClick={() => void act(idea, 'snooze')}
                                  title={t('snooze24')}
                                  className="lb-quiet-btn"
                                >
                                  <ClockIcon className="h-4 w-4" />
                                  <span>24h</span>
                                </button>

                                <button
                                  type="button"
                                  disabled={busy}
                                  onClick={() =>
                                    setDismissTarget(showingDismiss ? null : idea.idea_id)
                                  }
                                  aria-label={t('dismissIdea')}
                                  className="lb-quiet-btn ml-auto hover:!text-[var(--lb-danger)]"
                                >
                                  <CloseIcon className="h-4 w-4" />
                                  <span>{t('dismiss')}</span>
                                </button>
                              </div>

                              {showingDismiss && (
                                <div className="mt-2.5 flex flex-wrap items-center gap-2">
                                  <input
                                    type="text"
                                    value={dismissNote}
                                    onChange={(e) => setDismissNote(e.target.value)}
                                    placeholder={t('reasonPlaceholder')}
                                    className="neu-well min-h-[38px] flex-1 rounded-lg px-3 py-1.5 text-base sm:text-xs"
                                  />
                                  <button
                                    type="button"
                                    disabled={busy}
                                    onClick={() =>
                                      void act(idea, 'dismiss', dismissNote.trim() || undefined)
                                    }
                                    className="neu-btn min-h-[38px] pointer-coarse:min-h-[44px] px-3 py-1.5 text-xs font-semibold text-[var(--lb-danger)]"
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

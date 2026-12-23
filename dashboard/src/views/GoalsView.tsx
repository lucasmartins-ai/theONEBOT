import { useMemo, useState } from 'react';
import {
  Check,
  ChevronDown,
  ChevronRight,
  ChevronUp,
  FileText,
  MoreVertical,
  Pause,
  Play,
  Plus,
  RefreshCw,
  Target,
} from 'lucide-react';
import { api, type GoalItem } from '../api/client';
import { CompanionMascot } from '../components/CompanionMascot';
import type { RingState } from '../components/RingEmblem';
import { fmtRelativePast } from '../utils/humanize';
import { useT } from '../i18n';
import { common } from '../i18n/messages/common';
import { goalsMsg, type GoalsKey } from '../i18n/messages/goals';

interface GoalsViewProps {
  goals: GoalItem[];
  ringState?: RingState;
  onRefresh: () => void;
  onOpenLibrary: (libraryId: string) => void;
  onCreateGoalChat: (goal: GoalItem) => void;
  onOpenLearnings?: () => void;
}

const GOAL_CATEGORIES: readonly { id: string; label: GoalsKey }[] = [
  { id: 'sales', label: 'catSales' },
  { id: 'content', label: 'catContent' },
  { id: 'product', label: 'catProduct' },
  { id: 'ops', label: 'catOps' },
  { id: 'personal', label: 'catPersonal' },
];

export function GoalsView({
  goals,
  ringState = 'idle',
  onRefresh,
  onOpenLibrary,
  onCreateGoalChat,
  onOpenLearnings,
}: GoalsViewProps) {
  const t = useT(goalsMsg);
  const c = useT(common);
  const [showAll, setShowAll] = useState(false);
  const [menuOpenId, setMenuOpenId] = useState<string | null>(null);
  const [busyId, setBusyId] = useState<string | null>(null);
  const [newCategory, setNewCategory] = useState<string>('sales');
  const [newPrompt, setNewPrompt] = useState('');
  const [creating, setCreating] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);

  const activeGoals = useMemo(
    () => goals.filter((g) => g.status === 'ACTIVE'),
    [goals],
  );
  const secondaryGoals = useMemo(
    () => goals.filter((g) => g.status !== 'ACTIVE'),
    [goals],
  );

  const activeCount = activeGoals.length;
  const primaryList = activeGoals.length > 0 ? activeGoals : secondaryGoals;
  const displayed = showAll ? primaryList : primaryList.slice(0, 4);
  const hiddenCount = Math.max(0, primaryList.length - 4);

  const toggleDone = async (g: GoalItem) => {
    setBusyId(g.goal_id);
    try {
      const nextStatus: GoalItem['status'] = g.status === 'DONE' ? 'ACTIVE' : 'DONE';
      await api.patchGoal(g.goal_id, { status: nextStatus });
      onRefresh();
    } finally {
      setBusyId(null);
    }
  };

  const togglePause = async (g: GoalItem) => {
    setBusyId(g.goal_id);
    setMenuOpenId(null);
    try {
      const nextStatus: GoalItem['status'] = g.status === 'PAUSED' ? 'ACTIVE' : 'PAUSED';
      await api.patchGoal(g.goal_id, { status: nextStatus });
      onRefresh();
    } finally {
      setBusyId(null);
    }
  };

  const checkNow = async (g: GoalItem) => {
    setBusyId(g.goal_id);
    setMenuOpenId(null);
    try {
      await api.checkGoalNow(g.goal_id);
      setNotice(t('checkScheduled', { title: g.title }));
      onRefresh();
    } finally {
      setBusyId(null);
    }
  };

  const handlePlanGoal = async (e: React.FormEvent) => {
    e.preventDefault();
    const trimmed = newPrompt.trim();
    if (!trimmed || creating) return;
    setCreating(true);
    setNotice(null);
    try {
      await api.planGoal(newCategory, trimmed);
      setNewPrompt('');
      setNotice(t('created'));
      onRefresh();
    } catch {
      try {
        await api.createGoal({ title: trimmed.slice(0, 120), description: trimmed });
        setNewPrompt('');
        onRefresh();
      } catch (err) {
        setNotice(err instanceof Error ? err.message : t('createFailed'));
      }
    } finally {
      setCreating(false);
    }
  };

  const renderGoalRow = (g: GoalItem) => {
    const isDone = g.status === 'DONE';
    const isPaused = g.status === 'PAUSED';
    const menuOpen = menuOpenId === g.goal_id;
    return (
      <li key={g.goal_id} className="relative p-4">
        <div className="flex items-start gap-3">
          <button
            type="button"
            disabled={busyId === g.goal_id}
            onClick={() => void toggleDone(g)}
            aria-label={isDone ? t('reopen', { title: g.title }) : t('complete', { title: g.title })}
            className={`mt-0.5 flex h-6 pointer-coarse:h-11 w-6 pointer-coarse:w-11 shrink-0 items-center justify-center rounded-md border transition ${
              isDone
                ? 'border-emerald-400 bg-emerald-500/20 text-emerald-400'
                : 'border-[var(--lb-border-strong)] hover:border-amber-400/60'
            }`}
          >
            {isDone && <Check className="h-3.5 w-3.5 stroke-[2.5]" />}
          </button>

          <div className="min-w-0 flex-1">
            <div className="flex items-center gap-2">
              <h3
                className={`text-[15px] font-semibold leading-snug ${
                  isDone ? 'line-through opacity-60' : ''
                }`}
              >
                {g.title}
              </h3>
              {isPaused && (
                <span className="lb-badge-neutral rounded-full border px-2 py-0.5 text-2xs">
                  {t('pausedBadge')}
                </span>
              )}
            </div>

            <p className="mt-1 text-[13.5px] leading-relaxed lb-text-muted">
              {g.last_summary || g.description}
            </p>

            {g.next_action && (
              <p className="mt-1 text-xs lb-text-accent">{t('next', { action: g.next_action })}</p>
            )}

            {g.last_check_at && (
              <p className="mt-1 text-2xs lb-text-dim tabular-nums">
                {t('lastCheck', { when: fmtRelativePast(g.last_check_at) })}
              </p>
            )}
          </div>

          <div className="relative shrink-0">
            <button
              type="button"
              onClick={() => setMenuOpenId(menuOpen ? null : g.goal_id)}
              aria-label={t('actionsFor', { title: g.title })}
              className="flex h-9 pointer-coarse:h-11 w-9 pointer-coarse:w-11 items-center justify-center rounded-xl lb-text-muted hover:bg-[var(--lb-surface-hi)]"
            >
              <MoreVertical className="h-4 w-4" />
            </button>

            {menuOpen && (
              <div className="neu-panel absolute top-10 right-0 z-20 w-48 space-y-1 p-1.5 shadow-xl">
                <button
                  type="button"
                  onClick={() => void checkNow(g)}
                  className="flex min-h-[38px] pointer-coarse:min-h-[44px] w-full items-center gap-2 rounded-lg px-2.5 text-left text-xs font-medium hover:bg-[var(--lb-surface-hi)]"
                >
                  <RefreshCw className="h-3.5 w-3.5 lb-text-accent" />
                  <span>{t('checkInNow')}</span>
                </button>
                <button
                  type="button"
                  onClick={() => void togglePause(g)}
                  className="flex min-h-[38px] pointer-coarse:min-h-[44px] w-full items-center gap-2 rounded-lg px-2.5 text-left text-xs font-medium hover:bg-[var(--lb-surface-hi)]"
                >
                  {isPaused ? (
                    <Play className="h-3.5 w-3.5 text-emerald-400" />
                  ) : (
                    <Pause className="h-3.5 w-3.5 text-amber-400" />
                  )}
                  <span>{isPaused ? t('resume') : t('pause')}</span>
                </button>
                <button
                  type="button"
                  onClick={() => {
                    setMenuOpenId(null);
                    onCreateGoalChat(g);
                  }}
                  className="flex min-h-[38px] pointer-coarse:min-h-[44px] w-full items-center gap-2 rounded-lg px-2.5 text-left text-xs font-medium hover:bg-[var(--lb-surface-hi)]"
                >
                  <Target className="h-3.5 w-3.5 lb-text-accent" />
                  <span>{t('openSideChat')}</span>
                </button>
                {g.library_item_id && (
                  <button
                    type="button"
                    onClick={() => {
                      setMenuOpenId(null);
                      onOpenLibrary(g.library_item_id!);
                    }}
                    className="flex min-h-[38px] pointer-coarse:min-h-[44px] w-full items-center gap-2 rounded-lg px-2.5 text-left text-xs font-medium hover:bg-[var(--lb-surface-hi)]"
                  >
                    <FileText className="h-3.5 w-3.5 lb-text-accent" />
                    <span>{t('viewInLibrary')}</span>
                  </button>
                )}
              </div>
            )}
          </div>
        </div>
      </li>
    );
  };

  return (
    <div className="lb-scroll-y h-full w-full min-w-0 px-3.5 py-4 pb-24 sm:px-6 sm:py-6 md:pb-8">
      <div className="mx-auto w-full min-w-0 max-w-2xl space-y-5">
        <CompanionMascot variant="medallion" state={ringState} onClick={onOpenLearnings} />

        <div className="px-0.5">
          <h2 className="text-xl font-semibold tracking-[-0.025em]">{c('navGoals')}</h2>
          <div className="mt-2 flex items-center gap-2">
            <span className="lb-tracking-dot h-2.5 w-2.5 rounded-full bg-emerald-400" aria-hidden="true" />
            <span className="text-sm font-medium text-emerald-400">
              Tracking {activeCount > 0 ? t('activeCount', { n: activeCount }) : ''}
            </span>
          </div>
        </div>

        {notice && (
          <div
            role="status"
            aria-live="polite"
            className="lb-badge-ok rounded-xl border px-4 py-2.5 text-xs font-medium"
          >
            {notice}
          </div>
        )}

        {displayed.length === 0 ? (
          <section className="neu-panel p-6 text-center">
            <Target className="mx-auto h-7 w-7 lb-text-accent" />
            <p className="mt-2 text-sm lb-text-muted">
              {t('emptyActive')}
            </p>
          </section>
        ) : (
          <ul role="list" className="neu-panel divide-y divide-[var(--lb-border)] overflow-visible">
            {displayed.map((g) => renderGoalRow(g))}
          </ul>
        )}

        {hiddenCount > 0 && (
          <button
            type="button"
            onClick={() => setShowAll((v) => !v)}
            className="inline-flex min-h-[40px] pointer-coarse:min-h-[44px] items-center gap-1.5 px-2 text-xs font-medium lb-text-muted hover:lb-text"
          >
            {showAll ? <ChevronUp className="h-4 w-4" /> : <ChevronDown className="h-4 w-4" />}
            <span>{showAll ? t('showLess') : t('showMore', { n: hiddenCount })}</span>
          </button>
        )}

        {activeGoals.length > 0 && secondaryGoals.length > 0 && (
          <details className="lb-disclosure">
            <summary>
              <span className="inline-flex items-center gap-2">
                <ChevronRight className="lb-disclosure-chev h-4 w-4 lb-text-dim" />
                <span className="font-medium">{t('pausedDone')}</span>
              </span>
              <span className="font-mono text-xs lb-text-dim tabular-nums">
                {t('goalCount', { n: secondaryGoals.length })}
              </span>
            </summary>
            <ul role="list" className="divide-y divide-[var(--lb-border)] border-t border-[var(--lb-border)]">
              {secondaryGoals.map((g) => renderGoalRow(g))}
            </ul>
          </details>
        )}

        {/* Create a Goal */}
        <section className="neu-panel p-4 sm:p-5">
          <h3 className="text-base font-semibold">{t('createTitle')}</h3>
          <p className="mt-1 text-xs leading-relaxed lb-text-muted">
            {t('createHint')}
          </p>

          <form onSubmit={(e) => void handlePlanGoal(e)} className="mt-3 space-y-3">
            <div className="flex flex-wrap gap-1.5">
              {GOAL_CATEGORIES.map((cat) => (
                <button
                  key={cat.id}
                  type="button"
                  onClick={() => setNewCategory(cat.id)}
                  className={`min-h-[36px] pointer-coarse:min-h-[44px] rounded-full px-3 py-1 text-xs font-medium transition ${
                    newCategory === cat.id
                      ? 'neu-active lb-text-accent'
                      : 'neu-btn lb-text-muted'
                  }`}
                >
                  {t(cat.label)}
                </button>
              ))}
            </div>

            <textarea
              rows={2}
              value={newPrompt}
              onChange={(e) => setNewPrompt(e.target.value)}
              placeholder={t('placeholder')}
              className="neu-well w-full resize-none rounded-xl px-3.5 py-2.5 text-base sm:text-sm focus:outline-none"
            />

            <button
              type="submit"
              disabled={creating || !newPrompt.trim()}
              className="lb-cta-ivory inline-flex min-h-[44px] items-center gap-2 px-4 py-2 text-sm font-semibold disabled:opacity-50"
            >
              <Plus className="lb-cta-icon h-4 w-4" />
              <span>{creating ? t('structuring') : t('createPlan')}</span>
            </button>
          </form>
        </section>
      </div>
    </div>
  );
}

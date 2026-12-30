import { useMemo, useState } from 'react';
import {
  CheckIcon,
  ChevronDownIcon,
  ChevronRightIcon,
  ChevronUpIcon,
  FileTextIcon,
  GoalsIcon,
  MoreIcon,
  PauseIcon,
  PlayIcon,
  PlusIcon,
  RefreshIcon,
} from '../components/icons/OnebotIcons';
import { api, type GoalItem } from '../api/client';
import { MascotBody } from '../components/CompanionMascot';
import { fmtRelativePast } from '../utils/humanize';
import { useT } from '../i18n';
import { goalsMsg, type GoalsKey } from '../i18n/messages/goals';

interface GoalsViewProps {
  goals: GoalItem[];
  onRefresh: () => void;
  onOpenLibrary: (libraryId: string) => void;
  onCreateGoalChat: (goal: GoalItem) => void;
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
  onRefresh,
  onOpenLibrary,
  onCreateGoalChat,
}: GoalsViewProps) {
  const t = useT(goalsMsg);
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
      <li key={g.goal_id} className="relative py-4">
        <div className="flex items-start gap-3">
          <button
            type="button"
            disabled={busyId === g.goal_id}
            onClick={() => void toggleDone(g)}
            aria-label={isDone ? t('reopen', { title: g.title }) : t('complete', { title: g.title })}
            className={`mt-0.5 flex h-6 pointer-coarse:h-11 w-6 pointer-coarse:w-11 shrink-0 items-center justify-center rounded-md border transition ${
              isDone
                ? 'border-transparent bg-[var(--lb-press)] text-[var(--lb-phosphor)]'
                : 'border-[var(--lb-border-strong)] hover:border-[var(--lb-text-muted)]'
            }`}
          >
            {isDone && <CheckIcon className="h-4 w-4" />}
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
                <span className="lb-tag lb-badge-neutral">
                  {t('pausedBadge')}
                </span>
              )}
            </div>

            <p className="mt-1 text-[13.5px] leading-relaxed lb-text-muted">
              {g.last_summary || g.description}
            </p>

            {g.next_action && (
              <p className="mt-1 text-xs lb-text-dim">{t('next', { action: g.next_action })}</p>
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
              className="lb-icon-btn"
            >
              <MoreIcon className="h-4 w-4" />
            </button>

            {menuOpen && (
              <div className="lb-menu absolute top-10 right-0 z-20 w-52">
                <button
                  type="button"
                  onClick={() => void checkNow(g)}
                  className="lb-menu-item"
                >
                  <RefreshIcon className="h-4 w-4" />
                  <span>{t('checkInNow')}</span>
                </button>
                <button
                  type="button"
                  onClick={() => void togglePause(g)}
                  className="lb-menu-item"
                >
                  {isPaused ? (
                    <PlayIcon className="h-4 w-4" />
                  ) : (
                    <PauseIcon className="h-4 w-4" />
                  )}
                  <span>{isPaused ? t('resume') : t('pause')}</span>
                </button>
                <button
                  type="button"
                  onClick={() => {
                    setMenuOpenId(null);
                    onCreateGoalChat(g);
                  }}
                  className="lb-menu-item"
                >
                  <GoalsIcon className="h-4 w-4" />
                  <span>{t('openSideChat')}</span>
                </button>
                {g.library_item_id && (
                  <button
                    type="button"
                    onClick={() => {
                      setMenuOpenId(null);
                      onOpenLibrary(g.library_item_id!);
                    }}
                    className="lb-menu-item"
                  >
                    <FileTextIcon className="h-4 w-4" />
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
        {activeCount > 0 && (
          <p className="flex items-center gap-2 text-sm lb-text-muted">
            <span className="lb-dot" data-tone="busy" aria-hidden="true" />
            {t('activeCount', { n: activeCount })}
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

        {displayed.length === 0 ? (
          <section className="neu-panel p-6 text-center">
            <MascotBody state="idle" size={84} />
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
            {showAll ? <ChevronUpIcon className="h-4 w-4" /> : <ChevronDownIcon className="h-4 w-4" />}
            <span>{showAll ? t('showLess') : t('showMore', { n: hiddenCount })}</span>
          </button>
        )}

        {activeGoals.length > 0 && secondaryGoals.length > 0 && (
          <details className="lb-disclosure">
            <summary>
              <span className="inline-flex items-center gap-2">
                <ChevronRightIcon className="lb-disclosure-chev h-4 w-4 lb-text-dim" />
                <span className="font-medium">{t('pausedDone')}</span>
              </span>
              <span className="text-xs lb-text-dim tabular-nums">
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
          <h3 className="lb-section-title">{t('createTitle')}</h3>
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
                  aria-pressed={newCategory === cat.id}
                  className="lb-pick"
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
              className="neu-well w-full resize-none rounded-xl px-3.5 py-2.5 text-base sm:text-sm"
            />

            <button
              type="submit"
              disabled={creating || !newPrompt.trim()}
              className="neu-btn-gold inline-flex min-h-[44px] items-center gap-2 px-4 py-2 text-sm font-semibold disabled:opacity-50"
            >
              <PlusIcon className="h-4 w-4" />
              <span>{creating ? t('structuring') : t('createPlan')}</span>
            </button>
          </form>
        </section>
      </div>
    </div>
  );
}

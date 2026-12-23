import { useMemo, useState } from 'react';
import {
  Activity,
  AlertTriangle,
  CheckCircle2,
  Clock,
  Cpu,
  HeartPulse,
  Play,
  RefreshCw,
  Search,
  ShieldAlert,
  ShieldCheck,
  Smartphone,
  Sparkles,
  Wrench,
} from 'lucide-react';
import {
  api,
  type ApprovalItem,
  type CronItem,
  type HealthDetailsResponse,
} from '../api/client';
import {
  categorizeCron,
  fmtRelativePast,
  fmtUpcoming,
  fmtUptime,
  friendlyCategoryLabel,
  friendlyCronName,
  friendlyCronStatus,
  friendlyHealSource,
} from '../utils/humanize';
import type { UiMode } from '../utils/uiMode';
import { getLocale, useLang, useT } from '../i18n';
import { healthMsg } from '../i18n/messages/health';

interface HealthHubViewProps {
  health: HealthDetailsResponse | null;
  crons: CronItem[];
  approvals: ApprovalItem[];
  sseConnected: boolean;
  uiMode: UiMode;
  onRefresh: () => void;
  onOpenApprovals: () => void;
  onOpenAdvancedPool?: () => void;
}

type RoutineFilter = 'issues' | 'marketing' | 'whatsapp' | 'enabled' | 'all';

function statusBadgeClass(tone: 'ok' | 'running' | 'error' | 'warn' | 'idle'): string {
  switch (tone) {
    case 'ok':
      return 'lb-badge-ok';
    case 'running':
      return 'lb-badge-accent';
    case 'error':
      return 'lb-badge-err';
    case 'warn':
      return 'lb-badge-warn';
    default:
      return 'lb-badge-neutral';
  }
}

export function HealthHubView({
  health,
  crons,
  approvals,
  sseConnected,
  uiMode,
  onRefresh,
  onOpenApprovals,
  onOpenAdvancedPool,
}: HealthHubViewProps) {
  const t = useT(healthMsg);
  const lang = useLang();
  const [healing, setHealing] = useState(false);
  const [healFeedback, setHealFeedback] = useState<{
    tone: 'ok' | 'warn' | 'err';
    text: string;
  } | null>(null);
  const [runningCronId, setRunningCronId] = useState<string | null>(null);
  const [cronRunFeedback, setCronRunFeedback] = useState<{
    id: string;
    ok: boolean;
    text: string;
  } | null>(null);
  const [filter, setFilter] = useState<RoutineFilter>('enabled');
  const [query, setQuery] = useState('');

  const enabledCrons = useMemo(() => crons.filter((c) => c.enabled), [crons]);

  const counts = useMemo(() => {
    let issues = 0;
    let marketing = 0;
    let whatsapp = 0;
    let ok = 0;
    for (const c of enabledCrons) {
      if (c.last_status === 'FAILED' || c.last_status === 'INTERRUPTED') issues += 1;
      if (c.last_status === 'DONE') ok += 1;
      const cat = categorizeCron(c);
      if (cat === 'marketing') marketing += 1;
      if (cat === 'whatsapp') whatsapp += 1;
    }
    return {
      enabled: enabledCrons.length,
      issues,
      marketing,
      whatsapp,
      ok,
      all: crons.length,
    };
  }, [crons.length, enabledCrons]);

  const visibleCrons = useMemo(() => {
    let list = crons;
    if (filter === 'enabled') {
      list = enabledCrons;
    } else if (filter === 'issues') {
      list = enabledCrons.filter(
        (c) => c.last_status === 'FAILED' || c.last_status === 'INTERRUPTED',
      );
    } else if (filter === 'marketing') {
      list = enabledCrons.filter((c) => categorizeCron(c) === 'marketing');
    } else if (filter === 'whatsapp') {
      list = enabledCrons.filter((c) => categorizeCron(c) === 'whatsapp');
    }

    const q = query.trim().toLowerCase();
    if (q) {
      list = list.filter((c) => {
        const nice = friendlyCronName(c.name).toLowerCase();
        return nice.includes(q) || c.name.toLowerCase().includes(q);
      });
    }

    return [...list].sort((a, b) => {
      const rank = (s?: string | null) =>
        s === 'FAILED' ? 0 : s === 'INTERRUPTED' ? 1 : s === 'RUNNING' ? 2 : 3;
      const diff = rank(a.last_status) - rank(b.last_status);
      if (diff !== 0) return diff;
      return friendlyCronName(a.name).localeCompare(friendlyCronName(b.name), getLocale());
    });
  }, [crons, enabledCrons, filter, query, lang]);

  const handleTriggerHeal = async () => {
    if (healing) return;
    setHealing(true);
    setHealFeedback(null);
    try {
      const res = await api.triggerHeal();
      const healedCount = res.actions.filter((a) => a.outcome === 'healed').length;
      if (healedCount > 0) {
        setHealFeedback({
          tone: 'ok',
          text: t('healedCount', { n: healedCount }),
        });
      } else if (res.health.issues.length > 0) {
        setHealFeedback({
          tone: 'warn',
          text: t('checkedWithIssues', { n: res.health.issues.length }),
        });
      } else {
        setHealFeedback({
          tone: 'ok',
          text: t('allChecked'),
        });
      }
      onRefresh();
    } catch (err) {
      setHealFeedback({
        tone: 'err',
        text: err instanceof Error ? err.message : t('checkFailed'),
      });
    } finally {
      setHealing(false);
    }
  };

  const handleRunCron = async (cronId: string, cronName: string) => {
    if (runningCronId) return;
    setRunningCronId(cronId);
    setCronRunFeedback(null);
    try {
      await api.runCron(cronId);
      setCronRunFeedback({
        id: cronId,
        ok: true,
        text: t('cronStarted', { name: friendlyCronName(cronName) }),
      });
      onRefresh();
    } catch (err) {
      setCronRunFeedback({
        id: cronId,
        ok: false,
        text: err instanceof Error ? err.message : t('cronRunFailed'),
      });
    } finally {
      setRunningCronId(null);
    }
  };

  const overall = !sseConnected
    ? 'critical'
    : health?.overall ?? (counts.issues > 0 ? 'degraded' : 'healthy');

  const issues = health?.issues ?? [];
  const recentHeals = health?.recent_heals ?? [];
  const totalAttention = approvals.length + issues.length;

  const heroMeta =
    overall === 'healthy'
      ? {
          title: t('heroHealthy'),
          subtitle: health
            ? t('heroHealthySubWithHealth', { uptime: fmtUptime(health.uptime_secs), n: health.scheduler.enabled })
            : t('heroHealthySub', { n: counts.enabled }),
          ringClass: 'lb-hero-ok',
          iconClass: 'lb-status-icon-ok',
        }
      : overall === 'degraded'
        ? {
            title:
              issues.length > 0
                ? t('heroDegradedIssues', { n: issues.length })
                : t('heroDegraded'),
            subtitle:
              health && health.whatsapp.enabled && !health.whatsapp.connected
                ? t('heroDegradedWhatsapp')
                : t('heroDegradedSub'),
            ringClass: 'lb-hero-warn',
            iconClass: 'lb-status-icon-warn',
          }
        : {
            title: !sseConnected ? t('heroReconnecting') : t('heroRecovering'),
            subtitle: !sseConnected
              ? t('heroReconnectingSub')
              : t('heroRecoveringSub'),
            ringClass: 'lb-hero-err',
            iconClass: 'lb-status-icon-err',
          };

  const filterChips: { id: RoutineFilter; label: string; count: number }[] = [
    ...(counts.issues > 0
      ? [{ id: 'issues' as const, label: t('chipAttention'), count: counts.issues }]
      : []),
    { id: 'enabled', label: t('chipActive'), count: counts.enabled },
    { id: 'marketing', label: t('chipMarketing'), count: counts.marketing },
    { id: 'whatsapp', label: t('chipWhatsapp'), count: counts.whatsapp },
    ...(uiMode === 'advanced'
      ? [{ id: 'all' as const, label: t('chipAll'), count: counts.all }]
      : []),
  ];

  return (
    <div className="lb-scroll-y h-full w-full min-w-0 px-3.5 py-4 pb-8 sm:px-6 sm:py-6">
      <div className="mx-auto w-full min-w-0 max-w-4xl space-y-5">
        {/* Traffic-Light System Hero */}
        <section className={`neu-panel lb-animate-in relative overflow-hidden p-5 sm:p-6 ${heroMeta.ringClass}`}>
          <div className="flex flex-col gap-4 sm:flex-row sm:items-center sm:justify-between">
            <div className="flex items-start gap-3.5">
              <div
                className={`flex h-12 w-12 shrink-0 items-center justify-center rounded-2xl ${heroMeta.iconClass}`}
              >
                {overall === 'healthy' ? (
                  <ShieldCheck aria-hidden="true" className="h-6 w-6" />
                ) : overall === 'degraded' ? (
                  <AlertTriangle aria-hidden="true" className="h-6 w-6" />
                ) : (
                  <HeartPulse aria-hidden="true" className="h-6 w-6" />
                )}
              </div>
              <div className="min-w-0">
                <h2 className="text-lg font-semibold tracking-[-0.015em] text-balance sm:text-xl">
                  {heroMeta.title}
                </h2>
                <p className="mt-1 text-sm leading-relaxed lb-text-muted">{heroMeta.subtitle}</p>
              </div>
            </div>

            <div className="flex shrink-0 flex-col gap-2 sm:flex-row">
              <button
                type="button"
                disabled={healing}
                onClick={() => void handleTriggerHeal()}
                className="neu-btn-gold inline-flex min-h-[46px] items-center justify-center gap-2 px-4 py-2.5 text-sm font-semibold disabled:opacity-55"
              >
                <Wrench aria-hidden="true" className={`h-4 w-4 ${healing ? 'animate-spin' : ''}`} />
                <span>{healing ? t('checking') : t('checkAndFix')}</span>
              </button>
              {uiMode === 'advanced' && onOpenAdvancedPool && (
                <button
                  type="button"
                  onClick={onOpenAdvancedPool}
                  className="neu-btn inline-flex min-h-[46px] items-center justify-center gap-1.5 px-3.5 py-2.5 text-xs font-medium"
                >
                  <Cpu aria-hidden="true" className="h-4 w-4 lb-text-accent" />
                  <span>{t('techPool')}</span>
                </button>
              )}
            </div>
          </div>

          {healFeedback && (
            <div
              role="status"
              aria-live="polite"
              className={`mt-4 rounded-xl border px-3.5 py-2.5 text-sm font-medium ${
                healFeedback.tone === 'ok'
                  ? 'lb-badge-ok'
                  : healFeedback.tone === 'warn'
                    ? 'lb-badge-warn'
                    : 'lb-badge-err'
              }`}
            >
              {healFeedback.text}
            </div>
          )}

          {/* 4 Scannable Status Tiles */}
          <div className="mt-5 grid grid-cols-2 gap-2.5 sm:grid-cols-4">
            <div className="neu-well p-3.5">
              <div className="flex items-center justify-between gap-1 text-xs font-medium lb-text-muted">
                <span>{t('tileOrchestrator')}</span>
                <Activity aria-hidden="true" className="h-3.5 w-3.5 lb-text-accent" />
              </div>
              <p className="mt-1.5 text-base font-semibold tabular-nums">
                {sseConnected ? t('online') : t('offline')}
              </p>
              <p className="mt-0.5 text-xs lb-text-dim">
                {health?.daemon.watchdog_active
                  ? t('watchdogActive')
                  : health
                    ? t('heartbeat', { n: health.daemon.tick_age_secs })
                    : t('tracking')}
              </p>
            </div>

            <div className="neu-well p-3.5">
              <div className="flex items-center justify-between gap-1 text-xs font-medium lb-text-muted">
                <span>{t('tileRoutines')}</span>
                <Clock aria-hidden="true" className="h-3.5 w-3.5 lb-text-accent" />
              </div>
              <p className="mt-1.5 text-base font-semibold tabular-nums">
                {health
                  ? `${health.scheduler.enabled - health.scheduler.failing}/${health.scheduler.enabled}`
                  : `${counts.enabled - counts.issues}/${counts.enabled}`}{' '}
                <span className="text-xs font-normal lb-text-muted">OK</span>
              </p>
              <p className="mt-0.5 text-xs lb-text-dim tabular-nums">
                {health && health.scheduler.in_flight > 0
                  ? t('running', { n: health.scheduler.in_flight })
                  : counts.issues > 0
                    ? t('withAlert', { n: counts.issues })
                    : t('noDelays')}
              </p>
            </div>

            <div className="neu-well p-3.5">
              <div className="flex items-center justify-between gap-1 text-xs font-medium lb-text-muted">
                <span>WhatsApp</span>
                <Smartphone aria-hidden="true" className="h-3.5 w-3.5 lb-text-accent" />
              </div>
              <p className="mt-1.5 text-base font-semibold">
                {!health
                  ? '—'
                  : !health.whatsapp.enabled
                    ? t('paused')
                    : health.whatsapp.connected
                      ? t('connected')
                      : t('reconnecting')}
              </p>
              <p className="mt-0.5 text-xs lb-text-dim">
                {health?.whatsapp.connected
                  ? t('gatewayActive')
                  : health?.whatsapp.enabled
                    ? t('selfHealMonitoring')
                    : t('webMode')}
              </p>
            </div>

            <div className="neu-well p-3.5">
              <div className="flex items-center justify-between gap-1 text-xs font-medium lb-text-muted">
                <span>{t('tileAis')}</span>
                <Sparkles aria-hidden="true" className="h-3.5 w-3.5 lb-text-accent" />
              </div>
              <p className="mt-1.5 text-base font-semibold tabular-nums">
                {health
                  ? `${health.slots_summary.ready}/${health.slots_summary.total}`
                  : '—'}
              </p>
              <p className="mt-0.5 text-xs lb-text-dim">
                {health && health.slots_summary.cooldown > 0
                  ? t('shortPause', { n: health.slots_summary.cooldown })
                  : t('readyToAnswer')}
              </p>
            </div>
          </div>
        </section>

        {/* Attention Required Block (zero clutter when everything is green) */}
        {totalAttention > 0 && (
          <section className="space-y-3">
            <div className="flex items-center justify-between px-0.5">
              <h2 className="text-sm font-semibold tracking-[-0.01em]">
                {t('needsAttentionNow', { n: totalAttention })}
              </h2>
            </div>

            {approvals.length > 0 && (
              <button
                type="button"
                onClick={onOpenApprovals}
                className="neu-card flex min-h-[60px] w-full items-center justify-between gap-3 border-amber-400/40 p-4 text-left transition"
              >
                <div className="flex min-w-0 items-center gap-3">
                  <span className="lb-status-icon-warn flex h-10 w-10 shrink-0 items-center justify-center rounded-xl">
                    <ShieldAlert aria-hidden="true" className="h-5 w-5" />
                  </span>
                  <div className="min-w-0">
                    <p className="text-sm font-semibold">
                      {t('approvalsWaiting', { n: approvals.length })}
                    </p>
                    <p className="mt-0.5 truncate text-xs lb-text-muted">
                      {approvals[0].action_summary}
                    </p>
                  </div>
                </div>
                <span className="neu-btn-gold shrink-0 px-3 py-1.5 text-xs font-semibold">
                  {t('review')}
                </span>
              </button>
            )}

            {issues.map((issue) => {
              const busy = runningCronId === issue.cron_id;
              return (
                <article key={`${issue.cron_id}-${issue.status}`} className="neu-card p-4">
                  <div className="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
                    <div className="min-w-0 flex-1 space-y-1.5">
                      <div className="flex flex-wrap items-center gap-2">
                        <h3 className="text-sm font-semibold">{friendlyCronName(issue.name)}</h3>
                        <span
                          className={`rounded-full border px-2.5 py-0.5 text-2xs font-medium ${
                            issue.failure_kind === 'auth_manual'
                              ? 'lb-badge-err'
                              : issue.auto_retry_pending
                                ? 'lb-badge-accent'
                                : 'lb-badge-warn'
                          }`}
                        >
                          {issue.failure_kind === 'auth_manual'
                            ? t('badgeManual')
                            : issue.auto_retry_pending
                              ? t('badgeRecovering')
                              : issue.status === 'OVERDUE'
                                ? t('badgeOverdue')
                                : t('badgeError')}
                        </span>
                      </div>
                      <p className="text-sm leading-relaxed">{issue.summary}</p>
                      <p className="text-xs leading-relaxed lb-text-muted">
                        <strong>{t('whatToDo')}</strong> {issue.suggested_action}
                      </p>
                    </div>

                    <button
                      type="button"
                      disabled={busy}
                      onClick={() => void handleRunCron(issue.cron_id, issue.name)}
                      className="neu-btn inline-flex min-h-[44px] shrink-0 items-center justify-center gap-1.5 px-3.5 py-2 text-xs font-semibold disabled:opacity-50"
                    >
                      <RefreshCw aria-hidden="true" className={`h-3.5 w-3.5 ${busy ? 'animate-spin' : ''}`} />
                      <span>{busy ? t('running2') : t('tryAgain')}</span>
                    </button>
                  </div>

                  {issue.raw_preview && (
                    <details className="lb-details mt-3">
                      <summary className="text-xs font-medium lb-text-muted">
                        {t('technicalDetails')}
                      </summary>
                      <div className="lb-details-body">
                        <p className="mb-1.5 font-mono text-2xs lb-text-dim">
                          {t('idLastAttempt', { name: issue.name, when: fmtRelativePast(issue.last_run_at) })}
                        </p>
                        <pre className="neu-well max-h-36 overflow-auto whitespace-pre-wrap break-words p-2.5 font-mono text-2xs lb-text-muted">
                          {issue.raw_preview}
                        </pre>
                      </div>
                    </details>
                  )}
                </article>
              );
            })}
          </section>
        )}

        {/* Inline Feedback for Manual Cron Run */}
        {cronRunFeedback && (
          <div
            role="status"
            aria-live="polite"
            className={`rounded-xl border px-3.5 py-2.5 text-sm font-medium ${
              cronRunFeedback.ok ? 'lb-badge-ok' : 'lb-badge-err'
            }`}
          >
            {cronRunFeedback.text}
          </div>
        )}

        {/* Routines Explorer */}
        <section className="neu-panel p-4 sm:p-5">
          <div className="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
            <div>
              <h2 className="text-base font-semibold tracking-[-0.01em]">
                {t('autoRoutines', { n: visibleCrons.length })}
              </h2>
              <p className="mt-0.5 text-xs lb-text-muted">
                {t('autoRoutinesHint')}
              </p>
            </div>

            <div className="relative w-full sm:w-64">
              <label htmlFor="health-routine-search" className="visually-hidden">
                {t('searchRoutine')}
              </label>
              <Search
                aria-hidden="true"
                className="pointer-events-none absolute top-1/2 left-3.5 h-4 w-4 -translate-y-1/2 lb-text-dim"
              />
              <input
                id="health-routine-search"
                type="search"
                value={query}
                onChange={(e) => setQuery(e.target.value)}
                placeholder={t('searchRoutinePlaceholder')}
                className="neu-well min-h-[44px] w-full py-2 pr-3 pl-10 text-sm focus:outline-none"
              />
            </div>
          </div>

          {/* Human Filter Pills */}
          <div className="mt-3.5 flex flex-wrap gap-1.5" role="group" aria-label={t('filterRoutines')}>
            {filterChips.map((chip) => {
              const active = filter === chip.id;
              return (
                <button
                  key={chip.id}
                  type="button"
                  aria-pressed={active}
                  onClick={() => setFilter(chip.id)}
                  className={`inline-flex min-h-[38px] pointer-coarse:min-h-[44px] items-center gap-1.5 rounded-full px-3.5 py-1.5 text-xs font-medium transition ${
                    active ? 'neu-active lb-text-accent' : 'neu-btn lb-text-muted'
                  }`}
                >
                  <span>{chip.label}</span>
                  <span className="font-mono text-2xs opacity-80 tabular-nums">{chip.count}</span>
                </button>
              );
            })}
          </div>

          {visibleCrons.length === 0 ? (
            <div className="neu-well mt-4 px-4 py-8 text-center">
              <CheckCircle2 aria-hidden="true" className="mx-auto h-7 w-7 text-emerald-400" />
              <p className="mt-2 text-sm font-medium">{t('noRoutinesInFilter')}</p>
              <p className="mt-0.5 text-xs lb-text-muted">
                {filter === 'issues'
                  ? t('noActiveFailures')
                  : t('clearSearch')}
              </p>
            </div>
          ) : (
            <ul role="list" className="mt-4 grid grid-cols-1 gap-2.5 md:grid-cols-2">
              {visibleCrons.map((c) => {
                const st = friendlyCronStatus(c.last_status);
                const cat = categorizeCron(c);
                const busy = runningCronId === c.cron_id;
                return (
                  <li key={c.cron_id} className="neu-well flex flex-col justify-between p-3.5">
                    <div className="flex items-start justify-between gap-2.5">
                      <div className="min-w-0 flex-1">
                        <p className="truncate text-sm font-semibold">{friendlyCronName(c.name)}</p>
                        <div className="mt-1.5 flex flex-wrap items-center gap-1.5 text-xs">
                          <span
                            className={`rounded-full border px-2 py-0.5 text-2xs font-medium ${statusBadgeClass(st.tone)}`}
                          >
                            {st.label}
                          </span>
                          <span className="lb-text-dim">{friendlyCategoryLabel(cat)}</span>
                          {!c.enabled && (
                            <span className="rounded-full border border-[var(--lb-border)] px-2 py-0.5 text-2xs lb-text-dim">
                              {t('disabled')}
                            </span>
                          )}
                        </div>
                      </div>

                      <button
                        type="button"
                        disabled={busy}
                        aria-label={t('runNowAria', { name: friendlyCronName(c.name) })}
                        onClick={() => void handleRunCron(c.cron_id, c.name)}
                        className="neu-btn inline-flex min-h-[40px] pointer-coarse:min-h-[44px] shrink-0 items-center gap-1 px-3 py-1.5 text-xs font-semibold disabled:opacity-50"
                      >
                        <Play aria-hidden="true" className="h-3.5 w-3.5 lb-text-accent" />
                        <span>{busy ? '…' : t('run')}</span>
                      </button>
                    </div>

                    <div className="mt-2.5 flex flex-wrap items-center justify-between gap-2 text-xs lb-text-muted tabular-nums">
                      <span>{t('last', { when: fmtRelativePast(c.last_run_at) })}</span>
                      <span>{t('next', { when: fmtUpcoming(c.next_run_at) })}</span>
                    </div>

                    {(c.last_output_preview || uiMode === 'advanced') && (
                      <details className="lb-details mt-2.5">
                        <summary className="text-xs lb-text-dim">{t('details')}</summary>
                        <div className="lb-details-body space-y-1">
                          <p className="font-mono text-2xs lb-text-dim">
                            {t('scheduleExpr', { name: c.name, expr: c.schedule_expr })}
                          </p>
                          {c.last_output_preview && (
                            <pre className="max-h-32 overflow-auto whitespace-pre-wrap break-words rounded-lg bg-[var(--lb-well)] p-2 font-mono text-2xs lb-text-muted">
                              {c.last_output_preview}
                            </pre>
                          )}
                        </div>
                      </details>
                    )}
                  </li>
                );
              })}
            </ul>
          )}
        </section>

        {/* Recent Self-Heal Timeline */}
        <section className="neu-panel p-4 sm:p-5">
          <div className="flex items-center justify-between gap-2">
            <div>
              <h2 className="text-base font-semibold tracking-[-0.01em]">
                {t('healHistory')}
              </h2>
              <p className="mt-0.5 text-xs lb-text-muted">
                {t('healHistoryHint')}
              </p>
            </div>
            <button
              type="button"
              onClick={onRefresh}
              aria-label={t('refreshHealthAria')}
              className="neu-btn flex h-10 pointer-coarse:h-11 w-10 pointer-coarse:w-11 items-center justify-center lb-text-muted"
            >
              <RefreshCw aria-hidden="true" className="h-4 w-4" />
            </button>
          </div>

          {recentHeals.length === 0 ? (
            <p className="neu-well mt-3 px-4 py-5 text-center text-sm lb-text-muted">
              {t('noInterventions')}
            </p>
          ) : (
            <ul role="list" className="mt-3 space-y-2">
              {recentHeals.slice(0, 12).map((ev, idx) => (
                <li
                  key={`${ev.ts}-${ev.kind}-${idx}`}
                  className="neu-well flex items-start gap-3 p-3"
                >
                  <span
                    aria-hidden="true"
                    className={`mt-1.5 h-2.5 w-2.5 shrink-0 rounded-full ${
                      ev.outcome === 'healed'
                        ? 'bg-emerald-400'
                        : ev.outcome === 'failed' || ev.outcome === 'alert'
                          ? 'bg-rose-400'
                          : 'bg-amber-400'
                    }`}
                  />
                  <div className="min-w-0 flex-1">
                    <p className="text-sm leading-snug">{ev.message}</p>
                    <p className="mt-1 text-xs lb-text-dim tabular-nums">
                      {friendlyHealSource(ev.source)} · {fmtRelativePast(ev.ts)}
                    </p>
                  </div>
                </li>
              ))}
            </ul>
          )}
        </section>
      </div>
    </div>
  );
}

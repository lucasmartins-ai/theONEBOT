import { useMemo, useState } from 'react';
import {
  BoltIcon,
  CheckRingIcon,
  ClockIcon,
  PauseIcon,
  PlayIcon,
  PlusIcon,
  RetryIcon,
  SearchIcon,
} from '../components/icons/OnebotIcons';
import {
  api,
  type CronItem,
  type GoalItem,
  type HarnessOverview,
  type McpToolsResponse,
  type PoolUsageSummary,
  type RoleRoute,
  type SlotStatus,
  type TokenTelemetryResponse,
  type TriggerItem,
} from '../api/client';
import { getLocale, useT } from '../i18n';
import { cacheShare, quotaLevel } from '../utils/tokenUsage';
import { quotasMsg } from '../i18n/messages/quotas';
import { categorizeCron, friendlyCronStatus } from '../utils/humanize';

interface Props {
  slots: SlotStatus[];
  pools: PoolUsageSummary[];
  roles: RoleRoute[];
  crons: CronItem[];
  goals: GoalItem[];
  triggers: TriggerItem[];
  harness: HarnessOverview | null;
  telemetry?: TokenTelemetryResponse | null;
  mcp?: McpToolsResponse | null;
  onRefresh: () => void;
  onOpenSetup?: () => void;
}

const CIRCUIT_STYLE: Record<SlotStatus['circuit_state'], string> = {
  CLOSED: 'lb-badge-ok',
  COOLDOWN: 'lb-badge-warn',
  HALF_OPEN: 'lb-badge-accent',
  OPEN: 'lb-badge-err',
};

const CIRCUIT_LABEL = {
  CLOSED: 'circuitReady',
  COOLDOWN: 'circuitPaused',
  HALF_OPEN: 'circuitTesting',
  OPEN: 'circuitDown',
} as const;

const ROUTE_WORDS: Record<string, 'routeSubscriptionFirst' | 'routeRoundRobin' | 'routeDilute'> = {
  dilute_quota: 'routeDilute',
  subscription_first: 'routeSubscriptionFirst',
  round_robin: 'routeRoundRobin',
};
const GOAL_LABEL = { ACTIVE: 'goalActive', PAUSED: 'goalPaused', DONE: 'goalDone' } as const;

const RUN_STYLE = {
  ok: 'lb-badge-ok',
  running: 'lb-badge-ok',
  error: 'lb-badge-err',
  warn: 'lb-badge-warn',
  idle: 'lb-badge-neutral',
} as const;

function fmtShortTime(epochSecs?: number | null): string {
  if (!epochSecs) return '-';
  try {
    return new Date(epochSecs * 1000).toLocaleString(getLocale(), {
      day: '2-digit',
      month: '2-digit',
      hour: '2-digit',
      minute: '2-digit',
    });
  } catch {
    return '-';
  }
}

export function QuotasCronsView({
  slots,
  pools,
  roles,
  crons,
  goals,
  triggers,
  harness,
  telemetry,
  mcp,
  onRefresh,
  onOpenSetup,
}: Props) {
  const t = useT(quotasMsg);
  const [busyId, setBusyId] = useState<string | null>(null);
  const [cronFilter, setCronFilter] = useState<'enabled' | 'whatsapp' | 'issues' | 'all'>('enabled');
  const [cronQuery, setCronQuery] = useState('');
  const [expandedCronId, setExpandedCronId] = useState<string | null>(null);

  const [goalTitle, setGoalTitle] = useState('');
  const [goalDesc, setGoalDesc] = useState('');
  const [goalIntervalMins, setGoalIntervalMins] = useState(30);
  const [goalBusy, setGoalBusy] = useState(false);

  const [trgName, setTrgName] = useState('');
  const [trgKind, setTrgKind] = useState<'webhook' | 'command_watch'>('webhook');
  const [trgCommand, setTrgCommand] = useState('');
  const [trgPrompt, setTrgPrompt] = useState('');
  const [trgBusy, setTrgBusy] = useState(false);
  const [autonomyError, setAutonomyError] = useState<string | null>(null);

  const handleCreateGoal = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!goalTitle.trim() || goalBusy) return;
    setGoalBusy(true);
    setAutonomyError(null);
    try {
      await api.createGoal({
        title: goalTitle.trim(),
        description: goalDesc.trim() || goalTitle.trim(),
        check_interval_secs: Math.max(60, goalIntervalMins * 60),
        notify_whatsapp: true,
      });
      setGoalTitle('');
      setGoalDesc('');
      onRefresh();
    } catch (err) {
      setAutonomyError(err instanceof Error ? err.message : String(err));
    } finally {
      setGoalBusy(false);
    }
  };

  const updateGoal = async (id: string, body: { status?: GoalItem['status']; run_now?: boolean }) => {
    setBusyId(id);
    setAutonomyError(null);
    try {
      await api.patchGoal(id, body);
      onRefresh();
    } catch (err) {
      setAutonomyError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyId(null);
    }
  };

  const handleCreateTrigger = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!trgName.trim() || !trgPrompt.trim() || trgBusy) return;
    setTrgBusy(true);
    setAutonomyError(null);
    try {
      await api.createTrigger({
        name: trgName.trim(),
        kind: trgKind,
        config: trgKind === 'command_watch' ? { command: trgCommand.trim() } : {},
        action_prompt: trgPrompt.trim(),
        cooldown_secs: 300,
      });
      setTrgName('');
      setTrgCommand('');
      setTrgPrompt('');
      onRefresh();
    } catch (err) {
      setAutonomyError(err instanceof Error ? err.message : String(err));
    } finally {
      setTrgBusy(false);
    }
  };

  const toggleTrigger = async (t: TriggerItem) => {
    setBusyId(t.trigger_id);
    try {
      await api.patchTrigger(t.trigger_id, !t.enabled);
      onRefresh();
    } finally {
      setBusyId(null);
    }
  };

  const fireTriggerNow = async (triggerId: string) => {
    setBusyId(triggerId);
    setAutonomyError(null);
    try {
      await api.fireTrigger(triggerId, { source: 'dashboard_manual' });
      onRefresh();
    } catch (err) {
      setAutonomyError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyId(null);
    }
  };

  const reset = async (slotId: string) => {
    setBusyId(slotId);
    try {
      await api.resetSlot(slotId);
      onRefresh();
    } finally {
      setBusyId(null);
    }
  };

  const runCron = async (cronId: string) => {
    setBusyId(cronId);
    try {
      await api.runCron(cronId);
      onRefresh();
    } finally {
      setBusyId(null);
    }
  };

  const cronStats = useMemo(() => {
    const enabled = crons.filter((c) => c.enabled);
    const issues = enabled.filter(
      (c) => c.last_status === 'FAILED' || c.last_status === 'INTERRUPTED',
    );
    const wa = enabled.filter((c) => categorizeCron(c) === 'whatsapp');
    const ok = enabled.filter((c) => c.last_status === 'DONE');
    return {
      enabled: enabled.length,
      issues: issues.length,
      wa: wa.length,
      ok: ok.length,
    };
  }, [crons]);

  const visibleCrons = useMemo(() => {
    let list = crons;
    if (cronFilter === 'enabled') {
      list = crons.filter((c) => c.enabled);
    } else if (cronFilter === 'whatsapp') {
      list = crons.filter((c) => c.enabled && categorizeCron(c) === 'whatsapp');
    } else if (cronFilter === 'issues') {
      list = crons.filter(
        (c) => c.enabled && (c.last_status === 'FAILED' || c.last_status === 'INTERRUPTED'),
      );
    }
    const q = cronQuery.trim().toLowerCase();
    if (q) {
      list = list.filter(
        (c) =>
          c.name.toLowerCase().includes(q) ||
          c.schedule_expr.toLowerCase().includes(q) ||
          (c.last_output_preview ?? '').toLowerCase().includes(q),
      );
    }
    return [...list].sort((a, b) => {
      const rank = (s?: string | null) =>
        s === 'FAILED' ? 0 : s === 'INTERRUPTED' ? 1 : s === 'RUNNING' ? 2 : 3;
      const diff = rank(a.last_status) - rank(b.last_status);
      if (diff !== 0) return diff;
      return (a.next_run_at || 0) - (b.next_run_at || 0);
    });
  }, [crons, cronFilter, cronQuery]);

  const fmtK = (n: number) =>
    n >= 1_000_000 ? `${(n / 1_000_000).toFixed(2)}M` : n >= 1_000 ? `${(n / 1_000).toFixed(1)}k` : String(n);

  return (
    <div className="lb-scroll-y h-full w-full min-w-0 px-3 py-4 pb-6 sm:px-6 sm:py-5">
      <div className="mx-auto w-full min-w-0 max-w-6xl space-y-5">
        {/* Token Economy & KV-Cache Telemetry Dashboard */}
        {telemetry && (
          <section className="neu-panel lb-animate-in p-4 sm:p-5">
            <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
              <h2 className="lb-section-title">
                  {t('tokenEconomyTitle')}
                </h2>
            </div>

            <div className="grid grid-cols-2 gap-2.5 lg:grid-cols-4">
              <div className="neu-well p-3">
                <div className="text-2xs lb-text-muted">{t('cacheHit')}</div>
                <div className="mt-1 text-xl font-semibold tabular-nums">
                  {cacheShare(telemetry.window_24h.tokens_in, telemetry.window_24h.cache_read_tokens)}
                </div>
                <div className="mt-0.5 text-2xs lb-text-dim tabular-nums">
                  {t('cachedTok', {
                    k: fmtK(telemetry.window_24h.cache_read_tokens),
                    pct: cacheShare(telemetry.window_7d.tokens_in, telemetry.window_7d.cache_read_tokens),
                  })}
                </div>
              </div>

              <div className="neu-well p-3">
                <div className="text-2xs lb-text-muted">{t('volumeDay')}</div>
                <div className="mt-1 text-xl font-semibold tabular-nums">
                  {fmtK(telemetry.window_24h.tokens_in + telemetry.window_24h.tokens_out)}
                </div>
                <div className="mt-0.5 text-2xs lb-text-dim tabular-nums">
                  {t('volumeWeek', {
                    calls: telemetry.window_24h.calls,
                    k: fmtK(telemetry.window_7d.tokens_in + telemetry.window_7d.tokens_out),
                  })}
                </div>
              </div>

              <div className="neu-well p-3">
                <div className="text-2xs lb-text-muted">{t('zeroTokenRuns')}</div>
                <div className="mt-1 text-xl font-semibold tabular-nums">
                  {telemetry.crons_summary.zero_token_runs_24h}
                </div>
                <div className="mt-0.5 text-2xs lb-text-dim tabular-nums">
                  {t('scriptsAgents', {
                    scripts: telemetry.crons_summary.script_enabled,
                    agents: telemetry.crons_summary.agent_enabled,
                  })}
                </div>
              </div>

              <div className="neu-well p-3">
                <div className="text-2xs lb-text-muted">{t('apiSpend')}</div>
                <div className="mt-1 text-xl font-semibold tabular-nums">
                  ${telemetry.window_7d.cost_usd.toFixed(2)}
                </div>
                <div className="mt-0.5 text-2xs lb-text-dim">
                  {t('poolSubscriptions')}
                </div>
              </div>
            </div>
            <p className="mt-3 text-xs lb-text-muted tabular-nums">
              {t('tokenDetail', {
                input: fmtK(telemetry.window_24h.tokens_in),
                output: fmtK(telemetry.window_24h.tokens_out),
                written: telemetry.window_24h.cache_write_tokens == null ? '—' : fmtK(telemetry.window_24h.cache_write_tokens),
              })}
            </p>
          </section>
        )}

        {/* Harness, Skills, LCC & KV-Cache Panel */}
        {harness && (
          <section className="neu-panel rounded-2xl p-4 sm:p-5">
            <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
              <h2 className="lb-section-title">
                  {t('harnessTitle')}
                </h2>
            </div>

            <div className="grid grid-cols-2 gap-2 sm:grid-cols-4 lg:grid-cols-8">
              {harness.tools.map((t) => (
                <div
                  key={t.name}
                  className="flex items-center gap-2 py-1 text-2xs"
                >
                  <span className="truncate text-[var(--lb-text)]">{t.name}</span>
                  <span
                    className={`h-2 w-2 shrink-0 rounded-full ${
                      t.available
                        ? 'bg-[var(--lb-phosphor)]'
                        : 'bg-[var(--lb-border-strong)]'
                    }`}
                  />
                </div>
              ))}
            </div>

            <p className="mt-3 text-2xs text-[var(--lb-text-dim)]">
              {t(harness.harness_md_present ? 'harnessLoaded' : 'harnessMissing')}{' '}
              {t('harnessSkills', { n: harness.skills_count })}{' '}
              {t('harnessAffinity', { ttl: harness.cache_policy.thread_affinity_ttl_secs })}{' '}
              {t(harness.cache_policy.lcc_enabled ? 'harnessLccOn' : 'harnessLccOff')}
            </p>
          </section>
        )}

        {/* Quota Dilution Pools (5h / 24h) */}
        {pools.length > 0 && (
          <section className="neu-panel rounded-2xl p-4 sm:p-5">
            <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
              <h2 className="lb-section-title">
                  {t('poolsTitle')}
                </h2>
              <span className="text-2xs text-[var(--lb-text-dim)]">
                {t(pools.length === 1 ? 'poolsActiveOne' : 'poolsActive', { n: pools.length })}
              </span>
            </div>
            <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2 lg:grid-cols-3">
              {pools.map((p) => (
                <div key={p.quota_pool} className="neu-well rounded-xl p-3 text-2xs">
                  <div className="flex items-center justify-between gap-2">
                    <span className="truncate font-semibold text-[var(--lb-text)]">{p.quota_pool}</span>
                    <span className="shrink-0 text-2xs text-[var(--lb-text-dim)] tabular-nums">
                      {p.in_flight > 0 ? t('inFlight', { n: p.in_flight }) : t('slotCount', { n: p.slot_count })}
                    </span>
                  </div>
                  <div className="mt-2 flex flex-wrap items-center justify-between gap-2 text-2xs text-[var(--lb-text-muted)] tabular-nums">
                    <span>{t('callsIn', { n: p.calls_5h, h: 5 })}</span>
                    <span>{t('callsIn', { n: p.calls_24h, h: 24 })}</span>
                    <span>{t('tokensK', { k: fmtK(p.tokens_24h) })}</span>
                    <span className="text-[var(--lb-text-muted)]">${p.cost_24h_usd.toFixed(2)}</span>
                  </div>
                </div>
              ))}
            </div>
          </section>
        )}

        {/* Subscription Pool & Circuit Breakers */}
        <section>
          <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
            <h2 className="lb-section-title">
                {t('circuitsTitle')}
              </h2>
            {onOpenSetup && (
              <button
                type="button"
                onClick={onOpenSetup}
                className="neu-btn inline-flex items-center gap-1.5 rounded-lg px-3 py-1.5 text-xs text-[var(--lb-text)]"
              >
                <PlusIcon className="h-4 w-4 text-[var(--lb-text-dim)]" />
                {t('addAccount')}
              </button>
            )}
          </div>
          <p className="mb-3 text-xs lb-text-muted">{t('softLimits')}</p>
          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2 xl:grid-cols-3">
            {slots.map((s) => (
              <div key={s.slot_id} className="neu-card rounded-2xl p-4">
                <div className="flex items-start justify-between gap-2">
                  <div className="min-w-0">
                    <h3 className="truncate text-sm font-semibold text-[var(--lb-text)]">
                      {s.slot_id}
                    </h3>
                    <p className="mt-0.5 truncate text-2xs text-[var(--lb-text-dim)]">
                      {s.driver ?? s.provider_kind}, {s.model}
                    </p>
                  </div>
                  <span
                    className={`lb-tag shrink-0 !text-2xs ${CIRCUIT_STYLE[s.circuit_state]}`}
                  >
                    {t(CIRCUIT_LABEL[s.circuit_state])}
                  </span>
                </div>

                <div className="mt-3 space-y-2 text-xs tabular-nums">
                  {([
                    [t('calls5'), s.calls_5h, s.window_5h_call_cap],
                    [t('calls24'), s.calls_24h, s.daily_call_cap],
                    [t('token24'), s.tokens_24h, s.daily_token_cap],
                    [t('spendToday'), s.spent_today_usd, s.daily_cap_usd],
                  ] as const).map(([label, used, cap], index) => {
                    const level = quotaLevel(used, cap);
                    if (index === 3 && !cap && !used) return null;
                    const format = (value: number) => value.toLocaleString(getLocale(), index === 3 ? { minimumFractionDigits: 2, maximumFractionDigits: 4 } : {});
                    return (
                      <div key={label}>
                        <div className="flex flex-wrap justify-between gap-x-2">
                          <span className="lb-text-muted">{label}</span>
                          <span className={level?.reached ? 'font-semibold text-[var(--lb-danger)]' : ''}>
                            {used == null ? '—' : format(used)}{cap && cap > 0 ? ' / ' + format(cap) : ' · ' + t('noTarget')}
                          </span>
                        </div>
                        {level?.reached && <span className="font-semibold">{t('reached')}</span>}
                        {level && (
                          <div role="meter" aria-label={label} aria-valuemin={0} aria-valuemax={100}
                            aria-valuenow={level.width} className="mt-1 h-1.5 overflow-hidden rounded-full bg-current/10">
                            <div className="h-full rounded-full" style={{
                              width: level.width + '%',
                              backgroundColor: level.reached ? 'var(--lb-danger)' : level.near ? 'var(--lb-warning, #c88a20)' : 'var(--lb-accent-text)',
                            }} />
                          </div>
                        )}
                      </div>
                    );
                  })}
                </div>
                <div className="mt-3 text-2xs lb-text-muted tabular-nums">
                  {s.cooldown_remaining_secs ? (
                    <span className="text-[var(--lb-accent-text)]">
                      {t('backIn', { s: s.cooldown_remaining_secs })}
                    </span>
                  ) : (
                    <span>{t('atOnce', { n: s.in_flight ?? 0, max: s.max_concurrency ?? 2 })}</span>
                  )}
                </div>

                {s.last_error && (
                  <p className="mt-2 line-clamp-2 text-2xs text-[var(--lb-danger)]">
                    {s.last_error}
                  </p>
                )}

                {s.circuit_state !== 'CLOSED' && (
                  <button
                    type="button"
                    disabled={busyId === s.slot_id}
                    onClick={() => void reset(s.slot_id)}
                    className="neu-btn mt-3 inline-flex items-center gap-1.5 rounded-xl px-3 py-1.5 text-xs text-[var(--lb-text)] disabled:opacity-50"
                  >
                    <RetryIcon className="h-4 w-4" />
                    {t('resetCircuit')}
                  </button>
                )}
              </div>
            ))}
          </div>
        </section>

        {/* Routing Chains */}
        <section className="neu-card rounded-2xl p-4">
          <h2 className="mb-3 lb-section-title">
            {t('routingTitle')}
          </h2>
          <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2 lg:grid-cols-4">
            {roles.map((r) => (
              <div key={r.role} className="neu-well min-w-0 rounded-xl p-3 [overflow-wrap:anywhere]">
                <div className="flex flex-wrap items-baseline justify-between gap-x-2">
                  <span className="text-xs font-semibold text-[var(--lb-text)]">{r.role}</span>
                  <span className="text-2xs text-[var(--lb-text-dim)]">{ROUTE_WORDS[r.strategy] ? t(ROUTE_WORDS[r.strategy]) : r.strategy}</span>
                </div>
                <p className="mt-1.5 text-2xs leading-relaxed text-[var(--lb-text-dim)]">
                  {r.chain.join(' → ')}
                </p>
              </div>
            ))}
          </div>
        </section>

        {/* Proactive Autonomy: Persistent Goals & Event Triggers */}
        <section className="grid grid-cols-1 gap-4 lg:grid-cols-2">
          {/* Persistent Goals */}
          <div className="neu-card min-w-0 overflow-hidden rounded-2xl p-4">
            <div className="mb-3 flex items-center justify-between gap-2">
              <h2 className="lb-section-title">
                  {t('goalsTitle', { n: goals.length })}
                </h2>
            </div>

            <form onSubmit={handleCreateGoal} className="mb-3 space-y-2">
              <input
                value={goalTitle}
                onChange={(e) => setGoalTitle(e.target.value)}
                placeholder={t('goalPlaceholder')}
                className="neu-well w-full rounded-xl px-3 py-2 text-xs text-[var(--lb-text)] placeholder:text-[var(--lb-text-dim)]"
              />
              <div className="flex flex-wrap items-center gap-2">
                <input
                  value={goalDesc}
                  onChange={(e) => setGoalDesc(e.target.value)}
                  placeholder={t('goalDescPlaceholder')}
                  className="neu-well min-w-0 flex-1 rounded-xl px-3 py-1.5 text-xs text-[var(--lb-text)] placeholder:text-[var(--lb-text-dim)]"
                />
                <input
                  type="number"
                  min={1}
                  max={1440}
                  value={goalIntervalMins}
                  onChange={(e) => setGoalIntervalMins(Number(e.target.value) || 30)}
                  aria-label={t('intervalAria')}
                  className="neu-well w-20 rounded-xl px-2.5 py-1.5 text-xs text-[var(--lb-text)] tabular-nums"
                />
                <span className="text-2xs text-[var(--lb-text-dim)]">min</span>
                <button
                  type="submit"
                  disabled={goalBusy || !goalTitle.trim()}
                  className="neu-btn-gold inline-flex items-center gap-1 rounded-xl px-3 py-1.5 text-xs font-semibold disabled:opacity-45"
                >
                  <PlusIcon className="h-4 w-4" />
                  {t('create')}
                </button>
              </div>
            </form>

            {autonomyError && (
              <p className="mb-2 text-2xs text-[var(--lb-danger)]">{autonomyError}</p>
            )}

            <div className="max-h-72 space-y-2 overflow-y-auto pr-1">
              {goals.length === 0 ? (
                <p className="neu-well rounded-xl py-6 text-center text-xs text-[var(--lb-text-dim)]">
                  {t('noGoals')}
                </p>
              ) : (
                goals.map((g) => (
                  <div key={g.goal_id} className="neu-well rounded-xl p-3">
                    <div className="flex items-start justify-between gap-2">
                      <div className="min-w-0">
                        <p className="truncate text-xs font-semibold text-[var(--lb-text)]">{g.title}</p>
                        <p className="mt-0.5 text-2xs text-[var(--lb-text-dim)]">
                          {t('goalMeta', {
                            m: Math.round(g.check_interval_secs / 60),
                            time: fmtShortTime(g.next_check_at),
                          })}
                        </p>
                      </div>
                      <span
                        className={`lb-tag shrink-0 !text-2xs ${
                          g.status === 'ACTIVE'
                            ? 'lb-badge-ok'
                            : g.status === 'DONE'
                              ? 'lb-badge-neutral'
                              : 'lb-badge-warn'
                        }`}
                      >
                        {GOAL_LABEL[g.status as keyof typeof GOAL_LABEL] ? t(GOAL_LABEL[g.status as keyof typeof GOAL_LABEL]) : g.status}
                      </span>
                    </div>
                    {g.last_summary && (
                      <p className="mt-1.5 line-clamp-2 text-2xs text-[var(--lb-text-muted)]">
                        {g.last_summary}
                      </p>
                    )}
                    <div className="mt-2 flex flex-wrap gap-1.5">
                      {g.status === 'ACTIVE' ? (
                        <>
                          <button
                            type="button"
                            disabled={busyId === g.goal_id}
                            onClick={() => void updateGoal(g.goal_id, { run_now: true })}
                            className="neu-btn inline-flex items-center gap-1 rounded-lg px-2 py-1 text-2xs text-[var(--lb-text)]"
                          >
                            <PlayIcon className="h-4 w-4" />
                            {t('checkNow')}
                          </button>
                          <button
                            type="button"
                            disabled={busyId === g.goal_id}
                            onClick={() => void updateGoal(g.goal_id, { status: 'PAUSED' })}
                            className="neu-btn inline-flex items-center gap-1 rounded-lg px-2 py-1 text-2xs text-[var(--lb-text-muted)]"
                          >
                            <PauseIcon className="h-4 w-4" />
                            {t('pause')}
                          </button>
                        </>
                      ) : g.status === 'PAUSED' ? (
                        <button
                          type="button"
                          disabled={busyId === g.goal_id}
                          onClick={() =>
                            void updateGoal(g.goal_id, { status: 'ACTIVE', run_now: true })
                          }
                          className="neu-btn inline-flex items-center gap-1 rounded-lg px-2 py-1 text-2xs text-[var(--lb-text-muted)]"
                        >
                          <PlayIcon className="h-4 w-4" />
                          {t('resume')}
                        </button>
                      ) : null}
                      {g.status !== 'DONE' && (
                        <button
                          type="button"
                          disabled={busyId === g.goal_id}
                          onClick={() => void updateGoal(g.goal_id, { status: 'DONE' })}
                          className="neu-btn inline-flex items-center gap-1 rounded-lg px-2 py-1 text-2xs text-[var(--lb-text-muted)]"
                        >
                          <CheckRingIcon className="h-4 w-4" />
                          {t('complete')}
                        </button>
                      )}
                    </div>
                  </div>
                ))
              )}
            </div>
          </div>

          {/* Event Triggers */}
          <div className="neu-card min-w-0 overflow-hidden rounded-2xl p-4">
            <div className="mb-3 flex items-center justify-between gap-2">
              <h2 className="lb-section-title">
                  {t('triggersTitle', { n: triggers.length })}
                </h2>
            </div>

            <form onSubmit={handleCreateTrigger} className="mb-3 space-y-2">
              <div className="flex flex-wrap gap-2">
                <input
                  value={trgName}
                  onChange={(e) => setTrgName(e.target.value)}
                  placeholder={t('triggerNamePlaceholder')}
                  className="neu-well min-w-0 flex-1 rounded-xl px-3 py-1.5 text-xs text-[var(--lb-text)] placeholder:text-[var(--lb-text-dim)]"
                />
                <select
                  value={trgKind}
                  onChange={(e) => setTrgKind(e.target.value as 'webhook' | 'command_watch')}
                  aria-label={t('triggerKindAria')}
                  className="neu-well min-w-0 max-w-full rounded-xl px-2.5 py-1.5 text-xs text-[var(--lb-text)]"
                >
                  <option value="webhook">{t('triggerWebhook')}</option>
                  <option value="command_watch">{t('triggerCommand')}</option>
                </select>
              </div>
              {trgKind === 'command_watch' && (
                <input
                  value={trgCommand}
                  onChange={(e) => setTrgCommand(e.target.value)}
                  placeholder={t('triggerCommandPlaceholder')}
                  className="neu-well w-full rounded-xl px-3 py-1.5 font-mono text-xs text-[var(--lb-text)] placeholder:text-[var(--lb-text-dim)]"
                />
              )}
              <div className="flex gap-2">
                <input
                  value={trgPrompt}
                  onChange={(e) => setTrgPrompt(e.target.value)}
                  placeholder={t('triggerActionPlaceholder')}
                  className="neu-well min-w-0 flex-1 rounded-xl px-3 py-1.5 text-xs text-[var(--lb-text)] placeholder:text-[var(--lb-text-dim)]"
                />
                <button
                  type="submit"
                  disabled={
                    trgBusy ||
                    !trgName.trim() ||
                    !trgPrompt.trim() ||
                    (trgKind === 'command_watch' && !trgCommand.trim())
                  }
                  className="neu-btn-gold inline-flex items-center gap-1 rounded-xl px-3 py-1.5 text-xs font-semibold disabled:opacity-45"
                >
                  <PlusIcon className="h-4 w-4" />
                  {t('create')}
                </button>
              </div>
            </form>

            <div className="max-h-72 space-y-2 overflow-y-auto pr-1">
              {triggers.length === 0 ? (
                <p className="neu-well rounded-xl py-6 text-center text-xs text-[var(--lb-text-dim)]">
                  {t('noTriggers')}
                </p>
              ) : (
                triggers.map((trg) => (
                  <div key={trg.trigger_id} className="neu-well rounded-xl p-3">
                    <div className="flex items-start justify-between gap-2">
                      <div className="min-w-0">
                        <p className="truncate text-xs font-semibold text-[var(--lb-text)]">{trg.name}</p>
                        <p className="mt-0.5 text-2xs text-[var(--lb-text-dim)]">
                          {t(trg.kind === 'webhook' ? 'triggerWebhook' : 'triggerCommand')}
                          {trg.last_fired_at
                            ? `, ${t('lastFired', { time: fmtShortTime(trg.last_fired_at) })}`
                            : ''}
                        </p>
                      </div>
                      <span
                        className={`lb-tag shrink-0 !text-2xs ${
                          trg.enabled
                            ? 'lb-badge-ok'
                            : 'lb-badge-neutral'
                        }`}
                      >
                        {t(trg.enabled ? 'triggerOn' : 'triggerOff')}
                      </span>
                    </div>
                    <p className="mt-1 line-clamp-2 text-2xs text-[var(--lb-text-muted)]">
                      {trg.action_prompt}
                    </p>
                    <div className="mt-2 flex flex-wrap gap-1.5">
                      <button
                        type="button"
                        disabled={busyId === trg.trigger_id || !trg.enabled}
                        onClick={() => void fireTriggerNow(trg.trigger_id)}
                        className="neu-btn inline-flex items-center gap-1 rounded-lg px-2 py-1 text-2xs text-[var(--lb-text)] disabled:opacity-45"
                      >
                        <BoltIcon className="h-4 w-4" />
                        {t('fire')}
                      </button>
                      <button
                        type="button"
                        disabled={busyId === trg.trigger_id}
                        onClick={() => void toggleTrigger(trg)}
                        className="neu-btn rounded-lg px-2 py-1 text-2xs text-[var(--lb-text-muted)]"
                      >
                        {trg.enabled ? t('disable') : t('enable')}
                      </button>
                    </div>
                  </div>
                ))
              )}
            </div>
          </div>
        </section>

        {/* Durable crons */}
        <section className="neu-card rounded-2xl p-4">
          <div className="mb-3 flex flex-col gap-3 lg:flex-row lg:items-center lg:justify-between">
            <div className="flex flex-wrap items-center gap-2">
              <ClockIcon className="h-4 w-4 text-[var(--lb-text-dim)]" />
              <h2 className="lb-section-title">
                {t('cronsTitle', { n: visibleCrons.length })}
              </h2>
                          </div>

            <div className="flex flex-wrap items-center gap-2">
              <div className="relative flex-1 sm:w-52 sm:flex-none">
                <SearchIcon className="pointer-events-none absolute top-2.5 left-2.5 h-4 w-4 text-[var(--lb-text-dim)]" />
                <input
                  value={cronQuery}
                  onChange={(e) => setCronQuery(e.target.value)}
                  placeholder={t('filterCrons')}
                  className="neu-well w-full rounded-xl py-1.5 pr-2.5 pl-8 text-xs text-[var(--lb-text)] placeholder:text-[var(--lb-text-dim)]"
                />
              </div>

              <div className="lb-tabs lb-tabs-tight">
                {(
                  [
                    ['enabled', t('filterActive', { n: cronStats.enabled })],
                    ['whatsapp', `WhatsApp ${cronStats.wa}`],
                    ['issues', t('filterFailures', { n: cronStats.issues })],
                    ['all', t('filterAll', { n: crons.length })],
                  ] as const
                ).map(([key, label]) => (
                  <button
                    key={key}
                    type="button"
                    aria-pressed={cronFilter === key}
                    onClick={() => setCronFilter(key)}
                    className="lb-tab tabular-nums"
                  >
                    {label}
                  </button>
                ))}
              </div>
            </div>
          </div>

          {/* Mobile Card List */}
          <div className="space-y-2 sm:hidden">
            {visibleCrons.map((c) => {
              const expanded = expandedCronId === c.cron_id;
              return (
                <div key={c.cron_id} className="neu-well rounded-xl p-3">
                  <div className="flex items-start justify-between gap-2">
                    <button
                      type="button"
                      onClick={() => setExpandedCronId(expanded ? null : c.cron_id)}
                      className="min-w-0 flex-1 text-left"
                    >
                      <p className="truncate text-xs font-semibold text-[var(--lb-text)]">{c.name}</p>
                      <p className="mt-0.5 text-2xs text-[var(--lb-text-dim)]">
                        {t('nextShort', { time: fmtShortTime(c.next_run_at) })}
                      </p>
                    </button>
                    <button
                      type="button"
                      disabled={busyId === c.cron_id}
                      onClick={() => void runCron(c.cron_id)}
                      className="neu-btn inline-flex shrink-0 items-center gap-1 rounded-lg px-2.5 py-1.5 text-2xs text-[var(--lb-text)] disabled:opacity-50"
                    >
                      <PlayIcon className="h-4 w-4" />
                      {t('run')}
                    </button>
                  </div>
                  <div className="mt-1.5 flex flex-wrap items-center gap-1.5 text-2xs">
                    <span
                      className={`lb-tag !text-2xs ${
                        RUN_STYLE[friendlyCronStatus(c.last_status).tone]
                      }`}
                    >
                      {friendlyCronStatus(c.last_status).label}
                    </span>
                    <span className={'text-[var(--lb-text-dim)]'}>
                      {t(c.kind === 'agent' ? 'kindAgent' : 'kindScript')}
                    </span>
                    {c.last_run_at && (
                      <span className="text-[var(--lb-text-dim)]">{t('lastFired', { time: fmtShortTime(c.last_run_at) })}</span>
                    )}
                  </div>
                  {expanded && c.last_output_preview && (
                    <pre className="mt-2 max-h-36 overflow-auto whitespace-pre-wrap break-words rounded-lg bg-[var(--lb-well)] p-2 font-mono text-2xs text-[var(--lb-text-muted)]">
                      {c.last_output_preview}
                    </pre>
                  )}
                </div>
              );
            })}
          </div>

          {/* Desktop Table */}
          <div className="neu-well hidden max-h-[52vh] overflow-auto rounded-xl p-2 sm:block">
            <table className="w-full text-left text-xs">
              <thead className="border-b border-[var(--lb-border)] text-2xs text-[var(--lb-text-dim)]">
                <tr>
                  <th className="py-2 pr-3 pl-2">{t('colName')}</th>
                  <th className="py-2 pr-3">{t('colSchedule')}</th>
                  <th className="py-2 pr-3">{t('colNextRun')}</th>
                  <th className="py-2 pr-3">{t('colStatus')}</th>
                  <th className="py-2 pr-2 text-right">{t('colAction')}</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-[var(--lb-border)]">
                {visibleCrons.map((c) => {
                  const expanded = expandedCronId === c.cron_id;
                  return (
                    <tr
                      key={c.cron_id}
                      onClick={() => setExpandedCronId(expanded ? null : c.cron_id)}
                      className="cursor-pointer hover:bg-[var(--lb-surface-hi)]"
                    >
                      <td className="py-2.5 pr-3 pl-2">
                        <div className="flex items-center gap-2">
                          <span className="font-medium text-[var(--lb-text)]">{c.name}</span>
                          <span
                            className={`text-2xs ${
                              'text-[var(--lb-text-dim)]'
                            }`}
                          >
                            {t(c.kind === 'agent' ? 'kindAgent' : 'kindScript')}
                          </span>
                        </div>
                        {c.last_output_preview && (
                          <p
                            className={`mt-1 text-2xs text-[var(--lb-text-dim)] ${
                              expanded ? 'whitespace-pre-wrap break-words' : 'line-clamp-1'
                            }`}
                          >
                            {c.last_output_preview}
                          </p>
                        )}
                      </td>
                      <td className="py-2.5 pr-3 text-2xs text-[var(--lb-text-dim)]">
                        {c.schedule_expr}
                      </td>
                      <td className="py-2.5 pr-3 text-2xs text-[var(--lb-text-dim)] tabular-nums">
                        {fmtShortTime(c.next_run_at)}
                      </td>
                      <td className="py-2.5 pr-3 text-2xs">
                        <span
                          className={`lb-tag !text-2xs ${
                            RUN_STYLE[friendlyCronStatus(c.last_status).tone]
                          }`}
                        >
                          {friendlyCronStatus(c.last_status).label}
                        </span>
                      </td>
                      <td
                        className="py-2.5 pr-2 text-right"
                        onClick={(e) => e.stopPropagation()}
                      >
                        <button
                          type="button"
                          disabled={busyId === c.cron_id}
                          onClick={() => void runCron(c.cron_id)}
                          className="neu-btn inline-flex items-center gap-1 rounded-lg px-2.5 py-1 text-2xs text-[var(--lb-text)] disabled:opacity-50"
                        >
                          <PlayIcon className="h-4 w-4" />
                          {t('run')}
                        </button>
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        </section>

        {/* MCP Tools Registry */}
        {mcp && (mcp.servers.length > 0 || mcp.tools.length > 0) && (
          <section className="neu-panel p-4 sm:p-5">
            <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
              <h2 className="lb-section-title">
                  {t('mcpTitle')}
                </h2>
              <span className="text-2xs lb-text-muted tabular-nums">
                {t('mcpCounts', { servers: mcp.servers.length, tools: mcp.tools.length })}
              </span>
            </div>
            <div className="grid grid-cols-1 gap-2 sm:grid-cols-2 lg:grid-cols-3">
              {mcp.tools.slice(0, 24).map((t, idx) => (
                <div key={`${t.server ?? 'mcp'}-${t.name}-${idx}`} className="neu-well p-2.5">
                  <div className="flex items-center justify-between gap-2 text-2xs">
                    <span className="truncate font-semibold lb-text-dim">{t.name}</span>
                    {t.server && <span className="shrink-0 text-2xs lb-text-dim">{t.server}</span>}
                  </div>
                  {t.description && (
                    <p className="mt-1 line-clamp-2 text-2xs lb-text-muted">{t.description}</p>
                  )}
                </div>
              ))}
            </div>
          </section>
        )}
      </div>
    </div>
  );
}

import { useEffect, useMemo, useRef, useState } from 'react';
import { Gauge, RefreshCw, X } from 'lucide-react';
import { api } from '../api/client';
import type { DriverQuota, QuotaWindow, SlotStatus } from '../api/client';
import { getLocale, translate, useT } from '../i18n';
import type { Vars } from '../i18n';
import { modelLimitsMsg } from '../i18n/messages/modelLimits';

const HARNESS_LABEL: Record<string, string> = {
  'claude-code': 'Claude Code',
  'codex-cli': 'Codex',
  'antigravity-cli': 'Antigravity',
  'gemini-cli': 'Gemini CLI',
  'grok-build': 'Grok Build',
  hermes: 'Hermes',
  opencode: 'OpenCode',
  cursor: 'Cursor',
};

type Level = 'ok' | 'warn' | 'err';

/** Fraction of the tightest declared limit used by a slot (0..1), or null when the slot has no cap. */
export function slotUsage(s: SlotStatus): number | null {
  const parts: number[] = [];
  if (s.window_5h_call_cap && s.window_5h_call_cap > 0) {
    parts.push((s.calls_5h ?? 0) / s.window_5h_call_cap);
  }
  if (s.daily_cap_usd && s.daily_cap_usd > 0) {
    parts.push((s.spent_today_usd ?? 0) / s.daily_cap_usd);
  }
  return parts.length > 0 ? Math.max(...parts) : null;
}

export function slotLevel(s: SlotStatus): Level {
  if (s.circuit_state === 'OPEN') return 'err';
  if (s.circuit_state !== 'CLOSED') return 'warn';
  const u = slotUsage(s);
  if (u === null) return 'ok';
  if (u >= 1) return 'err';
  if (u >= 0.75) return 'warn';
  return 'ok';
}

// Getters resolve at read time so the label follows the language; a component showing it must call useLang().
export const LEVEL_LABEL: Record<Level, string> = {
  get ok() {
    return translate(modelLimitsMsg, 'levelOk');
  },
  get warn() {
    return translate(modelLimitsMsg, 'levelWarn');
  },
  get err() {
    return translate(modelLimitsMsg, 'levelErr');
  },
};

const LEVEL_RANK: Record<Level, number> = { ok: 0, warn: 1, err: 2 };

export function worstLevel(slots: SlotStatus[]): Level {
  return slots.reduce<Level>(
    (acc, s) => (LEVEL_RANK[slotLevel(s)] > LEVEL_RANK[acc] ? slotLevel(s) : acc),
    'ok',
  );
}

const DOT: Record<Level, string> = {
  ok: 'bg-emerald-400',
  warn: 'bg-amber-400',
  err: 'bg-rose-400',
};

function formatSecs(secs: number): string {
  if (secs < 60) return `${Math.max(0, Math.round(secs))}s`;
  const m = Math.round(secs / 60);
  if (m < 60) return `${m}min`;
  const h = Math.floor(m / 60);
  if (h >= 24) return `${Math.floor(h / 24)}d${h % 24 ? ` ${h % 24}h` : ''}`;
  return `${h}h${String(m % 60).padStart(2, '0')}`;
}

function cooldownLeft(s: SlotStatus, nowSec: number): number | null {
  if (s.cooldown_until) return Math.max(0, s.cooldown_until - nowSec);
  return s.cooldown_remaining_secs ?? null;
}

function Bar({ value, level }: { value: number; level: Level }) {
  const pct = Math.min(100, Math.max(0, value * 100));
  return (
    <div className="h-1.5 w-full overflow-hidden rounded-full bg-[var(--lb-surface-hi)]">
      <div className={`h-full rounded-full ${DOT[level]}`} style={{ width: `${pct}%` }} />
    </div>
  );
}

function levelForPercent(p: number): Level {
  if (p >= 100) return 'err';
  if (p >= 75) return 'warn';
  return 'ok';
}

// ── Grouping by company ────────────────────────────────────────────────────
// A slot belongs to the company whose limit it spends (its quota pool), not to
// the model's maker: Claude Opus run through Antigravity spends Google's quota.

type CompanyKey = 'anthropic' | 'openai' | 'google' | 'xai' | 'outros';

const COMPANY: Record<CompanyKey, { name: string; plan: string }> = {
  anthropic: { name: 'Anthropic', plan: 'Claude' },
  openai: { name: 'OpenAI', plan: 'ChatGPT · Codex' },
  google: { name: 'Google', plan: 'Antigravity' },
  xai: { name: 'xAI', plan: 'Grok' },
  outros: { name: 'Outros', plan: '' },
};
const COMPANY_ORDER: CompanyKey[] = ['anthropic', 'openai', 'google', 'xai', 'outros'];

function companyOf(s: SlotStatus): CompanyKey {
  const pool = (s.quota_pool ?? '').toLowerCase();
  // The pool's prefix names the account that pays (antigravity-claude spends Google's quota).
  if (pool.startsWith('antigravity') || pool.startsWith('gemini')) return 'google';
  if (pool.startsWith('claude')) return 'anthropic';
  if (pool.startsWith('codex')) return 'openai';
  if (pool.startsWith('grok')) return 'xai';
  if (pool.includes('anthropic')) return 'anthropic';
  if (pool.includes('openai')) return 'openai';
  if (pool.includes('google') || pool.includes('gemini')) return 'google';
  if (pool.includes('xai')) return 'xai';
  const d = s.driver ?? '';
  if (d === 'claude-code') return 'anthropic';
  if (d === 'codex-cli') return 'openai';
  if (d === 'antigravity-cli' || d === 'gemini-cli') return 'google';
  if (d === 'grok-build') return 'xai';
  return 'outros';
}

const MAKER: Record<string, CompanyKey> = { claude: 'anthropic', gpt: 'openai', gemini: 'google', grok: 'xai' };

/** "gemini-4-neon-high" → "Gemini 4 Neon (high)"; "claude-opus-5-5" → "Claude Opus 5.5". */
export function prettyModel(id: string, driver?: string | null): string {
  if (!id || id === 'default') return translate(modelLimitsMsg, driver === 'claude-code' ? 'defaultClaude' : 'defaultModel');
  const effort = /-(low|medium|high|xhigh|max|fast)$/.exec(id);
  const base = effort ? id.slice(0, -effort[0].length) : id;
  const words = base.split('-');
  const out: string[] = [];
  for (const w of words) {
    const prev = out[out.length - 1];
    if (/^\d+(\.\d+)?$/.test(w) && prev && /^\d+(\.\d+)?$/.test(prev) && !prev.includes('.')) {
      out[out.length - 1] = `${prev}.${w}`;
    } else if (/^gpt$/i.test(w)) {
      out.push('GPT');
    } else {
      out.push(w.charAt(0).toUpperCase() + w.slice(1));
    }
  }
  let name = out.join(' ').replace(/^GPT (\d)/, 'GPT-$1');
  if (effort) name += ` (${effort[1] === 'medium' ? 'medium' : effort[1]})`;
  return name;
}

function viaLabel(driver?: string | null): string {
  return HARNESS_LABEL[driver ?? ''] ?? driver ?? '';
}

/** Real subscription usage reported by the harness itself. */
function QuotaBars({ title, windows, nowSec }: { title: string; windows: QuotaWindow[]; nowSec: number }) {
  const t = useT(modelLimitsMsg);
  // The harness stores these labels in Portuguese; they are keys, so only the display changes.
  const windowLabel = (w: string) =>
    w === 'excedente' ? t('windowOverage') : w.replace(/^semana/, t('windowWeek'));
  const order = (w: string) => (w === '5h' ? 0 : w === 'semana' ? 1 : 2);
  const sorted = [...windows].sort((a, b) => order(a.window) - order(b.window));
  const newest = Math.max(...windows.map((w) => w.observed_at));
  const ageMin = Math.max(0, Math.round((nowSec - newest) / 60));
  return (
    <div className="space-y-1.5">
      <div className="flex items-baseline justify-between gap-2">
        <p className="truncate text-[12px] font-medium" title={title}>
          {title}
        </p>
        <span className="shrink-0 font-mono text-2xs lb-text-dim">
          {t('measuredAgo', { age: ageMin < 1 ? '<1' : ageMin })}
        </span>
      </div>
      {sorted.map((w) => {
        const pct = Math.min(100, Math.max(0, w.used_percent));
        const shown = w.used_percent >= 100 ? 100 : Math.floor(w.used_percent);
        const resetIn = w.resets_at ? w.resets_at - nowSec : null;
        const stale = resetIn !== null && resetIn <= 0;
        return (
          <div key={w.window} className="grid grid-cols-[3.6rem_minmax(0,1fr)_auto] items-center gap-2">
            <span className="font-mono text-2xs lb-text-muted">{windowLabel(w.window)}</span>
            <Bar value={pct / 100} level={stale ? 'ok' : levelForPercent(w.used_percent)} />
            <span className="w-[7.5rem] text-right font-mono text-2xs tabular-nums lb-text-muted">
              {stale ? t('alreadyReset') : `${shown}%`}
              {!stale && resetIn !== null ? ` · ${formatSecs(resetIn)}` : ''}
            </span>
          </div>
        );
      })}
    </div>
  );
}

interface ModelRow {
  key: string;
  label: string;
  via: string;
  note: string | null;
  slots: SlotStatus[];
  level: Level;
}

function rowStatus(r: ModelRow, nowSec: number): string {
  const t = (k: keyof typeof modelLimitsMsg.en, v?: Vars) => translate(modelLimitsMsg, k, v);
  const worst = r.slots.find((s) => slotLevel(s) === r.level) ?? r.slots[0];
  if (worst.circuit_state !== 'CLOSED') {
    const cd = cooldownLeft(worst, nowSec);
    const what = worst.circuit_state === 'OPEN' ? t('blocked') : worst.circuit_state === 'COOLDOWN' ? t('pause') : t('testing');
    return cd !== null && cd > 0 ? `${what} · ${formatSecs(cd)}` : what;
  }
  const running = r.slots.reduce((n, s) => n + (s.in_flight ?? 0), 0);
  if (running > 0) return t('running', { n: running });
  const u = Math.max(...r.slots.map((s) => slotUsage(s) ?? 0));
  if (u >= 1) return t('theonebotCap');
  return t('free');
}

function ModelLine({ r, nowSec }: { r: ModelRow; nowSec: number }) {
  const t = useT(modelLimitsMsg);
  // Totals only over slots that have the matching cap, so "x/y" never compares unlike things.
  const capped = r.slots.filter((s) => (s.window_5h_call_cap ?? 0) > 0);
  const calls = capped.reduce((n, s) => n + (s.calls_5h ?? 0), 0);
  const cap = capped.reduce((n, s) => n + (s.window_5h_call_cap ?? 0), 0);
  const budgeted = r.slots.filter((s) => (s.daily_cap_usd ?? 0) > 0);
  const spent = budgeted.reduce((n, s) => n + (s.spent_today_usd ?? 0), 0);
  const capUsd = budgeted.reduce((n, s) => n + (s.daily_cap_usd ?? 0), 0);
  const rawErr = r.slots.find((s) => s.circuit_state !== 'CLOSED' && s.last_error)?.last_error;
  // A 429 is the provider's own quota: say it plainly instead of the raw message.
  const err = rawErr && /429|quota|rate.?limit/i.test(rawErr) ? t('providerQuotaHit') : rawErr;
  return (
    <li className="py-1.5">
      <div className="flex items-center gap-2">
        <span aria-hidden="true" className={`h-1.5 w-1.5 shrink-0 rounded-full ${DOT[r.level]}`} />
        <div className="min-w-0 flex-1">
          <p className="truncate text-[12.5px]" title={r.slots.map((s) => s.slot_id).join(', ')}>
            {r.label}
            {r.slots.length > 1 && <span className="lb-text-dim"> ×{r.slots.length}</span>}
          </p>
          <p className="truncate font-mono text-2xs lb-text-dim">
            via {r.via}
            {r.note ? ` · ${r.note}` : ''}
            {cap > 0 ? ` · ${t('callsIn5h', { calls, cap })}` : ''}
            {capUsd > 0 ? ` · ${t('spentToday', { spent: spent.toFixed(2), cap: capUsd.toFixed(2) })}` : ''}
          </p>
        </div>
        <span className="shrink-0 font-mono text-2xs lb-text-muted">{rowStatus(r, nowSec)}</span>
      </div>
      {err && (
        <p className="ml-3.5 mt-0.5 line-clamp-1 font-mono text-2xs text-rose-300" title={err}>
          {err}
        </p>
      )}
    </li>
  );
}

interface ModelLimitsPanelProps {
  open: boolean;
  slots: SlotStatus[];
  onClose: () => void;
  onRefresh: () => void;
}

export function ModelLimitsPanel({ open, slots, onClose, onRefresh }: ModelLimitsPanelProps) {
  const t = useT(modelLimitsMsg);
  const panelRef = useRef<HTMLDivElement | null>(null);
  const [nowSec, setNowSec] = useState(() => Math.floor(Date.now() / 1000));
  const onRefreshRef = useRef(onRefresh);
  onRefreshRef.current = onRefresh;
  const [quotas, setQuotas] = useState<DriverQuota[]>([]);
  const [measuring, setMeasuring] = useState(false);

  // Real subscription usage: on open, re-measure accounts whose reading is older
  // than 10 min (the daemon decides), then refresh every 30 s while open.
  useEffect(() => {
    if (!open) return;
    let alive = true;
    let seq = 0;
    let applied = 0;
    const apply = (id: number, r: { quotas: DriverQuota[] }) => {
      if (!alive || id < applied) return;
      applied = id;
      setQuotas(r.quotas);
    };
    const load = () => {
      const id = ++seq;
      return api.quotas().then((r) => apply(id, r)).catch(() => undefined);
    };
    void load();
    setMeasuring(true);
    const probeId = ++seq;
    api
      .probeQuotas()
      .then((r) => apply(probeId, r))
      .catch(() => undefined)
      .finally(() => alive && setMeasuring(false));
    const t = window.setInterval(() => void load(), 30_000);
    return () => {
      alive = false;
      window.clearInterval(t);
    };
  }, [open]);

  // While open: refresh slots every 30 s and tick the cooldown clock every second.
  useEffect(() => {
    if (!open) return;
    setNowSec(Math.floor(Date.now() / 1000));
    onRefreshRef.current();
    const poll = window.setInterval(() => onRefreshRef.current(), 30_000);
    const tick = window.setInterval(() => setNowSec(Math.floor(Date.now() / 1000)), 1_000);
    return () => {
      window.clearInterval(poll);
      window.clearInterval(tick);
    };
  }, [open]);

  useEffect(() => {
    if (!open) return;
    const prevFocused = document.activeElement as HTMLElement | null;
    panelRef.current?.focus();
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') onClose();
    };
    const onPointer = (e: PointerEvent) => {
      const target = e.target as Element | null;
      if (!panelRef.current || !target) return;
      if (panelRef.current.contains(target)) return;
      if (target.closest('[data-model-limits-trigger]')) return;
      onClose();
    };
    window.addEventListener('keydown', onKey);
    window.addEventListener('pointerdown', onPointer);
    return () => {
      window.removeEventListener('keydown', onKey);
      window.removeEventListener('pointerdown', onPointer);
      const active = document.activeElement;
      if (!active || active === document.body || panelRef.current?.contains(active)) {
        prevFocused?.focus();
      }
    };
  }, [open, onClose]);

  const companies = useMemo(() => {
    const byCompany = new Map<CompanyKey, SlotStatus[]>();
    for (const s of slots) {
      const c = companyOf(s);
      byCompany.set(c, [...(byCompany.get(c) ?? []), s]);
    }
    const subsFor = (c: CompanyKey) =>
      quotas
        .filter((q) =>
          c === 'anthropic'
            ? q.driver === 'claude-code'
            : c === 'openai'
              ? q.driver === 'codex-cli'
              : c === 'google'
                ? q.driver === 'antigravity-cli'
                : false,
        )
        .filter((q) => q.windows.length > 0)
        .map((q) => ({
          title:
            c === 'anthropic'
              ? t('subClaude', { account: q.account ?? t('subAccountFallback') })
              : c === 'google'
                ? t('subAntigravity', { group: q.account ?? '' }).trim()
                : t('subChatgpt'),
          windows: q.windows,
        }))
        .sort((a, b) => a.title.localeCompare(b.title, getLocale()));
    return COMPANY_ORDER.filter((c) => byCompany.has(c) || subsFor(c).length > 0).map((c) => {
      const list = byCompany.get(c) ?? [];
      const rows = new Map<string, ModelRow>();
      for (const s of list) {
        const key = `${s.driver}|${s.model}|${s.quota_pool}`;
        const maker = MAKER[(s.model_family || s.model.split('-')[0] || '').toLowerCase()];
        const note =
          s.provider_kind !== 'cli_sub'
            ? t('apiPayPerUse')
            : maker && maker !== c
              ? t('modelQuota', { maker: COMPANY[maker].name, company: c === 'outros' ? t('others') : COMPANY[c].name })
              : (s.quota_pool ?? '').includes('api')
                ? t('apiPayPerUse')
                : null;
        const r = rows.get(key) ?? {
          key,
          label: prettyModel(s.model, s.driver),
          via: viaLabel(s.driver),
          note,
          slots: [],
          level: 'ok' as Level,
        };
        r.slots.push(s);
        rows.set(key, r);
      }
      const models = [...rows.values()]
        .map((r) => ({ ...r, level: worstLevel(r.slots) }))
        .sort((a, b) => LEVEL_RANK[b.level] - LEVEL_RANK[a.level] || a.label.localeCompare(b.label, getLocale()));
      const subs = subsFor(c);
      const quotaLevel = subs
        .flatMap((sub) => sub.windows)
        // Past its reset, or a reading with no reset time older than 6 h, says nothing about now.
        .filter((w) => (w.resets_at ? w.resets_at > nowSec : nowSec - w.observed_at < 6 * 3600))
        .reduce<Level>((acc, w) => {
          const l = levelForPercent(w.used_percent);
          return LEVEL_RANK[l] > LEVEL_RANK[acc] ? l : acc;
        }, 'ok');
      const slotLv = worstLevel(list);
      return {
        key: c,
        ...COMPANY[c],
        name: c === 'outros' ? t('others') : COMPANY[c].name,
        subs,
        models,
        level: LEVEL_RANK[quotaLevel] > LEVEL_RANK[slotLv] ? quotaLevel : slotLv,
        measurable: c === 'anthropic' || c === 'openai' || c === 'google',
      };
    });
  }, [slots, quotas, nowSec, t]);

  if (!open) return null;

  return (
    <div
      ref={panelRef}
      role="dialog"
      tabIndex={-1}
      aria-label={t('limitsByCompany')}
      className="neu-panel fixed right-2 top-[4.2rem] z-50 flex max-h-[min(80vh,44rem)] w-[min(27rem,calc(100vw-1rem))] flex-col overflow-hidden rounded-xl border border-[var(--lb-border)] shadow-2xl sm:right-4"
    >
      <div className="flex items-center justify-between gap-2 border-b border-[var(--lb-border)] px-4 py-3">
        <div className="flex items-center gap-2">
          <Gauge className="h-4 w-4 lb-text-accent" />
          <h2 className="text-sm font-semibold">{t('title')}</h2>
          {measuring && <span className="font-mono text-2xs lb-text-dim">{t('measuring')}</span>}
        </div>
        <div className="flex items-center gap-1">
          <button
            type="button"
            onClick={onRefresh}
            aria-label={t('refreshLimits')}
            className="flex h-8 pointer-coarse:h-11 w-8 pointer-coarse:w-11 items-center justify-center rounded-lg lb-text-muted hover:bg-[var(--lb-surface-hi)]"
          >
            <RefreshCw className="h-3.5 w-3.5" />
          </button>
          <button
            type="button"
            onClick={onClose}
            aria-label={t('closeLimits')}
            className="flex h-8 pointer-coarse:h-11 w-8 pointer-coarse:w-11 items-center justify-center rounded-lg lb-text-muted hover:bg-[var(--lb-surface-hi)]"
          >
            <X className="h-4 w-4" />
          </button>
        </div>
      </div>

      <div
        tabIndex={0}
        aria-label={t('limitsByCompany')}
        className="min-h-0 flex-1 divide-y divide-[var(--lb-border)] overflow-y-auto focus:outline-none focus-visible:ring-1 focus-visible:ring-[var(--lb-border)]"
      >
        {companies.length === 0 && (
          <p className="py-6 text-center font-mono text-xs lb-text-muted">{t('noModels')}</p>
        )}
        {companies.map((c) => (
          <section key={c.key} className="space-y-2.5 px-4 py-3">
            <div className="flex items-center gap-2">
              <span aria-hidden="true" className={`h-2 w-2 rounded-full ${DOT[c.level]}`} />
              <h3 className="text-[13.5px] font-semibold">{c.key === 'outros' ? t('others') : c.name}</h3>
              {c.plan && <span className="truncate text-2xs lb-text-dim">{c.plan}</span>}
            </div>
            {c.subs.map((sub) => (
              <QuotaBars key={sub.title} title={sub.title} windows={sub.windows} nowSec={nowSec} />
            ))}
            {c.subs.length === 0 && (
              <p className="font-mono text-2xs lb-text-dim">
                {c.measurable
                  ? measuring
                    ? t('measuringSub')
                    : t('subNoReading')
                  : t('subNotReported')}
              </p>
            )}
            {c.models.length > 0 && (
              <ul className="-my-0.5">
                {c.models.map((r) => (
                  <ModelLine key={r.key} r={r} nowSec={nowSec} />
                ))}
              </ul>
            )}
          </section>
        ))}
      </div>

      <p className="border-t border-[var(--lb-border)] px-4 py-2 text-2xs leading-snug lb-text-dim">
        {t('footer')}
      </p>
    </div>
  );
}

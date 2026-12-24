import { useCallback, useEffect, useMemo, useState, type CSSProperties } from 'react';
import { Bot as BotIcon, CalendarClock, Pencil, Play, Plus, Trash2, X } from 'lucide-react';
import { api, ApiError, type RoleRoute } from '../api/client';
import { botsApi, type Bot, type BotInput, type BotKind, type BotLook } from '../api/bots';
import { BotAvatar, archetypeOf } from '../components/BotAvatar';
import { ARCHETYPES, ARCHETYPE_INFO, archetypeKind } from '../mascot/crew';
import { translate, useLang, useT } from '../i18n';
import { botsMsg, type BotsKey } from '../i18n/messages/bots';
import { common } from '../i18n/messages/common';

/**
 * Bots: create, edit, list and delete the user's own bots. A bot is a persona with a
 * face, a routing role (which CLI/model chain answers), a tool/skill wishlist and an
 * optional schedule. Schedules are real agent crons (`bot_<id>`), off by default.
 */

const KINDS: { id: BotKind; label: BotsKey; persona: BotsKey | null; tools: string[] }[] = [
  { id: 'assistant', label: 'kindAssistant', persona: 'personaAssistant', tools: [] },
  { id: 'researcher', label: 'kindResearcher', persona: 'personaResearcher', tools: ['web.crawl'] },
  { id: 'coder', label: 'kindCoder', persona: 'personaCoder', tools: ['code-review'] },
  { id: 'writer', label: 'kindWriter', persona: 'personaWriter', tools: ['proofread'] },
  { id: 'monitor', label: 'kindMonitor', persona: 'personaMonitor', tools: [] },
  { id: 'custom', label: 'kindCustom', persona: null, tools: [] },
];

/** Kind persona in the current language. Seed text saved to the daemon, so it is resolved at creation time. */
const personaOf = (k: { persona: BotsKey | null }): string => (k.persona ? translate(botsMsg, k.persona) : '');

/** True when the text is an untouched kind persona in either language. */
const isPresetPersona = (text: string): boolean =>
  KINDS.some((k) => k.persona !== null && (['en', 'pt'] as const).some((l) => translate(botsMsg, k.persona!, undefined, l) === text));

const SCHEDULE_PRESETS: { expr: string; label: BotsKey }[] = [
  { expr: 'every day at 9am', label: 'scheduleDaily9' },
  { expr: 'every 2h', label: 'scheduleEvery2h' },
  { expr: '0 9 * * 1-5', label: 'scheduleWeekdays9' },
  { expr: '0 18 * * 5', label: 'scheduleFriday18' },
];

const TOOL_SUGGESTIONS = ['web.crawl', 'memory.search', 'whatsapp'];

const blank = (role: string): BotInput => ({
  name: '',
  kind: 'assistant',
  look: 'sage',
  hue: ARCHETYPE_INFO.sage.hue,
  persona: personaOf(KINDS[0]),
  task_prompt: '',
  role,
  tools: [],
  schedule: null,
  schedule_enabled: false,
});

function scheduleLabel(expr: string | null): string {
  if (!expr) return translate(botsMsg, 'manualOnly');
  const preset = SCHEDULE_PRESETS.find((p) => p.expr === expr);
  return preset ? translate(botsMsg, preset.label) : expr;
}

function errorText(e: unknown): string {
  if (e instanceof ApiError) {
    if (e.status === 404) return translate(botsMsg, 'errNotFound');
    if (e.status === 409) return translate(botsMsg, 'errConflict');
    return e.message;
  }
  return translate(botsMsg, 'errOffline');
}

type Editing = { id: string | null; draft: BotInput };

export function BotsView() {
  const t = useT(botsMsg);
  const tc = useT(common);
  const [bots, setBots] = useState<Bot[]>([]);
  const [roles, setRoles] = useState<string[]>([]);
  const [chains, setChains] = useState<Record<string, string[]>>({});
  const [loading, setLoading] = useState(true);
  const [notice, setNotice] = useState<{ ok: boolean; text: string } | null>(null);
  const [editing, setEditing] = useState<Editing | null>(null);
  const [confirmDelete, setConfirmDelete] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);

  const load = useCallback(async () => {
    try {
      const res = await botsApi.list();
      setBots(res.bots);
      setRoles(res.roles);
    } catch (e) {
      setNotice({ ok: false, text: errorText(e) });
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void load();
    api
      .routing()
      .then((r) => {
        const map: Record<string, string[]> = {};
        for (const role of r.roles as RoleRoute[]) map[role.role] = role.chain ?? [];
        setChains(map);
      })
      .catch(() => undefined);
  }, [load]);

  const defaultRole = roles.includes('chat') ? 'chat' : (roles[0] ?? 'chat');

  const openNew = (kind: BotKind = 'assistant') => {
    const k = KINDS.find((x) => x.id === kind) ?? KINDS[0];
    setEditing({
      id: null,
      draft: { ...blank(defaultRole), kind, persona: personaOf(k), tools: k.tools },
    });
  };

  const openEdit = (b: Bot) =>
    setEditing({
      id: b.id,
      draft: {
        name: b.name,
        kind: b.kind,
        // Legacy looks (orb, pixel, bloom) open as the archetype they are drawn as.
        look: archetypeOf(b.look, b.kind),
        hue: b.hue,
        persona: b.persona,
        task_prompt: b.task_prompt,
        role: b.role,
        tools: b.tools,
        schedule: b.schedule,
        schedule_enabled: b.schedule_enabled,
      },
    });

  const save = async () => {
    if (!editing) return;
    setBusy('save');
    try {
      if (editing.id) {
        const { bot } = await botsApi.update(editing.id, editing.draft);
        setBots((list) => list.map((b) => (b.id === bot.id ? bot : b)));
        setNotice({ ok: true, text: t('updated', { name: bot.name }) });
      } else {
        const { bot } = await botsApi.create(editing.draft);
        setBots((list) => [...list, bot]);
        setNotice({ ok: true, text: t('created', { name: bot.name }) });
      }
      setEditing(null);
    } catch (e) {
      setNotice({ ok: false, text: errorText(e) });
    } finally {
      setBusy(null);
    }
  };

  const remove = async (b: Bot) => {
    setBusy(`del:${b.id}`);
    try {
      await botsApi.remove(b.id);
      setBots((list) => list.filter((x) => x.id !== b.id));
      setNotice({ ok: true, text: t('deleted', { name: b.name }) });
    } catch (e) {
      setNotice({ ok: false, text: errorText(e) });
    } finally {
      setBusy(null);
      setConfirmDelete(null);
    }
  };

  const run = async (b: Bot) => {
    setBusy(`run:${b.id}`);
    try {
      await botsApi.run(b.id);
      setNotice({
        ok: true,
        text: t('started', { name: b.name }),
      });
    } catch (e) {
      setNotice({ ok: false, text: errorText(e) });
    } finally {
      setBusy(null);
    }
  };

  return (
    <div className="lb-scroll-y h-full w-full min-w-0 px-3.5 py-4 pb-24 sm:px-6 sm:py-6 md:pb-8">
      <div className="mx-auto w-full min-w-0 max-w-6xl space-y-4">
        <div className="flex flex-wrap items-start justify-between gap-3 px-0.5">
          <div className="min-w-0">
            <h2 className="flex items-center gap-2 text-lg font-semibold tracking-[-0.015em] sm:text-xl">
              <BotIcon aria-hidden="true" className="h-5 w-5 lb-text-accent" />
              Bots
            </h2>
            <p className="mt-1 text-sm lb-text-muted">
              {t('intro')}
            </p>
          </div>
          <button
            type="button"
            onClick={() => openNew()}
            className="neu-btn-gold inline-flex min-h-[44px] items-center gap-2 px-4 py-2 text-sm font-semibold"
          >
            <Plus aria-hidden="true" className="h-4 w-4" />
            {t('newBot')}
          </button>
        </div>

        {notice && (
          <div
            role="status"
            className={`flex items-start justify-between gap-3 rounded-xl border px-3.5 py-2.5 text-sm ${
              notice.ok ? 'lb-badge-ok' : 'lb-badge-err'
            }`}
          >
            <span className="min-w-0 break-words">{notice.text}</span>
            <button
              type="button"
              onClick={() => setNotice(null)}
              aria-label={t('dismissNotice')}
              className="shrink-0 opacity-70 hover:opacity-100"
            >
              <X className="h-4 w-4" />
            </button>
          </div>
        )}

        {loading ? (
          <div className="neu-panel px-4 py-8 text-center text-sm lb-text-muted">{t('loadingBots')}</div>
        ) : bots.length === 0 ? (
          <div className="neu-panel px-4 py-8 text-center">
            <div className="flex justify-center gap-3">
              <BotAvatar look="sage" hue={ARCHETYPE_INFO.sage.hue} size={56} />
              <BotAvatar look="wren" hue={ARCHETYPE_INFO.wren.hue} size={56} />
              <BotAvatar look="pip" hue={ARCHETYPE_INFO.pip.hue} size={56} />
            </div>
            <p className="mt-4 text-sm font-medium">{t('noBots')}</p>
            <p className="mt-1 text-sm lb-text-muted">{t('startFromTemplate')}</p>
            <div className="mt-3 flex flex-wrap justify-center gap-2">
              {KINDS.filter((k) => k.id !== 'custom').map((k) => (
                <button
                  key={k.id}
                  type="button"
                  onClick={() => openNew(k.id)}
                  className="neu-btn inline-flex min-h-[40px] pointer-coarse:min-h-[44px] items-center px-3.5 py-1.5 text-sm font-medium"
                >
                  {t(k.label)}
                </button>
              ))}
            </div>
          </div>
        ) : (
          <ul className="grid gap-3 sm:grid-cols-2 xl:grid-cols-3">
            {bots.map((b) => (
              <li key={b.id} className="neu-panel flex min-w-0 flex-col gap-3 p-4">
                <div className="flex items-start gap-3">
                  <BotAvatar look={b.look} kind={b.kind} hue={b.hue} size={56} />
                  <div className="min-w-0 flex-1">
                    <p className="truncate text-[15px] font-semibold">{b.name}</p>
                    <p className="mt-0.5 flex flex-wrap items-center gap-1.5 text-xs lb-text-muted">
                      <span className="lb-tag lb-badge-neutral">
                        {t(KINDS.find((k) => k.id === b.kind)?.label ?? 'kindCustom')}
                      </span>
                      <span translate="no" className="font-mono text-2xs">
                        {b.role}
                      </span>
                    </p>
                  </div>
                </div>
                {b.persona && <p className="line-clamp-2 text-sm lb-text-muted">{b.persona}</p>}
                <div className="flex flex-wrap items-center gap-1.5 text-xs">
                  <span
                    className={`lb-tag ${
                      b.schedule && b.schedule_enabled ? 'lb-badge-ok' : 'lb-badge-neutral'
                    }`}
                  >
                    <CalendarClock aria-hidden="true" className="h-3 w-3" />
                    {scheduleLabel(b.schedule)}
                    {b.schedule && !b.schedule_enabled ? t('scheduleOff') : ''}
                  </span>
                  {b.tools.slice(0, 3).map((t) => (
                    <span key={t} translate="no" className="lb-tag lb-tag-bare font-mono lb-text-dim">
                      {t}
                    </span>
                  ))}
                  {b.tools.length > 3 && <span className="lb-text-dim">+{b.tools.length - 3}</span>}
                </div>
                <div className="mt-auto flex flex-wrap gap-2 pt-1">
                  {confirmDelete === b.id ? (
                    <>
                      <span className="self-center text-sm">{t('deleteQuestion', { name: b.name })}</span>
                      <button
                        type="button"
                        disabled={busy !== null}
                        onClick={() => void remove(b)}
                        className="neu-btn inline-flex min-h-[40px] pointer-coarse:min-h-[44px] items-center px-3 text-sm font-semibold text-rose-300"
                      >
                        {t('deleteConfirm')}
                      </button>
                      <button
                        type="button"
                        onClick={() => setConfirmDelete(null)}
                        className="neu-btn inline-flex min-h-[40px] pointer-coarse:min-h-[44px] items-center px-3 text-sm"
                      >
                        {tc('cancel')}
                      </button>
                    </>
                  ) : (
                    <>
                      <button
                        type="button"
                        disabled={busy !== null}
                        onClick={() => void run(b)}
                        className="neu-btn inline-flex min-h-[40px] pointer-coarse:min-h-[44px] items-center gap-1.5 px-3 text-sm font-medium disabled:opacity-60"
                      >
                        <Play aria-hidden="true" className="h-3.5 w-3.5" />
                        {busy === `run:${b.id}` ? t('starting') : t('runNow')}
                      </button>
                      <button
                        type="button"
                        onClick={() => openEdit(b)}
                        className="neu-btn inline-flex min-h-[40px] pointer-coarse:min-h-[44px] items-center gap-1.5 px-3 text-sm"
                      >
                        <Pencil aria-hidden="true" className="h-3.5 w-3.5" />
                        {tc('edit')}
                      </button>
                      <button
                        type="button"
                        onClick={() => setConfirmDelete(b.id)}
                        aria-label={t('deleteAria', { name: b.name })}
                        className="neu-btn inline-flex h-10 pointer-coarse:h-11 w-10 pointer-coarse:w-11 items-center justify-center lb-text-muted"
                      >
                        <Trash2 aria-hidden="true" className="h-4 w-4" />
                      </button>
                    </>
                  )}
                </div>
              </li>
            ))}
          </ul>
        )}
      </div>

      {editing && (
        <BotEditor
          editing={editing}
          roles={roles}
          chains={chains}
          saving={busy === 'save'}
          onChange={(draft) => setEditing({ ...editing, draft })}
          onCancel={() => setEditing(null)}
          onSave={() => void save()}
        />
      )}
    </div>
  );
}

function Field({ label, hint, children }: { label: string; hint?: string; children: React.ReactNode }) {
  return (
    <label className="block space-y-1.5">
      <span className="block text-sm font-medium">{label}</span>
      {children}
      {hint && <span className="block text-xs lb-text-dim">{hint}</span>}
    </label>
  );
}

const inputCls = 'neu-well w-full rounded-xl px-3.5 py-2.5 text-base sm:text-sm focus:outline-none';

function BotEditor({
  editing,
  roles,
  chains,
  saving,
  onChange,
  onCancel,
  onSave,
}: {
  editing: Editing;
  roles: string[];
  chains: Record<string, string[]>;
  saving: boolean;
  onChange: (d: BotInput) => void;
  onCancel: () => void;
  onSave: () => void;
}) {
  const t = useT(botsMsg);
  const tc = useT(common);
  useLang();
  const d = editing.draft;
  const set = <K extends keyof BotInput>(k: K, v: BotInput[K]) => onChange({ ...d, [k]: v });
  const [toolText, setToolText] = useState('');
  const scheduled = d.schedule !== null;
  const canSave = d.name.trim().length > 0 && !(scheduled && d.schedule_enabled && !d.task_prompt.trim());
  const looks = useMemo(
    () => [
      ...ARCHETYPES.map((a) => ({ id: a as BotLook, name: ARCHETYPE_INFO[a].name, kind: archetypeKind(a) })),
      { id: 'ring' as BotLook, name: t('lookRing'), kind: '' },
    ],
    [t],
  );
  const ownHue = (look: BotLook) => {
    const a = archetypeOf(look, d.kind);
    return a === 'ring' ? 40 : ARCHETYPE_INFO[a].hue;
  };
  // Each one shows its own colour until the owner picks another.
  const ownColor = d.hue === ownHue(d.look);
  const chain = useMemo(() => chains[d.role] ?? [], [chains, d.role]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') onCancel();
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [onCancel]);

  const addTool = (raw: string) => {
    const t = raw.trim();
    if (!t || d.tools.includes(t)) return;
    set('tools', [...d.tools, t]);
  };

  const pickKind = (k: BotKind) => {
    const preset = KINDS.find((x) => x.id === k)!;
    const untouched = !d.persona.trim() || isPresetPersona(d.persona);
    onChange({
      ...d,
      kind: k,
      persona: untouched ? personaOf(preset) : d.persona,
      tools: d.tools.length ? d.tools : preset.tools,
    });
  };

  return (
    <div className="fixed inset-0 z-40 flex justify-end bg-black/50" onClick={onCancel}>
      <div
        role="dialog"
        aria-modal="true"
        aria-label={editing.id ? t('editBot') : t('newBot')}
        onClick={(e) => e.stopPropagation()}
        className="neu-panel lb-scroll-y h-full w-full max-w-xl rounded-none sm:rounded-l-3xl"
      >
        <form
          onSubmit={(e) => {
            e.preventDefault();
            if (canSave && !saving) onSave();
          }}
          className="space-y-5 p-4 sm:p-6"
        >
          <div className="flex items-center justify-between gap-3">
            <h3 className="text-lg font-semibold">{editing.id ? t('editBot') : t('newBot')}</h3>
            <button
              type="button"
              onClick={onCancel}
              aria-label={tc('close')}
              className="neu-btn inline-flex h-10 pointer-coarse:h-11 w-10 pointer-coarse:w-11 items-center justify-center rounded-xl"
            >
              <X className="h-4 w-4" />
            </button>
          </div>

          <div className="flex items-center gap-4">
            <BotAvatar look={d.look} kind={d.kind} hue={d.hue} size={84} />
            <div className="min-w-0 flex-1">
              <Field label={t('nameLabel')}>
                <input
                  autoFocus
                  value={d.name}
                  maxLength={60}
                  onChange={(e) => set('name', e.target.value)}
                  placeholder={t('namePlaceholder')}
                  className={inputCls}
                />
              </Field>
            </div>
          </div>

          <fieldset className="space-y-1.5">
            <legend className="text-sm font-medium">{t('typeLabel')}</legend>
            <div className="flex flex-wrap gap-1.5">
              {KINDS.map((k) => (
                <button
                  key={k.id}
                  type="button"
                  aria-pressed={d.kind === k.id}
                  onClick={() => pickKind(k.id)}
                  className="lb-pick"
                >
                  {t(k.label)}
                </button>
              ))}
            </div>
          </fieldset>

          <fieldset className="space-y-2">
            <legend className="text-sm font-medium">{t('lookLabel')}</legend>
            <div className="grid grid-cols-4 gap-2">
              {looks.map((l) => (
                <button
                  key={l.id}
                  type="button"
                  aria-pressed={d.look === l.id}
                  onClick={() => {
                    if (ownColor) set('hue', ownHue(l.id));
                    set('look', l.id);
                  }}
                  className={`flex min-w-0 flex-col items-center gap-1 rounded-lg border px-1 py-2 text-center text-xs ${
                    d.look === l.id
                      ? 'lb-badge-accent font-semibold'
                      : 'border-[var(--lb-border)] lb-text-muted hover:border-[var(--lb-border-strong)]'
                  }`}
                >
                  <BotAvatar look={l.id} hue={ownColor ? ownHue(l.id) : d.hue} size={52} />
                  <span className="block w-full truncate">{l.name}</span>
                  {l.kind && <span className="-mt-1 block w-full truncate text-2xs font-normal lb-text-dim">{l.kind}</span>}
                </button>
              ))}
            </div>
            <label className="flex items-center gap-3 text-sm">
              <span className="shrink-0 lb-text-muted">{t('colorLabel')}</span>
              <input
                type="range"
                min={0}
                max={359}
                value={d.hue}
                onChange={(e) => set('hue', Number(e.target.value))}
                className="lb-hue w-full"
                style={{ '--hue': d.hue } as CSSProperties}
                aria-label={t('botColor')}
              />
            </label>
          </fieldset>

          <Field label={t('personaLabel')} hint={t('personaHint')}>
            <textarea
              value={d.persona}
              maxLength={8000}
              rows={4}
              onChange={(e) => set('persona', e.target.value)}
              className={inputCls}
            />
          </Field>

          <Field label={t('taskLabel')} hint={t('taskHint')}>
            <textarea
              value={d.task_prompt}
              maxLength={4000}
              rows={3}
              onChange={(e) => set('task_prompt', e.target.value)}
              placeholder={t('taskPlaceholder')}
              className={inputCls}
            />
          </Field>

          <Field
            label={t('modelLabel')}
            hint={
              chain.length
                ? t('chain', { chain: chain.join(' → ') })
                : t('roleHint')
            }
          >
            <select value={d.role} onChange={(e) => set('role', e.target.value)} className={inputCls}>
              {roles.map((r) => (
                <option key={r} value={r}>
                  {r}
                </option>
              ))}
            </select>
          </Field>

          <div className="space-y-1.5">
            <span className="block text-sm font-medium">{t('toolsLabel')}</span>
            <div className="flex flex-wrap gap-x-4 gap-y-1.5">
              {d.tools.map((tool) => (
                <span key={tool} className="inline-flex items-center gap-1 font-mono text-xs">
                  <span translate="no">{tool}</span>
                  <button
                    type="button"
                    aria-label={t('removeTool', { tool })}
                    onClick={() => set('tools', d.tools.filter((x) => x !== tool))}
                    className="opacity-70 hover:opacity-100"
                  >
                    <X className="h-3 w-3" />
                  </button>
                </span>
              ))}
            </div>
            <input
              value={toolText}
              onChange={(e) => setToolText(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === 'Enter' || e.key === ',') {
                  e.preventDefault();
                  addTool(toolText);
                  setToolText('');
                }
              }}
              placeholder={t('toolPlaceholder')}
              aria-label={t('addToolAria')}
              className={inputCls}
            />
            <div className="flex flex-wrap gap-1.5">
              {TOOL_SUGGESTIONS.filter((t) => !d.tools.includes(t)).map((t) => (
                <button
                  key={t}
                  type="button"
                  onClick={() => addTool(t)}
                  className="rounded-md border border-dashed px-2 py-1 font-mono text-2xs lb-text-dim hover:lb-text"
                >
                  + {t}
                </button>
              ))}
            </div>
            <span className="block text-xs lb-text-dim">
              {t('toolsNote')}
            </span>
          </div>

          <fieldset className="space-y-2">
            <legend className="text-sm font-medium">{t('whenRuns')}</legend>
            <div className="neu-well grid grid-cols-2 gap-1 rounded-2xl p-1">
              {[
                { on: false, label: t('manualOnly') },
                { on: true, label: t('withSchedule') },
              ].map((o) => (
                <button
                  key={o.label}
                  type="button"
                  aria-pressed={scheduled === o.on}
                  onClick={() =>
                    onChange({
                      ...d,
                      schedule: o.on ? (d.schedule ?? SCHEDULE_PRESETS[0].expr) : null,
                      schedule_enabled: o.on ? d.schedule_enabled : false,
                    })
                  }
                  className={`min-h-[40px] pointer-coarse:min-h-[44px] rounded-xl text-sm ${
                    scheduled === o.on ? 'neu-btn font-semibold' : 'lb-text-muted'
                  }`}
                >
                  {o.label}
                </button>
              ))}
            </div>
            {scheduled && (
              <div className="space-y-2">
                <div className="flex flex-wrap gap-1.5">
                  {SCHEDULE_PRESETS.map((p) => (
                    <button
                      key={p.expr}
                      type="button"
                      aria-pressed={d.schedule === p.expr}
                      onClick={() => set('schedule', p.expr)}
                      className="lb-pick"
                    >
                      {t(p.label)}
                    </button>
                  ))}
                </div>
                <input
                  value={d.schedule ?? ''}
                  maxLength={80}
                  onChange={(e) => set('schedule', e.target.value)}
                  placeholder="every day at 9am · every 30m · 0 9 * * 1-5"
                  aria-label={t('scheduleExprAria')}
                  className={`${inputCls} font-mono`}
                />
                <label className="flex items-center gap-2.5 text-sm">
                  <input
                    type="checkbox"
                    checked={d.schedule_enabled}
                    onChange={(e) => set('schedule_enabled', e.target.checked)}
                    className="h-4 w-4"
                  />
                  {t('scheduleOn')}
                  <span className="text-xs lb-text-dim">{t('scheduleOnNote')}</span>
                </label>
                {d.schedule_enabled && !d.task_prompt.trim() && (
                  <p className="text-xs text-amber-300">{t('needsTask')}</p>
                )}
              </div>
            )}
          </fieldset>

          <div className="flex gap-2 pt-1">
            <button
              type="submit"
              disabled={!canSave || saving}
              className="neu-btn-gold inline-flex min-h-[44px] flex-1 items-center justify-center px-4 text-sm font-semibold disabled:opacity-60"
            >
              {saving ? t('saving') : editing.id ? t('save') : t('createBot')}
            </button>
            <button
              type="button"
              onClick={onCancel}
              className="neu-btn inline-flex min-h-[44px] items-center px-4 text-sm font-medium"
            >
              {tc('cancel')}
            </button>
          </div>
        </form>
      </div>
    </div>
  );
}

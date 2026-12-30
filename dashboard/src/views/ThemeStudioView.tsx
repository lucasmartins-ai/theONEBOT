import { useEffect, useRef, useState, type CSSProperties } from 'react';
import { Save } from 'lucide-react';
import {
  AutoModeIcon,
  CheckIcon,
  CloseIcon,
  CopyIcon,
  DownloadIcon,
  EditIcon,
  MoonIcon,
  PlusIcon,
  RetryIcon,
  SunIcon,
  TrashIcon,
  UploadIcon,
} from '../components/icons/OnebotIcons';
import { RingEmblem, type RingState } from '../components/RingEmblem';
import { MascotStudio } from '../components/MascotStudio';
import { LANGS, useLang, useT } from '../i18n';
import { chooseLang } from '../i18n/daemonLang';
import { common } from '../i18n/messages/common';
import { themeStudioMsg } from '../i18n/messages/themeStudio';
import { useTheme } from '../theme/ThemeProvider';
import {
  BUILT_IN_PRESETS,
  CURATED_ACCENTS,
  MAX_CUSTOM_PRESETS,
  type ColorMode,
  type DensityMode,
  type FontChoice,
  type MotionProfile,
  type OverlayEngine,
  type RadiusScale,
  type SurfaceEngine,
} from '../theme/types';

type StudioKey = keyof typeof themeStudioMsg.en;

const SURFACE_CARDS: {
  id: SurfaceEngine;
  title: string;
  subtitleKey: StudioKey;
  tagKey?: StudioKey;
  tag?: string;
}[] = [
  {
    id: 'studio',
    title: 'Studio',
    subtitleKey: 'surfaceStudioSubtitle',
    tagKey: 'surfaceStudioTag',
  },
  {
    id: 'liquid-glass',
    title: 'Liquid Glass',
    subtitleKey: 'surfaceLiquidSubtitle',
    tagKey: 'surfaceLiquidTag',
  },
  {
    id: 'glassmorphism',
    title: 'Glassmorphism',
    subtitleKey: 'surfaceGlassSubtitle',
    tagKey: 'surfaceGlassTag',
  },
  {
    id: 'neumorphism',
    title: 'Neumorphism',
    subtitleKey: 'surfaceNeuSubtitle',
    tagKey: 'surfaceNeuTag',
  },
  {
    id: 'retro',
    title: 'Retro Deck',
    subtitleKey: 'surfaceRetroSubtitle',
    tag: 'CRT 84',
  },
];

const OVERLAY_OPTIONS: { id: OverlayEngine; label?: string; labelKey?: StudioKey }[] = [
  { id: 'none', labelKey: 'overlayNone' },
  { id: 'liquid-glass', label: '+ Liquid Glass' },
  { id: 'glassmorphism', label: '+ Glass' },
  { id: 'neumorphism', label: '+ Neumorphic' },
  { id: 'retro', label: '+ Retro HUD' },
];

export default function ThemeStudioView() {
  const t = useT(themeStudioMsg);
  const tc = useT(common);
  const lang = useLang();
  const {
    preferences,
    config,
    activePresetId,
    resolvedMode,
    syncing,
    syncError,
    updateConfig,
    applyPreset,
    setSyncAcrossDevices,
    setAutoOptimizeThreshold,
    createCustomPreset,
    updateCustomPreset,
    renameCustomPreset,
    duplicatePreset,
    deleteCustomPreset,
    exportPresetsJson,
    importPresetsJson,
    resetToDefault,
  } = useTheme();

  const [previewState, setPreviewState] = useState<RingState>('idle');
  const [newName, setNewName] = useState('');
  const [newTagline, setNewTagline] = useState('');
  const [editingId, setEditingId] = useState<string | null>(null);
  const [editName, setEditName] = useState('');
  const [editTagline, setEditTagline] = useState('');
  const [feedback, setFeedback] = useState<{ kind: 'ok' | 'err'; text: string } | null>(null);
  const [hexDraft, setHexDraft] = useState(config.accentHex);

  // Native <dialog> for JSON Export / Import (per modern-web-guidance `dialog`).
  const jsonDialogRef = useRef<HTMLDialogElement | null>(null);
  const [jsonDialogMode, setJsonDialogMode] = useState<'export' | 'import'>('export');
  const [jsonBuffer, setJsonBuffer] = useState('');
  const [copiedJson, setCopiedJson] = useState(false);

  useEffect(() => {
    setHexDraft(config.accentHex);
  }, [config.accentHex]);

  // Safari fallback for `closedby="any"` (pointerdown + pointerup outside bounding rect).
  useEffect(() => {
    const dialog = jsonDialogRef.current;
    if (!dialog || 'closedBy' in HTMLDialogElement.prototype) return;
    let pressedOutside = false;
    const isOutside = (e: PointerEvent) => {
      const r = dialog.getBoundingClientRect();
      return e.clientX < r.left || e.clientX > r.right || e.clientY < r.top || e.clientY > r.bottom;
    };
    const onDown = (e: PointerEvent) => {
      pressedOutside = isOutside(e);
    };
    const onUp = (e: PointerEvent) => {
      if (pressedOutside && isOutside(e)) dialog.close();
      pressedOutside = false;
    };
    dialog.addEventListener('pointerdown', onDown);
    dialog.addEventListener('pointerup', onUp);
    return () => {
      dialog.removeEventListener('pointerdown', onDown);
      dialog.removeEventListener('pointerup', onUp);
    };
  }, []);

  const flash = (kind: 'ok' | 'err', text: string) => {
    setFeedback({ kind, text });
    window.setTimeout(() => {
      setFeedback((cur) => (cur?.text === text ? null : cur));
    }, 3200);
  };

  const activeCustom = preferences.customPresets.find((p) => p.id === activePresetId) ?? null;

  const handleCreatePreset = (e: React.FormEvent) => {
    e.preventDefault();
    const res = createCustomPreset(newName, newTagline);
    if (!res.ok) {
      flash('err', res.error ?? t('createFailed'));
      return;
    }
    setNewName('');
    setNewTagline('');
    flash('ok', t('presetSaved', { name: res.preset?.name ?? '' }));
  };

  const handleUpdateActiveCustom = () => {
    if (!activeCustom) return;
    const res = updateCustomPreset(activeCustom.id);
    if (res.ok) {
      flash('ok', t('changesSaved', { name: activeCustom.name }));
    } else {
      flash('err', res.error ?? t('updateFailed'));
    }
  };

  const startRename = (id: string, name: string, tagline?: string | null) => {
    setEditingId(id);
    setEditName(name);
    setEditTagline(tagline ?? '');
  };

  const saveRename = (id: string) => {
    const res = renameCustomPreset(id, editName, editTagline);
    if (!res.ok) {
      flash('err', res.error ?? t('invalidName'));
      return;
    }
    setEditingId(null);
    flash('ok', t('renamed'));
  };

  const openExportDialog = (singleId?: string) => {
    setJsonDialogMode('export');
    setJsonBuffer(exportPresetsJson(singleId));
    setCopiedJson(false);
    jsonDialogRef.current?.showModal();
  };

  const openImportDialog = () => {
    setJsonDialogMode('import');
    setJsonBuffer('');
    jsonDialogRef.current?.showModal();
  };

  const handleImportSubmit = () => {
    const res = importPresetsJson(jsonBuffer);
    if (!res.ok) {
      flash('err', res.error ?? t('importFailed'));
      return;
    }
    jsonDialogRef.current?.close();
    flash('ok', t('importedCount', { n: res.imported }));
  };

  const copyExported = async () => {
    try {
      await navigator.clipboard.writeText(jsonBuffer);
      setCopiedJson(true);
      window.setTimeout(() => setCopiedJson(false), 1800);
    } catch {
      flash('err', t('copyManually'));
    }
  };

  return (
    <div className="lb-scroll-y h-full w-full min-w-0 px-3 py-4 pb-6 sm:px-6 sm:py-5">
      <div className="mx-auto w-full min-w-0 max-w-4xl space-y-6">
        {/* Live Hero Preview */}
        <section className="neu-panel lb-animate-in relative overflow-hidden p-5 sm:p-6">
          <div className="flex flex-col gap-5 lg:flex-row lg:items-center lg:justify-between">
            <div className="flex items-center gap-4">
              <RingEmblem className="h-12 w-12 shrink-0" state={previewState} />
              <p className="lb-text-muted min-w-0 max-w-[24rem] text-sm leading-relaxed" style={{ textWrap: 'pretty' }}>
                {t('heroTagline')}
              </p>
            </div>

            <div className="flex shrink-0 flex-wrap items-center gap-2 lg:flex-nowrap">
              <div className="neu-well flex items-center gap-1 p-1 text-2xs">
                {(
                  [
                    ['idle', t('emblemIdle')],
                    ['thinking', t('emblemThinking')],
                    ['approval', t('emblemAsking')],
                  ] as const
                ).map(([st, label]) => (
                  <button
                    key={st}
                    type="button"
                    onClick={() => setPreviewState(st)}
                    className={`rounded-lg px-2.5 py-1 transition ${
                      previewState === st ? 'neu-active font-semibold' : 'lb-text-muted hover:lb-text'
                    }`}
                  >
                    {label}
                  </button>
                ))}
              </div>
              <button
                type="button"
                onClick={resetToDefault}
                className="neu-btn inline-flex items-center gap-1.5 px-3 py-2 text-xs font-medium"
              >
                <RetryIcon className="h-4 w-4" />
                {t('resetDefault')}
              </button>
            </div>
          </div>

          <div className="mt-4 flex flex-wrap items-center justify-between gap-2 border-t border-white/8 pt-3.5 text-2xs">
            <div className="flex flex-wrap items-center gap-3">
              <label className="inline-flex cursor-pointer items-center gap-2">
                <input
                  type="checkbox"
                  checked={preferences.syncThemeAcrossDevices}
                  onChange={(e) => setSyncAcrossDevices(e.target.checked)}
                />
                {t('syncAcrossDevices')}
              </label>
              <div
                role="group"
                aria-label={tc('language')}
                className="neu-well grid w-full grid-cols-2 gap-1 p-1 text-2xs sm:inline-flex sm:w-auto"
              >
                {LANGS.map((l) => (
                  <button
                    key={l.id}
                    type="button"
                    aria-pressed={lang === l.id}
                    onClick={() => chooseLang(l.id)}
                    className={`inline-flex items-center justify-center rounded-lg px-2 py-1.5 transition sm:px-2.5 sm:py-1 ${
                      lang === l.id ? 'neu-active font-semibold' : 'lb-text-muted'
                    }`}
                  >
                    <span className="truncate">{l.label}</span>
                  </button>
                ))}
              </div>
              <span className="lb-text-dim">
                {syncing
                  ? t('savingDaemon')
                  : syncError
                    ? t('offline', { error: syncError })
                    : preferences.syncThemeAcrossDevices
                      ? t('syncedSqlite')
                      : t('independentVisual')}
              </span>
            </div>

            {activeCustom && (
              <button
                type="button"
                onClick={handleUpdateActiveCustom}
                className="neu-btn-gold inline-flex items-center gap-1.5 px-3 py-1.5 text-xs font-semibold"
              >
                <Save className="h-4 w-4" />
                {t('saveChangesIn', { name: activeCustom.name })}
              </button>
            )}
          </div>
        </section>

        {feedback && (
          <div
            role="status"
            className={`neu-card flex items-center justify-between gap-2 px-4 py-2.5 text-xs ${
              feedback.kind === 'ok'
                ? 'border-emerald-500/40 text-[var(--lb-text-muted)]'
                : 'border-rose-500/40 text-[var(--lb-danger)]'
            }`}
          >
            <span>{feedback.text}</span>
            <button type="button" onClick={() => setFeedback(null)} aria-label={t('dismissNotice')}>
              <CloseIcon className="h-4 w-4" />
            </button>
          </div>
        )}

        {/* 1. Surface Engine & Mix-and-Match */}
        <section className="neu-card space-y-4 p-4 sm:p-5">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <h2 className="lb-section-title">{t('surfaceEngineTitle')}</h2>

            {/* 3-State Color Scheme Control (System / Light / Dark) */}
            <div className="neu-well grid w-full grid-cols-3 gap-1 p-1 text-2xs sm:inline-flex sm:w-auto">
              {(
                [
                  ['dark', t('colorDark'), MoonIcon],
                  ['light', t('colorLight'), SunIcon],
                  ['auto', t('colorAuto'), AutoModeIcon],
                ] as [ColorMode, string, typeof MoonIcon][]
              ).map(([mode, label, Icon]) => (
                <button
                  key={mode}
                  type="button"
                  title={mode === 'auto' ? t('colorSystem', { mode: resolvedMode === 'dark' ? t('colorDark') : t('colorLight') }) : label}
                  onClick={() => updateConfig({ colorMode: mode })}
                  className={`inline-flex items-center justify-center gap-1.5 rounded-lg px-2 py-1.5 transition sm:px-2.5 sm:py-1 ${
                    config.colorMode === mode ? 'neu-active font-semibold' : 'lb-text-muted'
                  }`}
                >
                  <Icon className="h-4 w-4 shrink-0" />
                  <span className="truncate">{label}</span>
                </button>
              ))}
            </div>
          </div>

          <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2 lg:grid-cols-3">
            {SURFACE_CARDS.map((card) => {
              const selected = config.surface === card.id;
              return (
                <button
                  key={card.id}
                  type="button"
                  onClick={() => updateConfig({ surface: card.id })}
                  style={{ borderRadius: 'var(--lb-radius-card)' }}
                  className={`flex flex-col items-start gap-1.5 p-3.5 text-left transition ${
                    selected ? 'neu-active' : 'neu-btn'
                  }`}
                >
                  <div className="flex w-full flex-wrap items-baseline justify-between gap-x-2">
                    <span className="text-sm font-semibold">{card.title}</span>
                    <span className="text-2xs lb-text-dim">
                      {card.tagKey ? t(card.tagKey) : card.tag}
                    </span>
                  </div>
                  <p className="lb-text-muted text-xs leading-relaxed">{t(card.subtitleKey)}</p>
                </button>
              );
            })}
          </div>

          <div className="flex flex-wrap items-center gap-2 pt-1">
            <span className="lb-text-muted text-2xs">
              {t('secondaryFinish')}
            </span>
            <div className="flex flex-wrap gap-1.5">
              {OVERLAY_OPTIONS.map((opt) => (
                <button
                  key={opt.id}
                  type="button"
                  onClick={() => updateConfig({ overlay: opt.id })}
                  className={`px-3 py-1.5 text-2xs transition ${
                    config.overlay === opt.id ? 'neu-active font-semibold' : 'neu-btn lb-text-muted'
                  }`}
                >
                  {opt.labelKey ? t(opt.labelKey) : opt.label}
                </button>
              ))}
            </div>
          </div>
        </section>

        {/* 2. My Custom Presets Studio (Full CRUD + Export/Import) */}
        <section className="neu-card space-y-4 p-4 sm:p-5">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <h2 className="lb-section-title">
              {t('myPresetsTitle', { n: preferences.customPresets.length, max: MAX_CUSTOM_PRESETS })}
            </h2>
            <div className="flex items-center gap-2">
              <button
                type="button"
                onClick={openImportDialog}
                className="neu-btn inline-flex items-center gap-1.5 px-3 py-1.5 text-2xs"
              >
                <UploadIcon className="h-4 w-4" />
                {t('importJson')}
              </button>
              <button
                type="button"
                onClick={() => openExportDialog()}
                className="neu-btn inline-flex items-center gap-1.5 px-3 py-1.5 text-2xs"
              >
                <DownloadIcon className="h-4 w-4" />
                {t('exportJson')}
              </button>
            </div>
          </div>

          {/* Create new custom preset form */}
          <form onSubmit={handleCreatePreset} className="grid grid-cols-1 gap-2.5 md:grid-cols-12">
            <input
              value={newName}
              onChange={(e) => setNewName(e.target.value)}
              maxLength={48}
              placeholder={t('newPresetPlaceholder')}
              className="neu-well px-3.5 py-2.5 text-[16px] sm:text-xs md:col-span-4"
            />
            <input
              value={newTagline}
              onChange={(e) => setNewTagline(e.target.value)}
              maxLength={80}
              placeholder={t('newTaglinePlaceholder')}
              className="neu-well px-3.5 py-2.5 text-[16px] sm:text-xs md:col-span-5"
            />
            <button
              type="submit"
              className="neu-btn inline-flex min-h-[40px] pointer-coarse:min-h-[44px] items-center justify-center gap-1.5 px-4 py-2 text-xs font-medium md:col-span-3"
            >
              <PlusIcon className="h-4 w-4" />
              {t('createPreset')}
            </button>
          </form>

          {preferences.customPresets.length === 0 ? (
            <p className="lb-text-dim text-xs">
              {t('noCustomPresets')}
            </p>
          ) : (
            <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2 lg:grid-cols-3">
              {preferences.customPresets.map((preset) => {
                const isActive = activePresetId === preset.id;
                const isEditing = editingId === preset.id;
                return (
                  <div
                    key={preset.id}
                    className={`flex flex-col justify-between gap-3 p-3.5 ${
                      isActive ? 'neu-active' : 'neu-well'
                    }`}
                  >
                    {isEditing ? (
                      <div className="space-y-2">
                        <input
                          value={editName}
                          onChange={(e) => setEditName(e.target.value)}
                          maxLength={48}
                          aria-label={t('editPresetName')}
                          className="neu-well w-full px-2.5 py-1.5 text-[16px] sm:text-xs"
                        />
                        <input
                          value={editTagline}
                          onChange={(e) => setEditTagline(e.target.value)}
                          maxLength={80}
                          aria-label={t('editPresetDescription')}
                          placeholder={t('optionalDescription')}
                          className="neu-well w-full px-2.5 py-1.5 text-[16px] sm:text-xs"
                        />
                        <div className="flex items-center gap-2">
                          <button
                            type="button"
                            onClick={() => saveRename(preset.id)}
                            className="neu-btn-gold inline-flex items-center gap-1 px-2.5 py-1 text-2xs font-semibold"
                          >
                            <CheckIcon className="h-4 w-4" />
                            {tc('save')}
                          </button>
                          <button
                            type="button"
                            onClick={() => setEditingId(null)}
                            className="neu-btn px-2.5 py-1 text-2xs"
                          >
                            {tc('cancel')}
                          </button>
                        </div>
                      </div>
                    ) : (
                      <>
                        <button
                          type="button"
                          onClick={() => applyPreset(preset.id)}
                          className="text-left"
                        >
                          <div className="flex items-center justify-between gap-2">
                            <span className="inline-flex min-w-0 items-center gap-2">
                              <span
                                className="h-3 w-3 shrink-0 rounded-full border border-white/30"
                                style={{ backgroundColor: preset.config.accentHex }}
                              />
                              <span className="truncate text-sm font-semibold">{preset.name}</span>
                            </span>
                            <span className="text-2xs lb-text-muted">
                              {preset.config.surface}
                            </span>
                          </div>
                          {preset.tagline && (
                            <p className="lb-text-muted mt-1 line-clamp-2 text-xs">
                              {preset.tagline}
                            </p>
                          )}
                        </button>

                        <div className="flex items-center justify-between gap-1 border-t border-white/8 pt-2">
                          <div className="flex items-center gap-1">
                            {isActive && (
                              <button
                                type="button"
                                onClick={handleUpdateActiveCustom}
                                title={t('overwriteTitle')}
                                className="neu-btn inline-flex items-center gap-1 px-2 py-1 text-2xs"
                              >
                                <Save className="h-4 w-4 lb-text-dim" />
                                {t('update')}
                              </button>
                            )}
                            <button
                              type="button"
                              onClick={() => startRename(preset.id, preset.name, preset.tagline)}
                              aria-label={t('renameAria', { name: preset.name })}
                              className="neu-btn p-1.5"
                            >
                              <EditIcon className="h-4 w-4" />
                            </button>
                            <button
                              type="button"
                              onClick={() => {
                                const res = duplicatePreset(preset.id);
                                if (res.ok) flash('ok', t('duplicatedAs', { name: res.preset?.name ?? '' }));
                                else flash('err', res.error ?? t('duplicateFailed'));
                              }}
                              aria-label={t('duplicateAria', { name: preset.name })}
                              className="neu-btn p-1.5"
                            >
                              <CopyIcon className="h-4 w-4" />
                            </button>
                            <button
                              type="button"
                              onClick={() => openExportDialog(preset.id)}
                              aria-label={t('exportAria', { name: preset.name })}
                              className="neu-btn p-1.5"
                            >
                              <DownloadIcon className="h-4 w-4" />
                            </button>
                          </div>
                          <button
                            type="button"
                            onClick={() => {
                              deleteCustomPreset(preset.id);
                              flash('ok', t('presetRemoved', { name: preset.name }));
                            }}
                            aria-label={t('deleteAria', { name: preset.name })}
                            className="neu-btn p-1.5 text-[var(--lb-danger)] hover:border-rose-400/50"
                          >
                            <TrashIcon className="h-4 w-4" />
                          </button>
                        </div>
                      </>
                    )}
                  </div>
                );
              })}
            </div>
          )}
        </section>

        <MascotStudio />

        {/* 3. Built-in Curated Presets */}
        <section className="neu-card space-y-3 p-4 sm:p-5">
          <h2 className="lb-section-title">{t('curatedTitle')}</h2>
          <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2 lg:grid-cols-3">
            {BUILT_IN_PRESETS.map((preset) => {
              const selected = activePresetId === preset.id;
              return (
                <div
                  key={preset.id}
                  className={`flex flex-col justify-between gap-2.5 p-3.5 ${
                    selected ? 'neu-active' : 'neu-well'
                  }`}
                >
                  <button
                    type="button"
                    onClick={() => applyPreset(preset.id)}
                    className="text-left"
                  >
                    <div className="flex items-center justify-between gap-2">
                      <span className="inline-flex items-center gap-2">
                        <span
                          className="h-3 w-3 shrink-0 rounded-full border border-white/30"
                          style={{ backgroundColor: preset.config.accentHex }}
                        />
                        <span className="text-sm font-semibold">{preset.name}</span>
                      </span>
                    </div>
                    <p className="lb-text-muted mt-1 text-xs leading-snug">{preset.tagline}</p>
                  </button>
                  <div className="flex items-center justify-between pt-1">
                    <span className="text-2xs lb-text-dim">
                      {preset.config.colorMode === 'light' ? t('colorLight') : preset.config.colorMode === 'dark' ? t('colorDark') : t('colorAuto')}
                    </span>
                    <button
                      type="button"
                      onClick={() => {
                        const res = duplicatePreset(preset.id);
                        if (res.ok) flash('ok', t('forkCreated', { name: res.preset?.name ?? '' }));
                        else flash('err', res.error ?? t('duplicateFailed'));
                      }}
                      className="neu-btn inline-flex items-center gap-1 px-2 py-1 text-2xs"
                    >
                      <CopyIcon className="h-4 w-4" />
                      {t('clone')}
                    </button>
                  </div>
                </div>
              );
            })}
          </div>
        </section>

        {/* 4. Granular Controls: Accent, Optical Sliders, Geometry & Motion */}
        <section className="grid grid-cols-1 gap-4 lg:grid-cols-2">
          {/* Accent & Optical Materials */}
          <div className="neu-card min-w-0 space-y-4 overflow-hidden p-4 sm:p-5">
            <h2 className="lb-section-title">{t('accentTitle')}</h2>

            <div className="space-y-2">
              <div className="flex flex-wrap gap-2">
                {CURATED_ACCENTS.map((sw) => (
                  <button
                    key={sw.hex}
                    type="button"
                    title={sw.name}
                    onClick={() => updateConfig({ accentHex: sw.hex })}
                    className={`flex items-center gap-1.5 px-2.5 py-1.5 text-2xs ${
                      config.accentHex === sw.hex ? 'neu-active font-semibold' : 'neu-btn'
                    }`}
                  >
                    <span
                      className="h-3 w-3 rounded-full border border-white/30"
                      style={{ backgroundColor: sw.hex }}
                    />
                    <span>{sw.name.split(' ')[0]}</span>
                  </button>
                ))}
              </div>
              <div className="flex items-center gap-2 pt-1">
                <input
                  type="color"
                  aria-label={t('pickCustomColor')}
                  value={config.accentHex}
                  onChange={(e) => updateConfig({ accentHex: e.target.value })}
                  className="h-9 w-11 cursor-pointer rounded-lg border border-white/15 bg-transparent"
                />
                <input
                  value={hexDraft}
                  onChange={(e) => {
                    const v = e.target.value;
                    setHexDraft(v);
                    if (/^#[0-9a-f]{6}$/i.test(v.trim())) {
                      updateConfig({ accentHex: v.trim().toLowerCase() });
                    }
                  }}
                  aria-label={t('accentHexAria')}
                  className="neu-well w-32 px-3 py-1.5 text-[16px] sm:text-xs"
                />
              </div>
            </div>

            <div className="space-y-3 pt-1">
              <SliderRow
                label={t('blurIntensity')}
                value={`${config.blurPx} px`}
                min={0}
                max={32}
                step={1}
                numericValue={config.blurPx}
                onChange={(v) => updateConfig({ blurPx: v })}
              />
              <SliderRow
                label={t('glassTranslucency')}
                value={`${Math.round(config.translucency * 100)}%`}
                min={15}
                max={95}
                step={1}
                numericValue={Math.round(config.translucency * 100)}
                onChange={(v) => updateConfig({ translucency: Number((v / 100).toFixed(2)) })}
              />
              <SliderRow
                label={t('neuDepth')}
                value={`${config.neuDepth}%`}
                min={0}
                max={100}
                step={2}
                numericValue={config.neuDepth}
                onChange={(v) => updateConfig({ neuDepth: v })}
              />
              <SliderRow
                label={t('retroScanlines')}
                value={`${config.retroScanlines}%`}
                min={0}
                max={100}
                step={2}
                numericValue={config.retroScanlines}
                onChange={(v) => updateConfig({ retroScanlines: v })}
              />
              <SliderRow
                label={t('analogGrain')}
                value={`${config.retroGrain}%`}
                min={0}
                max={100}
                step={2}
                numericValue={config.retroGrain}
                onChange={(v) => updateConfig({ retroGrain: v })}
              />
            </div>
          </div>

          {/* Geometry, Typography, Motion & Token Saver Auto-LCC */}
          <div className="neu-card min-w-0 space-y-4 overflow-hidden p-4 sm:p-5">
            <h2 className="lb-section-title">{t('geometryTitle')}</h2>

            <SegmentedRow<RadiusScale>
              label={t('borderRadius')}
              value={config.radiusScale}
              options={[
                ['sharp', t('radiusSharp')],
                ['balanced', t('radiusBalanced')],
                ['rounded', t('radiusRounded')],
                ['pill', t('radiusSoftest')],
              ]}
              onChange={(v) => updateConfig({ radiusScale: v })}
            />

            <SegmentedRow<DensityMode>
              label={t('interfaceDensity')}
              value={config.density}
              options={[
                ['compact', t('densityCompact')],
                ['balanced', t('densityBalanced')],
                ['comfortable', t('densityComfortable')],
              ]}
              onChange={(v) => updateConfig({ density: v })}
            />

            <SegmentedRow<FontChoice>
              label={t('fontFamily')}
              value={config.fontFamily}
              options={[
                ['system', 'SF Pro'],
                ['inter', 'Inter'],
                ['mono', 'Mono'],
              ]}
              onChange={(v) => updateConfig({ fontFamily: v })}
            />

            <SliderRow
              label={t('fontScale')}
              value={`${Math.round(config.fontScale * 100)}%`}
              min={90}
              max={115}
              step={1}
              numericValue={Math.round(config.fontScale * 100)}
              onChange={(v) => updateConfig({ fontScale: Number((v / 100).toFixed(2)) })}
            />

            <SegmentedRow<MotionProfile>
              label={t('motionProfile')}
              value={config.motionProfile}
              options={[
                ['cinematic', t('motionCinematic')],
                ['snappy', t('motionSnappy')],
                ['eco', t('motionEco')],
              ]}
              onChange={(v) => updateConfig({ motionProfile: v })}
            />

            <div className="space-y-1">
              <div className="flex items-center justify-between gap-2 text-2xs">
                <span className="lb-text-muted">{t('autoCompact')}</span>
                <span className="lb-text-dim tabular-nums">
                  {preferences.autoOptimizeThresholdChars === 0
                    ? t('manual')
                    : t('aboveChars', { n: preferences.autoOptimizeThresholdChars })}
                </span>
              </div>
              <input
                type="range"
                min={0}
                max={12000}
                step={1500}
                value={preferences.autoOptimizeThresholdChars}
                onChange={(e) => setAutoOptimizeThreshold(Number(e.target.value))}
                className="lb-range w-full"
                style={{ '--lb-range-fill': `${(preferences.autoOptimizeThresholdChars / 12000) * 100}%` } as CSSProperties}
              />
              <p className="lb-text-dim text-2xs">
                {t('autoCompactHelp')}
              </p>
            </div>
          </div>
        </section>
      </div>

      {/* Native <dialog> for Export / Import Custom Presets JSON */}
      <dialog
        ref={jsonDialogRef}
        aria-labelledby="preset-json-dialog-title"
        {...({ closedby: 'any' } as Record<string, string>)}
        className="lb-dialog w-full"
      >
        <div className="neu-panel flex flex-col gap-3 p-5">
          <div className="flex items-center justify-between gap-2">
            <h1 id="preset-json-dialog-title" className="text-base font-bold">
              {jsonDialogMode === 'export'
                ? t('exportDialogTitle')
                : t('importDialogTitle')}
            </h1>
            <button
              type="button"
              onClick={() => jsonDialogRef.current?.close()}
              aria-label={tc('close')}
              className="neu-btn p-1.5"
            >
              <CloseIcon className="h-4 w-4" />
            </button>
          </div>

          <textarea
            value={jsonBuffer}
            onChange={(e) => setJsonBuffer(e.target.value)}
            readOnly={jsonDialogMode === 'export'}
            rows={10}
            placeholder={t('jsonPlaceholder')}
            className="neu-well w-full resize-y p-3 text-[16px] sm:text-xs"
          />

          <div className="flex items-center justify-end gap-2">
            <button
              type="button"
              onClick={() => jsonDialogRef.current?.close()}
              className="neu-btn px-3.5 py-2 text-xs"
            >
              {tc('close')}
            </button>
            {jsonDialogMode === 'export' ? (
              <button
                type="button"
                onClick={() => void copyExported()}
                className="neu-btn-gold inline-flex items-center gap-1.5 px-4 py-2 text-xs font-semibold"
              >
                {copiedJson ? <CheckIcon className="h-4 w-4" /> : <CopyIcon className="h-4 w-4" />}
                {copiedJson ? t('copiedJson') : t('copyJson')}
              </button>
            ) : (
              <button
                type="button"
                onClick={handleImportSubmit}
                className="neu-btn-gold inline-flex items-center gap-1.5 px-4 py-2 text-xs font-semibold"
              >
                <UploadIcon className="h-4 w-4" />
                {t('import')}
              </button>
            )}
          </div>
        </div>
      </dialog>
    </div>
  );
}

function SliderRow({
  label,
  value,
  min,
  max,
  step,
  numericValue,
  onChange,
}: {
  label: string;
  value: string;
  min: number;
  max: number;
  step: number;
  numericValue: number;
  onChange: (v: number) => void;
}) {
  return (
    <label className="block space-y-1">
      <div className="flex items-center justify-between text-2xs">
        <span className="lb-text-muted">{label}</span>
        <span className="lb-text-dim tabular-nums">{value}</span>
      </div>
      <input
        type="range"
        min={min}
        max={max}
        step={step}
        value={numericValue}
        onChange={(e) => onChange(Number(e.target.value))}
        className="lb-range w-full"
        style={{ '--lb-range-fill': `${((numericValue - min) / (max - min)) * 100}%` } as CSSProperties}
      />
    </label>
  );
}

function SegmentedRow<T extends string>({
  label,
  value,
  options,
  onChange,
}: {
  label: string;
  value: T;
  options: [T, string][];
  onChange: (v: T) => void;
}) {
  const colsClass =
    options.length >= 4
      ? 'grid-cols-2 sm:grid-cols-4'
      : options.length === 3
        ? 'grid-cols-3'
        : 'grid-cols-2';
  return (
    <div className="min-w-0 space-y-1.5">
      <span className="lb-text-muted block text-2xs">{label}</span>
      <div className={`neu-well grid gap-1 p-1 ${colsClass}`}>
        {options.map(([optVal, optLabel]) => (
          <button
            key={optVal}
            type="button"
            onClick={() => onChange(optVal)}
            className={`min-w-0 truncate rounded-lg px-2 py-1.5 text-2xs transition ${
              value === optVal ? 'neu-active font-semibold' : 'lb-text-muted'
            }`}
          >
            {optLabel}
          </button>
        ))}
      </div>
    </div>
  );
}

import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from 'react';
import { api } from '../api/client';
import { translate } from '../i18n';
import { followDaemonLang } from '../i18n/daemonLang';
import { themeMsg } from '../i18n/messages/theme';
import { isMacNative, postThemeChanged } from '../native/bridge';
import {
  BUILT_IN_PRESETS,
  DEFAULT_PREFERENCES,
  MAX_CUSTOM_PRESETS,
  contrastInkForHex,
  followDefaultPreset,
  hexToRgbTriplet,
  sanitizeCustomPreset,
  sanitizePreferences,
  sanitizeThemeConfig,
  slugifyPresetId,
  unicodeCharCount,
  unicodeSlice,
  type CustomPreset,
  type ThemeConfig,
  type UiPreferencesPayload,
} from './types';

const PREFS_CACHE_KEY = 'theonebot_prefs_v1';
const LOCAL_THEME_OVERRIDE_KEY = 'theonebot_local_theme_v1';
const DEVICE_COLOR_MODE_KEY = 'theonebot_device_color_mode_v1';
const COLOR_SCHEME_STORAGE_KEY = 'color-scheme';

function migratePresetId(id: string | null): string | null {
  return id === 'one-ring-liquid' ? 'signet-liquid' : id;
}

function readDeviceColorMode(): ThemeConfig['colorMode'] | null {
  try {
    const raw = localStorage.getItem(DEVICE_COLOR_MODE_KEY);
    if (raw === 'light' || raw === 'dark' || raw === 'auto') return raw;
    return null;
  } catch {
    return null;
  }
}

function normalizePrefs(raw: unknown): UiPreferencesPayload {
  const sanitized = sanitizePreferences(raw);
  return {
    ...sanitized,
    ...followDefaultPreset(migratePresetId(sanitized.activePresetId), sanitized.activeConfig),
  };
}

function writeDeviceColorMode(mode: ThemeConfig['colorMode'] | null): void {
  try {
    if (mode) {
      localStorage.setItem(DEVICE_COLOR_MODE_KEY, mode);
    } else {
      localStorage.removeItem(DEVICE_COLOR_MODE_KEY);
    }
  } catch {
    // Ignore storage errors.
  }
}

interface LocalThemeOverride {
  activePresetId: string | null;
  activeConfig: ThemeConfig;
}

function readCachedPrefs(): UiPreferencesPayload {
  try {
    const raw = localStorage.getItem(PREFS_CACHE_KEY);
    if (!raw) return { ...DEFAULT_PREFERENCES };
    return normalizePrefs(JSON.parse(raw));
  } catch {
    return { ...DEFAULT_PREFERENCES };
  }
}

function writeCachedPrefs(prefs: UiPreferencesPayload): void {
  try {
    localStorage.setItem(PREFS_CACHE_KEY, JSON.stringify(prefs));
  } catch {
    // Ignore storage quota issues.
  }
}

function readLocalOverride(): LocalThemeOverride | null {
  try {
    const raw = localStorage.getItem(LOCAL_THEME_OVERRIDE_KEY);
    if (!raw) return null;
    const parsed = JSON.parse(raw) as Record<string, unknown>;
    const activePresetId =
      typeof parsed.activePresetId === 'string' ? migratePresetId(parsed.activePresetId) : null;
    return followDefaultPreset(activePresetId, sanitizeThemeConfig(parsed.activeConfig));
  } catch {
    return null;
  }
}

function writeLocalOverride(override: LocalThemeOverride | null): void {
  try {
    if (override) {
      localStorage.setItem(LOCAL_THEME_OVERRIDE_KEY, JSON.stringify(override));
    } else {
      localStorage.removeItem(LOCAL_THEME_OVERRIDE_KEY);
    }
  } catch {
    // Ignore storage errors.
  }
}

function resolveColorMode(mode: ThemeConfig['colorMode'], systemDark: boolean): 'dark' | 'light' {
  if (mode === 'auto') return systemDark ? 'dark' : 'light';
  return mode;
}

function baseBgHexFor(surface: ThemeConfig['surface'], resolvedMode: 'dark' | 'light'): string {
  if (resolvedMode === 'light') {
    if (surface === 'neumorphism') return '#e6e8ec';
    if (surface === 'retro') return '#efe9dc';
    return '#fcfcfc';
  }
  if (surface === 'retro') return '#0a0d0b';
  if (surface === 'neumorphism') return '#16181d';
  return '#0a0a0c';
}

function applyThemeToDom(config: ThemeConfig, resolvedMode: 'dark' | 'light'): void {
  const root = document.documentElement;
  const nativeMac = isMacNative();
  document.body.classList.toggle('is-macos-native', nativeMac);

  root.dataset.surface = config.surface;
  root.dataset.overlay = config.overlay;
  root.dataset.mode = resolvedMode;
  root.dataset.radius = config.radiusScale;
  root.dataset.density = config.density;
  root.dataset.motion = config.motionProfile;
  root.dataset.font = config.fontFamily;
  root.classList.toggle('dark', resolvedMode === 'dark');

  // Keep <meta name="color-scheme"> synchronized with modern-web-guidance `dark-mode-toggle`.
  const schemeMeta = document.querySelector<HTMLMetaElement>('meta[name="color-scheme"]');
  const metaContent = config.colorMode === 'auto' ? 'light dark' : config.colorMode;
  if (schemeMeta) {
    schemeMeta.content = metaContent;
  }
  try {
    if (config.colorMode === 'auto') {
      localStorage.removeItem(COLOR_SCHEME_STORAGE_KEY);
    } else {
      localStorage.setItem(COLOR_SCHEME_STORAGE_KEY, config.colorMode);
    }
  } catch {
    // Ignore storage errors.
  }

  const rgb = hexToRgbTriplet(config.accentHex);
  const ink = contrastInkForHex(config.accentHex);
  const bgHex = baseBgHexFor(config.surface, resolvedMode);

  root.style.setProperty('--lb-accent', config.accentHex);
  root.style.setProperty('--lb-accent-rgb', rgb);
  root.style.setProperty('--lb-accent-ink', ink);
  root.style.setProperty('--lb-blur', `${config.blurPx}px`);
  root.style.setProperty('--lb-alpha', String(config.translucency));
  root.style.setProperty('--lb-neu-depth', String((config.neuDepth / 100).toFixed(2)));
  root.style.setProperty(
    '--lb-scanline-alpha',
    String(((config.retroScanlines / 100) * 0.12).toFixed(3)),
  );
  root.style.setProperty(
    '--lb-grain-alpha',
    String(((config.retroGrain / 100) * 0.04).toFixed(3)),
  );
  root.style.setProperty('--lb-font-scale', String(config.fontScale));

  const themeColorMeta = document.querySelector<HTMLMetaElement>('meta[name="theme-color"]');
  if (themeColorMeta) {
    themeColorMeta.content = bgHex;
  }

  postThemeChanged({
    surface: config.surface,
    colorMode: config.colorMode,
    resolvedMode,
    translucency: config.translucency,
    bgHex,
  });
}

export interface ThemeContextValue {
  preferences: UiPreferencesPayload;
  config: ThemeConfig;
  activePresetId: string | null;
  resolvedMode: 'dark' | 'light';
  syncing: boolean;
  syncError: string | null;
  updateConfig: (patch: Partial<ThemeConfig>, detachPreset?: boolean) => void;
  setDeviceColorMode: (mode: ThemeConfig['colorMode']) => void;
  applyPreset: (presetId: string) => void;
  setSyncAcrossDevices: (enabled: boolean) => void;
  setAutoOptimizeThreshold: (chars: number) => void;
  createCustomPreset: (name: string, tagline?: string) => { ok: boolean; error?: string; preset?: CustomPreset };
  updateCustomPreset: (presetId: string) => { ok: boolean; error?: string };
  renameCustomPreset: (presetId: string, name: string, tagline?: string) => { ok: boolean; error?: string };
  duplicatePreset: (sourceId: string) => { ok: boolean; error?: string; preset?: CustomPreset };
  deleteCustomPreset: (presetId: string) => void;
  exportPresetsJson: (singleId?: string) => string;
  importPresetsJson: (rawJson: string) => { ok: boolean; imported: number; error?: string };
  resetToDefault: () => void;
}

const ThemeContext = createContext<ThemeContextValue | null>(null);

export function ThemeProvider({ token, children }: { token: string; children: ReactNode }) {
  const [preferences, setPreferences] = useState<UiPreferencesPayload>(() => readCachedPrefs());
  const [localOverride, setLocalOverride] = useState<LocalThemeOverride | null>(() =>
    readLocalOverride(),
  );
  const [deviceColorMode, setDeviceColorModeState] = useState<ThemeConfig['colorMode'] | null>(() =>
    readDeviceColorMode(),
  );
  const [systemDark, setSystemDark] = useState<boolean>(() =>
    typeof window !== 'undefined'
      ? window.matchMedia('(prefers-color-scheme: dark)').matches
      : true,
  );
  const [syncing, setSyncing] = useState(false);
  const [syncError, setSyncError] = useState<string | null>(null);

  const saveTimerRef = useRef<number | null>(null);
  const tokenRef = useRef(token);
  tokenRef.current = token;

  // Watch OS dark/light preference changes for `colorMode === 'auto'`.
  useEffect(() => {
    const mq = window.matchMedia('(prefers-color-scheme: dark)');
    const onChange = (ev: MediaQueryListEvent) => setSystemDark(ev.matches);
    mq.addEventListener('change', onChange);
    return () => mq.removeEventListener('change', onChange);
  }, []);

  // Sync theme across browser tabs via `storage` event.
  useEffect(() => {
    const onStorage = (ev: StorageEvent) => {
      if (ev.key === PREFS_CACHE_KEY && ev.newValue) {
        try {
          setPreferences(normalizePrefs(JSON.parse(ev.newValue)));
        } catch {
          // Ignore malformed external write.
        }
      } else if (ev.key === LOCAL_THEME_OVERRIDE_KEY) {
        setLocalOverride(readLocalOverride());
      } else if (ev.key === DEVICE_COLOR_MODE_KEY) {
        setDeviceColorModeState(readDeviceColorMode());
      }
    };
    window.addEventListener('storage', onStorage);
    return () => window.removeEventListener('storage', onStorage);
  }, []);

  // Load persisted preferences from daemon once authenticated.
  useEffect(() => {
    if (!token) return;
    let alive = true;
    const followLang = () => {
      if (document.visibilityState !== 'visible') return;
      followDaemonLang().catch(() => {
        // Offline: keep this device's language.
      });
    };
    followLang();
    document.addEventListener('visibilitychange', followLang);
    api
      .preferences()
      .then((res) => {
        if (!alive) return;
        const clean = normalizePrefs(res.preferences);
        setPreferences(clean);
        writeCachedPrefs(clean);
        setSyncError(null);
      })
      .catch(() => {
        // Keep cached/default theme seamlessly when offline.
      });
    return () => {
      alive = false;
      document.removeEventListener('visibilitychange', followLang);
    };
  }, [token]);

  const effectivePresetId =
    !preferences.syncThemeAcrossDevices && localOverride
      ? localOverride.activePresetId
      : preferences.activePresetId;

  const baseEffectiveConfig =
    !preferences.syncThemeAcrossDevices && localOverride
      ? localOverride.activeConfig
      : preferences.activeConfig;

  const effectiveConfig = useMemo<ThemeConfig>(
    () =>
      deviceColorMode
        ? { ...baseEffectiveConfig, colorMode: deviceColorMode }
        : baseEffectiveConfig,
    [baseEffectiveConfig, deviceColorMode],
  );

  const resolvedMode = resolveColorMode(effectiveConfig.colorMode, systemDark);

  const setDeviceColorMode = useCallback((mode: ThemeConfig['colorMode']) => {
    setDeviceColorModeState(mode);
    writeDeviceColorMode(mode);
  }, []);

  useEffect(() => {
    applyThemeToDom(effectiveConfig, resolvedMode);
  }, [effectiveConfig, resolvedMode]);

  const persistRemote = useCallback((next: UiPreferencesPayload) => {
    writeCachedPrefs(next);
    if (!tokenRef.current) return;
    if (saveTimerRef.current !== null) {
      window.clearTimeout(saveTimerRef.current);
    }
    saveTimerRef.current = window.setTimeout(() => {
      saveTimerRef.current = null;
      setSyncing(true);
      api
        .savePreferences(next)
        .then(() => {
          setSyncError(null);
        })
        .catch((err) => {
          setSyncError(err instanceof Error ? err.message : translate(themeMsg, 'syncFailed'));
        })
        .finally(() => setSyncing(false));
    }, 320);
  }, []);

  useEffect(() => {
    return () => {
      if (saveTimerRef.current !== null) {
        window.clearTimeout(saveTimerRef.current);
      }
    };
  }, []);

  const commitPreferences = useCallback(
    (updater: (prev: UiPreferencesPayload) => UiPreferencesPayload) => {
      setPreferences((prev) => {
        const next = updater(prev);
        persistRemote(next);
        return next;
      });
    },
    [persistRemote],
  );

  const updateConfig = useCallback(
    (patch: Partial<ThemeConfig>, detachPreset = false) => {
      if (patch.colorMode !== undefined) {
        setDeviceColorModeState(null);
        writeDeviceColorMode(null);
      }
      const nextCfg = sanitizeThemeConfig({ ...effectiveConfig, ...patch });
      // Another surface is another theme: keep the default preset meaning the default.
      if (patch.surface !== undefined && patch.surface !== effectiveConfig.surface) {
        detachPreset = true;
      }
      if (!preferences.syncThemeAcrossDevices) {
        const nextOverride: LocalThemeOverride = {
          activePresetId: detachPreset ? null : effectivePresetId,
          activeConfig: nextCfg,
        };
        setLocalOverride(nextOverride);
        writeLocalOverride(nextOverride);
        return;
      }
      commitPreferences((prev) => ({
        ...prev,
        activePresetId: detachPreset ? null : prev.activePresetId,
        activeConfig: nextCfg,
      }));
    },
    [commitPreferences, effectiveConfig, effectivePresetId, preferences.syncThemeAcrossDevices],
  );

  const applyPreset = useCallback(
    (presetId: string) => {
      const builtIn = BUILT_IN_PRESETS.find((p) => p.id === presetId);
      const custom = preferences.customPresets.find((p) => p.id === presetId);
      const target = builtIn?.config ?? custom?.config;
      if (!target) return;
      setDeviceColorModeState(null);
      writeDeviceColorMode(null);
      const cloned = { ...target };
      if (!preferences.syncThemeAcrossDevices) {
        const nextOverride: LocalThemeOverride = {
          activePresetId: presetId,
          activeConfig: cloned,
        };
        setLocalOverride(nextOverride);
        writeLocalOverride(nextOverride);
        return;
      }
      commitPreferences((prev) => ({
        ...prev,
        activePresetId: presetId,
        activeConfig: cloned,
      }));
    },
    [commitPreferences, preferences.customPresets, preferences.syncThemeAcrossDevices],
  );

  const setSyncAcrossDevices = useCallback(
    (enabled: boolean) => {
      if (!enabled) {
        const snap: LocalThemeOverride = {
          activePresetId: effectivePresetId,
          activeConfig: { ...effectiveConfig },
        };
        setLocalOverride(snap);
        writeLocalOverride(snap);
      } else {
        setLocalOverride(null);
        writeLocalOverride(null);
      }
      commitPreferences((prev) => ({
        ...prev,
        syncThemeAcrossDevices: enabled,
        ...(enabled
          ? { activePresetId: effectivePresetId, activeConfig: { ...effectiveConfig } }
          : {}),
      }));
    },
    [commitPreferences, effectiveConfig, effectivePresetId],
  );

  const setAutoOptimizeThreshold = useCallback(
    (chars: number) => {
      const clean = chars === 0 ? 0 : Math.min(20_000, Math.max(1_500, Math.round(chars)));
      commitPreferences((prev) => ({
        ...prev,
        autoOptimizeThresholdChars: clean,
      }));
    },
    [commitPreferences],
  );

  const createCustomPreset = useCallback(
    (name: string, tagline?: string) => {
      const cleanName = name.trim();
      const nameChars = unicodeCharCount(cleanName);
      if (nameChars === 0 || nameChars > 48) {
        return { ok: false, error: translate(themeMsg, 'nameLength') };
      }
      if (preferences.customPresets.length >= MAX_CUSTOM_PRESETS) {
        return { ok: false, error: translate(themeMsg, 'presetLimit', { max: MAX_CUSTOM_PRESETS }) };
      }
      const preset: CustomPreset = {
        id: slugifyPresetId(cleanName),
        name: cleanName,
        tagline: tagline?.trim() ? unicodeSlice(tagline.trim(), 80) : null,
        config: { ...effectiveConfig },
        updatedAt: Math.floor(Date.now() / 1000),
      };
      commitPreferences((prev) => ({
        ...prev,
        activePresetId: prev.syncThemeAcrossDevices ? preset.id : prev.activePresetId,
        activeConfig: prev.syncThemeAcrossDevices ? { ...preset.config } : prev.activeConfig,
        customPresets: [preset, ...prev.customPresets],
      }));
      if (!preferences.syncThemeAcrossDevices) {
        const nextOverride = { activePresetId: preset.id, activeConfig: { ...preset.config } };
        setLocalOverride(nextOverride);
        writeLocalOverride(nextOverride);
      }
      return { ok: true, preset };
    },
    [commitPreferences, effectiveConfig, preferences.customPresets.length, preferences.syncThemeAcrossDevices],
  );

  const updateCustomPreset = useCallback(
    (presetId: string) => {
      const exists = preferences.customPresets.some((p) => p.id === presetId);
      if (!exists) return { ok: false, error: translate(themeMsg, 'customNotFound') };
      const now = Math.floor(Date.now() / 1000);
      commitPreferences((prev) => ({
        ...prev,
        customPresets: prev.customPresets.map((p) =>
          p.id === presetId ? { ...p, config: { ...effectiveConfig }, updatedAt: now } : p,
        ),
      }));
      return { ok: true };
    },
    [commitPreferences, effectiveConfig, preferences.customPresets],
  );

  const renameCustomPreset = useCallback(
    (presetId: string, name: string, tagline?: string) => {
      const cleanName = name.trim();
      const nameChars = unicodeCharCount(cleanName);
      if (nameChars === 0 || nameChars > 48) {
        return { ok: false, error: translate(themeMsg, 'nameLength') };
      }
      const now = Math.floor(Date.now() / 1000);
      commitPreferences((prev) => ({
        ...prev,
        customPresets: prev.customPresets.map((p) =>
          p.id === presetId
            ? {
                ...p,
                name: cleanName,
                tagline: tagline?.trim() ? unicodeSlice(tagline.trim(), 80) : null,
                updatedAt: now,
              }
            : p,
        ),
      }));
      return { ok: true };
    },
    [commitPreferences],
  );

  const duplicatePreset = useCallback(
    (sourceId: string) => {
      if (preferences.customPresets.length >= MAX_CUSTOM_PRESETS) {
        return { ok: false, error: translate(themeMsg, 'presetLimit', { max: MAX_CUSTOM_PRESETS }) };
      }
      const builtIn = BUILT_IN_PRESETS.find((p) => p.id === sourceId);
      const custom = preferences.customPresets.find((p) => p.id === sourceId);
      const src = builtIn ?? custom;
      if (!src) return { ok: false, error: translate(themeMsg, 'sourceNotFound') };
      const copyName = unicodeSlice(`${src.name} Custom`, 48);
      const preset: CustomPreset = {
        id: slugifyPresetId(copyName),
        name: copyName,
        tagline: src.tagline ?? null,
        config: { ...src.config },
        updatedAt: Math.floor(Date.now() / 1000),
      };
      commitPreferences((prev) => ({
        ...prev,
        activePresetId: prev.syncThemeAcrossDevices ? preset.id : prev.activePresetId,
        activeConfig: prev.syncThemeAcrossDevices ? { ...preset.config } : prev.activeConfig,
        customPresets: [preset, ...prev.customPresets],
      }));
      if (!preferences.syncThemeAcrossDevices) {
        const nextOverride = { activePresetId: preset.id, activeConfig: { ...preset.config } };
        setLocalOverride(nextOverride);
        writeLocalOverride(nextOverride);
      }
      return { ok: true, preset };
    },
    [commitPreferences, preferences.customPresets, preferences.syncThemeAcrossDevices],
  );

  const deleteCustomPreset = useCallback(
    (presetId: string) => {
      commitPreferences((prev) => ({
        ...prev,
        activePresetId: prev.activePresetId === presetId ? null : prev.activePresetId,
        customPresets: prev.customPresets.filter((p) => p.id !== presetId),
      }));
      if (localOverride?.activePresetId === presetId) {
        const nextOverride = { ...localOverride, activePresetId: null };
        setLocalOverride(nextOverride);
        writeLocalOverride(nextOverride);
      }
    },
    [commitPreferences, localOverride],
  );

  const exportPresetsJson = useCallback(
    (singleId?: string) => {
      if (singleId) {
        const found = preferences.customPresets.find((p) => p.id === singleId);
        if (found) {
          return JSON.stringify({ theonebotPresets: [found] }, null, 2);
        }
      }
      return JSON.stringify(
        {
          theonebotPresets: preferences.customPresets,
          activeConfig: effectiveConfig,
        },
        null,
        2,
      );
    },
    [effectiveConfig, preferences.customPresets],
  );

  const importPresetsJson = useCallback(
    (rawJson: string) => {
      try {
        const parsed = JSON.parse(rawJson) as Record<string, unknown>;
        const list = Array.isArray(parsed.theonebotPresets)
          ? parsed.theonebotPresets
          : Array.isArray(parsed)
            ? parsed
            : parsed.id && parsed.name
              ? [parsed]
              : [];
        if (list.length === 0) {
          return { ok: false, imported: 0, error: translate(themeMsg, 'noValidPresets') };
        }
        const existingIds = new Set(preferences.customPresets.map((p) => p.id));
        const incoming: CustomPreset[] = [];
        for (const rawItem of list) {
          if (preferences.customPresets.length + incoming.length >= MAX_CUSTOM_PRESETS) break;
          const clean = sanitizeCustomPreset(rawItem);
          if (!clean) continue;
          const uniqueId = existingIds.has(clean.id) ? slugifyPresetId(clean.name) : clean.id;
          existingIds.add(uniqueId);
          incoming.push({ ...clean, id: uniqueId });
        }
        if (incoming.length === 0) {
          return { ok: false, imported: 0, error: translate(themeMsg, 'invalidOrLimit') };
        }
        commitPreferences((prev) => ({
          ...prev,
          customPresets: [...incoming, ...prev.customPresets].slice(0, MAX_CUSTOM_PRESETS),
        }));
        return { ok: true, imported: incoming.length };
      } catch {
        return { ok: false, imported: 0, error: translate(themeMsg, 'invalidJson') };
      }
    },
    [commitPreferences, preferences.customPresets],
  );

  const resetToDefault = useCallback(() => {
    applyPreset(BUILT_IN_PRESETS[0].id);
  }, [applyPreset]);

  const value = useMemo<ThemeContextValue>(
    () => ({
      preferences,
      config: effectiveConfig,
      activePresetId: effectivePresetId,
      resolvedMode,
      syncing,
      syncError,
      updateConfig,
      setDeviceColorMode,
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
    }),
    [
      preferences,
      effectiveConfig,
      effectivePresetId,
      resolvedMode,
      syncing,
      syncError,
      updateConfig,
      setDeviceColorMode,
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
    ],
  );

  return <ThemeContext.Provider value={value}>{children}</ThemeContext.Provider>;
}

export function useTheme(): ThemeContextValue {
  const ctx = useContext(ThemeContext);
  if (!ctx) {
    throw new Error('useTheme must be used inside ThemeProvider');
  }
  return ctx;
}

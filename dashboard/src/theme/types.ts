import { translate } from '../i18n';
import { themeMsg } from '../i18n/messages/theme';

export type SurfaceEngine = 'studio' | 'liquid-glass' | 'glassmorphism' | 'neumorphism' | 'retro';
export type OverlayEngine = 'none' | Exclude<SurfaceEngine, 'studio'>;
export type ColorMode = 'dark' | 'light' | 'auto';
export type RadiusScale = 'sharp' | 'balanced' | 'rounded' | 'pill';
export type DensityMode = 'compact' | 'balanced' | 'comfortable';
export type FontChoice = 'system' | 'inter' | 'mono';
export type MotionProfile = 'cinematic' | 'snappy' | 'eco';

export interface ThemeConfig {
  surface: SurfaceEngine;
  overlay: OverlayEngine;
  colorMode: ColorMode;
  accentHex: string;
  blurPx: number;
  translucency: number;
  neuDepth: number;
  retroScanlines: number;
  retroGrain: number;
  radiusScale: RadiusScale;
  density: DensityMode;
  fontFamily: FontChoice;
  fontScale: number;
  motionProfile: MotionProfile;
}

export interface CustomPreset {
  id: string;
  name: string;
  tagline?: string | null;
  config: ThemeConfig;
  updatedAt: number;
}

export interface BuiltInPreset {
  id: string;
  name: string;
  tagline: string;
  badge: string;
  config: ThemeConfig;
}

export interface UiPreferencesPayload {
  version: number;
  activePresetId: string | null;
  activeConfig: ThemeConfig;
  customPresets: CustomPreset[];
  syncThemeAcrossDevices: boolean;
  autoOptimizeThresholdChars: number;
}

export const PREFERENCES_SCHEMA_VERSION = 1;
export const MAX_CUSTOM_PRESETS = 32;

export const CURATED_ACCENTS: { name: string; hex: string }[] = [
  { name: 'Signet Gold', hex: '#e6a83e' },
  { name: 'Ember Forge', hex: '#f06a28' },
  { name: 'Phosphor Mint', hex: '#34d399' },
  { name: 'Tahoe Sky', hex: '#0ea5e9' },
  { name: 'Cyber Cyan', hex: '#22d3ee' },
  { name: 'Amber CRT', hex: '#f59e0b' },
  { name: 'Braun Signal', hex: '#ea580c' },
  { name: 'Crimson Forge', hex: '#f43f5e' },
];

export const BUILT_IN_PRESETS: BuiltInPreset[] = [
  {
    id: 'signet-liquid',
    name: 'Signet Obsidian',
    get tagline() {
      return translate(themeMsg, 'tagSignet');
    },
    badge: 'Studio',
    config: {
      surface: 'studio',
      overlay: 'none',
      colorMode: 'dark',
      accentHex: '#e6a83e',
      blurPx: 0,
      translucency: 0.95,
      neuDepth: 40,
      retroScanlines: 0,
      retroGrain: 0,
      radiusScale: 'balanced',
      density: 'balanced',
      fontFamily: 'system',
      fontScale: 1.0,
      motionProfile: 'snappy',
    },
  },
  {
    id: 'tahoe-clear',
    name: 'Tahoe Clear',
    get tagline() {
      return translate(themeMsg, 'tagTahoeClear');
    },
    badge: 'Liquid Light',
    config: {
      surface: 'liquid-glass',
      overlay: 'none',
      colorMode: 'light',
      accentHex: '#0ea5e9',
      blurPx: 24,
      translucency: 0.56,
      neuDepth: 48,
      retroScanlines: 0,
      retroGrain: 8,
      radiusScale: 'pill',
      density: 'balanced',
      fontFamily: 'system',
      fontScale: 1.0,
      motionProfile: 'cinematic',
    },
  },
  {
    id: 'obsidian-frost',
    name: 'Obsidian Frost',
    get tagline() {
      return translate(themeMsg, 'tagObsidianFrost');
    },
    badge: 'Glass',
    config: {
      surface: 'glassmorphism',
      overlay: 'none',
      colorMode: 'dark',
      accentHex: '#f0c46c',
      blurPx: 18,
      translucency: 0.72,
      neuDepth: 40,
      retroScanlines: 0,
      retroGrain: 14,
      radiusScale: 'balanced',
      density: 'balanced',
      fontFamily: 'inter',
      fontScale: 1.0,
      motionProfile: 'snappy',
    },
  },
  {
    id: 'tactile-obsidian',
    name: 'Tactile Obsidian',
    get tagline() {
      return translate(themeMsg, 'tagTactileObsidian');
    },
    badge: 'Neumorphic',
    config: {
      surface: 'neumorphism',
      overlay: 'none',
      colorMode: 'dark',
      accentHex: '#eab34d',
      blurPx: 8,
      translucency: 0.92,
      neuDepth: 78,
      retroScanlines: 0,
      retroGrain: 26,
      radiusScale: 'rounded',
      density: 'balanced',
      fontFamily: 'system',
      fontScale: 1.0,
      motionProfile: 'snappy',
    },
  },
  {
    id: 'braun-ceramic',
    name: 'Braun Ceramic',
    get tagline() {
      return translate(themeMsg, 'tagBraunCeramic');
    },
    badge: 'Neu Light',
    config: {
      surface: 'neumorphism',
      overlay: 'none',
      colorMode: 'light',
      accentHex: '#ea580c',
      blurPx: 6,
      translucency: 0.94,
      neuDepth: 74,
      retroScanlines: 0,
      retroGrain: 12,
      radiusScale: 'balanced',
      density: 'comfortable',
      fontFamily: 'inter',
      fontScale: 1.0,
      motionProfile: 'snappy',
    },
  },
  {
    id: 'amber-crt-84',
    name: 'Amber CRT 84',
    get tagline() {
      return translate(themeMsg, 'tagAmberCrt');
    },
    badge: 'Retro CRT',
    config: {
      surface: 'retro',
      overlay: 'none',
      colorMode: 'dark',
      accentHex: '#f59e0b',
      blurPx: 4,
      translucency: 0.95,
      neuDepth: 35,
      retroScanlines: 42,
      retroGrain: 48,
      radiusScale: 'sharp',
      density: 'compact',
      fontFamily: 'mono',
      fontScale: 0.98,
      motionProfile: 'snappy',
    },
  },
  {
    id: 'matrix-phosphor',
    name: 'Matrix Phosphor',
    get tagline() {
      return translate(themeMsg, 'tagMatrixPhosphor');
    },
    badge: 'Retro P31',
    config: {
      surface: 'retro',
      overlay: 'none',
      colorMode: 'dark',
      accentHex: '#34d399',
      blurPx: 4,
      translucency: 0.95,
      neuDepth: 35,
      retroScanlines: 36,
      retroGrain: 42,
      radiusScale: 'sharp',
      density: 'compact',
      fontFamily: 'mono',
      fontScale: 0.98,
      motionProfile: 'snappy',
    },
  },
  {
    id: 'cyber-glass',
    name: 'Cyber Glass',
    get tagline() {
      return translate(themeMsg, 'tagCyberGlass');
    },
    badge: 'Mix & Match',
    config: {
      surface: 'retro',
      overlay: 'liquid-glass',
      colorMode: 'dark',
      accentHex: '#22d3ee',
      blurPx: 20,
      translucency: 0.66,
      neuDepth: 45,
      retroScanlines: 22,
      retroGrain: 26,
      radiusScale: 'balanced',
      density: 'balanced',
      fontFamily: 'mono',
      fontScale: 1.0,
      motionProfile: 'cinematic',
    },
  },
];

export const DEFAULT_THEME_CONFIG: ThemeConfig = { ...BUILT_IN_PRESETS[0].config };

export const DEFAULT_PREFERENCES: UiPreferencesPayload = {
  version: PREFERENCES_SCHEMA_VERSION,
  activePresetId: BUILT_IN_PRESETS[0].id,
  activeConfig: { ...DEFAULT_THEME_CONFIG },
  customPresets: [],
  syncThemeAcrossDevices: true,
  autoOptimizeThresholdChars: 0,
};

const VALID_SURFACES = new Set<SurfaceEngine>([
  'studio',
  'liquid-glass',
  'glassmorphism',
  'neumorphism',
  'retro',
]);
const VALID_OVERLAYS = new Set<OverlayEngine>([
  'none',
  'liquid-glass',
  'glassmorphism',
  'neumorphism',
  'retro',
]);
const VALID_MODES = new Set<ColorMode>(['dark', 'light', 'auto']);
const VALID_RADII = new Set<RadiusScale>(['sharp', 'balanced', 'rounded', 'pill']);
const VALID_DENSITIES = new Set<DensityMode>(['compact', 'balanced', 'comfortable']);
const VALID_FONTS = new Set<FontChoice>(['system', 'inter', 'mono']);
const VALID_MOTIONS = new Set<MotionProfile>(['cinematic', 'snappy', 'eco']);
const HEX_RE = /^#[0-9a-f]{6}$/i;
const ID_RE = /^[a-zA-Z0-9_-]{1,48}$/;

function clampNum(v: unknown, fallback: number, min: number, max: number): number {
  if (typeof v !== 'number' || !Number.isFinite(v)) return fallback;
  return Math.min(max, Math.max(min, v));
}

export function sanitizeHex(raw: unknown, fallback = '#e6a83e'): string {
  if (typeof raw !== 'string') return fallback;
  const trimmed = raw.trim().toLowerCase();
  return HEX_RE.test(trimmed) ? trimmed : fallback;
}

export function sanitizeThemeConfig(raw: unknown): ThemeConfig {
  const obj = raw && typeof raw === 'object' ? (raw as Record<string, unknown>) : {};
  const d = DEFAULT_THEME_CONFIG;
  return {
    surface: VALID_SURFACES.has(obj.surface as SurfaceEngine)
      ? (obj.surface as SurfaceEngine)
      : d.surface,
    overlay: VALID_OVERLAYS.has(obj.overlay as OverlayEngine)
      ? (obj.overlay as OverlayEngine)
      : d.overlay,
    colorMode: VALID_MODES.has(obj.colorMode as ColorMode)
      ? (obj.colorMode as ColorMode)
      : d.colorMode,
    accentHex: sanitizeHex(obj.accentHex, d.accentHex),
    blurPx: Math.round(clampNum(obj.blurPx, d.blurPx, 0, 32)),
    translucency: Number(clampNum(obj.translucency, d.translucency, 0.15, 0.95).toFixed(2)),
    neuDepth: Math.round(clampNum(obj.neuDepth, d.neuDepth, 0, 100)),
    retroScanlines: Math.round(clampNum(obj.retroScanlines, d.retroScanlines, 0, 100)),
    retroGrain: Math.round(clampNum(obj.retroGrain, d.retroGrain, 0, 100)),
    radiusScale: VALID_RADII.has(obj.radiusScale as RadiusScale)
      ? (obj.radiusScale as RadiusScale)
      : d.radiusScale,
    density: VALID_DENSITIES.has(obj.density as DensityMode)
      ? (obj.density as DensityMode)
      : d.density,
    fontFamily: VALID_FONTS.has(obj.fontFamily as FontChoice)
      ? (obj.fontFamily as FontChoice)
      : d.fontFamily,
    fontScale: Number(clampNum(obj.fontScale, d.fontScale, 0.9, 1.15).toFixed(2)),
    motionProfile: VALID_MOTIONS.has(obj.motionProfile as MotionProfile)
      ? (obj.motionProfile as MotionProfile)
      : d.motionProfile,
  };
}

type DefaultLook = Omit<
  ThemeConfig,
  'colorMode' | 'accentHex' | 'density' | 'fontFamily' | 'fontScale'
>;

const GLASS_LOOK = {
  surface: 'liquid-glass',
  overlay: 'none',
  retroScanlines: 0,
  radiusScale: 'rounded',
  motionProfile: 'cinematic',
} as const;

/** Every look that shipped as the default while it was brown smoked glass with grain. */
const OLD_DEFAULT_LOOKS: DefaultLook[] = [
  { ...GLASS_LOOK, blurPx: 24, translucency: 0.72, neuDepth: 54, retroGrain: 14 },
  { ...GLASS_LOOK, blurPx: 22, translucency: 0.62, neuDepth: 58, retroGrain: 18 },
  { ...GLASS_LOOK, blurPx: 20, translucency: 0.62, neuDepth: 58, retroGrain: 24 },
];
const OLD_DEFAULT_ACCENTS = new Set(['#e6a83e', '#eab34d']);

/**
 * Preferences saved while the default was glass follow it to the matte one, keeping what
 * the owner chose (light or dark, accent, density, font). Older versions left the preset
 * id in place when someone tuned the look by hand, so only a look that shipped as the
 * default moves; any other stays as it is and stops being called the default.
 */
export function followDefaultPreset(
  presetId: string | null,
  config: ThemeConfig,
): { activePresetId: string | null; activeConfig: ThemeConfig } {
  const preset = BUILT_IN_PRESETS[0];
  if (presetId !== preset.id || config.surface === preset.config.surface) {
    return { activePresetId: presetId, activeConfig: config };
  }
  const shipped = OLD_DEFAULT_LOOKS.some((look) =>
    (Object.keys(look) as (keyof DefaultLook)[]).every((key) => config[key] === look[key]),
  );
  if (!shipped) return { activePresetId: null, activeConfig: config };
  return {
    activePresetId: presetId,
    activeConfig: {
      ...preset.config,
      colorMode: config.colorMode,
      accentHex: OLD_DEFAULT_ACCENTS.has(config.accentHex)
        ? preset.config.accentHex
        : config.accentHex,
      density: config.density,
      fontFamily: config.fontFamily,
      fontScale: config.fontScale,
    },
  };
}

/** Counts Unicode scalar values to match Rust `.chars().count()`. */
export function unicodeCharCount(str: string): number {
  return Array.from(str).length;
}

export function unicodeSlice(str: string, maxChars: number): string {
  return Array.from(str).slice(0, maxChars).join('');
}

export function sanitizeCustomPreset(raw: unknown): CustomPreset | null {
  if (!raw || typeof raw !== 'object') return null;
  const obj = raw as Record<string, unknown>;
  const id = typeof obj.id === 'string' ? obj.id.trim() : '';
  const name = typeof obj.name === 'string' ? obj.name.trim() : '';
  const nameCount = unicodeCharCount(name);
  if (!ID_RE.test(id) || nameCount === 0 || nameCount > 48) return null;
  const tagline =
    typeof obj.tagline === 'string' && obj.tagline.trim().length > 0
      ? unicodeSlice(obj.tagline.trim(), 80)
      : null;
  const updatedAt =
    typeof obj.updatedAt === 'number' && Number.isFinite(obj.updatedAt) && obj.updatedAt > 0
      ? Math.floor(obj.updatedAt)
      : Math.floor(Date.now() / 1000);
  return {
    id,
    name,
    tagline,
    config: sanitizeThemeConfig(obj.config),
    updatedAt,
  };
}

export function sanitizePreferences(raw: unknown): UiPreferencesPayload {
  if (!raw || typeof raw !== 'object') return { ...DEFAULT_PREFERENCES };
  const obj = raw as Record<string, unknown>;
  const seen = new Set<string>();
  const customPresets: CustomPreset[] = [];
  if (Array.isArray(obj.customPresets)) {
    for (const item of obj.customPresets) {
      if (customPresets.length >= MAX_CUSTOM_PRESETS) break;
      const p = sanitizeCustomPreset(item);
      if (p && !seen.has(p.id)) {
        seen.add(p.id);
        customPresets.push(p);
      }
    }
  }
  const activePresetId =
    typeof obj.activePresetId === 'string' && ID_RE.test(obj.activePresetId.trim())
      ? obj.activePresetId.trim()
      : null;
  const rawThresh =
    typeof obj.autoOptimizeThresholdChars === 'number' &&
    Number.isFinite(obj.autoOptimizeThresholdChars)
      ? Math.round(obj.autoOptimizeThresholdChars)
      : 0;
  const autoOptimizeThresholdChars =
    rawThresh === 0 ? 0 : Math.min(20_000, Math.max(1_500, rawThresh));

  return {
    version: PREFERENCES_SCHEMA_VERSION,
    activePresetId,
    activeConfig: sanitizeThemeConfig(obj.activeConfig),
    customPresets,
    syncThemeAcrossDevices:
      typeof obj.syncThemeAcrossDevices === 'boolean' ? obj.syncThemeAcrossDevices : true,
    autoOptimizeThresholdChars,
  };
}

export function slugifyPresetId(name: string): string {
  const base = name
    .normalize('NFD')
    .replace(/[\u0300-\u036f]/g, '')
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-+|-+$/g, '')
    .slice(0, 32);
  const suffix = Math.random().toString(36).slice(2, 6);
  return `${base || 'preset'}-${suffix}`;
}

export function hexToRgbTriplet(hex: string): string {
  const clean = sanitizeHex(hex).slice(1);
  const r = parseInt(clean.slice(0, 2), 16);
  const g = parseInt(clean.slice(2, 4), 16);
  const b = parseInt(clean.slice(4, 6), 16);
  return `${r}, ${g}, ${b}`;
}

/** Picks dark or light ink over a solid accent button for WCAG contrast. */
export function contrastInkForHex(hex: string): string {
  const clean = sanitizeHex(hex).slice(1);
  const r = parseInt(clean.slice(0, 2), 16) / 255;
  const g = parseInt(clean.slice(2, 4), 16) / 255;
  const b = parseInt(clean.slice(4, 6), 16) / 255;
  const toLin = (c: number) => (c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4);
  const lum = 0.2126 * toLin(r) + 0.7152 * toLin(g) + 0.0722 * toLin(b);
  return lum > 0.36 ? '#111114' : '#f8fafc';
}

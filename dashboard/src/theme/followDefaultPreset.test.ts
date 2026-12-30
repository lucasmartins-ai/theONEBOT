import { describe, expect, test } from 'bun:test';
import { BUILT_IN_PRESETS, followDefaultPreset, sanitizeThemeConfig } from './types';

const DEFAULT = BUILT_IN_PRESETS[0];
/** The looks that shipped as the default, written out: they must not follow the current one. */
const glass = (blurPx: number, translucency: number, neuDepth: number, retroGrain: number, accentHex: string) =>
  sanitizeThemeConfig({
    surface: 'liquid-glass',
    overlay: 'none',
    colorMode: 'dark',
    accentHex,
    blurPx,
    translucency,
    neuDepth,
    retroScanlines: 0,
    retroGrain,
    radiusScale: 'rounded',
    density: 'balanced',
    fontFamily: 'system',
    fontScale: 1,
    motionProfile: 'cinematic',
  });
const shipped = [
  glass(24, 0.72, 54, 14, '#e6a83e'),
  glass(22, 0.62, 58, 18, '#eab34d'),
  glass(20, 0.62, 58, 24, '#eab34d'),
];

describe('a theme saved before the default became matte', () => {
  test('follows the default, without grain or blur, from every look that shipped', () => {
    for (const old of shipped) {
      const next = followDefaultPreset(DEFAULT.id, old);
      expect(next.activePresetId).toBe(DEFAULT.id);
      expect(next.activeConfig).toMatchObject({
        surface: 'studio',
        retroGrain: 0,
        blurPx: 0,
        accentHex: DEFAULT.config.accentHex,
      });
    }
  });

  test('keeps light mode, accent, density and text size', () => {
    const own = { colorMode: 'light', accentHex: '#3b82f6', density: 'compact', fontScale: 1.1 } as const;
    const next = followDefaultPreset(DEFAULT.id, { ...shipped[2], ...own });
    expect(next.activeConfig).toMatchObject({ ...own, surface: 'studio' });
  });

  test('is left alone when the look was tuned by hand under the default name', () => {
    for (const tuned of [
      { ...shipped[0], blurPx: 10 },
      { ...shipped[1], surface: 'neumorphism' as const },
      { ...shipped[2], retroGrain: 60 },
    ]) {
      const next = followDefaultPreset(DEFAULT.id, tuned);
      expect(next.activeConfig).toBe(tuned);
      expect(next.activePresetId).toBeNull();
    }
  });

  test('is left alone when it is another preset, none, or already the new default', () => {
    expect(followDefaultPreset(null, shipped[0])).toEqual({ activePresetId: null, activeConfig: shipped[0] });
    const other = BUILT_IN_PRESETS[1];
    expect(followDefaultPreset(other.id, shipped[0]).activeConfig).toBe(shipped[0]);
    expect(followDefaultPreset(DEFAULT.id, DEFAULT.config)).toEqual({
      activePresetId: DEFAULT.id,
      activeConfig: DEFAULT.config,
    });
  });
});

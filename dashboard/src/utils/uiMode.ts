import { isMacNative } from '../native/bridge';

export type UiMode = 'simple' | 'advanced';

const UI_MODE_KEY = 'theonebot_ui_mode_v1';

function parseMode(raw: string | null): UiMode | null {
  if (!raw) return null;
  const v = raw.trim().toLowerCase();
  if (
    v === 'simple' ||
    v === 'simples' ||
    v === 'companion' ||
    v === 'companheiro'
  ) {
    return 'simple';
  }
  if (v === 'advanced' || v === 'dev' || v === 'pro') return 'advanced';
  return null;
}

/**
 * Resolves the initial per-device interface mode:
 * 1. Explicit URL parameter (`?mode=simple|dev` or `#...&mode=simple|dev`) — persisted and stripped.
 * 2. Stored per-device preference in `localStorage` (intentionally NOT synced across devices
 *    so a desktop can stay Advanced while a phone stays Simple).
 * 3. Smart default: mobile viewports (< 768px, non-macOS-native) default to Simple;
 *    macOS native app and desktop browsers default to Advanced (Dev).
 */
export function bootstrapUiMode(): UiMode {
  try {
    const searchParams = new URLSearchParams(window.location.search);
    const hashRaw = window.location.hash.replace(/^#/, '');
    const hashParams = new URLSearchParams(hashRaw);

    const fromQuery = parseMode(searchParams.get('mode'));
    const fromHash = parseMode(hashParams.get('mode'));
    const explicit = fromQuery ?? fromHash;

    if (explicit) {
      saveUiMode(explicit);
      if (fromQuery) searchParams.delete('mode');
      if (fromHash) hashParams.delete('mode');
      const nextSearch = searchParams.toString();
      const nextHash = hashParams.toString();
      const nextUrl = `${window.location.pathname}${nextSearch ? `?${nextSearch}` : ''}${nextHash ? `#${nextHash}` : ''}`;
      window.history.replaceState({}, '', nextUrl);
      return explicit;
    }

    const stored = parseMode(localStorage.getItem(UI_MODE_KEY));
    if (stored) return stored;
  } catch {
    // Ignore storage / URL errors in restricted browsers.
  }

  if (typeof window !== 'undefined' && !isMacNative() && window.innerWidth < 768) {
    return 'simple';
  }
  return 'advanced';
}

export function saveUiMode(mode: UiMode): void {
  try {
    localStorage.setItem(UI_MODE_KEY, mode);
  } catch {
    // Ignore storage quota errors.
  }
}

export function buildSimpleModeUrl(): string {
  try {
    const u = new URL(window.location.origin + window.location.pathname);
    u.searchParams.set('mode', 'simple');
    return u.toString();
  } catch {
    return '?mode=simple';
  }
}

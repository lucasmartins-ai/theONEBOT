/**
 * Minimal i18n: English first, pt-BR as an option. No dependency.
 *
 * Each area keeps its strings in `./messages/<area>.ts` via `defineMessages`, which
 * makes the compiler reject a key that exists in one language and not the other.
 * Components read them with `useT(messages)`; code outside React uses `translate`.
 * The choice is cached on the device and applied live (`setLang`); the daemon keeps the
 * owner's choice for every device and for WhatsApp (`./daemonLang.ts`).
 */
import { useCallback, useSyncExternalStore } from 'react';

export type Lang = 'en' | 'pt';

export const LANGS: readonly { id: Lang; tag: string; label: string; short: string }[] = [
  { id: 'en', tag: 'en', label: 'English', short: 'EN' },
  { id: 'pt', tag: 'pt-BR', label: 'Português (Brasil)', short: 'PT' },
];

const STORAGE_KEY = 'theonebot.lang';

export type Vars = Record<string, string | number>;
/** A message is a string with `{name}` placeholders, or a function for plurals and grammar. */
export type Msg = string | ((v: Vars) => string);
export type Messages<K extends string> = { en: Record<K, Msg>; pt: Record<K, Msg> };

/** Both languages must carry exactly the same keys; the compiler checks it. */
export function defineMessages<K extends string>(m: Messages<K>): Messages<K> {
  return m;
}

function readStored(): Lang | null {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (raw === 'pt' || raw === 'en') return raw;
  } catch {
    // Storage blocked: fall back to the default.
  }
  return null;
}

export function hasStoredLang(): boolean {
  return readStored() !== null;
}

let current: Lang = readStored() ?? 'en';
const listeners = new Set<() => void>();

function applyToDocument(lang: Lang): void {
  if (typeof document === 'undefined') return;
  document.documentElement.lang = langTag(lang);
}

applyToDocument(current);

export function getLang(): Lang {
  return current;
}

export function langTag(lang: Lang = current): string {
  return lang === 'pt' ? 'pt-BR' : 'en';
}

/** BCP 47 locale for dates and numbers (`toLocaleString`, `localeCompare`). */
export function getLocale(lang: Lang = current): string {
  return lang === 'pt' ? 'pt-BR' : 'en-US';
}

/** Applies a language on this device only; a pick by the owner goes through `chooseLang`. */
export function setLang(lang: Lang): void {
  if (lang === current) return;
  current = lang;
  try {
    localStorage.setItem(STORAGE_KEY, lang);
  } catch {
    // Not persisted, but still applied for this page.
  }
  applyToDocument(lang);
  listeners.forEach((fn) => fn());
}

function subscribe(fn: () => void): () => void {
  listeners.add(fn);
  return () => listeners.delete(fn);
}

/** Current language; re-renders the caller when it changes. */
export function useLang(): Lang {
  return useSyncExternalStore(subscribe, getLang, getLang);
}

function format(msg: Msg, vars?: Vars): string {
  if (typeof msg === 'function') return msg(vars ?? {});
  if (!vars) return msg;
  return msg.replace(/\{(\w+)\}/g, (whole, name: string) => (name in vars ? String(vars[name]) : whole));
}

/** Look up outside React. A component that shows the result must also call `useLang()`. */
export function translate<K extends string>(m: Messages<K>, key: K, vars?: Vars, lang: Lang = current): string {
  return format(m[lang][key] ?? m.en[key], vars);
}

export type TFn<K extends string> = (key: K, vars?: Vars) => string;

/** `const t = useT(messages); t('save')` — re-renders on language change. */
export function useT<K extends string>(m: Messages<K>): TFn<K> {
  const lang = useLang();
  return useCallback((key: K, vars?: Vars) => translate(m, key, vars, lang), [m, lang]);
}

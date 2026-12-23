/**
 * One language for the owner: what is picked here is also what the daemon uses
 * for WhatsApp, the feed and notifications (`/api/v1/language`).
 */
import { api } from '../api/client';
import { getLang, hasStoredLang, setLang, type Lang } from '.';

/** The pick made on this device (`pt:<ms>`), kept until the daemon confirms it. Shared by its tabs. */
const UNSAVED_KEY = 'theonebot.lang.unsaved';
/** After this, a pick made on another device may be newer: the daemon's choice wins. */
const RESEND_MS = 10 * 60_000;

/** Grows with each pick and each read, so a late answer is dropped. */
let turn = 0;
let queue: Promise<void> = Promise.resolve();

function readUnsaved(): string | null {
  try {
    return localStorage.getItem(UNSAVED_KEY);
  } catch {
    return null;
  }
}

function writeUnsaved(mark: string | null): void {
  try {
    if (mark) localStorage.setItem(UNSAVED_KEY, mark);
    else localStorage.removeItem(UNSAVED_KEY);
  } catch {
    // Storage blocked: the pick still goes to the daemon now.
  }
}

/** Saves run one at a time, so the last pick is the one the daemon keeps. */
function save(lang: Lang, mark = `${lang}:${Date.now()}`): void {
  writeUnsaved(mark);
  queue = queue.then(async () => {
    if (lang !== getLang()) return; // A newer pick is queued behind this one.
    try {
      await api.saveLanguage(lang);
      if (readUnsaved() === mark) writeUnsaved(null);
    } catch {
      // Daemon out of reach: this device still changes; `followDaemonLang` sends it later.
    }
  });
}

/** The owner picked a language on this device. */
export function chooseLang(lang: Lang): void {
  turn += 1;
  setLang(lang);
  save(lang);
}

/**
 * Once signed in, and when the page is shown again: follow the daemon's choice. A recent
 * pick it has not confirmed goes first. When it has no choice yet, hand it the one this
 * device already had from before the daemon stored it.
 */
export async function followDaemonLang(): Promise<void> {
  const mine = ++turn;
  const mark = readUnsaved();
  if (mark) {
    const [lang, at] = mark.split(':');
    if ((lang === 'pt' || lang === 'en') && Date.now() - Number(at) < RESEND_MS) {
      setLang(lang);
      save(lang, mark);
      return;
    }
    writeUnsaved(null);
  }
  const remote = await api.language();
  if (turn !== mine) return;
  if (remote.chosen) setLang(remote.language);
  else if (hasStoredLang()) save(getLang());
}

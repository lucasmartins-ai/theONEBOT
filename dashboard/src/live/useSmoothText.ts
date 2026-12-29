import { useEffect, useRef, useState } from 'react';
import { useTheme } from '../theme/ThemeProvider';

/** Above this the text is shown as it comes: rebuilding a long reply every frame is waste. */
const MAX_SMOOTH_CHARS = 6_000;

/** How much of `target` to show next, given `shown`. Catches up crisply over a few frames. */
export function nextReveal(shown: string, target: string): string {
  // The daemon rewrote the text (a new step): start from what both have in common.
  if (!target.startsWith(shown)) {
    let i = 0;
    while (i < shown.length && i < target.length && shown[i] === target[i]) i += 1;
    shown = target.slice(0, i);
  }
  const left = target.length - shown.length;
  if (left <= 0) return target;
  return target.slice(0, shown.length + Math.max(4, Math.ceil(left / 3)));
}

/** Text that arrives in chunks, revealed in sync with display frames. */
export function useSmoothText(target: string, active: boolean): string {
  const { preferences } = useTheme();
  const reduced =
    preferences.activeConfig.motionProfile === 'eco' ||
    (typeof window !== 'undefined' && window.matchMedia('(prefers-reduced-motion: reduce)').matches);
  const smooth = active && !reduced && target.length <= MAX_SMOOTH_CHARS;
  // Text already there on opening is not typed again.
  const [shown, setShown] = useState(target);
  const targetRef = useRef(target);
  targetRef.current = target;
  const pending = smooth && shown !== target;
  useEffect(() => {
    if (!pending) return;
    let alive = true;
    let rafId = 0;
    const step = () => {
      if (!alive) return;
      setShown((s) => nextReveal(s, targetRef.current));
      rafId = window.requestAnimationFrame(step);
    };
    rafId = window.requestAnimationFrame(step);
    return () => {
      alive = false;
      window.cancelAnimationFrame(rafId);
    };
  }, [pending]);
  return smooth ? (target.startsWith(shown) ? shown : nextReveal(shown, target)) : target;
}

/** Bold or inline code still open on the last line. */
function closeMark(text: string, last: string): string {
  for (const mark of ['`', '**']) {
    if (last.split(mark).length % 2 === 1) continue;
    return last.endsWith(mark) ? text.slice(0, -mark.length) : `${text}${mark}`;
  }
  return text;
}

/**
 * Makes half-written Markdown look right: a code block renders as code from its first
 * line, and a table never flashes as raw pipes.
 */
export function tidyOpenText(text: string): string {
  const fences = text.match(/^```/gm)?.length ?? 0;
  if (fences % 2 === 1) return `${text}\n\`\`\``;
  const lines = text.split('\n');
  let start = lines.length;
  while (start > 0 && lines[start - 1].startsWith('|')) start -= 1;
  const table = lines.length - start;
  if (table === 0) return closeMark(text, lines[lines.length - 1]);
  // The header and its rule are both needed before it can be drawn as a table.
  if (table <= 2) return lines.slice(0, start).join('\n');
  return /^\|.*\|\s*$/.test(lines[lines.length - 1]) ? text : `${text} |`;
}

import { useEffect, useRef } from 'react';
import { ARCHETYPE_INFO, PORTRAIT_MAX, cleanHue, type Archetype, type Mood } from '../mascot/crew';
import { drawFellow, loadFellow, type FellowFrame } from '../mascot/fellows/sprites';

const calm = () =>
  document.documentElement.dataset.motion === 'eco' || window.matchMedia('(prefers-reduced-motion: reduce)').matches;

/**
 * One member of the crew, its cloth in the given hue. Up to 56 px it is a head portrait
 * on a small plate, above that the whole figure. It blinks while it has nothing else to do.
 */
export function Fellow({
  archetype,
  hue,
  mood = 'idle',
  size = 40,
  label,
  className = '',
}: {
  archetype: Archetype;
  hue?: number;
  mood?: Mood;
  size?: number;
  /** Accessible name; decorative (hidden) when omitted. */
  label?: string;
  className?: string;
}) {
  const ref = useRef<HTMLCanvasElement>(null);
  const safeArchetype: Archetype = archetype in ARCHETYPE_INFO ? archetype : 'sage';
  const h = cleanHue(hue ?? ARCHETYPE_INFO[safeArchetype].hue);
  const portrait = size <= PORTRAIT_MAX;

  useEffect(() => {
    const cv = ref.current;
    const ctx = cv?.getContext('2d');
    if (!cv || !ctx) return;
    const S = Math.round(size * Math.min(3, window.devicePixelRatio || 1));
    if (cv.width !== S) cv.width = cv.height = S;
    let alive = true;
    let loaded = false;
    let inView = true;
    let timer = 0;
    const paint = (frame: FellowFrame) => drawFellow(ctx, S, safeArchetype, h, frame, portrait);
    const live = () => {
      window.clearTimeout(timer);
      timer = 0;
      if (!alive || !loaded || document.hidden || !inView) return;
      paint(mood);
      if (mood !== 'idle') return;
      timer = window.setTimeout(
        () => {
          if (!alive || document.hidden || !inView) return;
          if (!calm()) paint('blink');
          timer = window.setTimeout(live, 140);
        },
        2600 + Math.random() * 4400,
      );
    };
    const onVis = () => {
      if (document.hidden || !inView) {
        window.clearTimeout(timer);
        timer = 0;
      } else {
        live();
      }
    };
    let observer: IntersectionObserver | null = null;
    if (typeof IntersectionObserver !== 'undefined') {
      observer = new IntersectionObserver((entries) => {
        const entry = entries[0];
        if (!entry) return;
        inView = entry.isIntersecting;
        onVis();
      });
      observer.observe(cv);
    }
    document.addEventListener('visibilitychange', onVis);
    void loadFellow(safeArchetype).then((ok) => {
      if (!ok || !alive) return;
      loaded = true;
      live();
    });
    return () => {
      alive = false;
      window.clearTimeout(timer);
      observer?.disconnect();
      document.removeEventListener('visibilitychange', onVis);
    };
  }, [safeArchetype, h, mood, size, portrait]);

  return (
    <canvas
      ref={ref}
      className={`lb-fellow ${portrait ? 'lb-fellow-portrait' : ''} ${className}`}
      data-mood={mood}
      style={{ width: size, height: size, ['--h' as string]: h }}
      role={label ? 'img' : undefined}
      aria-label={label}
      aria-hidden={label ? undefined : true}
    />
  );
}

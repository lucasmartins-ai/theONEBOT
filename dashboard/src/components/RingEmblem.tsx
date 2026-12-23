import { useEffect, useRef } from 'react';
import { drawForge } from '../mascot/forge/forge';
import { stillPose, type ForgeState } from '../mascot/forge/model';
import { drawPixelEye } from '../mascot/forge/pixeleye';
import { drawInkStill, loadInk } from '../mascot/ink/ink';
import { useMascotStyle } from '../mascot/mascotPrefs';

export type RingState = 'idle' | 'thinking' | 'approval' | 'offline';

interface RingEmblemProps {
  className?: string;
  pulsing?: boolean;
  state?: RingState;
}

/**
 * Small static ring for headers and list rows: drawn once per size and state, in
 * the look picked in the Theme Studio. Sized by its className (e.g. `h-7 w-7`). The ring
 * classes keep the existing CSS motion (`lb-ring-*` in index.css).
 */
export function RingEmblem({ className = 'h-7 w-7', pulsing = false, state }: RingEmblemProps) {
  const effectiveState: RingState = state ?? (pulsing ? 'thinking' : 'idle');
  const ringClass =
    effectiveState === 'thinking'
      ? 'lb-ring-thinking'
      : effectiveState === 'approval'
        ? 'lb-ring-approval'
        : effectiveState === 'offline'
          ? 'lb-ring-offline'
          : 'lb-ring-idle';
  const hostRef = useRef<HTMLSpanElement>(null);
  const cvRef = useRef<HTMLCanvasElement>(null);
  const style = useMascotStyle();

  useEffect(() => {
    const host = hostRef.current;
    const cv = cvRef.current;
    if (!host || !cv) return;
    let alive = true;
    const paint = () => {
      const dpr = Math.min(2, window.devicePixelRatio || 1);
      const S = Math.max(8, Math.round(Math.min(host.clientWidth, host.clientHeight) * dpr));
      if (cv.width !== S) cv.width = cv.height = S;
      const ctx = cv.getContext('2d');
      if (!ctx) return;
      ctx.clearRect(0, 0, S, S);
      if (style.mode === 'ink') {
        if (!drawInkStill(ctx, S, effectiveState)) void loadInk('stills').then((img) => img && alive && paint());
        return;
      }
      const pose = stillPose(effectiveState as ForgeState);
      if (style.mode === 'forge') drawForge(ctx, S, pose, style, dpr);
      else drawPixelEye(ctx, S, pose, style);
    };
    paint();
    const ro = new ResizeObserver(paint);
    ro.observe(host);
    return () => {
      alive = false;
      ro.disconnect();
    };
  }, [effectiveState, style]);

  return (
    <span
      ref={hostRef}
      aria-hidden="true"
      className={`relative inline-flex shrink-0 select-none items-center justify-center ${className} ${ringClass}`}
    >
      <canvas ref={cvRef} className="h-full w-full" />
    </span>
  );
}

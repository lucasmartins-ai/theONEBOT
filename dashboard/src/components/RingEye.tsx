import { useEffect, useRef, useState } from 'react';
import { useTheme } from '../theme/ThemeProvider';
import { drawForge } from '../mascot/forge/forge';
import { PoseEngine, stateLabel, type ForgeState, type MascotStyle } from '../mascot/forge/model';
import { drawTerminal } from '../mascot/forge/terminal';
import { drawPixelEye } from '../mascot/forge/pixeleye';
import { drawInk, drawInkStill, loadInk } from '../mascot/ink/ink';
import { useMascotStyle } from '../mascot/mascotPrefs';
import { translate, useLang } from '../i18n';
import { mascotMsg } from '../i18n/messages/mascot';

/**
 * The Ring Eye: a gold ring with a living eye in its opening that follows the pointer.
 * Default look is the inked cartoon (`ink`, mascot/ink/ink.ts). The others are drawn in
 * code: `eye` in pixels, `forge` painted, `terminal` in characters; those carry runes in an
 * original script that spell what the agent is doing, and take the metal, eye colour, glow
 * and personality picked in the Theme Studio. Every state differs in shape as well as colour, so it reads at 24 px
 * and without colour vision.
 */
export type RingEyeState = ForgeState;

interface RingEyeProps {
  state?: RingEyeState;
  /** Rendered width and height in CSS px. */
  size?: number;
  /** Where the eye looks while acting, -1..1 on each axis (default: down-right, toward the step list). */
  actTarget?: { x: number; y: number };
  className?: string;
  label?: string;
  /** Inscription text (the live task); the state's own word when omitted. */
  text?: string | null;
  /** Quota left, 0..1, shown on the iris dial in the `quota` state. */
  quota?: number;
  /** Overrides the saved look (Theme Studio previews and exports). */
  look?: MascotStyle;
}

function usePrefersReducedMotion(): boolean {
  const [reduced, setReduced] = useState(() =>
    typeof window !== 'undefined' && window.matchMedia
      ? window.matchMedia('(prefers-reduced-motion: reduce)').matches
      : false,
  );
  useEffect(() => {
    if (typeof window === 'undefined' || !window.matchMedia) return;
    const mql = window.matchMedia('(prefers-reduced-motion: reduce)');
    const onChange = (e: MediaQueryListEvent) => setReduced(e.matches);
    mql.addEventListener?.('change', onChange);
    return () => mql.removeEventListener?.('change', onChange);
  }, []);
  return reduced;
}

export function RingEye({
  state = 'idle',
  size = 96,
  actTarget,
  className = '',
  label,
  text = null,
  quota = 0.18,
  look,
}: RingEyeProps) {
  useLang();
  const hostRef = useRef<HTMLSpanElement>(null);
  const cvRef = useRef<HTMLCanvasElement>(null);
  const engineRef = useRef<PoseEngine | null>(null);
  // Without animation nothing redraws by itself once the picture arrives.
  const [inkReady, setInkReady] = useState(false);
  const saved = useMascotStyle();
  const style = look ?? saved;
  const { preferences } = useTheme();
  const eco = preferences.activeConfig.motionProfile === 'eco';
  const reduced = usePrefersReducedMotion();
  const animate = !eco && !reduced;
  const dpr = typeof window !== 'undefined' ? Math.min(2, window.devicePixelRatio || 1) : 1;
  const px = Math.round(size * dpr);

  // Latest props for the animation loop, without restarting it on every change.
  const live = useRef({ state, text, quota, style, actTarget });
  live.current = { state, text, quota, style, actTarget };

  useEffect(() => {
    const cv = cvRef.current;
    const host = hostRef.current;
    const ctx = cv?.getContext('2d');
    if (!cv || !host || !ctx) return;
    const engine = engineRef.current ?? new PoseEngine();
    engineRef.current = engine;

    const draw = (t: number, dt: number) => {
      const L = live.current;
      engine.setState(L.state, t);
      if (L.actTarget) engine.actTarget = L.actTarget;
      engine.pose.text = L.text;
      engine.pose.quota = L.quota;
      engine.step(t, dt, animate, L.style.restless, animate ? host.getBoundingClientRect() : null);
      ctx.clearRect(0, 0, px, px);
      if (L.style.mode === 'terminal') drawTerminal(ctx, px, engine.pose, L.style, px / size);
      else if (L.style.mode === 'ink') drawInk(ctx, px, engine.pose);
      else if (L.style.mode === 'eye') drawPixelEye(ctx, px, engine.pose, L.style);
      else drawForge(ctx, px, engine.pose, L.style, px / size);
    };
    // Draw once now so a new canvas is never blank for a frame.
    draw(performance.now() / 1000, 0);
    if (!animate) return;
    // The still picture is small and stands in at once, also in a page that draws no frames yet.
    let mounted = true;
    if (live.current.style.mode === 'ink') void loadInk('stills').then(() => mounted && draw(performance.now() / 1000, 0));

    // Small eyes and terminal mode do not need 60 fps.
    const minGap = size < 64 || live.current.style.mode === 'terminal' || live.current.style.mode === 'ink' ? 1000 / 24 : 0;
    let raf = 0;
    let visible = true;
    let last = performance.now();
    let lastDraw = 0;
    const tick = (now: number) => {
      raf = 0;
      if (!visible || document.hidden) return;
      if (now - lastDraw >= minGap) {
        draw(now / 1000, Math.min(0.1, (now - last) / 1000));
        last = now;
        lastDraw = now;
      }
      raf = requestAnimationFrame(tick);
    };
    const kick = () => {
      if (!raf && visible && !document.hidden) {
        last = performance.now();
        raf = requestAnimationFrame(tick);
      }
    };
    kick();
    const io = new IntersectionObserver(([entry]) => {
      visible = entry?.isIntersecting ?? true;
      if (visible) kick();
    });
    io.observe(host);
    const onVis = () => kick();
    const onMove = (e: PointerEvent) => engine.onPointer(e.clientX, e.clientY);
    const onEnter = () => (engine.pose.hover = true);
    const onLeave = () => (engine.pose.hover = false);
    const onDown = () => engine.onClick(performance.now() / 1000);
    document.addEventListener('visibilitychange', onVis);
    window.addEventListener('pointermove', onMove, { passive: true });
    host.addEventListener('pointerenter', onEnter);
    host.addEventListener('pointerleave', onLeave);
    host.addEventListener('pointerdown', onDown);
    return () => {
      mounted = false;
      if (raf) cancelAnimationFrame(raf);
      io.disconnect();
      document.removeEventListener('visibilitychange', onVis);
      window.removeEventListener('pointermove', onMove);
      host.removeEventListener('pointerenter', onEnter);
      host.removeEventListener('pointerleave', onLeave);
      host.removeEventListener('pointerdown', onDown);
      engine.pose.hover = false;
    };
  }, [animate, px, size, style.mode]);

  // Without animation the loop above draws once: redraw when anything shown changes.
  useEffect(() => {
    if (animate) return;
    const cv = cvRef.current;
    const ctx = cv?.getContext('2d');
    const engine = engineRef.current;
    if (!ctx || !engine) return;
    const redraw = () => {
      if (document.hidden) return false;
      engine.setState(state, 0);
      if (actTarget) engine.actTarget = actTarget;
      engine.pose.text = text;
      engine.pose.quota = quota;
      engine.step(0, 0, false, style.restless, null);
      ctx.clearRect(0, 0, px, px);
      if (style.mode === 'terminal') drawTerminal(ctx, px, engine.pose, style, px / size);
      else if (style.mode === 'ink') {
        drawInkStill(ctx, px, state);
        if (!inkReady) void loadInk('stills').then((img) => img && setInkReady(true));
      } else if (style.mode === 'eye') drawPixelEye(ctx, px, engine.pose, style);
      else drawForge(ctx, px, engine.pose, style, px / size);
      return true;
    };
    if (redraw()) return;
    const onVis = () => {
      if (redraw()) document.removeEventListener('visibilitychange', onVis);
    };
    document.addEventListener('visibilitychange', onVis);
    return () => document.removeEventListener('visibilitychange', onVis);
  }, [animate, state, text, quota, style, px, size, actTarget, inkReady]);

  return (
    <span
      ref={hostRef}
      role="img"
      aria-label={label ?? translate(mascotMsg, 'eyeAria', { state: stateLabel(state) })}
      className={`relative inline-block shrink-0 select-none ${className}`}
      style={{ width: size, height: size }}
    >
      <canvas ref={cvRef} width={px} height={px} className="absolute inset-0" style={{ width: size, height: size }} />
    </span>
  );
}

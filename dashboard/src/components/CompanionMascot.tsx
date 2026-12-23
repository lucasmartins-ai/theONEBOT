import type { RingState } from './RingEmblem';
import { RingEye } from './RingEye';
import { useT } from '../i18n';
import { mascotMsg } from '../i18n/messages/mascot';
import { mascotStore, useMascot } from '../mascot/mascotStore';
import type { MascotState } from '../mascot/mascotMachine';

interface CompanionMascotProps {
  /**
   * Legacy coarse state from the views. Ignored: the mascot reads the live store
   * (stream events + connection + approvals + running tasks), which knows more.
   */
  state?: RingState;
  variant?: 'medallion' | 'hero' | 'pill';
  label?: string;
  onClick?: () => void;
  className?: string;
}

const SIZE = { pill: 24, medallion: 76, hero: 132 } as const;

/**
 * theONEBOT mascot: the Ring Eye (forged ring + lens eye) driven by the live mascot
 * store. Each state has its own eye shape and a small body motion (`lb-mascot-*` in
 * index.css, all off under prefers-reduced-motion). A click pokes it before acting.
 */
export function CompanionMascot({
  variant = 'medallion',
  label = 'theONEBOT',
  onClick,
  className = '',
}: CompanionMascotProps) {
  const t = useT(mascotMsg);
  const live = useMascot();
  const size = SIZE[variant];
  const eye = <MascotBody state={live.state} size={size} text={live.detail} quotaLeft={live.quotaLeft} />;
  const handle = () => {
    mascotStore.poke();
    onClick?.();
  };

  if (variant === 'pill') {
    const pillClasses = `lb-mascot-pill hidden md:inline-flex items-center gap-1.5 rounded-full border py-1 pl-1 pr-2.5 text-xs font-medium transition ${className}`;
    const inner = (
      <>
        {eye}
        <span translate="no" className="font-semibold tracking-wider text-2xs lb-text">
          {label}
        </span>
        {live.state !== 'idle' && (
          <span className="max-w-[12rem] truncate text-2xs lb-text-dim">{live.caption}</span>
        )}
      </>
    );
    return onClick ? (
      <button
        type="button"
        onClick={handle}
        title={t('openMemory')}
        className={pillClasses}
      >
        {inner}
      </button>
    ) : (
      <div className={pillClasses}>{inner}</div>
    );
  }

  const caption = (
    <MascotCaption state={live.state} caption={live.caption} className="mt-1.5" />
  );

  return (
    <div className={`flex flex-col items-center pb-1 ${className}`}>
      <button
        type="button"
        onClick={handle}
        aria-label={t('openPrefs', { label, caption: live.caption })}
        className="rounded-full p-1 transition hover:scale-[1.03] active:scale-[0.98]"
      >
        {eye}
      </button>
      {caption}
    </div>
  );
}

/** The eye inside a wrapper that carries the per-state body motion. */
export function MascotBody({
  state,
  size,
  text = null,
  quotaLeft,
}: {
  state: MascotState;
  size: number;
  /** Inscription text (the live task or tool). */
  text?: string | null;
  quotaLeft?: number;
}) {
  return (
    <span className="lb-mascot-body inline-block align-middle" data-state={state}>
      <RingEye state={state} size={size} text={text} quota={quotaLeft} />
      {state === 'thinking' && size >= 48 && (
        <span aria-hidden="true" className="lb-mascot-dots">
          <i />
          <i />
          <i />
        </span>
      )}
    </span>
  );
}

export function MascotCaption({
  state,
  caption,
  className = '',
}: {
  state: MascotState;
  caption: string;
  className?: string;
}) {
  return (
    <span
      role="status"
      aria-live="polite"
      data-state={state}
      className={`lb-mascot-caption inline-flex max-w-full items-center gap-1.5 truncate rounded-full px-2.5 py-0.5 text-2xs font-medium ${className}`}
    >
      <span aria-hidden="true" className="lb-mascot-caption-dot" />
      <span className="truncate">{caption}</span>
    </span>
  );
}

/** Just the live eye, for spots that already have their own button around it. */
export function LiveMascotEye({ size }: { size: number }) {
  const live = useMascot();
  return <MascotBody state={live.state} size={size} text={live.detail} quotaLeft={live.quotaLeft} />;
}

/**
 * Compact header mascot for every screen (mobile included): a small eye plus a caption
 * that appears only while something is happening. Click pokes it. `eyeClassName` hides
 * the eye where the header already shows one.
 */
export function MascotBadge({
  className = '',
  eyeClassName = '',
}: {
  className?: string;
  eyeClassName?: string;
}) {
  const live = useMascot();
  const busy = live.state !== 'idle';
  return (
    <button
      type="button"
      onClick={() => mascotStore.poke()}
      title={live.caption}
      aria-label={`theONEBOT: ${live.caption}`}
      className={`lb-mascot-badge inline-flex min-h-[38px] pointer-coarse:min-h-[44px] min-w-0 items-center gap-1.5 rounded-full transition hover:bg-[var(--lb-surface-hi)] ${busy ? 'pr-1' : ''} ${className}`}
    >
      <span className={eyeClassName}>
        <MascotBody state={live.state} size={30} quotaLeft={live.quotaLeft} />
      </span>
      {busy && (
        <MascotCaption
          state={live.state}
          caption={live.caption}
          className="max-w-[8.5rem] sm:max-w-[14rem]"
        />
      )}
    </button>
  );
}

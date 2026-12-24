import { RingEye } from './RingEye';
import type { MascotState } from '../mascot/mascotMachine';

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

/** What it is doing, in words, with a dot in the state's colour. */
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
      className={`lb-mascot-caption inline-flex min-w-0 items-center gap-1.5 text-xs font-medium ${className}`}
    >
      <span aria-hidden="true" className="lb-mascot-caption-dot" />
      <span className="truncate">{caption}</span>
    </span>
  );
}

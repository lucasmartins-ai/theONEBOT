import { useMemo, type ReactNode } from 'react';
import type { TurnStep } from '../api/client';
import { MarkdownMessage } from '../components/MarkdownMessage';
import { useT } from '../i18n';
import { agentWatchMsg } from '../i18n/messages/agentWatch';
import type { LiveTurn } from './liveTurns';
import { TurnTrail } from './TurnTrail';
import { tidyOpenText, useSmoothText } from './useSmoothText';

/** The reply being written: earlier remarks above, current text below. */
export function LiveReply({
  turn,
  avatar,
  header,
  steps = [],
  bodyClassName,
}: {
  turn: LiveTurn;
  avatar: ReactNode;
  header?: ReactNode;
  steps?: TurnStep[];
  bodyClassName: string;
}) {
  const t = useT(agentWatchMsg);
  const writing = turn.phase === 'writing';
  const text = useSmoothText(turn.text, writing);
  const body = useMemo(() => tidyOpenText(turn.clipped ? `… ${text}` : text), [text, turn.clipped]);
  const hasText = text.trim() !== '';
  return (
    <article className="flex w-full min-w-0 justify-start gap-2.5 sm:gap-3" aria-busy={writing}>
      {avatar}
      <div className="min-w-0 flex-1 overflow-hidden">
        {header}
        {(hasText || turn.notes.length > 0 || steps.length > 0) && (
          <div className={bodyClassName}>
            <TurnTrail steps={steps} notes={turn.notes} open />
            {hasText && (
              <div className={writing ? 'lb-writing' : undefined}>
                <MarkdownMessage content={body} />
              </div>
            )}
          </div>
        )}
        {turn.phase === 'paused' && <p className="lb-live-foot">{t('pausedHere')}</p>}
        {turn.phase === 'failed' && <p className="lb-live-foot">{t('stoppedHere')}</p>}
      </div>
    </article>
  );
}

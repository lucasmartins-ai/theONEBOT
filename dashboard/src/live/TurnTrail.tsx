import { useState } from 'react';
import { ChevronRightIcon } from '../components/icons/OnebotIcons';
import type { TurnStep } from '../api/client';
import { verbFor } from '../components/AgentWatch';
import { useT } from '../i18n';
import { agentWatchMsg } from '../i18n/messages/agentWatch';

/**
 * What the agent said and did on the way to its reply. Open while the reader watches the
 * turn, and it stays that way when the turn ends; one line in a reply loaded later.
 */
export function TurnTrail({ steps, notes, open = false }: { steps: TurnStep[]; notes: string[]; open?: boolean }) {
  const t = useT(agentWatchMsg);
  const [startOpen] = useState(open);
  if (steps.length === 0 && notes.length === 0) return null;
  return (
    <details className="lb-trail" open={startOpen}>
      <summary>
        <ChevronRightIcon className="h-4 w-4 shrink-0" aria-hidden="true" />
        {t('trail')}
        {steps.length > 0 && `, ${steps.length} ${steps.length === 1 ? t('step') : t('steps')}`}
      </summary>
      <ol className="lb-live-notes">
        {notes.map((n, i) => (
          <li key={`n${i}-${n.slice(0, 24)}`}>{n}</li>
        ))}
        {steps.map((s, i) => (
          <li key={`${s.at_ms}-${i}`}>
            {s.held ? t(s.held) : verbFor(s.tool).past}
            {s.target && <span className="text-[12px]"> {s.target}</span>}
          </li>
        ))}
      </ol>
    </details>
  );
}

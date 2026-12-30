import { ArrowDownIcon } from '../components/icons/OnebotIcons';
import { useT } from '../i18n';
import { agentWatchMsg } from '../i18n/messages/agentWatch';

/** Floats over the end of a chat while the reader is further up. Place it right after the scrolling box. */
export function ToNewest({ show, onClick }: { show: boolean; onClick: () => void }) {
  const t = useT(agentWatchMsg);
  if (!show) return null;
  return (
    <div className="lb-to-newest">
      <button type="button" onClick={onClick} aria-label={t('toNewest')} title={t('toNewest')}>
        <ArrowDownIcon className="h-4 w-4" aria-hidden="true" />
      </button>
    </div>
  );
}

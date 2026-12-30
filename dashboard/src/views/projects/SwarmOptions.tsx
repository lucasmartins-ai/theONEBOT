import { ChevronDownIcon } from '../../components/icons/OnebotIcons';
import { QuietMenu } from '../../components/QuietMenu';
import type { SwarmAutonomyMode } from '../../api/swarm';
import { useT } from '../../i18n';
import { swarmMsg } from '../../i18n/messages/swarm';

/** How a Swarm runs, in one menu: whether you see the plan first, and how many work together. */
export function SwarmOptions({
  autonomy,
  concurrency,
  onAutonomy,
  onConcurrency,
}: {
  autonomy: SwarmAutonomyMode;
  concurrency: number;
  onAutonomy: (mode: SwarmAutonomyMode) => void;
  onConcurrency: (n: number) => void;
}) {
  const t = useT(swarmMsg);
  return (
    <QuietMenu
      label={t('hubModeLabel')}
      iconOnly={false}
      testId="swarm-options"
      triggerClassName="lb-quiet-btn min-w-0 max-sm:!gap-1 max-sm:!px-1.5"
      trigger={
        <>
          <span className="truncate">
            {autonomy === 'auto' ? t('modeAuto') : t('modeAssisted')}
            <span className="max-sm:hidden">{`, ${t('hubWorkers', { n: concurrency })}`}</span>
          </span>
          <ChevronDownIcon size={14} className="shrink-0" />
        </>
      }
      groups={[
        {
          items: (['assisted', 'auto'] as const).map((mode) => ({
            key: mode,
            label: mode === 'auto' ? t('modeAuto') : t('modeAssisted'),
            checked: autonomy === mode,
            run: () => onAutonomy(mode),
          })),
        },
        {
          label: t('composerConcurrency'),
          items: [1, 2, 3, 4].map((n) => ({
            key: `n${n}`,
            label: t('hubWorkers', { n }),
            checked: concurrency === n,
            run: () => onConcurrency(n),
          })),
        },
      ]}
      footer={autonomy === 'auto' ? t('modeHintAuto') : t('modeHintAssisted')}
    />
  );
}

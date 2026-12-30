import type { SwarmAttentionItem } from '../../api/swarm';
import { QuietMenu } from '../../components/QuietMenu';
import { useT } from '../../i18n';
import { swarmMsg } from '../../i18n/messages/swarm';
import { useProjectAttention } from '../../live/swarmStore';

interface AttentionStripProps {
  projectId: string;
  onFocusItem: (item: SwarmAttentionItem) => void;
}

const LABEL = {
  awaiting_plan: 'attentionPlan',
  approval: 'attentionApproval',
  blocked: 'attentionBlocked',
  awaiting_merge: 'attentionMerge',
  failed: 'attentionFailed',
} as const satisfies Record<SwarmAttentionItem['kind'], string>;

/** What waits on you in this project: named when it is one thing, a menu when there are more.
    A phone has no room for it here, so there the Swarms tab carries the dot. */
export function AttentionStrip({ projectId, onFocusItem }: AttentionStripProps) {
  const t = useT(swarmMsg);
  const items = useProjectAttention(projectId);
  if (items.length === 0) return null;

  const dot = (
    <span
      aria-hidden="true"
      className="lb-dot"
      data-tone={items.some((i) => i.kind === 'failed') ? 'bad' : 'ask'}
    />
  );
  if (items.length === 1) {
    const [item] = items;
    return (
      <button
        type="button"
        onClick={() => onFocusItem(item)}
        title={item.title}
        data-testid="project-attention"
        className="lb-quiet-btn shrink-0 lb-text max-sm:!hidden"
      >
        {dot}
        {t(LABEL[item.kind])}
        <span className="max-w-[16rem] truncate font-normal lb-text-muted max-xl:hidden">{item.title}</span>
      </button>
    );
  }
  return (
    <QuietMenu
      label={t('attentionTitle')}
      testId="project-attention"
      triggerClassName="lb-quiet-btn shrink-0 lb-text max-sm:!hidden"
      trigger={
        <>
          {dot}
          {t('attentionCount', { n: items.length })}
        </>
      }
      iconOnly={false}
      groups={[
        {
          items: items.map((item, i) => ({
            key: `${item.swarm_id}-${item.node_key ?? 'root'}-${item.kind}-${i}`,
            label: item.title,
            note: t(LABEL[item.kind]),
            run: () => onFocusItem(item),
          })),
        },
      ]}
    />
  );
}

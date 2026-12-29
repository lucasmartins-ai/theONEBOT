import { AlertTriangle, ChevronRight, GitPullRequest } from 'lucide-react';
import type { SwarmAttentionItem } from '../../api/swarm';
import { useT } from '../../i18n';
import { swarmMsg } from '../../i18n/messages/swarm';
import { useProjectAttention } from '../../live/swarmStore';

interface AttentionStripProps {
  projectId: string;
  onFocusItem: (item: SwarmAttentionItem) => void;
}

const KIND_STYLE: Record<SwarmAttentionItem['kind'], { dot: string; labelKey: 'attentionPlan' | 'attentionApproval' | 'attentionBlocked' | 'attentionMerge' | 'attentionFailed' }> = {
  awaiting_plan: { dot: 'bg-[color:var(--lb-accent)]', labelKey: 'attentionPlan' },
  approval: { dot: 'bg-amber-400', labelKey: 'attentionApproval' },
  blocked: { dot: 'bg-amber-500', labelKey: 'attentionBlocked' },
  awaiting_merge: { dot: 'bg-emerald-400', labelKey: 'attentionMerge' },
  failed: { dot: 'bg-rose-400', labelKey: 'attentionFailed' },
};

export function AttentionStrip({ projectId, onFocusItem }: AttentionStripProps) {
  const t = useT(swarmMsg);
  const items = useProjectAttention(projectId);

  if (items.length === 0) return null;

  return (
    <section
      aria-label={t('attentionTitle')}
      className="border-b border-[var(--lb-border)] bg-[color:rgba(var(--lb-accent-rgb),0.06)] px-3 py-2 sm:px-5"
    >
      <div className="flex flex-col gap-1.5 sm:flex-row sm:items-center sm:gap-2">
        <span className="inline-flex shrink-0 items-center gap-1.5 font-mono text-2xs font-semibold uppercase tracking-[0.08em] lb-text-accent">
          <AlertTriangle className="h-3.5 w-3.5" />
          {t('attentionTitle')} ({items.length})
        </span>
        <div className="flex min-w-0 flex-1 flex-wrap items-center gap-1.5">
          {items.map((item, idx) => {
            const meta = KIND_STYLE[item.kind];
            return (
              <button
                key={`${item.swarm_id}-${item.node_key ?? 'root'}-${item.kind}-${idx}`}
                type="button"
                onClick={() => onFocusItem(item)}
                className="neu-well inline-flex w-full sm:w-auto max-w-full items-center gap-2 rounded-[var(--lb-radius-btn)] border border-[var(--lb-border-strong)] px-2.5 py-1.5 sm:py-1 text-left text-xs transition hover:border-[color:var(--lb-accent)]/60"
              >
                <span className={`h-2 w-2 shrink-0 rounded-full ${meta.dot}`} aria-hidden="true" />
                {item.kind === 'awaiting_merge' && (
                  <GitPullRequest className="h-3 w-3 shrink-0 text-emerald-300" aria-hidden="true" />
                )}
                <span className="shrink-0 whitespace-nowrap font-semibold lb-text">
                  {t(meta.labelKey)}
                </span>
                <span className="min-w-0 flex-1 truncate lb-text-muted sm:max-w-[220px]">
                  {item.title}
                </span>
                <ChevronRight className="h-3 w-3 shrink-0 lb-text-dim" aria-hidden="true" />
              </button>
            );
          })}
        </div>
      </div>
    </section>
  );
}

import { useEffect, useState, type RefObject } from 'react';
import { ArrowUp, BookPlus, Check } from 'lucide-react';
import { swarmApi, type SwarmMessageKind, type SwarmNode } from '../../api/swarm';
import { Fellow } from '../../components/Fellow';
import { MarkdownMessage } from '../../components/MarkdownMessage';
import { useT } from '../../i18n';
import { swarmMsg } from '../../i18n/messages/swarm';
import { LiveReply } from '../../live/LiveReply';
import { TurnTrail } from '../../live/TurnTrail';
import {
  swarmStore,
  useSwarmMessages,
  useSwarmNodeLive,
} from '../../live/swarmStore';
import type { Archetype } from '../../mascot/crew';

interface WorkerLiveTabProps {
  swarmId: string;
  projectId: string;
  node: SwarmNode;
  steerDraft: string;
  onChangeSteerDraft: (v: string) => void;
  steerInputRef: RefObject<HTMLTextAreaElement | null>;
}

function kindLabelKey(kind: SwarmMessageKind) {
  switch (kind) {
    case 'plan':
      return 'boardKindPlan' as const;
    case 'handoff':
      return 'boardKindHandoff' as const;
    case 'blocker':
      return 'boardKindBlocker' as const;
    case 'review':
      return 'boardKindReview' as const;
    case 'summary':
      return 'boardKindSummary' as const;
    default:
      return 'boardKindSteer' as const;
  }
}

export function WorkerLiveTab({
  swarmId,
  projectId,
  node,
  steerDraft,
  onChangeSteerDraft,
  steerInputRef,
}: WorkerLiveTabProps) {
  const t = useT(swarmMsg);
  const live = useSwarmNodeLive(node.task_id);
  const allMessages = useSwarmMessages(swarmId);
  const [sendingSteer, setSendingSteer] = useState(false);
  const [ruleDraft, setRuleDraft] = useState<string | null>(null);
  const [savingRule, setSavingRule] = useState(false);
  const [ruleSavedFile, setRuleSavedFile] = useState<string | null>(null);

  useEffect(() => {
    setRuleDraft(null);
    setRuleSavedFile(null);
  }, [node.node_key]);

  const lowerNodeKey = node.node_key.toLowerCase();
  const workerMessages = allMessages.filter(
    (m) =>
      m.from_node === node.node_key ||
      m.to_node === node.node_key ||
      m.to_node === 'all' ||
      (Array.isArray(m.mentions) &&
        m.mentions.some((tok) => tok.toLowerCase() === lowerNodeKey)),
  );

  const submitSteer = async () => {
    const trimmed = steerDraft.trim();
    if (!trimmed || sendingSteer) return;
    setSendingSteer(true);
    onChangeSteerDraft('');
    try {
      await swarmStore.steerNode(swarmId, node.node_key, trimmed);
    } catch {
      onChangeSteerDraft(trimmed);
    } finally {
      setSendingSteer(false);
    }
  };

  const saveRule = async () => {
    if (!ruleDraft || !ruleDraft.trim() || savingRule) return;
    setSavingRule(true);
    try {
      const res = await swarmApi.appendProjectRule(projectId, ruleDraft.trim().slice(0, 400));
      setRuleSavedFile(res.filename);
      setRuleDraft(null);
    } finally {
      setSavingRule(false);
    }
  };

  useEffect(() => {
    const el = steerInputRef.current;
    if (!el) return;
    el.style.height = 'auto';
    el.style.height = `${Math.min(el.scrollHeight, 112)}px`;
  }, [steerDraft, steerInputRef]);

  const duplicateCompletedLive = Boolean(
    live.turn &&
      live.turn.phase !== 'writing' &&
      node.summary_md &&
      live.turn.text.trim() === node.summary_md.trim(),
  );

  return (
    <div className="flex min-h-0 flex-1 flex-col overflow-hidden">
      <div className="lb-scroll-y flex-1 space-y-4 p-4">
        {node.summary_md && (
          <section className="neu-card rounded-[var(--lb-radius-card)] p-3.5">
            <div className="mb-1.5 flex items-center justify-between gap-2">
              <span className="font-mono text-2xs font-semibold uppercase tracking-[0.08em] lb-text-accent">
                {t('inspectorSummaryHeading')}
              </span>
              <button
                type="button"
                onClick={() => setRuleDraft(`- ${node.summary_md?.split('\n')[0] ?? ''}`.slice(0, 280))}
                className="inline-flex shrink-0 items-center gap-1 whitespace-nowrap font-mono text-2xs lb-text-muted hover:text-[var(--lb-text)]"
              >
                <BookPlus className="h-3 w-3 shrink-0" />
                <span>{t('inspectorMakeRule')}</span>
              </button>
            </div>
            <MarkdownMessage content={node.summary_md} />
          </section>
        )}

        {ruleSavedFile && (
          <div className="lb-badge-ok flex items-center gap-1.5 rounded-[var(--lb-radius-btn)] border px-3 py-1.5 font-mono text-2xs">
            <Check className="h-3.5 w-3.5" />
            <span>{t('inspectorRuleSaved', { file: ruleSavedFile })}</span>
          </div>
        )}

        {ruleDraft !== null && (
          <div className="neu-well space-y-2 rounded-[var(--lb-radius-card)] p-3">
            <label className="block font-mono text-2xs lb-text-muted">
              {t('rulesAddLabel')}
            </label>
            <textarea
              rows={2}
              value={ruleDraft}
              onChange={(e) => setRuleDraft(e.target.value)}
              className="neu-card w-full resize-none rounded-[var(--lb-radius-btn)] p-2 font-mono text-xs focus:outline-none"
            />
            <div className="flex justify-end gap-2">
              <button
                type="button"
                onClick={() => setRuleDraft(null)}
                className="neu-btn rounded-[var(--lb-radius-btn)] px-2.5 py-1 text-xs lb-text-muted"
              >
                {t('swarmCancel')}
              </button>
              <button
                type="button"
                disabled={savingRule || !ruleDraft.trim()}
                onClick={() => void saveRule()}
                className="neu-btn-gold rounded-[var(--lb-radius-btn)] px-3 py-1 text-xs font-semibold"
              >
                {savingRule ? t('rulesSaving') : t('rulesAddButton')}
              </button>
            </div>
          </div>
        )}

        {live.turn && !duplicateCompletedLive ? (
          <LiveReply
            turn={live.turn}
            steps={[...live.steps]}
            avatar={
              <Fellow
                archetype={
                  (['pip', 'sage', 'grak', 'wren', 'rook', 'nib'].includes(node.fellow)
                    ? node.fellow
                    : 'sage') as Archetype
                }
                mood="working"
                size={28}
                className="mt-0.5 shrink-0"
              />
            }
            bodyClassName="lb-reply neu-well rounded-[var(--lb-radius-card)] p-3.5"
          />
        ) : !duplicateCompletedLive && live.steps.length > 0 ? (
          <div className="neu-well rounded-[var(--lb-radius-card)] p-3.5">
            <TurnTrail steps={[...live.steps]} notes={[]} open />
          </div>
        ) : (
          !node.summary_md && (
            <p className="neu-well rounded-[var(--lb-radius-card)] py-8 text-center text-xs lb-text-dim">
              {t('inspectorNoStreamYet')}
            </p>
          )
        )}

        {workerMessages.length > 0 && (
          <section className="space-y-2">
            <h3 className="font-mono text-2xs font-semibold uppercase tracking-[0.08em] lb-text-dim">
              {t('inspectorMessagesHeading')}
            </h3>
            <div className="space-y-2">
              {workerMessages.map((msg, idx) => {
                const postSeq = msg.seq && msg.seq > 0 ? msg.seq : idx + 1;
                const formatActor = (raw: string) => {
                  const low = raw.toLowerCase();
                  if (low === 'coordinator' || low === 'regent') return t('swarmCoordinator');
                  if (low === 'monitor') return t('membersKindMonitor');
                  if (low === 'user') return t('boardSenderYou');
                  return raw;
                };
                const isQuotaBlocker =
                  msg.kind === 'blocker' && /cota|quota/i.test(msg.body);
                const canMakeRule =
                  !isQuotaBlocker &&
                  (msg.kind === 'review' || msg.kind === 'blocker' || msg.kind === 'summary');
                return (
                <article
                  key={msg.msg_id}
                  className="neu-well rounded-[var(--lb-radius-btn)] p-2.5 text-xs"
                >
                  <div className="mb-1 flex items-center justify-between gap-2 font-mono text-2xs">
                    <span className="flex flex-wrap items-center gap-1.5 lb-text-accent">
                      <span className="lb-text-dim tabular-nums">#{postSeq}</span>
                      <span>
                        {formatActor(msg.from_node)} → @{msg.to_node} · {t(kindLabelKey(msg.kind))}
                      </span>
                    </span>
                    {canMakeRule && (
                      <button
                        type="button"
                        onClick={() => setRuleDraft(`- ${msg.body.split('\n')[0]}`.slice(0, 280))}
                        className="inline-flex shrink-0 items-center gap-1 whitespace-nowrap lb-text-muted hover:text-[var(--lb-text)]"
                      >
                        <BookPlus className="h-3 w-3 shrink-0" />
                        <span>{t('inspectorMakeRule')}</span>
                      </button>
                    )}
                  </div>
                  <p className="whitespace-pre-wrap break-words lb-text">{msg.body}</p>
                </article>
                );
              })}
            </div>
          </section>
        )}
      </div>

      <form
        onSubmit={(e) => {
          e.preventDefault();
          void submitSteer();
        }}
        className="lb-header-surface shrink-0 border-t p-3"
      >
        <div className="neu-composer flex items-end gap-2 rounded-[var(--lb-radius-card)] p-2">
          <textarea
            ref={steerInputRef}
            rows={1}
            value={steerDraft}
            onChange={(e) => onChangeSteerDraft(e.target.value)}
            onKeyDown={(e) => {
              if ((e.metaKey || e.ctrlKey) && e.key === 'Enter') {
                e.preventDefault();
                void submitSteer();
              }
            }}
            placeholder={t('inspectorSteerPlaceholder')}
            className="max-h-28 min-h-[36px] flex-1 resize-none overflow-y-hidden bg-transparent px-2 py-1 text-xs leading-snug focus:outline-none"
          />
          <button
            type="submit"
            disabled={!steerDraft.trim() || sendingSteer}
            className="neu-btn-gold inline-flex min-h-[34px] shrink-0 items-center gap-1 rounded-[var(--lb-radius-btn)] px-3 text-xs font-semibold disabled:opacity-40"
          >
            <ArrowUp className="h-3.5 w-3.5" />
            <span>{t('inspectorSteerSend')}</span>
          </button>
        </div>
      </form>
    </div>
  );
}

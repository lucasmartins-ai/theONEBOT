import { useEffect, useState, type RefObject } from 'react';
import { CheckIcon, RuleAddIcon, SendIcon } from '../../components/icons/OnebotIcons';
import { swarmApi, type SwarmMessageKind, type SwarmNode } from '../../api/swarm';
import { Fellow } from '../../components/Fellow';
import { MarkdownMessage } from '../../components/MarkdownMessage';
import { HandleText } from './HandleText';
import { repeatsSummary } from './projectHelpers';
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
      (m.from_node === node.node_key ||
        m.to_node === node.node_key ||
        m.to_node === 'all' ||
        (Array.isArray(m.mentions) &&
          m.mentions.some((tok) => tok.toLowerCase() === lowerNodeKey))) &&
      // Already at the top as the summary.
      !repeatsSummary(m.body, node.summary_md),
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
      <div className="lb-scroll-y flex-1">
        <div className="mx-auto w-full max-w-[46rem] space-y-6 px-4 py-5 sm:px-5">
        {node.summary_md && (
          <section>
            <div className="mb-1.5 flex items-center justify-between gap-2">
              <h3 className="text-sm font-semibold lb-text">{t('inspectorSummaryHeading')}</h3>
              <button
                type="button"
                onClick={() => setRuleDraft(`- ${node.summary_md?.split('\n')[0] ?? ''}`.slice(0, 280))}
                className="lb-quiet-btn !text-xs"
              >
                <RuleAddIcon size={16} />
                <span>{t('inspectorMakeRule')}</span>
              </button>
            </div>
            <MarkdownMessage content={node.summary_md} />
          </section>
        )}

        {ruleSavedFile && (
          <p role="status" className="flex items-center gap-2 text-sm lb-text-muted">
            <CheckIcon size={16} className="lb-status-icon-ok" />
            <span>{t('inspectorRuleSaved', { file: ruleSavedFile })}</span>
          </p>
        )}

        {ruleDraft !== null && (
          <div className="space-y-2">
            <label className="block text-xs lb-text-muted">{t('rulesAddLabel')}</label>
            <textarea
              rows={2}
              value={ruleDraft}
              onChange={(e) => setRuleDraft(e.target.value)}
              aria-label={t('rulesAddLabel')}
              className="neu-well w-full resize-none rounded-[var(--lb-radius-btn)] p-2.5 text-sm focus:outline-none"
            />
            <div className="flex justify-end gap-2">
              <button
                type="button"
                onClick={() => setRuleDraft(null)}
                className="lb-quiet-btn"
              >
                {t('swarmCancel')}
              </button>
              <button
                type="button"
                disabled={savingRule || !ruleDraft.trim()}
                onClick={() => void saveRule()}
                className="neu-btn-gold min-h-[32px] rounded-[var(--lb-radius-btn)] px-3 text-xs font-semibold"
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
            bodyClassName="lb-reply"
          />
        ) : !duplicateCompletedLive && live.steps.length > 0 ? (
          <TurnTrail steps={[...live.steps]} notes={[]} open />
        ) : (
          !node.summary_md && (
            <p className="py-10 text-center text-sm lb-text-muted">
              {t('inspectorNoStreamYet')}
            </p>
          )
        )}

        {workerMessages.length > 0 && (
          <section>
            <h3 className="text-xs font-medium lb-text-muted">{t('inspectorMessagesHeading')}</h3>
            <div className="mt-3 space-y-5">
              {workerMessages.map((msg, idx) => {
                const postSeq = msg.seq && msg.seq > 0 ? msg.seq : idx + 1;
                const formatActor = (raw: string) => {
                  const low = raw.toLowerCase();
                  if (low === 'coordinator' || low === 'regent') return t('swarmCoordinator');
                  if (low === 'monitor') return t('membersKindMonitor');
                  if (low === 'user') return t('boardSenderYou');
                  if (low === lowerNodeKey) return node.title;
                  return raw;
                };
                const isQuotaBlocker = msg.kind === 'blocker' && /cota|quota/i.test(msg.body);
                const canMakeRule =
                  !isQuotaBlocker &&
                  (msg.kind === 'review' || msg.kind === 'blocker' || msg.kind === 'summary');
                return (
                  <article key={msg.msg_id} className="group text-sm">
                    <div className="flex items-baseline gap-2.5">
                      <span className="min-w-0 truncate font-semibold lb-text">
                        {formatActor(msg.from_node)}
                      </span>
                      {msg.kind !== 'steer' && (
                        <span className="shrink-0 text-xs lb-text-dim">
                          {t(kindLabelKey(msg.kind))}
                        </span>
                      )}
                      <span className="ml-auto shrink-0 text-xs tabular-nums lb-text-dim">
                        #{postSeq}
                      </span>
                    </div>
                    <p className="mt-0.5 whitespace-pre-wrap break-words leading-[1.6] lb-text">
                      <HandleText text={msg.body} />
                    </p>
                    {msg.to_node.trim() &&
                      !msg.body.toLowerCase().includes(`@${msg.to_node.toLowerCase()}`) && (
                        <p className="mt-1 text-xs lb-text-dim">
                          {t('boardTo')} <span className="lb-code">@{msg.to_node}</span>
                        </p>
                      )}
                    {canMakeRule && (
                      <button
                        type="button"
                        onClick={() => setRuleDraft(`- ${msg.body.split('\n')[0]}`.slice(0, 280))}
                        className="lb-quiet-btn -ml-2.5 !text-xs"
                      >
                        <RuleAddIcon size={16} />
                        <span>{t('inspectorMakeRule')}</span>
                      </button>
                    )}
                  </article>
                );
              })}
            </div>
          </section>
        )}
        </div>
      </div>

      <form
        onSubmit={(e) => {
          e.preventDefault();
          void submitSteer();
        }}
        className="lb-composer-dock mx-auto w-full max-w-[46rem] shrink-0 px-4 sm:px-5"
      >
        <div className="neu-composer flex items-end gap-2 rounded-[12px] p-2">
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
            aria-label={t('inspectorSteerPlaceholder')}
            className="max-h-28 min-h-[34px] min-w-0 flex-1 resize-none overflow-y-hidden bg-transparent px-2 py-1.5 text-[16px] leading-[1.5] focus:outline-none sm:text-sm"
          />
          <button
            type="submit"
            disabled={!steerDraft.trim() || sendingSteer}
            aria-label={t('inspectorSteerSend')}
            title={t('inspectorSteerSend')}
            className="lb-send"
          >
            <SendIcon size={18} />
          </button>
        </div>
      </form>
    </div>
  );
}

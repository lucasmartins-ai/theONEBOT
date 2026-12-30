import { useState } from 'react';
import {
  CheckIcon,
  EyeIcon,
  MergeIcon,
  NoteWarningIcon,
  RefreshIcon,
  RuleAddIcon,
  WarningIcon,
} from '../../components/icons/OnebotIcons';
import { QuietMenu } from '../../components/QuietMenu';
import { swarmApi, type SwarmNode } from '../../api/swarm';
import { useT } from '../../i18n';
import { swarmMsg } from '../../i18n/messages/swarm';
import {
  effectiveWorkspaceMode,
  swarmStore,
  useSwarmDiff,
  useSwarmMessages,
} from '../../live/swarmStore';

interface WorkerDiffTabProps {
  swarmId: string;
  projectId: string;
  node: SwarmNode;
  onRequestChange: (prefill: string) => void;
  onOpenLive?: () => void;
  onOpenBoard?: () => void;
}

const DIRTY_TARGET_RE =
  /uncommitted changes|staged uncommitted|clean or stash|dirty target repository/i;
const REAL_BRANCH_CONFLICT_RE =
  /automatic merge failed|conflict \(|merge failed|diverged|not something we can merge|cannot merge|moved after approval/i;
const BOILERPLATE_SUFFIX_RE = /ask worker to rebase\s*&?\s*resolve\.?/gi;
const LEGACY_STATUS_ERROR_RE = /is in status [`'"]?failed[`'"]?|\(expected waiting_approval\)/i;

/**
 * Returns the latest active merge blocker for `nodeKey`, ignoring stale blockers
 * that were superseded by a newer `summary` or `steer` message from a subsequent pass.
 */
export function findActiveMergeBlocker(
  messages: ReadonlyArray<{ kind: string; from_node: string; to_node: string; body: string }>,
  nodeKey: string,
): string | null {
  for (let i = messages.length - 1; i >= 0; i -= 1) {
    const m = messages[i];
    const touchesNode = m.to_node === nodeKey || m.from_node === nodeKey;
    if (!touchesNode) continue;
    // A newer completion summary or user steer supersedes older round blockers.
    if (m.kind === 'summary' || m.kind === 'steer') {
      return null;
    }
    if (
      m.kind === 'blocker' &&
      /conflict|rebase|uncommitted|staged|blocked merge|dirty target|merge/i.test(m.body)
    ) {
      return m.body;
    }
  }
  return null;
}

export function classifyMergeBlock(
  text: string | null,
): 'none' | 'dirty_repo' | 'branch_conflict' | 'other_error' {
  if (!text) return 'none';
  if (DIRTY_TARGET_RE.test(text)) return 'dirty_repo';
  if (LEGACY_STATUS_ERROR_RE.test(text)) return 'other_error';
  const core = text
    .replace(BOILERPLATE_SUFFIX_RE, '')
    .replace(/^merge conflict or blocked merge for [^:]+:/i, '');
  if (REAL_BRANCH_CONFLICT_RE.test(core)) return 'branch_conflict';
  return 'other_error';
}

export function WorkerDiffTab({
  swarmId,
  projectId,
  node,
  onRequestChange,
  onOpenLive,
  onOpenBoard,
}: WorkerDiffTabProps) {
  const t = useT(swarmMsg);
  const { diff, loading } = useSwarmDiff(node.task_id);
  const messages = useSwarmMessages(swarmId);
  const [selectedFile, setSelectedFile] = useState<string | null>(null);
  const [merging, setMerging] = useState(false);
  const [rebasing, setRebasing] = useState(false);
  const [mergeError, setMergeError] = useState<string | null>(null);
  const [retryFeedback, setRetryFeedback] = useState<string | null>(null);
  const [actionNotice, setActionNotice] = useState<string | null>(null);
  const [ruleSaved, setRuleSaved] = useState<string | null>(null);

  if (effectiveWorkspaceMode(node) === 'inherit') {
    return (
      <div className="flex min-h-0 flex-1 items-center justify-center p-6">
        <div className="max-w-sm text-center">
          <EyeIcon size={24} className="mx-auto lb-text-dim" />
          <h3 className="mt-3 text-sm font-semibold lb-text">{t('diffInheritTitle')}</h3>
          <p className="mt-1.5 text-sm leading-relaxed text-pretty lb-text-muted">
            {t('diffInheritBody')}
          </p>
          <div className="mt-3 flex flex-wrap items-center justify-center gap-1">
            {onOpenLive && (
              <button type="button" onClick={onOpenLive} className="lb-quiet-btn">
                {t('diffInheritJumpLive')}
              </button>
            )}
            {onOpenBoard && (
              <button type="button" onClick={onOpenBoard} className="lb-quiet-btn">
                {t('diffInheritJumpBoard')}
              </button>
            )}
          </div>
        </div>
      </div>
    );
  }

  const conflictBody = findActiveMergeBlocker(messages, node.node_key);
  const activeBlockText = mergeError || conflictBody || null;
  const blockKind = classifyMergeBlock(activeBlockText);
  const isDirtyTargetRepo = blockKind === 'dirty_repo';
  const isBranchConflict = blockKind === 'branch_conflict';

  const handleMerge = async () => {
    if (merging) return;
    setMerging(true);
    setMergeError(null);
    setRetryFeedback(null);
    setActionNotice(null);
    try {
      await swarmStore.mergeNode(swarmId, node.node_key);
    } catch (err) {
      setMergeError(err instanceof Error ? err.message : String(err));
      const time = new Date().toLocaleTimeString([], {
        hour: '2-digit',
        minute: '2-digit',
        second: '2-digit',
      });
      setRetryFeedback(t('diffRetryBlockedNotice', { time }));
    } finally {
      setMerging(false);
    }
  };

  const handleRebaseResolve = async () => {
    if (rebasing) return;
    setRebasing(true);
    setMergeError(null);
    setActionNotice(null);
    try {
      await swarmStore.steerNode(
        swarmId,
        node.node_key,
        selectedFile
          ? t('diffRebasePromptFile', { file: selectedFile })
          : t('diffRebasePrompt'),
      );
      setActionNotice(t('diffRebaseSent'));
    } catch (err) {
      setMergeError(err instanceof Error ? err.message : String(err));
    } finally {
      setRebasing(false);
    }
  };

  const handleMakeRule = async () => {
    setMergeError(null);
    try {
      const target =
        selectedFile || diff?.files_changed[0] || node.owned_paths[0] || node.node_key;
      const res = await swarmApi.appendProjectRule(
        projectId,
        t('diffMakeRuleTemplate', { target }),
      );
      setRuleSaved(res.filename);
    } catch (err) {
      setMergeError(err instanceof Error ? err.message : String(err));
    }
  };

  return (
    <div className="lb-ops-scroll flex min-h-0 flex-1 flex-col px-4 py-4 pb-[calc(1.25rem+env(safe-area-inset-bottom,0px))] sm:px-5">
      {activeBlockText && (
        <div role="alert" className="mb-5">
          <div className="flex items-start gap-3">
            <WarningIcon size={20} className="mt-px shrink-0 lb-text-accent" />
            <div className="min-w-0 flex-1 text-sm leading-[1.55]">
              <p className="font-semibold text-pretty lb-text">
                {isDirtyTargetRepo
                  ? t('diffDirtyRepoTitle')
                  : isBranchConflict
                    ? t('diffBranchConflictTitle')
                    : t('diffMergeErrorTitle')}
              </p>
              <p className="mt-1 break-words text-pretty lb-text-muted">
                {isDirtyTargetRepo
                  ? t('diffDirtyRepoHint')
                  : isBranchConflict
                    ? t('diffBranchConflictHint')
                    : t('diffMergeErrorHint')}
              </p>
              <div className="mt-3 flex flex-wrap items-center gap-2">
                {isBranchConflict ? (
                  <button
                    type="button"
                    disabled={rebasing}
                    onClick={() => void handleRebaseResolve()}
                    className="neu-btn-gold inline-flex min-h-[36px] items-center rounded-[8px] px-3.5 text-[13px] font-semibold disabled:opacity-45 pointer-coarse:min-h-[44px]"
                  >
                    {t('diffRebaseResolve')}
                  </button>
                ) : (
                  <>
                    {node.stage === 'awaiting_merge' && (
                      <button
                        type="button"
                        disabled={merging}
                        onClick={() => void handleMerge()}
                        className="neu-btn-gold inline-flex min-h-[36px] items-center gap-2 rounded-[8px] px-3.5 text-[13px] font-semibold disabled:opacity-45 pointer-coarse:min-h-[44px]"
                      >
                        <MergeIcon size={16} />
                        <span>{merging ? t('diffMerging') : t('diffRetryMerge')}</span>
                      </button>
                    )}
                    {onOpenLive && (
                      <button type="button" onClick={onOpenLive} className="lb-quiet-btn">
                        {t('diffOpenLive')}
                      </button>
                    )}
                  </>
                )}
              </div>
              {retryFeedback && (
                <p role="status" className="mt-2 text-[13px] lb-text">
                  {retryFeedback}
                </p>
              )}
              <details className="mt-2 text-[13px] lb-text-muted">
                <summary className="cursor-pointer py-1 select-none hover:text-[var(--lb-text)]">
                  {t('diffTechDetails')}
                </summary>
                <p className="lb-code mt-1 break-words lb-text-muted">{activeBlockText}</p>
              </details>
            </div>
          </div>
        </div>
      )}

      {ruleSaved && (
        <p role="status" className="mb-3 flex items-center gap-2 text-sm lb-text-muted">
          <CheckIcon size={16} className="shrink-0 lb-status-icon-ok" />
          <span>{t('inspectorRuleSaved', { file: ruleSaved })}</span>
        </p>
      )}

      {actionNotice && (
        <p role="status" className="mb-3 flex flex-wrap items-center gap-2 text-sm lb-text-muted">
          <CheckIcon size={16} className="shrink-0 lb-status-icon-ok" />
          <span>{actionNotice}</span>
          {onOpenLive && (
            <button type="button" onClick={onOpenLive} className="lb-quiet-btn">
              {t('diffOpenLive')}
            </button>
          )}
        </p>
      )}

      <div className="mb-3 flex items-center gap-1.5">
        <div className="min-w-0 flex-1">
          <p className="lb-code truncate text-xs lb-text-muted">
            {diff?.branch_name || `nexus/${node.task_id}`}
          </p>
        </div>
        {node.stage === 'awaiting_merge' && !activeBlockText && (
          <button
            type="button"
            disabled={merging}
            onClick={() => void handleMerge()}
            className="neu-btn-gold inline-flex min-h-[32px] shrink-0 items-center gap-2 rounded-[8px] px-3 text-[13px] font-semibold disabled:opacity-45 pointer-coarse:min-h-[44px]"
          >
            <MergeIcon size={16} />
            <span>{merging ? t('diffMerging') : t('diffApproveMerge')}</span>
          </button>
        )}
        <button
          type="button"
          onClick={() => void swarmStore.prefetchNodeDiff(node.task_id, true)}
          title={t('diffRefresh')}
          aria-label={t('diffRefresh')}
          className="lb-icon-btn"
        >
          <RefreshIcon size={18} className={loading ? 'animate-spin' : ''} />
        </button>
        <QuietMenu
          label={t('diffMore')}
          groups={[
            {
              items: [
                {
                  key: 'change',
                  label: t('diffRequestChange'),
                  icon: NoteWarningIcon,
                  run: () =>
                    onRequestChange(
                      selectedFile
                        ? t('diffRequestPrefillFile', { file: selectedFile })
                        : t('diffRequestPrefill'),
                    ),
                },
                {
                  key: 'rule',
                  label: t('inspectorMakeRule'),
                  icon: RuleAddIcon,
                  run: () => void handleMakeRule(),
                },
              ],
            },
          ]}
        />
      </div>

      {loading && !diff ? (
        <div className="h-48 animate-pulse rounded-[10px] bg-[var(--lb-hover)]" />
      ) : !diff || !diff.patch ? (
        <p className="py-14 text-center text-sm lb-text-muted">{t('diffEmpty')}</p>
      ) : (
        <div className="flex min-h-0 flex-col gap-4">
          <div>
            <h3 className="text-xs font-medium lb-text-muted">
              {t('diffFilesCount', { n: diff.files_changed.length })}
            </h3>
            <ul className="mt-1 max-h-40 overflow-y-auto">
              {diff.files_changed.map((f) => (
                <li key={f}>
                  <button
                    type="button"
                    aria-pressed={selectedFile === f}
                    onClick={() => setSelectedFile((cur) => (cur === f ? null : f))}
                    className={`lb-code lb-row !block -mx-2 !w-[calc(100%+1rem)] truncate !rounded-[8px] px-2 py-1 text-xs pointer-coarse:py-3 ${
                      selectedFile === f ? 'bg-[var(--lb-press)] lb-text' : 'lb-text-muted'
                    }`}
                  >
                    {f}
                  </button>
                </li>
              ))}
            </ul>
          </div>
          <div className="lb-code min-h-[220px] overflow-auto rounded-[10px] border border-[var(--lb-border)] py-2 !text-[12.5px] leading-[1.6]">
            {diff.patch.split('\n').map((line, i) => {
              let cls = 'lb-text-muted';
              if (line.startsWith('+++') || line.startsWith('---')) cls = 'font-semibold lb-text';
              else if (line.startsWith('@@')) cls = 'lb-text-dim';
              else if (line.startsWith('+')) cls = 'lb-diff-add';
              else if (line.startsWith('-')) cls = 'lb-diff-del';
              return (
                <div key={i} className={`min-w-max px-3 whitespace-pre ${cls}`}>
                  {line || ' '}
                </div>
              );
            })}
          </div>
        </div>
      )}
    </div>
  );
}

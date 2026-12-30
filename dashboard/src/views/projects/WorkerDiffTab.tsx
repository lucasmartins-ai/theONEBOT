import { useState } from 'react';
import {
  AlertTriangle,
  BookPlus,
  Check,
  Eye,
  FileCode2,
  GitMerge,
  MessageSquare,
  MessageSquareWarning,
  RefreshCw,
} from 'lucide-react';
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
      <div className="flex min-h-0 flex-1 items-center justify-center p-5">
        <div className="neu-card max-w-md space-y-3 rounded-[var(--lb-radius-card)] p-5 text-center">
          <Eye className="mx-auto h-7 w-7 lb-text-accent opacity-85" />
          <div className="space-y-1">
            <h3 className="text-sm font-semibold lb-text">{t('diffInheritTitle')}</h3>
            <p className="text-xs leading-relaxed lb-text-muted">{t('diffInheritBody')}</p>
          </div>
          <div className="flex flex-wrap items-center justify-center gap-2 pt-1">
            {onOpenLive && (
              <button
                type="button"
                onClick={onOpenLive}
                className="neu-btn-gold inline-flex items-center gap-1.5 rounded-[var(--lb-radius-btn)] px-3 py-1.5 text-xs font-semibold"
              >
                <span>{t('diffInheritJumpLive')}</span>
              </button>
            )}
            {onOpenBoard && (
              <button
                type="button"
                onClick={onOpenBoard}
                className="neu-btn inline-flex items-center gap-1.5 rounded-[var(--lb-radius-btn)] px-3 py-1.5 text-xs lb-text"
              >
                <MessageSquare className="h-3.5 w-3.5" />
                <span>{t('diffInheritJumpBoard')}</span>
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
    <div className="lb-ops-scroll flex min-h-0 flex-1 flex-col p-3 pb-20 sm:p-4 md:pb-4">
      <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
        <div className="flex min-w-0 items-center gap-2 font-mono text-2xs lb-text-muted">
          <FileCode2 className="h-4 w-4 shrink-0 lb-text-accent" />
          <span className="truncate">{diff?.branch_name || `nexus/${node.task_id}`}</span>
          {diff && (
            <span className="shrink-0">
              · {t('diffFilesCount', { n: diff.files_changed.length })}
            </span>
          )}
        </div>
        <div className="flex flex-wrap items-center gap-1.5">
          <button
            type="button"
            onClick={() => void swarmStore.prefetchNodeDiff(node.task_id, true)}
            title={t('diffRefresh')}
            aria-label={t('diffRefresh')}
            className="neu-btn inline-flex h-8 w-8 items-center justify-center rounded-[var(--lb-radius-btn)] lb-text-muted"
          >
            <RefreshCw className={`h-3.5 w-3.5 ${loading ? 'animate-spin' : ''}`} />
          </button>
          <button
            type="button"
            onClick={() =>
              onRequestChange(
                selectedFile
                  ? t('diffRequestPrefillFile', { file: selectedFile })
                  : t('diffRequestPrefill'),
              )
            }
            className="neu-btn inline-flex min-h-[32px] items-center gap-1 rounded-[var(--lb-radius-btn)] px-2.5 py-1 text-xs lb-text"
          >
            <MessageSquareWarning className="h-3.5 w-3.5" />
            <span>{t('diffRequestChange')}</span>
          </button>
          <button
            type="button"
            onClick={() => void handleMakeRule()}
            className="neu-btn hidden min-h-[32px] items-center gap-1 rounded-[var(--lb-radius-btn)] px-2.5 py-1 text-xs lb-text-muted sm:inline-flex"
          >
            <BookPlus className="h-3.5 w-3.5" />
            <span>{t('inspectorMakeRule')}</span>
          </button>
          {node.stage === 'awaiting_merge' && !activeBlockText && (
            <button
              type="button"
              disabled={merging}
              onClick={() => void handleMerge()}
              className="neu-btn-gold inline-flex min-h-[32px] items-center gap-1.5 rounded-[var(--lb-radius-btn)] px-3 py-1 text-xs font-semibold disabled:opacity-45"
            >
              <GitMerge className="h-3.5 w-3.5" />
              <span>{merging ? t('diffMerging') : t('diffApproveMerge')}</span>
            </button>
          )}
        </div>
      </div>

      {ruleSaved && (
        <div className="lb-badge-ok mb-2 flex items-center gap-1.5 rounded-[var(--lb-radius-btn)] border px-3 py-1.5 font-mono text-2xs">
          <Check className="h-3.5 w-3.5 shrink-0" />
          <span>{t('inspectorRuleSaved', { file: ruleSaved })}</span>
        </div>
      )}

      {actionNotice && (
        <div className="lb-badge-ok mb-3 flex flex-wrap items-center justify-between gap-2 rounded-[var(--lb-radius-btn)] border px-3 py-2 text-xs">
          <span className="inline-flex items-center gap-1.5">
            <Check className="h-3.5 w-3.5 shrink-0" />
            <span>{actionNotice}</span>
          </span>
          {onOpenLive && (
            <button
              type="button"
              onClick={onOpenLive}
              className="neu-btn rounded-[var(--lb-radius-btn)] px-2.5 py-1 font-mono text-2xs font-semibold lb-text"
            >
              {t('diffOpenLive')} →
            </button>
          )}
        </div>
      )}

      {activeBlockText && (
        <div className="lb-badge-warn mb-3 space-y-2 rounded-[var(--lb-radius-card)] border px-3.5 py-3 text-xs">
          <div className="flex items-start gap-2">
            <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0" />
            <div className="min-w-0 flex-1 space-y-1">
              <p className="font-semibold lb-text">
                {isDirtyTargetRepo
                  ? t('diffDirtyRepoTitle')
                  : isBranchConflict
                    ? t('diffBranchConflictTitle')
                    : t('diffMergeErrorTitle')}
              </p>
              <p className="break-words leading-relaxed opacity-90">
                {isDirtyTargetRepo
                  ? t('diffDirtyRepoHint')
                  : isBranchConflict
                    ? t('diffBranchConflictHint')
                    : t('diffMergeErrorHint')}
              </p>
              {retryFeedback && (
                <p role="status" className="font-mono text-2xs font-medium lb-text-accent">
                  {retryFeedback}
                </p>
              )}
              <details className="pt-0.5">
                <summary className="cursor-pointer select-none font-mono text-2xs opacity-75 hover:opacity-100">
                  {t('diffTechDetails')}
                </summary>
                <p className="mt-1 break-all font-mono text-2xs opacity-75">{activeBlockText}</p>
              </details>
            </div>
          </div>
          <div className="flex flex-wrap items-center gap-2 pt-0.5">
            {isBranchConflict ? (
              <button
                type="button"
                disabled={rebasing}
                onClick={() => void handleRebaseResolve()}
                className="neu-btn-gold inline-flex min-h-[34px] items-center rounded-[var(--lb-radius-btn)] px-3 py-1 text-xs font-semibold disabled:opacity-45"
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
                    className="neu-btn-gold inline-flex min-h-[34px] items-center gap-1.5 rounded-[var(--lb-radius-btn)] px-3 py-1 text-xs font-semibold disabled:opacity-45"
                  >
                    <GitMerge className="h-3.5 w-3.5" />
                    <span>{merging ? t('diffMerging') : t('diffRetryMerge')}</span>
                  </button>
                )}
                {onOpenLive && (
                  <button
                    type="button"
                    onClick={onOpenLive}
                    className="neu-btn inline-flex min-h-[34px] items-center rounded-[var(--lb-radius-btn)] px-3 py-1 text-xs lb-text"
                  >
                    {t('diffOpenLive')}
                  </button>
                )}
              </>
            )}
          </div>
        </div>
      )}

      {loading && !diff ? (
        <div className="neu-well h-48 animate-pulse rounded-[var(--lb-radius-card)]" />
      ) : !diff || !diff.patch ? (
        <p className="neu-well rounded-[var(--lb-radius-card)] py-10 text-center text-xs lb-text-dim">
          {t('diffEmpty')}
        </p>
      ) : (
        <div className="flex flex-col gap-3 2xl:grid 2xl:min-h-0 2xl:flex-1 2xl:grid-cols-12">
          <aside className="neu-well shrink-0 max-h-40 overflow-y-auto rounded-[var(--lb-radius-card)] p-2 2xl:col-span-4 2xl:max-h-none">
            <h3 className="mb-1.5 px-2 font-mono text-2xs uppercase tracking-[0.08em] lb-text-dim">
              {t('diffFilesTitle')} ({diff.files_changed.length})
            </h3>
            <ul className="space-y-1">
              {diff.files_changed.map((f) => (
                <li key={f}>
                  <button
                    type="button"
                    onClick={() => setSelectedFile(f)}
                    className={`w-full truncate rounded-[var(--lb-radius-btn)] px-2 py-1 text-left font-mono text-2xs transition ${
                      selectedFile === f
                        ? 'neu-active lb-text-accent font-semibold'
                        : 'lb-text-muted hover:bg-[var(--lb-surface-hi)]'
                    }`}
                  >
                    {f}
                  </button>
                </li>
              ))}
            </ul>
          </aside>
          <div className="neu-well min-h-[220px] overflow-auto rounded-[var(--lb-radius-card)] p-3 font-mono text-xs leading-5 2xl:col-span-8 2xl:min-h-0">
            {diff.patch.split('\n').map((line, i) => {
              let cls = 'text-[var(--lb-text)]';
              if (line.startsWith('+++') || line.startsWith('---')) {
                cls = 'font-semibold text-[color:var(--lb-gold-hi)]';
              } else if (line.startsWith('@@')) {
                cls = 'bg-[color:var(--lb-accent)]/10 text-[color:var(--lb-accent)]';
              } else if (line.startsWith('+')) {
                cls = 'bg-emerald-500/12 text-emerald-300';
              } else if (line.startsWith('-')) {
                cls = 'bg-rose-500/12 text-rose-300';
              }
              return (
                <div key={i} className={`whitespace-pre ${cls}`}>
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

import { useEffect, useId, useMemo, useRef, useState } from 'react';
import { Eye, GitBranch, UserPlus, X } from 'lucide-react';
import type {
  RecruitWorkersInput,
  SwarmMemberKind,
  SwarmPreferredSource,
  SwarmWorkspaceMode,
} from '../../api/swarm';
import { useT } from '../../i18n';
import { swarmMsg } from '../../i18n/messages/swarm';
import { swarmStore } from '../../live/swarmStore';

interface SwarmRecruitModalProps {
  swarmId: string;
  open: boolean;
  onClose: () => void;
  onRecruited?: (firstKey?: string) => void;
}

const SOURCES: readonly SwarmPreferredSource[] = [
  'auto',
  'claude',
  'codex',
  'grok',
  'antigravity',
];

function slugifyName(raw: string): string {
  return raw
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9_-]+/g, '-')
    .replace(/^-+|-+$/g, '');
}

export function SwarmRecruitModal({
  swarmId,
  open,
  onClose,
  onRecruited,
}: SwarmRecruitModalProps) {
  const t = useT(swarmMsg);
  const titleId = useId();
  const nameRef = useRef<HTMLInputElement | null>(null);

  const [name, setName] = useState('');
  const [title, setTitle] = useState('');
  const [role, setRole] = useState('');
  const [workspaceMode, setWorkspaceMode] = useState<SwarmWorkspaceMode>('inherit');
  const [memberKind, setMemberKind] = useState<SwarmMemberKind>('worker');
  const [preferredSource, setPreferredSource] = useState<SwarmPreferredSource>('auto');
  const [brief, setBrief] = useState('');
  const [tasksRaw, setTasksRaw] = useState('');
  const [ownedPathsRaw, setOwnedPathsRaw] = useState('');
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!open) return;
    setError(null);
    requestAnimationFrame(() => nameRef.current?.focus());
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape' && !submitting) {
        e.preventDefault();
        onClose();
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [open, submitting, onClose]);

  const slug = useMemo(() => slugifyName(name), [name]);
  const taskLines = useMemo(
    () =>
      tasksRaw
        .split('\n')
        .map((line) => line.trim())
        .filter(Boolean),
    [tasksRaw],
  );

  if (!open) return null;

  const resetAndClose = () => {
    setName('');
    setTitle('');
    setRole('');
    setWorkspaceMode('inherit');
    setMemberKind('worker');
    setPreferredSource('auto');
    setBrief('');
    setTasksRaw('');
    setOwnedPathsRaw('');
    setError(null);
    onClose();
  };

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    const cleanName = slug || slugifyName(title);
    const cleanBrief = brief.trim();
    if (!cleanName || (!cleanBrief && taskLines.length === 0) || submitting) return;
    setSubmitting(true);
    setError(null);
    const ownedPaths =
      workspaceMode === 'worktree'
        ? ownedPathsRaw
            .split(',')
            .map((p) => p.trim())
            .filter(Boolean)
        : [];
    const payload: RecruitWorkersInput = {
      name: cleanName,
      title: title.trim() || undefined,
      role: role.trim() || (memberKind === 'verifier' ? 'reviewer' : 'coder'),
      brief: cleanBrief || taskLines[0],
      tasks: taskLines.length > 0 ? taskLines : undefined,
      workspace_mode: workspaceMode,
      member_kind: memberKind,
      preferred_source: preferredSource,
      owned_paths: ownedPaths.length > 0 ? ownedPaths : undefined,
    };
    try {
      await swarmStore.recruitWorkers(swarmId, payload);
      const firstKey = taskLines.length > 0 ? `${cleanName}-1` : cleanName;
      resetAndClose();
      onRecruited?.(firstKey);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setSubmitting(false);
    }
  };

  const canSubmit = Boolean((slug || slugifyName(title)) && (brief.trim() || taskLines.length > 0));

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/60 p-3 sm:p-6"
      onClick={(e) => {
        if (e.target === e.currentTarget && !submitting) onClose();
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        className="neu-panel flex max-h-[90vh] w-full max-w-lg flex-col overflow-hidden rounded-[var(--lb-radius-panel)]"
      >
        <div className="flex items-start justify-between gap-3 border-b border-[var(--lb-border)] px-4 py-3">
          <div className="min-w-0">
            <h2 id={titleId} className="flex items-center gap-2 text-sm font-semibold lb-text">
              <UserPlus className="h-4 w-4 shrink-0 lb-text-accent" />
              <span>{t('recruitModalTitle')}</span>
            </h2>
            <p className="mt-0.5 text-2xs lb-text-muted">{t('recruitModalSubtitle')}</p>
          </div>
          <button
            type="button"
            disabled={submitting}
            onClick={onClose}
            aria-label={t('recruitCancel')}
            className="neu-btn inline-flex h-7 w-7 shrink-0 items-center justify-center rounded-[var(--lb-radius-btn)] lb-text-muted"
          >
            <X className="h-3.5 w-3.5" />
          </button>
        </div>

        <form onSubmit={(e) => void handleSubmit(e)} className="lb-scroll-y space-y-3 p-4">
          {error && (
            <div className="lb-badge-err rounded-[var(--lb-radius-btn)] border px-3 py-2 text-xs">
              {error}
            </div>
          )}

          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
            <div>
              <label className="mb-1 flex items-center justify-between gap-2 font-mono text-2xs lb-text-dim">
                <span>{t('recruitFieldName')}</span>
                {slug && (
                  <span className="truncate lb-text-accent">
                    {taskLines.length > 0 ? `@${slug}-1..${taskLines.length}` : `@${slug}`}
                  </span>
                )}
              </label>
              <input
                ref={nameRef}
                type="text"
                data-testid="swarm-recruit-name"
                value={name}
                onChange={(e) => setName(e.target.value)}
                placeholder={t('recruitFieldNamePlaceholder')}
                className="neu-well w-full rounded-[var(--lb-radius-btn)] px-2.5 py-1.5 font-mono text-xs lb-text focus:outline-none"
              />
            </div>

            <div>
              <label className="mb-1 block font-mono text-2xs lb-text-dim">
                {t('recruitFieldTitle')}
              </label>
              <input
                type="text"
                value={title}
                onChange={(e) => setTitle(e.target.value)}
                placeholder={t('recruitFieldTitlePlaceholder')}
                className="neu-well w-full rounded-[var(--lb-radius-btn)] px-2.5 py-1.5 text-xs lb-text focus:outline-none"
              />
            </div>
          </div>

          {/* Workspace Mode Segmented Control */}
          <div className="space-y-1.5">
            <span className="block font-mono text-2xs lb-text-dim">
              {t('recruitFieldWorkspace')}
            </span>
            <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
              <button
                type="button"
                data-testid="swarm-recruit-mode-inherit"
                aria-pressed={workspaceMode === 'inherit'}
                onClick={() => setWorkspaceMode('inherit')}
                className={`flex flex-col items-start gap-1 rounded-[var(--lb-radius-btn)] p-2.5 text-left transition ${
                  workspaceMode === 'inherit'
                    ? 'neu-active border-[color:var(--lb-accent)]/60'
                    : 'neu-well hover:border-[var(--lb-border-strong)]'
                }`}
              >
                <span className="inline-flex items-center gap-1.5 text-xs font-semibold lb-text">
                  <Eye className="h-3.5 w-3.5 lb-text-accent" />
                  <span>{t('recruitWorkspaceInherit')}</span>
                </span>
                <span className="text-[11px] leading-snug lb-text-muted">
                  {t('recruitWorkspaceInheritHint')}
                </span>
              </button>

              <button
                type="button"
                data-testid="swarm-recruit-mode-worktree"
                aria-pressed={workspaceMode === 'worktree'}
                onClick={() => setWorkspaceMode('worktree')}
                className={`flex flex-col items-start gap-1 rounded-[var(--lb-radius-btn)] p-2.5 text-left transition ${
                  workspaceMode === 'worktree'
                    ? 'neu-active border-[color:var(--lb-accent)]/60'
                    : 'neu-well hover:border-[var(--lb-border-strong)]'
                }`}
              >
                <span className="inline-flex items-center gap-1.5 text-xs font-semibold lb-text">
                  <GitBranch className="h-3.5 w-3.5 lb-text-accent" />
                  <span>{t('recruitWorkspaceWorktree')}</span>
                </span>
                <span className="text-[11px] leading-snug lb-text-muted">
                  {t('recruitWorkspaceWorktreeHint')}
                </span>
              </button>
            </div>
          </div>

          {/* Member Kind + Provider + Role */}
          <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
            <div>
              <label className="mb-1 block font-mono text-2xs lb-text-dim">
                {t('recruitFieldKind')}
              </label>
              <select
                value={memberKind}
                onChange={(e) => setMemberKind(e.target.value as SwarmMemberKind)}
                className="neu-well w-full rounded-[var(--lb-radius-btn)] px-2.5 py-1.5 font-mono text-xs lb-text focus:outline-none"
              >
                <option value="worker">{t('membersKindWorker')}</option>
                <option value="verifier">{t('membersKindVerifier')}</option>
              </select>
            </div>

            <div>
              <label className="mb-1 block font-mono text-2xs lb-text-dim">
                {t('recruitFieldProvider')}
              </label>
              <select
                value={preferredSource}
                onChange={(e) => setPreferredSource(e.target.value as SwarmPreferredSource)}
                className="neu-well w-full rounded-[var(--lb-radius-btn)] px-2.5 py-1.5 font-mono text-xs lb-text focus:outline-none"
              >
                {SOURCES.map((src) => (
                  <option key={src} value={src}>
                    {src}
                  </option>
                ))}
              </select>
            </div>

            <div>
              <label className="mb-1 block font-mono text-2xs lb-text-dim">
                {t('recruitFieldRole')}
              </label>
              <input
                type="text"
                value={role}
                onChange={(e) => setRole(e.target.value)}
                placeholder={t('recruitFieldRolePlaceholder')}
                className="neu-well w-full rounded-[var(--lb-radius-btn)] px-2.5 py-1.5 font-mono text-xs lb-text focus:outline-none"
              />
            </div>
          </div>

          {/* Brief */}
          <div>
            <label className="mb-1 block font-mono text-2xs lb-text-dim">
              {t('recruitFieldBrief')}
            </label>
            <textarea
              data-testid="swarm-recruit-brief"
              rows={3}
              value={brief}
              onChange={(e) => setBrief(e.target.value)}
              placeholder={t('recruitFieldBriefPlaceholder')}
              className="neu-well w-full resize-y rounded-[var(--lb-radius-btn)] p-2.5 text-xs leading-relaxed lb-text focus:outline-none"
            />
          </div>

          {/* Sharded Tasks */}
          <div>
            <div className="mb-1 flex flex-wrap items-center justify-between gap-1 font-mono text-2xs">
              <label className="lb-text-dim">{t('recruitFieldTasks')}</label>
              {taskLines.length > 0 ? (
                <span className="rounded-[var(--lb-radius-btn)] border border-[color:var(--lb-accent)]/40 bg-[color:rgba(var(--lb-accent-rgb),0.12)] px-1.5 py-0.5 font-semibold lb-text-accent tabular-nums">
                  {slug || 'worker'}-1 .. {slug || 'worker'}-{taskLines.length}
                </span>
              ) : (
                <span className="lb-text-dim">{t('recruitFieldTasksHint')}</span>
              )}
            </div>
            <textarea
              data-testid="swarm-recruit-tasks"
              rows={3}
              value={tasksRaw}
              onChange={(e) => setTasksRaw(e.target.value)}
              placeholder={t('recruitFieldTasksPlaceholder')}
              className="neu-well w-full resize-y rounded-[var(--lb-radius-btn)] p-2.5 font-mono text-xs leading-relaxed lb-text focus:outline-none"
            />
          </div>

          {/* Owned paths only for worktree workers */}
          {workspaceMode === 'worktree' && (
            <div>
              <label className="mb-1 block font-mono text-2xs lb-text-dim">
                {t('recruitFieldOwnedPaths')}
              </label>
              <input
                type="text"
                value={ownedPathsRaw}
                onChange={(e) => setOwnedPathsRaw(e.target.value)}
                placeholder="src/api/, tests/"
                className="neu-well w-full rounded-[var(--lb-radius-btn)] px-2.5 py-1.5 font-mono text-xs lb-text focus:outline-none"
              />
            </div>
          )}

          {/* Actions */}
          <div className="flex items-center justify-end gap-2 border-t border-[var(--lb-border)] pt-3">
            <button
              type="button"
              disabled={submitting}
              onClick={onClose}
              className="neu-btn rounded-[var(--lb-radius-btn)] px-3 py-1.5 text-xs lb-text-muted"
            >
              {t('recruitCancel')}
            </button>
            <button
              type="submit"
              data-testid="swarm-recruit-submit"
              disabled={!canSubmit || submitting}
              className="neu-btn-gold inline-flex items-center gap-1.5 rounded-[var(--lb-radius-btn)] px-4 py-1.5 text-xs font-semibold disabled:opacity-45"
            >
              <UserPlus className="h-3.5 w-3.5" />
              <span>
                {submitting
                  ? t('recruitSubmitting')
                  : taskLines.length > 0
                    ? t('recruitSubmitBatch', { n: taskLines.length })
                    : t('recruitSubmit')}
              </span>
            </button>
          </div>
        </form>
      </div>
    </div>
  );
}

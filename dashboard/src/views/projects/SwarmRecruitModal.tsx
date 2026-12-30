import { useEffect, useId, useMemo, useRef, useState } from 'react';
import { CloseIcon } from '../../components/icons/OnebotIcons';
import type {
  RecruitWorkersInput,
  SwarmMemberKind,
  SwarmPreferredSource,
  SwarmWorkspaceMode,
} from '../../api/swarm';
import { useT } from '../../i18n';
import { swarmMsg } from '../../i18n/messages/swarm';
import { swarmStore } from '../../live/swarmStore';
import { providerName } from './projectHelpers';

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
  const baseId = useId();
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
        className="lb-menu flex max-h-[90dvh] w-full max-w-lg flex-col overflow-hidden !rounded-[14px] !p-0"
      >
        <div className="flex items-start justify-between gap-3 px-5 pt-5 pb-1">
          <div className="min-w-0">
            <h2 id={titleId} className="text-base font-semibold lb-text">
              {t('recruitModalTitle')}
            </h2>
            <p className="mt-0.5 text-[13px] leading-relaxed lb-text-muted">{t('recruitModalSubtitle')}</p>
          </div>
          <button
            type="button"
            disabled={submitting}
            onClick={onClose}
            aria-label={t('recruitCancel')}
            className="lb-icon-btn -mt-1 -mr-1.5"
          >
            <CloseIcon size={18} />
          </button>
        </div>

        <form onSubmit={(e) => void handleSubmit(e)} className="lb-scroll-y space-y-4 px-5 pt-4 pb-5">
          {error && (
            <p role="alert" className="text-sm text-[var(--lb-danger)]">
              {error}
            </p>
          )}

          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
            <div>
              <label htmlFor={`${baseId}-name`} className="mb-1 flex items-center justify-between gap-2 text-[13px] lb-text-muted">
                <span>{t('recruitFieldName')}</span>
                {slug && (
                  <span className="lb-code truncate lb-text-dim">
                    {taskLines.length > 0 ? `@${slug}-1..${taskLines.length}` : `@${slug}`}
                  </span>
                )}
              </label>
              <input
                id={`${baseId}-name`}
                ref={nameRef}
                type="text"
                data-testid="swarm-recruit-name"
                value={name}
                onChange={(e) => setName(e.target.value)}
                placeholder={t('recruitFieldNamePlaceholder')}
                className="neu-well w-full rounded-[var(--lb-radius-btn)] min-h-[36px] px-2.5 py-1.5 text-sm lb-text pointer-coarse:min-h-[44px] pointer-coarse:text-[16px]"
              />
            </div>

            <div>
              <label htmlFor={`${baseId}-title`} className="mb-1.5 block text-[13px] lb-text-muted">
                {t('recruitFieldTitle')}
              </label>
              <input
                id={`${baseId}-title`}
                type="text"
                value={title}
                onChange={(e) => setTitle(e.target.value)}
                placeholder={t('recruitFieldTitlePlaceholder')}
                className="neu-well w-full rounded-[var(--lb-radius-btn)] min-h-[36px] px-2.5 py-1.5 text-sm lb-text pointer-coarse:min-h-[44px] pointer-coarse:text-[16px]"
              />
            </div>
          </div>

          {/* Workspace Mode Segmented Control */}
          <div className="space-y-1.5">
            <span className="block text-[13px] lb-text-muted">
              {t('recruitFieldWorkspace')}
            </span>
            <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
              <button
                type="button"
                data-testid="swarm-recruit-mode-inherit"
                aria-pressed={workspaceMode === 'inherit'}
                onClick={() => setWorkspaceMode('inherit')}
                className={`flex flex-col items-start gap-1 rounded-[10px] border p-3 text-left transition-colors ${
                  workspaceMode === 'inherit'
                    ? 'border-[var(--lb-accent)] bg-[var(--lb-hover)]'
                    : 'border-[var(--lb-border)] hover:border-[var(--lb-border-strong)]'
                }`}
              >
                <span className="text-sm font-medium lb-text">{t('recruitWorkspaceInherit')}</span>
                <span className="text-xs leading-relaxed lb-text-muted">
                  {t('recruitWorkspaceInheritHint')}
                </span>
              </button>

              <button
                type="button"
                data-testid="swarm-recruit-mode-worktree"
                aria-pressed={workspaceMode === 'worktree'}
                onClick={() => setWorkspaceMode('worktree')}
                className={`flex flex-col items-start gap-1 rounded-[10px] border p-3 text-left transition-colors ${
                  workspaceMode === 'worktree'
                    ? 'border-[var(--lb-accent)] bg-[var(--lb-hover)]'
                    : 'border-[var(--lb-border)] hover:border-[var(--lb-border-strong)]'
                }`}
              >
                <span className="text-sm font-medium lb-text">{t('recruitWorkspaceWorktree')}</span>
                <span className="text-xs leading-relaxed lb-text-muted">
                  {t('recruitWorkspaceWorktreeHint')}
                </span>
              </button>
            </div>
          </div>

          {/* Member Kind + Provider + Role */}
          <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
            <div>
              <label htmlFor={`${baseId}-kind`} className="mb-1.5 block text-[13px] lb-text-muted">
                {t('recruitFieldKind')}
              </label>
              <select
                id={`${baseId}-kind`}
                value={memberKind}
                onChange={(e) => setMemberKind(e.target.value as SwarmMemberKind)}
                className="lb-select w-full"
                data-boxed
              >
                <option value="worker">{t('membersKindWorker')}</option>
                <option value="verifier">{t('membersKindVerifier')}</option>
              </select>
            </div>

            <div>
              <label htmlFor={`${baseId}-provider`} className="mb-1.5 block text-[13px] lb-text-muted">
                {t('recruitFieldProvider')}
              </label>
              <select
                id={`${baseId}-provider`}
                value={preferredSource}
                onChange={(e) => setPreferredSource(e.target.value as SwarmPreferredSource)}
                className="lb-select w-full"
                data-boxed
              >
                {SOURCES.map((src) => (
                  <option key={src} value={src}>
                    {providerName(src, t('providerAuto'))}
                  </option>
                ))}
              </select>
            </div>

            <div>
              <label htmlFor={`${baseId}-role`} className="mb-1.5 block text-[13px] lb-text-muted">
                {t('recruitFieldRole')}
              </label>
              <input
                id={`${baseId}-role`}
                type="text"
                value={role}
                onChange={(e) => setRole(e.target.value)}
                placeholder={t('recruitFieldRolePlaceholder')}
                className="neu-well w-full rounded-[var(--lb-radius-btn)] min-h-[36px] px-2.5 py-1.5 text-sm lb-text pointer-coarse:min-h-[44px] pointer-coarse:text-[16px]"
              />
            </div>
          </div>

          {/* Brief */}
          <div>
            <label htmlFor={`${baseId}-brief`} className="mb-1.5 block text-[13px] lb-text-muted">
              {t('recruitFieldBrief')}
            </label>
            <textarea
              id={`${baseId}-brief`}
              data-testid="swarm-recruit-brief"
              rows={3}
              value={brief}
              onChange={(e) => setBrief(e.target.value)}
              placeholder={t('recruitFieldBriefPlaceholder')}
              className="neu-well w-full resize-y rounded-[var(--lb-radius-btn)] p-2.5 text-sm leading-relaxed lb-text pointer-coarse:text-[16px]"
            />
          </div>

          {/* Sharded Tasks */}
          <div>
            <div className="mb-1.5 flex flex-wrap items-baseline justify-between gap-x-3 text-[13px]">
              <label htmlFor={`${baseId}-tasks`} className="lb-text-muted">{t('recruitFieldTasks')}</label>
              {taskLines.length > 0 ? (
                <span className="lb-code tabular-nums lb-text-dim">
                  @{slug || 'worker'}-1..{taskLines.length}
                </span>
              ) : (
                <span className="text-xs lb-text-dim">{t('recruitFieldTasksHint')}</span>
              )}
            </div>
            <textarea
              id={`${baseId}-tasks`}
              data-testid="swarm-recruit-tasks"
              rows={3}
              value={tasksRaw}
              onChange={(e) => setTasksRaw(e.target.value)}
              placeholder={t('recruitFieldTasksPlaceholder')}
              className="neu-well w-full resize-y rounded-[var(--lb-radius-btn)] p-2.5 text-sm leading-relaxed lb-text pointer-coarse:text-[16px]"
            />
          </div>

          {/* Owned paths only for worktree workers */}
          {workspaceMode === 'worktree' && (
            <div>
              <label htmlFor={`${baseId}-ownedpaths`} className="mb-1.5 block text-[13px] lb-text-muted">
                {t('recruitFieldOwnedPaths')}
              </label>
              <input
                id={`${baseId}-ownedpaths`}
                type="text"
                value={ownedPathsRaw}
                onChange={(e) => setOwnedPathsRaw(e.target.value)}
                placeholder="src/api/, tests/"
                className="neu-well w-full rounded-[var(--lb-radius-btn)] min-h-[36px] px-2.5 py-1.5 text-sm lb-text pointer-coarse:min-h-[44px] pointer-coarse:text-[16px]"
              />
            </div>
          )}

          {/* Actions */}
          <div className="flex items-center justify-end gap-2 pt-1">
            <button
              type="button"
              disabled={submitting}
              onClick={onClose}
              className="lb-quiet-btn !min-h-[36px]"
            >
              {t('recruitCancel')}
            </button>
            <button
              type="submit"
              data-testid="swarm-recruit-submit"
              disabled={!canSubmit || submitting}
              className="neu-btn-gold inline-flex min-h-[36px] items-center rounded-[8px] px-4 text-[13px] font-semibold disabled:opacity-45 pointer-coarse:min-h-[44px]"
            >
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

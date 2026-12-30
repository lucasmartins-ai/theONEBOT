import { useEffect, useId, useRef, useState } from 'react';
import { CloseIcon } from './icons/OnebotIcons';
import { api, type ProjectInfo } from '../api/client';
import { useT } from '../i18n';
import { projectsMsg } from '../i18n/messages/projects';

type CreateMode = 'folderless' | 'folder';

interface NewProjectModalProps {
  open: boolean;
  onClose: () => void;
  onCreated: (project: ProjectInfo) => void;
}

export function NewProjectModal({ open, onClose, onCreated }: NewProjectModalProps) {
  const t = useT(projectsMsg);
  const titleId = useId();
  const nameInputRef = useRef<HTMLInputElement | null>(null);

  const [mode, setMode] = useState<CreateMode>('folderless');
  const [name, setName] = useState('');
  const [repoPath, setRepoPath] = useState('');
  const [initGit, setInitGit] = useState(true);
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!open) return;
    setError(null);
    const prev = document.activeElement as HTMLElement | null;
    requestAnimationFrame(() => nameInputRef.current?.focus());
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.stopPropagation();
        onClose();
      }
    };
    window.addEventListener('keydown', onKey);
    return () => {
      window.removeEventListener('keydown', onKey);
      prev?.focus();
    };
  }, [open, onClose]);

  if (!open) return null;

  const submit = async (e: React.FormEvent) => {
    e.preventDefault();
    const trimmedName = name.trim();
    if (!trimmedName || submitting) return;
    if (mode === 'folder' && !repoPath.trim()) {
      setError(t('createFolderRequired'));
      return;
    }
    setSubmitting(true);
    setError(null);
    try {
      const res = await api.createProject({
        name: trimmedName,
        repo_path: mode === 'folder' ? repoPath.trim() : undefined,
        init_git: mode === 'folderless' ? true : initGit,
      });
      setName('');
      setRepoPath('');
      setMode('folderless');
      onCreated(res.project);
      onClose();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-end justify-center bg-black/60 p-0 sm:items-center sm:p-4"
      role="dialog"
      aria-modal="true"
      aria-labelledby={titleId}
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div
        className="w-full max-w-[27rem] rounded-t-[16px] border border-[var(--lb-border-strong)] bg-[var(--lb-surface)] p-6 sm:rounded-[14px]"
        style={{ paddingBottom: 'max(1.5rem, env(safe-area-inset-bottom))' }}
      >
        <div className="flex items-center justify-between gap-3">
          <h2 id={titleId} className="text-lg font-semibold tracking-tight lb-text">
            {t('createProjectTitle')}
          </h2>
          <button type="button" onClick={onClose} aria-label={t('createClose')} className="lb-icon-btn -mr-2">
            <CloseIcon size={18} />
          </button>
        </div>

        <div className="lb-tabs mt-3" role="group" aria-label={t('createProjectTitle')}>
          {(
            [
              ['folderless', t('createModeFolderless')],
              ['folder', t('createModeFolder')],
            ] as const
          ).map(([key, label]) => (
            <button
              key={key}
              type="button"
              aria-pressed={mode === key}
              onClick={() => {
                setMode(key);
                setError(null);
              }}
              className="lb-tab"
            >
              {label}
            </button>
          ))}
        </div>

        <form onSubmit={(e) => void submit(e)} className="mt-5 space-y-5">
          <div>
            <label htmlFor="new-project-name" className="mb-1.5 block text-sm lb-text">
              {t('createNameLabel')}
            </label>
            <div className="lb-field min-h-[42px]">
              <input
                id="new-project-name"
                ref={nameInputRef}
                data-testid="new-project-name"
                value={name}
                onChange={(e) => setName(e.target.value)}
                maxLength={80}
                placeholder={t('createNamePlaceholder')}
                className="!text-[16px] sm:!text-sm"
              />
            </div>
          </div>

          {mode === 'folderless' ? (
            <p className="text-sm leading-relaxed text-pretty lb-text-muted">{t('createFolderlessHint')}</p>
          ) : (
            <>
              <div>
                <label htmlFor="new-project-path" className="mb-1.5 block text-sm lb-text">
                  {t('createPathLabel')}
                </label>
                <div className="lb-field min-h-[42px]">
                  <input
                    id="new-project-path"
                    value={repoPath}
                    onChange={(e) => setRepoPath(e.target.value)}
                    placeholder="~/projects/site"
                    className="font-mono !text-[16px] sm:!text-xs"
                  />
                </div>
              </div>
              <label className="flex min-h-[36px] cursor-pointer items-center gap-2.5 text-sm lb-text-muted">
                <input
                  type="checkbox"
                  checked={initGit}
                  onChange={(e) => setInitGit(e.target.checked)}
                  className="accent-[color:var(--lb-accent)]"
                />
                <span>{t('createInitGit')}</span>
              </label>
            </>
          )}

          {error && (
            <p role="alert" className="text-sm text-[var(--lb-danger)]">
              {error}
            </p>
          )}

          <div className="flex items-center justify-end gap-1.5">
            <button type="button" onClick={onClose} className="lb-quiet-btn min-h-[40px] !text-sm">
              {t('createCancel')}
            </button>
            <button
              type="submit"
              data-testid="new-project-submit"
              disabled={!name.trim() || submitting}
              className="neu-btn-gold min-h-[40px] px-4 text-sm font-medium pointer-coarse:min-h-[44px]"
            >
              {submitting ? t('createSubmitting') : t('createSubmit')}
            </button>
          </div>
        </form>
      </div>
    </div>
  );
}

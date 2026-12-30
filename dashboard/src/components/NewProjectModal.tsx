import { useEffect, useId, useRef, useState } from 'react';
import { FolderGit2, FolderPlus, Sparkles, X } from 'lucide-react';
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
      <div className="neu-panel w-full max-w-md rounded-t-[var(--lb-radius-panel)] border border-[var(--lb-border-strong)] p-5 sm:rounded-[var(--lb-radius-panel)]">
        <div className="flex items-start justify-between gap-3">
          <div>
            <h2 id={titleId} className="flex items-center gap-2 text-base font-bold lb-text">
              <FolderPlus className="h-4 w-4 lb-text-accent" />
              <span>{t('createProjectTitle')}</span>
            </h2>
            <p className="mt-0.5 text-xs lb-text-muted">{t('createProjectSubtitle')}</p>
          </div>
          <button
            type="button"
            onClick={onClose}
            aria-label={t('createClose')}
            className="neu-btn flex h-8 w-8 shrink-0 items-center justify-center rounded-[var(--lb-radius-btn)] lb-text-muted"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <div className="neu-well mt-4 grid grid-cols-2 gap-1 rounded-[var(--lb-radius-btn)] p-1 font-mono text-2xs">
          <button
            type="button"
            aria-pressed={mode === 'folderless'}
            onClick={() => {
              setMode('folderless');
              setError(null);
            }}
            className={`inline-flex items-center justify-center gap-1.5 rounded-[calc(var(--lb-radius-btn)-2px)] px-2.5 py-2 transition ${
              mode === 'folderless' ? 'neu-active lb-text-accent font-semibold' : 'lb-text-muted'
            }`}
          >
            <Sparkles className="h-3.5 w-3.5 shrink-0" />
            <span>{t('createModeFolderless')}</span>
          </button>
          <button
            type="button"
            aria-pressed={mode === 'folder'}
            onClick={() => {
              setMode('folder');
              setError(null);
            }}
            className={`inline-flex items-center justify-center gap-1.5 rounded-[calc(var(--lb-radius-btn)-2px)] px-2.5 py-2 transition ${
              mode === 'folder' ? 'neu-active lb-text-accent font-semibold' : 'lb-text-muted'
            }`}
          >
            <FolderGit2 className="h-3.5 w-3.5 shrink-0" />
            <span>{t('createModeFolder')}</span>
          </button>
        </div>

        <form onSubmit={(e) => void submit(e)} className="mt-4 space-y-3.5">
          <div>
            <label
              htmlFor="new-project-name"
              className="mb-1.5 block font-mono text-2xs uppercase tracking-[0.08em] lb-text-dim"
            >
              {t('createNameLabel')}
            </label>
            <input
              id="new-project-name"
              ref={nameInputRef}
              data-testid="new-project-name"
              value={name}
              onChange={(e) => setName(e.target.value)}
              maxLength={80}
              placeholder={t('createNamePlaceholder')}
              className="neu-well min-h-[42px] w-full rounded-[var(--lb-radius-btn)] px-3 py-2 text-[16px] lb-text focus:border-[color:var(--lb-accent)]/55 focus:outline-none sm:text-sm"
            />
          </div>

          {mode === 'folderless' ? (
            <p className="neu-well rounded-[var(--lb-radius-btn)] px-3 py-2.5 text-xs leading-relaxed lb-text-muted">
              {t('createFolderlessHint')}
            </p>
          ) : (
            <>
              <div>
                <label
                  htmlFor="new-project-path"
                  className="mb-1.5 block font-mono text-2xs uppercase tracking-[0.08em] lb-text-dim"
                >
                  {t('createPathLabel')}
                </label>
                <input
                  id="new-project-path"
                  value={repoPath}
                  onChange={(e) => setRepoPath(e.target.value)}
                  placeholder="~/meu-projeto"
                  className="neu-well min-h-[42px] w-full rounded-[var(--lb-radius-btn)] px-3 py-2 font-mono text-xs lb-text focus:border-[color:var(--lb-accent)]/55 focus:outline-none"
                />
              </div>
              <label className="flex cursor-pointer items-center gap-2 text-xs lb-text-muted">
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
            <p className="lb-badge-err rounded-[var(--lb-radius-btn)] border px-3 py-2 font-mono text-xs">
              {error}
            </p>
          )}

          <div className="flex items-center justify-end gap-2 pt-1">
            <button
              type="button"
              onClick={onClose}
              className="neu-btn min-h-[40px] rounded-[var(--lb-radius-btn)] px-3.5 text-xs lb-text-muted"
            >
              {t('createCancel')}
            </button>
            <button
              type="submit"
              data-testid="new-project-submit"
              disabled={!name.trim() || submitting}
              className="neu-btn-gold min-h-[40px] rounded-[var(--lb-radius-btn)] px-4 text-xs font-semibold disabled:opacity-45"
            >
              {submitting ? t('createSubmitting') : t('createSubmit')}
            </button>
          </div>
        </form>
      </div>
    </div>
  );
}

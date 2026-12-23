import { useEffect, useState } from 'react';
import { FileCode2, GitBranch } from 'lucide-react';
import { api, type TaskDiff, type TaskItem } from '../api/client';
import { useT } from '../i18n';
import { diffsMsg } from '../i18n/messages/diffs';

interface Props {
  tasks: TaskItem[];
}

export function DiffsView({ tasks }: Props) {
  const tm = useT(diffsMsg);
  const worktreeTasks = tasks.filter((t) => Boolean(t.worktree_path || t.branch_name));
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [diff, setDiff] = useState<TaskDiff | null>(null);
  const [loading, setLoading] = useState(false);

  useEffect(() => {
    if (!selectedId && worktreeTasks.length > 0) {
      setSelectedId(worktreeTasks[0].task_id);
    }
  }, [worktreeTasks.length, selectedId]);

  useEffect(() => {
    if (!selectedId) return;
    let active = true;
    setLoading(true);
    api
      .taskDiff(selectedId)
      .then((d) => {
        if (active) setDiff(d);
      })
      .catch(() => {
        if (active) setDiff(null);
      })
      .finally(() => {
        if (active) setLoading(false);
      });
    return () => {
      active = false;
    };
  }, [selectedId]);

  return (
    <div className="lb-scroll-y h-full w-full min-w-0 px-3 py-4 sm:px-6 sm:py-5">
      <div className="mx-auto grid w-full min-w-0 max-w-6xl grid-cols-1 gap-4 lg:grid-cols-12">
        <section className="neu-card min-w-0 overflow-hidden rounded-2xl p-4 lg:col-span-4">
          <h2 className="mb-3 font-mono text-2xs font-semibold uppercase tracking-[0.12em] text-[var(--lb-text-dim)]">
            {tm('worktrees', { n: worktreeTasks.length })}
          </h2>
          {worktreeTasks.length === 0 ? (
            <p className="neu-well rounded-xl py-8 text-center text-xs text-[var(--lb-text-dim)]">
              {tm('noWorktrees')}
            </p>
          ) : (
            <div className="max-h-[30vh] space-y-2 overflow-y-auto pr-1 lg:max-h-[68vh]">
              {worktreeTasks.map((t) => (
                <button
                  key={t.task_id}
                  type="button"
                  onClick={() => setSelectedId(t.task_id)}
                  className={`block w-full rounded-xl p-3 text-left transition ${
                    t.task_id === selectedId
                      ? 'neu-active'
                      : 'neu-well hover:border-[var(--lb-border)]'
                  }`}
                >
                  <div className="flex items-center justify-between gap-2 font-mono text-2xs">
                    <span className="inline-flex min-w-0 items-center gap-1 truncate text-emerald-300">
                      <GitBranch className="h-3 w-3 shrink-0" />
                      <span className="truncate">{t.branch_name || t.task_id}</span>
                    </span>
                    <span className="shrink-0 text-[var(--lb-text-dim)]">{t.status}</span>
                  </div>
                  <p className="mt-1 line-clamp-2 text-xs text-[var(--lb-text)]">{t.objective}</p>
                  {t.author_family && (
                    <p className="mt-1 font-mono text-2xs text-[color:var(--lb-accent)]/85">
                      {tm('author')}:{t.author_family} · round:{t.review_round}
                    </p>
                  )}
                </button>
              ))}
            </div>
          )}
        </section>

        <section className="neu-card min-w-0 overflow-hidden rounded-2xl p-4 lg:col-span-8">
          <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
            <div className="flex min-w-0 items-center gap-2">
              <FileCode2 className="h-4 w-4 shrink-0 text-[color:var(--lb-accent)]" />
              <h2 className="truncate font-mono text-2xs font-semibold uppercase tracking-[0.12em] text-[var(--lb-text)]">
                {tm('unifiedDiff')} {diff?.branch_name ? `· ${diff.branch_name}` : ''}
              </h2>
            </div>
            {diff && (
              <span className="font-mono text-2xs text-[var(--lb-text-dim)] tabular-nums">
                {tm('filesCount', { n: diff.files_changed.length })}{diff.truncated ? tm('truncated') : ''}
              </span>
            )}
          </div>

          {loading ? (
            <div className="neu-well h-56 animate-pulse rounded-xl" />
          ) : !diff || !diff.patch ? (
            <p className="neu-well rounded-xl py-12 text-center text-xs text-[var(--lb-text-dim)]">
              {tm('noChanges')}
            </p>
          ) : (
            <div className="neu-well max-h-[64vh] overflow-auto rounded-xl p-3 font-mono text-xs leading-5">
              {diff.patch.split('\n').map((line, i) => {
                let cls = 'text-[var(--lb-text)]';
                if (line.startsWith('+++') || line.startsWith('---'))
                  cls = 'font-semibold text-[color:var(--lb-gold-hi)]';
                else if (line.startsWith('@@')) cls = 'bg-[color:var(--lb-accent)]/10 text-[color:var(--lb-accent)]';
                else if (line.startsWith('+')) cls = 'bg-emerald-500/12 text-emerald-300';
                else if (line.startsWith('-')) cls = 'bg-rose-500/12 text-rose-300';
                return (
                  <div key={i} className={`whitespace-pre ${cls}`}>
                    {line || ' '}
                  </div>
                );
              })}
            </div>
          )}
        </section>
      </div>
    </div>
  );
}

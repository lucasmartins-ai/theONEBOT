import { useEffect, useState } from 'react';
import { api, type TaskDiff, type TaskItem } from '../api/client';
import { useT } from '../i18n';
import { friendlyTaskStatus } from '../utils/humanize';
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
          <h2 className="mb-3 lb-section-title">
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
                  <p className="line-clamp-2 text-xs text-[var(--lb-text)]">{t.objective}</p>
                  <div className="mt-1 flex items-center justify-between gap-3 text-2xs text-[var(--lb-text-dim)]">
                    <span className="lb-code min-w-0 truncate">{t.branch_name || t.task_id}</span>
                    <span className="shrink-0">{friendlyTaskStatus(t.status)}</span>
                  </div>
                </button>
              ))}
            </div>
          )}
        </section>

        <section className="neu-card min-w-0 overflow-hidden rounded-2xl p-4 lg:col-span-8">
          <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
            <div className="min-w-0">
              <h2 className="lb-section-title">{tm('unifiedDiff')}</h2>
              {diff?.branch_name && (
                <p className="lb-code truncate text-xs text-[var(--lb-text-dim)]">{diff.branch_name}</p>
              )}
            </div>
            {diff && (
              <span className="text-2xs text-[var(--lb-text-dim)] tabular-nums">
                {tm(diff.truncated ? 'filesCountTruncated' : 'filesCount', {
                  n: diff.files_changed.length,
                })}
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
                  cls = 'font-semibold text-[var(--lb-text)]';
                else if (line.startsWith('@@')) cls = 'text-[var(--lb-text-dim)]';
                else if (line.startsWith('+')) cls = 'lb-diff-add';
                else if (line.startsWith('-')) cls = 'lb-diff-del';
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

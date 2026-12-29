import { useCallback, useEffect, useMemo, useState } from 'react';
import { Clock, Play, RefreshCw } from 'lucide-react';
import { api, type CronItem, type ProjectInfo } from '../../api/client';
import { getLocale, useT } from '../../i18n';
import { swarmMsg } from '../../i18n/messages/swarm';

interface ProjectRoutinesPanelProps {
  project: ProjectInfo;
  liveEventVersion: number;
}

function formatEpoch(sec?: number | null): string {
  if (!sec) return '-';
  try {
    return new Date(sec * 1000).toLocaleString(getLocale(), {
      month: 'short',
      day: '2-digit',
      hour: '2-digit',
      minute: '2-digit',
    });
  } catch {
    return '-';
  }
}

export function ProjectRoutinesPanel({ project, liveEventVersion }: ProjectRoutinesPanelProps) {
  const t = useT(swarmMsg);
  const [crons, setCrons] = useState<CronItem[]>([]);
  const [loading, setLoading] = useState(false);
  const [showAll, setShowAll] = useState(false);
  const [runningId, setRunningId] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const res = await api.crons();
      setCrons(res.crons);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load, liveEventVersion]);

  const visible = useMemo(() => {
    if (showAll) return crons;
    return crons.filter((c) => c.project_id === project.project_id);
  }, [crons, showAll, project.project_id]);

  const runNow = async (cronId: string) => {
    setRunningId(cronId);
    setError(null);
    try {
      await api.runCron(cronId);
      void load();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setRunningId((cur) => (cur === cronId ? null : cur));
    }
  };

  return (
    <div className="lb-scroll-y flex-1 px-3 py-4 sm:px-6">
      <div className="mx-auto max-w-4xl space-y-4">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <h2 className="text-sm font-semibold">{t('routinesTitle')}</h2>
          <div className="flex items-center gap-2">
            <button
              type="button"
              onClick={() => setShowAll((v) => !v)}
              aria-pressed={showAll}
              className="lb-pick text-xs"
            >
              {showAll ? t('routinesProjectOnly') : t('routinesShowAll')}
            </button>
            <button
              type="button"
              onClick={() => void load()}
              aria-label={t('routinesTitle')}
              className="neu-btn inline-flex h-8 w-8 items-center justify-center rounded-[var(--lb-radius-btn)] lb-text-muted"
            >
              <RefreshCw className={`h-3.5 w-3.5 ${loading ? 'animate-spin' : ''}`} />
            </button>
          </div>
        </div>

        {error && (
          <div className="lb-badge-err rounded-[var(--lb-radius-btn)] border px-3 py-2 text-xs">
            {error}
          </div>
        )}

        {visible.length === 0 ? (
          <div className="neu-panel rounded-[var(--lb-radius-card)] p-8 text-center">
            <Clock className="mx-auto h-7 w-7 lb-text-dim" />
            <p className="mt-2 text-xs lb-text-muted">
              {t('routinesEmpty', { project: project.name || project.project_id })}
            </p>
          </div>
        ) : (
          <div className="space-y-2.5">
            {visible.map((c) => {
              const ok = c.last_status === 'DONE' || c.last_status === 'ok';
              const failed = c.last_status && !ok && c.last_status !== 'RUNNING';
              const dotClass = !c.enabled
                ? 'bg-[var(--lb-text-dim)]'
                : failed
                  ? 'bg-rose-400'
                  : ok
                    ? 'bg-emerald-400'
                    : 'bg-[color:var(--lb-accent)]';
              return (
                <article
                  key={c.cron_id}
                  className="neu-card flex flex-col justify-between gap-3 rounded-[var(--lb-radius-card)] p-3.5 sm:flex-row sm:items-center"
                >
                  <div className="min-w-0 flex-1">
                    <div className="flex flex-wrap items-center gap-2">
                      <span className={`h-2 w-2 shrink-0 rounded-full ${dotClass}`} aria-hidden="true" />
                      <h3 className="truncate text-sm font-semibold">{c.name}</h3>
                      <span className="font-mono text-2xs lb-text-dim">{c.kind}</span>
                      <span className="font-mono text-2xs lb-text-accent">{c.schedule_expr}</span>
                      {c.project_id && (
                        <span className="font-mono text-2xs lb-text-muted">{c.project_id}</span>
                      )}
                    </div>
                    {c.last_output_preview && (
                      <p className="mt-1 line-clamp-2 font-mono text-2xs lb-text-muted">
                        {c.last_output_preview}
                      </p>
                    )}
                    <div className="mt-1.5 flex flex-wrap gap-x-4 gap-y-1 font-mono text-2xs lb-text-dim tabular-nums">
                      <span>
                        {t('routinesLastStatus')}: {c.last_status ?? '-'} ({formatEpoch(c.last_run_at)})
                      </span>
                      <span>
                        {t('routinesNextRun')}: {formatEpoch(c.next_run_at)}
                      </span>
                    </div>
                  </div>
                  <button
                    type="button"
                    disabled={runningId === c.cron_id}
                    onClick={() => void runNow(c.cron_id)}
                    className="neu-btn inline-flex shrink-0 items-center gap-1.5 rounded-[var(--lb-radius-btn)] px-3 py-1.5 font-mono text-xs lb-text-accent disabled:opacity-45"
                  >
                    <Play className="h-3.5 w-3.5" />
                    <span>{runningId === c.cron_id ? t('routinesRunning') : t('routinesRunNow')}</span>
                  </button>
                </article>
              );
            })}
          </div>
        )}
      </div>
    </div>
  );
}

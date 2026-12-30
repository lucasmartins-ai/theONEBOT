import { useCallback, useEffect, useState } from 'react';
import { AlertTriangle, BookOpen, Plus } from 'lucide-react';
import type { ProjectInfo } from '../../api/client';
import { swarmApi, type ProjectRulesInfo } from '../../api/swarm';
import { useT } from '../../i18n';
import { swarmMsg } from '../../i18n/messages/swarm';

interface ProjectRulesPanelProps {
  project: ProjectInfo;
}

export function ProjectRulesPanel({ project }: ProjectRulesPanelProps) {
  const t = useT(swarmMsg);
  const [info, setInfo] = useState<ProjectRulesInfo | null>(null);
  const [loading, setLoading] = useState(false);
  const [ruleText, setRuleText] = useState('');
  const [targetFile, setTargetFile] = useState<'AGENTS.md' | 'CLAUDE.md'>('AGENTS.md');
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const data = await swarmApi.getProjectRules(project.project_id);
      setInfo(data);
      if (data.filename === 'AGENTS.md' || data.filename === 'CLAUDE.md') {
        setTargetFile(data.filename);
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setLoading(false);
    }
  }, [project.project_id]);

  useEffect(() => {
    void load();
  }, [load]);

  const handleAppend = async (e: React.FormEvent) => {
    e.preventDefault();
    const trimmed = ruleText.trim();
    if (!trimmed || saving) return;
    setSaving(true);
    setError(null);
    try {
      const updated = await swarmApi.appendProjectRule(project.project_id, trimmed, targetFile);
      setInfo(updated);
      setRuleText('');
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setSaving(false);
    }
  };

  return (
    <div className="lb-scroll-y flex-1 px-3 py-4 sm:px-6">
      <div className="mx-auto max-w-4xl space-y-4">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2">
            <BookOpen className="h-4 w-4 lb-text-accent" />
            <h2 className="text-sm font-semibold">{t('rulesTitle')}</h2>
          </div>
          {info && (
            <span className="font-mono text-2xs lb-text-muted tabular-nums">
              {info.filename} · {t('rulesLineCount', { n: info.line_count })}
            </span>
          )}
        </div>

        {info?.over_80_lines && (
          <div className="lb-badge-warn flex items-start gap-2 rounded-[var(--lb-radius-btn)] border px-3 py-2 text-xs">
            <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0" />
            <p>{t('rulesOver80Warning', { n: info.line_count })}</p>
          </div>
        )}

        {error && (
          <div className="lb-badge-err rounded-[var(--lb-radius-btn)] border px-3 py-2 text-xs">
            {error}
          </div>
        )}

        <form onSubmit={handleAppend} className="neu-card space-y-3 rounded-[var(--lb-radius-card)] p-4">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <label htmlFor="project-rule-input" className="text-xs font-medium lb-text">
              {t('rulesAddLabel')}
            </label>
            <div className="neu-well inline-flex rounded-[var(--lb-radius-btn)] p-0.5 font-mono text-2xs">
              {(['AGENTS.md', 'CLAUDE.md'] as const).map((file) => (
                <button
                  key={file}
                  type="button"
                  aria-pressed={targetFile === file}
                  onClick={() => setTargetFile(file)}
                  className={`rounded-[calc(var(--lb-radius-btn)-2px)] px-2 py-0.5 transition ${
                    targetFile === file ? 'neu-active lb-text-accent font-semibold' : 'lb-text-muted'
                  }`}
                >
                  {file}
                </button>
              ))}
            </div>
          </div>

          <textarea
            id="project-rule-input"
            rows={2}
            value={ruleText}
            onChange={(e) => setRuleText(e.target.value)}
            placeholder={t('rulesAddPlaceholder')}
            className="neu-well w-full resize-y rounded-[var(--lb-radius-btn)] p-2.5 font-mono text-xs focus:border-[color:var(--lb-accent)]/45 focus:outline-none"
          />
          <div className="flex items-center justify-end">
            <button
              type="submit"
              disabled={!ruleText.trim() || saving}
              className="neu-btn-gold inline-flex items-center gap-1.5 rounded-[var(--lb-radius-btn)] px-3.5 py-1.5 text-xs font-semibold disabled:opacity-45"
            >
              <Plus className="h-3.5 w-3.5" />
              <span>{saving ? t('rulesSaving') : t('rulesAddButton')}</span>
            </button>
          </div>
        </form>

        <section className="neu-well rounded-[var(--lb-radius-card)] p-4">
          {loading && !info ? (
            <div className="h-40 animate-pulse rounded-[var(--lb-radius-btn)] bg-[var(--lb-surface)]" />
          ) : info && !info.exists ? (
            <p className="py-8 text-center font-mono text-xs lb-text-dim">
              {t('rulesNotCreatedYet', { file: info.filename })}
            </p>
          ) : (
            <pre className="max-h-[55vh] overflow-auto whitespace-pre-wrap break-words font-mono text-xs leading-relaxed lb-text">
              {info?.content}
            </pre>
          )}
        </section>
      </div>
    </div>
  );
}

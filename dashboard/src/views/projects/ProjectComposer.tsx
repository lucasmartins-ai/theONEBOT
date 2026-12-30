import { useEffect, useRef, useState } from 'react';
import { ArrowUp, GitFork, Sparkles } from 'lucide-react';
import type { ExternalSource, ProjectInfo } from '../../api/client';
import type { SwarmAutonomyMode, SwarmSnapshot } from '../../api/swarm';
import { useT } from '../../i18n';
import { swarmMsg } from '../../i18n/messages/swarm';
import { swarmStore } from '../../live/swarmStore';

export type ComposerMode = 'chat' | 'plan' | 'swarm';

interface ParsedPrompt {
  cleanText: string;
  sourceHint: string | null;
  externalSource: ExternalSource | null;
}

const TOKEN_TO_SOURCE: Record<string, { hint: string; external: ExternalSource | null }> = {
  '@claude': { hint: 'claude', external: 'claude-code' },
  '@codex': { hint: 'codex', external: 'codex-cli' },
  '@grok': { hint: 'grok', external: 'grok-build' },
  '@antigravity': { hint: 'antigravity', external: 'antigravity' },
  '@agy': { hint: 'antigravity', external: 'antigravity' },
  '@gemini': { hint: 'antigravity', external: 'antigravity' },
  '@auto': { hint: 'auto', external: null },
};

export function parseDelegationTokens(raw: string): ParsedPrompt {
  let sourceHint: string | null = null;
  let externalSource: ExternalSource | null = null;
  const kept: string[] = [];
  for (const part of raw.split(/\s+/)) {
    const key = part.toLowerCase();
    if (key in TOKEN_TO_SOURCE) {
      sourceHint = TOKEN_TO_SOURCE[key].hint;
      externalSource = TOKEN_TO_SOURCE[key].external;
      continue;
    }
    if (part.length > 0) kept.push(part);
  }
  return {
    cleanText: kept.join(' ').trim(),
    sourceHint,
    externalSource,
  };
}

interface ProjectComposerProps {
  project: ProjectInfo;
  autonomyMode: SwarmAutonomyMode;
  defaultSource: ExternalSource;
  defaultMode?: ComposerMode;
  onSendChat: (text: string, source: ExternalSource) => void;
  onSwarmCreated: (snap: SwarmSnapshot) => void;
}

export function ProjectComposer({
  project,
  autonomyMode,
  defaultSource,
  defaultMode = 'chat',
  onSendChat,
  onSwarmCreated,
}: ProjectComposerProps) {
  const t = useT(swarmMsg);
  const [mode, setMode] = useState<ComposerMode>(defaultMode);
  const [text, setText] = useState('');
  const [concurrency, setConcurrency] = useState(3);
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const textareaRef = useRef<HTMLTextAreaElement | null>(null);

  useEffect(() => {
    setMode(defaultMode);
  }, [defaultMode]);

  useEffect(() => {
    const el = textareaRef.current;
    if (!el) return;
    el.style.height = 'auto';
    el.style.height = el.scrollHeight > 0 ? `${Math.min(el.scrollHeight, 128)}px` : '';
  }, [text, mode]);

  const friendlyName = project.name || project.project_id;
  const isGit = project.is_git_repo !== false;

  const submit = async () => {
    const parsed = parseDelegationTokens(text);
    const body = parsed.cleanText;
    if (!body || submitting) return;
    setError(null);

    if (mode === 'chat') {
      const targetSource = parsed.externalSource ?? defaultSource;
      setText('');
      onSendChat(body, targetSource);
      return;
    }

    if (!isGit) {
      setError(t('composerGitRequired'));
      return;
    }

    setSubmitting(true);
    try {
      const snap = await swarmStore.createSwarm(project.project_id, {
        goal: body,
        autonomy_mode: mode === 'plan' ? 'assisted' : autonomyMode,
        max_concurrency: concurrency,
        auto_start: mode === 'swarm' && autonomyMode === 'auto',
        source_hint: parsed.sourceHint,
      });
      setText('');
      onSwarmCreated(snap);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setSubmitting(false);
    }
  };

  const placeholder =
    mode === 'chat'
      ? t('composerPlaceholderChat', { project: friendlyName })
      : mode === 'plan'
        ? t('composerPlaceholderPlan', { project: friendlyName })
        : t('composerPlaceholderSwarm', { project: friendlyName });

  const submitLabel =
    mode === 'chat'
      ? t('composerSubmitChat')
      : mode === 'plan'
        ? t('composerSubmitPlan')
        : t('composerSubmitSwarm');

  return (
    <section className="border-b border-[var(--lb-border)] bg-[var(--lb-surface)] px-3 py-2.5 sm:px-5">
      <div className="mx-auto flex max-w-5xl flex-col gap-2">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="neu-well inline-flex rounded-[var(--lb-radius-btn)] p-0.5 font-mono text-2xs">
            {(
              [
                ['chat', t('composerModeChat')],
                ['plan', t('composerModePlan')],
                ['swarm', t('composerModeSwarm')],
              ] as const
            ).map(([key, label]) => (
              <button
                key={key}
                type="button"
                aria-pressed={mode === key}
                onClick={() => setMode(key)}
                className={`rounded-[calc(var(--lb-radius-btn)-2px)] px-2.5 py-1 transition ${
                  mode === key
                    ? 'neu-active lb-text-accent font-semibold'
                    : 'lb-text-muted hover:text-[var(--lb-text)]'
                }`}
              >
                {label}
              </button>
            ))}
          </div>

          {mode === 'swarm' && (
            <div className="flex items-center gap-2 font-mono text-2xs lb-text-muted">
              <span className="inline-flex items-center gap-1">
                <GitFork className="h-3 w-3 lb-text-accent" />
                {t('composerConcurrency')}
              </span>
              <div className="neu-well inline-flex rounded-[var(--lb-radius-btn)] p-0.5">
                {[1, 2, 3, 4].map((n) => (
                  <button
                    key={n}
                    type="button"
                    aria-pressed={concurrency === n}
                    onClick={() => setConcurrency(n)}
                    className={`rounded-[calc(var(--lb-radius-btn)-2px)] px-2 py-0.5 tabular-nums transition ${
                      concurrency === n ? 'neu-active lb-text-accent font-semibold' : 'lb-text-muted'
                    }`}
                  >
                    {n}
                  </button>
                ))}
              </div>
            </div>
          )}

          <span className="hidden font-mono text-2xs lb-text-dim md:inline">
            <Sparkles className="mr-1 inline h-3 w-3 lb-text-accent" />
            {t('composerHintKeys')}
          </span>
        </div>

        <form
          onSubmit={(e) => {
            e.preventDefault();
            void submit();
          }}
          className="neu-composer flex flex-col gap-2 rounded-[var(--lb-radius-card)] p-2 sm:flex-row sm:items-end"
        >
          <textarea
            ref={textareaRef}
            rows={2}
            value={text}
            onChange={(e) => setText(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === 'Enter' && !e.shiftKey && !e.nativeEvent.isComposing) {
                e.preventDefault();
                void submit();
              }
            }}
            placeholder={placeholder}
            className="max-h-32 min-h-[44px] flex-1 resize-none overflow-y-auto bg-transparent px-2 py-1.5 text-sm leading-snug focus:outline-none"
          />
          <button
            type="submit"
            disabled={!text.trim() || submitting}
            className="neu-btn-gold inline-flex min-h-[36px] shrink-0 items-center gap-1.5 rounded-[var(--lb-radius-btn)] px-3.5 text-xs font-semibold disabled:opacity-40"
          >
            <ArrowUp className="h-3.5 w-3.5" />
            <span>{submitLabel}</span>
          </button>
        </form>

        {error && (
          <p className="font-mono text-xs text-rose-300">{error}</p>
        )}
      </div>
    </section>
  );
}

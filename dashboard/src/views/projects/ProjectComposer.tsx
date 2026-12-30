import { useEffect, useRef, useState } from 'react';
import { SendIcon } from '../../components/icons/OnebotIcons';
import type { ExternalSource, ProjectInfo } from '../../api/client';
import type { SwarmAutonomyMode, SwarmSnapshot } from '../../api/swarm';
import { SwarmOptions } from './SwarmOptions';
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
  onChangeAutonomy: (mode: SwarmAutonomyMode) => void;
  defaultSource: ExternalSource;
  defaultMode?: ComposerMode;
  onSendChat: (text: string, source: ExternalSource) => void;
  onSwarmCreated: (snap: SwarmSnapshot) => void;
}

export function ProjectComposer({
  project,
  autonomyMode,
  onChangeAutonomy,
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
    <section className="mx-auto w-full max-w-[46rem] px-4 pt-4 sm:px-6">
      <form
        onSubmit={(e) => {
          e.preventDefault();
          void submit();
        }}
        className="neu-composer rounded-[12px] p-2"
      >
        <textarea
          ref={textareaRef}
          rows={2}
          value={text}
          aria-label={placeholder}
          onChange={(e) => setText(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === 'Enter' && !e.shiftKey && !e.nativeEvent.isComposing) {
              e.preventDefault();
              void submit();
            }
          }}
          placeholder={placeholder}
          className="block max-h-32 min-h-[52px] w-full resize-none overflow-y-auto bg-transparent px-2 py-1.5 text-[16px] leading-[1.5] focus:outline-none sm:text-sm"
        />
        <div className="mt-1 flex items-end gap-2">
          <div className="flex min-w-0 flex-1 flex-wrap items-center gap-x-1">
            <select
              aria-label={t('composerModeLabel')}
              value={mode}
              onChange={(e) => setMode(e.target.value as ComposerMode)}
              className="lb-select"
            >
              <option value="swarm">{t('composerModeSwarm')}</option>
              <option value="plan">{t('composerModePlan')}</option>
              <option value="chat">{t('composerModeChat')}</option>
            </select>
            {mode === 'swarm' && (
              <SwarmOptions
                autonomy={autonomyMode}
                concurrency={concurrency}
                onAutonomy={onChangeAutonomy}
                onConcurrency={setConcurrency}
              />
            )}
          </div>
          <button
            type="submit"
            disabled={!text.trim() || submitting}
            aria-label={submitLabel}
            title={submitLabel}
            className="lb-send"
          >
            <SendIcon size={18} />
          </button>
        </div>
      </form>

      {error && (
        <p role="alert" className="mt-2 text-sm text-[var(--lb-danger)]">
          {error}
        </p>
      )}
    </section>
  );
}

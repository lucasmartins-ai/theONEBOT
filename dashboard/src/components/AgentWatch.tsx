import { useEffect, useState, type CSSProperties, type ReactNode } from 'react';
import { ChevronDown } from 'lucide-react';
import type { TurnStep } from '../api/client';
import type { RingEyeState } from './RingEye';
import { getLang, translate, useT } from '../i18n';
import { agentWatchMsg, type AgentWatchKey } from '../i18n/messages/agentWatch';

/**
 * "Vigília": what the agent is doing right now, docked as a slim strip just above
 * the composer. One line by default (eye, headline, current step, timer, stop); the
 * step history opens on demand so the panel never eats the conversation. The live
 * reply itself streams into the message list, not here.
 */

const STATE_RGB: Record<RingEyeState, string> = {
  idle: '217,164,65',
  thinking: '217,164,65',
  writing: '217,164,65',
  acting: '217,164,65',
  done: '127,183,126',
  approval: '143,180,232',
  error: '224,85,58',
  quota: '201,140,72',
  offline: '138,129,116',
};

type Verb = { past: string; now: string };

type VerbKind = 'Look' | 'Read' | 'Edit' | 'Run' | 'Search' | 'Web' | 'Delegate' | 'Plan' | 'Use';

/** The bots' own tools are named `area.action`. */
const AREA_KIND: Record<string, VerbKind> = {
  'fs.read': 'Read',
  'fs.list': 'Look',
  'fs.search': 'Search',
  fs: 'Edit',
  shell: 'Run',
  cli: 'Run',
  web: 'Web',
  browser: 'Web',
  agent: 'Delegate',
};
const AREA_NAME: Record<string, AgentWatchKey> = {
  memory: 'areaMemory',
  cron: 'areaCron',
  goal: 'areaGoal',
  idea: 'areaIdea',
  feed: 'areaFeed',
  library: 'areaLibrary',
  whatsapp: 'areaWhatsapp',
  session: 'areaSession',
  git: 'areaGit',
  pc: 'areaPc',
};

function verbKind(tool: string): VerbKind {
  const t = tool.toLowerCase();
  if (t.includes('.')) return AREA_KIND[t] ?? AREA_KIND[t.split('.')[0]] ?? 'Use';
  if (t === 'read' || t === 'read_file' || t === 'view') return 'Read';
  if (['edit', 'multiedit', 'write', 'file_change', 'apply_patch', 'notebookedit', 'str_replace'].includes(t))
    return 'Edit';
  if (['bash', 'command_execution', 'shell', 'run_command', 'exec'].includes(t)) return 'Run';
  if (['grep', 'glob', 'search', 'ls', 'find'].includes(t)) return 'Search';
  if (t.startsWith('web') || t === 'web_search') return 'Web';
  if (t === 'task' || t === 'agent') return 'Delegate';
  if (t === 'todowrite' || t === 'todo_list') return 'Plan';
  return 'Use';
}

/** Resolved at call time; a component showing the result must also call `useT`/`useLang`. */
export function verbFor(tool: string): Verb {
  const kind = verbKind(tool);
  const area = AREA_NAME[tool.toLowerCase().split('.')[0]];
  // An MCP tool arrives as `mcp__server__action`.
  const name = tool.includes('.') && area ? translate(agentWatchMsg, area) : (tool.split('__').at(-1) ?? tool);
  const vars = { tool: name };
  return {
    past: translate(agentWatchMsg, `past${kind}`, vars),
    now: translate(agentWatchMsg, `now${kind}`, vars),
  };
}

/** Big headline for the current moment, in plain language of the current UI language. */
export function headlineFor(stage: string, last: TurnStep | undefined): string {
  if (stage === 'queued') return translate(agentWatchMsg, 'queuedSlot');
  if (stage === 'starting') return translate(agentWatchMsg, 'starting');
  if (stage === 'responding') return translate(agentWatchMsg, 'responding');
  if (!last) return translate(agentWatchMsg, 'thinking');
  const t = last.tool.toLowerCase();
  const target = (last.target ?? '').toLowerCase();
  const kind = verbKind(t);
  if (kind === 'Run') {
    if (/\b(test|vitest|jest|pytest|playwright)\b/.test(target)) return translate(agentWatchMsg, 'runningTests');
    if (/\b(build|tsc|compile|clippy)\b/.test(target)) return translate(agentWatchMsg, 'building');
    if (/\bgit\b/.test(target)) return translate(agentWatchMsg, 'workingWithGit');
    return translate(agentWatchMsg, 'runningCommand');
  }
  if (kind === 'Read') return translate(agentWatchMsg, 'readingCode');
  if (kind === 'Edit') return translate(agentWatchMsg, 'editingFiles');
  if (kind === 'Look') return translate(agentWatchMsg, 'lookingAround');
  if (kind === 'Search') return translate(agentWatchMsg, 'searchingCode');
  if (kind === 'Web') return translate(agentWatchMsg, 'searchingWeb');
  if (kind === 'Delegate') return translate(agentWatchMsg, 'delegating');
  if (kind === 'Plan') return translate(agentWatchMsg, 'planningSteps');
  return verbFor(last.tool).now;
}

export function eyeStateFor(stage: string, hasSteps: boolean): RingEyeState {
  if (stage === 'tool' && hasSteps) return 'acting';
  return 'thinking';
}

export function formatElapsed(totalSec: number): string {
  const s = Math.max(0, Math.floor(totalSec));
  if (s < 60) return `${s}s`;
  const m = Math.floor(s / 60);
  if (m < 60) return `${m}m ${String(s % 60).padStart(2, '0')}s`;
  return `${Math.floor(m / 60)}h ${String(m % 60).padStart(2, '0')}m`;
}

function formatStepMs(ms: number): string {
  if (ms < 1000) {
    const sec = (Math.max(ms, 100) / 1000).toFixed(1);
    return `${getLang() === 'pt' ? sec.replace('.', ',') : sec}s`;
  }
  return formatElapsed(ms / 1000);
}

const doneGlyph = (
  <svg className="mt-[3px] h-3 w-3 shrink-0" viewBox="0 0 16 16" aria-hidden="true">
    <path d="M3.5 8.5l3 3 6-7" fill="none" stroke="currentColor" strokeWidth="1.8" className="lb-text-dim" />
  </svg>
);

const runGlyph = (
  <svg className="lb-watch-spin mt-[3px] h-3 w-3 shrink-0" viewBox="0 0 16 16" aria-hidden="true">
    <circle cx="8" cy="8" r="5.5" fill="none" stroke="rgb(var(--st))" strokeWidth="1.8" strokeDasharray="22 13" />
  </svg>
);

interface AgentWatchProps {
  state: RingEyeState;
  /** Who is working, perched on the strip's top edge. */
  face: ReactNode;
  headline: string;
  /** Unix seconds when the turn started; drives the live timer. */
  startedAtSec?: number;
  /** Fixed label instead of the live timer (e.g. "em 1m 12s" after it finished). */
  elapsedLabel?: string;
  /** Unix seconds when a paused turn goes on by itself; counts down in place of the timer. */
  resumeAtSec?: number;
  subline: string;
  steps?: TurnStep[];
  stepsDropped?: number;
  /** Short detail line (e.g. the error of a failed run). Live replies stream in the chat, not here. */
  tail?: string | null;
  /** Messages waiting to be sent after this turn, shown as a counter. */
  queuedCount?: number;
  onStop?: () => void;
  stopping?: boolean;
  /** Extra block (approval card, error detail) rendered under the strip; always visible. */
  children?: ReactNode;
}

const MAX_LISTED_STEPS = 12;

export function AgentWatch({
  state,
  face,
  headline,
  startedAtSec,
  elapsedLabel,
  resumeAtSec,
  subline,
  steps = [],
  stepsDropped = 0,
  tail,
  queuedCount = 0,
  onStop,
  stopping,
  children,
}: AgentWatchProps) {
  const t = useT(agentWatchMsg);
  const [open, setOpen] = useState(false);
  const [nowMs, setNowMs] = useState(() => Date.now());
  const ticking = (startedAtSec !== undefined || resumeAtSec !== undefined) && !elapsedLabel;
  useEffect(() => {
    if (!ticking) return;
    const id = window.setInterval(() => setNowMs(Date.now()), 1000);
    return () => window.clearInterval(id);
  }, [ticking]);
  const elapsedSec = startedAtSec !== undefined ? nowMs / 1000 - startedAtSec : undefined;
  const leftSec = resumeAtSec !== undefined ? resumeAtSec - nowMs / 1000 : undefined;
  const timeLabel =
    elapsedLabel ??
    (leftSec !== undefined
      ? leftSec >= 1
        ? t('backIn', { time: formatElapsed(leftSec) })
        : t('backNow')
      : elapsedSec !== undefined
        ? formatElapsed(elapsedSec)
        : null);
  const listed = steps.slice(-MAX_LISTED_STEPS);
  const older = stepsDropped + Math.max(0, steps.length - listed.length);
  const totalSteps = steps.length + stepsDropped;
  const last = steps[steps.length - 1];
  const activeIdx = state === 'acting' ? listed.length - 1 : -1;
  const style = { '--st': STATE_RGB[state] } as CSSProperties;
  const tailText = (tail ?? '').trim().replace(/\s+/g, ' ');
  const current =
    last && state === 'acting'
      ? `${verbFor(last.tool).now}${last.target ? ` ${last.target}` : ''}`
      : subline;

  return (
    <div className="lb-watch" style={style} data-state={state}>
      <section aria-label={t('ariaLabel')} className="@container flex min-w-0 items-center gap-2.5 px-2.5 py-1.5">
        <div className="lb-perch">{face}</div>
        <div className="min-w-0 flex-1">
          <div className="flex min-w-0 items-baseline gap-2">
            <h2 aria-live="polite" className="lb-text m-0 truncate text-[13.5px] font-semibold leading-5">
              {headline}
            </h2>
            {timeLabel && (
              <span
                role="timer"
                aria-live="off"
                className="shrink-0 font-mono text-[11.5px] tabular-nums"
                style={{ color: state === 'approval' ? undefined : 'rgb(var(--st))' }}
              >
                {timeLabel}
              </span>
            )}
            {queuedCount > 0 && (
              <span className="lb-text-muted shrink-0 text-[11.5px]">
                · {t('queued', { n: queuedCount })}
              </span>
            )}
          </div>
          <p className="lb-text-muted m-0 truncate text-[12px] leading-4" title={current}>
            {current}
          </p>
        </div>
        {totalSteps > 0 && (
          <button
            type="button"
            onClick={() => setOpen((v) => !v)}
            aria-expanded={open}
            className="lb-watch-chip shrink-0"
            title={open ? t('hideSteps') : t('showSteps')}
          >
            <span className="tabular-nums">{totalSteps}</span>
            <span className="hidden @lg:inline">{totalSteps === 1 ? t('step') : t('steps')}</span>
            <ChevronDown className={`h-3 w-3 transition-transform ${open ? 'rotate-180' : ''}`} />
          </button>
        )}
        {onStop && (
          <button type="button" onClick={onStop} disabled={stopping} className="lb-watch-chip lb-watch-stop shrink-0">
            {stopping ? t('stopping') : t('stop')}
          </button>
        )}
      </section>

      {open && listed.length > 0 && (
        <ol className="lb-watch-steps relative m-0 list-none px-3 pb-2 pt-0.5">
          {older > 0 && (
            <li className="lb-text-dim grid grid-cols-[12px_minmax(0,1fr)] gap-2.5 py-0.5 text-[12px]">
              <span />
              <span>
                +{older} {older === 1 ? t('stepBefore') : t('stepsBefore')}
              </span>
            </li>
          )}
          {listed.map((st, i) => {
            const active = i === activeIdx;
            const next = listed[i + 1];
            const dur = next ? next.at_ms - st.at_ms : active ? nowMs - st.at_ms : null;
            const verb = verbFor(st.tool);
            return (
              <li
                key={`${st.at_ms}-${i}`}
                className={`relative grid grid-cols-[12px_minmax(0,1fr)_auto] items-start gap-2.5 py-[3px] text-[12.5px] leading-[18px] ${
                  active ? 'lb-text' : 'lb-text-muted'
                }`}
              >
                {active ? runGlyph : doneGlyph}
                <span className="min-w-0 truncate">
                  <span className={active ? 'font-medium' : ''}>{st.held ? t(st.held) : active ? verb.now : verb.past}</span>
                  {st.target && <span className="font-mono text-[12px]"> {st.target}</span>}
                </span>
                <span
                  className="lb-text-dim font-mono text-2xs tabular-nums"
                  style={active ? { color: 'rgb(var(--st))' } : undefined}
                >
                  {dur !== null ? formatStepMs(dur) : ''}
                </span>
              </li>
            );
          })}
        </ol>
      )}

      {tailText && state !== 'approval' && (
        <p className="lb-watch-tail lb-text-muted mx-3 mb-2 mt-0 line-clamp-2 text-[12.5px] leading-relaxed">
          {tailText.length > 280 ? `${tailText.slice(0, 280)}…` : tailText}
        </p>
      )}

      {children && <div className="px-3 pb-2.5">{children}</div>}
    </div>
  );
}

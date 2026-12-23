import { useCallback, useEffect, useState } from 'react';
import {
  CheckCircle2,
  Circle,
  Copy,
  ExternalLink,
  HelpCircle,
  RefreshCw,
  Rocket,
  Smartphone,
} from 'lucide-react';
import { api, type OnboardingCli, type OnboardingStatus } from '../api/client';
import { useT } from '../i18n';
import { onboardingMsg } from '../i18n/messages/onboarding';

export const ONBOARDING_SEEN_KEY = 'theonebot_onboarding_seen_v1';

export function markOnboardingSeen(): void {
  try {
    localStorage.setItem(ONBOARDING_SEEN_KEY, '1');
  } catch {
    // Private mode: the checklist simply shows again next time.
  }
}

export function onboardingSeen(): boolean {
  try {
    return localStorage.getItem(ONBOARDING_SEEN_KEY) === '1';
  } catch {
    return true;
  }
}

/** Copy button with a short "copied" confirmation. */
export function CopyButton({ text, label }: { text: string; label?: string }) {
  const t = useT(onboardingMsg);
  const shownLabel = label ?? t('copy');
  const [copied, setCopied] = useState(false);
  return (
    <button
      type="button"
      onClick={() => {
        void navigator.clipboard?.writeText(text).then(
          () => {
            setCopied(true);
            window.setTimeout(() => setCopied(false), 1600);
          },
          () => setCopied(false),
        );
      }}
      className="neu-btn inline-flex min-h-[36px] pointer-coarse:min-h-[44px] shrink-0 items-center gap-1.5 px-3 py-1.5 text-xs font-medium"
      aria-label={`${shownLabel}: ${text}`}
    >
      <Copy aria-hidden="true" className="h-3.5 w-3.5 lb-text-accent" />
      {copied ? t('copied') : shownLabel}
    </button>
  );
}

function CommandLine({ cmd }: { cmd: string }) {
  return (
    <div className="flex min-w-0 items-center gap-2">
      <code className="neu-well min-w-0 flex-1 overflow-x-auto whitespace-nowrap rounded-lg px-3 py-2 font-mono text-xs">
        {cmd}
      </code>
      <CopyButton text={cmd} />
    </div>
  );
}

function CliRow({ cli }: { cli: OnboardingCli }) {
  const t = useT(onboardingMsg);
  const ready = cli.installed && cli.login === 'logged_in';
  const status = !cli.installed
    ? { text: t('notInstalled'), cls: 'lb-badge-neutral' }
    : cli.login === 'logged_in'
      ? { text: t('ready'), cls: 'lb-badge-ok' }
      : cli.login === 'logged_out'
        ? { text: t('needsLogin'), cls: 'lb-badge-warn' }
        : { text: t('loginUnchecked'), cls: 'lb-badge-accent' };

  return (
    <li className="neu-card min-w-0 p-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex min-w-0 items-center gap-2.5">
          {ready ? (
            <CheckCircle2 aria-hidden="true" className="h-5 w-5 shrink-0 text-emerald-400" />
          ) : cli.installed ? (
            <HelpCircle aria-hidden="true" className="h-5 w-5 shrink-0 text-amber-400" />
          ) : (
            <Circle aria-hidden="true" className="h-5 w-5 shrink-0 lb-text-dim" />
          )}
          <div className="min-w-0">
            <p className="text-sm font-semibold">{cli.name}</p>
            <p className="font-mono text-2xs lb-text-dim">
              {cli.binary}
              {cli.version ? ` · ${cli.version}` : ''}
            </p>
          </div>
        </div>
        <span className={`rounded-full border px-2.5 py-0.5 text-2xs font-medium ${status.cls}`}>
          {status.text}
        </span>
      </div>

      {!cli.installed && (
        <div className="mt-3 space-y-1.5">
          <p className="text-xs lb-text-muted">{t('installByPasting')}</p>
          <CommandLine cmd={cli.install_cmd} />
        </div>
      )}
      {cli.installed && cli.login !== 'logged_in' && (
        <div className="mt-3 space-y-1.5">
          <p className="text-xs lb-text-muted">
            {cli.login === 'logged_out' ? t('signInOpensBrowser') : t('signInIfNeeded')}
          </p>
          <CommandLine cmd={cli.login_cmd} />
        </div>
      )}
      <a
        href={cli.docs_url}
        target="_blank"
        rel="noreferrer noopener"
        className="mt-3 inline-flex items-center gap-1 text-xs lb-text-accent hover:underline"
      >
        {t('officialGuide')}
        <ExternalLink aria-hidden="true" className="h-3 w-3" />
      </a>
    </li>
  );
}

/**
 * First-run checklist: which coding CLIs are installed and signed in, with
 * copyable install/login commands, then a jump to phone access.
 */
export function OnboardingView({ onOpenRemote }: { onOpenRemote: () => void }) {
  const t = useT(onboardingMsg);
  const [status, setStatus] = useState<OnboardingStatus | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      setStatus(await api.onboarding());
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    markOnboardingSeen();
    void load();
  }, [load]);

  const clis = status?.clis ?? [];
  const readyCount = clis.filter((c) => c.installed && c.login === 'logged_in').length;
  const installedCount = clis.filter((c) => c.installed).length;

  return (
    <div className="lb-scroll-y h-full w-full min-w-0 px-3.5 py-4 pb-24 sm:px-6 sm:py-6 md:pb-8">
      <div className="mx-auto w-full min-w-0 max-w-3xl space-y-4">
        <div className="flex flex-wrap items-start justify-between gap-3 px-0.5">
          <div className="min-w-0">
            <h2 className="flex items-center gap-2 text-lg font-semibold tracking-[-0.015em] sm:text-xl">
              <Rocket aria-hidden="true" className="h-5 w-5 lb-text-accent" />
              {t('title')}
            </h2>
            <p className="mt-1 text-sm lb-text-muted">
              {t('intro')}
            </p>
          </div>
          <button
            type="button"
            onClick={() => void load()}
            disabled={loading}
            className="neu-btn inline-flex min-h-[44px] items-center gap-2 px-4 py-2 text-sm font-medium"
          >
            <RefreshCw aria-hidden="true" className={`h-4 w-4 ${loading ? 'animate-spin' : ''}`} />
            {t('recheck')}
          </button>
        </div>

        {error && (
          <p role="alert" className="lb-badge-err rounded-xl border px-3.5 py-2.5 text-sm">
            {t('checkFailed', { error })}
          </p>
        )}

        <section aria-labelledby="step-clis" className="space-y-3">
          <div className="flex items-baseline justify-between gap-2 px-0.5">
            <h3 id="step-clis" className="text-sm font-semibold">
              {t('stepClis')}
            </h3>
            {status && (
              <span className="text-xs lb-text-dim" role="status">
                {t('summary', { ready: readyCount, installed: installedCount, total: clis.length })}
              </span>
            )}
          </div>
          {!status && loading && (
            <p role="status" className="neu-card p-4 text-sm lb-text-muted">
              {t('searching')}
            </p>
          )}
          <ul className="grid grid-cols-1 gap-3 sm:grid-cols-2">
            {clis.map((cli) => (
              <CliRow key={cli.id} cli={cli} />
            ))}
          </ul>
          <p className="px-0.5 text-xs lb-text-dim">
            {t('privacyNote')}
          </p>
        </section>

        <section aria-labelledby="step-phone" className="neu-card space-y-3 p-4">
          <h3 id="step-phone" className="text-sm font-semibold">
            {t('stepPhone')}
          </h3>
          <p className="text-sm lb-text-muted">
            {t('phoneIntro')}
          </p>
          <button
            type="button"
            onClick={onOpenRemote}
            className="neu-btn-gold inline-flex min-h-[44px] items-center gap-2 px-4 py-2 text-sm font-semibold"
          >
            <Smartphone aria-hidden="true" className="h-4 w-4" />
            {t('setupPhone')}
          </button>
        </section>
      </div>
    </div>
  );
}

export default OnboardingView;

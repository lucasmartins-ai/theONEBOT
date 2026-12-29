import { useCallback, useEffect, useId, useMemo, useRef, useState, type FormEvent, type KeyboardEvent } from 'react';
import {
  Check,
  Copy,
  ExternalLink,
  FolderSync,
  KeyRound,
  Plus,
  RefreshCw,
  Server,
  Smartphone,
  Terminal,
  Trash2,
} from 'lucide-react';
import {
  api,
  type AccountKind,
  type AccountProvider,
  type AccountSummary,
  type LocalServerDiscovery,
  type OnboardingCli,
  type OnboardingStatus,
} from '../api/client';
import { useT } from '../i18n';
import { onboardingMsg } from '../i18n/messages/onboarding';

const SEEN_KEY = 'theonebot_onboarding_seen_v1';

export function markOnboardingSeen(): void {
  try {
    localStorage.setItem(SEEN_KEY, '1');
  } catch {
    // ignore storage errors
  }
}

export function onboardingSeen(): boolean {
  try {
    return localStorage.getItem(SEEN_KEY) === '1';
  } catch {
    return false;
  }
}

export function CopyButton({ text, label }: { text: string; label?: string }) {
  const t = useT(onboardingMsg);
  const [copied, setCopied] = useState(false);

  const onCopy = async () => {
    try {
      await navigator.clipboard.writeText(text);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1800);
    } catch {
      // ignore clipboard errors
    }
  };

  return (
    <button
      type="button"
      onClick={() => void onCopy()}
      className="neu-btn inline-flex items-center gap-1.5 rounded-lg px-2.5 py-1.5 font-mono text-xs text-[var(--lb-text)]"
    >
      {copied ? <Check className="h-3.5 w-3.5 text-emerald-400" /> : <Copy className="h-3.5 w-3.5" />}
      {label ?? (copied ? t('copied') : t('copy'))}
    </button>
  );
}

interface CliPreset {
  driver: string;
  label: string;
  defaultModel: string;
  supportsBrowserLogin: boolean;
  supportsIsolatedClaudeSync: boolean;
}

const CLI_PRESETS: CliPreset[] = [
  { driver: 'claude-code', label: 'Claude Code', defaultModel: 'default', supportsBrowserLogin: true, supportsIsolatedClaudeSync: true },
  { driver: 'codex-cli', label: 'Codex (OpenAI)', defaultModel: 'default', supportsBrowserLogin: true, supportsIsolatedClaudeSync: false },
  { driver: 'antigravity-cli', label: 'Antigravity (agy)', defaultModel: 'default', supportsBrowserLogin: true, supportsIsolatedClaudeSync: false },
  { driver: 'grok-build', label: 'Grok Build', defaultModel: 'default', supportsBrowserLogin: false, supportsIsolatedClaudeSync: false },
  { driver: 'gemini-cli', label: 'Gemini CLI', defaultModel: 'default', supportsBrowserLogin: false, supportsIsolatedClaudeSync: false },
];

interface ApiPreset {
  key: string;
  label: string;
  provider: AccountProvider;
  baseUrl: string;
  defaultModel: string;
}

const API_PRESETS: ApiPreset[] = [
  { key: 'anthropic', label: 'Anthropic', provider: 'anthropic', baseUrl: '', defaultModel: 'claude-sonnet-4-6' },
  { key: 'openai', label: 'OpenAI', provider: 'openai-compat', baseUrl: 'https://api.openai.com/v1', defaultModel: 'gpt-5.4' },
  { key: 'gemini', label: 'Google Gemini', provider: 'gemini', baseUrl: '', defaultModel: 'gemini-2.5-flash' },
  { key: 'openrouter', label: 'OpenRouter', provider: 'openai-compat', baseUrl: 'https://openrouter.ai/api/v1', defaultModel: 'anthropic/claude-sonnet-4.6' },
  { key: 'deepseek', label: 'DeepSeek', provider: 'openai-compat', baseUrl: 'https://api.deepseek.com/v1', defaultModel: 'deepseek-chat' },
  { key: 'groq', label: 'Groq', provider: 'openai-compat', baseUrl: 'https://api.groq.com/openai/v1', defaultModel: 'llama-3.3-70b-versatile' },
  { key: 'custom', label: 'OpenAI-compatible', provider: 'openai-compat', baseUrl: 'https://', defaultModel: '' },
];

function StatusDot({ ok, warn }: { ok: boolean; warn?: boolean }) {
  const color = ok
    ? 'bg-emerald-400'
    : warn
      ? 'bg-amber-400'
      : 'bg-zinc-500';
  return <span aria-hidden="true" className={`inline-block h-2 w-2 shrink-0 rounded-[2px] ${color}`} />;
}

function CliRow({ cli }: { cli: OnboardingCli }) {
  const t = useT(onboardingMsg);
  const cmd = cli.installed ? cli.login_cmd : cli.install_cmd;
  const dotOk = cli.installed && cli.login === 'logged_in';
  const dotWarn = cli.installed && cli.login !== 'logged_in';

  return (
    <div className="neu-well rounded-xl p-4 space-y-2.5">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-2.5 min-w-0">
          <StatusDot ok={dotOk} warn={dotWarn} />
          <div className="min-w-0">
            <div className="flex flex-wrap items-center gap-2">
              <span className="font-semibold text-[var(--lb-text)]">{cli.name}</span>
              {cli.version && (
                <span className="font-mono text-[11px] text-[var(--lb-text-dim)]">{cli.version}</span>
              )}
            </div>
            <p className="text-xs text-[var(--lb-text-dim)]">
              {!cli.installed
                ? t('notInstalled')
                : cli.login === 'logged_in'
                  ? t('ready')
                  : cli.login === 'logged_out'
                    ? t('needsLogin')
                    : t('loginUnchecked')}
            </p>
          </div>
        </div>
        <a
          href={cli.docs_url}
          target="_blank"
          rel="noreferrer"
          className="inline-flex items-center gap-1 text-xs text-[var(--lb-text-dim)] hover:text-[var(--lb-text)]"
        >
          {t('officialGuide')}
          <ExternalLink className="h-3 w-3" />
        </a>
      </div>

      {(!cli.installed || cli.login !== 'logged_in') && (
        <div className="space-y-1.5 pt-1">
          <p className="text-xs text-[var(--lb-text-dim)]">
            {!cli.installed
              ? t('installByPasting')
              : cli.login === 'logged_out'
                ? t('signInOpensBrowser')
                : t('signInIfNeeded')}
          </p>
          <div className="flex flex-wrap items-center gap-2">
            <code className="flex-1 min-w-[220px] rounded-lg border border-[var(--lb-border)] bg-[var(--lb-surface-deep)] px-3 py-2 font-mono text-xs text-[var(--lb-text)] overflow-x-auto">
              {cmd}
            </code>
            <CopyButton text={cmd} />
          </div>
        </div>
      )}
    </div>
  );
}

interface Props {
  onOpenRemote: () => void;
  onAccountsChanged?: () => void;
}

export function OnboardingView({ onOpenRemote, onAccountsChanged }: Props) {
  const t = useT(onboardingMsg);
  const uid = useId();

  const [status, setStatus] = useState<OnboardingStatus | null>(null);
  const [cliLoading, setCliLoading] = useState(true);
  const [cliError, setCliError] = useState<string | null>(null);

  const [accounts, setAccounts] = useState<AccountSummary[]>([]);
  const [availableRoles, setAvailableRoles] = useState<string[]>([]);
  const [accountsLoading, setAccountsLoading] = useState(true);
  const [statusMessage, setStatusMessage] = useState<{ kind: 'ok' | 'err'; text: string } | null>(null);

  const [showAddForm, setShowAddForm] = useState(false);
  const [activeTab, setActiveTab] = useState<AccountKind>('cli_sub');
  const tabRefs = useRef<Array<HTMLButtonElement | null>>([]);

  // Account per-row action states
  const [busyAccountId, setBusyAccountId] = useState<string | null>(null);
  const [confirmDeleteId, setConfirmDeleteId] = useState<string | null>(null);
  const [loginPrompt, setLoginPrompt] = useState<{
    id: string;
    authUrl?: string | null;
    deviceCode?: string | null;
    loginCmd?: string | null;
    error?: string | null;
  } | null>(null);
  const [rowDetails, setRowDetails] = useState<Record<string, { ok: boolean; text: string }>>({});
  const pollTimerRef = useRef<number | null>(null);

  // Add account shared + tab state
  const [accountId, setAccountId] = useState('');
  const [selectedRoles, setSelectedRoles] = useState<string[]>([]);
  const [makePrimary, setMakePrimary] = useState(false);
  const [submitting, setSubmitting] = useState(false);
  const [formError, setFormError] = useState<string | null>(null);

  // CLI tab state
  const [cliDriver, setCliDriver] = useState<string>('claude-code');
  const [profileMode, setProfileMode] = useState<'default' | 'isolated'>('isolated');
  const [seatSlug, setSeatSlug] = useState('work');
  const [emailHint, setEmailHint] = useState('');
  const [shareFromDefault, setShareFromDefault] = useState(true);

  // API Key tab state
  const [apiPresetKey, setApiPresetKey] = useState('anthropic');
  const [apiProvider, setApiProvider] = useState<AccountProvider>('anthropic');
  const [apiModel, setApiModel] = useState('claude-sonnet-4-6');
  const [apiKey, setApiKey] = useState('');
  const [showApiKey, setShowApiKey] = useState(false);
  const [apiBaseUrl, setApiBaseUrl] = useState('');
  const [dailyCapUsd, setDailyCapUsd] = useState('');
  const [apiTouched, setApiTouched] = useState<{ model?: boolean; key?: boolean }>({});

  // Local Model tab state
  const [localServers, setLocalServers] = useState<LocalServerDiscovery[] | null>(null);
  const [localDiscovering, setLocalDiscovering] = useState(false);
  const [localBaseUrl, setLocalBaseUrl] = useState('http://127.0.0.1:11434/v1');
  const [localModel, setLocalModel] = useState('');
  const [localTouched, setLocalTouched] = useState<{ model?: boolean; url?: boolean }>({});

  const stopLoginPoll = useCallback(() => {
    if (pollTimerRef.current !== null) {
      window.clearInterval(pollTimerRef.current);
      pollTimerRef.current = null;
    }
  }, []);

  useEffect(() => () => stopLoginPoll(), [stopLoginPoll]);

  const loadAccounts = useCallback(async () => {
    setAccountsLoading(true);
    try {
      const res = await api.accounts();
      setAccounts(res.accounts);
      setAvailableRoles(res.available_roles);
      setSelectedRoles((prev) => {
        if (prev.length > 0) return prev;
        const preferred = ['chat', 'coder', 'fast'].filter((r) => res.available_roles.includes(r));
        return preferred.length > 0 ? preferred : res.available_roles.slice(0, 2);
      });
    } catch (e) {
      setStatusMessage({
        kind: 'err',
        text: e instanceof Error ? e.message : String(e),
      });
    } finally {
      setAccountsLoading(false);
    }
  }, []);

  const loadOnboarding = useCallback(async () => {
    setCliLoading(true);
    setCliError(null);
    try {
      const s = await api.onboarding();
      setStatus(s);
    } catch (e) {
      setCliError(e instanceof Error ? e.message : String(e));
    } finally {
      setCliLoading(false);
    }
  }, []);

  const refreshAll = useCallback(async () => {
    await Promise.all([loadAccounts(), loadOnboarding()]);
  }, [loadAccounts, loadOnboarding]);

  useEffect(() => {
    markOnboardingSeen();
    void refreshAll();
  }, [refreshAll]);

  const startLoginWatch = useCallback(
    (id: string) => {
      stopLoginPoll();
      let tries = 0;
      pollTimerRef.current = window.setInterval(() => {
        tries += 1;
        if (tries > 20) {
          stopLoginPoll();
          return;
        }
        void api
          .checkAccount(id)
          .then((res) => {
            if (res.ok && res.login === 'logged_in') {
              stopLoginPoll();
              setLoginPrompt(null);
              setStatusMessage({
                kind: 'ok',
                text: t('statusLoginReady').replace('{id}', id),
              });
              setRowDetails((prev) => ({
                ...prev,
                [id]: { ok: true, text: res.version ? `${t('ready')} · ${res.version}` : t('ready') },
              }));
              onAccountsChanged?.();
              void refreshAll();
            }
          })
          .catch(() => {});
      }, 3000);
    },
    [onAccountsChanged, refreshAll, stopLoginPoll, t],
  );

  const handleBrowserLogin = async (acc: AccountSummary, email?: string) => {
    setBusyAccountId(acc.id);
    setStatusMessage(null);
    try {
      const res = await api.loginAccount(acc.id, email ? { email } : {});
      if (res.completed) {
        await refreshAll();
        onAccountsChanged?.();
        setStatusMessage({ kind: 'ok', text: t('statusLoginReady').replace('{id}', acc.id) });
      } else if (res.started) {
        setLoginPrompt({
          id: acc.id,
          authUrl: res.auth_url,
          deviceCode: res.device_code,
          loginCmd: res.login_cmd ?? acc.login_cmd,
        });
        setStatusMessage({
          kind: 'ok',
          text: t('statusLoginStarted').replace('{id}', acc.id),
        });
        startLoginWatch(acc.id);
      } else {
        setLoginPrompt({
          id: acc.id,
          loginCmd: res.login_cmd ?? acc.login_cmd,
          error: res.error,
        });
      }
    } catch (e) {
      setStatusMessage({ kind: 'err', text: e instanceof Error ? e.message : String(e) });
    } finally {
      setBusyAccountId(null);
    }
  };

  const handleCheckAccount = async (id: string) => {
    setBusyAccountId(id);
    try {
      const res = await api.checkAccount(id);
      const detail = res.version
        ? `${res.status} · ${res.version}`
        : res.models && res.models.length > 0
          ? `${res.status} (${res.models.slice(0, 3).join(', ')})`
          : res.detail ?? res.status;
      setRowDetails((prev) => ({ ...prev, [id]: { ok: res.ok, text: detail } }));
      setStatusMessage({
        kind: res.ok ? 'ok' : 'err',
        text: (res.ok ? t('statusCheckOk') : t('statusCheckFail'))
          .replace('{id}', id)
          .replace('{detail}', detail),
      });
      if (res.ok) {
        onAccountsChanged?.();
        await refreshAll();
      }
    } catch (e) {
      setStatusMessage({ kind: 'err', text: e instanceof Error ? e.message : String(e) });
    } finally {
      setBusyAccountId(null);
    }
  };

  const handleSyncProjects = async (id: string) => {
    setBusyAccountId(id);
    try {
      const res = await api.syncAccountProjects(id);
      setStatusMessage({
        kind: 'ok',
        text: t('statusSyncDone')
          .replace('{id}', id)
          .replace('{workspaces}', String(res.trusted_workspaces))
          .replace('{memories}', String(res.linked_memories)),
      });
      await loadAccounts();
      onAccountsChanged?.();
    } catch (e) {
      setStatusMessage({ kind: 'err', text: e instanceof Error ? e.message : String(e) });
    } finally {
      setBusyAccountId(null);
    }
  };

  const handleDeleteAccount = async (id: string) => {
    setBusyAccountId(id);
    setConfirmDeleteId(null);
    try {
      await api.deleteAccount(id);
      setStatusMessage({ kind: 'ok', text: t('statusDeleted').replace('{id}', id) });
      await refreshAll();
      onAccountsChanged?.();
    } catch (e) {
      setStatusMessage({ kind: 'err', text: e instanceof Error ? e.message : String(e) });
    } finally {
      setBusyAccountId(null);
    }
  };

  const handleDiscoverLocal = async () => {
    setLocalDiscovering(true);
    try {
      const res = await api.discoverLocalModels();
      setLocalServers(res.servers);
      const firstReady = res.servers.find((s) => s.reachable);
      if (firstReady) {
        setLocalBaseUrl(firstReady.base_url);
        if (firstReady.models.length > 0 && !localModel.trim()) {
          setLocalModel(firstReady.models[0]);
        }
      }
    } catch (e) {
      setFormError(e instanceof Error ? e.message : String(e));
    } finally {
      setLocalDiscovering(false);
    }
  };

  const toggleRole = (role: string) => {
    setSelectedRoles((prev) =>
      prev.includes(role) ? prev.filter((r) => r !== role) : [...prev, role],
    );
  };

  const selectApiPreset = (preset: ApiPreset) => {
    setApiPresetKey(preset.key);
    setApiProvider(preset.provider);
    setApiBaseUrl(preset.baseUrl);
    if (preset.defaultModel) setApiModel(preset.defaultModel);
    setFormError(null);
  };

  const activeCliPreset = useMemo(
    () => CLI_PRESETS.find((p) => p.driver === cliDriver) ?? CLI_PRESETS[0],
    [cliDriver],
  );

  const handleTabKeyDown = (idx: number, e: KeyboardEvent<HTMLButtonElement>) => {
    const order: AccountKind[] = ['cli_sub', 'http_api', 'local'];
    let next = idx;
    if (e.key === 'ArrowRight') next = (idx + 1) % order.length;
    else if (e.key === 'ArrowLeft') next = (idx - 1 + order.length) % order.length;
    else if (e.key === 'Home') next = 0;
    else if (e.key === 'End') next = order.length - 1;
    else return;
    e.preventDefault();
    setActiveTab(order[next]);
    setFormError(null);
    tabRefs.current[next]?.focus();
  };

  const onSubmitAccount = async (e: FormEvent) => {
    e.preventDefault();
    setFormError(null);

    if (activeTab === 'http_api') {
      setApiTouched({ model: true, key: true });
      if (!apiModel.trim()) {
        setFormError(t('errNeedModel'));
        return;
      }
      const trimmedKey = apiKey.trim();
      if (!trimmedKey || /\s/.test(trimmedKey)) {
        setFormError(t('errNeedApiKey'));
        return;
      }
      if (apiProvider === 'openai-compat' && !/^https?:\/\/\S+/.test(apiBaseUrl.trim())) {
        setFormError(t('errNeedBaseUrl'));
        return;
      }
    }

    if (activeTab === 'local') {
      setLocalTouched({ model: true, url: true });
      if (!/^https?:\/\/\S+/.test(localBaseUrl.trim())) {
        setFormError(t('errNeedBaseUrl'));
        return;
      }
      if (!localModel.trim()) {
        setFormError(t('errNeedModel'));
        return;
      }
    }

    setSubmitting(true);
    try {
      const capNum = Number(dailyCapUsd);
      const created = await api.createAccount({
        id: accountId.trim() || undefined,
        kind: activeTab,
        driver: activeTab === 'cli_sub' ? cliDriver : undefined,
        profile_mode: activeTab === 'cli_sub' ? profileMode : undefined,
        profile_slug: activeTab === 'cli_sub' && profileMode === 'isolated' ? seatSlug.trim() || 'work' : undefined,
        share_from_default: activeTab === 'cli_sub' && profileMode === 'isolated' && cliDriver === 'claude-code' ? shareFromDefault : undefined,
        provider:
          activeTab === 'http_api'
            ? apiProvider
            : activeTab === 'local'
              ? 'openai-compat'
              : undefined,
        model:
          activeTab === 'cli_sub'
            ? activeCliPreset.defaultModel
            : activeTab === 'http_api'
              ? apiModel.trim()
              : localModel.trim(),
        base_url:
          activeTab === 'http_api'
            ? apiBaseUrl.trim() || undefined
            : activeTab === 'local'
              ? localBaseUrl.trim()
              : undefined,
        api_key: activeTab === 'http_api' ? apiKey.trim() : undefined,
        daily_cap_usd: activeTab === 'http_api' && Number.isFinite(capNum) && capNum > 0 ? capNum : undefined,
        roles: selectedRoles,
        make_primary: makePrimary,
      });

      setAccountId('');
      setApiKey('');
      setApiTouched({});
      setLocalTouched({});
      setShowAddForm(false);

      await refreshAll();
      onAccountsChanged?.();
      setStatusMessage({
        kind: 'ok',
        text: t('statusAccountAdded').replace('{id}', created.id),
      });

      if (activeTab === 'cli_sub' && activeCliPreset.supportsBrowserLogin) {
        const loginRes = await api.loginAccount(
          created.id,
          emailHint.trim() ? { email: emailHint.trim() } : {},
        );
        if (loginRes.started && !loginRes.completed) {
          setLoginPrompt({
            id: created.id,
            authUrl: loginRes.auth_url,
            deviceCode: loginRes.device_code,
            loginCmd: loginRes.login_cmd,
          });
          startLoginWatch(created.id);
        }
      } else if (activeTab === 'http_api' || activeTab === 'local') {
        await handleCheckAccount(created.id);
      }
    } catch (err) {
      setFormError(err instanceof Error ? err.message : String(err));
    } finally {
      setSubmitting(false);
    }
  };

  const clis = status?.clis ?? [];
  const installedCount = clis.filter((c) => c.installed).length;
  const readyCount = clis.filter((c) => c.installed && c.login === 'logged_in').length;

  const tabs: Array<{ kind: AccountKind; label: string; icon: typeof Terminal }> = [
    { kind: 'cli_sub', label: t('tabCli'), icon: Terminal },
    { kind: 'http_api', label: t('tabApi'), icon: KeyRound },
    { kind: 'local', label: t('tabLocal'), icon: Server },
  ];

  const apiKeyInvalid = apiTouched.key && (!apiKey.trim() || /\s/.test(apiKey.trim()));
  const apiModelInvalid = apiTouched.model && !apiModel.trim();
  const localModelInvalid = localTouched.model && !localModel.trim();
  const localUrlInvalid = localTouched.url && !/^https?:\/\/\S+/.test(localBaseUrl.trim());

  return (
    <div className="h-full overflow-y-auto px-4 py-6 md:px-8">
      <div className="mx-auto max-w-3xl space-y-6">
        <header className="space-y-2">
          <h1 className="text-2xl font-semibold tracking-tight text-[var(--lb-text)]">{t('title')}</h1>
          <p className="text-sm text-[var(--lb-text-dim)]">{t('intro')}</p>
        </header>

        {statusMessage && (
          <div
            role="status"
            aria-live="polite"
            className={`rounded-xl border px-4 py-3 text-sm ${
              statusMessage.kind === 'ok'
                ? 'border-emerald-500/35 bg-emerald-500/10 text-emerald-200'
                : 'border-rose-500/40 bg-rose-500/10 text-rose-200'
            }`}
          >
            {statusMessage.text}
          </div>
        )}

        {/* Section 1: Click-only Connected Accounts & + Add account */}
        <section className="neu-card rounded-2xl p-5 space-y-4">
          <div className="flex flex-wrap items-start justify-between gap-3">
            <div className="space-y-1">
              <h2 className="text-base font-semibold text-[var(--lb-text)]">{t('accountsTitle')}</h2>
              <p className="text-xs text-[var(--lb-text-dim)]">{t('accountsIntro')}</p>
            </div>
            <button
              type="button"
              onClick={() => {
                setShowAddForm((v) => !v);
                setFormError(null);
              }}
              aria-expanded={showAddForm}
              className="neu-btn inline-flex items-center gap-1.5 rounded-lg border border-[color:var(--lb-accent)]/40 px-3 py-1.5 text-xs font-medium text-[var(--lb-text)]"
            >
              <Plus className="h-3.5 w-3.5 text-[color:var(--lb-accent)]" />
              {showAddForm ? t('hideAddForm') : t('addAccountBtn')}
            </button>
          </div>

          {loginPrompt && (
            <div className="rounded-xl border border-[color:var(--lb-accent)]/35 bg-[var(--lb-surface-deep)] p-4 space-y-2.5">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <p className="text-xs font-medium text-[var(--lb-text)]">
                  {loginPrompt.error ?? t('statusLoginStarted').replace('{id}', loginPrompt.id)}
                </p>
                <button
                  type="button"
                  onClick={() => {
                    stopLoginPoll();
                    setLoginPrompt(null);
                  }}
                  className="text-xs text-[var(--lb-text-dim)] hover:text-[var(--lb-text)]"
                >
                  {t('cancelBtn')}
                </button>
              </div>
              {loginPrompt.deviceCode && (
                <div className="flex flex-wrap items-center gap-2 text-xs">
                  <span className="text-[var(--lb-text-dim)]">{t('deviceCodeLabel')}</span>
                  <code className="rounded-md border border-[var(--lb-border)] bg-[var(--lb-surface)] px-2.5 py-1 font-mono font-semibold text-[color:var(--lb-gold-hi)]">
                    {loginPrompt.deviceCode}
                  </code>
                  <CopyButton text={loginPrompt.deviceCode} />
                </div>
              )}
              {loginPrompt.authUrl && (
                <a
                  href={loginPrompt.authUrl}
                  target="_blank"
                  rel="noreferrer"
                  className="neu-btn inline-flex items-center gap-1.5 rounded-lg px-3 py-1.5 text-xs font-medium text-[color:var(--lb-gold-hi)]"
                >
                  <ExternalLink className="h-3.5 w-3.5" />
                  {t('openLoginUrl')}
                </a>
              )}
              {loginPrompt.loginCmd && (
                <details className="pt-1">
                  <summary className="cursor-pointer text-xs text-[var(--lb-text-dim)]">
                    {t('manualFallbackLabel')}
                  </summary>
                  <div className="mt-2 flex flex-wrap items-center gap-2">
                    <code className="flex-1 rounded-lg border border-[var(--lb-border)] bg-[var(--lb-surface)] px-2.5 py-1.5 font-mono text-xs text-[var(--lb-text)]">
                      {loginPrompt.loginCmd}
                    </code>
                    <CopyButton text={loginPrompt.loginCmd} />
                  </div>
                </details>
              )}
            </div>
          )}

          {showAddForm && (
            <div className="rounded-xl border border-[var(--lb-border)] bg-[var(--lb-surface-deep)] p-4 space-y-4">
              <div
                role="tablist"
                aria-label={t('addAccountBtn')}
                className="flex items-stretch gap-5 overflow-x-auto border-b border-[var(--lb-border)]"
              >
                {tabs.map((tab, idx) => {
                  const Icon = tab.icon;
                  const selected = activeTab === tab.kind;
                  return (
                    <button
                      key={tab.kind}
                      ref={(el) => {
                        tabRefs.current[idx] = el;
                      }}
                      id={`${uid}-tab-${tab.kind}`}
                      type="button"
                      role="tab"
                      aria-selected={selected}
                      tabIndex={selected ? 0 : -1}
                      onClick={() => {
                        setActiveTab(tab.kind);
                        setFormError(null);
                      }}
                      onKeyDown={(ev) => handleTabKeyDown(idx, ev)}
                      className={`inline-flex shrink-0 items-center gap-1.5 border-b-2 pb-2.5 pt-1 text-xs font-medium transition ${
                        selected
                          ? 'border-[color:var(--lb-accent)] text-[var(--lb-text)]'
                          : 'border-transparent text-[var(--lb-text-dim)] hover:text-[var(--lb-text)]'
                      }`}
                    >
                      <Icon className="h-3.5 w-3.5" />
                      {tab.label}
                    </button>
                  );
                })}
              </div>

              <form onSubmit={(e) => void onSubmitAccount(e)} className="space-y-4" noValidate>
                {/* CLI Subscription Panel */}
                <div
                  role="tabpanel"
                  aria-labelledby={`${uid}-tab-cli_sub`}
                  hidden={activeTab !== 'cli_sub'}
                >
                  {activeTab === 'cli_sub' && (
                    <div className="space-y-4">
                      <fieldset className="space-y-2">
                        <legend className="text-xs font-medium text-[var(--lb-text)]">
                          {t('presetLabel')}
                        </legend>
                        <div className="grid grid-cols-2 gap-2 sm:grid-cols-3">
                          {CLI_PRESETS.map((p) => {
                            const active = cliDriver === p.driver;
                            return (
                              <button
                                key={p.driver}
                                type="button"
                                onClick={() => setCliDriver(p.driver)}
                                className={`rounded-lg border px-3 py-2 text-left text-xs font-medium transition ${
                                  active
                                    ? 'border-[color:var(--lb-accent)] bg-[var(--lb-surface)] text-[var(--lb-text)]'
                                    : 'border-[var(--lb-border)] text-[var(--lb-text-dim)] hover:text-[var(--lb-text)]'
                                }`}
                              >
                                {p.label}
                              </button>
                            );
                          })}
                        </div>
                      </fieldset>

                      <fieldset className="space-y-2">
                        <legend className="text-xs font-medium text-[var(--lb-text)]">
                          {t('profileModeLabel')}
                        </legend>
                        <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
                          <label className="flex cursor-pointer items-center gap-2 rounded-lg border border-[var(--lb-border)] px-3 py-2 text-xs text-[var(--lb-text)]">
                            <input
                              type="radio"
                              name="profile_mode"
                              checked={profileMode === 'default'}
                              onChange={() => setProfileMode('default')}
                            />
                            <span>{t('profileModeDefault')}</span>
                          </label>
                          <label className="flex cursor-pointer items-center gap-2 rounded-lg border border-[var(--lb-border)] px-3 py-2 text-xs text-[var(--lb-text)]">
                            <input
                              type="radio"
                              name="profile_mode"
                              checked={profileMode === 'isolated'}
                              onChange={() => setProfileMode('isolated')}
                            />
                            <span>{t('profileModeIsolated')}</span>
                          </label>
                        </div>
                      </fieldset>

                      {profileMode === 'isolated' && (
                        <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                          <div className="space-y-1">
                            <label htmlFor={`${uid}-seat-slug`} className="block text-xs font-medium text-[var(--lb-text)]">
                              {t('seatSlugLabel')}
                            </label>
                            <input
                              id={`${uid}-seat-slug`}
                              name="profile_slug"
                              type="text"
                              value={seatSlug}
                              onChange={(ev) => setSeatSlug(ev.target.value)}
                              placeholder={t('seatSlugPlaceholder')}
                              autoComplete="off"
                              autoCorrect="off"
                              autoCapitalize="none"
                              spellCheck={false}
                              className="w-full min-h-[40px] rounded-lg border border-[var(--lb-border)] bg-[var(--lb-surface)] px-3 py-2 font-mono text-xs text-[var(--lb-text)]"
                            />
                          </div>
                          <div className="space-y-1">
                            <label htmlFor={`${uid}-email-hint`} className="block text-xs font-medium text-[var(--lb-text)]">
                              {t('emailHintLabel')}
                            </label>
                            <input
                              id={`${uid}-email-hint`}
                              name="email"
                              type="email"
                              value={emailHint}
                              onChange={(ev) => setEmailHint(ev.target.value)}
                              placeholder={t('emailHintPlaceholder')}
                              autoComplete="email"
                              autoCorrect="off"
                              autoCapitalize="none"
                              spellCheck={false}
                              className="w-full min-h-[40px] rounded-lg border border-[var(--lb-border)] bg-[var(--lb-surface)] px-3 py-2 text-xs text-[var(--lb-text)]"
                            />
                          </div>
                        </div>
                      )}

                      {profileMode === 'isolated' && cliDriver === 'claude-code' && (
                        <label className="flex cursor-pointer items-center gap-2 text-xs text-[var(--lb-text)]">
                          <input
                            type="checkbox"
                            name="share_from_default"
                            checked={shareFromDefault}
                            onChange={(ev) => setShareFromDefault(ev.target.checked)}
                          />
                          <span>{t('shareFromDefaultLabel')}</span>
                        </label>
                      )}
                    </div>
                  )}
                </div>

                {/* HTTP API Key Panel */}
                <div
                  role="tabpanel"
                  aria-labelledby={`${uid}-tab-http_api`}
                  hidden={activeTab !== 'http_api'}
                >
                  {activeTab === 'http_api' && (
                    <div className="space-y-4">
                      <fieldset className="space-y-2">
                        <legend className="text-xs font-medium text-[var(--lb-text)]">
                          {t('presetLabel')}
                        </legend>
                        <div className="grid grid-cols-2 gap-2 sm:grid-cols-4">
                          {API_PRESETS.map((p) => (
                            <button
                              key={p.key}
                              type="button"
                              onClick={() => selectApiPreset(p)}
                              className={`rounded-lg border px-2.5 py-2 text-left text-xs font-medium transition ${
                                apiPresetKey === p.key
                                  ? 'border-[color:var(--lb-accent)] bg-[var(--lb-surface)] text-[var(--lb-text)]'
                                  : 'border-[var(--lb-border)] text-[var(--lb-text-dim)] hover:text-[var(--lb-text)]'
                              }`}
                            >
                              {p.label}
                            </button>
                          ))}
                        </div>
                      </fieldset>

                      <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                        <div className="space-y-1">
                          <label htmlFor={`${uid}-api-model`} className="block text-xs font-medium text-[var(--lb-text)]">
                            {t('apiModelLabel')} *
                          </label>
                          <input
                            id={`${uid}-api-model`}
                            name="model"
                            type="text"
                            required
                            aria-invalid={apiModelInvalid ? 'true' : 'false'}
                            value={apiModel}
                            onBlur={() => setApiTouched((p) => ({ ...p, model: true }))}
                            onChange={(ev) => setApiModel(ev.target.value)}
                            autoComplete="off"
                            autoCorrect="off"
                            autoCapitalize="none"
                            spellCheck={false}
                            className="w-full min-h-[40px] rounded-lg border border-[var(--lb-border)] bg-[var(--lb-surface)] px-3 py-2 font-mono text-xs text-[var(--lb-text)]"
                          />
                        </div>

                        <div className="space-y-1">
                          <label htmlFor={`${uid}-api-key`} className="block text-xs font-medium text-[var(--lb-text)]">
                            {t('apiKeyLabel')} *
                          </label>
                          <div className="flex items-stretch gap-1.5">
                            <input
                              id={`${uid}-api-key`}
                              name="api_key"
                              type={showApiKey ? 'text' : 'password'}
                              required
                              aria-invalid={apiKeyInvalid ? 'true' : 'false'}
                              value={apiKey}
                              onBlur={() => setApiTouched((p) => ({ ...p, key: true }))}
                              onChange={(ev) => setApiKey(ev.target.value)}
                              placeholder={t('apiKeyPlaceholder')}
                              autoComplete="new-password"
                              autoCorrect="off"
                              autoCapitalize="none"
                              spellCheck={false}
                              className="flex-1 min-h-[40px] rounded-lg border border-[var(--lb-border)] bg-[var(--lb-surface)] px-3 py-2 font-mono text-xs text-[var(--lb-text)]"
                            />
                            <button
                              type="button"
                              aria-pressed={showApiKey}
                              onClick={() => setShowApiKey((v) => !v)}
                              className="neu-btn rounded-lg px-2.5 text-xs text-[var(--lb-text-dim)]"
                            >
                              {showApiKey ? t('hideKey') : t('showKey')}
                            </button>
                          </div>
                        </div>

                        {(apiProvider === 'openai-compat' || apiBaseUrl.trim() !== '') && (
                          <div className="space-y-1">
                            <label htmlFor={`${uid}-api-url`} className="block text-xs font-medium text-[var(--lb-text)]">
                              {t('baseUrlLabel')}
                            </label>
                            <input
                              id={`${uid}-api-url`}
                              name="base_url"
                              type="url"
                              value={apiBaseUrl}
                              onChange={(ev) => setApiBaseUrl(ev.target.value)}
                              autoComplete="url"
                              autoCorrect="off"
                              autoCapitalize="none"
                              spellCheck={false}
                              className="w-full min-h-[40px] rounded-lg border border-[var(--lb-border)] bg-[var(--lb-surface)] px-3 py-2 font-mono text-xs text-[var(--lb-text)]"
                            />
                          </div>
                        )}

                        <div className="space-y-1">
                          <label htmlFor={`${uid}-daily-cap`} className="block text-xs font-medium text-[var(--lb-text)]">
                            {t('dailyCapLabel')}
                          </label>
                          <input
                            id={`${uid}-daily-cap`}
                            name="daily_cap_usd"
                            type="text"
                            inputMode="decimal"
                            value={dailyCapUsd}
                            onChange={(ev) => setDailyCapUsd(ev.target.value)}
                            placeholder="5.00"
                            autoComplete="off"
                            className="w-full min-h-[40px] rounded-lg border border-[var(--lb-border)] bg-[var(--lb-surface)] px-3 py-2 font-mono text-xs text-[var(--lb-text)]"
                          />
                        </div>
                      </div>
                    </div>
                  )}
                </div>

                {/* Local Model Panel */}
                <div
                  role="tabpanel"
                  aria-labelledby={`${uid}-tab-local`}
                  hidden={activeTab !== 'local'}
                >
                  {activeTab === 'local' && (
                    <div className="space-y-4">
                      <div className="flex flex-wrap items-center gap-2">
                        <button
                          type="button"
                          disabled={localDiscovering}
                          onClick={() => void handleDiscoverLocal()}
                          className="neu-btn inline-flex items-center gap-1.5 rounded-lg px-3 py-2 text-xs font-medium text-[var(--lb-text)] disabled:opacity-50"
                        >
                          <RefreshCw className={`h-3.5 w-3.5 ${localDiscovering ? 'animate-spin' : ''}`} />
                          {localDiscovering ? t('detectingLocalBtn') : t('detectLocalBtn')}
                        </button>
                      </div>

                      {localServers !== null && (
                        <div className="space-y-2">
                          <p className="text-xs font-medium text-[var(--lb-text)]">{t('localDetectedTitle')}</p>
                          {localServers.some((s) => s.reachable) ? (
                            <div className="space-y-2">
                              {localServers
                                .filter((s) => s.reachable)
                                .map((s) => (
                                  <div
                                    key={s.preset}
                                    className="rounded-lg border border-[var(--lb-border)] bg-[var(--lb-surface)] p-3 space-y-2"
                                  >
                                    <div className="flex items-center justify-between text-xs">
                                      <span className="font-semibold text-[var(--lb-text)]">{s.name}</span>
                                      <code className="font-mono text-[11px] text-[var(--lb-text-dim)]">{s.base_url}</code>
                                    </div>
                                    <div className="flex flex-wrap gap-1.5">
                                      {s.models.map((m) => (
                                        <button
                                          key={m}
                                          type="button"
                                          onClick={() => {
                                            setLocalBaseUrl(s.base_url);
                                            setLocalModel(m);
                                          }}
                                          className={`rounded-md border px-2 py-1 font-mono text-[11px] ${
                                            localModel === m && localBaseUrl === s.base_url
                                              ? 'border-[color:var(--lb-accent)] text-[color:var(--lb-gold-hi)]'
                                              : 'border-[var(--lb-border)] text-[var(--lb-text-dim)] hover:text-[var(--lb-text)]'
                                          }`}
                                        >
                                          {m}
                                        </button>
                                      ))}
                                    </div>
                                  </div>
                                ))}
                            </div>
                          ) : (
                            <p className="text-xs text-[var(--lb-text-dim)]">{t('localNoneFound')}</p>
                          )}
                        </div>
                      )}

                      <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                        <div className="space-y-1">
                          <label htmlFor={`${uid}-local-url`} className="block text-xs font-medium text-[var(--lb-text)]">
                            {t('baseUrlLabel')} *
                          </label>
                          <input
                            id={`${uid}-local-url`}
                            name="local_base_url"
                            type="url"
                            required
                            aria-invalid={localUrlInvalid ? 'true' : 'false'}
                            value={localBaseUrl}
                            onBlur={() => setLocalTouched((p) => ({ ...p, url: true }))}
                            onChange={(ev) => setLocalBaseUrl(ev.target.value)}
                            autoComplete="off"
                            autoCorrect="off"
                            autoCapitalize="none"
                            spellCheck={false}
                            className="w-full min-h-[40px] rounded-lg border border-[var(--lb-border)] bg-[var(--lb-surface)] px-3 py-2 font-mono text-xs text-[var(--lb-text)]"
                          />
                        </div>
                        <div className="space-y-1">
                          <label htmlFor={`${uid}-local-model`} className="block text-xs font-medium text-[var(--lb-text)]">
                            {t('apiModelLabel')} *
                          </label>
                          <input
                            id={`${uid}-local-model`}
                            name="local_model"
                            type="text"
                            required
                            aria-invalid={localModelInvalid ? 'true' : 'false'}
                            value={localModel}
                            onBlur={() => setLocalTouched((p) => ({ ...p, model: true }))}
                            onChange={(ev) => setLocalModel(ev.target.value)}
                            placeholder="qwen3:8b"
                            autoComplete="off"
                            autoCorrect="off"
                            autoCapitalize="none"
                            spellCheck={false}
                            className="w-full min-h-[40px] rounded-lg border border-[var(--lb-border)] bg-[var(--lb-surface)] px-3 py-2 font-mono text-xs text-[var(--lb-text)]"
                          />
                        </div>
                      </div>
                    </div>
                  )}
                </div>

                {/* Common account ID + roles + primary toggle */}
                <div className="space-y-3 border-t border-[var(--lb-border)] pt-3">
                  <div className="space-y-1">
                    <label htmlFor={`${uid}-account-id`} className="block text-xs font-medium text-[var(--lb-text)]">
                      {t('accountIdLabel')}
                    </label>
                    <input
                      id={`${uid}-account-id`}
                      name="id"
                      type="text"
                      value={accountId}
                      onChange={(ev) => setAccountId(ev.target.value)}
                      placeholder={t('accountIdPlaceholder')}
                      autoComplete="off"
                      autoCorrect="off"
                      autoCapitalize="none"
                      spellCheck={false}
                      className="w-full min-h-[40px] rounded-lg border border-[var(--lb-border)] bg-[var(--lb-surface)] px-3 py-2 font-mono text-xs text-[var(--lb-text)]"
                    />
                  </div>

                  {availableRoles.length > 0 && (
                    <fieldset className="space-y-2">
                      <legend className="text-xs font-medium text-[var(--lb-text)]">
                        {t('rolesLabel')}
                      </legend>
                      <div className="flex flex-wrap gap-1.5">
                        {availableRoles.map((role) => {
                          const checked = selectedRoles.includes(role);
                          return (
                            <label
                              key={role}
                              className={`inline-flex cursor-pointer items-center gap-1.5 rounded-md border px-2.5 py-1 font-mono text-[11px] ${
                                checked
                                  ? 'border-[color:var(--lb-accent)] bg-[var(--lb-surface)] text-[var(--lb-text)]'
                                  : 'border-[var(--lb-border)] text-[var(--lb-text-dim)]'
                              }`}
                            >
                              <input
                                type="checkbox"
                                checked={checked}
                                onChange={() => toggleRole(role)}
                              />
                              <span>{role}</span>
                            </label>
                          );
                        })}
                      </div>
                    </fieldset>
                  )}

                  <label className="flex cursor-pointer items-center gap-2 text-xs text-[var(--lb-text)]">
                    <input
                      type="checkbox"
                      checked={makePrimary}
                      onChange={(ev) => setMakePrimary(ev.target.checked)}
                    />
                    <span>{t('makePrimaryLabel')}</span>
                  </label>
                </div>

                {formError && (
                  <p role="alert" className="text-xs text-rose-300">
                    {formError}
                  </p>
                )}

                <div className="flex flex-wrap items-center gap-2">
                  <button
                    type="submit"
                    disabled={submitting}
                    className="neu-btn inline-flex items-center gap-1.5 rounded-lg border border-[color:var(--lb-accent)]/50 px-4 py-2 text-xs font-semibold text-[color:var(--lb-gold-hi)] disabled:opacity-50"
                  >
                    {submitting
                      ? t('savingBtn')
                      : activeTab === 'cli_sub'
                        ? activeCliPreset.supportsBrowserLogin
                          ? t('submitCliAndSignIn')
                          : t('submitCliOnly')
                        : activeTab === 'http_api'
                          ? t('submitApi')
                          : t('submitLocal')}
                  </button>
                  <button
                    type="button"
                    onClick={() => setShowAddForm(false)}
                    className="neu-btn rounded-lg px-3 py-2 text-xs text-[var(--lb-text-dim)]"
                  >
                    {t('cancelBtn')}
                  </button>
                </div>
              </form>
            </div>
          )}

          {accountsLoading && accounts.length === 0 ? (
            <p className="text-sm text-[var(--lb-text-dim)]">{t('loadingAccounts')}</p>
          ) : accounts.length === 0 ? (
            <p className="text-sm text-[var(--lb-text-dim)]">{t('noAccounts')}</p>
          ) : (
            <div className="space-y-2.5">
              {accounts.map((acc) => {
                const detail = rowDetails[acc.id];
                const healthy = detail ? detail.ok : acc.circuit_state === 'CLOSED' && (acc.kind !== 'http_api' || acc.secret_configured === true);
                const busy = busyAccountId === acc.id;
                return (
                  <div key={acc.id} className="neu-well rounded-xl p-3.5 space-y-2">
                    <div className="flex flex-wrap items-start justify-between gap-2">
                      <div className="flex items-start gap-2.5 min-w-0">
                        <div className="pt-1.5">
                          <StatusDot ok={healthy} warn={!healthy} />
                        </div>
                        <div className="min-w-0 space-y-1">
                          <div className="flex flex-wrap items-center gap-2">
                            <span className="font-mono text-sm font-semibold text-[var(--lb-text)]">
                              {acc.id}
                            </span>
                            <span className="rounded-md border border-[var(--lb-border)] px-1.5 py-0.5 font-mono text-[10px] text-[var(--lb-text-dim)]">
                              {acc.driver ?? acc.provider ?? acc.kind}
                            </span>
                            {acc.kind === 'cli_sub' && (
                              <span className="rounded-md border border-[var(--lb-border)] px-1.5 py-0.5 font-mono text-[10px] text-[var(--lb-text-dim)]">
                                {acc.profile_dir ? `${t('isolatedSeatBadge')} (${acc.profile_dir})` : t('primarySeatBadge')}
                              </span>
                            )}
                            {acc.kind === 'http_api' && (
                              <span
                                className={`rounded-md border px-1.5 py-0.5 font-mono text-[10px] ${
                                  acc.secret_configured
                                    ? 'border-emerald-500/35 text-emerald-300'
                                    : 'border-rose-500/40 text-rose-300'
                                }`}
                              >
                                {acc.secret_configured ? t('secretKeychainSaved') : t('secretKeychainMissing')}
                              </span>
                            )}
                          </div>
                          <div className="flex flex-wrap items-center gap-2 font-mono text-[11px] text-[var(--lb-text-dim)]">
                            <span>{acc.model}</span>
                            {acc.base_url && <span>· {acc.base_url}</span>}
                            {acc.roles.length > 0 && <span>· [{acc.roles.join(', ')}]</span>}
                            {acc.supports_project_sync && (
                              <span>
                                ·{' '}
                                {t('syncedSummary')
                                  .replace('{workspaces}', String(acc.trusted_workspaces ?? 0))
                                  .replace('{memories}', String(acc.linked_memories ?? 0))}
                              </span>
                            )}
                          </div>
                          {detail && (
                            <p className={`text-xs ${detail.ok ? 'text-emerald-300' : 'text-amber-300'}`}>
                              {detail.text}
                            </p>
                          )}
                          {acc.last_error && !detail && (
                            <p className="text-xs text-rose-300 line-clamp-1">{acc.last_error}</p>
                          )}
                        </div>
                      </div>

                      <div className="flex flex-wrap items-center gap-1.5">
                        {acc.supports_browser_login && (
                          <button
                            type="button"
                            disabled={busy}
                            onClick={() => void handleBrowserLogin(acc)}
                            className="neu-btn inline-flex items-center gap-1 rounded-lg px-2.5 py-1.5 text-xs text-[color:var(--lb-gold-hi)] disabled:opacity-50"
                          >
                            <ExternalLink className="h-3 w-3" />
                            {t('signInBrowser')}
                          </button>
                        )}
                        {acc.supports_project_sync && (
                          <button
                            type="button"
                            disabled={busy}
                            onClick={() => void handleSyncProjects(acc.id)}
                            className="neu-btn inline-flex items-center gap-1 rounded-lg px-2.5 py-1.5 text-xs text-[var(--lb-text)] disabled:opacity-50"
                          >
                            <FolderSync className="h-3 w-3" />
                            {t('syncProjectsBtn')}
                          </button>
                        )}
                        <button
                          type="button"
                          disabled={busy}
                          onClick={() => void handleCheckAccount(acc.id)}
                          className="neu-btn inline-flex items-center gap-1 rounded-lg px-2.5 py-1.5 text-xs text-[var(--lb-text)] disabled:opacity-50"
                        >
                          <RefreshCw className={`h-3 w-3 ${busy ? 'animate-spin' : ''}`} />
                          {busy ? t('testingBtn') : t('testBtn')}
                        </button>
                        {acc.removable ? (
                          confirmDeleteId === acc.id ? (
                            <>
                              <button
                                type="button"
                                disabled={busy}
                                onClick={() => void handleDeleteAccount(acc.id)}
                                className="neu-btn rounded-lg border border-rose-500/50 px-2.5 py-1.5 text-xs text-rose-300"
                              >
                                {t('confirmRemoveBtn')}
                              </button>
                              <button
                                type="button"
                                onClick={() => setConfirmDeleteId(null)}
                                className="neu-btn rounded-lg px-2 py-1.5 text-xs text-[var(--lb-text-dim)]"
                              >
                                {t('cancelBtn')}
                              </button>
                            </>
                          ) : (
                            <button
                              type="button"
                              aria-label={`${t('removeBtn')} ${acc.id}`}
                              onClick={() => setConfirmDeleteId(acc.id)}
                              className="neu-btn inline-flex items-center gap-1 rounded-lg px-2 py-1.5 text-xs text-[var(--lb-text-dim)] hover:text-rose-300"
                            >
                              <Trash2 className="h-3 w-3" />
                            </button>
                          )
                        ) : (
                          <span className="font-mono text-[10px] text-[var(--lb-text-dim)]" title={t('soleRoleHint')}>
                            ·
                          </span>
                        )}
                      </div>
                    </div>
                  </div>
                );
              })}
            </div>
          )}
        </section>

        {/* Section 2: Installed Coding CLIs probe */}
        <section className="neu-card rounded-2xl p-5 space-y-4">
          <div className="flex flex-wrap items-center justify-between gap-3">
            <div>
              <h2 className="text-base font-semibold text-[var(--lb-text)]">{t('stepClis')}</h2>
              <p className="text-xs text-[var(--lb-text-dim)]">
                {clis.length > 0
                  ? t('summary', { ready: readyCount, installed: installedCount, total: clis.length })
                  : t('searching')}
              </p>
            </div>
            <button
              type="button"
              onClick={() => void refreshAll()}
              disabled={cliLoading}
              className="neu-btn inline-flex items-center gap-1.5 rounded-lg px-3 py-1.5 font-mono text-xs text-[var(--lb-text)] disabled:opacity-50"
            >
              <RefreshCw className={`h-3.5 w-3.5 ${cliLoading ? 'animate-spin' : ''}`} />
              {t('recheck')}
            </button>
          </div>

          {cliError && (
            <p className="rounded-lg border border-rose-500/40 bg-rose-500/10 px-3 py-2 text-xs text-rose-300">
              {t('checkFailed').replace('{error}', cliError)}
            </p>
          )}

          <div className="space-y-3">
            {clis.map((cli) => (
              <CliRow key={cli.id} cli={cli} />
            ))}
          </div>

          <p className="text-xs text-[var(--lb-text-dim)]">{t('footnote')}</p>
        </section>

        {/* Section 3: Remote Phone Access */}
        <section className="neu-card rounded-2xl p-5 flex flex-wrap items-center justify-between gap-4">
          <div className="flex items-start gap-3 min-w-0">
            <Smartphone className="h-5 w-5 text-[color:var(--lb-accent)] mt-0.5 shrink-0" />
            <div>
              <h2 className="text-base font-semibold text-[var(--lb-text)]">{t('stepPhone')}</h2>
              <p className="text-xs text-[var(--lb-text-dim)]">{t('phoneIntro')}</p>
            </div>
          </div>
          <button
            type="button"
            onClick={onOpenRemote}
            className="neu-btn rounded-lg px-3.5 py-2 text-xs font-medium text-[var(--lb-text)]"
          >
            {t('setupPhone')}
          </button>
        </section>
      </div>
    </div>
  );
}

export default OnboardingView;

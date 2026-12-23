import { useCallback, useEffect, useState } from 'react';
import {
  AlertTriangle,
  CheckCircle2,
  Circle,
  ExternalLink,
  Loader2,
  QrCode,
  RefreshCw,
  ShieldCheck,
  Smartphone,
  Trash2,
  Wifi,
} from 'lucide-react';
import {
  ApiError,
  api,
  parseRemoteError,
  type PairResponse,
  type RemoteStatus,
} from '../api/client';
import { getLocale, useT } from '../i18n';
import { remoteMsg } from '../i18n/messages/remote';
import { CopyButton } from './OnboardingView';

const TAILSCALE_DOWNLOAD = 'https://tailscale.com/download';
const TAILSCALE_IOS = 'https://tailscale.com/download/ios';
const TAILSCALE_ANDROID = 'https://tailscale.com/download/android';

type Busy = null | 'status' | 'enable' | 'disable' | 'pair' | 'lan-on' | 'lan-off';

interface Notice {
  ok: boolean;
  /** Text as received (server errors). */
  text: string;
  /** Our own message, translated at render so it follows a language switch. */
  key?: 'enabledNotice' | 'disabledNotice';
  actionUrl?: string | null;
}

function Step({
  done,
  title,
  children,
}: {
  done: boolean;
  title: string;
  children?: React.ReactNode;
}) {
  const t = useT(remoteMsg);
  return (
    <li className="flex gap-3">
      {done ? (
        <CheckCircle2 aria-hidden="true" className="mt-0.5 h-5 w-5 shrink-0 text-emerald-400" />
      ) : (
        <Circle aria-hidden="true" className="mt-0.5 h-5 w-5 shrink-0 lb-text-dim" />
      )}
      <div className="min-w-0 flex-1 space-y-2">
        <p className={`text-sm font-medium ${done ? 'lb-text-muted' : ''}`}>
          {title}
          <span className="sr-only">{done ? t('done') : t('pending')}</span>
        </p>
        {!done && children}
      </div>
    </li>
  );
}

function LinkButton({ href, children }: { href: string; children: React.ReactNode }) {
  return (
    <a
      href={href}
      target="_blank"
      rel="noreferrer noopener"
      className="neu-btn inline-flex min-h-[40px] items-center gap-1.5 px-3.5 py-2 text-xs font-medium"
    >
      {children}
      <ExternalLink aria-hidden="true" className="h-3.5 w-3.5 lb-text-accent" />
    </a>
  );
}

function PairCard({ pair, onRenew, busy }: { pair: PairResponse; onRenew: () => void; busy: boolean }) {
  const t = useT(remoteMsg);
  const [left, setLeft] = useState(pair.expires_in);
  useEffect(() => {
    setLeft(pair.expires_in);
    const id = window.setInterval(() => setLeft((s) => Math.max(0, s - 1)), 1000);
    return () => window.clearInterval(id);
  }, [pair]);
  const expired = left <= 0;
  const mm = Math.floor(left / 60);
  const ss = String(left % 60).padStart(2, '0');

  return (
    <div className="neu-well flex flex-col items-center gap-3 rounded-2xl p-4 sm:flex-row sm:items-start">
      {pair.qr_svg && (
        <img
          src={`data:image/svg+xml;utf8,${encodeURIComponent(pair.qr_svg)}`}
          alt={t('qrAlt')}
          width={200}
          height={200}
          className={`h-[200px] w-[200px] shrink-0 rounded-xl bg-white p-1 ${expired ? 'opacity-20' : ''}`}
        />
      )}
      <div className="min-w-0 flex-1 space-y-2 text-sm">
        <p className="font-medium">{t('pointCamera')}</p>
        <p className="text-xs lb-text-muted">
          {t('codeExpiresIn')}{' '}
          <span role="timer" className="font-mono">
            {expired ? t('expired') : `${mm}:${ss}`}
          </span>
          {'. '}
          {t('codeNote')}
        </p>
        <div className="flex flex-wrap gap-2">
          {!expired && <CopyButton text={pair.link} label={t('copyPairLink')} />}
          <button
            type="button"
            onClick={onRenew}
            disabled={busy}
            className="neu-btn inline-flex min-h-[36px] pointer-coarse:min-h-[44px] items-center gap-1.5 px-3 py-1.5 text-xs font-medium"
          >
            <RefreshCw aria-hidden="true" className="h-3.5 w-3.5 lb-text-accent" />
            {t('newCode')}
          </button>
        </div>
        <p className="break-all font-mono text-2xs lb-text-dim">{pair.url}</p>
      </div>
    </div>
  );
}

/**
 * "Acesso pelo celular": checks Tailscale on this computer, publishes the
 * dashboard on the private tailnet with one click (`tailscale serve`) and
 * pairs a phone with a single-use QR code. LAN access is a marked fallback.
 */
export function RemoteAccessView() {
  const t = useT(remoteMsg);
  const [status, setStatus] = useState<RemoteStatus | null>(null);
  const [busy, setBusy] = useState<Busy>('status');
  const [notice, setNotice] = useState<Notice | null>(null);
  const [forbidden, setForbidden] = useState(false);
  const [pair, setPair] = useState<PairResponse | null>(null);
  const [lanPair, setLanPair] = useState<PairResponse | null>(null);

  const load = useCallback(async () => {
    setBusy('status');
    try {
      setStatus(await api.remoteStatus());
      setForbidden(false);
    } catch (e) {
      if (e instanceof ApiError && e.status === 403) {
        setForbidden(true);
      } else {
        const err = parseRemoteError(e);
        setNotice({ ok: false, text: err.message, actionUrl: err.actionUrl });
      }
    } finally {
      setBusy(null);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const run = async (kind: Exclude<Busy, null | 'status'>, fn: () => Promise<void>) => {
    setBusy(kind);
    setNotice(null);
    try {
      await fn();
    } catch (e) {
      const err = parseRemoteError(e);
      setNotice({ ok: false, text: err.message, actionUrl: err.actionUrl });
    } finally {
      setBusy(null);
    }
  };

  const enable = () =>
    run('enable', async () => {
      const next = await api.remoteTailscaleEnable();
      setStatus(next);
      setNotice({ ok: true, text: '', key: 'enabledNotice' });
      setPair(await api.remotePair('tailscale'));
    });

  const disable = () =>
    run('disable', async () => {
      setStatus(await api.remoteTailscaleDisable());
      setPair(null);
      setNotice({ ok: true, text: '', key: 'disabledNotice' });
    });

  const makePair = () =>
    run('pair', async () => {
      setPair(await api.remotePair('tailscale'));
    });

  const lanOn = () =>
    run('lan-on', async () => {
      await api.remoteLanEnable();
      await load();
      setLanPair(await api.remotePair('lan'));
    });

  const lanOff = () =>
    run('lan-off', async () => {
      await api.remoteLanDisable();
      setLanPair(null);
      await load();
    });

  const revoke = (id: string) =>
    run('pair', async () => {
      await api.remoteRevokeDevice(id);
      await load();
    });

  const ts = status?.tailscale;
  const ready = Boolean(ts?.serve_enabled && ts.url);

  return (
    <div className="lb-scroll-y h-full w-full min-w-0 px-3.5 py-4 pb-24 sm:px-6 sm:py-6 md:pb-8">
      <div className="mx-auto w-full min-w-0 max-w-3xl space-y-4">
        <div className="flex flex-wrap items-start justify-between gap-3 px-0.5">
          <div className="min-w-0">
            <h2 className="flex items-center gap-2 text-lg font-semibold tracking-[-0.015em] sm:text-xl">
              <Smartphone aria-hidden="true" className="h-5 w-5 lb-text-accent" />
              {t('title')}
            </h2>
            <p className="mt-1 text-sm lb-text-muted">
              {t('intro')}
            </p>
          </div>
          <button
            type="button"
            onClick={() => void load()}
            disabled={busy !== null}
            className="neu-btn inline-flex min-h-[44px] items-center gap-2 px-4 py-2 text-sm font-medium"
          >
            <RefreshCw
              aria-hidden="true"
              className={`h-4 w-4 ${busy === 'status' ? 'animate-spin' : ''}`}
            />
            {t('check')}
          </button>
        </div>

        {notice && (
          <div
            role={notice.ok ? 'status' : 'alert'}
            className={`space-y-2 rounded-xl border px-3.5 py-2.5 text-sm ${
              notice.ok ? 'lb-badge-ok' : 'lb-badge-err'
            }`}
          >
            <p className="break-words">{notice.key ? t(notice.key) : notice.text}</p>
            {notice.actionUrl && (
              <LinkButton href={notice.actionUrl}>{t('openTailscaleConfirm')}</LinkButton>
            )}
          </div>
        )}

        {forbidden && (
          <p role="alert" className="lb-badge-warn rounded-xl border px-3.5 py-2.5 text-sm">
            {t('forbidden')}
          </p>
        )}

        {!status && busy === 'status' && !forbidden && (
          <p role="status" className="neu-card flex items-center gap-2 p-4 text-sm lb-text-muted">
            <Loader2 aria-hidden="true" className="h-4 w-4 animate-spin" />
            {t('checkingTailscale')}
          </p>
        )}

        {ts && (
          <section aria-labelledby="ts-steps" className="neu-card space-y-4 p-4 sm:p-5">
            <div className="flex items-center justify-between gap-2">
              <h3 id="ts-steps" className="flex items-center gap-2 text-sm font-semibold">
                <ShieldCheck aria-hidden="true" className="h-4 w-4 lb-text-accent" />
                {t('tailscaleRecommended')}
              </h3>
              <span
                className={`rounded-full border px-2.5 py-0.5 text-2xs font-medium ${
                  ready ? 'lb-badge-ok' : 'lb-badge-neutral'
                }`}
              >
                {ready ? t('on') : t('off')}
              </span>
            </div>

            <ol className="space-y-4">
              <Step done={ts.installed} title={t('stepInstall')}>
                <p className="text-xs lb-text-muted">
                  {t('installNote')}
                </p>
                <LinkButton href={TAILSCALE_DOWNLOAD}>{t('downloadTailscale')}</LinkButton>
              </Step>
              <Step done={ts.logged_in} title={t('stepLogin')}>
                <p className="text-xs lb-text-muted">
                  {ts.running ? t('loginRunning') : t('loginNotRunning')}
                </p>
                {ts.login_url && <LinkButton href={ts.login_url}>{t('signInTailscale')}</LinkButton>}
              </Step>
              <Step
                done={ts.logged_in && ts.magic_dns && ts.https_enabled}
                title={t('stepDns')}
              >
                <p className="text-xs lb-text-muted">
                  {t('dnsNote')}
                </p>
                <LinkButton href={ts.https_admin_url}>{t('openDns')}</LinkButton>
              </Step>
              <Step done={false} title={t('stepPhoneInstall')}>
                <div className="flex flex-wrap gap-2">
                  <LinkButton href={TAILSCALE_IOS}>{t('iosDevices')}</LinkButton>
                  <LinkButton href={TAILSCALE_ANDROID}>{t('android')}</LinkButton>
                </div>
              </Step>
            </ol>

            {ts.funnel_warning && (
              <p role="alert" className="lb-badge-err flex gap-2 rounded-xl border px-3.5 py-2.5 text-sm">
                <AlertTriangle aria-hidden="true" className="mt-0.5 h-4 w-4 shrink-0" />
                {t('funnelWarning')}
              </p>
            )}
            {ts.no_free_port && !ready && (
              <p role="alert" className="lb-badge-warn rounded-xl border px-3.5 py-2.5 text-sm">
                {t('noFreePort', { port: status.daemon_port })}
              </p>
            )}
            {ts.error && !ts.logged_in && (
              <p className="text-xs lb-text-dim">{t('detail', { error: ts.error })}</p>
            )}

            {ready && ts.url ? (
              <div className="space-y-3">
                <div className="flex flex-wrap items-center gap-2">
                  <code className="neu-well min-w-0 flex-1 break-all rounded-lg px-3 py-2 font-mono text-xs">
                    {ts.url}
                  </code>
                  <CopyButton text={ts.url} label={t('copyLink')} />
                </div>
                <p className="text-xs lb-text-muted">
                  {ts.auto_login ? t('autoLogin') : t('useQr')}
                </p>
                {pair ? (
                  <PairCard pair={pair} onRenew={makePair} busy={busy !== null} />
                ) : (
                  <button
                    type="button"
                    onClick={makePair}
                    disabled={busy !== null}
                    className="neu-btn-gold inline-flex min-h-[44px] items-center gap-2 px-4 py-2 text-sm font-semibold"
                  >
                    <QrCode aria-hidden="true" className="h-4 w-4" />
                    {t('showQr')}
                  </button>
                )}
                {ts?.serve_managed ? (
                  <button
                    type="button"
                    onClick={disable}
                    disabled={busy !== null}
                    className="block text-xs lb-text-dim underline-offset-2 hover:underline"
                  >
                    {busy === 'disable' ? t('turningOff') : t('turnOffTailscale')}
                  </button>
                ) : (
                  <p className="text-xs lb-text-dim">
                    {t('externalPre')} <code>tailscale serve</code> {t('externalPost')}
                  </p>
                )}
              </div>
            ) : (
              <button
                type="button"
                onClick={enable}
                disabled={
                  busy !== null || !ts.logged_in || !ts.https_enabled || ts.funnel_warning
                }
                className="neu-btn-gold inline-flex min-h-[48px] w-full items-center justify-center gap-2 px-4 py-3 text-sm font-semibold sm:w-auto"
              >
                {busy === 'enable' ? (
                  <Loader2 aria-hidden="true" className="h-4 w-4 animate-spin" />
                ) : (
                  <Smartphone aria-hidden="true" className="h-4 w-4" />
                )}
                {t('enableAccess')}
              </button>
            )}
          </section>
        )}

        {status && (
          <section aria-labelledby="home-screen" className="neu-card space-y-2 p-4 sm:p-5">
            <h3 id="home-screen" className="text-sm font-semibold">
              {t('homeScreenTitle')}
            </h3>
            <ul className="space-y-1.5 text-sm lb-text-muted">
              <li>
                <span className="font-medium lb-text">{t('iphoneLabel')}</span> {t('iphoneSteps')}
              </li>
              <li>
                <span className="font-medium lb-text">{t('androidLabel')}</span> {t('androidSteps')}
              </li>
            </ul>
          </section>
        )}

        {status && status.devices.length > 0 && (
          <section aria-labelledby="devices" className="neu-card space-y-3 p-4 sm:p-5">
            <h3 id="devices" className="text-sm font-semibold">
              {t('devicesTitle')}
            </h3>
            <ul className="space-y-2">
              {status.devices.map((d) => (
                <li key={d.id} className="flex items-center justify-between gap-2 text-sm">
                  <span className="min-w-0 truncate">
                    {d.label}{' '}
                    <span className="text-xs lb-text-dim">
                      · {d.via === 'lan' ? t('wifi') : t('tailscale')} · {t('since')}{' '}
                      {new Date(d.created_at * 1000).toLocaleDateString(getLocale())}
                    </span>
                  </span>
                  <button
                    type="button"
                    onClick={() => revoke(d.id)}
                    disabled={busy !== null}
                    aria-label={t('disconnectDevice', { label: d.label })}
                    className="neu-btn inline-flex min-h-[36px] pointer-coarse:min-h-[44px] items-center gap-1.5 px-3 py-1.5 text-xs"
                  >
                    <Trash2 aria-hidden="true" className="h-3.5 w-3.5" />
                    {t('disconnect')}
                  </button>
                </li>
              ))}
            </ul>
          </section>
        )}

        {status && (
          <details className="lb-details neu-well p-3.5">
            <summary className="flex items-center gap-2 text-sm font-medium lb-text-muted">
              <Wifi aria-hidden="true" className="h-4 w-4" />
              {t('lanSummary')}
            </summary>
            <div className="lb-details-body space-y-3 pt-3">
              <p className="lb-badge-warn flex gap-2 rounded-xl border px-3.5 py-2.5 text-xs leading-relaxed">
                <AlertTriangle aria-hidden="true" className="mt-0.5 h-4 w-4 shrink-0" />
                <span>
                  {t('lanWarning')}
                </span>
              </p>
              {status.lan.enabled && status.lan.url ? (
                <div className="space-y-3">
                  <div className="flex flex-wrap items-center gap-2">
                    <code className="neu-well min-w-0 flex-1 break-all rounded-lg px-3 py-2 font-mono text-xs">
                      {status.lan.url}
                    </code>
                  </div>
                  {lanPair ? (
                    <PairCard
                      pair={lanPair}
                      busy={busy !== null}
                      onRenew={() =>
                        void run('pair', async () => setLanPair(await api.remotePair('lan')))
                      }
                    />
                  ) : (
                    <button
                      type="button"
                      onClick={() =>
                        void run('pair', async () => setLanPair(await api.remotePair('lan')))
                      }
                      disabled={busy !== null}
                      className="neu-btn inline-flex min-h-[40px] pointer-coarse:min-h-[44px] items-center gap-2 px-3.5 py-2 text-xs font-medium"
                    >
                      <QrCode aria-hidden="true" className="h-4 w-4" />
                      {t('showQr')}
                    </button>
                  )}
                  <button
                    type="button"
                    onClick={lanOff}
                    disabled={busy !== null}
                    className="neu-btn inline-flex min-h-[40px] pointer-coarse:min-h-[44px] items-center gap-2 px-3.5 py-2 text-xs font-medium"
                  >
                    {t('lanOff')}
                  </button>
                </div>
              ) : (
                <button
                  type="button"
                  onClick={lanOn}
                  disabled={busy !== null || !status.lan.candidate_ip}
                  className="neu-btn inline-flex min-h-[40px] pointer-coarse:min-h-[44px] items-center gap-2 px-3.5 py-2 text-xs font-medium"
                >
                  <Wifi aria-hidden="true" className="h-4 w-4" />
                  {status.lan.candidate_ip
                    ? t('lanOn', { ip: status.lan.candidate_ip })
                    : t('lanNone')}
                </button>
              )}
            </div>
          </details>
        )}
      </div>
    </div>
  );
}

export default RemoteAccessView;

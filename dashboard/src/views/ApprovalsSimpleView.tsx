import {
  CheckCircle2,
  HeartPulse,
  MessageSquare,
  ShieldAlert,
  ShieldCheck,
  XCircle,
  Zap,
} from 'lucide-react';
import type { ApprovalItem } from '../api/client';
import { useApprovalDecision } from '../utils/useApprovalDecision';
import { fmtRelativePast, friendlyToolLabel } from '../utils/humanize';
import { useT } from '../i18n';
import { common } from '../i18n/messages/common';
import { approvalsMsg } from '../i18n/messages/approvals';

interface ApprovalsSimpleViewProps {
  approvals: ApprovalItem[];
  onRefresh: () => void;
  onOpenChat: () => void;
  onOpenHealth: () => void;
}

export function ApprovalsSimpleView({
  approvals,
  onRefresh,
  onOpenChat,
  onOpenHealth,
}: ApprovalsSimpleViewProps) {
  const t = useT(approvalsMsg);
  const tc = useT(common);
  const { busyId, notice, decide } = useApprovalDecision(onRefresh);

  return (
    <div className="lb-scroll-y h-full w-full min-w-0 px-3.5 py-4 pb-8 sm:px-6 sm:py-6">
      <div className="mx-auto w-full min-w-0 max-w-3xl space-y-4">
        <div className="px-0.5">
          <h2 className="text-lg font-semibold tracking-[-0.015em] sm:text-xl">
            {t('pendingTitle')}
          </h2>
          <p className="mt-1 text-sm lb-text-muted">
            {t('pendingIntro')}
          </p>
        </div>

        {notice && (
          <div
            role="status"
            aria-live="polite"
            className={`rounded-xl border px-4 py-3 text-sm font-medium ${
              notice.ok ? 'lb-badge-ok' : 'lb-badge-err'
            }`}
          >
            {notice.text}
          </div>
        )}

        {approvals.length === 0 ? (
          <section className="neu-panel lb-animate-in flex flex-col items-center px-5 py-12 text-center">
            <div className="lb-status-icon-ok flex h-14 w-14 items-center justify-center rounded-2xl">
              <ShieldCheck aria-hidden="true" className="h-7 w-7" />
            </div>
            <h3 className="mt-4 text-base font-semibold">{t('allClear')}</h3>
            <p className="mt-1.5 max-w-sm text-sm leading-relaxed lb-text-muted">
              {t('nothingWaiting')}
            </p>
            <div className="mt-6 flex flex-wrap justify-center gap-2.5">
              <button
                type="button"
                onClick={onOpenChat}
                className="neu-btn-gold inline-flex min-h-[44px] items-center gap-2 px-4 py-2 text-sm font-semibold"
              >
                <MessageSquare aria-hidden="true" className="h-4 w-4" />
                <span>{t('backToChat')}</span>
              </button>
              <button
                type="button"
                onClick={onOpenHealth}
                className="neu-btn inline-flex min-h-[44px] items-center gap-2 px-4 py-2 text-sm font-medium"
              >
                <HeartPulse aria-hidden="true" className="h-4 w-4 lb-text-accent" />
                <span>{t('viewHealth')}</span>
              </button>
            </div>
          </section>
        ) : (
          <ul role="list" className="space-y-3.5">
            {approvals.map((a) => {
              const busy = busyId === a.approval_id;
              return (
                <li
                  key={a.approval_id}
                  className="neu-panel lb-animate-in border-amber-400/35 p-4 sm:p-5"
                >
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <span className="lb-badge-warn inline-flex items-center gap-1.5 rounded-full border px-2.5 py-0.5 text-xs font-medium">
                      <ShieldAlert aria-hidden="true" className="h-3.5 w-3.5" />
                      <span>{friendlyToolLabel(a.tool_name)}</span>
                    </span>
                    <span className="text-xs lb-text-dim tabular-nums">
                      {fmtRelativePast(a.created_at)}
                      {a.short_code ? ` · #${a.short_code}` : ''}
                    </span>
                  </div>

                  <p className="mt-3 whitespace-pre-wrap break-words [overflow-wrap:anywhere] text-[15px] font-medium leading-relaxed">
                    {a.action_summary}
                  </p>

                  {a.risk_reason && (
                    <p className="mt-1.5 text-xs leading-relaxed lb-text-muted">{a.risk_reason}</p>
                  )}

                  <div className="mt-4 grid grid-cols-1 gap-2 sm:flex sm:flex-wrap">
                    <button
                      type="button"
                      disabled={busy}
                      onClick={() => void decide(a.approval_id, 'APPROVED', false)}
                      className="neu-btn-gold inline-flex min-h-[48px] flex-1 items-center justify-center gap-2 px-4 py-2.5 text-sm font-semibold disabled:opacity-50 sm:flex-none"
                    >
                      <CheckCircle2 aria-hidden="true" className="h-4 w-4" />
                      <span>{busy ? t('confirming') : tc('approve')}</span>
                    </button>

                    {a.thread_id && (
                      <button
                        type="button"
                        disabled={busy}
                        onClick={() => void decide(a.approval_id, 'APPROVED', true)}
                        className="neu-btn inline-flex min-h-[48px] items-center justify-center gap-1.5 px-4 py-2.5 text-sm font-medium disabled:opacity-50"
                      >
                        <Zap aria-hidden="true" className="h-4 w-4 lb-text-accent" />
                        <span>{t('approvePlus30')}</span>
                      </button>
                    )}

                    <button
                      type="button"
                      disabled={busy}
                      onClick={() => void decide(a.approval_id, 'REJECTED', false)}
                      className="neu-btn inline-flex min-h-[48px] items-center justify-center gap-2 border-rose-500/35 px-4 py-2.5 text-sm font-medium text-rose-400 disabled:opacity-50"
                    >
                      <XCircle aria-hidden="true" className="h-4 w-4" />
                      <span>{tc('reject')}</span>
                    </button>
                  </div>

                  <details className="lb-details mt-3.5">
                    <summary className="text-xs lb-text-dim">{t('technicalDetails')}</summary>
                    <div className="lb-details-body space-y-1.5">
                      <p className="font-mono text-2xs lb-text-dim">
                        {t('toolAndId', { tool: a.tool_name, id: a.approval_id })}
                      </p>
                      {a.args_redacted && (
                        <pre className="neu-well max-h-36 overflow-auto whitespace-pre-wrap break-words p-2.5 font-mono text-2xs lb-text-muted">
                          {a.args_redacted}
                        </pre>
                      )}
                    </div>
                  </details>
                </li>
              );
            })}
          </ul>
        )}
      </div>
    </div>
  );
}

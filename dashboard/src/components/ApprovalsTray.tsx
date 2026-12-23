import { useEffect, useRef, useState } from 'react';
import {
  CheckCircle2,
  ChevronDown,
  ExternalLink,
  X,
  XCircle,
  Zap,
} from 'lucide-react';
import type { ApprovalItem } from '../api/client';
import { Fellow } from './Fellow';
import { fmtRelativePast, friendlyToolLabel } from '../utils/humanize';
import { useApprovalDecision } from '../utils/useApprovalDecision';
import { useT } from '../i18n';
import { common } from '../i18n/messages/common';
import { approvalsMsg } from '../i18n/messages/approvals';

interface ApprovalsTrayProps {
  open: boolean;
  approvals: ApprovalItem[];
  onClose: () => void;
  onRefresh: () => void;
  onOpenFull: () => void;
}

/**
 * Pending approvals in place: a popover under the header on desktop, a bottom
 * sheet on phones. Approve or refuse without leaving the conversation.
 */
export function ApprovalsTray({ open, approvals, onClose, onRefresh, onOpenFull }: ApprovalsTrayProps) {
  const t = useT(approvalsMsg);
  const tc = useT(common);
  const panelRef = useRef<HTMLDivElement>(null);
  const { busyId, notice, setNotice, decide } = useApprovalDecision(onRefresh);
  const [expanded, setExpanded] = useState<string | null>(null);

  useEffect(() => {
    if (!open) {
      setNotice(null);
      setExpanded(null);
      return;
    }
    const prevFocused = document.activeElement as HTMLElement | null;
    panelRef.current?.focus();
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') onClose();
    };
    const onPointer = (e: PointerEvent) => {
      const target = e.target as Element | null;
      if (!panelRef.current || !target) return;
      if (panelRef.current.contains(target)) return;
      if (target.closest('[data-approvals-trigger]')) return;
      onClose();
    };
    window.addEventListener('keydown', onKey);
    window.addEventListener('pointerdown', onPointer);
    return () => {
      window.removeEventListener('keydown', onKey);
      window.removeEventListener('pointerdown', onPointer);
      const active = document.activeElement;
      if (!active || active === document.body || panelRef.current?.contains(active)) {
        prevFocused?.focus();
      }
    };
  }, [open, onClose, setNotice]);

  if (!open) return null;

  return (
    <>
      {/* Phone scrim: the sheet takes the lower part of the screen. */}
      <div
        aria-hidden="true"
        className="fixed inset-0 z-40 bg-black/45 md:hidden"
        // Close on the scrim's own click so the tap never falls through to the header trigger.
        onPointerDown={(e) => e.stopPropagation()}
        onClick={(e) => {
          e.preventDefault();
          onClose();
        }}
      />
      <div
        ref={panelRef}
        role="dialog"
        tabIndex={-1}
        aria-label={t('pendingTitle')}
        className="neu-panel lb-animate-in fixed inset-x-0 bottom-0 z-50 flex max-h-[82dvh] flex-col overflow-hidden !rounded-b-none focus:outline-none md:inset-x-auto md:bottom-auto md:right-4 md:top-[4.2rem] md:max-h-[min(78vh,40rem)] md:w-[26rem] md:!rounded-b-[var(--lb-radius-panel)]"
        style={{ paddingBottom: 'env(safe-area-inset-bottom)' }}
      >
        <div className="mx-auto mt-2 h-1 w-10 shrink-0 rounded-full bg-[var(--lb-border-strong)] md:hidden" />
        <div className="flex shrink-0 items-center justify-between gap-2 border-b border-[var(--lb-border)] px-4 py-3">
          <div className="flex min-w-0 items-center gap-2">
            <Fellow archetype="nib" mood={approvals.length > 0 ? 'waiting' : 'idle'} size={28} className="-my-1" />
            <h2 className="truncate text-sm font-semibold">
              {approvals.length > 0
                ? t('waitingOnYou', { n: approvals.length })
                : t('nonePending')}
            </h2>
          </div>
          <div className="flex shrink-0 items-center gap-1">
            <button
              type="button"
              onClick={onOpenFull}
              title={t('openApprovalsPage')}
              aria-label={t('openApprovalsPage')}
              className="neu-btn flex h-9 pointer-coarse:h-11 w-9 pointer-coarse:w-11 items-center justify-center"
            >
              <ExternalLink aria-hidden="true" className="h-4 w-4 lb-text-muted" />
            </button>
            <button
              type="button"
              onClick={onClose}
              aria-label={t('closeApprovals')}
              className="neu-btn flex h-9 pointer-coarse:h-11 w-9 pointer-coarse:w-11 items-center justify-center"
            >
              <X aria-hidden="true" className="h-4 w-4" />
            </button>
          </div>
        </div>

        {notice && (
          <p
            role="status"
            aria-live="polite"
            className={`mx-3 mt-3 shrink-0 rounded-[var(--lb-radius-well)] border px-3 py-2 text-xs font-medium ${
              notice.ok ? 'lb-badge-ok' : 'lb-badge-err'
            }`}
          >
            {notice.text}
          </p>
        )}

        {approvals.length === 0 ? (
          <div className="flex flex-col items-center px-5 py-10 text-center">
            <Fellow archetype="nib" mood="done" size={72} />
            <p className="mt-3 text-sm lb-text-muted">{t('allClearHere')}</p>
          </div>
        ) : (
          <ul role="list" className="lb-scroll-y min-h-0 flex-1 space-y-2.5 p-3">
            {approvals.map((a) => {
              const busy = busyId === a.approval_id;
              // One decision at a time: other items wait instead of failing silently.
              const locked = busyId !== null;
              const isOpen = expanded === a.approval_id;
              return (
                <li key={a.approval_id} className="neu-card p-3.5">
                  <div className="flex items-center justify-between gap-2">
                    <span className="lb-badge-warn inline-flex min-w-0 items-center gap-1 rounded-full border px-2 py-0.5 text-2xs font-medium">
                      <span className="truncate">{friendlyToolLabel(a.tool_name)}</span>
                    </span>
                    <span className="shrink-0 text-2xs lb-text-dim tabular-nums">
                      {fmtRelativePast(a.created_at)}
                      {a.short_code ? ` · #${a.short_code}` : ''}
                    </span>
                  </div>

                  <p
                    className={`mt-2 whitespace-pre-wrap break-words [overflow-wrap:anywhere] text-[13.5px] font-medium leading-snug ${
                      isOpen ? '' : 'line-clamp-3'
                    }`}
                  >
                    {a.action_summary}
                  </p>
                  {a.risk_reason && (
                    <p className={`mt-1 text-xs leading-relaxed lb-text-muted ${isOpen ? '' : 'line-clamp-2'}`}>
                      {a.risk_reason}
                    </p>
                  )}

                  {isOpen && a.args_redacted && (
                    <pre className="neu-well mt-2 max-h-40 overflow-auto whitespace-pre-wrap break-words p-2.5 font-mono text-2xs lb-text-muted">
                      {a.args_redacted}
                    </pre>
                  )}

                  <div className="mt-3 flex flex-wrap items-center gap-2">
                    <button
                      type="button"
                      disabled={locked}
                      onClick={() => void decide(a.approval_id, 'APPROVED', false)}
                      className="neu-btn-gold inline-flex min-h-[44px] flex-1 items-center justify-center gap-1.5 px-3 text-sm font-semibold disabled:opacity-50 md:min-h-[38px]"
                    >
                      <CheckCircle2 aria-hidden="true" className="h-4 w-4" />
                      <span>{busy ? t('confirming') : tc('approve')}</span>
                    </button>
                    {a.thread_id && (
                      <button
                        type="button"
                        disabled={locked}
                        onClick={() => void decide(a.approval_id, 'APPROVED', true)}
                        title={t('approveGrantTitle')}
                        className="neu-btn inline-flex min-h-[44px] items-center justify-center gap-1 px-3 text-xs font-medium disabled:opacity-50 md:min-h-[38px]"
                      >
                        <Zap aria-hidden="true" className="h-3.5 w-3.5 lb-text-accent" />
                        <span>{t('plus30')}</span>
                      </button>
                    )}
                    <button
                      type="button"
                      disabled={locked}
                      onClick={() => void decide(a.approval_id, 'REJECTED', false)}
                      className="neu-btn inline-flex min-h-[44px] items-center justify-center gap-1 px-3 text-xs font-medium text-rose-400 disabled:opacity-50 md:min-h-[38px]"
                    >
                      <XCircle aria-hidden="true" className="h-3.5 w-3.5" />
                      <span>{tc('reject')}</span>
                    </button>
                    <button
                      type="button"
                      onClick={() => setExpanded(isOpen ? null : a.approval_id)}
                      aria-expanded={isOpen}
                      aria-label={isOpen ? t('hideDetails') : t('showDetails')}
                      title={isOpen ? t('hideDetails') : t('showDetails')}
                      className="flex h-9 pointer-coarse:h-11 w-9 pointer-coarse:w-11 items-center justify-center rounded-[var(--lb-radius-btn)] lb-text-muted hover:bg-[var(--lb-surface-hi)]"
                    >
                      <ChevronDown
                        aria-hidden="true"
                        className={`h-4 w-4 transition-transform ${isOpen ? 'rotate-180' : ''}`}
                      />
                    </button>
                  </div>
                </li>
              );
            })}
          </ul>
        )}
      </div>
    </>
  );
}

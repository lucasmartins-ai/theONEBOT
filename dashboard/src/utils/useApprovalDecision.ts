import { useCallback, useState } from 'react';
import { ApiError, api } from '../api/client';
import { translate } from '../i18n';
import { approvalsMsg } from '../i18n/messages/approvals';

export type ApprovalDecision = 'APPROVED' | 'REJECTED';

export interface ApprovalNotice {
  ok: boolean;
  text: string;
}

/**
 * Returns true only when the failure specifically means the approval was already
 * resolved, expired, or no longer exists (HTTP 409 / 404), never swallowing real
 * 5xx server errors that happen to contain the word "conflict".
 */
export function isStaleApprovalError(err: unknown): boolean {
  if (err instanceof ApiError) {
    return err.status === 409 || err.status === 404;
  }
  const raw = err instanceof Error ? err.message : String(err);
  return /\b409\b|already decided|resolved concurrently|não encontrada ou já decidida|não está mais pendente/i.test(
    raw,
  );
}

/**
 * One decision at a time for Tier 2 approvals, shared by the full approvals page
 * and the header tray so both phrase the outcome the same way.
 */
export function useApprovalDecision(onDecided: () => void) {
  const [busyId, setBusyId] = useState<string | null>(null);
  const [notice, setNotice] = useState<ApprovalNotice | null>(null);

  const decide = useCallback(
    async (approvalId: string, decision: ApprovalDecision, grantSession = false) => {
      if (busyId) return;
      setBusyId(approvalId);
      setNotice(null);
      try {
        const res = await api.decideApproval(approvalId, decision, grantSession);
        setNotice({
          ok: true,
          text:
            res.message ||
            (decision === 'APPROVED'
              ? grantSession
                ? translate(approvalsMsg, 'approvedGranted')
                : translate(approvalsMsg, 'approvedResumed')
              : translate(approvalsMsg, 'rejectedSafely')),
        });
        onDecided();
      } catch (err) {
        const raw = err instanceof Error ? err.message : '';
        const isStaleConflict = isStaleApprovalError(err);
        setNotice({
          ok: isStaleConflict,
          text: isStaleConflict
            ? translate(approvalsMsg, 'approvalAlreadyResolved')
            : raw || translate(approvalsMsg, 'decisionFailed'),
        });
        // Always refresh so stale/superseded approvals disappear instead of staying clickable.
        onDecided();
      } finally {
        setBusyId(null);
      }
    },
    [busyId, onDecided],
  );

  return { busyId, notice, setNotice, decide };
}

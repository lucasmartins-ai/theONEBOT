import { useCallback, useState } from 'react';
import { api } from '../api/client';
import { translate } from '../i18n';
import { approvalsMsg } from '../i18n/messages/approvals';

export type ApprovalDecision = 'APPROVED' | 'REJECTED';

export interface ApprovalNotice {
  ok: boolean;
  text: string;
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
        setNotice({
          ok: false,
          text: err instanceof Error ? err.message : translate(approvalsMsg, 'decisionFailed'),
        });
      } finally {
        setBusyId(null);
      }
    },
    [busyId, onDecided],
  );

  return { busyId, notice, setNotice, decide };
}

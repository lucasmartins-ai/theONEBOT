import { describe, expect, test } from 'bun:test';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { ApiError } from '../../api/client';
import { isStaleApprovalError } from '../../utils/useApprovalDecision';
import { classifyMergeBlock, findActiveMergeBlocker } from './WorkerDiffTab';

describe('Swarm safety & mobile regression checks', () => {
  test('SwarmsHubView does not call React hooks after early return', () => {
    const src = readFileSync(resolve(import.meta.dir, '../SwarmsHubView.tsx'), 'utf8');
    const earlyIdx = src.indexOf('if (selectedSwarmId) {');
    expect(earlyIdx).toBeGreaterThan(0);
    const afterEarly = src.slice(earlyIdx);
    expect(afterEarly).not.toMatch(/\buse(?:Memo|State|Effect|Callback|Ref|SyncExternalStore)\s*\(/);
  });

  test('WorkerDiffTab distinguishes dirty main repository from branch merge conflicts', () => {
    const src = readFileSync(resolve(import.meta.dir, './WorkerDiffTab.tsx'), 'utf8');
    expect(src).toContain('uncommitted changes');
    expect(src).toContain('diffDirtyRepoTitle');
    expect(src).toContain('diffRetryMerge');
    expect(src).toContain('diffRebaseResolve');
  });

  test('findActiveMergeBlocker ignores stale blockers superseded by a newer summary or steer', () => {
    const staleThenReady = [
      {
        kind: 'blocker',
        from_node: 'coordinator',
        to_node: 'system-network-audit',
        body: 'Merge conflict or blocked merge for `system-network-audit`: io: task `tsk_1` is in status `FAILED` (expected WAITING_APPROVAL). Ask worker to rebase & resolve.',
      },
      {
        kind: 'summary',
        from_node: 'system-network-audit',
        to_node: 'coordinator',
        body: 'Worker verified & cross-reviewed. Ready for merge approval.',
      },
    ];
    expect(findActiveMergeBlocker(staleThenReady, 'system-network-audit')).toBeNull();

    const activeDirty = [
      ...staleThenReady,
      {
        kind: 'blocker',
        from_node: 'coordinator',
        to_node: 'system-network-audit',
        body: 'Merge blocked for `system-network-audit` (dirty target repository): target repository has uncommitted changes in overlapping file(s) (src/app.ts).',
      },
    ];
    expect(findActiveMergeBlocker(activeDirty, 'system-network-audit')).toContain('dirty target');
  });

  test('classifyMergeBlock never misclassifies legacy FAILED status boilerplate as branch conflict', () => {
    expect(
      classifyMergeBlock(
        'Merge conflict or blocked merge for `system-network-audit`: io: task `tsk_1` is in status `FAILED` (expected WAITING_APPROVAL). Ask worker to rebase & resolve.',
      ),
    ).toBe('other_error');
    expect(
      classifyMergeBlock(
        'target repository `/repo` has uncommitted changes in overlapping file(s) (a.ts); clean or stash before merging',
      ),
    ).toBe('dirty_repo');
    expect(
      classifyMergeBlock(
        'target repository `/repo` has staged uncommitted changes (a.ts); commit or unstage before merging',
      ),
    ).toBe('dirty_repo');
    expect(
      classifyMergeBlock(
        'Merge conflict or blocked merge for `feat`: worktree: git merge failed: CONFLICT (content): Merge conflict in src/app.ts Automatic merge failed',
      ),
    ).toBe('branch_conflict');
    expect(
      classifyMergeBlock(
        'branch `nexus/tsk_1` moved after approval (expected `aaa`, found `bbb`)',
      ),
    ).toBe('branch_conflict');
  });

  test('isStaleApprovalError separates 409/404 stale approvals from 500 server failures', () => {
    expect(
      isStaleApprovalError(
        new ApiError(409, 'Aprovação `apr_1` não encontrada ou já decidida.'),
      ),
    ).toBe(true);
    expect(isStaleApprovalError(new ApiError(404, 'Not found'))).toBe(true);
    expect(
      isStaleApprovalError(new ApiError(500, 'database lock conflict while saving audit')),
    ).toBe(false);
    expect(isStaleApprovalError(new Error('network timeout'))).toBe(false);
  });

  test('ProjectShell keeps project heading visible on mobile viewports', () => {
    const src = readFileSync(resolve(import.meta.dir, './ProjectShell.tsx'), 'utf8');
    expect(src).not.toContain("hidden min-w-0 sm:block");
    expect(src).toContain('<h1');
  });
});

import { describe, expect, test } from 'bun:test';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';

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

  test('ProjectShell keeps project heading visible on mobile viewports', () => {
    const src = readFileSync(resolve(import.meta.dir, './ProjectShell.tsx'), 'utf8');
    expect(src).not.toContain("hidden min-w-0 sm:block");
    expect(src).toContain('<h1');
  });
});

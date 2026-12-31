import { expect, test } from 'bun:test';
import { diagnostics } from './diagnostics';

test('diagnostics include only safe counts and known states', () => {
  const snapshot = {
    overall: 'private', issues: ['private'], daemon: { pid: 21 },
    scheduler: { failing: 1, overdue: -1, pending_retries: 'private', name: 'private' },
    slots_summary: { ready: 0, cooldown: 2, token: 'private' },
  };
  expect(diagnostics(snapshot)).toEqual({
    state: 'unknown', failing: 1, overdue: null, retries: null, ready: 0, cooldown: 2,
  });
  expect(diagnostics({ ...snapshot, overall: 'degraded' }).state).toBe('degraded');
});

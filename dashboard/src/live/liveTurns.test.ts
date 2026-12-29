import { afterEach, describe, expect, it } from 'bun:test';
import {
  liveTurns,
  resetLiveTurnsForTest,
  visibleThreadTurn,
} from './liveTurns';
import { nextReveal } from './useSmoothText';

describe('liveTurns selectors and text smoothing', () => {
  afterEach(() => {
    resetLiveTurnsForTest();
  });

  it('keeps writing task order and clears finished turns once completed', () => {
    liveTurns.frame({
      event_type: 'ASSISTANT_PARTIAL',
      task_id: 'tsk_1',
      thread_id: 'th_a',
      source: 'theonebot',
      text: 'Hello',
      done: false,
      phase: 'writing',
    });
    liveTurns.frame({
      event_type: 'ASSISTANT_PARTIAL',
      task_id: 'tsk_2',
      thread_id: 'th_b',
      source: 'claude',
      text: 'Working',
      done: false,
      phase: 'writing',
    });

    const first = liveTurns.get().turns.tsk_1;
    // Updating tsk_2 leaves tsk_1 object identity untouched for task-scoped subscribers.
    liveTurns.frame({
      event_type: 'ASSISTANT_PARTIAL',
      task_id: 'tsk_2',
      thread_id: 'th_b',
      source: 'claude',
      text: 'Working hard',
      done: false,
      phase: 'writing',
    });
    expect(liveTurns.get().turns.tsk_1).toBe(first);

    liveTurns.frame({
      event_type: 'ASSISTANT_PARTIAL',
      task_id: 'tsk_1',
      thread_id: 'th_a',
      source: 'theonebot',
      text: 'Hello world',
      done: true,
      phase: 'done',
    });
    const saved = [
      {
        msg_id: 1,
        thread_id: 'th_a',
        role: 'assistant' as const,
        content: 'Hello world',
        task_id: 'tsk_1',
        tokens_in: 1,
        tokens_out: 2,
        created_at: 1000,
      },
    ];
    expect(visibleThreadTurn(liveTurns.get().turns.tsk_1 ?? null, saved)).toBeNull();
  });

  it('nextReveal catches up quickly while preserving common prefix on step reset', () => {
    expect(nextReveal('', 'abcdef')).toBe('abcd');
    expect(nextReveal('Hello old', 'Hello new')).toBe('Hello new');
  });
});

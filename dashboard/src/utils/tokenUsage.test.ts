import { expect, test } from 'bun:test';
import { cacheShare, quotaLevel } from './tokenUsage';

test('cache share distinguishes no data, inconsistent counts and a real zero', () => {
  expect(cacheShare(0, 0)).toBe('—');
  expect(cacheShare(10, 20)).toBe('—');
  expect(cacheShare(10, 0)).toBe('0%');
  expect(cacheShare(8, 3)).toBe('37.5%');
});

test('quota meters preserve the real limit and mark pressure at 80 percent', () => {
  expect(quotaLevel(20, 0)).toBeNull();
  expect(quotaLevel(undefined, 10)).toBeNull();
  expect(quotaLevel(8, 10)).toEqual({ width: 80, near: true, reached: false });
  expect(quotaLevel(12, 10)).toEqual({ width: 100, near: true, reached: true });
});

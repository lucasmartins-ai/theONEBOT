export function cacheShare(input: number, read: number): string {
  if (!Number.isFinite(input) || !Number.isFinite(read) || input <= 0 || read < 0 || read > input) return '—';
  return Math.round(read * 1000 / input) / 10 + '%';
}

export function quotaLevel(used?: number, limit?: number | null) {
  if (used == null || !Number.isFinite(used) || used < 0 || !limit || !Number.isFinite(limit) || limit < 0) return null;
  const width = Math.min(100, used / limit * 100);
  return { width, near: width >= 80, reached: used >= limit };
}

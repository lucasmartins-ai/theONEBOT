function count(value: unknown) {
  return typeof value === 'number' && Number.isSafeInteger(value) && value >= 0 ? value : null;
}

// Never serialize the health response itself. Issues can contain project and account details.
export function diagnostics({ overall, scheduler, slots_summary }: {
  overall: string;
  scheduler: { failing: unknown; overdue: unknown; pending_retries: unknown };
  slots_summary: { ready: unknown; cooldown: unknown };
}) {
  return {
    state: ['healthy', 'degraded', 'critical'].includes(overall) ? overall : 'unknown',
    failing: count(scheduler.failing),
    overdue: count(scheduler.overdue),
    retries: count(scheduler.pending_retries),
    ready: count(slots_summary.ready),
    cooldown: count(slots_summary.cooldown),
  };
}

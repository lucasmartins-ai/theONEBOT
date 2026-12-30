import type { SwarmMemberState, SwarmNodeStage, SwarmStatus } from '../../api/swarm';

/** The four colours a status dot may take; see `.lb-dot` in index.css. */
export type DotTone = 'busy' | 'ok' | 'ask' | 'bad' | 'idle';

export function swarmStatusTone(status: SwarmStatus): DotTone {
  switch (status) {
    case 'RUNNING':
    case 'PLANNING':
      return 'busy';
    case 'AWAITING_PLAN':
      return 'ask';
    case 'DONE':
      return 'ok';
    case 'FAILED':
      return 'bad';
    default:
      return 'idle';
  }
}

export function memberTone(state: SwarmMemberState, stage: SwarmNodeStage): DotTone {
  if (state === 'killed') return 'idle';
  if (state === 'paused_quota') return 'ask';
  if (stage === 'failed') return 'bad';
  if (stage === 'blocked' || stage === 'awaiting_merge') return 'ask';
  if (state === 'working') return 'busy';
  if (state === 'done') return 'ok';
  return 'idle';
}

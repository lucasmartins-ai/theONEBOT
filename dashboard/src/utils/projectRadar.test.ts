import { describe, expect, it } from 'bun:test';
import type {
  ExternalSession,
  FollowUpSuggestionItem,
  ProjectInfo,
  ThreadSummary,
} from '../api/client';
import type { SwarmListItem } from '../api/swarm';
import type { RingState } from '../components/RingEmblem';
import {
  filterFollowUpsFuzzy,
  sortProjectsActiveFirst,
  sortSessionsActiveFirst,
  sortSwarmsActiveFirst,
  sortThreadsActiveFirst,
} from './projectRadar';

function mkProject(id: string, lastActivityAt: number): ProjectInfo {
  return {
    project_id: id,
    name: id,
    repo_path: `/Users/dev/${id}`,
    last_activity_at: lastActivityAt,
  };
}

function mkSwarm(id: string, pid: string, status: SwarmListItem['status'], updatedAt: number, attention = false): SwarmListItem {
  return {
    swarm_id: id,
    project_id: pid,
    root_task_id: `tsk_${id}`,
    title: id,
    goal: id,
    autonomy_mode: 'assisted',
    status,
    max_concurrency: 2,
    created_at: updatedAt - 10,
    updated_at: updatedAt,
    node_counts: {
      total: 1,
      queued: 0,
      coding: status === 'RUNNING' ? 1 : 0,
      verifying: 0,
      reviewing: 0,
      awaiting_merge: attention ? 1 : 0,
      done: status === 'DONE' ? 1 : 0,
      blocked: 0,
      failed: 0,
    },
  };
}

describe('projectRadar utilities', () => {
  it('sorts projects with attention and active work first, keeping active archived items visible', () => {
    const projects = [
      mkProject('idle_new', 5000),
      mkProject('archived_idle', 9000),
      mkProject('archived_active', 100),
      mkProject('active_swarm', 200),
      mkProject('needs_ok', 50),
    ];

    const { active, archived } = sortProjectsActiveFirst(projects, {
      archivedIds: new Set(['archived_idle', 'archived_active']),
      swarmByProject: new Map([
        ['needs_ok', { active: 1, attention: 2 }],
        ['active_swarm', { active: 1, attention: 0 }],
      ]),
      taskByProject: new Map([['archived_active', { active: 1 }]]),
      busyProjectIds: new Set(),
    });

    expect(active.map((p) => p.project_id)).toEqual([
      'needs_ok',
      'active_swarm',
      'archived_active',
      'idle_new',
    ]);
    expect(archived.map((p) => p.project_id)).toEqual(['archived_idle']);
  });

  it('sorts threads with approval first, working second, and newest idle next', () => {
    const threads: ThreadSummary[] = [
      { thread_id: 't_idle_new', channel: 'web', autonomy_mode: 'balanced', created_at: 1, updated_at: 300 },
      { thread_id: 't_idle_old', channel: 'web', autonomy_mode: 'balanced', created_at: 1, updated_at: 100 },
      { thread_id: 't_work', channel: 'web', autonomy_mode: 'balanced', created_at: 1, updated_at: 50 },
      { thread_id: 't_apr', channel: 'web', autonomy_mode: 'balanced', created_at: 1, updated_at: 10 },
    ];
    const busy = new Map<string, RingState>([
      ['t_work', 'thinking'],
      ['t_apr', 'approval'],
    ]);
    expect(sortThreadsActiveFirst(threads, busy).map((t) => t.thread_id)).toEqual([
      't_apr',
      't_work',
      't_idle_new',
      't_idle_old',
    ]);
  });

  it('sorts sessions and swarms with active entries ahead of recent idle ones', () => {
    const sessions: ExternalSession[] = [
      { source: 'claude-code', session_id: 's_new', project_id: 'p1', project: 'p1', repo_path: '/p1', title: 'new', updated_at: 900, size_bytes: 10 },
      { source: 'codex-cli', session_id: 's_busy', project_id: 'p1', project: 'p1', repo_path: '/p1', title: 'busy', updated_at: 100, size_bytes: 10 },
    ];
    expect(sortSessionsActiveFirst(sessions, new Set(['codex-cli:s_busy'])).map((s) => s.session_id)).toEqual([
      's_busy',
      's_new',
    ]);

    const swarms = [
      mkSwarm('sw_done', 'p1', 'DONE', 900, false),
      mkSwarm('sw_run', 'p1', 'RUNNING', 100, false),
      mkSwarm('sw_attn', 'p1', 'RUNNING', 50, true),
    ];
    expect(sortSwarmsActiveFirst(swarms).map((s) => s.swarm_id)).toEqual(['sw_attn', 'sw_run', 'sw_done']);
  });

  it('filters follow-ups deterministically with typos, accents, and domain synonyms', () => {
    const items: FollowUpSuggestionItem[] = [
      {
        suggestion_id: '1',
        project_id: 'theonebot',
        project_name: 'theONEBOT',
        kind: 'security_audit',
        domain: 'security',
        recommended_mode: 'swarm',
        title: 'Revisão de segurança em theONEBOT',
        reason: 'Auth & tokens alterados',
        action_prompt: 'Check auth',
        evidence: ['signal:auth'],
        matched_keywords: ['auth'],
        base_score: 0.74,
        fuzzy_score: 0.9,
        final_score: 0.8,
        updated_at: 500,
      },
      {
        suggestion_id: '2',
        project_id: 'web',
        project_name: 'Site',
        kind: 'perf_check',
        domain: 'performance',
        recommended_mode: 'chat',
        title: 'Medir baseline de performance',
        reason: 'Bundle grande',
        action_prompt: 'Measure bundle',
        evidence: ['signal:bundle'],
        matched_keywords: ['bundle'],
        base_score: 0.72,
        fuzzy_score: 0.8,
        final_score: 0.75,
        updated_at: 400,
      },
    ];

    expect(filterFollowUpsFuzzy(items, 'segurnaca').map((i) => i.suggestion_id)).toEqual(['1']);
    expect(filterFollowUpsFuzzy(items, 'travando').map((i) => i.suggestion_id)).toEqual(['2']);
    expect(filterFollowUpsFuzzy(items, '   ').length).toBe(2);
  });
});

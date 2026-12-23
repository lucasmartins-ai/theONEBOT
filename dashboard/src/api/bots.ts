import { ApiError, getToken } from './client';

/** Bots area client (`/api/v1/bots`, see crates/nexus-daemon/src/bots.rs). */

export type BotKind = 'assistant' | 'researcher' | 'coder' | 'writer' | 'monitor' | 'custom';
/** `orb`, `pixel` and `bloom` are legacy looks: saved bots keep them, drawn as an archetype. */
export type BotLook = 'ring' | 'pip' | 'sage' | 'grak' | 'wren' | 'rook' | 'nib' | 'orb' | 'pixel' | 'bloom';

export interface BotInput {
  name: string;
  kind: BotKind;
  look: BotLook;
  hue: number;
  persona: string;
  task_prompt: string;
  role: string;
  tools: string[];
  schedule: string | null;
  schedule_enabled: boolean;
}

export interface Bot extends BotInput {
  id: string;
  cron_id: string;
  created_at: number;
  updated_at: number;
}

async function call<T>(path: string, init?: RequestInit): Promise<T> {
  const headers = new Headers(init?.headers);
  const token = getToken();
  if (token) headers.set('Authorization', `Bearer ${token}`);
  if (init?.body) headers.set('Content-Type', 'application/json');
  const res = await fetch(path, { ...init, headers });
  if (!res.ok) {
    const text = await res.text();
    throw new ApiError(res.status, text || `HTTP ${res.status}`);
  }
  return (await res.json()) as T;
}

const one = (id: string) => `/api/v1/bots/${encodeURIComponent(id)}`;

export const botsApi = {
  list: () => call<{ bots: Bot[]; roles: string[] }>('/api/v1/bots'),
  create: (b: BotInput) =>
    call<{ bot: Bot }>('/api/v1/bots', { method: 'POST', body: JSON.stringify(b) }),
  update: (id: string, b: BotInput) =>
    call<{ bot: Bot }>(one(id), { method: 'PUT', body: JSON.stringify(b) }),
  remove: (id: string) => call<{ deleted: string }>(one(id), { method: 'DELETE' }),
  run: (id: string) => call<{ started: string }>(`${one(id)}/run`, { method: 'POST' }),
};

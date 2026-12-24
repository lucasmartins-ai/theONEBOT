/**
 * Dev-only lab (`/__lab` on `vite` dev; never in the production bundle): every mascot
 * state side by side, a scripted live session through the real mascot store, and the
 * Bots area on an in-memory fake API. Lets you check the UI without a daemon token.
 */
import { useMemo, useState } from 'react';
import { translate, useT } from '../i18n';
import { labMsg } from '../i18n/messages/lab';
import { ApprovalsTray } from '../components/ApprovalsTray';
import { Fellow } from '../components/Fellow';
import type { ApprovalItem } from '../api/client';
import { ARCHETYPES, ARCHETYPE_INFO, type Mood } from '../mascot/crew';
import { ThemeProvider } from '../theme/ThemeProvider';
import { MascotBody, MascotCaption } from '../components/CompanionMascot';
import { MascotHub } from '../components/MascotHub';
import { captionFor, type MascotState } from '../mascot/mascotMachine';
import { mascotStore } from '../mascot/mascotStore';
import { MascotStudio } from '../components/MascotStudio';
import { BotsView } from '../views/BotsView';
import type { Bot } from '../api/bots';

/** `quotaOut` is a lab message key (sample daemon text), resolved at render. */
const STATES: { state: MascotState; detail: string | null }[] = [
  { state: 'idle', detail: null },
  { state: 'thinking', detail: null },
  { state: 'writing', detail: null },
  { state: 'acting', detail: 'Bash' },
  { state: 'approval', detail: null },
  { state: 'done', detail: null },
  { state: 'error', detail: 'quotaOut' },
  { state: 'quota', detail: 'Claude 92%' },
  { state: 'offline', detail: null },
];

// ---- fake daemon for /api/v1/bots and /api/v1/routing (lab only) ----
const now = Math.floor(Date.now() / 1000);
let fakeBotsState: Bot[] | null = null;
/** Seeded on first use, in the language current then (sample persona text). */
function fakeBots(): Bot[] {
  fakeBotsState ??= [
  {
    id: 'bot_lab1',
    cron_id: 'bot_bot_lab1',
    name: translate(labMsg, 'botResearcherName'),
    kind: 'researcher',
    look: 'orb',
    hue: 200,
    persona: translate(labMsg, 'botResearcherPersona'),
    task_prompt: translate(labMsg, 'botResearcherTask'),
    role: 'chat',
    tools: ['web.crawl', 'memory.search'],
    schedule: 'every day at 9am',
    schedule_enabled: true,
    created_at: now,
    updated_at: now,
  },
  {
    id: 'bot_lab2',
    cron_id: 'bot_bot_lab2',
    name: translate(labMsg, 'botReviewerName'),
    kind: 'coder',
    look: 'pixel',
    hue: 140,
    persona: translate(labMsg, 'botReviewerPersona'),
    task_prompt: '',
    role: 'reviewer',
    tools: ['code-review'],
    schedule: null,
    schedule_enabled: false,
    created_at: now,
    updated_at: now,
  },
  {
    id: 'bot_lab3',
    cron_id: 'bot_bot_lab3',
    name: translate(labMsg, 'botWriterName'),
    kind: 'writer',
    look: 'bloom',
    hue: 330,
    persona: translate(labMsg, 'botWriterPersona'),
    task_prompt: translate(labMsg, 'botWriterTask'),
    role: 'chat',
    tools: ['proofread'],
    schedule: '0 18 * * 5',
    schedule_enabled: false,
    created_at: now,
    updated_at: now,
  },
  ];
  return fakeBotsState;
}
const ROLES = ['automation', 'chat', 'coder', 'reviewer'];

const realFetch = window.fetch.bind(window);
window.fetch = async (input, init) => {
  const url = typeof input === 'string' ? input : input instanceof URL ? input.href : input.url;
  const path = new URL(url, window.location.origin).pathname;
  const json = (body: unknown, status = 200) =>
    new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } });
  const method = (init?.method ?? 'GET').toUpperCase();
  if (path === '/api/v1/routing') {
    return json({
      global: {},
      roles: ROLES.map((r) => ({ role: r, strategy: 'fallback', chain: [`claude-${r}`, 'codex', 'agy'] })),
    });
  }
  if (path === '/api/v1/bots' && method === 'GET') return json({ bots: fakeBots(), roles: ROLES });
  if (path === '/api/v1/bots' && method === 'POST') {
    const b = JSON.parse(String(init?.body)) as Bot;
    const bot = { ...b, id: `bot_${Date.now()}`, cron_id: 'x', created_at: now, updated_at: now };
    fakeBotsState = [...fakeBots(), bot];
    return json({ bot }, 201);
  }
  const m = path.match(/^\/api\/v1\/bots\/([^/]+)(\/run)?$/);
  if (m) {
    const id = decodeURIComponent(m[1]);
    if (m[2]) return json({ started: `bot_${id}` }, 202);
    if (method === 'DELETE') {
      fakeBotsState = fakeBots().filter((b) => b.id !== id);
      return json({ deleted: id });
    }
    if (method === 'PUT') {
      const b = JSON.parse(String(init?.body)) as Bot;
      fakeBotsState = fakeBots().map((x) => (x.id === id ? { ...x, ...b } : x));
      return json({ bot: fakeBots().find((x) => x.id === id) });
    }
  }
  return realFetch(input, init);
};

function wait(ms: number) {
  return new Promise((r) => setTimeout(r, ms));
}

let labDone = 0;
function labCtx(connected: boolean, approvals: number, running: number) {
  mascotStore.setContext({ connected, approvals, running, done: labDone, failed: 0 });
}

/** Drives the real store through a typical agent turn. */
async function simulateTurn() {
  const at = () => Math.floor(Date.now() / 1000);
  labCtx(true, 0, 1);
  mascotStore.push({ type: 'TASK_CREATED', taskId: 'lab', createdAt: at() });
  await wait(1800);
  mascotStore.push({ type: 'TOOL_CALL', taskId: 'lab', payload: { tool: 'Bash' }, createdAt: at() });
  await wait(2200);
  mascotStore.push({ type: 'TOOL_RESULT', taskId: 'lab', payload: { tool: 'Bash' }, createdAt: at() });
  await wait(1500);
  for (let i = 0; i < 12; i++) {
    mascotStore.push({ type: 'ASSISTANT_PARTIAL', taskId: 'lab' });
    await wait(200);
  }
  labDone += 1;
  labCtx(true, 0, 0);
}

export function MascotLab() {
  const t = useT(labMsg);
  const [tab, setTab] = useState<'states' | 'bots' | 'crew'>(() => {
    const t = new URLSearchParams(window.location.search).get('tab');
    return t === 'bots' || t === 'crew' ? t : 'states';
  });
  return (
    <ThemeProvider token="">
      <div className="lb-canvas fixed inset-0 flex flex-col">
        <header className="flex flex-wrap items-center gap-2 border-b border-white/10 px-4 py-2">
          <strong className="mr-2 text-sm">{t('title')}</strong>
          {(['states', 'bots', 'crew'] as const).map((tabId) => (
            <button
              key={tabId}
              type="button"
              onClick={() => setTab(tabId)}
              aria-pressed={tab === tabId}
              className="lb-tab"
            >
              {tabId === 'states' ? t('tabStates') : tabId === 'bots' ? t('tabBots') : t('tabCrew')}
            </button>
          ))}
          <span className="ml-auto" />
          <MascotHub size={38} side="below" caption />
        </header>
        {tab === 'crew' ? (
          <CrewPreview />
        ) : tab === 'states' ? (
          <div className="lb-scroll-y flex-1 p-4 sm:p-6">
            <div className="grid grid-cols-2 gap-4 sm:grid-cols-4">
              {STATES.map(({ state, detail }) => (
                <div key={state} className="neu-panel flex flex-col items-center gap-2 p-4">
                  <MascotBody state={state} size={112} />
                  <MascotCaption state={state} caption={captionFor(state, detail === 'quotaOut' ? t('quotaOut') : detail)} />
                  <code className="text-2xs lb-text-dim">{state}</code>
                </div>
              ))}
            </div>
            <div className="mt-6">
              <MascotStudio />
            </div>
            <div className="neu-panel mt-6 flex flex-col items-center gap-3 p-6">
              <p className="text-sm lb-text-muted">{t('liveStore')}</p>
              <MascotHub size={132} side="below" />
              <div className="flex flex-wrap justify-center gap-2">
                <button type="button" className="neu-btn px-3 py-1.5 text-sm" onClick={() => void simulateTurn()}>
                  {t('simulate')}
                </button>
                <button
                  type="button"
                  className="neu-btn px-3 py-1.5 text-sm"
                  onClick={() => labCtx(true, 1, 1)}
                >
                  {t('askApproval')}
                </button>
                <button
                  type="button"
                  className="neu-btn px-3 py-1.5 text-sm"
                  onClick={() => {
                    labCtx(true, 0, 0);
                    mascotStore.push({ type: 'ERROR', payload: { reason: translate(labMsg, 'quotaOut') } });
                  }}
                >
                  {t('error')}
                </button>
                <button
                  type="button"
                  className="neu-btn px-3 py-1.5 text-sm"
                  onClick={() => labCtx(false, 0, 0)}
                >
                  {t('disconnect')}
                </button>
              </div>
            </div>
          </div>
        ) : (
          <div className="min-h-0 flex-1">
            <BotsView />
          </div>
        )}
      </div>
    </ThemeProvider>
  );
}

const labApproval = (): ApprovalItem => ({
  approval_id: 'lab-1',
  task_id: 'lab',
  tool_name: 'shell',
  action_summary: 'git push origin main',
  args_redacted: '{"cmd":"git push origin main"}',
  risk_reason: translate(labMsg, 'riskPush'),
  decision: 'pending',
  created_at: Math.floor(Date.now() / 1000) - 40,
});

/** Every archetype in every mood, plus the approvals tray as Nib guards it. */
function CrewPreview() {
  const t = useT(labMsg);
  const approval = useMemo(labApproval, [t]);
  const moods: Mood[] = ['idle', 'thinking', 'working', 'waiting', 'done', 'tired', 'error', 'asleep'];
  const [trayFull, setTrayFull] = useState(true);
  const [trayOpen, setTrayOpen] = useState(true);
  return (
    <div className="lb-scroll-y flex-1 p-4 sm:p-6">
      <div className="neu-panel overflow-x-auto p-4">
        <table className="text-xs">
          <tbody>
            {ARCHETYPES.map((a) => (
              <tr key={a}>
                <th className="pr-3 text-left font-semibold">{ARCHETYPE_INFO[a].name}</th>
                {moods.map((m) => (
                  <td key={m} className="p-1 text-center">
                    <Fellow archetype={a} mood={m} size={64} />
                    <div className="lb-text-dim">{m}</div>
                  </td>
                ))}
                <td className="p-1">
                  <span className="inline-flex items-center gap-2">
                    <Fellow archetype={a} size={32} />
                    <Fellow archetype={a} size={18} />
                  </span>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      <button
        type="button"
        data-approvals-trigger
        className="neu-btn mt-4 px-3 py-1.5 text-sm"
        onClick={() => {
          setTrayFull((v) => !v);
          setTrayOpen(true);
        }}
      >
        {trayFull ? t('trayEmpty') : t('trayWithApproval')}
      </button>
      <ApprovalsTray
        open={trayOpen}
        approvals={trayFull ? [approval] : []}
        onClose={() => setTrayOpen(false)}
        onRefresh={() => undefined}
        onOpenFull={() => undefined}
      />
    </div>
  );
}

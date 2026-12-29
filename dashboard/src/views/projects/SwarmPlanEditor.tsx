import { useEffect, useMemo, useState } from 'react';
import { AlertTriangle, Play, Plus, Trash2 } from 'lucide-react';
import type {
  PathOverlapWarning,
  PlannedNodeInput,
  SwarmNode,
  SwarmPreferredSource,
} from '../../api/swarm';
import { useT } from '../../i18n';
import { swarmMsg } from '../../i18n/messages/swarm';

interface SwarmPlanEditorProps {
  swarmId: string;
  initialNodes: readonly SwarmNode[];
  serverOverlaps: readonly PathOverlapWarning[];
  onApprove: (nodes: PlannedNodeInput[]) => Promise<void>;
  approving: boolean;
}

const SOURCES: readonly SwarmPreferredSource[] = ['auto', 'claude', 'codex', 'grok', 'antigravity'];

function normalizePath(raw: string): string {
  return raw
    .trim()
    .replace(/\\/g, '/')
    .replace(/^(\.\/)+/, '')
    .replace(/\/+/g, '/')
    .replace(/^\/+|\/+$/g, '');
}

function pathsOverlap(a: string, b: string): boolean {
  if (!a || !b) return false;
  if (a === '.' || b === '.' || a === b) return true;
  return b.startsWith(`${a}/`) || a.startsWith(`${b}/`);
}

function computeClientOverlaps(nodes: readonly PlannedNodeInput[]): PathOverlapWarning[] {
  const n = nodes.length;
  const byKey = new Map(nodes.map((node, i) => [node.node_key, i]));
  const reach: boolean[][] = Array.from({ length: n }, () => Array(n).fill(false));
  for (let i = 0; i < n; i += 1) {
    for (const d of nodes[i].depends_on) {
      const di = byKey.get(d);
      if (di !== undefined) reach[di][i] = true;
    }
  }
  for (let k = 0; k < n; k += 1) {
    for (let i = 0; i < n; i += 1) {
      if (!reach[i][k]) continue;
      for (let j = 0; j < n; j += 1) {
        if (reach[k][j]) reach[i][j] = true;
      }
    }
  }

  const out: PathOverlapWarning[] = [];
  for (let i = 0; i < n; i += 1) {
    for (let j = i + 1; j < n; j += 1) {
      if (reach[i][j] || reach[j][i]) continue;
      for (const pa of nodes[i].owned_paths.map(normalizePath).filter(Boolean)) {
        for (const pb of nodes[j].owned_paths.map(normalizePath).filter(Boolean)) {
          if (pathsOverlap(pa, pb)) {
            out.push({
              node_a: nodes[i].node_key,
              node_b: nodes[j].node_key,
              path_a: pa,
              path_b: pb,
            });
          }
        }
      }
    }
  }
  return out;
}

export function SwarmPlanEditor({
  swarmId,
  initialNodes,
  serverOverlaps,
  onApprove,
  approving,
}: SwarmPlanEditorProps) {
  const t = useT(swarmMsg);
  const [draft, setDraft] = useState<PlannedNodeInput[]>(() =>
    initialNodes.map((n) => ({
      node_key: n.node_key,
      role: n.role,
      fellow: n.fellow,
      title: n.title,
      objective: n.objective,
      owned_paths: n.owned_paths,
      depends_on: n.depends_on,
      preferred_source: n.preferred_source || 'auto',
    })),
  );
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    setDraft(
      initialNodes.map((n) => ({
        node_key: n.node_key,
        role: n.role,
        fellow: n.fellow,
        title: n.title,
        objective: n.objective,
        owned_paths: n.owned_paths,
        depends_on: n.depends_on,
        preferred_source: n.preferred_source || 'auto',
      })),
    );
  }, [swarmId, initialNodes]);

  const liveOverlaps = useMemo(() => {
    const local = computeClientOverlaps(draft);
    return local.length > 0 ? local : serverOverlaps;
  }, [draft, serverOverlaps]);

  const updateNode = (idx: number, patch: Partial<PlannedNodeInput>) => {
    setDraft((prev) => prev.map((item, i) => (i === idx ? { ...item, ...patch } : item)));
  };

  const toggleDep = (idx: number, depKey: string) => {
    setDraft((prev) =>
      prev.map((item, i) => {
        if (i !== idx) return item;
        const has = item.depends_on.includes(depKey);
        return {
          ...item,
          depends_on: has
            ? item.depends_on.filter((d) => d !== depKey)
            : [...item.depends_on, depKey],
        };
      }),
    );
  };

  const serializeOverlap = (ov: PathOverlapWarning) => {
    setDraft((prev) =>
      prev.map((item) =>
        item.node_key === ov.node_b && !item.depends_on.includes(ov.node_a)
          ? { ...item, depends_on: [...item.depends_on, ov.node_a] }
          : item,
      ),
    );
  };

  const addWorker = () => {
    if (draft.length >= 5) return;
    let idx = draft.length + 1;
    let key = `worker_${idx}`;
    const used = new Set(draft.map((d) => d.node_key));
    while (used.has(key)) {
      idx += 1;
      key = `worker_${idx}`;
    }
    setDraft((prev) => [
      ...prev,
      {
        node_key: key,
        role: 'coder',
        title: `Worker ${idx}`,
        objective: '',
        owned_paths: [],
        depends_on: [],
        preferred_source: 'auto',
      },
    ]);
  };

  const removeWorker = (idx: number) => {
    if (draft.length <= 1) return;
    const removedKey = draft[idx].node_key;
    setDraft((prev) =>
      prev
        .filter((_, i) => i !== idx)
        .map((n) => ({
          ...n,
          depends_on: n.depends_on.filter((d) => d !== removedKey),
        })),
    );
  };

  const submit = async () => {
    setError(null);
    try {
      await onApprove(draft);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  return (
    <div
      className="lb-scroll-y flex-1 px-3 py-4 sm:px-6"
      onKeyDown={(e) => {
        if ((e.metaKey || e.ctrlKey) && e.key === 'Enter' && !approving) {
          e.preventDefault();
          void submit();
        }
      }}
    >
      <div className="mx-auto max-w-4xl space-y-4">
        <div className="flex flex-wrap items-start justify-between gap-3">
          <div>
            <h2 className="text-base font-semibold lb-text">{t('planTitle')}</h2>
            <p className="mt-0.5 text-xs lb-text-muted">{t('planSubtitle')}</p>
          </div>
          <div className="flex items-center gap-2">
            {draft.length < 5 && (
              <button
                type="button"
                onClick={addWorker}
                className="neu-btn inline-flex items-center gap-1.5 rounded-[var(--lb-radius-btn)] px-3 py-1.5 text-xs font-medium lb-text"
              >
                <Plus className="h-3.5 w-3.5" />
                <span>{t('planAddWorker')}</span>
              </button>
            )}
            <button
              type="button"
              disabled={approving}
              onClick={() => void submit()}
              className="neu-btn-gold inline-flex items-center gap-1.5 rounded-[var(--lb-radius-btn)] px-4 py-1.5 text-xs font-semibold disabled:opacity-45"
            >
              <Play className="h-3.5 w-3.5" />
              <span>
                {t('planApprove')}
                <span className="hidden opacity-75 lg:inline"> (⌘↵)</span>
              </span>
            </button>
          </div>
        </div>

        {liveOverlaps.length > 0 && (
          <div className="lb-badge-warn space-y-2 rounded-[var(--lb-radius-btn)] border px-3.5 py-2.5 text-xs">
            <div className="flex items-center gap-2 font-semibold">
              <AlertTriangle className="h-4 w-4 shrink-0" />
              <span>{t('planOverlapWarning')}</span>
            </div>
            <ul className="space-y-1">
              {liveOverlaps.map((ov, i) => (
                <li
                  key={`${ov.node_a}-${ov.node_b}-${i}`}
                  className="flex flex-wrap items-center justify-between gap-2 font-mono text-2xs"
                >
                  <span>
                    {ov.node_a} ({ov.path_a}) ↔ {ov.node_b} ({ov.path_b})
                  </span>
                  <button
                    type="button"
                    onClick={() => serializeOverlap(ov)}
                    className="neu-btn rounded-[var(--lb-radius-btn)] px-2 py-0.5 text-2xs font-semibold"
                  >
                    {t('planSerialize')} ({ov.node_a} → {ov.node_b})
                  </button>
                </li>
              ))}
            </ul>
          </div>
        )}

        {error && (
          <div className="lb-badge-err rounded-[var(--lb-radius-btn)] border px-3 py-2 text-xs">
            {error}
          </div>
        )}

        <div className="space-y-3">
          {draft.map((node, idx) => {
            const siblings = draft.filter((_, sIdx) => sIdx !== idx);
            return (
              <article
                key={`${node.node_key}-${idx}`}
                className="neu-card space-y-3 rounded-[var(--lb-radius-card)] p-4"
              >
                <div className="grid grid-cols-1 gap-3 sm:grid-cols-12">
                  <div className="sm:col-span-5">
                    <label className="mb-1 block font-mono text-2xs lb-text-dim">
                      {t('planFieldTitle')}
                    </label>
                    <input
                      value={node.title}
                      onChange={(e) => updateNode(idx, { title: e.target.value })}
                      className="neu-well w-full rounded-[var(--lb-radius-btn)] px-2.5 py-1.5 text-xs focus:outline-none"
                    />
                  </div>
                  <div className="sm:col-span-3">
                    <label className="mb-1 block font-mono text-2xs lb-text-dim">
                      {t('planFieldKey')}
                    </label>
                    <input
                      value={node.node_key}
                      onChange={(e) =>
                        updateNode(idx, {
                          node_key: e.target.value.toLowerCase().replace(/[^a-z0-9_-]/g, ''),
                        })
                      }
                      className="neu-well w-full rounded-[var(--lb-radius-btn)] px-2.5 py-1.5 font-mono text-xs focus:outline-none"
                    />
                  </div>
                  <div className="sm:col-span-3">
                    <label className="mb-1 block font-mono text-2xs lb-text-dim">
                      {t('planFieldSource')}
                    </label>
                    <select
                      value={node.preferred_source}
                      onChange={(e) => updateNode(idx, { preferred_source: e.target.value })}
                      className="neu-well w-full rounded-[var(--lb-radius-btn)] px-2.5 py-1.5 font-mono text-xs focus:outline-none"
                    >
                      {SOURCES.map((src) => (
                        <option key={src} value={src}>
                          {src}
                        </option>
                      ))}
                    </select>
                  </div>
                  <div className="flex items-end justify-end sm:col-span-1">
                    {draft.length > 1 && (
                      <button
                        type="button"
                        onClick={() => removeWorker(idx)}
                        title={t('planRemoveWorker')}
                        aria-label={t('planRemoveWorker')}
                        className="neu-btn flex h-8 w-8 items-center justify-center rounded-[var(--lb-radius-btn)] text-rose-300"
                      >
                        <Trash2 className="h-3.5 w-3.5" />
                      </button>
                    )}
                  </div>
                </div>

                <div>
                  <label className="mb-1 block font-mono text-2xs lb-text-dim">
                    {t('planFieldObjective')}
                  </label>
                  <textarea
                    rows={2}
                    value={node.objective}
                    onChange={(e) => updateNode(idx, { objective: e.target.value })}
                    className="neu-well w-full resize-y rounded-[var(--lb-radius-btn)] p-2 text-xs focus:outline-none"
                  />
                </div>

                <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                  <div>
                    <label className="mb-1 block font-mono text-2xs lb-text-dim">
                      {t('planFieldPaths')}
                    </label>
                    <input
                      value={node.owned_paths.join(', ')}
                      onChange={(e) =>
                        updateNode(idx, {
                          owned_paths: e.target.value
                            .split(',')
                            .map((s) => s.trim())
                            .filter(Boolean),
                        })
                      }
                      className="neu-well w-full rounded-[var(--lb-radius-btn)] px-2.5 py-1.5 font-mono text-xs focus:outline-none"
                    />
                  </div>
                  {siblings.length > 0 && (
                    <div>
                      <span className="mb-1 block font-mono text-2xs lb-text-dim">
                        {t('planFieldDeps')}
                      </span>
                      <div className="flex flex-wrap gap-2">
                        {siblings.map((sib) => {
                          const checked = node.depends_on.includes(sib.node_key);
                          return (
                            <label
                              key={sib.node_key}
                              className="neu-well inline-flex cursor-pointer items-center gap-1.5 rounded-[var(--lb-radius-btn)] px-2 py-1 font-mono text-2xs lb-text-muted"
                            >
                              <input
                                type="checkbox"
                                checked={checked}
                                onChange={() => toggleDep(idx, sib.node_key)}
                                className="accent-[color:var(--lb-accent)]"
                              />
                              <span>{sib.node_key}</span>
                            </label>
                          );
                        })}
                      </div>
                    </div>
                  )}
                </div>
              </article>
            );
          })}
        </div>
      </div>
    </div>
  );
}

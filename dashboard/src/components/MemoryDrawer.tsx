import { useEffect, useRef, useState } from 'react';
import { ArrowUpRight, Database, Search, X } from 'lucide-react';
import { api, type MemoryHit } from '../api/client';
import { useT } from '../i18n';
import { memoryMsg } from '../i18n/messages/memory';

interface MemoryDrawerProps {
  open: boolean;
  onClose: () => void;
  onInsertSnippet?: (text: string) => void;
}

export function MemoryDrawer({ open, onClose, onInsertSnippet }: MemoryDrawerProps) {
  const t = useT(memoryMsg);
  const [query, setQuery] = useState('');
  const [hits, setHits] = useState<MemoryHit[]>([]);
  const [searching, setSearching] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [searchedOnce, setSearchedOnce] = useState(false);
  const panelRef = useRef<HTMLElement | null>(null);

  useEffect(() => {
    if (!open) return;
    const prevFocused = document.activeElement as HTMLElement | null;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        onClose();
        return;
      }
      if (e.key === 'Tab' && panelRef.current) {
        const focusables = panelRef.current.querySelectorAll<HTMLElement>(
          'button:not([disabled]), input:not([disabled]), a[href], [tabindex]:not([tabindex="-1"])',
        );
        if (focusables.length === 0) return;
        const first = focusables[0];
        const last = focusables[focusables.length - 1];
        if (e.shiftKey && document.activeElement === first) {
          e.preventDefault();
          last.focus();
        } else if (!e.shiftKey && document.activeElement === last) {
          e.preventDefault();
          first.focus();
        }
      }
    };
    window.addEventListener('keydown', onKey);
    return () => {
      window.removeEventListener('keydown', onKey);
      prevFocused?.focus();
    };
  }, [open, onClose]);

  if (!open) return null;

  const runSearch = async (e: React.FormEvent) => {
    e.preventDefault();
    const cleaned = query.trim();
    if (!cleaned) return;
    setSearching(true);
    setError(null);
    setSearchedOnce(true);
    try {
      const r = await api.searchMemory(cleaned);
      setHits(r.hits);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setSearching(false);
    }
  };

  return (
    <div className="fixed inset-0 z-50 flex justify-end" role="dialog" aria-modal="true" aria-label={t('title')}>
      <button
        type="button"
        tabIndex={-1}
        aria-label={t('closeSearch')}
        onClick={onClose}
        className="fixed inset-0 bg-black/65 backdrop-blur-[2px]"
      />
      <aside
        ref={panelRef}
        className="neu-panel relative z-10 flex h-full w-full max-w-md flex-col overflow-x-hidden border-l border-[var(--lb-border)] p-4 sm:p-5"
        style={{
          paddingTop: 'max(1rem, env(safe-area-inset-top))',
          paddingBottom: 'max(1rem, env(safe-area-inset-bottom))',
        }}
      >
        <div className="mb-4 flex items-center justify-between gap-2">
          <div className="flex items-center gap-2.5">
            <div className="neu-well flex h-9 w-9 items-center justify-center rounded-xl text-[color:var(--lb-accent)]">
              <Database className="h-4 w-4" />
            </div>
            <div>
              <h2 className="text-sm font-semibold text-[var(--lb-text)]">{t('title')}</h2>
              <p className="text-2xs text-[var(--lb-text-dim)]">{t('subtitle')}</p>
            </div>
          </div>
          <button
            type="button"
            onClick={onClose}
            aria-label={t('close')}
            className="neu-btn flex h-9 pointer-coarse:h-11 w-9 pointer-coarse:w-11 items-center justify-center rounded-xl text-[var(--lb-text-dim)]"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <form onSubmit={runSearch} className="mb-4 flex gap-2">
          <input
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder={t('placeholder')}
            autoFocus
            className="neu-well flex-1 rounded-xl px-3.5 py-2.5 text-[16px] text-[var(--lb-text)] placeholder-[#676660] focus:border-[color:var(--lb-accent)]/45 focus:outline-none sm:text-sm"
          />
          <button
            type="submit"
            disabled={searching || !query.trim()}
            className="neu-btn-gold inline-flex items-center justify-center rounded-xl px-4 py-2.5 text-xs font-semibold disabled:opacity-50"
          >
            <Search className="h-4 w-4" />
          </button>
        </form>

        {error && (
          <p className="mb-3 rounded-xl border border-rose-500/35 bg-rose-950/40 px-3 py-2 font-mono text-xs text-rose-300">
            {error}
          </p>
        )}

        <div className="flex-1 space-y-2.5 overflow-y-auto pr-1">
          {searching && (
            <div className="space-y-2.5">
              {[0, 1, 2].map((n) => (
                <div key={n} className="neu-well h-24 animate-pulse rounded-xl" />
              ))}
            </div>
          )}

          {!searching &&
            hits.map((h) => (
              <article key={h.doc_id} className="neu-card rounded-xl p-3.5">
                <div className="flex items-center justify-between gap-2 font-mono text-2xs">
                  <span className="rounded-md border border-[color:var(--lb-accent)]/25 bg-[color:var(--lb-accent)]/10 px-1.5 py-0.5 text-[color:var(--lb-gold-hi)]">
                    {h.scope}
                  </span>
                  <span className="truncate text-[var(--lb-text-dim)]">{h.doc_id}</span>
                </div>
                <h3 className="mt-2 text-[13px] font-semibold text-[var(--lb-text)]">{h.title}</h3>
                <p className="mt-1 text-xs leading-relaxed text-[var(--lb-text-muted)]">{h.snippet}</p>
                {onInsertSnippet && (
                  <button
                    type="button"
                    onClick={() => {
                      onInsertSnippet(`[${t('contextPrefix')}: ${h.title}]\n${h.snippet}\n\n`);
                      onClose();
                    }}
                    className="neu-btn mt-2.5 inline-flex items-center gap-1 rounded-lg px-2.5 py-1 font-mono text-2xs text-[color:var(--lb-accent)]"
                  >
                    <ArrowUpRight className="h-3 w-3" />
                    {t('insert')}
                  </button>
                )}
              </article>
            ))}

          {!searching && hits.length === 0 && (
            <div className="neu-well rounded-2xl p-6 text-center">
              <p className="text-sm font-medium text-[var(--lb-text)]">
                {searchedOnce ? t('noResults') : t('searchLocal')}
              </p>
              <p className="mt-1 text-xs leading-relaxed text-[var(--lb-text-dim)]">
                {searchedOnce
                  ? t('noResultsHint')
                  : t('searchHint')}
              </p>
            </div>
          )}
        </div>
      </aside>
    </div>
  );
}

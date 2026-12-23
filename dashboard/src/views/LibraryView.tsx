import { useEffect, useId, useMemo, useState } from 'react';
import {
  Check,
  CheckCircle2,
  Copy,
  Edit3,
  FileText,
  MessageSquare,
  Pin,
  Plus,
  Search,
  Trash2,
  X,
} from 'lucide-react';
import { api, type LibraryItem } from '../api/client';
import { CompanionMascot } from '../components/CompanionMascot';
import { MarkdownMessage } from '../components/MarkdownMessage';
import type { RingState } from '../components/RingEmblem';
import { fmtRelativePast } from '../utils/humanize';
import { useModalDialog } from '../utils/useModalDialog';
import { useT } from '../i18n';
import { common } from '../i18n/messages/common';
import { libraryMsg, type LibraryKey } from '../i18n/messages/library';

interface LibraryViewProps {
  items: LibraryItem[];
  selectedItemId?: string | null;
  ringState?: RingState;
  onConsumeSelectedItem?: () => void;
  onRefresh: () => void;
  onDiscussItem: (item: LibraryItem) => void;
  onOpenLearnings?: () => void;
}

type LibraryFilter = 'all' | 'draft' | 'script' | 'decision_sheet' | 'briefing' | 'external';

const KIND_LABEL: Record<string, LibraryKey> = {
  draft: 'kindDraft',
  script: 'kindScript',
  decision_sheet: 'kindDecisionSheet',
  briefing: 'kindBriefing',
  plan: 'kindPlan',
  audit: 'kindAudit',
  note: 'kindNote',
};

export function LibraryView({
  items,
  selectedItemId,
  ringState = 'idle',
  onConsumeSelectedItem,
  onRefresh,
  onDiscussItem,
  onOpenLearnings,
}: LibraryViewProps) {
  const t = useT(libraryMsg);
  const c = useT(common);
  const kindLabel = (kind: string) => (KIND_LABEL[kind] ? t(KIND_LABEL[kind]) : kind);
  const [filter, setFilter] = useState<LibraryFilter>('all');
  const [query, setQuery] = useState('');
  const [activeItem, setActiveItem] = useState<LibraryItem | null>(null);
  const [loadingFull, setLoadingFull] = useState(false);
  const [editing, setEditing] = useState(false);
  const [editTitle, setEditTitle] = useState('');
  const [editBody, setEditBody] = useState('');
  const [saving, setSaving] = useState(false);
  const [copied, setCopied] = useState(false);
  const [confirmDelete, setConfirmDelete] = useState(false);

  const [creatingOpen, setCreatingOpen] = useState(false);
  const [newTitle, setNewTitle] = useState('');
  const [newKind, setNewKind] = useState<LibraryItem['kind']>('note');
  const [newBody, setNewBody] = useState('');

  const detailTitleId = useId();
  const createTitleId = useId();

  const detailDialogRef = useModalDialog(Boolean(activeItem), () => {
    setActiveItem(null);
    setEditing(false);
    setConfirmDelete(false);
  });
  const createDialogRef = useModalDialog(creatingOpen, () => setCreatingOpen(false));

  const openDetail = async (item: LibraryItem) => {
    setActiveItem(item);
    setEditing(false);
    setConfirmDelete(false);
    setLoadingFull(true);
    try {
      const res = await api.libraryItem(item.item_id);
      setActiveItem(res.item);
      setEditTitle(res.item.title);
      setEditBody(res.item.content_md ?? '');
    } catch {
      setEditTitle(item.title);
      setEditBody(item.content_md ?? item.summary);
    } finally {
      setLoadingFull(false);
    }
  };

  useEffect(() => {
    if (!selectedItemId) return;
    const found = items.find((i) => i.item_id === selectedItemId);
    if (found) {
      void openDetail(found);
    } else {
      void api.libraryItem(selectedItemId).then((r) => {
        setActiveItem(r.item);
        setEditTitle(r.item.title);
        setEditBody(r.item.content_md ?? '');
      }).catch(() => {});
    }
    onConsumeSelectedItem?.();
  }, [selectedItemId, items, onConsumeSelectedItem]);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    return items.filter((it) => {
      if (filter === 'external' && it.source !== 'external') return false;
      if (filter !== 'all' && filter !== 'external' && it.kind !== filter) return false;
      if (!q) return true;
      return (
        it.title.toLowerCase().includes(q) ||
        it.summary.toLowerCase().includes(q) ||
        it.category.toLowerCase().includes(q)
      );
    });
  }, [items, filter, query]);

  const handleCopy = async () => {
    const text = activeItem?.content_md ?? editBody;
    if (!text) return;
    try {
      await navigator.clipboard.writeText(text);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1800);
    } catch {
      // ignore clipboard restriction
    }
  };

  const handleSaveEdit = async () => {
    if (!activeItem || !editTitle.trim() || !editBody.trim() || saving) return;
    setSaving(true);
    try {
      await api.updateLibraryItem(activeItem.item_id, {
        title: editTitle.trim(),
        content_md: editBody,
      });
      const updated = await api.libraryItem(activeItem.item_id);
      setActiveItem(updated.item);
      setEditing(false);
      onRefresh();
    } finally {
      setSaving(false);
    }
  };

  const handleApprove = async () => {
    if (!activeItem || saving) return;
    setSaving(true);
    try {
      await api.updateLibraryItem(activeItem.item_id, { status: 'APPROVED' });
      const updated = await api.libraryItem(activeItem.item_id);
      setActiveItem(updated.item);
      onRefresh();
    } finally {
      setSaving(false);
    }
  };

  const handleTogglePin = async () => {
    if (!activeItem || saving) return;
    setSaving(true);
    try {
      await api.updateLibraryItem(activeItem.item_id, { pinned: !activeItem.pinned });
      const updated = await api.libraryItem(activeItem.item_id);
      setActiveItem(updated.item);
      onRefresh();
    } finally {
      setSaving(false);
    }
  };

  const handleDelete = async () => {
    if (!activeItem || saving) return;
    setSaving(true);
    try {
      await api.deleteLibraryItem(activeItem.item_id);
      setActiveItem(null);
      setConfirmDelete(false);
      onRefresh();
    } finally {
      setSaving(false);
    }
  };

  const handleCreate = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!newTitle.trim() || !newBody.trim() || saving) return;
    setSaving(true);
    try {
      await api.createLibraryItem({
        title: newTitle.trim(),
        kind: newKind,
        content_md: newBody,
        status: 'READY',
      });
      setNewTitle('');
      setNewBody('');
      setCreatingOpen(false);
      onRefresh();
    } finally {
      setSaving(false);
    }
  };

  return (
    <div className="lb-scroll-y h-full w-full min-w-0 px-3.5 py-4 pb-24 sm:px-6 sm:py-6 md:pb-8">
      <div className="mx-auto w-full min-w-0 max-w-2xl space-y-4">
        <CompanionMascot variant="medallion" state={ringState} onClick={onOpenLearnings} />

        <div className="flex items-start justify-between gap-3 px-0.5">
          <div>
            <h2 className="text-xl font-semibold tracking-[-0.025em]">{c('navLibrary')}</h2>
            <p className="mt-0.5 text-xs lb-text-muted">
              {t('subtitle')}
            </p>
          </div>
          <button
            type="button"
            onClick={() => setCreatingOpen(true)}
            className="lb-cta-ivory inline-flex min-h-[42px] pointer-coarse:min-h-[44px] shrink-0 items-center gap-1.5 px-4 py-2 text-xs font-semibold"
          >
            <Plus className="lb-cta-icon h-3.5 w-3.5" />
            <span>{t('newNote')}</span>
          </button>
        </div>

        {/* Search + Filter chips */}
        <div className="space-y-2.5">
          <div className="relative">
            <Search
              aria-hidden="true"
              className="pointer-events-none absolute top-1/2 left-3.5 h-4 w-4 -translate-y-1/2 lb-text-dim"
            />
            <input
              type="search"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder={t('searchPlaceholder')}
              aria-label={t('searchLabel')}
              className="neu-well min-h-[44px] w-full rounded-xl py-2 pr-3 pl-10 text-base sm:text-sm focus:outline-none"
            />
          </div>

          <div className="flex flex-wrap gap-1.5" role="group" aria-label={t('filterLabel')}>
            {(
              [
                { id: 'all', label: t('filterAll') },
                { id: 'draft', label: t('filterDrafts') },
                { id: 'script', label: t('filterScripts') },
                { id: 'decision_sheet', label: t('filterDecisionSheets') },
                { id: 'briefing', label: t('filterBriefings') },
                { id: 'external', label: t('filterExternal') },
              ] as const
            ).map((f) => (
              <button
                key={f.id}
                type="button"
                onClick={() => setFilter(f.id)}
                className={`min-h-[36px] pointer-coarse:min-h-[44px] rounded-full px-3 py-1 text-xs font-medium transition ${
                  filter === f.id ? 'neu-active lb-text-accent' : 'neu-btn lb-text-muted'
                }`}
              >
                {f.label}
              </button>
            ))}
          </div>
        </div>

        {filtered.length === 0 ? (
          <section className="neu-panel flex flex-col items-center px-5 py-12 text-center">
            <FileText className="h-8 w-8 lb-text-accent" />
            <h3 className="mt-3 text-base font-semibold">{t('emptyTitle')}</h3>
            <p className="mt-1 max-w-sm text-sm lb-text-muted">
              {t('emptyBody')}
            </p>
          </section>
        ) : (
          <ul role="list" className="space-y-2.5">
            {filtered.map((item) => (
              <li key={item.item_id}>
                <button
                  type="button"
                  onClick={() => void openDetail(item)}
                  className="neu-panel lb-animate-in w-full p-4 text-left transition hover:border-amber-400/35"
                >
                  <div className="flex items-center justify-between gap-2">
                    <div className="flex flex-wrap items-center gap-1.5">
                      <span className="lb-badge-neutral rounded-full border px-2 py-0.5 text-2xs font-medium">
                        {kindLabel(item.kind)}
                      </span>
                      <span className="rounded-full border border-[var(--lb-border)] px-2 py-0.5 text-2xs lb-text-dim">
                        {item.source === 'external' ? t('sourceExternal') : 'theONEBOT'}
                      </span>
                      {item.status === 'APPROVED' && (
                        <span className="lb-badge-ok rounded-full border px-2 py-0.5 text-2xs font-medium">
                          {t('approved')}
                        </span>
                      )}
                      {item.pinned && (
                        <Pin className="h-3 w-3 lb-text-accent" aria-label={t('pinned')} />
                      )}
                    </div>
                    <span className="shrink-0 text-xs lb-text-dim tabular-nums">
                      {fmtRelativePast(item.updated_at)}
                    </span>
                  </div>
                  <h3 className="mt-2 text-[15px] font-semibold leading-snug">{item.title}</h3>
                  {item.summary && (
                    <p className="mt-1 line-clamp-2 text-[13px] leading-relaxed lb-text-muted">
                      {item.summary}
                    </p>
                  )}
                </button>
              </li>
            ))}
          </ul>
        )}
      </div>

      {/* Native <dialog> Reader / Editor Modal */}
      <dialog
        ref={detailDialogRef}
        aria-labelledby={detailTitleId}
        {...({ closedby: 'any' } as Record<string, string>)}
        className="lb-dialog-sheet neu-panel m-auto max-h-[88dvh] w-[min(94vw,44rem)] flex-col overflow-hidden p-0 text-inherit backdrop:bg-black/65 backdrop:backdrop-blur-xs"
      >
        {activeItem && (
          <>
            <div className="flex items-center justify-between gap-2 border-b border-[var(--lb-border)] px-4 py-3.5 sm:px-5">
              <div className="min-w-0 flex-1">
                <span className="text-2xs font-medium lb-text-accent">
                  {kindLabel(activeItem.kind)} ·{' '}
                  {activeItem.source === 'external' ? t('sourceExternal') : 'theONEBOT'}
                </span>
                <h1 id={detailTitleId} className="truncate text-base font-semibold">
                  {activeItem.title}
                </h1>
              </div>
              <div className="flex shrink-0 items-center gap-1.5">
                <button
                  type="button"
                  onClick={() => void handleTogglePin()}
                  aria-label={activeItem.pinned ? t('unpin') : t('pin')}
                  className={`neu-btn flex h-9 pointer-coarse:h-11 w-9 pointer-coarse:w-11 items-center justify-center rounded-xl ${
                    activeItem.pinned ? 'lb-text-accent' : 'lb-text-muted'
                  }`}
                >
                  <Pin className="h-4 w-4" />
                </button>
                <form method="dialog">
                  <button
                    type="submit"
                    aria-label={c('close')}
                    className="neu-btn flex h-9 pointer-coarse:h-11 w-9 pointer-coarse:w-11 items-center justify-center rounded-xl lb-text-muted"
                  >
                    <X className="h-4 w-4" />
                  </button>
                </form>
              </div>
            </div>

            <div className="lb-scroll-y min-h-0 flex-1 px-4 py-4 sm:px-5">
              {loadingFull ? (
                <p className="text-sm lb-text-muted">{t('loadingContent')}</p>
              ) : editing ? (
                <div className="space-y-3">
                  <input
                    type="text"
                    value={editTitle}
                    onChange={(e) => setEditTitle(e.target.value)}
                    className="neu-well w-full rounded-xl px-3.5 py-2 text-base font-medium sm:text-sm focus:outline-none"
                  />
                  <textarea
                    rows={12}
                    value={editBody}
                    onChange={(e) => setEditBody(e.target.value)}
                    className="neu-well w-full rounded-xl px-3.5 py-2.5 font-mono text-base sm:text-xs leading-relaxed focus:outline-none"
                  />
                </div>
              ) : (
                <MarkdownMessage content={activeItem.content_md ?? activeItem.summary} />
              )}
            </div>

            <div className="flex flex-wrap items-center gap-2 border-t border-[var(--lb-border)] px-4 py-3 sm:px-5">
              {editing ? (
                <>
                  <button
                    type="button"
                    disabled={saving}
                    onClick={() => void handleSaveEdit()}
                    className="neu-btn-gold inline-flex min-h-[42px] pointer-coarse:min-h-[44px] items-center gap-1.5 px-4 py-2 text-xs font-semibold"
                  >
                    <Check className="h-3.5 w-3.5" />
                    <span>{saving ? t('saving') : t('saveChanges')}</span>
                  </button>
                  <button
                    type="button"
                    onClick={() => setEditing(false)}
                    className="neu-btn inline-flex min-h-[42px] pointer-coarse:min-h-[44px] items-center px-3.5 py-2 text-xs font-medium"
                  >
                    {c('cancel')}
                  </button>
                </>
              ) : (
                <>
                  <button
                    type="button"
                    onClick={() => void handleCopy()}
                    className="neu-btn-gold inline-flex min-h-[42px] pointer-coarse:min-h-[44px] items-center gap-1.5 px-4 py-2 text-xs font-semibold"
                  >
                    {copied ? <Check className="h-3.5 w-3.5" /> : <Copy className="h-3.5 w-3.5" />}
                    <span>{copied ? t('copiedBang') : t('copyReady')}</span>
                  </button>
                  <button
                    type="button"
                    onClick={() => {
                      const item = activeItem;
                      setActiveItem(null);
                      onDiscussItem(item);
                    }}
                    className="neu-btn inline-flex min-h-[42px] pointer-coarse:min-h-[44px] items-center gap-1.5 px-3 py-2 text-xs font-medium"
                  >
                    <MessageSquare className="h-3.5 w-3.5 lb-text-accent" />
                    <span>{t('discussInChat')}</span>
                  </button>
                  <button
                    type="button"
                    onClick={() => {
                      setEditTitle(activeItem.title);
                      setEditBody(activeItem.content_md ?? '');
                      setEditing(true);
                    }}
                    className="neu-btn inline-flex min-h-[42px] pointer-coarse:min-h-[44px] items-center gap-1.5 px-3 py-2 text-xs font-medium"
                  >
                    <Edit3 className="h-3.5 w-3.5" />
                    <span>{c('edit')}</span>
                  </button>
                  {activeItem.status !== 'APPROVED' && (
                    <button
                      type="button"
                      disabled={saving}
                      onClick={() => void handleApprove()}
                      className="neu-btn inline-flex min-h-[42px] pointer-coarse:min-h-[44px] items-center gap-1.5 px-3 py-2 text-xs font-medium text-emerald-400"
                    >
                      <CheckCircle2 className="h-3.5 w-3.5" />
                      <span>{c('approve')}</span>
                    </button>
                  )}
                  <div className="ml-auto">
                    {confirmDelete ? (
                      <button
                        type="button"
                        disabled={saving}
                        onClick={() => void handleDelete()}
                        className="neu-btn inline-flex min-h-[42px] pointer-coarse:min-h-[44px] items-center gap-1 px-3 py-2 text-xs font-semibold text-rose-400"
                      >
                        <Trash2 className="h-3.5 w-3.5" />
                        <span>{t('confirmDelete')}</span>
                      </button>
                    ) : (
                      <button
                        type="button"
                        onClick={() => setConfirmDelete(true)}
                        aria-label={t('deleteItem')}
                        className="neu-btn flex h-10 pointer-coarse:h-11 w-10 pointer-coarse:w-11 items-center justify-center rounded-xl lb-text-dim hover:text-rose-400"
                      >
                        <Trash2 className="h-4 w-4" />
                      </button>
                    )}
                  </div>
                </>
              )}
            </div>
          </>
        )}
      </dialog>

      {/* Native <dialog> Create Note Modal */}
      <dialog
        ref={createDialogRef}
        aria-labelledby={createTitleId}
        {...({ closedby: 'any' } as Record<string, string>)}
        className="lb-dialog-sheet neu-panel m-auto w-[min(94vw,36rem)] flex-col overflow-hidden p-0 text-inherit backdrop:bg-black/65 backdrop:backdrop-blur-xs"
      >
        <div className="flex items-center justify-between border-b border-[var(--lb-border)] px-4 py-3.5">
          <h1 id={createTitleId} className="text-base font-semibold">
            {t('newDelivery')}
          </h1>
          <form method="dialog">
            <button
              type="submit"
              aria-label={c('close')}
              className="neu-btn flex h-9 pointer-coarse:h-11 w-9 pointer-coarse:w-11 items-center justify-center rounded-xl lb-text-muted"
            >
              <X className="h-4 w-4" />
            </button>
          </form>
        </div>

        <form onSubmit={(e) => void handleCreate(e)} className="space-y-3 p-4">
          <input
            type="text"
            autoFocus
            value={newTitle}
            onChange={(e) => setNewTitle(e.target.value)}
            placeholder={t('titlePlaceholder')}
            className="neu-well w-full rounded-xl px-3.5 py-2.5 text-base sm:text-sm focus:outline-none"
          />
          <select
            value={newKind}
            onChange={(e) => setNewKind(e.target.value as LibraryItem['kind'])}
            className="neu-well w-full rounded-xl px-3.5 py-2.5 text-base sm:text-sm focus:outline-none"
          >
            <option value="note">{t('kindNote')}</option>
            <option value="draft">{t('kindDraft')}</option>
            <option value="script">{t('kindScript')}</option>
            <option value="decision_sheet">{t('kindDecisionSheet')}</option>
            <option value="briefing">{t('kindBriefing')}</option>
            <option value="plan">{t('kindPlan')}</option>
          </select>
          <textarea
            rows={7}
            value={newBody}
            onChange={(e) => setNewBody(e.target.value)}
            placeholder={t('bodyPlaceholder')}
            className="neu-well w-full rounded-xl px-3.5 py-2.5 text-base sm:text-sm focus:outline-none"
          />
          <div className="flex justify-end gap-2">
            <button
              type="button"
              onClick={() => setCreatingOpen(false)}
              className="neu-btn min-h-[42px] pointer-coarse:min-h-[44px] px-4 py-2 text-xs font-medium"
            >
              {c('cancel')}
            </button>
            <button
              type="submit"
              disabled={saving || !newTitle.trim() || !newBody.trim()}
              className="neu-btn-gold min-h-[42px] pointer-coarse:min-h-[44px] px-4 py-2 text-xs font-semibold disabled:opacity-50"
            >
              {saving ? t('saving') : t('saveToLibrary')}
            </button>
          </div>
        </form>
      </dialog>
    </div>
  );
}

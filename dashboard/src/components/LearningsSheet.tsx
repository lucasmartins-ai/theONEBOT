import { useId, useState } from 'react';
import { Brain, Plus, Trash2, X } from 'lucide-react';
import { api, type CompanionLearning } from '../api/client';
import { useModalDialog } from '../utils/useModalDialog';
import { useT } from '../i18n';
import { learningsMsg } from '../i18n/messages/learnings';

interface LearningsSheetProps {
  open: boolean;
  learnings: CompanionLearning[];
  onClose: () => void;
  onRefresh: () => void;
}

const KIND_KEY = {
  preference: 'kindPreference',
  voice_rule: 'kindVoiceRule',
  priority: 'kindPriority',
  anti_pattern: 'kindAntiPattern',
  rhythm: 'kindRhythm',
} as const satisfies Record<CompanionLearning['kind'], string>;

export function LearningsSheet({ open, learnings, onClose, onRefresh }: LearningsSheetProps) {
  const t = useT(learningsMsg);
  const titleId = useId();
  const dialogRef = useModalDialog(open, onClose);
  const [newKind, setNewKind] = useState<CompanionLearning['kind']>('preference');
  const [newStatement, setNewStatement] = useState('');
  const [busyId, setBusyId] = useState<string | null>(null);

  const handleAdd = async (e: React.FormEvent) => {
    e.preventDefault();
    const s = newStatement.trim();
    if (!s || busyId) return;
    setBusyId('new');
    try {
      await api.createLearning({ kind: newKind, statement: s });
      setNewStatement('');
      onRefresh();
    } finally {
      setBusyId(null);
    }
  };

  const toggleActive = async (item: CompanionLearning) => {
    setBusyId(item.learning_id);
    try {
      await api.updateLearning(item.learning_id, { active: !item.active });
      onRefresh();
    } finally {
      setBusyId(null);
    }
  };

  const remove = async (id: string) => {
    setBusyId(id);
    try {
      await api.deleteLearning(id);
      onRefresh();
    } finally {
      setBusyId(null);
    }
  };

  return (
    <dialog
      ref={dialogRef}
      aria-labelledby={titleId}
      {...({ closedby: 'any' } as Record<string, string>)}
      className="lb-dialog-sheet neu-panel m-auto max-h-[86dvh] w-[min(94vw,40rem)] flex-col overflow-hidden p-0 text-inherit backdrop:bg-black/65 backdrop:backdrop-blur-xs"
    >
      <div className="flex items-center justify-between gap-2 border-b border-[var(--lb-border)] px-4 py-3.5 sm:px-5">
        <div className="flex items-center gap-2">
          <Brain className="h-4 w-4 lb-text-accent" />
          <h1 id={titleId} className="text-base font-semibold">
            {t('title')}
          </h1>
        </div>
        <form method="dialog">
          <button
            type="submit"
            aria-label={t('close')}
            className="neu-btn flex h-9 pointer-coarse:h-11 w-9 pointer-coarse:w-11 items-center justify-center rounded-xl lb-text-muted"
          >
            <X className="h-4 w-4" />
          </button>
        </form>
      </div>

      <div className="lb-scroll-y min-h-0 flex-1 space-y-4 p-4 sm:p-5">
        <p className="text-xs leading-relaxed lb-text-muted">
          {t('intro')}
        </p>

        <form onSubmit={(e) => void handleAdd(e)} className="space-y-2 rounded-xl border border-[var(--lb-border)] p-3">
          <div className="flex flex-wrap gap-2">
            <select
              value={newKind}
              onChange={(e) => setNewKind(e.target.value as CompanionLearning['kind'])}
              className="neu-well rounded-xl px-3 py-2 text-base sm:text-xs focus:outline-none"
            >
              <option value="preference">{t(KIND_KEY.preference)}</option>
              <option value="voice_rule">{t(KIND_KEY.voice_rule)}</option>
              <option value="priority">{t(KIND_KEY.priority)}</option>
              <option value="anti_pattern">{t(KIND_KEY.anti_pattern)}</option>
              <option value="rhythm">{t(KIND_KEY.rhythm)}</option>
            </select>
            <input
              type="text"
              value={newStatement}
              onChange={(e) => setNewStatement(e.target.value)}
              placeholder={t('placeholder')}
              className="neu-well min-w-[180px] flex-1 rounded-xl px-3 py-2 text-base sm:text-xs focus:outline-none"
            />
            <button
              type="submit"
              disabled={!newStatement.trim() || busyId === 'new'}
              className="neu-btn-gold inline-flex min-h-[38px] pointer-coarse:min-h-[44px] items-center gap-1 px-3 py-1.5 text-xs font-semibold disabled:opacity-50"
            >
              <Plus className="h-3.5 w-3.5" />
              <span>{t('add')}</span>
            </button>
          </div>
        </form>

        {learnings.length === 0 ? (
          <p className="py-8 text-center text-sm lb-text-muted">
            {t('empty')}
          </p>
        ) : (
          <ul role="list" className="space-y-2.5">
            {learnings.map((l) => (
              <li
                key={l.learning_id}
                className={`rounded-xl border border-[var(--lb-border)] p-3.5 transition ${
                  l.active ? 'bg-[var(--lb-surface-hi)]' : 'opacity-55'
                }`}
              >
                <div className="flex items-start justify-between gap-2">
                  <div className="space-y-1">
                    <span className="lb-badge-neutral inline-block rounded-full border px-2 py-0.5 text-2xs font-medium">
                      {t(KIND_KEY[l.kind])} · {l.category}
                    </span>
                    <p className="text-sm leading-relaxed">{l.statement}</p>
                  </div>
                  <div className="flex shrink-0 items-center gap-1.5">
                    <button
                      type="button"
                      disabled={busyId === l.learning_id}
                      onClick={() => void toggleActive(l)}
                      className="neu-btn min-h-[34px] pointer-coarse:min-h-[44px] px-2.5 text-xs font-medium"
                    >
                      {l.active ? t('active') : t('paused')}
                    </button>
                    <button
                      type="button"
                      disabled={busyId === l.learning_id}
                      onClick={() => void remove(l.learning_id)}
                      aria-label={t('deleteLearning')}
                      className="neu-btn flex h-8 pointer-coarse:h-11 w-8 pointer-coarse:w-11 items-center justify-center rounded-lg lb-text-dim hover:text-rose-400"
                    >
                      <Trash2 className="h-3.5 w-3.5" />
                    </button>
                  </div>
                </div>
              </li>
            ))}
          </ul>
        )}
      </div>
    </dialog>
  );
}

import { useEffect, useMemo, useRef, useState } from 'react';
import {
  ActivityIcon,
  BotsIcon,
  ChatIcon,
  ChatsIcon,
  DiffIcon,
  FeedIcon,
  GoalsIcon,
  HealthIcon,
  IdeasIcon,
  LanguageIcon,
  LearningIcon,
  LibraryIcon,
  MemoryIcon,
  OperationsIcon,
  PaletteIcon,
  PlusIcon,
  PoolIcon,
  ProjectsIcon,
  RefreshIcon,
  SearchIcon,
  SwarmsIcon,
  TerminalIcon,
} from './icons/OnebotIcons';
import type { ExternalSession, ProjectInfo, ThreadSummary } from '../api/client';
import { useTheme } from '../theme/ThemeProvider';
import { BUILT_IN_PRESETS } from '../theme/types';
import type { UiMode } from '../utils/uiMode';
import type { WorkspaceView } from './Sidebar';
import { useLang, useT } from '../i18n';
import { chooseLang } from '../i18n/daemonLang';
import { paletteMsg } from '../i18n/messages/palette';

interface CommandPaletteProps {
  open: boolean;
  uiMode?: UiMode;
  onClose: () => void;
  projects: ProjectInfo[];
  threads: ThreadSummary[];
  externalSessions: ExternalSession[];
  onSelectView: (view: WorkspaceView) => void;
  onNewThread: () => void;
  onSelectThread: (threadId: string) => void;
  onSelectProject: (projectId: string) => void;
  onSelectExternalSession: (projectId: string, source: string, sessionId: string) => void;
  onOpenMemory: () => void;
  onToggleOpsIsle?: () => void;
  onOpenLearnings?: () => void;
  onPulseNow?: () => void;
  showIdeas?: boolean;
  onRefresh: () => void;
}

interface PaletteItem {
  id: string;
  group: string;
  title: string;
  subtitle: string;
  icon: typeof SearchIcon;
  swatch?: string;
  action: () => void;
}

export function CommandPalette({
  open,
  uiMode = 'advanced',
  onClose,
  projects,
  threads,
  externalSessions,
  onSelectView,
  onNewThread,
  onSelectThread,
  onSelectProject,
  onSelectExternalSession,
  onOpenMemory,
  onToggleOpsIsle,
  onOpenLearnings,
  onPulseNow,
  showIdeas = true,
  onRefresh,
}: CommandPaletteProps) {
  const dialogRef = useRef<HTMLDialogElement | null>(null);
  const inputRef = useRef<HTMLInputElement | null>(null);
  const [query, setQuery] = useState('');
  const [selectedIdx, setSelectedIdx] = useState(0);
  const { preferences, applyPreset } = useTheme();
  const t = useT(paletteMsg);
  const lang = useLang();

  // Open/close native <dialog> via showModal() so browser manages top-layer, inert & focus return.
  useEffect(() => {
    const d = dialogRef.current;
    if (!d) return;
    if (open) {
      setQuery('');
      setSelectedIdx(0);
      if (!d.open) d.showModal();
      requestAnimationFrame(() => inputRef.current?.focus());
    } else if (d.open) {
      d.close();
    }
  }, [open]);

  // Safari fallback for `closedby="any"` testing bounding box outside on pointerdown + pointerup.
  useEffect(() => {
    const d = dialogRef.current;
    if (!d) return;
    const onDialogClose = () => {
      if (open) onClose();
    };
    d.addEventListener('close', onDialogClose);

    if ('closedBy' in HTMLDialogElement.prototype) {
      return () => d.removeEventListener('close', onDialogClose);
    }

    let pressedOutside = false;
    const isOutside = (e: PointerEvent) => {
      const r = d.getBoundingClientRect();
      return e.clientX < r.left || e.clientX > r.right || e.clientY < r.top || e.clientY > r.bottom;
    };
    const onDown = (e: PointerEvent) => {
      pressedOutside = isOutside(e);
    };
    const onUp = (e: PointerEvent) => {
      if (pressedOutside && isOutside(e)) d.close();
      pressedOutside = false;
    };
    d.addEventListener('pointerdown', onDown);
    d.addEventListener('pointerup', onUp);
    return () => {
      d.removeEventListener('close', onDialogClose);
      d.removeEventListener('pointerdown', onDown);
      d.removeEventListener('pointerup', onUp);
    };
  }, [open, onClose]);

  const allItems = useMemo<PaletteItem[]>(() => {
    const companionNav: PaletteItem[] = [
      {
        id: 'view-feed',
        group: t('groupCompanion'),
        title: t('openFeed'),
        subtitle: t('openFeedSub'),
        icon: FeedIcon,
        action: () => onSelectView('feed'),
      },
      ...(showIdeas
        ? [
            {
              id: 'view-ideas',
              group: t('groupCompanion'),
              title: t('openIdeas'),
              subtitle: t('openIdeasSub'),
              icon: IdeasIcon,
              action: () => onSelectView('ideas'),
            },
          ]
        : []),
      {
        id: 'view-goals',
        group: t('groupCompanion'),
        title: t('openGoals'),
        subtitle: t('openGoalsSub'),
        icon: GoalsIcon,
        action: () => onSelectView('goals'),
      },
      {
        id: 'view-library',
        group: t('groupCompanion'),
        title: t('openLibrary'),
        subtitle: t('openLibrarySub'),
        icon: LibraryIcon,
        action: () => onSelectView('library'),
      },
      {
        id: 'view-bots',
        group: t('groupCompanion'),
        title: t('openBots'),
        subtitle: t('openBotsSub'),
        icon: BotsIcon,
        action: () => onSelectView('bots'),
      },
      {
        id: 'view-health',
        group: t('groupCompanion'),
        title: t('health'),
        subtitle: t('healthSub'),
        icon: HealthIcon,
        action: () => onSelectView('health'),
      },
    ];
    if (onOpenLearnings) {
      companionNav.push({
        id: 'act-learnings',
        group: t('groupCompanion'),
        title: t('learnings'),
        subtitle: t('learningsSub'),
        icon: LearningIcon,
        action: onOpenLearnings,
      });
    }
    if (onPulseNow) {
      companionNav.push({
        id: 'act-pulse-now',
        group: t('groupCompanion'),
        title: t('pulseNow'),
        subtitle: t('pulseNowSub'),
        icon: IdeasIcon,
        action: onPulseNow,
      });
    }

    const items: PaletteItem[] = [
      ...(uiMode === 'simple' ? companionNav : []),
      {
        id: 'act-new-chat',
        group: t('groupQuick'),
        title: uiMode === 'simple' ? t('newSideChat') : t('newChat'),
        subtitle: t('newChatSub'),
        icon: PlusIcon,
        action: onNewThread,
      },
      ...(onToggleOpsIsle
        ? [
            {
              id: 'act-toggle-ops',
              group: t('groupQuick'),
              title: t('toggleOpsIsle'),
              subtitle: t('toggleOpsIsleSub'),
              icon: OperationsIcon,
              action: onToggleOpsIsle,
            },
          ]
        : []),
      {
        id: 'act-studio',
        group: t('groupQuick'),
        title: t('openStudio'),
        subtitle: t('studioSub'),
        icon: PaletteIcon,
        action: () => onSelectView('studio'),
      },
      ...(uiMode === 'advanced'
        ? [
            {
              id: 'act-memory',
              group: t('groupQuick'),
              title: t('searchMemory'),
              subtitle: t('searchMemorySub'),
              icon: MemoryIcon,
              action: onOpenMemory,
            },
          ]
        : []),
      {
        id: 'act-refresh',
        group: t('groupQuick'),
        title: t('syncAll'),
        subtitle: t('syncAllSub'),
        icon: RefreshIcon,
        action: onRefresh,
      },
      {
        id: 'act-switch-lang',
        group: t('groupQuick'),
        title: lang === 'en' ? t('switchToPt') : t('switchToEn'),
        subtitle: t('switchLangSub'),
        icon: LanguageIcon,
        action: () => chooseLang(lang === 'en' ? 'pt' : 'en'),
      },
      {
        id: 'view-swarms',
        group: t('groupNav'),
        title: t('goSwarms'),
        subtitle: t('goSwarmsSub'),
        icon: SwarmsIcon,
        action: () => onSelectView('swarms'),
      },
      {
        id: 'view-chat',
        group: t('groupNav'),
        title: uiMode === 'simple' ? t('goMainChat') : t('goChat'),
        subtitle: t('chatSub'),
        icon: ChatIcon,
        action: () => onSelectView('chat'),
      },
      ...(uiMode === 'advanced'
        ? [
            ...companionNav,
            {
              id: 'view-projects',
              group: t('groupNav'),
              title: t('goProjects'),
              subtitle: 'Claude Code · Antigravity · Codex',
              icon: ProjectsIcon,
              action: () => onSelectView('projects'),
            },
            {
              id: 'view-activity',
              group: t('groupNav'),
              title: t('goActivity'),
              subtitle: t('activitySub'),
              icon: ActivityIcon,
              action: () => onSelectView('activity'),
            },
            {
              id: 'view-diffs',
              group: t('groupNav'),
              title: t('goDiffs'),
              subtitle: t('diffsSub'),
              icon: DiffIcon,
              action: () => onSelectView('diffs'),
            },
            {
              id: 'view-terminal',
              group: t('groupNav'),
              title: t('goTerminal'),
              subtitle: t('terminalSub'),
              icon: TerminalIcon,
              action: () => onSelectView('terminal'),
            },
            {
              id: 'view-pool',
              group: t('groupNav'),
              title: t('goPool'),
              subtitle: t('poolSub'),
              icon: PoolIcon,
              action: () => onSelectView('pool'),
            },
          ]
        : []),
    ];

    for (const p of preferences.customPresets) {
      items.push({
        id: `preset-custom-${p.id}`,
        group: t('groupMyPresets'),
        title: t('themePrefix', { name: p.name }),
        subtitle: `${p.config.surface}${p.tagline ? `, ${p.tagline}` : ''}`,
        icon: PaletteIcon,
        swatch: p.config.accentHex,
        action: () => applyPreset(p.id),
      });
    }

    for (const p of BUILT_IN_PRESETS) {
      items.push({
        id: `preset-builtin-${p.id}`,
        group: t('groupCurated'),
        title: t('themePrefix', { name: p.name }),
        subtitle: p.tagline,
        icon: PaletteIcon,
        swatch: p.config.accentHex,
        action: () => applyPreset(p.id),
      });
    }

    for (const proj of projects.slice(0, 40)) {
      items.push({
        id: `proj-${proj.project_id}`,
        group: t('groupProjects'),
        title: proj.name || proj.project_id,
        subtitle: proj.repo_path,
        icon: ProjectsIcon,
        action: () => onSelectProject(proj.project_id),
      });
    }

    for (const th of threads.slice(0, 20)) {
      items.push({
        id: `thr-${th.thread_id}`,
        group: t('groupThreads'),
        title: th.title || th.thread_id,
        subtitle: th.channel === 'whatsapp' ? t('whatsappContinuity') : th.pinned_slot || 'Auto',
        icon: ChatIcon,
        action: () => onSelectThread(th.thread_id),
      });
    }

    for (const s of externalSessions.slice(0, 25)) {
      items.push({
        id: `ext-${s.source}-${s.session_id}`,
        group: t('groupExternal'),
        title: s.title || s.session_id,
        subtitle: `${s.source}, ${s.project_id}`,
        icon: ChatsIcon,
        action: () => onSelectExternalSession(s.project_id, s.source, s.session_id),
      });
    }

    return items;
  }, [
    applyPreset,
    lang,
    t,
    externalSessions,
    onNewThread,
    onOpenLearnings,
    onOpenMemory,
    onPulseNow,
    onRefresh,
    onSelectExternalSession,
    onSelectProject,
    onSelectThread,
    onSelectView,
    preferences.customPresets,
    showIdeas,
    projects,
    threads,
    uiMode,
  ]);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return allItems.slice(0, 18);
    return allItems
      .filter(
        (it) =>
          it.title.toLowerCase().includes(q) ||
          it.subtitle.toLowerCase().includes(q) ||
          it.group.toLowerCase().includes(q) ||
          // The page's own id, so its old or English name still finds it ("feed").
          it.id === `view-${q}`,
      )
      .slice(0, 24);
  }, [allItems, query]);

  useEffect(() => {
    setSelectedIdx(0);
  }, [query]);

  const runItem = (item: PaletteItem) => {
    dialogRef.current?.close();
    onClose();
    item.action();
  };

  const handleKeyDown = (e: React.KeyboardEvent) => {
    if (e.key === 'ArrowDown') {
      e.preventDefault();
      setSelectedIdx((i) => (filtered.length === 0 ? 0 : (i + 1) % filtered.length));
    } else if (e.key === 'ArrowUp') {
      e.preventDefault();
      setSelectedIdx((i) =>
        filtered.length === 0 ? 0 : (i - 1 + filtered.length) % filtered.length,
      );
    } else if (e.key === 'Enter' && filtered[selectedIdx]) {
      e.preventDefault();
      runItem(filtered[selectedIdx]);
    }
  };

  return (
    <dialog
      ref={dialogRef}
      aria-label={t('ariaLabel')}
      {...({ closedby: 'any' } as Record<string, string>)}
      className="lb-dialog w-full"
    >
      <div className="neu-panel flex max-h-[75dvh] w-full flex-col overflow-hidden">
        <div className="flex items-center gap-2.5 border-b border-[var(--lb-border)] px-4 py-3">
          <SearchIcon className="h-4 w-4 shrink-0 lb-text-dim" />
          <input
            ref={inputRef}
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={handleKeyDown}
            placeholder={t('placeholder')}
            className="w-full bg-transparent text-[16px] sm:text-sm"
          />
          <kbd className="hidden text-2xs lb-text-dim sm:inline">
            ESC
          </kbd>
        </div>

        <div className="flex-1 overflow-y-auto p-2">
          {filtered.length === 0 ? (
            <p className="py-8 text-center text-xs lb-text-dim">
              {t('noMatch')}
            </p>
          ) : (
            <div className="space-y-1">
              {filtered.map((item, idx) => {
                const Icon = item.icon;
                const active = idx === selectedIdx;
                return (
                  <button
                    key={item.id}
                    type="button"
                    onMouseEnter={() => setSelectedIdx(idx)}
                    onClick={() => runItem(item)}
                    className={`flex w-full items-center justify-between gap-3 rounded-xl px-3 py-2 text-left ${
                      active ? 'neu-active' : 'hover:bg-[var(--lb-surface-hi)]'
                    }`}
                  >
                    <div className="flex min-w-0 items-center gap-2.5">
                      {item.swatch ? (
                        <span
                          className="h-3.5 w-3.5 shrink-0 rounded-full border border-[var(--lb-border-strong)]"
                          style={{ backgroundColor: item.swatch }}
                        />
                      ) : (
                        <Icon className="h-4 w-4 shrink-0 lb-text-dim" />
                      )}
                      <div className="min-w-0">
                        <div className="truncate text-sm font-medium">{item.title}</div>
                        <div className="truncate text-2xs lb-text-muted">
                          {item.subtitle}
                        </div>
                      </div>
                    </div>
                    <span className="shrink-0 text-2xs tracking-wider lb-text-dim">
                      {item.group}
                    </span>
                  </button>
                );
              })}
            </div>
          )}
        </div>
      </div>
    </dialog>
  );
}

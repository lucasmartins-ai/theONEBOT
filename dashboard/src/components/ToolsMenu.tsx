import { useEffect, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import {
  ActivityIcon,
  ApprovalsIcon,
  AutoModeIcon,
  BotsIcon,
  CheckIcon,
  CodeIcon,
  DiffIcon,
  FeedIcon,
  GaugeIcon,
  GoalsIcon,
  HealthIcon,
  IdeasIcon,
  LearningIcon,
  LibraryIcon,
  LinkIcon,
  LogOutIcon,
  OperationsIcon,
  MemoryIcon,
  MoonIcon,
  PaletteIcon,
  PhoneIcon,
  PoolIcon,
  RefreshIcon,
  SetupIcon,
  SimpleModeIcon,
  SunIcon,
  SwarmsIcon,
  TerminalIcon,
  type OnebotIcon,
} from './icons/OnebotIcons';
import { useT } from '../i18n';
import { common } from '../i18n/messages/common';
import { toolsMsg } from '../i18n/messages/tools';
import type { ColorMode } from '../theme/types';
import { buildSimpleModeUrl, type UiMode } from '../utils/uiMode';
import type { WorkspaceView } from './Sidebar';

export interface ToolsMenuProps {
  /** Where the trigger is. `null` opens it as a sheet from the bottom edge. */
  anchor: DOMRect | null;
  view: WorkspaceView;
  uiMode: UiMode;
  colorMode: ColorMode;
  showIdeas: boolean;
  approvalsCount: number;
  healthIssuesCount: number;
  unreadFeedCount: number;
  healthySlots: number;
  totalSlots: number;
  onClose: () => void;
  onSelectView: (view: WorkspaceView) => void;
  onOpenOperations: () => void;
  onOpenLimits: () => void;
  onOpenMemory: () => void;
  onOpenLearnings: () => void;
  onToggleUiMode: (mode: UiMode) => void;
  onChangeColorMode: (mode: ColorMode) => void;
  onRefresh: () => void;
  onLogout: () => void;
}

interface Entry {
  key: string;
  label: string;
  icon: OnebotIcon;
  note?: string;
  attention?: boolean;
  current?: boolean;
  keepOpen?: boolean;
  run: () => void;
}

/** Everything that is not Swarms, Projects or Chat, each with its name written out. */
export function ToolsMenu({
  anchor,
  view,
  uiMode,
  colorMode,
  showIdeas,
  approvalsCount,
  healthIssuesCount,
  unreadFeedCount,
  healthySlots,
  totalSlots,
  onClose,
  onSelectView,
  onOpenOperations,
  onOpenLimits,
  onOpenMemory,
  onOpenLearnings,
  onToggleUiMode,
  onChangeColorMode,
  onRefresh,
  onLogout,
}: ToolsMenuProps) {
  const t = useT(toolsMsg);
  const c = useT(common);
  const isSimple = uiMode === 'simple';
  const panelRef = useRef<HTMLDivElement | null>(null);
  const closeRef = useRef(onClose);
  closeRef.current = onClose;
  const [copied, setCopied] = useState(false);

  useEffect(() => {
    const before = document.activeElement as HTMLElement | null;
    panelRef.current?.focus();
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault();
        closeRef.current();
        return;
      }
      if (e.key !== 'Tab' || !panelRef.current) return;
      const items = panelRef.current.querySelectorAll<HTMLElement>('button:not([disabled])');
      if (items.length === 0) return;
      const first = items[0];
      const last = items[items.length - 1];
      const at = document.activeElement;
      if (e.shiftKey && (at === first || at === panelRef.current)) {
        e.preventDefault();
        last.focus();
      } else if (!e.shiftKey && at === last) {
        e.preventDefault();
        first.focus();
      }
    };
    window.addEventListener('keydown', onKey);
    return () => {
      window.removeEventListener('keydown', onKey);
      // The opened tool may have moved focus already: only give it back when nobody has it.
      if (document.activeElement === document.body) before?.focus();
    };
  }, []);

  const go = (key: WorkspaceView, label: string, icon: OnebotIcon, extra: Partial<Entry> = {}): Entry => ({
    key,
    label,
    icon,
    current: view === key,
    run: () => onSelectView(key),
    ...extra,
  });

  const bot: Entry[] = [
    go('feed', c('navFeed'), FeedIcon, { attention: unreadFeedCount > 0 }),
    ...(showIdeas ? [go('ideas', c('navIdeas'), IdeasIcon)] : []),
    go('goals', c('navGoals'), GoalsIcon),
    go('library', c('navLibrary'), LibraryIcon),
    go('bots', c('navBots'), BotsIcon),
    { key: 'learnings', label: t('learnings'), icon: LearningIcon, run: onOpenLearnings },
  ];

  const work: Entry[] = [
    // The phone's bar hides this button inside a conversation; the sheet always has it.
    ...(anchor === null
      ? [{ key: 'operations', label: t('operations'), icon: OperationsIcon, run: onOpenOperations }]
      : []),
    ...(isSimple
      ? [
          go('approvals', t('approvals'), ApprovalsIcon, {
            attention: approvalsCount > 0,
            note: approvalsCount > 0 ? t('waiting', { n: approvalsCount }) : undefined,
          }),
          go('swarms', 'Swarms', SwarmsIcon),
        ]
      : [
          go('activity', t('activity'), ActivityIcon, {
            attention: approvalsCount > 0,
            note: approvalsCount > 0 ? t('waiting', { n: approvalsCount }) : undefined,
          }),
          go('diffs', 'Diffs', DiffIcon),
          go('terminal', 'Terminal', TerminalIcon),
          { key: 'memory', label: t('memory'), icon: MemoryIcon, run: onOpenMemory },
        ]),
    go('health', t('health'), HealthIcon, {
      attention: healthIssuesCount > 0,
      note: healthIssuesCount > 0 ? t('alerts', { n: healthIssuesCount }) : undefined,
    }),
    ...(isSimple
      ? []
      : [go('pool', t('pool'), PoolIcon)]),
    {
      key: 'limits',
      label: t('limits'),
      icon: GaugeIcon,
      note: totalSlots > 0 ? t('ready', { ready: healthySlots, total: totalSlots }) : undefined,
      run: onOpenLimits,
    },
  ];

  const setup: Entry[] = [
    go('studio', t('theme'), PaletteIcon),
    go('remote', t('remote'), PhoneIcon),
    go('setup', t('setup'), SetupIcon),
    isSimple
      ? { key: 'mode', label: t('fullMode'), icon: CodeIcon, run: () => onToggleUiMode('advanced') }
      : { key: 'mode', label: t('simpleMode'), icon: SimpleModeIcon, run: () => onToggleUiMode('simple') },
    {
      key: 'link',
      label: copied ? t('linkCopied') : t('copyMobileLink'),
      icon: copied ? CheckIcon : LinkIcon,
      keepOpen: true,
      run: () => {
        navigator.clipboard
          .writeText(buildSimpleModeUrl())
          .then(() => {
            setCopied(true);
            window.setTimeout(() => setCopied(false), 1800);
          })
          .catch(() => {
            // Clipboard refused outside a secure context: the label simply does not change.
          });
      },
    },
    { key: 'sync', label: t('sync'), icon: RefreshIcon, run: onRefresh },
    { key: 'logout', label: t('logout'), icon: LogOutIcon, run: onLogout },
  ];

  const groups: { title: string; items: Entry[] }[] = [
    { title: t('groupWork'), items: work },
    { title: t('groupBot'), items: bot },
    { title: t('groupSetup'), items: setup },
  ];

  const body = (
    <>
      <div className={anchor ? 'grid grid-cols-3 gap-x-1' : 'grid grid-cols-1 min-[340px]:grid-cols-2 gap-x-1'}>
        {groups.map((g, i) => (
          <section key={g.title} className={!anchor && i === 2 ? 'min-[340px]:col-span-2' : undefined}>
            <h3 className="lb-menu-label">{g.title}</h3>
            <div className={!anchor && i === 2 ? 'grid grid-cols-1 min-[340px]:grid-cols-2 gap-x-1' : undefined}>
              {g.items.map((it) => {
                const Icon = it.icon;
                return (
                  <button
                    key={it.key}
                    type="button"
                    data-tool={it.key}
                    aria-current={it.current ? 'page' : undefined}
                    onClick={() => {
                      if (!it.keepOpen) onClose();
                      it.run();
                    }}
                    className="lb-menu-item"
                  >
                    <Icon size={18} />
                    <span className="min-w-0 flex-1">
                      <span className="block">{it.label}</span>
                      {it.note && <span className="block text-2xs lb-text-dim tabular-nums">{it.note}</span>}
                    </span>
                    {it.attention && <span aria-hidden="true" className="lb-dot" data-tone="ask" />}
                  </button>
                );
              })}
            </div>
          </section>
        ))}
      </div>

      <div className="lb-menu-sep" />
      <div className="flex items-center justify-between gap-3 px-2.5 py-1">
        <span className="text-[13px] lb-text-muted">{t('appearance')}</span>
        <div className="flex items-center gap-0.5" role="group" aria-label={t('appearance')}>
          {(
            [
              ['auto', t('auto'), AutoModeIcon],
              ['light', t('light'), SunIcon],
              ['dark', t('dark'), MoonIcon],
            ] as const
          ).map(([mode, label, Icon]) => (
            <button
              key={mode}
              type="button"
              aria-pressed={colorMode === mode}
              onClick={() => onChangeColorMode(mode)}
              className="lb-quiet-btn"
            >
              <Icon size={16} />
              <span className={anchor ? undefined : 'hidden min-[400px]:inline'}>{label}</span>
            </button>
          ))}
        </div>
      </div>
    </>
  );

  return createPortal(
    <div className="fixed inset-0 z-50">
      <button
        type="button"
        tabIndex={-1}
        aria-label={c('close')}
        onClick={onClose}
        className={`absolute inset-0 h-full w-full cursor-default ${anchor ? '' : 'bg-black/50'}`}
      />
      <div
        ref={panelRef}
        role="dialog"
        aria-modal="true"
        aria-label={anchor ? t('title') : t('more')}
        tabIndex={-1}
        data-testid="tools-menu"
        className={`lb-menu lb-scroll-y absolute outline-none ${
          anchor ? 'w-[620px]' : 'inset-x-0 bottom-0 max-h-[82dvh] !rounded-b-none !border-x-0 !border-b-0 px-3 pt-3'
        }`}
        style={
          anchor
            ? {
                left: Math.max(8, anchor.left),
                bottom: window.innerHeight - anchor.top + 8,
                maxWidth: 'calc(100vw - 16px)',
                maxHeight: anchor.top - 16,
              }
            : { paddingBottom: 'max(1rem, env(safe-area-inset-bottom))' }
        }
      >
        {body}
      </div>
    </div>,
    document.body,
  );
}

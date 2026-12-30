import { useCallback, useEffect, useId, useState } from 'react';
import {
  ArchiveIcon,
  ChatAddIcon,
  ChatsIcon,
  ComposeIcon,
  RefreshIcon,
  RestoreIcon,
  TerminalIcon,
} from '../../components/icons/OnebotIcons';
import { QuietMenu, type QuietMenuGroup } from '../../components/QuietMenu';
import { TopBarContent, useOperationsItem } from '../../components/TopBar';
import type {
  ArchiveSuggestionItem,
  ClaudeProfileInfo,
  ExternalSession,
  ExternalSource,
  FollowUpSuggestionItem,
  ProjectInfo,
  TaskItem,
} from '../../api/client';
import type { SwarmAttentionItem, SwarmAutonomyMode, SwarmSnapshot } from '../../api/swarm';
import { useT } from '../../i18n';
import { projectsMsg } from '../../i18n/messages/projects';
import { swarmMsg } from '../../i18n/messages/swarm';
import { swarmStore, useProjectSwarms } from '../../live/swarmStore';
import type { UiMode } from '../../utils/uiMode';
import { AttentionStrip } from './AttentionStrip';
import { ProjectComposer } from './ProjectComposer';
import { ProjectRoutinesPanel } from './ProjectRoutinesPanel';
import { ProjectRulesPanel } from './ProjectRulesPanel';
import {
  ProjectSessionsPane,
  type ConversationHeader,
  type PendingExternalDispatch,
} from './ProjectSessionsPane';
import { SwarmCommandCenter } from './SwarmCommandCenter';
import type { InspectorTab } from './WorkerInspector';
import { swarmNeedsYou } from './projectHelpers';

export type ShellTab = 'cockpit' | 'swarms' | 'code' | 'routines' | 'rules';

export interface ProjectFocusTarget {
  seq: number;
  tab: ShellTab;
  swarmId?: string | null;
  nodeKey?: string | null;
  inspectorTab?: InspectorTab;
  draftPrompt?: string | null;
}

function loadAutonomy(projectId: string): SwarmAutonomyMode {
  try {
    const raw = localStorage.getItem(`theonebot_project_autonomy_${projectId}`);
    if (raw === 'auto' || raw === 'assisted') return raw;
  } catch {
    // Ignore storage errors.
  }
  return 'assisted';
}

interface ProjectShellProps {
  project: ProjectInfo;
  tasks: TaskItem[];
  externalSessions: ExternalSession[];
  claudeProfiles?: ClaudeProfileInfo[];
  selectedSession: { source: string; sessionId: string } | null;
  draftSource: ExternalSource;
  liveEventVersion: number;
  uiMode?: UiMode;
  listResetTick?: number;
  focusTarget?: ProjectFocusTarget | null;
  isArchived?: boolean;
  archiveSuggestion?: ArchiveSuggestionItem | null;
  followUps?: FollowUpSuggestionItem[];
  onToggleProjectArchive?: (projectId: string, archived: boolean, reason?: string) => void | Promise<void>;
  onDismissArchiveSuggestion?: (projectId: string) => void | Promise<void>;
  onRunFollowUp?: (item: FollowUpSuggestionItem) => void;
  onSelectProject: (projectId: string | null) => void;
  onSelectSession: (session: { source: string; sessionId: string } | null) => void;
  onChangeDraftSource: (source: ExternalSource) => void;
  onStartProjectChat: (project: ProjectInfo) => void;
  onOpenProjectTerminal: (project: ProjectInfo) => void;
  onRefresh: () => void;
}

function shortenRepoPath(raw: string): string {
  const clean = raw.replace(/\/+$/, '');
  const parts = clean.split('/').filter(Boolean);
  if (parts.length <= 2) return raw;
  return `…/${parts.slice(-2).join('/')}`;
}

/** Below this width the list and the conversation take turns on screen. */
const ONE_PANE = '(max-width: 1023px)';

function useOnePane(): boolean {
  const [narrow, setNarrow] = useState(() => window.matchMedia(ONE_PANE).matches);
  useEffect(() => {
    const query = window.matchMedia(ONE_PANE);
    const update = () => setNarrow(query.matches);
    update();
    query.addEventListener('change', update);
    return () => query.removeEventListener('change', update);
  }, []);
  return narrow;
}

export function ProjectShell({
  project,
  tasks,
  externalSessions,
  claudeProfiles = [],
  selectedSession,
  draftSource,
  liveEventVersion,
  uiMode = 'advanced',
  listResetTick = 0,
  focusTarget = null,
  isArchived = false,
  archiveSuggestion = null,
  followUps = [],
  onToggleProjectArchive,
  onDismissArchiveSuggestion,
  onRunFollowUp,
  onSelectProject,
  onSelectSession,
  onChangeDraftSource,
  onStartProjectChat,
  onOpenProjectTerminal,
  onRefresh,
}: ProjectShellProps) {
  const tp = useT(projectsMsg);
  const ts = useT(swarmMsg);
  const isSimple = uiMode === 'simple';
  const baseId = useId();

  const [tab, setTab] = useState<ShellTab>('cockpit');
  const [swarmComposerOpen, setSwarmComposerOpen] = useState(false);
  const [autonomyMode, setAutonomyMode] = useState<SwarmAutonomyMode>(() =>
    loadAutonomy(project.project_id),
  );
  const [selectedSwarmId, setSelectedSwarmId] = useState<string | null>(null);
  const [selectedNodeKey, setSelectedNodeKey] = useState<string | null>(null);
  const [inspectorTab, setInspectorTab] = useState<InspectorTab>('live');
  const [pendingDispatch, setPendingDispatch] = useState<PendingExternalDispatch | null>(null);
  const [prefillDraft, setPrefillDraft] = useState<{ id: number; text: string } | null>(null);
  const [conversation, setConversation] = useState<ConversationHeader | null>(null);
  const onePane = useOnePane();

  const operationsItem = useOperationsItem();

  const projectSwarms = useProjectSwarms(project.project_id);

  useEffect(() => {
    setAutonomyMode(loadAutonomy(project.project_id));
    setSelectedSwarmId(null);
    setSelectedNodeKey(null);
    setSwarmComposerOpen(false);
    setPrefillDraft(null);
    setTab('cockpit');
  }, [project.project_id]);

  useEffect(() => {
    if (isSimple) {
      setTab((cur) => (cur === 'routines' || cur === 'rules' || cur === 'code' ? 'cockpit' : cur));
    }
    void swarmStore.loadProjectSwarms(project.project_id).catch(() => {});
  }, [project.project_id, liveEventVersion, isSimple]);

  useEffect(() => {
    if (!focusTarget) return;
    setTab(
      isSimple && focusTarget.tab !== 'cockpit' && focusTarget.tab !== 'swarms'
        ? 'swarms'
        : focusTarget.tab,
    );
    if (focusTarget.swarmId !== undefined) setSelectedSwarmId(focusTarget.swarmId);
    if (focusTarget.nodeKey !== undefined) setSelectedNodeKey(focusTarget.nodeKey);
    if (focusTarget.inspectorTab) setInspectorTab(focusTarget.inspectorTab);
    if (focusTarget.draftPrompt) {
      setPrefillDraft({ id: focusTarget.seq, text: focusTarget.draftPrompt });
    }
    if (focusTarget.swarmId) void swarmStore.loadSwarm(focusTarget.swarmId).catch(() => {});
  }, [focusTarget, isSimple]);

  useEffect(() => {
    if (projectSwarms.length === 0) return;
    if (!selectedSwarmId || !projectSwarms.some((s) => s.swarm_id === selectedSwarmId)) {
      const firstId = projectSwarms[0].swarm_id;
      setSelectedSwarmId(firstId);
      void swarmStore.loadSwarm(firstId).catch(() => {});
    }
  }, [projectSwarms, selectedSwarmId]);

  const setAutonomy = useCallback(
    (next: SwarmAutonomyMode) => {
      setAutonomyMode(next);
      try {
        localStorage.setItem(`theonebot_project_autonomy_${project.project_id}`, next);
      } catch {
        // Ignore storage errors.
      }
    },
    [project.project_id],
  );

  const handleFocusAttention = useCallback((item: SwarmAttentionItem) => {
    setSelectedSwarmId(item.swarm_id);
    if (item.node_key) setSelectedNodeKey(item.node_key);
    setInspectorTab(item.kind === 'awaiting_merge' ? 'diff' : 'live');
    setTab('swarms');
    void swarmStore.loadSwarm(item.swarm_id).catch(() => {});
  }, []);

  const handleSwarmCreated = useCallback((snap: SwarmSnapshot) => {
    setSelectedSwarmId(snap.swarm.swarm_id);
    setSelectedNodeKey(snap.nodes[0]?.node_key ?? null);
    setInspectorTab('live');
    setSwarmComposerOpen(false);
    setTab('swarms');
  }, []);

  const handleSendChat = useCallback((text: string, source: ExternalSource) => {
    setPendingDispatch({ id: Date.now(), text, source });
    setTab('cockpit');
  }, []);

  const swarmAttentionCount = projectSwarms.filter(swarmNeedsYou).length;

  const projectWorktreeCount = tasks.filter(
    (tk) => tk.project_id === project.project_id && Boolean(tk.worktree_path || tk.branch_name),
  ).length;

  const visibleTabs = isSimple
    ? ([
        ['cockpit', ts('tabCockpit'), 0],
        ['swarms', ts('tabSwarms'), swarmAttentionCount || projectSwarms.length],
      ] as const)
    : ([
        ['cockpit', ts('tabCockpit'), 0],
        ['swarms', ts('tabSwarms'), swarmAttentionCount || projectSwarms.length],
        ['code', ts('tabCode'), projectWorktreeCount],
        ['routines', ts('tabRoutines'), 0],
        ['rules', ts('tabRules'), 0],
      ] as const);

  const handleTabKeyDown = (e: React.KeyboardEvent<HTMLDivElement>) => {
    const order = visibleTabs.map(([k]) => k);
    const idx = order.indexOf(tab);
    if (idx < 0) return;
    let nextIdx = -1;
    if (e.key === 'ArrowRight') nextIdx = (idx + 1) % order.length;
    else if (e.key === 'ArrowLeft') nextIdx = (idx - 1 + order.length) % order.length;
    else if (e.key === 'Home') nextIdx = 0;
    else if (e.key === 'End') nextIdx = order.length - 1;
    if (nextIdx >= 0) {
      e.preventDefault();
      setTab(order[nextIdx]);
      document.getElementById(`${baseId}-tab-${order[nextIdx]}`)?.focus();
    }
  };

  const friendlyProjectName = project.name || project.project_id;
  const showComposer =
    !isSimple && tab === 'swarms' && (projectSwarms.length === 0 || swarmComposerOpen);
  // On a phone an open conversation owns the screen: its title in the bar, no tabs under it.
  const focused = onePane && conversation?.coversList === true;

  // What is open inside the project, after its name in the bar.
  const openTitle =
    tab === 'swarms'
      ? projectSwarms.find((s) => s.swarm_id === selectedSwarmId)?.title
      : onePane
        ? undefined
        : conversation?.title;

  const menuGroups: QuietMenuGroup[] = [
    {
      items: [
        ...(conversation?.onNew
          ? [{ key: 'new', label: tp('newConversation'), icon: ComposeIcon, run: conversation.onNew }]
          : []),
        ...(conversation?.onRefresh
          ? [
              {
                key: 'refresh',
                label: tp('refreshHistory'),
                icon: RefreshIcon,
                run: conversation.onRefresh,
              },
            ]
          : []),
        ...(isSimple
          ? []
          : [
              {
                key: 'terminal',
                label: tp('projectTerminal'),
                icon: TerminalIcon,
                run: () => onOpenProjectTerminal(project),
              },
              {
                key: 'thread',
                label: tp('openThread'),
                icon: ChatAddIcon,
                run: () => onStartProjectChat(project),
              },
            ]),
      ],
    },
    {
      items:
        onToggleProjectArchive
          ? [
              {
                key: 'archive',
                label: isArchived ? tp('restoreProject') : tp('archiveProject'),
                icon: isArchived ? RestoreIcon : ArchiveIcon,
                run: () =>
                  void onToggleProjectArchive(
                    project.project_id,
                    !isArchived,
                    archiveSuggestion?.reason_code ?? 'manual',
                  ),
              },
            ]
          : [],
    },
    // The Swarm tab has its own menu, but the project's is the one always in the bar.
    { items: operationsItem },
  ].filter((group) => group.items.length > 0);

  return (
    <div className="flex h-full w-full min-w-0 flex-col overflow-hidden">
      <TopBarContent
        onBack={() => {
          if (focused) {
            conversation?.onBackToList();
            return;
          }
          onSelectSession(null);
          onSelectProject(null);
        }}
        backLabel={focused ? tp('backToList') : tp('backToAll')}
        actions={
          menuGroups.length > 0 && (
            <QuietMenu label={tp('projectMenu')} groups={menuGroups} testId="project-menu" />
          )
        }
      >
        {focused ? (
          <h1 className="min-w-0 truncate text-sm font-medium lb-text">{conversation?.title}</h1>
        ) : (
          <div className="flex min-w-0 items-baseline gap-2">
            <h1
              className={`min-w-0 truncate text-sm font-medium lb-text ${openTitle ? 'max-w-[50%] shrink-0' : 'shrink-0 max-lg:shrink'}`}
            >
              {friendlyProjectName}
            </h1>
            {openTitle ? (
              <>
                <span aria-hidden="true" className="lb-text-dim">
                  /
                </span>
                <span className="min-w-0 truncate text-sm lb-text-muted">{openTitle}</span>
              </>
            ) : (
              !isSimple &&
              !project.managed && (
                <span className="lb-code hidden min-w-0 truncate lb-text-dim lg:inline" title={project.repo_path}>
                  {shortenRepoPath(project.repo_path)}
                </span>
              )
            )}
          </div>
        )}
      </TopBarContent>

      <div
        className={`shrink-0 items-center gap-3 border-b border-[var(--lb-border)] pr-3 ${focused ? 'hidden' : 'flex'}`}
      >
      <div
        role="tablist"
        aria-label={friendlyProjectName}
        onKeyDown={handleTabKeyDown}
        className="lb-tab-rail flex min-w-0 flex-1 items-center gap-5 overflow-x-auto px-4 sm:px-5"
      >
        {visibleTabs.map(([key, label, badge]) => (
          <button
            key={key}
            id={`${baseId}-tab-${key}`}
            type="button"
            role="tab"
            data-testid={`project-tab-${key}`}
            aria-selected={tab === key}
            tabIndex={tab === key ? 0 : -1}
            onClick={() => setTab(key)}
            className="lb-tab-underline shrink-0 whitespace-nowrap"
          >
            {label}
            {badge > 0 && <span className="text-2xs lb-text-dim tabular-nums">{badge}</span>}
            {key === 'swarms' && swarmAttentionCount > 0 && (
              <span aria-hidden="true" className="lb-dot !h-1.5 !w-1.5 sm:!hidden" data-tone="ask" />
            )}
          </button>
        ))}
      </div>
      <AttentionStrip projectId={project.project_id} onFocusItem={handleFocusAttention} />
      {conversation?.onToggleList && (
        <button
          type="button"
          onClick={conversation.onToggleList}
          aria-pressed={conversation.listOpen}
          aria-label={conversation.listOpen ? tp('hideList') : tp('showList')}
          title={conversation.listOpen ? tp('hideList') : tp('showList')}
          data-testid="project-list-toggle"
          className="lb-icon-btn max-lg:!hidden"
        >
          <ChatsIcon size={18} />
        </button>
      )}
      </div>

      {!focused && archiveSuggestion && onToggleProjectArchive && (
        <div className="flex shrink-0 flex-wrap items-center gap-x-3 gap-y-1 border-b border-[var(--lb-border)] px-4 py-1.5 sm:px-5">
          <p className="min-w-0 flex-1 basis-56 text-xs lb-text-muted">{tp('archivePromptShell')}</p>
          <div className="flex shrink-0 items-center">
            <button
              type="button"
              onClick={() =>
                void onToggleProjectArchive(project.project_id, true, archiveSuggestion.reason_code)
              }
              className="lb-quiet-btn lb-text"
            >
              {tp('archiveNow')}
            </button>
            {onDismissArchiveSuggestion && (
              <button
                type="button"
                onClick={() => void onDismissArchiveSuggestion(project.project_id)}
                className="lb-quiet-btn"
              >
                {tp('keepActive')}
              </button>
            )}
          </div>
        </div>
      )}

      <div className={showComposer ? 'shrink-0' : 'hidden'}>
        <ProjectComposer
          project={project}
          autonomyMode={autonomyMode}
          onChangeAutonomy={setAutonomy}
          defaultSource={draftSource}
          defaultMode="swarm"
          onSendChat={handleSendChat}
          onSwarmCreated={handleSwarmCreated}
        />
      </div>

      {(tab === 'cockpit' || tab === 'code') && (
        <div
          role="tabpanel"
          aria-labelledby={`${baseId}-tab-${tab}`}
          className="flex min-h-0 flex-1 flex-col overflow-hidden"
        >
          <ProjectSessionsPane
            project={project}
            tasks={tasks}
            externalSessions={externalSessions}
            claudeProfiles={claudeProfiles}
            selectedSession={selectedSession}
            draftSource={draftSource}
            liveEventVersion={liveEventVersion}
            uiMode={uiMode}
            listResetTick={listResetTick}
            surfaceMode={tab === 'code' ? 'code' : 'conversations'}
            pendingDispatch={isSimple ? null : pendingDispatch}
            prefillDraft={prefillDraft}
            followUps={followUps}
            onRunFollowUp={onRunFollowUp}
            onConsumePrefillDraft={() => setPrefillDraft(null)}
            onConsumePendingDispatch={() => setPendingDispatch(null)}
            onSelectSession={onSelectSession}
            onChangeDraftSource={onChangeDraftSource}
            onRefresh={onRefresh}
            onHeader={setConversation}
          />
        </div>
      )}

      {tab === 'swarms' && (
        <div
          role="tabpanel"
          aria-labelledby={`${baseId}-tab-swarms`}
          className="flex min-h-0 flex-1 flex-col overflow-hidden"
        >
          <SwarmCommandCenter
            project={project}
            selectedSwarmId={selectedSwarmId}
            selectedNodeKey={selectedNodeKey}
            inspectorTab={inspectorTab}
            composerOpen={swarmComposerOpen}
            onToggleComposer={() => setSwarmComposerOpen((v) => !v)}
            onSelectSwarm={(sid) => {
              setSelectedSwarmId(sid);
              setSelectedNodeKey(null);
            }}
            onSelectNode={setSelectedNodeKey}
            onChangeInspectorTab={setInspectorTab}
          />
        </div>
      )}

      {!isSimple && tab === 'routines' && (
        <div
          role="tabpanel"
          aria-labelledby={`${baseId}-tab-routines`}
          className="flex min-h-0 flex-1 flex-col overflow-hidden"
        >
          <ProjectRoutinesPanel project={project} liveEventVersion={liveEventVersion} />
        </div>
      )}

      {!isSimple && tab === 'rules' && (
        <div
          role="tabpanel"
          aria-labelledby={`${baseId}-tab-rules`}
          className="flex min-h-0 flex-1 flex-col overflow-hidden"
        >
          <ProjectRulesPanel project={project} />
        </div>
      )}
    </div>
  );
}

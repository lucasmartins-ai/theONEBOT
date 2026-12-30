import { useCallback, useEffect, useId, useState } from 'react';
import {
  Archive,
  ArchiveRestore,
  ArrowLeft,
  MessageSquarePlus,
  Sparkles,
  Terminal,
} from 'lucide-react';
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
import { ProjectSessionsPane, type PendingExternalDispatch } from './ProjectSessionsPane';
import { SwarmCommandCenter } from './SwarmCommandCenter';
import type { InspectorTab } from './WorkerInspector';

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

  const swarmAttentionCount = projectSwarms.filter(
    (s) =>
      s.status === 'AWAITING_PLAN' ||
      s.node_counts.awaiting_merge > 0 ||
      s.node_counts.blocked > 0 ||
      s.node_counts.failed > 0,
  ).length;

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
    }
  };

  const friendlyProjectName = project.name || project.project_id;
  const friendlyProjectSubtitle = project.managed
    ? tp('managedWorkspaceLabel')
    : isSimple
      ? tp('syncedConversations')
      : shortenRepoPath(project.repo_path);

  const showComposer =
    !isSimple && tab === 'swarms' && (projectSwarms.length === 0 || swarmComposerOpen);

  return (
    <div className="flex h-full w-full min-w-0 flex-col overflow-hidden">
      <header className="lb-header-surface w-full shrink-0 border-b px-3 pt-2 pb-0 sm:px-5 sm:pt-2.5">
        <div className="flex w-full min-w-0 items-center justify-between gap-2 pb-2">
          <div className="flex min-w-0 flex-1 items-center gap-2.5">
            <button
              type="button"
              onClick={() => {
                onSelectSession(null);
                onSelectProject(null);
              }}
              aria-label={tp('backToAll')}
              className="neu-btn inline-flex h-8 shrink-0 items-center gap-1 rounded-[var(--lb-radius-btn)] px-2 text-xs lb-text-muted hover:lb-text"
            >
              <ArrowLeft className="h-3.5 w-3.5" />
              <span className="hidden sm:inline">{tp('breadcrumbProjects')}</span>
            </button>

            <div className="min-w-0 flex-1">
              <div className="flex min-w-0 items-center gap-1.5">
                {project.managed && (
                  <Sparkles className="h-3.5 w-3.5 shrink-0 lb-text-accent" aria-hidden="true" />
                )}
                <h1 className="truncate text-sm font-bold tracking-tight lb-text sm:text-base">
                  {friendlyProjectName}
                </h1>
                {!isSimple && project.is_git_repo && !project.managed && (
                  <span className="hidden shrink-0 font-mono text-2xs lb-text-dim sm:inline">git</span>
                )}
              </div>
              <p className="truncate font-mono text-2xs lb-text-dim">
                {friendlyProjectSubtitle}
              </p>
            </div>
          </div>

          {!isSimple && (
            <div className="flex shrink-0 items-center gap-1.5">
              {tab === 'swarms' && (
                <div
                  className="neu-well hidden rounded-[var(--lb-radius-btn)] p-0.5 font-mono text-2xs sm:inline-flex"
                  title={autonomyMode === 'assisted' ? ts('modeHintAssisted') : ts('modeHintAuto')}
                >
                  <button
                    type="button"
                    aria-pressed={autonomyMode === 'assisted'}
                    onClick={() => setAutonomy('assisted')}
                    className={`rounded-[calc(var(--lb-radius-btn)-2px)] px-2 py-0.5 transition ${
                      autonomyMode === 'assisted'
                        ? 'neu-active lb-text-accent font-semibold'
                        : 'lb-text-muted'
                    }`}
                  >
                    {ts('modeAssisted')}
                  </button>
                  <button
                    type="button"
                    aria-pressed={autonomyMode === 'auto'}
                    onClick={() => setAutonomy('auto')}
                    className={`rounded-[calc(var(--lb-radius-btn)-2px)] px-2 py-0.5 transition ${
                      autonomyMode === 'auto'
                        ? 'neu-active lb-text-accent font-semibold'
                        : 'lb-text-muted'
                    }`}
                  >
                    {ts('modeAuto')}
                  </button>
                </div>
              )}

              <button
                type="button"
                onClick={() => onOpenProjectTerminal(project)}
                title={tp('openTerminalTitle')}
                aria-label={tp('projectTerminal')}
                className="inline-flex h-8 w-8 items-center justify-center rounded-[var(--lb-radius-btn)] lb-text-muted transition hover:bg-[var(--lb-surface-hi)] hover:lb-text"
              >
                <Terminal className="h-4 w-4" />
              </button>
              <button
                type="button"
                onClick={() => onStartProjectChat(project)}
                title={tp('openThread')}
                aria-label={tp('openThread')}
                className="hidden h-8 w-8 items-center justify-center rounded-[var(--lb-radius-btn)] lb-text-muted transition hover:bg-[var(--lb-surface-hi)] lg:inline-flex"
              >
                <MessageSquarePlus className="h-4 w-4" />
              </button>
              {onToggleProjectArchive && (
                <button
                  type="button"
                  onClick={() =>
                    void onToggleProjectArchive(
                      project.project_id,
                      !isArchived,
                      archiveSuggestion?.reason_code ?? 'manual',
                    )
                  }
                  title={isArchived ? tp('restoreProject') : tp('archiveProject')}
                  aria-label={isArchived ? tp('restoreProject') : tp('archiveProject')}
                  className="inline-flex h-8 w-8 items-center justify-center rounded-[var(--lb-radius-btn)] lb-text-muted transition hover:bg-[var(--lb-surface-hi)] hover:lb-text-accent"
                >
                  {isArchived ? <ArchiveRestore className="h-4 w-4" /> : <Archive className="h-4 w-4" />}
                </button>
              )}
            </div>
          )}
        </div>

        {/* Single unified tab rail — eliminates nested double tab bars */}
        <div
          role="tablist"
          aria-label={friendlyProjectName}
          onKeyDown={handleTabKeyDown}
          className="lb-tab-rail flex items-center gap-3.5 overflow-x-auto border-t border-[var(--lb-border)] pr-4 sm:gap-5 sm:pr-0"
        >
          {visibleTabs.map(([key, label, badge]) => (
            <button
              key={key}
              id={`${baseId}-tab-${key}`}
              type="button"
              role="tab"
              aria-selected={tab === key}
              onClick={() => setTab(key)}
              className="lb-tab-underline shrink-0 whitespace-nowrap"
            >
              <span>{label}</span>
              {badge > 0 && (
                <span className="font-mono text-2xs lb-text-accent tabular-nums">({badge})</span>
              )}
            </button>
          ))}
        </div>
      </header>

      <AttentionStrip projectId={project.project_id} onFocusItem={handleFocusAttention} />

      {archiveSuggestion && onToggleProjectArchive && (
        <div className="flex flex-wrap items-center justify-between gap-2 border-b border-[color:var(--lb-accent)]/25 bg-[color:var(--lb-accent)]/8 px-3 py-1.5 text-xs sm:px-5">
          <div className="flex min-w-0 items-center gap-2">
            <Archive className="h-3.5 w-3.5 shrink-0 lb-text-accent" />
            <span className="truncate font-medium lb-text">{tp('archivePromptShell')}</span>
          </div>
          <div className="flex shrink-0 items-center gap-1.5">
            <button
              type="button"
              onClick={() =>
                void onToggleProjectArchive(
                  project.project_id,
                  true,
                  archiveSuggestion.reason_code,
                )
              }
              className="neu-btn rounded-[var(--lb-radius-btn)] px-2.5 py-1 font-mono text-2xs font-semibold text-emerald-300"
            >
              {tp('archiveNow')}
            </button>
            {onDismissArchiveSuggestion && (
              <button
                type="button"
                onClick={() => void onDismissArchiveSuggestion(project.project_id)}
                className="rounded-[var(--lb-radius-btn)] px-2 py-1 font-mono text-2xs lb-text-muted hover:bg-[var(--lb-surface-hi)]"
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

import { useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import {
  ArrowDown,
  ArrowDownToLine,
  ArrowUp,
  MessageSquare,
  Search,
  User,
  X,
} from 'lucide-react';
import type { SwarmMessage, SwarmMessageKind, SwarmNode } from '../../api/swarm';
import { Fellow } from '../../components/Fellow';
import { useT } from '../../i18n';
import { swarmMsg } from '../../i18n/messages/swarm';
import {
  effectiveMemberState,
  swarmStore,
  useSwarmMessages,
  useSwarmNodes,
} from '../../live/swarmStore';
import type { Archetype, Mood } from '../../mascot/crew';
import { fmtAgo } from './projectHelpers';

interface SwarmBoardPanelProps {
  swarmId: string;
  selectedNodeKey: string | null;
  onSelectNode: (nodeKey: string) => void;
}

const VALID_ARCHETYPES = new Set<Archetype>(['pip', 'sage', 'grak', 'wren', 'rook', 'nib']);
const MENTION_SPLIT_RE = /(@[a-zA-Z0-9_-]+)/g;
const FIRST_MENTION_RE = /(?:^|[^a-zA-Z0-9_.-])@([a-zA-Z0-9_-]+)/;

function safeArchetype(raw?: string | null): Archetype {
  return raw && VALID_ARCHETYPES.has(raw as Archetype) ? (raw as Archetype) : 'sage';
}

function moodForNode(node: SwarmNode): Mood {
  const st = effectiveMemberState(node);
  if (st === 'working') return 'working';
  if (st === 'paused_quota') return 'tired';
  if (st === 'done') return 'done';
  if (st === 'killed') return 'idle';
  if (node.stage === 'failed') return 'error';
  return 'waiting';
}

function kindLabelKey(kind: SwarmMessageKind) {
  switch (kind) {
    case 'plan':
      return 'boardKindPlan' as const;
    case 'handoff':
      return 'boardKindHandoff' as const;
    case 'blocker':
      return 'boardKindBlocker' as const;
    case 'review':
      return 'boardKindReview' as const;
    case 'summary':
      return 'boardKindSummary' as const;
    default:
      return 'boardKindSteer' as const;
  }
}

function kindTextClass(kind: SwarmMessageKind): string {
  switch (kind) {
    case 'plan':
      return 'lb-text-accent';
    case 'blocker':
      return 'text-amber-300';
    case 'summary':
      return 'text-emerald-300';
    case 'review':
      return 'text-sky-300';
    case 'handoff':
      return 'lb-text-muted';
    default:
      return 'lb-text-dim';
  }
}

interface IndexedPost {
  msg: SwarmMessage;
  postSeq: number;
  mentions: string[];
}

export function SwarmBoardPanel({
  swarmId,
  selectedNodeKey,
  onSelectNode,
}: SwarmBoardPanelProps) {
  const t = useT(swarmMsg);
  const nodes = useSwarmNodes(swarmId);
  const messages = useSwarmMessages(swarmId);

  const [search, setSearch] = useState('');
  const [memberFilter, setMemberFilter] = useState('');
  const [follow, setFollow] = useState(true);
  const [scrolledUp, setScrolledUp] = useState(false);
  const [draft, setDraft] = useState('');
  const [sending, setSending] = useState(false);
  const [postError, setPostError] = useState<string | null>(null);

  const feedRef = useRef<HTMLDivElement | null>(null);
  const composerRef = useRef<HTMLTextAreaElement | null>(null);
  const programmaticScrollRef = useRef(false);

  const { nodesByKey, nodesByLower, quickMentions } = useMemo(() => {
    const byKey = new Map<string, SwarmNode>();
    const byLower = new Map<string, SwarmNode>();
    for (const n of nodes) {
      byKey.set(n.node_key, n);
      byLower.set(n.node_key.toLowerCase(), n);
    }
    const activeKeys = nodes
      .filter((n) => effectiveMemberState(n) !== 'killed')
      .slice(0, 4)
      .map((n) => n.node_key);
    return {
      nodesByKey: byKey,
      nodesByLower: byLower,
      quickMentions: ['coordinator', 'all', ...activeKeys],
    };
  }, [nodes]);

  const orderedPosts = useMemo<IndexedPost[]>(() => {
    const decorated = messages.map((msg, idx) => ({
      msg,
      idx,
      rawSeq: msg.seq && msg.seq > 0 ? msg.seq : 0,
    }));
    decorated.sort((a, b) => {
      if (a.rawSeq !== b.rawSeq) return a.rawSeq - b.rawSeq;
      if (a.msg.created_at !== b.msg.created_at) return a.msg.created_at - b.msg.created_at;
      return a.idx - b.idx;
    });
    return decorated.map((item, idx) => {
      const postSeq = item.rawSeq > 0 ? item.rawSeq : idx + 1;
      const bodyMentions: string[] = [];
      for (const m of item.msg.body.matchAll(/(?:^|[^a-zA-Z0-9_.-])@([a-zA-Z0-9_-]+)/g)) {
        const tok = m[1]?.toLowerCase();
        if (tok && !bodyMentions.includes(tok)) bodyMentions.push(tok);
      }
      const mentions =
        Array.isArray(item.msg.mentions) && item.msg.mentions.length > 0
          ? item.msg.mentions
          : bodyMentions;
      return { msg: item.msg, postSeq, mentions };
    });
  }, [messages]);

  const filteredPosts = useMemo(() => {
    const q = search.trim().toLowerCase();
    const mf = memberFilter.trim().toLowerCase();
    return orderedPosts.filter(({ msg, postSeq, mentions }) => {
      if (mf) {
        const fromLower = msg.from_node.toLowerCase();
        const toLower = msg.to_node.toLowerCase();
        const matchesMember =
          fromLower === mf ||
          toLower === mf ||
          mentions.some((tok) => tok.toLowerCase() === mf);
        if (!matchesMember) return false;
      }
      if (!q) return true;
      const senderNode = nodesByLower.get(msg.from_node.toLowerCase());
      return (
        `#${postSeq}`.includes(q) ||
        msg.from_node.toLowerCase().includes(q) ||
        msg.to_node.toLowerCase().includes(q) ||
        msg.body.toLowerCase().includes(q) ||
        msg.kind.toLowerCase().includes(q) ||
        (senderNode?.title.toLowerCase().includes(q) ?? false) ||
        mentions.some((tok) => tok.toLowerCase().includes(q))
      );
    });
  }, [orderedPosts, search, memberFilter, nodesByLower]);

  const selectedLastReadSeq = useMemo(() => {
    if (!selectedNodeKey) return 0;
    const node = nodesByKey.get(selectedNodeKey);
    return node?.last_read_seq ?? 0;
  }, [selectedNodeKey, nodesByKey]);

  const firstUnreadSeq = useMemo(() => {
    if (selectedLastReadSeq <= 0 || filteredPosts.length === 0) return null;
    const hasRead = filteredPosts.some((p) => p.postSeq <= selectedLastReadSeq);
    if (!hasRead) return null;
    const firstUnread = filteredPosts.find((p) => p.postSeq > selectedLastReadSeq);
    return firstUnread ? firstUnread.postSeq : null;
  }, [filteredPosts, selectedLastReadSeq]);

  useEffect(() => {
    if (!follow) return;
    const el = feedRef.current;
    if (!el) return;
    programmaticScrollRef.current = true;
    const raf = requestAnimationFrame(() => {
      el.scrollTop = el.scrollHeight;
      setScrolledUp(false);
      requestAnimationFrame(() => {
        programmaticScrollRef.current = false;
      });
    });
    return () => cancelAnimationFrame(raf);
  }, [follow, filteredPosts.length, swarmId]);

  useEffect(() => {
    const el = composerRef.current;
    if (!el) return;
    el.style.height = 'auto';
    el.style.height = `${Math.min(el.scrollHeight, 108)}px`;
  }, [draft]);

  const handleFeedScroll = () => {
    if (programmaticScrollRef.current) return;
    const el = feedRef.current;
    if (!el) return;
    const distanceFromBottom = el.scrollHeight - el.scrollTop - el.clientHeight;
    const isAway = distanceFromBottom > 80;
    setScrolledUp(isAway);
    if (isAway && follow) {
      setFollow(false);
    }
  };

  const jumpToLatest = () => {
    setFollow(true);
    setScrolledUp(false);
    const el = feedRef.current;
    if (el) {
      programmaticScrollRef.current = true;
      el.scrollTop = el.scrollHeight;
      requestAnimationFrame(() => {
        programmaticScrollRef.current = false;
      });
    }
  };

  const insertMention = (token: string) => {
    const tag = `@${token} `;
    setDraft((prev) => {
      if (!prev.trim()) return tag;
      return prev.endsWith(' ') || prev.endsWith('\n') ? `${prev}${tag}` : `${prev} ${tag}`;
    });
    requestAnimationFrame(() => composerRef.current?.focus());
  };

  const submitPost = async () => {
    const trimmed = draft.trim();
    if (!trimmed || sending) return;
    setSending(true);
    setPostError(null);
    const match = trimmed.match(FIRST_MENTION_RE);
    const rawTarget = match?.[1]?.toLowerCase() ?? '';
    let inferredTarget = 'all';
    if (rawTarget === 'coordinator' || rawTarget === 'all') {
      inferredTarget = rawTarget;
    } else if (rawTarget) {
      const matchedNode = nodesByLower.get(rawTarget);
      if (matchedNode) {
        inferredTarget = matchedNode.node_key;
      }
    }
    setDraft('');
    try {
      await swarmStore.postBoardMessage(swarmId, {
        body: trimmed,
        to_node: inferredTarget,
        kind: 'steer',
      });
      setFollow(true);
    } catch (err) {
      setDraft(trimmed);
      setPostError(err instanceof Error ? err.message : String(err));
    } finally {
      setSending(false);
    }
  };

  const renderBodyWithMentions = (body: string): ReactNode => {
    const parts = body.split(MENTION_SPLIT_RE);
    return parts.map((part, idx) => {
      if (!part.startsWith('@') || part.length < 2) {
        return <span key={idx}>{part}</span>;
      }
      const slug = part.slice(1).toLowerCase();
      const targetNode = nodesByLower.get(slug);
      if (targetNode) {
        return (
          <button
            key={idx}
            type="button"
            onClick={() => onSelectNode(targetNode.node_key)}
            className="inline font-mono font-semibold lb-text-accent hover:underline"
          >
            {part}
          </button>
        );
      }
      return (
        <span key={idx} className="font-mono font-semibold lb-text-accent">
          {part}
        </span>
      );
    });
  };

  const renderSenderAvatar = (fromNode: string) => {
    const lower = fromNode.toLowerCase();
    if (lower === 'coordinator' || lower === 'regent') {
      return <Fellow archetype="pip" mood="thinking" size={28} className="mt-0.5 shrink-0" />;
    }
    if (lower === 'monitor') {
      return <Fellow archetype="nib" mood="waiting" size={28} className="mt-0.5 shrink-0" />;
    }
    const worker = nodesByLower.get(lower);
    if (worker) {
      return (
        <Fellow
          archetype={safeArchetype(worker.fellow)}
          mood={moodForNode(worker)}
          size={28}
          className="mt-0.5 shrink-0"
        />
      );
    }
    return (
      <span
        aria-hidden="true"
        className="neu-well mt-0.5 flex h-7 w-7 shrink-0 items-center justify-center rounded-[var(--lb-radius-btn)] lb-text-accent"
      >
        <User className="h-3.5 w-3.5" />
      </span>
    );
  };

  const senderDisplayName = (fromNode: string) => {
    const lower = fromNode.toLowerCase();
    if (lower === 'coordinator' || lower === 'regent') return t('swarmCoordinator');
    if (lower === 'monitor') return t('membersKindMonitor');
    if (lower === 'user') return t('boardSenderYou');
    const worker = nodesByLower.get(lower);
    return worker ? worker.node_key : fromNode;
  };

  return (
    <div className="flex min-h-0 flex-1 flex-col overflow-hidden bg-[var(--lb-well)]">
      {/* Compact Toolbar: Search + Member Filter + Follow */}
      <div className="flex items-center gap-1.5 border-b border-[var(--lb-border)] bg-[var(--lb-surface)] px-3 py-2">
        <div className="neu-well relative flex min-w-[120px] flex-1 items-center rounded-[var(--lb-radius-btn)] px-2">
          <Search className="h-3.5 w-3.5 shrink-0 lb-text-dim" />
          <input
            type="text"
            value={search}
            onChange={(e) => setSearch(e.target.value)}
            placeholder={t('boardSearchPlaceholder')}
            className="min-w-0 flex-1 bg-transparent px-1.5 py-1 text-xs lb-text placeholder:text-[var(--lb-text-dim)] focus:outline-none"
          />
          {search && (
            <button
              type="button"
              onClick={() => setSearch('')}
              aria-label={t('boardFilterAll')}
              className="lb-text-dim hover:lb-text"
            >
              <X className="h-3 w-3" />
            </button>
          )}
        </div>

        <select
          aria-label={t('boardFilterMemberLabel')}
          value={memberFilter}
          onChange={(e) => setMemberFilter(e.target.value)}
          className="neu-well w-[98px] shrink-0 truncate rounded-[var(--lb-radius-btn)] px-2 py-1 font-mono text-2xs lb-text focus:outline-none sm:w-[116px]"
        >
          <option value="">{t('boardFilterAll')}</option>
          <option value="coordinator">{t('swarmCoordinator')}</option>
          <option value="monitor">{t('membersKindMonitor')}</option>
          {nodes.map((n) => (
            <option key={n.node_key} value={n.node_key}>
              @{n.node_key}
            </option>
          ))}
        </select>

        <button
          type="button"
          data-testid="swarm-board-follow"
          aria-pressed={follow}
          onClick={() => (follow ? setFollow(false) : jumpToLatest())}
          className={`inline-flex shrink-0 items-center gap-1 rounded-[var(--lb-radius-btn)] px-2 py-1 font-mono text-2xs transition ${
            follow ? 'neu-active lb-text-accent font-semibold' : 'neu-btn lb-text-muted'
          }`}
        >
          <ArrowDownToLine className="h-3 w-3" />
          <span>{t('boardFollow')}</span>
        </button>
      </div>

      {/* Chronological Feed */}
      <div
        ref={feedRef}
        onScroll={handleFeedScroll}
        className="lb-scroll-y relative flex-1 space-y-2 p-3"
      >
        {orderedPosts.length === 0 ? (
          <div className="neu-card mx-auto my-8 flex max-w-sm flex-col items-center rounded-[var(--lb-radius-card)] p-6 text-center">
            <MessageSquare className="h-7 w-7 lb-text-accent opacity-70" />
            <p className="mt-2 text-xs font-semibold lb-text">{t('boardEmptyTitle')}</p>
            <p className="mt-1 text-2xs leading-relaxed lb-text-muted">{t('boardEmptyHint')}</p>
          </div>
        ) : filteredPosts.length === 0 ? (
          <div className="neu-card rounded-[var(--lb-radius-card)] p-6 text-center text-xs lb-text-muted">
            {t('boardNoMatches')}
          </div>
        ) : (
          filteredPosts.map(({ msg, postSeq, mentions }) => {
            const senderWorker = nodesByLower.get(msg.from_node.toLowerCase());
            const isSelectedSender =
              Boolean(senderWorker) && senderWorker?.node_key === selectedNodeKey;
            const displayTargets =
              mentions.length > 0
                ? mentions
                : msg.to_node && msg.to_node.trim()
                  ? [msg.to_node]
                  : [];

            return (
              <div key={msg.msg_id} className="space-y-2">
                {firstUnreadSeq === postSeq && (
                  <div className="flex items-center gap-2 py-0.5">
                    <span className="h-px flex-1 bg-[color:var(--lb-accent)]/40" />
                    <span className="font-mono text-2xs font-semibold uppercase tracking-[0.08em] lb-text-accent">
                      {t('boardUnreadDivider')}
                    </span>
                    <span className="h-px flex-1 bg-[color:var(--lb-accent)]/40" />
                  </div>
                )}

                <article
                  data-testid="swarm-board-post"
                  data-seq={postSeq}
                  className={`flex items-start gap-2.5 rounded-[var(--lb-radius-card)] p-3 transition ${
                    isSelectedSender
                      ? 'neu-active border-[color:var(--lb-accent)]/50'
                      : 'neu-card'
                  }`}
                >
                  {renderSenderAvatar(msg.from_node)}

                  <div className="min-w-0 flex-1 space-y-1">
                    <div className="flex items-start justify-between gap-2 font-mono text-2xs">
                      <div className="flex min-w-0 flex-wrap items-center gap-x-1.5 gap-y-0.5">
                        <span className="lb-text-dim tabular-nums">#{postSeq}</span>

                        {senderWorker ? (
                          <button
                            type="button"
                            onClick={() => onSelectNode(senderWorker.node_key)}
                            className="truncate font-semibold lb-text hover:lb-text-accent hover:underline"
                          >
                            {senderDisplayName(msg.from_node)}
                          </button>
                        ) : (
                          <span className="font-semibold lb-text">
                            {senderDisplayName(msg.from_node)}
                          </span>
                        )}

                        {displayTargets.length > 0 && (
                          <>
                            <span className="lb-text-dim" aria-hidden="true">
                              →
                            </span>
                            <span className="flex flex-wrap items-center gap-1">
                              {displayTargets.map((tok) => {
                                const clean = tok.replace(/^@/, '');
                                const targetWorker = nodesByLower.get(clean.toLowerCase());
                                return targetWorker ? (
                                  <button
                                    key={clean}
                                    type="button"
                                    onClick={() => onSelectNode(targetWorker.node_key)}
                                    className="lb-text-accent hover:underline"
                                  >
                                    @{clean}
                                  </button>
                                ) : (
                                  <span key={clean} className="lb-text-accent">
                                    @{clean}
                                  </span>
                                );
                              })}
                            </span>
                          </>
                        )}

                        <span className="lb-text-dim" aria-hidden="true">
                          ·
                        </span>
                        <span className={kindTextClass(msg.kind)}>
                          {t(kindLabelKey(msg.kind))}
                        </span>
                      </div>

                      <span className="shrink-0 lb-text-dim tabular-nums">
                        {fmtAgo(msg.created_at)}
                      </span>
                    </div>

                    <p className="whitespace-pre-wrap break-words text-xs leading-relaxed lb-text">
                      {renderBodyWithMentions(msg.body)}
                    </p>
                  </div>
                </article>
              </div>
            );
          })
        )}
      </div>

      {!follow && scrolledUp && filteredPosts.length > 3 && (
        <div className="flex justify-center border-t border-[var(--lb-border)] bg-[var(--lb-surface)]/80 py-1">
          <button
            type="button"
            onClick={jumpToLatest}
            className="neu-btn inline-flex items-center gap-1 rounded-[var(--lb-radius-btn)] px-2.5 py-0.5 font-mono text-2xs lb-text-accent"
          >
            <ArrowDown className="h-3 w-3" />
            <span>{t('boardJumpLatest')}</span>
          </button>
        </div>
      )}

      {/* Bottom Board Composer with Quick @mention buttons */}
      <div className="lb-header-surface shrink-0 border-t px-3 py-2.5">
        <div className="mb-2 flex flex-wrap items-center gap-1.5">
          {quickMentions.map((tok) => (
            <button
              key={tok}
              type="button"
              onClick={() => insertMention(tok)}
              className="neu-btn rounded-[var(--lb-radius-btn)] px-2 py-0.5 font-mono text-2xs lb-text-muted hover:lb-text-accent"
            >
              @{tok}
            </button>
          ))}
        </div>

        {postError && (
          <p className="mb-1.5 font-mono text-2xs text-rose-300">{postError}</p>
        )}

        <form
          onSubmit={(e) => {
            e.preventDefault();
            void submitPost();
          }}
          className="neu-composer flex items-end gap-2 rounded-[var(--lb-radius-card)] p-2"
        >
          <textarea
            ref={composerRef}
            data-testid="swarm-board-composer"
            rows={1}
            value={draft}
            onChange={(e) => setDraft(e.target.value)}
            onKeyDown={(e) => {
              if (
                ((e.key === 'Enter' && !e.shiftKey) ||
                  ((e.metaKey || e.ctrlKey) && e.key === 'Enter')) &&
                !e.nativeEvent.isComposing
              ) {
                e.preventDefault();
                void submitPost();
              }
            }}
            placeholder={t('boardComposerPlaceholder')}
            className="max-h-28 min-h-[34px] flex-1 resize-none overflow-y-hidden bg-transparent px-2 py-1 text-xs leading-snug focus:outline-none"
          />
          <button
            type="submit"
            data-testid="swarm-board-send"
            disabled={!draft.trim() || sending}
            className="neu-btn-gold inline-flex min-h-[34px] shrink-0 items-center gap-1 rounded-[var(--lb-radius-btn)] px-3 text-xs font-semibold disabled:opacity-40"
          >
            <ArrowUp className="h-3.5 w-3.5" />
            <span>{sending ? t('boardSending') : t('boardSend')}</span>
          </button>
        </form>
      </div>
    </div>
  );
}

import { Fragment, useEffect, useId, useMemo, useRef, useState, type ReactNode } from 'react';
import { createPortal } from 'react-dom';
import {
  ArrowDownIcon,
  BoardIcon,
  CloseIcon,
  SearchIcon,
  SendIcon,
  UserIcon,
} from '../../components/icons/OnebotIcons';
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
  /** Where the search button goes (the tab strip), so the board adds no row of its own. */
  toolsSlot?: HTMLElement | null;
}

const VALID_ARCHETYPES = new Set<Archetype>(['pip', 'sage', 'grak', 'wren', 'rook', 'nib']);
const MENTION_SPLIT_RE = /(@[a-zA-Z0-9_-]+)/g;
/** The `@…` being typed right before the caret. */
const OPEN_MENTION_RE = /(?:^|[\s(])@([a-zA-Z0-9_-]*)$/;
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

/** Only what changes how a post is read gets a colour. */
function kindTextClass(kind: SwarmMessageKind): string {
  if (kind === 'blocker') return 'lb-text-accent';
  return 'lb-text-dim';
}

interface MentionOption {
  token: string;
  hint: string;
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
  toolsSlot = null,
}: SwarmBoardPanelProps) {
  const t = useT(swarmMsg);
  const mentionListId = useId();
  const nodes = useSwarmNodes(swarmId);
  const messages = useSwarmMessages(swarmId);

  const [findOpen, setFindOpen] = useState(false);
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
  /** Following stops by itself when you scroll up and comes back at the end, unless you turned it off. */
  const followOffByHand = useRef(false);
  const [mentionQuery, setMentionQuery] = useState<string | null>(null);
  const [mentionAt, setMentionAt] = useState(0);

  const { nodesByKey, nodesByLower, mentionOptions } = useMemo(() => {
    const byKey = new Map<string, SwarmNode>();
    const byLower = new Map<string, SwarmNode>();
    for (const n of nodes) {
      byKey.set(n.node_key, n);
      byLower.set(n.node_key.toLowerCase(), n);
    }
    const options: MentionOption[] = [
      { token: 'coordinator', hint: t('swarmCoordinator') },
      { token: 'all', hint: t('boardFilterAll') },
      ...nodes
        .filter((n) => effectiveMemberState(n) !== 'killed')
        .map((n) => ({ token: n.node_key, hint: n.title })),
    ];
    return { nodesByKey: byKey, nodesByLower: byLower, mentionOptions: options };
  }, [nodes, t]);

  const mentionMatches = useMemo(() => {
    if (mentionQuery === null) return [];
    const q = mentionQuery.toLowerCase();
    return mentionOptions
      .filter((o) => o.token.toLowerCase().includes(q) || o.hint.toLowerCase().includes(q))
      .slice(0, 7);
  }, [mentionQuery, mentionOptions]);
  const mentionOpen = mentionMatches.length > 0;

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
    el.style.height = `${Math.min(el.scrollHeight, 160)}px`;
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
    } else if (!isAway && !follow && !followOffByHand.current) {
      setFollow(true);
    }
  };

  const jumpToLatest = () => {
    followOffByHand.current = false;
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

  /** Reads the `@…` before the caret and opens or closes the list of names. */
  const syncMention = () => {
    const el = composerRef.current;
    if (!el) return;
    const match = el.value.slice(0, el.selectionStart).match(OPEN_MENTION_RE);
    setMentionQuery(match ? match[1] : null);
    setMentionAt(0);
  };

  const pickMention = (token: string) => {
    const el = composerRef.current;
    const caret = el?.selectionStart ?? draft.length;
    const before = draft.slice(0, caret).replace(/@[a-zA-Z0-9_-]*$/, '');
    const after = draft.slice(caret).replace(/^ /, '');
    const next = `${before}@${token} `;
    setDraft(next + after);
    setMentionQuery(null);
    requestAnimationFrame(() => {
      el?.focus();
      el?.setSelectionRange(next.length, next.length);
    });
  };

  const startMention = () => {
    const el = composerRef.current;
    const caret = el?.selectionStart ?? draft.length;
    const before = draft.slice(0, caret);
    const gap = before && !/\s$/.test(before) ? ' ' : '';
    const next = `${before}${gap}@`;
    setDraft(next + draft.slice(caret));
    setMentionQuery('');
    setMentionAt(0);
    requestAnimationFrame(() => {
      el?.focus();
      el?.setSelectionRange(next.length, next.length);
    });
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
    setMentionQuery(null);
    try {
      await swarmStore.postBoardMessage(swarmId, {
        body: trimmed,
        to_node: inferredTarget,
        kind: 'steer',
      });
      followOffByHand.current = false;
      setFollow(true);
    } catch (err) {
      // Keep what was typed while the send was failing.
      setDraft((current) => (current ? `${trimmed}\n${current}` : trimmed));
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
            className="lb-code inline font-medium lb-text underline decoration-[var(--lb-border-strong)] underline-offset-4 hover:decoration-current"
          >
            {part}
          </button>
        );
      }
      return (
        <span key={idx} className="lb-code font-medium lb-text">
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
        className="mt-0.5 flex h-7 w-7 shrink-0 items-center justify-center lb-text-muted"
      >
        <UserIcon size={20} />
      </span>
    );
  };

  const senderDisplayName = (fromNode: string) => {
    const lower = fromNode.toLowerCase();
    if (lower === 'coordinator' || lower === 'regent') return t('swarmCoordinator');
    if (lower === 'monitor') return t('membersKindMonitor');
    if (lower === 'user') return t('boardSenderYou');
    const worker = nodesByLower.get(lower);
    return worker ? worker.title : fromNode;
  };

  const filtering = Boolean(search.trim() || memberFilter);

  const findButton = (
    <button
      type="button"
      data-testid="swarm-board-find"
      aria-expanded={findOpen}
      aria-label={t('boardFind')}
      title={t('boardFind')}
      onClick={() => {
        if (findOpen) {
          setSearch('');
          setMemberFilter('');
        }
        setFindOpen((v) => !v);
      }}
      className="lb-icon-btn"
    >
      {findOpen ? <CloseIcon size={18} /> : <SearchIcon size={18} />}
      {filtering && !findOpen && (
        <span aria-hidden="true" className="lb-dot absolute top-1.5 right-1.5" data-tone="ask" />
      )}
    </button>
  );

  return (
    <div className="flex min-h-0 flex-1 flex-col overflow-hidden">
      {toolsSlot && createPortal(findButton, toolsSlot)}

      {findOpen && (
        <div className="mx-auto flex w-full max-w-[46rem] flex-wrap items-center gap-2 px-4 pt-3 sm:px-6">
          <div className="lb-field min-w-[180px] flex-1">
            <SearchIcon size={16} className="shrink-0" />
            <input
              type="search"
              autoFocus
              value={search}
              onChange={(e) => setSearch(e.target.value)}
              placeholder={t('boardSearchPlaceholder')}
              aria-label={t('boardSearchPlaceholder')}
            />
          </div>
          <select
            aria-label={t('boardFilterMemberLabel')}
            value={memberFilter}
            onChange={(e) => setMemberFilter(e.target.value)}
            className="lb-select max-w-[180px]"
          >
            <option value="">{t('boardFilterAll')}</option>
            <option value="coordinator">{t('swarmCoordinator')}</option>
            <option value="monitor">{t('membersKindMonitor')}</option>
            {nodes.map((n) => (
              <option key={n.node_key} value={n.node_key}>
                {n.title}
              </option>
            ))}
          </select>
          <button
            type="button"
            data-testid="swarm-board-follow"
            aria-pressed={follow}
            onClick={() => {
              if (follow) {
                followOffByHand.current = true;
                setFollow(false);
              } else {
                jumpToLatest();
              }
            }}
            className="lb-quiet-btn"
          >
            {t('boardFollow')}
          </button>
        </div>
      )}

      <div className="relative flex min-h-0 flex-1 flex-col">
        <div ref={feedRef} onScroll={handleFeedScroll} className="lb-scroll-y min-h-0 flex-1">
          <div className="mx-auto w-full max-w-[46rem] px-4 py-5 sm:px-6 sm:py-6">
            {orderedPosts.length === 0 ? (
              <div className="mx-auto flex max-w-sm flex-col items-center py-16 text-center">
                <BoardIcon size={26} className="lb-text-dim" />
                <p className="mt-4 text-base font-semibold lb-text">{t('boardEmptyTitle')}</p>
                <p className="mt-1.5 text-sm leading-relaxed lb-text-muted">{t('boardEmptyHint')}</p>
              </div>
            ) : filteredPosts.length === 0 ? (
              <p className="py-16 text-center text-sm lb-text-muted">{t('boardNoMatches')}</p>
            ) : (
              <div className="space-y-7">
                {filteredPosts.map(({ msg, postSeq, mentions }) => {
                  const senderWorker = nodesByLower.get(msg.from_node.toLowerCase());
                  const bodyLower = msg.body.toLowerCase();
                  // The addressee is worth a word only when the text does not already name it.
                  const unnamedTargets = (
                    mentions.length > 0 ? mentions : msg.to_node.trim() ? [msg.to_node] : []
                  )
                    .map((tok) => tok.replace(/^@/, ''))
                    .filter(
                      (tok) =>
                        tok.toLowerCase() !== 'all' && !bodyLower.includes(`@${tok.toLowerCase()}`),
                    );

                  return (
                    <div key={msg.msg_id}>
                      {firstUnreadSeq === postSeq && (
                        <div className="mb-7 flex items-center gap-3 text-xs lb-text-accent">
                          <span>{t('boardUnreadDivider')}</span>
                          <span className="h-px flex-1 bg-[var(--lb-border)]" />
                        </div>
                      )}

                      <article
                        data-testid="swarm-board-post"
                        data-seq={postSeq}
                        className="flex items-start gap-3"
                      >
                        {renderSenderAvatar(msg.from_node)}

                        <div className="min-w-0 flex-1">
                          <div className="flex items-baseline gap-2.5">
                            {senderWorker ? (
                              <button
                                type="button"
                                onClick={() => onSelectNode(senderWorker.node_key)}
                                aria-current={
                                  senderWorker.node_key === selectedNodeKey ? 'true' : undefined
                                }
                                title={`@${senderWorker.node_key}`}
                                className="lb-tap flex min-w-0 text-left text-sm font-semibold lb-text underline-offset-4 hover:underline"
                              >
                                <span className="truncate">{senderDisplayName(msg.from_node)}</span>
                              </button>
                            ) : (
                              <span className="min-w-0 truncate text-sm font-semibold lb-text">
                                {senderDisplayName(msg.from_node)}
                              </span>
                            )}
                            {senderWorker && (
                              <span className="lb-code min-w-0 truncate !text-xs lb-text-dim max-sm:hidden">
                                @{senderWorker.node_key}
                              </span>
                            )}
                            {msg.kind !== 'steer' && (
                              <span className={`shrink-0 text-xs ${kindTextClass(msg.kind)}`}>
                                {t(kindLabelKey(msg.kind))}
                              </span>
                            )}
                            <span className="ml-auto flex shrink-0 gap-2.5 text-xs tabular-nums lb-text-dim">
                              <span>#{postSeq}</span>
                              <span>{fmtAgo(msg.created_at)}</span>
                            </span>
                          </div>

                          <p className="mt-1 whitespace-pre-wrap break-words text-sm leading-[1.6] lb-text">
                            {renderBodyWithMentions(msg.body)}
                          </p>
                          {unnamedTargets.length > 0 && (
                            <p className="mt-1 text-xs lb-text-dim">
                              {t('boardTo')}{' '}
                              {unnamedTargets.map((tok, i) => {
                                const worker = nodesByLower.get(tok.toLowerCase());
                                return (
                                  <Fragment key={tok}>
                                    {i > 0 && ' '}
                                    {worker ? (
                                      <button
                                        type="button"
                                        onClick={() => onSelectNode(worker.node_key)}
                                        className="lb-tap lb-code underline-offset-4 hover:underline"
                                      >
                                        @{tok}
                                      </button>
                                    ) : (
                                      <span className="lb-code">@{tok}</span>
                                    )}
                                  </Fragment>
                                );
                              })}
                            </p>
                          )}
                        </div>
                      </article>
                    </div>
                  );
                })}
              </div>
            )}
          </div>
        </div>

        {!follow && scrolledUp && filteredPosts.length > 3 && (
          <button
            type="button"
            onClick={jumpToLatest}
            className="lb-menu absolute bottom-3 left-1/2 inline-flex -translate-x-1/2 items-center gap-1.5 !rounded-[8px] !px-3 !py-1.5 text-xs lb-text"
          >
            <ArrowDownIcon size={16} />
            <span>{t('boardJumpLatest')}</span>
          </button>
        )}
      </div>

      <div className="lb-composer-dock mx-auto w-full max-w-[46rem] shrink-0 px-4 sm:px-6">
        {postError && (
          <p role="alert" className="mb-2 text-sm text-[var(--lb-danger)]">
            {postError}
          </p>
        )}

        <form
          onSubmit={(e) => {
            e.preventDefault();
            void submitPost();
          }}
          className="neu-composer relative rounded-[12px] p-2"
        >
          {mentionOpen && (
            <ul
              id={mentionListId}
              role="listbox"
              aria-label={t('boardMentionsLabel')}
              data-testid="swarm-mention-list"
              className="lb-menu absolute bottom-[calc(100%+6px)] left-0 z-20 w-full max-w-sm"
            >
              {mentionMatches.map((option, i) => (
                <li
                  key={option.token}
                  id={`${mentionListId}-${i}`}
                  role="option"
                  aria-selected={i === mentionAt}
                  onPointerDown={(e) => {
                    e.preventDefault();
                    pickMention(option.token);
                  }}
                  onPointerEnter={() => setMentionAt(i)}
                  className="lb-menu-item cursor-pointer"
                >
                  <span className="lb-code shrink-0 lb-text">@{option.token}</span>
                  <span className="min-w-0 flex-1 truncate text-right lb-text-dim">{option.hint}</span>
                </li>
              ))}
            </ul>
          )}

          <textarea
            ref={composerRef}
            data-testid="swarm-board-composer"
            rows={1}
            value={draft}
            role="combobox"
            aria-label={t('boardComposerPlaceholder')}
            aria-expanded={mentionOpen}
            aria-controls={mentionOpen ? mentionListId : undefined}
            aria-activedescendant={mentionOpen ? `${mentionListId}-${mentionAt}` : undefined}
            aria-autocomplete="list"
            onChange={(e) => {
              setDraft(e.target.value);
              syncMention();
            }}
            onSelect={syncMention}
            onBlur={() => setMentionQuery(null)}
            onKeyDown={(e) => {
              if (e.nativeEvent.isComposing) return;
              if (mentionOpen) {
                if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
                  e.preventDefault();
                  const step = e.key === 'ArrowDown' ? 1 : -1;
                  setMentionAt(
                    (i) => (i + step + mentionMatches.length) % mentionMatches.length,
                  );
                  return;
                }
                if ((e.key === 'Enter' && !e.metaKey && !e.ctrlKey) || e.key === 'Tab') {
                  e.preventDefault();
                  pickMention(mentionMatches[Math.min(mentionAt, mentionMatches.length - 1)].token);
                  return;
                }
                if (e.key === 'Escape') {
                  e.preventDefault();
                  e.stopPropagation();
                  setMentionQuery(null);
                  return;
                }
              }
              if (e.key === 'Enter' && !e.shiftKey) {
                e.preventDefault();
                void submitPost();
              }
            }}
            placeholder={t('boardComposerPlaceholder')}
            className="block max-h-40 min-h-[36px] w-full resize-none overflow-y-auto bg-transparent px-2 py-1.5 text-[16px] leading-[1.5] focus:outline-none sm:text-sm"
          />
          <div className="mt-1 flex items-center justify-between gap-2">
            <button
              type="button"
              data-testid="swarm-board-mention"
              onPointerDown={(e) => e.preventDefault()}
              onClick={startMention}
              className="lb-quiet-btn"
            >
              {t('boardMention')}
            </button>
            <button
              type="submit"
              data-testid="swarm-board-send"
              disabled={!draft.trim() || sending}
              aria-label={sending ? t('boardSending') : t('boardSend')}
              title={t('boardSend')}
              className="lb-send"
            >
              <SendIcon size={18} />
            </button>
          </div>
        </form>
      </div>
    </div>
  );
}

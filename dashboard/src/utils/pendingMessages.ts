import type { ThreadMessage } from '../api/client';

/** A message shown on screen before the daemon has saved it. */
export interface PendingMessage {
  tempId: string;
  /** Null while its conversation is still being created. */
  threadId: string | null;
  content: string;
  /** Epoch seconds. */
  createdAt: number;
  /** Its saved copy has a higher id than this one. */
  afterMsgId: number;
  /** ...and was not saved before this (epoch seconds): covers a send while messages were still loading. */
  notBefore: number;
}

/** Phones and computers rarely agree on the time to the second. */
const CLOCK_SLACK_SECS = 60;

let sent = 0;

/** The saved text is this one, or this one with its secrets masked by the daemon. */
function sameText(saved: string, typed: string): boolean {
  const [a, b] = [saved.trim(), typed.trim()];
  if (a === b) return true;
  const parts = a.split(/\[REDACTED_SECRET_\d+\]/);
  if (parts.length === 1) return false;
  let at = 0;
  for (const [i, part] of parts.entries()) {
    const found = i === parts.length - 1 && part ? b.lastIndexOf(part) : b.indexOf(part, at);
    if (found < at || (i === 0 && found !== 0)) return false;
    at = found + part.length;
  }
  return parts.at(-1) === '' || at === b.length;
}

/** `idle`: no turn runs in this conversation, so an unanswered last message is one that failed. */
export function newPending(
  threadId: string | null,
  content: string,
  messages: ThreadMessage[],
  idle: boolean,
): PendingMessage {
  const createdAt = Math.floor(Date.now() / 1000);
  const last = messages.at(-1);
  const base = { tempId: `tmp-${(sent += 1)}`, threadId, content, createdAt };
  // Sent again after a failure: the daemon keeps the copy it already has.
  if (idle && last?.role === 'user' && sameText(last.content, content)) {
    return { ...base, afterMsgId: last.msg_id - 1, notBefore: 0 };
  }
  return { ...base, afterMsgId: last?.msg_id ?? 0, notBefore: createdAt - CLOCK_SLACK_SECS };
}

/** Pending messages of a conversation, each paired with its saved copy (or null). */
function pairWithSaved(
  pending: PendingMessage[],
  messages: ThreadMessage[],
): { message: PendingMessage; saved: ThreadMessage | null }[] {
  const taken = new Set<number>();
  return pending.map((message) => {
    const candidates = messages.filter(
      (m) =>
        m.role === 'user' &&
        m.msg_id > message.afterMsgId &&
        m.created_at >= message.notBefore &&
        !taken.has(m.msg_id),
    );
    // Same text only: a WhatsApp message can land in between.
    const saved = candidates.find((m) => sameText(m.content, message.content)) ?? null;
    if (saved) taken.add(saved.msg_id);
    return { message, saved };
  });
}

/**
 * Bubbles still needed: a message disappears from here the moment its saved copy is in
 * `messages`, so it is never on screen twice. Each saved message accounts for one
 * pending message only, so sending "ok" twice shows two.
 */
export function unsavedMessages(
  pending: PendingMessage[],
  messages: ThreadMessage[],
  threadId: string | null,
): PendingMessage[] {
  return pairWithSaved(
    pending.filter((p) => p.threadId === threadId),
    messages,
  )
    .filter((p) => p.saved === null)
    .map((p) => p.message);
}

/** True when the daemon already has the message, even if its request failed later. */
export function wasSaved(message: PendingMessage, messages: ThreadMessage[]): boolean {
  const own = messages.filter((m) => sameText(m.content, message.content));
  return pairWithSaved([message], own)[0].saved !== null;
}

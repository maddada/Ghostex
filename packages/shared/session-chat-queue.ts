// Session Chat prompt queue + cross-client composer draft.
// Canonical wire types shared by gxserver (Rust mirror in
// server/src/session_chat_queue.rs) and the client hosts. Re-exported from ./session-chat and
// ./gxserver-protocol so consumers keep a single import surface.
// All values must stay plain JSON: they cross the /api/events websocket, the
// CEF bridge, the mobile bridge, and the gpui remote-machine proxy.

/*
CDXC:SessionChat 2026-08-21:
gxserver owns a per-session queue of prompts the user wrote but does not want
delivered yet. A server-side scheduler releases ONE row each time the agent
stops, so the queue drains with every client closed, the phone locked, or the
desktop app quit. Rows are plain text: the composer already interpolates
attachments into the text as "[Image #N](path)" / "[File #N](path)" before it
queues anything, so the queue stores no attachment state.

NAMING COLLISION, READ THIS TWICE: `SessionChatMessage.queued` is a DIFFERENT
thing. That flag means the agent CLI's OWN internal queue (Claude Code's
`queue-operation` rows) is holding a prompt the user already sent with Enter,
and it renders inside the transcript. THIS file is Ghostex's queue, which lives
above the composer and which the agent has never seen. Never reuse
`SessionChatMessage.queued`. Explicit queue rows stay above the composer;
`startupSend` rows are accepted sends rendered with their own delivery status in the transcript.
*/

/**
 * `queued`  — waiting for the next idle window (the normal state).
 * `sending` — the scheduler claimed this row and is delivering it right now.
 *             Clients render it busy and refuse edit/reorder/delete on it.
 * `failed`  — delivery was attempted and did not succeed, or the session is in
 *             a blocking terminal state. Draining STOPS at a failed head row
 *             until the user retries or deletes it; the text is never
 *             discarded.
 */
export type SessionChatQueuedPromptState = 'queued' | 'sending' | 'failed';

export interface SessionChatQueuedPrompt {
  /** Server-generated and stable across edits, so a row keeps its identity. */
  id: string;
  /**
   * CDXC:SessionChat 2026-09-11 DECISION:
   * Normal sends held during startup appear only in the transcript, including after reopening or switching devices. Explicitly queued prompts stay above the composer.
   */
  startupSend?: boolean;
  /** The exact text that will be sent, attachments already interpolated. */
  text: string;
  /** The queue's own copies of the pictures sent with the message; absent when there are none. */
  imagePaths?: string[];
  state: SessionChatQueuedPromptState;
  /** Set only when `state === "failed"`: why the delivery attempt failed. */
  errorMessage?: string;
  /** Why gxserver still holds a waiting row. A failed model change is available immediately. */
  waitReason?: string;
  /** The status chip's few words for `waitReason` (server wait_reason.rs). */
  waitLabel?: string;
  /** The agent it waits for is slow to start: that agent's name (server session_chat_slow_start.rs). */
  slowStart?: string;
  /** It waits for an account and can go in anyway: its card in the chat offers Send now. */
  sendNow?: boolean;
  /**
   * The user paused it: it stays below every row that is not paused and never sends on its own
   * (server session_chat_queue.rs `deliverable_head`). Always written by a gxserver that can pause rows.
   */
  paused?: boolean;
  /**
   * What an entry of queued suggestions holds (server session_needs_you/suggestion_queue.rs); absent on a message of
   * the user's own. `text` is then the message the agent gets for all of them.
   */
  suggestions?: { id: string; title: string; suggestionType: string }[];
  /** ISO-8601 millis. */
  createdAt: string;
  /** ISO-8601 millis. */
  updatedAt: string;
}

/*
CDXC:Drafts 2026-08-21:
The unsent composer text, synced through gxserver so the same session picked up
on another device shows what was already typed. Pushed on blur / leaving the
session / backgrounding — NOT per keystroke. It is a sync channel, not a
replacement for a host's own local draft cache.

Conflict rule: never clobber. An untouched composer can recover a newer revision
of its own draft identity. Older revisions and the client's own echoes do not
offer a conflict. Different unsent text from another client is offered in a
saved-draft bar with a preview and Use / Dismiss actions; a client ID alone does
not identify a physical device.
*/
/** An identity stays stable across edits; revisions include deletions. */
export interface SessionChatDraftVersion {
  draftId: string;
  revision: number;
}

export interface SessionChatDraft {
  /** Text remains recoverable while the terminal owns editing it. */
  parked?: boolean;
  deliveredDrafts?: SessionChatDeliveredDraft[];
  version?: SessionChatDraftVersion;
  /** Durable receipts, retained even after a subsequent draft is saved. */
  consumedDrafts?: SessionChatDraftVersion[];
  content: string;
  /** ISO-8601 millis for display and legacy caches; version orders edits within an identity. */
  updatedAt: string;
  /**
   * Opaque per-client id of the writer, so a client can ignore its own echo
   * and so the conflict bar never fires against the device that typed it.
   */
  originClientId: string;
}

export interface SessionChatDeliveredDraft {
  id: string;
  projectId: string;
  sessionId: string;
  text: string;
  deliveredAt: string;
}

/*
CDXC:SessionChat 2026-08-21:
`queue` and `draft` ride on GxserverReadSessionChatResult and on the
snapshot / replaced / state frames. They are NEVER on `appended` frames, which
only add transcript rows and must stay cheap.

Their omission semantics DIFFER from each other, and `draft` is the odd one out
relative to everything else in session-chat.ts:

  queue — PRESENT (even as an empty array) is the daemon capability probe. A
    daemon that predates this feature omits it, and a client that sees it
    omitted hides every queue control instead of calling endpoints that will
    404. When present it is AUTHORITATIVE, head first, and replaces the
    client's list wholesale.

  draft — an OMITTED draft means "unchanged / nothing on the server", NOT
    cleared. This is the opposite of the `prompt` / `terminalNotice` rule,
    where an omitted field on a frame that can carry it means cleared. The
    difference is deliberate: those fields describe server-observed state that
    genuinely goes away, whereas the draft is text the USER TYPED. Clearing a
    local draft just because an old daemon (or a frame built before the draft
    was written) never sends the field would silently destroy their words. To
    clear a draft, write an empty `content` through /api/setSessionChatDraft —
    an explicit empty string, never an absent field.
*/

// ---------------------------------------------------------------------------
// /api/readSessionChatQueue
// ---------------------------------------------------------------------------

export interface GxserverReadSessionChatQueueParams {
  projectId: string;
  sessionId: string;
}

export interface GxserverReadSessionChatQueueResult {
  /** Authoritative queue, head first. Empty array = supported but empty. */
  queue: SessionChatQueuedPrompt[];
  /** Omitted ⇒ unchanged / none on the server. NEVER "cleared". */
  draft?: SessionChatDraft;
}

// ---------------------------------------------------------------------------
// Queue mutations
// ---------------------------------------------------------------------------

/**
 * The shared shape of every queue mutation's answer: the full, authoritative
 * queue after the change. Clients replace their list with it rather than
 * patching, so an optimistic reorder that lost a race self-corrects.
 */
export interface GxserverSessionChatQueueResult {
  queue: SessionChatQueuedPrompt[];
}

export interface GxserverQueueSessionChatPromptParams {
  draftVersion?: SessionChatDraftVersion;
  projectId: string;
  sessionId: string;
  /** Appended at the END of the queue. Callers trim before sending. */
  text: string;
  /** See `GxserverSendSessionChatMessageParams.sendRequestId`: a repeated id is not queued twice. */
  sendRequestId?: string;
  /** Stores the message paused. A gxserver from before it queues it to be sent. */
  paused?: boolean;
}

export interface GxserverQueueSessionChatPromptResult extends GxserverSessionChatQueueResult {
  /** The row that was just created, so the caller knows its server id. */
  prompt: SessionChatQueuedPrompt;
}

export interface GxserverUpdateSessionChatQueuedPromptParams {
  projectId: string;
  sessionId: string;
  /** Left out only beside `sendRequestId`. */
  promptId?: string;
  /**
   * With `paused` alone, in place of `promptId`: the message queued under this id, which may not have
   * arrived yet (it is stored paused then). A gxserver from before it answers an error.
   */
  sendRequestId?: string;
  /** New body. Omitted leaves the text alone (e.g. a pure `retry` call). */
  text?: string;
  /**
   * `true` moves a `failed` row back to `queued` and clears its
   * `errorMessage`, which lets draining resume past it. Ignored for rows that
   * are not `failed`.
   */
  retry?: boolean;
  /**
   * `true` pauses the row (it moves to the bottom and never sends on its own), `false` resumes it
   * (back in line behind the rows that are not paused). A gxserver from before it answers an error.
   */
  paused?: boolean;
}

export interface GxserverRemoveSessionChatQueuedPromptParams {
  projectId: string;
  sessionId: string;
  promptId: string;
}

export interface GxserverSessionChatRemoveQueuedPromptResult extends GxserverSessionChatQueueResult {
  /**
   * The row that was removed. Returned so Edit can pull its text back into the
   * composer without having cached it — the delete and the edit are one
   * round trip, and the text survives even if the client re-renders in between.
   */
  prompt: SessionChatQueuedPrompt;
}

export interface GxserverReorderSessionChatQueueParams {
  projectId: string;
  sessionId: string;
  /**
   * The complete set of row ids in their new order, head first. Ids the server
   * does not know are ignored; rows the caller omitted keep their relative
   * order after the listed ones, so a stale client cannot drop a row that was
   * queued from another device mid-drag.
   */
  promptIds: string[];
}

export interface GxserverSendSessionChatQueuedPromptParams {
  projectId: string;
  sessionId: string;
  promptId: string;
}

export interface GxserverSendSessionChatQueuedPromptResult extends GxserverSessionChatQueueResult {
  /**
   * True when the prompt was handed to the agent (and therefore removed from
   * `queue`). "Send now" delivers immediately regardless of agent state,
   * exactly like pressing Enter, so a false here means the send itself failed
   * and the row is now `failed` with an `errorMessage`.
   */
  sent: boolean;
}

// ---------------------------------------------------------------------------
// /api/setSessionChatDraft
// ---------------------------------------------------------------------------

export interface GxserverSetSessionChatDraftParams {
  draftVersion?: SessionChatDraftVersion;
  projectId: string;
  sessionId: string;
  /** Verbatim composer text. An empty string is how a draft is CLEARED. */
  content: string;
  /**
   * The caller's opaque per-client id, echoed back as the draft's
   * `originClientId` so this client can ignore its own broadcast.
   */
  clientId: string;
}

export interface GxserverSetSessionChatDraftResult {
  draft: SessionChatDraft;
}

export interface SessionChatRecoveryDraft {
  id: string;
  projectId: string;
  sessionId: string;
  content: string;
  updatedAt: string;
  version: SessionChatDraftVersion;
}
export interface SessionChatDraftHandoff {
  append?: boolean;
  content: string;
  draftVersion?: SessionChatDraftVersion;
  handoffId?: string;
}

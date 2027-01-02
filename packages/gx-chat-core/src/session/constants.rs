//! Every number family a's rules depend on, in one place.
//!
//! Each one is carried over verbatim from the TypeScript named beside it. Changing one here
//! changes behaviour, so they are constants rather than literals scattered through the port.

use std::time::Duration;

/// CDXC:SessionChat 2026-10-31 WHY:
/// gxserver answers a send once it has typed it, and a send to a mid-turn agent waits up to five minutes for each of its three attempts to show on screen (session_chat_send/busy_input_wait.rs). This call used to give up after 60 s of silence: the message left the thread and went back to the chat box with a socket error while gxserver went on typing it, so the agent could still take a message the user then sent again, and the real answer minutes later had nobody listening (GitHub #374). The wait is the send's; only a daemon that has stopped answering should end it.
const SEND_RPC_TIMEOUT: Duration = Duration::from_secs(16 * 60);
/// CDXC:SessionChat 2026-12-29 WHY:
/// GitHub #3118: rewinding a stopped Native chat runs wake + host rewind in a detached task while
/// the HTTP request waits up to 55 s before returning an in-progress answer; matching the phone's
/// 75 s RPC timeout gives network/proxy overhead room so the desktop receives that answer cleanly.
const REWIND_RPC_TIMEOUT: Duration = Duration::from_secs(75);

/// The desktop and browser must wait for the same final answer from gxserver.
pub fn request_timeout(endpoint: &str) -> Duration {
    match endpoint {
        "/api/sendSessionChatMessage" => SEND_RPC_TIMEOUT,
        "/api/rewindSessionChat" => REWIND_RPC_TIMEOUT,
        _ => Duration::from_secs(60),
    }
}

#[test]
fn chat_requests_wait_for_the_daemons_send_and_rewind_deadlines() {
    assert_eq!(
        request_timeout("/api/sendSessionChatMessage"),
        Duration::from_secs(960)
    );
    assert_eq!(
        request_timeout("/api/rewindSessionChat"),
        Duration::from_secs(75)
    );
    assert_eq!(
        request_timeout("/api/readSessionChat"),
        Duration::from_secs(60)
    );
}

/// The first read's window. `packages/core-ui/chat/session-chat-pagination.ts`.
pub const INITIAL_LIMIT: u32 = 300;
/// How much one "Load earlier" adds.
pub const PAGE: u32 = 200;
/// How many paged-in rows above the live window a reader back at the newest rows keeps before
/// they are let go (`session::actions::release_history`): five pages.
pub const RELEASE_HISTORY_ABOVE: usize = 5 * PAGE as usize;
/// Mirrors gxserver's own clamp in `server/src/session_chat.rs`.
pub const MAX_LIMIT: u32 = 10_000;

/// Client-side not-found and starting retry patience, `use-session-chat/state.ts`.
pub const NOT_FOUND_RETRY_DELAYS_MS: [u64; 4] = [1_000, 2_000, 4_000, 8_000];
pub const NOT_FOUND_RETRY_FIXED_DELAY_MS: u64 = 10_000;
pub const NOT_FOUND_RETRY_WINDOW_MS: f64 = 60_000.0;
/// How long a light seed waits for the socket's first frame before the full seed goes out.
pub const LIGHT_SEED_GRACE_MS: u64 = 2_500;
/// The same wait once the light seed's answer says that nothing follows the chat (`epoch` 0).
///
/// CDXC:SessionChat 2026-12-27 WHY: gxserver follows only a session that is up, so a sleeping chat's subscribe is
/// answered with no snapshot, and every one of them opened 2.5 s late, on every client whose socket was up. A chat
/// subscribed this moment can still read as 0, so its snapshot gets this long, or twice as long as the read took on a
/// slower link.
pub const LIGHT_SEED_UNFOLLOWED_GRACE_MS: u64 = 250;

/// How long the core waits before reading again after Ghostex's service did not answer at all (no
/// connection, a timeout, or the phone's `unreachable`), as opposed to answering with a refusal.
///
/// CDXC:SessionChat 2026-10-08 DECISION:
/// User: "please make these messages easier to understand and also please make it keep retrying every 2 seconds itself until gx server is there instead of just requiring the user to click". A read that got no answer is retried every 2 seconds, one read in flight at a time, with no limit while the chat is open: the 60 s seed window and the resync backoff only apply to refusals. Then, on the chat: "i dont like Loading this conversation in the state that gxserver isn't ready basically let's just show the skeleton in that state with the normal chat composer shown". So while the service is not answering the transcript shows the skeleton rows (`transcriptSkeleton`), with no text and no Try now, the composer stays as usual, and the conversation fills in silently when the service answers. Only a refusal that ends in an error gets a sentence and a button.
/// SEE-ALSO: packages/gx-core/src/sidebar_view/daemon_wait.rs (`DAEMON_RETRY_INTERVAL_MS`), packages/gx-chat-core/src/extras/document.rs (`transcript_skeleton`), packages/gx-chat-client/src/wire.rs.
pub const UNREACHABLE_RETRY_DELAY_MS: u64 = 2_000;

/// The session reads' retry ladder while the service is not answering: the user's 2 s for the
/// first ten seconds (a restarting gxserver is back inside that), then backing off to 30 s. Each
/// chat waits up to a quarter less ([`spread_ms`]).
///
/// CDXC:SessionChat 2026-10-31 WHY:
/// GitHub #361: a remote machine whose tunnel was down or crawling logged 1,355 failed
/// `readSessionChat` calls in an hour, one every 2 s per open remote chat, each one more load on
/// the link that was already failing. The 2026-10-08 decision above is kept for the first ten
/// seconds, which covers a gxserver restart (about 2 s); after that the retries back off. Any
/// answer starts the ladder over. Question sends keep their own flat
/// [`UNREACHABLE_RETRY_DELAY_MS`], and a sent message waits no longer than
/// [`SEND_RETRY_MAX_DELAY_MS`].
///
/// CDXC:SessionChat 2026-12-29 WHY: 15 s and the same steps in every chat meant that 28 open panes
/// asked a gxserver that could not keep up all at once, four times a minute.
/// The longest step and `NOBODY_WAITS_FOR` in server/src/session_chat_one_read.rs belong together:
/// gxserver keeps a read that an app gave up for that long, which must cover this pause, or a chat
/// that takes minutes to read is started over each time and never loads.
pub const UNREACHABLE_RETRY_DELAYS_MS: [u64; 9] = [
    2_000, 2_000, 2_000, 2_000, 2_000, 4_000, 8_000, 15_000, 30_000,
];
/// Where the ladder goes on after a read that was open for [`READ_TIMEOUT_MS`] or longer: at 15 s.
/// The 2 s steps are for a gxserver that is starting again, which refuses at once.
pub const SILENT_READ_STEP: u32 = 7;
pub const SEND_RETRY_MAX_DELAY_MS: u64 = 15_000;

/// A resync read answers from a stream position captured before it, so frames landing while it is
/// in flight can outrun its result. One paced follow-up covers those bytes; the cap stops a
/// continuously streaming turn from turning follow-ups into a read loop.
pub const RESYNC_FOLLOW_UP_DELAY_MS: u64 = 250;
pub const MAX_RESYNC_FOLLOW_UPS: u32 = 4;

/// How long a read may take before the chat says that its computer does not answer. A history page
/// is given up then; the seed and the resync read stay open until [`READ_ENDS_MS`].
pub const READ_TIMEOUT_MS: u64 = 30_000;

/// When the seed or the resync read is given up for good. The state machine settles then, whatever
/// the host does: a read that never resolves would otherwise pin the resync flight and freeze
/// every later gap verdict. Past the 60 s of silence after which the desktop ends the request
/// itself ([`request_timeout`]).
///
/// CDXC:SessionChat 2026-12-29 WHY: both were given up after 30 s and asked again, although the
/// request itself was still open. A computer that needed 40 s for a chat got a second request for
/// it each time, and its answer to the first was thrown away. A chat has one read open at a time
/// now, and an answer that comes late is used.
pub const READ_ENDS_MS: u64 = 75_000;

/// A resync read that fails, including by timeout, must keep retrying: nothing else re-reads, and
/// the gap that asked for it has already been consumed.
pub const RESYNC_RETRY_DELAYS_MS: [u64; 4] = [1_000, 2_000, 4_000, 8_000];
pub const RESYNC_RETRY_MAX_DELAY_MS: u64 = 15_000;

/// Liveness floor. A silently dead follower delivers no frames at all, so no gap is ever observed
/// and the fold rules never fire.
pub const STALL_THRESHOLD_MS: f64 = 20_000.0;
pub const STALL_CHECK_INTERVAL_MS: u64 = 5_000;

/// How long a chat with nothing on screen yet waits for its first frame before it is subscribed
/// again; the last step repeats. The first is shorter than [`STALL_THRESHOLD_MS`], because a resync
/// read cannot recover a subscription whose snapshot was lost; only a fresh one can.
///
/// CDXC:SessionChat 2026-12-29 WHY:
/// This stopped after two tries, and a refused seed read after a minute, so a chat on a computer
/// that was busy for longer stayed empty until the person pressed Try now ("why stuck FIX"). A chat
/// that is open now goes on asking, further apart each time.
pub const INITIAL_STALL_THRESHOLDS_MS: [f64; 4] = [15_000.0, 15_000.0, 30_000.0, 60_000.0];

/// Clock skew slack when a lifecycle boundary settles a turn, REAL epochs only.
/// `packages/core-ui/chat/session-chat-working-status.ts`.
pub const LIFECYCLE_CLOCK_SKEW_SLACK_MS: i64 = 2_000;
/// The gate that keeps small logical clocks (fixtures) strictly ordered.
pub const REAL_EPOCH_FLOOR_MS: i64 = 100_000_000_000;

/// How many optimistic echoes and command markers are kept.
/// `packages/core-ui/chat/session-chat-pending.ts`.
pub const PENDING_SEND_LIMIT: usize = 8;
pub const COMMAND_MARKER_LIMIT: usize = 8;

/// Clock slack between the client's interrupt marker and the transcript's own row.
/// `packages/core-ui/chat/session-chat-returned-prompt.ts`.
pub const INTERRUPT_MARKER_MATCH_SLACK_MS: i64 = 15_000;
/// Marker command for a chat-box Escape; rendered through its label.
pub const INTERRUPT_MARKER_COMMAND: &str = "interrupt";
pub const INTERRUPT_MARKER_LABEL: &str = "Interrupted the agent";
/// The transcript row the agent writes for a turn interrupted mid-response.
pub const TRANSCRIPT_INTERRUPTED_TEXT: &str = "conversation interrupted";

/// How many returned-prompt ids are remembered, so a reload inside the server's window cannot
/// stack a second copy above what the user has typed since.
pub const RETURNED_PROMPT_APPLIED_LIMIT: usize = 32;

/// The retained snapshot's bounds, `apps/desktop/sidebar/session-chat-runtime/persistence.ts`.
pub const PERSISTED_MAX_RECORD_BYTES: usize = 2 * 1024 * 1024;
pub const PERSISTED_MAX_AGE_MS: f64 = 7.0 * 24.0 * 60.0 * 60.0 * 1_000.0;

/// The retained session's bounds, `apps/desktop/sidebar/session-chat-runtime/store.ts`.
pub const MAX_RETAINED_SESSIONS: usize = 12;
pub const IDLE_RETENTION_MS: f64 = 5.0 * 60.0 * 1_000.0;
pub const MAX_RETAINED_MESSAGES: usize = 1_200;
pub const MAX_RETAINED_BYTES: usize = 4 * 1024 * 1024;
/// How long a store resync waits, `min(250 * 2^n, 10_000)`.
pub const STORE_RESYNC_BASE_DELAY_MS: u64 = 250;
pub const STORE_RESYNC_MAX_DELAY_MS: u64 = 10_000;
/// How long the store waits before writing the snapshot it just folded.
pub const STORE_PERSISTENCE_DEBOUNCE_MS: u64 = 1_000;

/// The default verified command catalog for local "Ran /x" markers.
/// `packages/core-ui/chat/session-chat-send-classification.ts`.
pub const DEFAULT_COMMAND_CATALOG: [&str; 5] = ["clear", "compact", "exit", "help", "model"];

/// The synthetic streaming bubble's id.
pub const STREAMING_ID: &str = "streaming";
/// Id prefixes that decide a row's sort tier.
pub const PENDING_ID_PREFIX: &str = "pending:";
pub const LAUNCH_PENDING_ID_PREFIX: &str = "launch-pending:";
pub const COMMAND_MARKER_ID_PREFIX: &str = "command:";
pub const TERMINAL_TOOL_ID_PREFIX: &str = "terminal-tool:";
/// How long a missing terminal sample is held before the tool row drops, which bridges the
/// terminal's repaint gaps. `packages/core-ui/chat/session-chat-terminal-status.ts`.
pub const TERMINAL_TOOL_HOLD_MS: f64 = 5_000.0;
/// How long an echo may say it is on its way after its queue row left, with no transcript row yet.
/// gxserver types a row and removes it within seconds (58 real deliveries on a remote machine:
/// median 1.2 s, longest 8.2 s), so this covers that row reaching the transcript and the next read,
/// and stays above [`STALL_THRESHOLD_MS`] so a read that has stalled recovers first.
pub const LEFT_QUEUE_RETENTION_MS: i64 = 30_000;
/// The delivery state of a send past [`LEFT_QUEUE_RETENTION_MS`] that the transcript never showed.
pub const DELIVERY_UNCONFIRMED: &str = "unconfirmed";
/// A send past [`LEFT_QUEUE_RETENTION_MS`], in words true whether it was typed or removed elsewhere.
pub const LEFT_QUEUE_UNCONFIRMED_WORDS: &str =
    "This message left the queue but hasn’t appeared in the chat. Check Terminal view before sending it again.";

/// Family a's timer keys. One per `setTimeout` or `setInterval` the controller keeps, named with
/// the family prefix `docs/2026-09-21/rust-chat/FAMILIES.md` asks for so two families cannot
/// collide in `state.core.timers`.
pub const TIMER_SEED_RETRY: &str = "a:seed-retry";
pub const TIMER_LIGHT_SEED_FALLBACK: &str = "a:light-seed-fallback";
pub const TIMER_RESYNC_RETRY: &str = "a:resync-retry";
pub const TIMER_RESYNC_FOLLOW_UP: &str = "a:resync-follow-up";
pub const TIMER_STALL: &str = "a:stall";
pub const TIMER_READ_DEADLINE: &str = "a:read-deadline";
pub const TIMER_TERMINAL_TOOL_HOLD: &str = "a:terminal-tool-hold";
pub const TIMER_LEFT_QUEUE: &str = "a:left-queue";

/// The `notFound` retry delay for `attempt`, zero-based.
pub fn not_found_retry_delay_ms(attempt: u32) -> u64 {
    NOT_FOUND_RETRY_DELAYS_MS
        .get(attempt as usize)
        .copied()
        .unwrap_or(NOT_FOUND_RETRY_FIXED_DELAY_MS)
}

/// `delay_ms` less up to a quarter, always the same share for the same chat: many chats that lost
/// one computer at the same moment do not all ask it again at the same moment.
pub fn spread_ms(session_id: &str, delay_ms: u64) -> u64 {
    let share = session_id.bytes().fold(0u32, |hash, byte| {
        hash.wrapping_mul(31).wrapping_add(byte.into())
    }) % 256;
    delay_ms - delay_ms * u64::from(share) / 1024
}

/// The unanswered-read retry delay for `attempt`, zero-based; the last step repeats.
pub fn unreachable_retry_delay_ms(attempt: u32) -> u64 {
    UNREACHABLE_RETRY_DELAYS_MS
        .get(attempt as usize)
        .copied()
        .unwrap_or(UNREACHABLE_RETRY_DELAYS_MS[UNREACHABLE_RETRY_DELAYS_MS.len() - 1])
}

/// How long the chat waits for its first frame after `reconnects` automatic tries.
pub fn initial_stall_threshold_ms(reconnects: u32) -> f64 {
    let last = INITIAL_STALL_THRESHOLDS_MS.len() - 1;
    INITIAL_STALL_THRESHOLDS_MS[(reconnects as usize).min(last)]
}

/// The resync retry delay for `attempt`, zero-based.
pub fn resync_retry_delay_ms(attempt: u32) -> u64 {
    RESYNC_RETRY_DELAYS_MS
        .get(attempt as usize)
        .copied()
        .unwrap_or(RESYNC_RETRY_MAX_DELAY_MS)
}

use super::wait_reason::{
    stuck_agent_not_running_body, stuck_agent_not_running_text, stuck_input_box_text,
    stuck_notification_body, HeadWait, InputBoxStep, WaitReason, INPUT_BOX_LAST_RESORT_AFTER_MS,
    INPUT_BOX_RELOAD_AFTER_MS, STUCK_INPUT_BOX_LABEL, WATCHDOG_AFTER_MS,
};
use super::*;

const SESSION_CHAT_QUEUE_TICK_SECONDS: u64 = 1;

/// Wakes the scheduler for a tick now instead of at the next second (`kick_session_chat_queue`).
static SESSION_CHAT_QUEUE_KICKED: tokio::sync::Notify = tokio::sync::Notify::const_new();

/// Runs a scheduler tick at once: a row just queued for an idle agent leaves without waiting for
/// the next one-second tick. Ticks are idempotent, so an extra one only re-reads the queue.
///
/// CDXC:SessionChat 2026-10-14 WHY:
/// Answers sent from a question page or form took about five seconds to reach the chat. Most of it was the queue's own pace: up to a second to the next tick, then a stability window that only started on the first tick to see the session stopped. The kick and the window measured from the agent's own idle stamp (`stability_window_elapsed`) take those out while keeping the two-second rule.
pub(crate) fn kick_session_chat_queue() {
    SESSION_CHAT_QUEUE_KICKED.notify_one();
}

/// How long a session must look stopped before the head row is released.
/// Tracked exactly like `delayed_sends`' `nonWorkingSinceAt`: it restarts the
/// instant the session looks busy again, so a blip between two tool calls can
/// never be mistaken for the end of a turn.
pub const SESSION_CHAT_QUEUE_STABILITY_MS: i64 = 2_000;

/// Tail window for the lifecycle probe. Big enough that a turn ending in a run
/// of tool_use / tool_result rows still exposes the boundary record that named
/// the turn, small enough that the read is a couple of reverse chunks.
const SESSION_CHAT_QUEUE_LIFECYCLE_TAIL_LIMIT: usize = 8;

/*
The session's currently resolved terminal notice (screen classification merged
with the send watchdog), which is state `server.rs` owns. Injected the same way
the sender and publisher are, so this module never learns about AppState.
*/
pub type SessionChatQueueNoticeReader =
    Arc<dyn Fn(&str, &str) -> Option<SessionChatTerminalNotice> + Send + Sync>;

/// Why a message `(session, text)` stays in the queue at the chat's usage limit
/// (accounts/limit_hold.rs), injected the same way.
pub type SessionChatQueueLimitReader =
    Arc<dyn Fn(&Value, &str) -> Option<crate::accounts::limit_hold::RowWaitsFor> + Send + Sync>;

/*
CDXC:SessionChat 2026-08-26:
The session's last known composer verdict, injected the same way. Read from the
cache only — a tick must never spawn a capture — so a session nobody has probed
reads `Unknown` and the queue behaves exactly as it did before this feature.
*/
pub type SessionChatQueueComposerReader =
    Arc<dyn Fn(&str, &str) -> SessionChatComposerReadiness + Send + Sync>;

/*
Refresh screen evidence for a queued session waiting for startup or compaction.
This keeps queued delivery progressing even after the chat client disconnects.
*/
pub type SessionChatQueueCompactingRefresher = Arc<dyn Fn(&str, &str, Option<&str>) + Send + Sync>;

/// Wakes a session holding the startup send `(project, session, prompt)` when its daemon is gone
/// (`wake_session_holding_startup_send` in session_chat_send_wake.rs); a no-op for a live daemon.
pub type SessionChatQueueWaker = Arc<dyn Fn(&str, &str, &str) + Send + Sync>;

/// Posts `(project, session, body)` to the notification bell when the session's head row has been
/// stuck on a missing input box for five minutes (`INPUT_BOX_STUCK_AFTER_MS`), once per row.
pub type SessionChatQueueStuckNotifier = Arc<dyn Fn(&str, &str, &str, &str) + Send + Sync>;

/// Reloads the agent of `(project, session)` for its head row `prompt` held on a missing input box
/// (held_reload.rs); the scheduler awaits it under the session's delivery claim. Answers false when
/// a passing state (a turn, the cooldown on automatic restarts) refused it, so it is tried again.
pub type SessionChatQueueInputBoxReloader = Arc<
    dyn Fn(
            String,
            String,
            String,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = bool> + Send>>
        + Send
        + Sync,
>;

#[derive(Default)]
struct SessionQueueGate {
    /// First moment this session looked stopped without looking busy since.
    /// `None` means the window has not started (or was just reset).
    stopped_since: Option<DateTime<Utc>>,
    /// When the last row went out: the next row's window never starts before it.
    delivered_at: Option<DateTime<Utc>>,
    transcript: SessionChatTranscriptGate,
    /// The head row held for a missing input box, since when, and whether that was logged.
    input_box_hold: Option<InputBoxHold>,
    /// The head row that is a thread report, and when it may be checked for staleness again.
    stale_report_check: Option<(String, DateTime<Utc>)>,
    /// How long the head row has waited and why, for the words it shows and the watchdog.
    head_wait: Option<HeadWait>,
    /// A blocking notice seen for the head row: its title and when a fresh read was asked for.
    notice_check: Option<(String, String, DateTime<Utc>)>,
    /// The head row whose last try found only a shell in the agent's terminal: its input-box
    /// wait says the agent isn't running.
    agent_not_running: Option<String>,
    /// The report whose last guarded paste found a draft in the terminal.
    terminal_draft: Option<String>,
}

/// A blocking notice fails the head row only when it is still on screen this long after a fresh
/// read was asked for (the read itself takes milliseconds), and the check is redone when it is
/// older than [`NOTICE_CHECK_STALE_MS`].
const NOTICE_CONFIRM_AFTER_MS: i64 = 3_000;
const NOTICE_CHECK_STALE_MS: i64 = 30_000;

/// Starts or reads the fresh-read check of a blocking notice on `prompt_id`; true once it has held
/// for [`NOTICE_CONFIRM_AFTER_MS`].
fn notice_check_confirmed(
    check: &mut Option<(String, String, DateTime<Utc>)>,
    prompt_id: &str,
    title: &str,
    now: DateTime<Utc>,
) -> bool {
    let since = check
        .as_ref()
        .filter(|(id, seen, since)| {
            id == prompt_id
                && seen == title
                && now.signed_duration_since(*since).num_milliseconds() < NOTICE_CHECK_STALE_MS
        })
        .map(|(_, _, since)| *since);
    match since {
        Some(since) => {
            now.signed_duration_since(since).num_milliseconds() >= NOTICE_CONFIRM_AFTER_MS
        }
        None => {
            *check = Some((prompt_id.to_string(), title.to_string(), now));
            false
        }
    }
}

/// What noting the head row's wait changed (`SessionChatQueueRuntime::note_wait`).
#[derive(Default)]
struct NotedWait {
    /// The row's words changed, so the queue is republished.
    changed: bool,
    /// The row has just become stuck on the input box: what to log and post to the bell.
    stuck: Option<StuckReport>,
}

struct StuckReport {
    /// The row's words.
    text: String,
    /// The full coordinator report and the shorter notification without a terminal excerpt.
    body: String,
    visible: String,
    /// The cached screen the words quote.
    screen: Vec<String>,
}

/// One session's verdict for a tick (`SessionChatQueueRuntime::assess`).
enum Assessment {
    /// Nothing to do: no deliverable row.
    Skip,
    /// A delivery is in flight; the head row's wait clock and words stand until it settles.
    Delivering,
    Deliver(ReadyDelivery),
    /// A notice only the user can clear owns the screen: the head row is marked failed with it.
    Fail {
        prompt_id: String,
        reason: String,
    },
    /// A sleeping session's head row becomes a startup send and the session is woken.
    HoldAndWake(String),
    /// The head row is a thread report that no longer holds (coordinators/stale_report.rs): it
    /// is dropped.
    DropStale {
        prompt_id: String,
        reason: String,
    },
    Hold {
        prompt_id: String,
        startup_send: bool,
        reason: WaitReason,
    },
}

enum StaleReportCheck {
    NotDue,
    CheckedStillHolds,
    Stale(String),
}

/// A queued thread report is checked periodically for staleness while it waits once it has waited
/// this long; "not moving" reports are also checked once more right before delivery.
const STALE_REPORT_CHECK_AFTER_MS: i64 = 60_000;
/// How often a waiting thread report is checked again (each check may read a transcript tail).
const STALE_REPORT_CHECK_EVERY_MS: i64 = 30_000;

/// How long a head row waits on a missing input box before the wait is logged with its screen.
const INPUT_BOX_HOLD_LOG_AFTER_MS: i64 = 60_000;

#[derive(Clone, Debug, PartialEq, Eq)]
struct InputBoxHold {
    prompt_id: String,
    since: DateTime<Utc>,
    logged: bool,
    last_resort_logged: bool,
    /// The reload step ran or was settled for this row (held_reload.rs): once per row.
    reload_done: bool,
    /// When the reload step may be tried again after a passing refusal.
    reload_retry_at: Option<DateTime<Utc>>,
}

/// How long the reload step waits after a passing refusal before it tries again.
const INPUT_BOX_RELOAD_RETRY_MS: i64 = 120_000;

/// Starts or continues `hold` for `prompt_id`. Answers how long the row has waited on the input
/// box, and true exactly once per row, when it has waited [`INPUT_BOX_HOLD_LOG_AFTER_MS`].
fn input_box_hold_log_due(
    hold: &mut Option<InputBoxHold>,
    prompt_id: &str,
    now: DateTime<Utc>,
) -> (i64, bool) {
    let hold = match hold {
        Some(hold) if hold.prompt_id == prompt_id => hold,
        _ => hold.insert(InputBoxHold {
            prompt_id: prompt_id.to_string(),
            since: now,
            logged: false,
            last_resort_logged: false,
            reload_done: false,
            reload_retry_at: None,
        }),
    };
    let waited = now.signed_duration_since(hold.since).num_milliseconds();
    if hold.logged || waited < INPUT_BOX_HOLD_LOG_AFTER_MS {
        return (waited, false);
    }
    hold.logged = true;
    (waited, true)
}

/// How long `SessionChatTranscriptGate` caches a negative (`None`) lookup for an idle session
/// whose `agentSessionPath` does not exist on disk yet.
const TRANSCRIPT_GATE_NEGATIVE_CACHE_TTL: Duration = Duration::from_secs(2);

/// CDXC:DelayedSend 2026-09-16 WHY:
/// Hooks and titles can look stopped before a turn finishes. Conditional delayed sends and queued prompts must both check the transcript before starting their stability window.
#[derive(Default)]
pub(crate) struct SessionChatTranscriptGate {
    /// Cache resolution by agent and conversation identity; resolving can scan agent homes.
    identity: String,
    path: Option<PathBuf>,
    /// When a negative (`None`) resolution last ran for `identity`, so callers polling every
    /// 2 seconds do not re-scan agent homes while a conversation still has no file on disk.
    negative_resolved_at: Option<std::time::Instant>,
    /// The last `lifecycle` read, kept while the transcript file `(len, mtime)` and rewind
    /// generation are unchanged so idle sessions skip global tail-cache locks and re-reads.
    lifecycle: Option<CachedTranscriptLifecycle>,
    /// The last `tail` read, kept while the transcript file is unchanged.
    tail: Option<CachedTranscriptTail>,
}

/// The newest rows of a transcript as `SessionChatTranscriptGate::tail` read them.
#[derive(Clone, Debug, Default)]
pub(crate) struct TranscriptTail {
    /// The newest turn's lifecycle, `None` without one.
    pub lifecycle: Option<crate::session_chat::SessionChatTurnLifecycle>,
    /// The newest messages, oldest first.
    pub messages: Vec<crate::session_chat::SessionChatMessage>,
}

struct CachedTranscriptLifecycle {
    path: PathBuf,
    /// The file's length and modification time when it was read.
    stamp: (u64, Option<std::time::SystemTime>),
    rewinds: u64,
    lifecycle: Option<crate::session_chat::SessionChatTurnLifecycle>,
}

struct CachedTranscriptTail {
    path: PathBuf,
    /// The file's length and modification time when it was read.
    stamp: (u64, Option<std::time::SystemTime>),
    rewinds: u64,
    limit: usize,
    tail: TranscriptTail,
}

impl SessionChatTranscriptGate {
    #[track_caller]
    pub(crate) fn is_working(&mut self, session: &Value) -> bool {
        self.lifecycle(session)
            .is_some_and(|lifecycle| lifecycle.state == SessionChatTurnLifecycleState::Working)
    }

    /// [`Self::is_working`] reading only mirror files already on disk (never asks OpenCode over
    /// HTTP).
    #[track_caller]
    pub(crate) fn is_working_local(&mut self, session: &Value) -> bool {
        self.lifecycle_local(session)
            .is_some_and(|lifecycle| lifecycle.state == SessionChatTurnLifecycleState::Working)
    }

    /// The newest turn's lifecycle in the session's transcript, `None` without one.
    /// Gated by `(len, mtime)` (and rewind generation) so unchanged transcripts cost one `stat`.
    #[track_caller]
    pub(crate) fn lifecycle(
        &mut self,
        session: &Value,
    ) -> Option<crate::session_chat::SessionChatTurnLifecycle> {
        self.lifecycle_with(session, true)
    }

    /// [`Self::lifecycle`] without asking OpenCode's service over HTTP.
    #[track_caller]
    pub(crate) fn lifecycle_local(
        &mut self,
        session: &Value,
    ) -> Option<crate::session_chat::SessionChatTurnLifecycle> {
        self.lifecycle_with(session, false)
    }

    #[track_caller]
    fn lifecycle_with(
        &mut self,
        session: &Value,
        refresh_opencode: bool,
    ) -> Option<crate::session_chat::SessionChatTurnLifecycle> {
        let (transcript_agent, path) = self.resolve_with(session, refresh_opencode)?;
        let stamp = std::fs::metadata(&path)
            .map(|metadata| (metadata.len(), metadata.modified().ok()))
            .ok()?;
        let rewinds = crate::session_chat_rewind_state::session_chat_pending_rewind_generation();
        if let Some(cached) = self.lifecycle.as_ref() {
            if cached.path == path && cached.stamp == stamp && cached.rewinds == rewinds {
                return cached.lifecycle.clone();
            }
        }
        if let Some(cached) = self.tail.as_ref() {
            if cached.path == path && cached.stamp == stamp && cached.rewinds == rewinds {
                self.lifecycle = Some(CachedTranscriptLifecycle {
                    path,
                    stamp,
                    rewinds,
                    lifecycle: cached.tail.lifecycle.clone(),
                });
                return cached.tail.lifecycle.clone();
            }
        }
        // No transcript on disk yet: agent hooks are the only signal, and they already said idle.
        let page = if refresh_opencode {
            read_session_chat_tail_page(
                transcript_agent,
                &path,
                SESSION_CHAT_QUEUE_LIFECYCLE_TAIL_LIMIT,
                None,
            )
        } else {
            read_session_chat_tail_page_local(
                transcript_agent,
                &path,
                SESSION_CHAT_QUEUE_LIFECYCLE_TAIL_LIMIT,
                None,
            )
        };
        let lifecycle = match page.as_deref() {
            Ok(SessionChatTailPage::Page { lifecycle, .. }) => lifecycle.clone(),
            _ => return None,
        };
        self.lifecycle = Some(CachedTranscriptLifecycle {
            path,
            stamp,
            rewinds,
            lifecycle: lifecycle.clone(),
        });
        lifecycle
    }

    /// The newest `limit` messages and the newest turn's lifecycle, read again only when the
    /// transcript file changed (its length or modification time) since the last read. For a
    /// watcher that looks at many idle sessions every tick: an unchanged file costs one `stat`.
    #[track_caller]
    pub(crate) fn tail(&mut self, session: &Value, limit: usize) -> Option<&TranscriptTail> {
        self.tail_with(session, limit, true)
    }

    /// [`Self::tail`] without asking OpenCode's service over HTTP: reads only the mirror file
    /// already on disk.
    #[track_caller]
    pub(crate) fn tail_local(&mut self, session: &Value, limit: usize) -> Option<&TranscriptTail> {
        self.tail_with(session, limit, false)
    }

    #[track_caller]
    fn tail_with(
        &mut self,
        session: &Value,
        limit: usize,
        refresh_opencode: bool,
    ) -> Option<&TranscriptTail> {
        let (transcript_agent, path) = self.resolve_with(session, refresh_opencode)?;
        let stamp = std::fs::metadata(&path)
            .map(|metadata| (metadata.len(), metadata.modified().ok()))
            .ok()?;
        let rewinds = crate::session_chat_rewind_state::session_chat_pending_rewind_generation();
        let fresh = self.tail.as_ref().is_some_and(|cached| {
            cached.path == path
                && cached.stamp == stamp
                && cached.rewinds == rewinds
                && cached.limit == limit
        });
        if !fresh {
            let page = if refresh_opencode {
                read_session_chat_tail_page(transcript_agent, &path, limit, None)
            } else {
                read_session_chat_tail_page_local(transcript_agent, &path, limit, None)
            };
            let tail = match page.as_deref() {
                Ok(SessionChatTailPage::Page {
                    lifecycle,
                    messages,
                    ..
                }) => TranscriptTail {
                    lifecycle: lifecycle.clone(),
                    messages: messages.clone(),
                },
                _ => return None,
            };
            self.lifecycle = Some(CachedTranscriptLifecycle {
                path: path.clone(),
                stamp,
                rewinds,
                lifecycle: tail.lifecycle.clone(),
            });
            self.tail = Some(CachedTranscriptTail {
                path,
                stamp,
                rewinds,
                limit,
                tail,
            });
        }
        self.tail.as_ref().map(|cached| &cached.tail)
    }

    /// The session's transcript agent and file (`resolve_with` without OpenCode HTTP), for a
    /// reader under coordinator locks that pages through more than the newest rows
    /// (`coordinators/turn_work.rs`).
    pub(crate) fn transcript_local(
        &mut self,
        session: &Value,
    ) -> Option<(crate::session_chat::SessionChatTranscriptAgent, PathBuf)> {
        self.resolve_with(session, false)
    }

    /// The session's transcript agent and file, resolved once per conversation identity.
    fn resolve_with(
        &mut self,
        session: &Value,
        refresh_opencode: bool,
    ) -> Option<(crate::session_chat::SessionChatTranscriptAgent, PathBuf)> {
        let agent = session_text(session, "agentId").or_else(|| runtime_text(session, "agentName"));
        let agent_icon = session
            .get("launchSettings")
            .and_then(Value::as_object)
            .and_then(|settings| settings.get("icon"))
            .and_then(Value::as_str);
        let resolved_agent = agent
            .as_deref()
            .filter(|value| resolve_session_chat_transcript_agent(Some(value)).is_some())
            .or(agent_icon);
        let transcript_agent = resolve_session_chat_transcript_agent(resolved_agent)?;
        let agent_session_id = runtime_text(session, "agentSessionId");
        let agent_session_path = runtime_text(session, "agentSessionPath");
        let identity = format!(
            "{}|{}|{}",
            resolved_agent.unwrap_or_default(),
            agent_session_id.clone().unwrap_or_default(),
            agent_session_path.clone().unwrap_or_default(),
        );
        let cached = (self.identity == identity)
            .then(|| self.path.clone())
            .flatten()
            .filter(|path| path.is_file());
        // Local OpenCode lookup is a single `stat()` on the mirror path; never hide a freshly
        // mirrored file behind the 2-second negative cache after the background refresher writes it.
        let use_negative_cache = refresh_opencode
            || transcript_agent != crate::session_chat::SessionChatTranscriptAgent::OpenCode;
        if cached.is_none()
            && use_negative_cache
            && !cfg!(test)
            && self.identity == identity
            && self.path.is_none()
            && self
                .negative_resolved_at
                .is_some_and(|at| at.elapsed() < TRANSCRIPT_GATE_NEGATIVE_CACHE_TTL)
        {
            let supplied_path_exists = agent_session_path
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(crate::resume_lookup::expand_home)
                .is_some_and(|path| path.is_file());
            let session_working = !supplied_path_exists
                && presentation_activity(
                    session,
                    &Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true),
                ) == "working";
            if !supplied_path_exists && !session_working {
                return None;
            }
        }
        let path = match cached {
            Some(path) => {
                // The Empryo chat is a mirror only a resolve or an open chat keeps current.
                if transcript_agent == crate::session_chat::SessionChatTranscriptAgent::Empryo {
                    crate::session_chat_empryo_mirror::sync_empryo_transcript_mirror_for_path(
                        &path,
                    );
                }
                // CDXC:Coordinators 2026-11-10 WHY:
                // So is OpenCode's (session_chat_opencode/mirror.rs, written from OpenCode's service on each read). On 11.2.2 nothing read the service for a thread whose TUI plugin was silent, so after its turn ended the mirror still said working, the coordinator's supervisor kept the thread Working and reported "no new output" 8 minutes later instead of its finished turn (GitHub #538, a comment from 2026-11-10). The read is cached and refetched only when OpenCode reports a change.
                // CDXC:Coordinators 2026-12-30 WHY:
                // Callers under coordinator locks and on the supervisor pass use the `_local`
                // methods (`refresh_opencode = false`) so a slow OpenCode history never holds up
                // other coordinators or reports; `coordinator_runtime/opencode_mirrors.rs` keeps
                // those mirror files current in its own background task instead.
                if refresh_opencode
                    && transcript_agent == crate::session_chat::SessionChatTranscriptAgent::OpenCode
                {
                    crate::session_chat_opencode::refresh_for_path(&path);
                }
                Some(path)
            }
            None if refresh_opencode => resolve_session_chat_transcript_path(
                transcript_agent,
                agent_session_id.as_deref(),
                agent_session_path.as_deref(),
            ),
            None => resolve_session_chat_transcript_path_local(
                transcript_agent,
                agent_session_id.as_deref(),
                agent_session_path.as_deref(),
            ),
        };
        self.identity = identity;
        self.negative_resolved_at = if path.is_none() {
            Some(std::time::Instant::now())
        } else {
            None
        };
        self.path = path.clone();
        Some((transcript_agent, path?))
    }
}

struct ReadyDelivery {
    project_id: String,
    session_id: String,
    prompt_id: String,
    /// A message the user already sent, held until the agent takes input: it is put back for as
    /// long as the input box is missing (CDXC:SessionChat 2026-10-11 in session_chat_send_wake.rs).
    startup_send: bool,
    model_selection: Option<crate::session_chat_model_selection::PendingModelSelection>,
    /// Not a send: the head row has waited past [`INPUT_BOX_RELOAD_AFTER_MS`] on a missing input
    /// box, so the agent is reloaded instead (held_reload.rs).
    input_box_reload: bool,
}

#[derive(Clone)]
pub struct SessionChatQueueRuntime {
    paths: GxserverPaths,
    server_id: String,
    sender_factory: SessionChatQueueSenderFactory,
    model_selector: crate::session_chat_model_selection::ModelSelectionSender,
    publisher_factory: SessionChatQueuePublisherFactory,
    notice_reader: SessionChatQueueNoticeReader,
    limit_reader: SessionChatQueueLimitReader,
    composer_reader: SessionChatQueueComposerReader,
    compacting_refresher: SessionChatQueueCompactingRefresher,
    waker: SessionChatQueueWaker,
    stuck_notifier: SessionChatQueueStuckNotifier,
    input_box_reloader: SessionChatQueueInputBoxReloader,
    gates: Arc<Mutex<HashMap<String, SessionQueueGate>>>,
    composer_holds: crate::session_chat_queue_undelivered::SessionChatQueueComposerHolds,
    /// Sessions with a delivery in flight. The claim in
    /// `deliver_session_chat_queued_prompt` is the real guard; this only keeps
    /// the scheduler from stacking tasks for the same session every second
    /// while a slow send (draft handshake, resume picker) is still running.
    delivering: Arc<Mutex<HashSet<String>>>,
}

#[path = "dispatch.rs"]
mod dispatch;

impl SessionChatQueueRuntime {
    pub fn new(
        paths: GxserverPaths,
        server_id: impl Into<String>,
        sender_factory: SessionChatQueueSenderFactory,
        model_selector: crate::session_chat_model_selection::ModelSelectionSender,
        publisher_factory: SessionChatQueuePublisherFactory,
        notice_reader: SessionChatQueueNoticeReader,
        limit_reader: SessionChatQueueLimitReader,
        composer_reader: SessionChatQueueComposerReader,
        compacting_refresher: SessionChatQueueCompactingRefresher,
        waker: SessionChatQueueWaker,
        stuck_notifier: SessionChatQueueStuckNotifier,
        input_box_reloader: SessionChatQueueInputBoxReloader,
    ) -> Self {
        Self {
            paths,
            server_id: server_id.into(),
            sender_factory,
            model_selector,
            publisher_factory,
            notice_reader,
            limit_reader,
            composer_reader,
            compacting_refresher,
            waker,
            stuck_notifier,
            input_box_reloader,
            gates: Arc::new(Mutex::new(HashMap::new())),
            composer_holds: Default::default(),
            delivering: Arc::new(Mutex::new(HashSet::new())),
        }
    }

    pub fn start(&self, mut shutdown_rx: broadcast::Receiver<()>) {
        /*
        Restart recovery is NOT done here: `recover_session_chat_queue_after_restart`
        already runs once at server start and is idempotent. Rows left in
        `sending` become `failed` there and are never re-sent, because the bytes
        may already have reached the agent.
        */
        let runtime = self.clone();
        tokio::spawn(async move {
            let mut interval =
                crate::ticks::steady_interval(Duration::from_secs(SESSION_CHAT_QUEUE_TICK_SECONDS));
            loop {
                tokio::select! {
                    _ = shutdown_rx.recv() => break,
                    _ = interval.tick() => runtime.run_tick().await,
                    _ = SESSION_CHAT_QUEUE_KICKED.notified() => runtime.run_tick().await,
                    _ = crate::session_chat_model_selection::selection_requested() => runtime.run_tick().await,
                }
            }
        });
    }

    async fn run_tick(&self) {
        // The readiness pass reads SQLite and transcripts (an Empryo transcript is rebuilt from
        // its raw log), so it runs on a blocking thread, never on an async worker.
        let runtime = self.clone();
        let Ok(deliveries) =
            tokio::task::spawn_blocking(move || runtime.collect_ready_deliveries()).await
        else {
            return;
        };
        for ready in deliveries {
            let key = session_queue_key(&ready.project_id, &ready.session_id);
            if !self.begin_delivery(&key) {
                continue;
            }
            let runtime = self.clone();
            tokio::spawn(async move {
                runtime.deliver(key, ready).await;
            });
        }
    }

    /// One session's verdict for this tick: deliver its head row, fail it, wake the session, or
    /// hold the row for a reason the row shows once it has waited a minute.
    #[allow(clippy::too_many_arguments)]
    fn assess(
        &self,
        db: &rusqlite::Connection,
        repository: &DomainRepository<'_>,
        project_id: &str,
        session_id: &str,
        key: &str,
        now: DateTime<Utc>,
        generated_at: &str,
    ) -> Assessment {
        let reload = |head: &crate::session_chat_queue::SessionChatQueuedPrompt| {
            Assessment::Deliver(ReadyDelivery {
                project_id: project_id.to_string(),
                session_id: session_id.to_string(),
                prompt_id: head.id.clone(),
                startup_send: head.startup_send,
                model_selection: None,
                input_box_reload: true,
            })
        };
        let hold = |head: &crate::session_chat_queue::SessionChatQueuedPrompt,
                    reason: WaitReason| Assessment::Hold {
            prompt_id: head.id.clone(),
            startup_send: head.startup_send,
            reason,
        };
        if self.is_delivering(key) {
            // A send in flight is the busiest a session ever is.
            self.reset_gate(key);
            return Assessment::Delivering;
        }
        // Deleted: its messages wait as they are until an Undo, or go with it.
        if crate::session_delete::is_deleted(project_id, session_id) {
            self.reset_gate(key);
            return Assessment::Skip;
        }
        // Hold queued messages (including coordinator thread reports) while a Terminal <-> Native
        // switch is cycling the provider so the scheduler never races a duplicate wake against it.
        // The same while Retry starts a slow agent again, or while a Native rewind is in flight.
        if crate::acp::channel::is_switching(project_id, session_id)
            || crate::session_chat_slow_start::retrying(project_id, session_id)
            || crate::session_chat_rewind::rewind_in_flight(project_id, session_id)
        {
            self.reset_gate(key);
            self.restart_wait_clock(key);
            let snapshot = read_session_chat_queue_snapshot_with(db, project_id, session_id);
            return snapshot
                .deliverable_head()
                .map_or(Assessment::Skip, |head| hold(head, WaitReason::Starting));
        }
        let Ok(Some(session)) = repository.get_shared_session(project_id, session_id) else {
            self.reset_gate(key);
            return Assessment::Skip;
        };
        if crate::server::stop_all_agents::held(&session) {
            self.reset_gate(key);
            let snapshot = read_session_chat_queue_snapshot_with(db, project_id, session_id);
            return snapshot
                .deliverable_head()
                .map_or(Assessment::Skip, |head| {
                    hold(head, WaitReason::QuitAllAgents)
                });
        }
        // A GBot chat Ghostex can't watch whose first message waits for the user's Start: what
        // comes after it waits too, and nothing wakes the chat (CDXC:GBots 2026-11-30 in
        // gbots/user_start.rs).
        if crate::gbots::chat_waits_for_user_start(&session) {
            let snapshot = read_session_chat_queue_snapshot_with(db, project_id, session_id);
            if snapshot.first_message.is_some() {
                self.reset_gate(key);
                return snapshot
                    .deliverable_head()
                    .map_or(Assessment::Skip, |head| {
                        hold(head, WaitReason::FirstMessage)
                    });
            }
        }
        /*
        A sleeping or stopped session keeps its queue rather than failing it:
        the rows drain once it is awake again. Writing into a dead provider
        would lose the text with nothing to show for it. A message the user already sent (a
        startup send) wakes it instead (CDXC:SessionChat 2026-10-12 in
        session_chat_send_wake.rs), and so does any other row at the head of a sleeping
        session's queue, which becomes a startup send first (CDXC:SessionChat 2026-10-29 in
        session_chat_send_wake.rs); a closed session's rows keep waiting.
        */
        let lifecycle = session_text(&session, "lifecycleState");
        if lifecycle.as_deref() != Some("running") {
            self.reset_gate(key);
            let snapshot = read_session_chat_queue_snapshot_with(db, project_id, session_id);
            let head = snapshot.deliverable_head();
            if crate::session_chat_queue_hold::held(project_id, session_id) {
                return head.map_or(Assessment::Skip, |head| {
                    hold(head, asleep_wait_reason(Some(&session)))
                });
            }
            // A sleeping chat bound to a removed account with no usable saved replacement cannot
            // wake until the user clicks "Use this computer's login" or switches accounts. Hold
            // waiting messages cleanly instead of failing wake attempts.
            if lifecycle.as_deref() == Some("sleeping")
                && head.is_some()
                && crate::accounts::removed_account::blocks_without_replacement(
                    repository, &session,
                )
            {
                let stays = crate::accounts::removed_account::waits_with(repository, &session)
                    .unwrap_or_default();
                return head.map_or(Assessment::Skip, |head| {
                    hold(head, WaitReason::removed(stays))
                });
            }
            return match not_running_head(lifecycle.as_deref(), head) {
                NotRunningHead::CheckWake(id) => {
                    if self.composer_holds.wake_check_due(key, id, now) {
                        (self.waker)(project_id, session_id, id);
                    }
                    head.map_or(Assessment::Skip, |head| {
                        hold(head, asleep_wait_reason(Some(&session)))
                    })
                }
                NotRunningHead::HoldAndWake(id) => Assessment::HoldAndWake(id.to_string()),
                NotRunningHead::Wait => head.map_or(Assessment::Skip, |head| {
                    crate::session_chat_send_failure::note_held_on_closed_session(
                        project_id, session_id, &head.id,
                    );
                    hold(head, WaitReason::Closed)
                }),
            };
        }
        // CDXC:SessionChat 2026-09-05 DECISION:
        // User: model changes run during a turn whenever the CLI accepts them; only actual delivery failure keeps them pending.
        // Prompt activity, transcript and stability gates below do not apply to model selection. The serialized driver checks a fresh terminal screen.
        // A Codex pick waits for Codex's turn to end (CDXC:SessionChat 2026-11-18 at `codex_turn_running` in session_chat_codex_picker.rs).
        let snapshot = read_session_chat_queue_snapshot_with(db, project_id, session_id);
        // CDXC:SessionChat 2026-12-01 WHY: a new chat switched from Claude Code to Antigravity kept
        // its model pick for Antigravity while Antigravity's host failed to open ("Authentication
        // required"). The pick retried "The Native host is not connected yet." every 5 seconds for
        // twelve hours, and the message behind it said "Waiting for the model change" the whole
        // time: this branch held it before the Native gate below, so nothing restarted the host
        // and, once a gxserver restart had dropped the host's failed start, no sign-in card came
        // back. A model pick for a Native chat without a host is not tried; a message behind it
        // goes to the Native gate (which starts the host, or shows the sign-in or couldn't-start
        // card and its wait reason), and the pick applies first once the host is up.
        let pick_waits_for_host = snapshot
            .pending_model_selection
            .as_ref()
            .filter(|selection| selection.state != "failed")
            .is_some_and(|selection| {
                crate::session_chat_model_selection::waits_for_native_host(
                    project_id, session_id, &session, selection,
                )
            });
        if pick_waits_for_host && snapshot.deliverable_head().is_none() {
            self.reset_gate(key);
            return Assessment::Skip;
        }
        // A failed selection holds nothing (CDXC:SessionChat 2026-12-15 in
        // session_chat_model_selection_alert.rs): waiting prompts go through the message gates
        // below on the model the agent runs now. While one waits, the screen-read backoff still
        // checks for a late Codex confirmation without typing anything, which clears the red dot.
        let observe_failed =
            |selection: &crate::session_chat_model_selection::PendingModelSelection| {
                snapshot.deliverable_head().is_some()
                    && selection.can_confirm_from_codex(&session)
                    && !crate::session_chat_model_selection::agent_turn_running(
                        &session,
                        generated_at,
                    )
                    && self
                        .composer_holds
                        .failed_pick_read_due(key, &selection.id, now)
            };
        if let Some(selection) = snapshot
            .pending_model_selection
            .as_ref()
            .filter(|_| !pick_waits_for_host)
            .filter(|selection| selection.state != "failed" || observe_failed(selection))
        {
            let head = snapshot.deliverable_head();
            let deliver_selection = || {
                Assessment::Deliver(ReadyDelivery {
                    project_id: project_id.to_string(),
                    session_id: session_id.to_string(),
                    prompt_id: String::new(),
                    startup_send: false,
                    model_selection: Some(selection.clone()),
                    input_box_reload: false,
                })
            };
            if selection.state == "failed" {
                return deliver_selection();
            }
            // CDXC:SessionChat 2026-11-18 WHY: GitHub #666 review of 0c9d9f2c9: Codex hides its
            // working row while its answer streams, so a pick retried then went in mid-turn and
            // the message behind it into the running turn. While the session's activity says Codex
            // is in a turn, its pick is held without a try; the screen's working row stays the
            // backstop when the activity is wrong (`codex_turn_running` in
            // session_chat_codex_picker.rs). An agent confirmed gone is not held: the pick's own
            // try meets its missing input box, as the message gate below lets such a row through.
            let agent_working =
                crate::session_chat_model_selection::agent_turn_running(&session, generated_at);
            if agent_working
                && matches!(
                    crate::session_chat_composer::session_chat_composer_agent_id(&session)
                        .as_deref(),
                    // Command Code refuses slash commands while it works (GitHub #1749).
                    Some("codex" | "command-code")
                )
                && !crate::session_chat_start_failure::agent_gone_confirmed(project_id, session_id)
            {
                crate::session_chat_model_selection::saw_agent_working(&selection.id);
                if selection.failing_since > 0 {
                    crate::session_chat_model_selection::reset_failing_since(
                        db,
                        project_id,
                        session_id,
                        &selection.id,
                    );
                }
                return head.map_or(Assessment::Skip, |head| hold(head, WaitReason::ModelChange));
            }
            // A busy pick's longer wait (session_chat_model_selection.rs `busy_retry`) ends once a
            // message waits behind it: the message waits at most about 7.5 s for the next try, or
            // about 90 s for a queued chat message once the pick has been busy for 30 minutes, and a
            // pick that met Codex's running turn is tried once more when the session stops working
            // (`busy_wait_ends_early`). Never sleep past the 30-second failure limit.
            let now_ms = now.timestamp_millis();
            let deadline_reached = crate::session_chat_model_selection::failure_deadline_reached(
                selection.failing_since,
                now_ms,
            );
            let wait_ms = selection.retry_at - now_ms;
            if !deadline_reached
                && wait_ms > 0
                && !crate::session_chat_model_selection::busy_wait_ends_early(
                    &selection.id,
                    &snapshot,
                    wait_ms,
                    agent_working,
                )
            {
                return head.map_or(Assessment::Skip, |head| hold(head, WaitReason::ModelChange));
            }
            return deliver_selection();
        }
        // CDXC:SessionChat 2026-09-09 SEE-ALSO:
        // sendSessionChatMessage accepts new-chat sends before the provider exists. Probe startup independently of activity and require positive input-box evidence before the first delivery.
        let Some(head) = snapshot.deliverable_head() else {
            self.reset_gate(key);
            return Assessment::Skip;
        };
        // CDXC:AgentMessaging 2027-01-02 WHY: a message held only for a moment (a startup send, the
        // 2026-11-13 DECISION below) stood behind a row queued for the next stop, so it waited for the
        // whole turn after all. While the turn runs the front is the first one that may go into it.
        let acp_channel_live = crate::acp::channel::live(project_id, session_id, "send").is_some();
        let head = if head.startup_send {
            head
        } else {
            snapshot
                .mid_turn_head()
                .filter(|_| self.lead_turn_runs(key, &session, generated_at, acp_channel_live))
                .unwrap_or(head)
        };
        let stale_checked = match self.stale_report(db, repository, key, head, now, generated_at) {
            StaleReportCheck::Stale(reason) => {
                return Assessment::DropStale {
                    prompt_id: head.id.clone(),
                    reason,
                };
            }
            StaleReportCheck::CheckedStillHolds => true,
            StaleReportCheck::NotDue => false,
        };
        let deliver = |head: &crate::session_chat_queue::SessionChatQueuedPrompt| {
            if !stale_checked {
                if let Some(reason) =
                    self.stale_stall_report_at_delivery(db, repository, head, generated_at)
                {
                    return Assessment::DropStale {
                        prompt_id: head.id.clone(),
                        reason,
                    };
                }
            }
            Assessment::Deliver(ReadyDelivery {
                project_id: project_id.to_string(),
                session_id: session_id.to_string(),
                prompt_id: head.id.clone(),
                startup_send: head.startup_send,
                model_selection: None,
                input_box_reload: false,
            })
        };
        // CDXC:SessionChat 2026-09-25 WHY:
        // A send held for a session that was asleep or still starting (session_chat_send_wake.rs) waits exactly like a new chat's first message: nobody may be viewing the session, so the scheduler refreshes the screen itself and delivers the moment the input box appears. Waiting for the cached reading made a woken session take 40 seconds.
        let draft = crate::agents::session_is_draft(&session);
        let composer_agent = crate::session_chat_composer::session_chat_composer_agent_id(&session);
        let composer = (self.composer_reader)(project_id, session_id);
        // A draft whose Run on row picked a box has no input box to wait for: delivering its
        // first queued prompt starts the box (agents/draft_run_location.rs).
        let pending_box = crate::agentbox::pending_session_agentbox(&session).is_some();
        let awaiting_startup = (draft || head.startup_send) && !pending_box;
        let acp_mid_turn_ready =
            crate::acp::channel::live(project_id, session_id, "mid_turn_send").is_some();
        let acp_session = crate::acp::session_is_acp(&session) || acp_channel_live;
        // A pick waiting for the host keeps the row here even if the host connected a moment ago:
        // the next pass applies the pick before the message.
        if acp_session && (!acp_channel_live || pick_waits_for_host) {
            self.reset_gate(key);
            // Wake/heal both startup sends and regular sends when a Native host died back to the
            // shell so a crashed `acp-host` recovers automatically instead of holding forever.
            if self.composer_holds.wake_check_due(key, &head.id, now) {
                (self.waker)(project_id, session_id, &head.id);
            }
            let reason = if crate::session_approval::session_awaits_answer(&session)
                || crate::session_approval::session_awaits_approval(&session, generated_at)
            {
                WaitReason::Answer
            } else if presentation_activity(&session, generated_at) == "working"
                || self.transcript_lifecycle_is_working(key, &session)
            {
                WaitReason::Working
            } else if let Some(failed) = crate::acp::startup_error::get(project_id, session_id) {
                // GitHub #782: a Native host that reported why it could not start is not
                // "starting": the row says so until the wake above restarts it or fails the row.
                if failed.is_auth {
                    WaitReason::MissingLogin
                } else {
                    WaitReason::StartFailed
                }
            } else if crate::acp::agent_updating::updating(project_id, session_id).is_some() {
                // GitHub #1648: the host waits for the agent's own update to end and starts it
                // again (acp/agent_updating.rs).
                WaitReason::AgentUpdating
            } else {
                WaitReason::Starting
            };
            return hold(head, reason);
        }
        // A Pi or OMP whose chat channel is open takes the message through its own API, so its
        // input box need not be read off the screen (CDXC:PiChatChannel 2026-11-05).
        let channel_ready = acp_channel_live
            || (matches!(composer_agent.as_deref(), Some("pi" | "omp"))
                && crate::pi_chat_channel::live(project_id, session_id)
                    .is_some_and(|channel| channel.supports("send")));
        // DeepSeek Harness's plugin takes a message while a turn runs too (dsh-tui queues it).
        let channel_ready = channel_ready
            || (composer_agent.as_deref() == Some("dsh")
                && crate::dsh_chat_channel::live(project_id, session_id, "send").is_some());
        // Hermes 0.22's gateway says whether a typed message would start a turn, instead of its
        // input box on screen; Hermes 0.21 keeps the screen (CDXC:HermesGateway 2026-11-05 in
        // hermes_gateway.rs).
        let hermes_gate = (!acp_session && composer_agent.as_deref() == Some("hermes-agent"))
            .then(|| crate::hermes_gateway::typed_message_gate(&session))
            .flatten();
        match hermes_gate {
            Some(crate::hermes_gateway::TypedMessageGate::Busy) => {
                self.reset_gate(key);
                return hold(head, WaitReason::Working);
            }
            Some(crate::hermes_gateway::TypedMessageGate::WaitingOnUser) => {
                self.reset_gate(key);
                return hold(head, WaitReason::Answer);
            }
            _ => {}
        }
        let channel_ready =
            channel_ready || hermes_gate == Some(crate::hermes_gateway::TypedMessageGate::Ready);
        let composer_ready = channel_ready
            || composer.state == crate::session_chat_composer::SessionChatComposerState::Ready;
        // CDXC:SessionChat 2026-11-07 WHY: GitHub #479: a message sent while Claude waited on its
        // question climbed the input-box ladder for twenty minutes (a Ctrl+L and a resize every
        // half minute, then "the agent's input box hasn't been on screen" quoting the task list
        // under the question), though the box only comes back once the question is answered. The
        // row waits for the answer instead; the screen is still read on the startup backoff, which
        // asks for no repaint while the question shows, so the row leaves once it is answered.
        if !composer_ready && composer.waits_on_question() {
            self.reset_gate(key);
            if self.composer_holds.screen_read_due(key, &head.id, now) {
                (self.compacting_refresher)(project_id, session_id, composer_agent.as_deref());
            }
            return hold(head, WaitReason::Answer);
        }
        // A "running" row whose daemon died before its agent took the message is woken too.
        if awaiting_startup
            && !composer_ready
            && self.composer_holds.wake_check_due(key, &head.id, now)
        {
            (self.waker)(project_id, session_id, &head.id);
        }
        // CDXC:SessionChat 2026-11-11 WHY: an agent killed at its approval leaves the session in attention for good (no hook ends it; seen live on a throwaway server, the two queued rows still held a minute later). Nothing on screen can take the row's Return as an answer once the agent is confirmed gone, so the row goes to the send path, which restarts the agent first (`restart_exited_agent_before_send` in send_heal.rs).
        let agent_gone =
            crate::session_chat_start_failure::agent_gone_confirmed(project_id, session_id);
        // Nothing goes into a full account, Stop always wins, and a wait a restart paused asks first
        // (accounts/limit_hold.rs). Ahead of the input-box ladder, whose last resort would send the
        // row anyway.
        if let Some(waits_for) = (self.limit_reader)(&session, &head.text) {
            self.reset_gate(key);
            return hold(head, WaitReason::AtLimit(waits_for));
        }
        // A panel the send closes itself (Claude's rating survey, an Escape-safe offer) holds a
        // startup send no longer than an ordinary row: it goes on to the gates below, and out as
        // soon as the input box is back (mid-turn too, GitHub #591 below).
        if awaiting_startup
            && crate::session_chat_composer::has_session_chat_composer_signature(
                composer_agent.as_deref(),
            )
            && !composer_ready
            && !composer.should_dismiss()
        {
            self.reset_gate(key);
            // The screen is read again on the startup send's backoff (every 2 s, then less
            // often), not every tick, so an agent that takes minutes to come up is not
            // captured once a second the whole time.
            if self.composer_holds.screen_read_due(key, &head.id, now) {
                (self.compacting_refresher)(project_id, session_id, composer_agent.as_deref());
            }
            if let Some(reason) =
                (self.notice_reader)(project_id, session_id).and_then(|n| startup_notice_wait(&n))
            {
                return hold(head, reason);
            }
            // No input box comes back to a shell, so this is not the input-box ladder's: the wake
            // check above restarts the agent as soon as it may, and until then its card does.
            if agent_gone {
                let spent = automatic_restart_spent(project_id, session_id);
                return hold(
                    head,
                    if spent {
                        WaitReason::AgentExited
                    } else {
                        WaitReason::Starting
                    },
                );
            }
            if draft
                || composer.screen_tail.is_empty()
                || crate::session_chat_send_wake::screen_shows_agent_starting(&composer.screen_tail)
            {
                return hold(head, WaitReason::Starting);
            }
            // An agent that is up but whose input box cannot be read: the input-box ladder. Its
            // last resort needs every other signal to say idle, since this branch runs before
            // the activity and transcript gates.
            let waited = self.hold_for_input_box(project_id, session_id, &head.id, &composer, now);
            if waited >= INPUT_BOX_RELOAD_AFTER_MS
                && self.idle_by_every_signal(key, &session, generated_at)
                && self.claim_input_box_reload(key, &head.id, now)
            {
                return reload(head);
            }
            if waited >= INPUT_BOX_LAST_RESORT_AFTER_MS
                && !self.composer_holds.waiting(key, &head.id, now)
                && self.idle_by_every_signal(key, &session, generated_at)
            {
                self.log_last_resort(project_id, session_id, &head.id, &composer);
                return deliver(head);
            }
            return hold(head, WaitReason::InputBox(InputBoxStep::after(waited)));
        }
        /*
        A compacting marker is written by the same whole zmx screen capture
        that feeds chat's progress card. Refresh only this marked state so
        a queued prompt can leave as soon as compaction disappears even if
        every client has disconnected. Failed/capped captures do not clear
        the marker, so uncertainty always holds the prompt safely.
        */
        if crate::session_chat_compacting::session_chat_compacting_detected_at(&session).is_some() {
            let agent = session_chat_agent_for_session(&session);
            (self.compacting_refresher)(project_id, session_id, agent.as_deref());
            self.reset_gate(key);
            return hold(head, WaitReason::Compacting);
        }
        /*
        "working" is obvious. "attention" is the load-bearing one: the agent
        is sitting on a permission/approval prompt, and a prompt delivered
        now becomes the ANSWER to it.

        CDXC:SessionChat 2026-09-04 DECISION:
        User: Claude's Stop now rings attention like Codex's, and queued
        prompts must keep draining unattended. The one attention the queue
        may deliver into is the finished turn a hook's Stop entered
        (`attentionSource: turnComplete`) with no question or approval card
        standing; that is exactly the "next stop" this clock waits for.
        Every other attention still holds the row.
        */
        if account_recovery_waiting(&session) {
            self.reset_gate(key);
            let recovery = &session["runtimeSettings"]["accountRecovery"];
            return hold(
                head,
                if let Some(stays) =
                    crate::accounts::removed_account::waits_with(repository, &session)
                {
                    WaitReason::removed(stays)
                } else if crate::accounts::limit_hold::waits_at_limit(&session) {
                    WaitReason::AtLimit(crate::accounts::limit_hold::RowWaitsFor::Account)
                } else if recovery["trigger"].as_str() == Some("loginExpired")
                    && recovery["status"].as_str() != Some("retrying")
                {
                    WaitReason::MissingLogin
                } else {
                    WaitReason::AccountRecovery
                },
            );
        }
        // Hermes's gateway already said it is idle with nothing waiting on the user, which is what
        // this hook-fed activity stands for (CDXC:HermesGateway 2026-11-05 in hermes_gateway.rs).
        let gateway_idle = hermes_gate == Some(crate::hermes_gateway::TypedMessageGate::Ready);
        let question_waits = crate::session_approval::session_awaits_answer(&session)
            && !question_card_left_standing(&session, &composer);
        // GitHub #1535: hold both queued rows and startup sends (thread reports, notes, chat
        // sends) while a permission approval waits on the user, including after opening the chat
        // acknowledged attention to idle or while a screen-only approval shows.
        let approval_waits =
            crate::session_approval::session_awaits_approval(&session, generated_at);
        let prompt_waits = question_waits || approval_waits;
        let startup_composer_ready = awaiting_startup && composer_ready;
        /*
        CDXC:SessionChat 2026-11-13 DECISION:
        GitHub #591 (Q2789, "fix-scheduler"): a normal message Ghostex had to hold for a moment (a
        startup send: Enter in the chat, form or page answers with "wait for turn end" off,
        `ghostex agents send`, a thread's report) waited here for a busy agent's whole turn to end,
        and every later normal send lined up behind it ("An earlier message is waiting for the agent
        to start."); a coordinator got its answers and reports minutes late. Such a row was never
        deferred on purpose, so a working agent whose input box is up takes it now, as a direct send
        would. It still goes through every gate below (notices, the input box, retry backoff) and the
        guarded sender's fresh read. A question or approval still holds it, and an ordinary row
        (Tab, `--queue`, answers with the setting on) still waits for the turn to end: the
        2026-09-04 "one attention" rule above is narrowed to rows queued on purpose.
        */
        // CDXC:SessionChat 2026-12-24 WHY: a chat counts as working everywhere while its subagents run (the 2026-09-28 DECISION in presentation/session_attributes.rs), and this gate read that status, so a row for the next stop also waited through every stop the lead made meanwhile. A coordinator that always has background agents held eight of the user's answers for up to four hours under "Delivers when the current reply ends.", though its replies had ended many times. Only the queue looks at the lead's own turn; the status stays as decided.
        let background_only = !prompt_waits && only_background_work_runs(&session, generated_at);
        let working = !prompt_waits
            && !background_only
            && presentation_activity(&session, generated_at) == "working";
        if !gateway_idle
            && !agent_gone
            // A row a restart cut off reads the transcript before it goes (`deliver_once`), which
            // may not have a message the agent still holds for the end of its turn.
            && !(working
                && startup_composer_ready
                && !head.after_restart
                && (!acp_session || acp_mid_turn_ready))
            && !background_only
            && (prompt_waits || !session_chat_queue_activity_is_deliverable(&session, generated_at))
        {
            self.reset_gate(key);
            if approval_waits
                && !acp_session
                && self.composer_holds.screen_read_due(key, &head.id, now)
            {
                (self.compacting_refresher)(project_id, session_id, composer_agent.as_deref());
            }
            // CDXC:SessionChat 2026-12-15 WHY: GitHub #1629: a signed-out Claude ends the turn with
            // "Not logged in · Please run /login" and rings attention, so a message sent next said
            // "Needs your answer" though no question was asked; it waits for the sign-in.
            let sign_in = (!prompt_waits)
                .then(|| (self.notice_reader)(project_id, session_id))
                .flatten()
                .filter(|notice| notice.sign_in_error())
                .and_then(|notice| sign_in_wait(repository, &session, &notice));
            let reason = if working {
                WaitReason::Working
            } else {
                sign_in.unwrap_or(WaitReason::Answer)
            };
            return hold(head, reason);
        }
        // CDXC:SessionChat 2026-09-26 WHY:
        // An agent that died mid-turn leaves its transcript ending in a tool result with no reply, which reads as Working forever. A freshly started CLI showing an empty input box cannot be mid-turn, so a startup send trusts the screen over that dead turn; checking the transcript here left a woken session's "continue" queued indefinitely.
        // For a live Native (`acp-host`) channel, the host owns the subprocess directly and reports
        // live turn activity, so an older interrupted turn on disk must not block queued rows.
        if !startup_composer_ready
            && !acp_channel_live
            && self.transcript_lifecycle_is_working(key, &session)
        {
            self.reset_gate(key);
            return hold(head, WaitReason::Working);
        }
        if !startup_composer_ready
            && !self.stability_window_elapsed(key, now, agent_idle_since(&session))
        {
            return hold(head, WaitReason::Settling);
        }
        if self.composer_holds.waiting(key, &head.id, now) {
            let reason = if self.gates.lock().is_ok_and(|gates| {
                gates.get(key).and_then(|gate| gate.terminal_draft.as_ref()) == Some(&head.id)
            }) {
                WaitReason::TerminalDraft
            } else if acp_session {
                if prompt_waits {
                    WaitReason::Answer
                } else if working {
                    WaitReason::Working
                } else {
                    WaitReason::Starting
                }
            } else {
                WaitReason::Retrying
            };
            return hold(head, reason);
        }
        /*
        A trust dialog, a first-run setup screen, an update modal, a usage
        limit waiting on a keypress, an expired login, the agent process
        gone, a delivery the watchdog could not prove: in every one of
        those the terminal does not pass a prompt to the model, and several
        of them consume it as the answer to what is on screen. Hold the row
        with the notice title as its reason so the stall is VISIBLE and
        retryable — a queue that silently waits forever is the failure mode
        of this rule, not its goal.

        Gating on severity was the original bug: the catalog rates a trust
        prompt `Warning` and onboarding `Info` precisely because the user
        is one keypress from continuing, which says nothing about whether a
        prompt sent meanwhile survives.
        */
        let notice = (self.notice_reader)(project_id, session_id);
        // An agent that exited again while its automatic restart is spent: the row waits behind the
        // card's Restart, and goes to the send path's own restart once the window has passed.
        if (agent_gone || notice.as_ref().is_some_and(|notice| notice.exited_again()))
            && automatic_restart_spent(project_id, session_id)
        {
            self.reset_gate(key);
            if self.composer_holds.screen_read_due(key, &head.id, now) {
                (self.compacting_refresher)(project_id, session_id, composer_agent.as_deref());
            }
            return hold(head, WaitReason::AgentExited);
        }
        if let Some(notice) = notice {
            if notice.account_removed_blocking() {
                self.reset_gate(key);
                return hold(
                    head,
                    WaitReason::removed(notice.removed_account_stays.clone()),
                );
            }
            if let Some(reason) = sign_in_wait(repository, &session, &notice) {
                self.reset_gate(key);
                return hold(head, reason);
            }
            // An agent that could not start on an account without a saved login: the row waits
            // behind the card and goes out once the user's fix starts the agent (CDXC:SessionChat
            // 2026-10-14 in session_chat_agent_restart.rs).
            // A chat waiting on its sign-in card (session_chat_agent_sign_in.rs) the same way: a
            // Terminal-based Claude Code on its first-run screens before the login.
            if notice.missing_login() || (notice.sign_in.is_some() && notice.blocks_input()) {
                self.reset_gate(key);
                return hold(head, WaitReason::MissingLogin);
            }
            // An agent whose start command ended before it came up: the row waits behind the
            // card the same way (CDXC:SessionChat 2026-10-16 in session_chat_start_failure.rs).
            if notice.start_failed() {
                self.reset_gate(key);
                return hold(head, WaitReason::StartFailed);
            }
            // CDXC:SessionChat 2026-10-09 WHY: an exited agent is restarted by the send itself and the row waits for it (the 2026-10-09 DECISION in send_heal.rs), so the row is delivered instead of failed with "no longer running".
            if notice.kind == crate::session_chat_notice::SESSION_CHAT_NOTICE_AGENT_EXITED {
                return deliver(head);
            }
            // CDXC:SessionChat 2026-10-31 WHY: a delivery verdict is about an earlier message, not this
            // one. "Your message might not have reached the agent" (a guess from a quiet transcript)
            // failed the next rows under its own title, without trying them, so they said nothing of
            // what happened to them; reproduced on 2026-10-31 with a frozen Claude. The row goes to
            // the send path, whose fresh read and recovery decide.
            if notice_fails_a_row(&notice) && !escape_closes_claude_panel(&composer, &notice) {
                // CDXC:SessionChat 2026-10-29 WHY: a cached notice never fails a row on its own. In the isolated repro, Claude's "Read outside the working directories" dialog was closed with Escape, the hooks said idle at once, and the cached screen still named the dialog, so the queued message was failed with the closed dialog's title. The screen is read fresh first and the row fails only if the notice is still there after that read.
                if !self.notice_confirmed(key, &head.id, &notice.title, now) {
                    (self.compacting_refresher)(project_id, session_id, composer_agent.as_deref());
                    return hold(head, WaitReason::Settling);
                }
                return Assessment::Fail {
                    prompt_id: head.id.clone(),
                    reason: notice_failure_reason(&notice),
                };
            }
        }
        /*
        CDXC:SessionChat 2026-08-26:
        No input box on screen ⇒ HOLD, and deliberately not the `blocked`
        treatment above. A blocking notice is a state only the user can
        leave — a trust dialog waits forever for a keypress — so failing the
        row makes the stall visible and retryable. A missing composer is the
        opposite: it is what a CLI looks like while it BOOTS, and it clears
        on its own within seconds. Burning the head row for that would fail
        every queued prompt on a session that was merely restarted, which is
        precisely the moment a queue exists to cover.

        Grok requires positive readiness; unmeasured agents retain their
        existing Unknown behavior.

        CDXC:SessionChat 2026-10-29 DECISION:
        User: "i came back to my pc all these were paused and waiting since yesterday.... and as soon as i switched to terminal on your session then things started flowing. this is crazy bad. please fix this." The coordinator (S90:P3lv0:G1pif) sat idle from 02:14 to 10:09 UTC with page answers, a message and thread reports queued. The head row was an ordinary queued row, and this gate read only the cached screen verdict, which (by everything logged) said Claude's input box was unreadable (Claude repaints only cells it thinks changed, so a frame damaged by a grid resize stays damaged on an idle Claude). Only a held startup send got a fresh look and the redraw (held_redraw.rs); no capture, redraw or write reached the session for eight hours, until the terminal view's resize repainted Claude.
        Asked "Should a queued message show in the chat why it is still waiting?" (Q752), the user answered "show reason" and added "and please self heal better...... this should never happen again". So a row this gate holds climbs a ladder, every step logged in session-chat-send-failures.jsonl (thresholds and reasons in wait_reason.rs): a cached verdict never holds a row on its own (the first tick it would, the screen is read fresh, then every 2 s easing to 15 s); at 20 s Claude gets a Ctrl+L (`sessionChatQueueRedrewClaude`, once a minute); at 45 s any agent gets a one-row resize and back, which is what the terminal view did (`sessionChatQueueResizedForRepaint`, every two minutes, repaint_nudge.rs); at a minute the row says why it waits and is logged (`sessionChatQueueHeldForInputBox`); at three minutes it goes to the send path anyway (`sessionChatQueueLastResort`), whose own fresh capture, repaint and dialog and question guards decide, and which marks it Not sent with the reason and Retry after two more minutes of finding no box. A startup send keeps waiting instead of Not sent (the 2026-10-11 DECISION in session_chat_send_wake.rs). Every reason a row waits for is shown on it after a minute (since 2026-12-28 a slow start is the exception, after 15 seconds: the DECISION in session_chat_slow_start.rs), and a watchdog hands a row held five minutes by a gate that should have let it go, on a session idle by every signal, to the same last resort (`sessionChatQueueWatchdog`).
        */
        // A gone agent's shell is no input box that will ever come back on its own: the send path
        // restarts the agent and waits for its box (the 2026-11-11 WHY above).
        if !pending_box
            && !channel_ready
            && !agent_gone
            && composer.blocks_message_for(composer_agent.as_deref())
            && !composer.should_dismiss()
        {
            self.reset_gate(key);
            let waited = self.hold_for_input_box(project_id, session_id, &head.id, &composer, now);
            // A fresh look on the startup send's backoff; the refresher also asks an idle agent
            // whose box stays unreadable to repaint (held_redraw.rs, repaint_nudge.rs).
            if self.composer_holds.screen_read_due(key, &head.id, now) {
                (self.compacting_refresher)(project_id, session_id, composer_agent.as_deref());
            }
            // Every gate above has passed, so the agent is idle by every other signal, except
            // that its subagents may still run, which a reload would end.
            if waited >= INPUT_BOX_RELOAD_AFTER_MS
                && !background_only
                && self.claim_input_box_reload(key, &head.id, now)
            {
                return reload(head);
            }
            if waited >= INPUT_BOX_LAST_RESORT_AFTER_MS {
                self.log_last_resort(project_id, session_id, &head.id, &composer);
                return deliver(head);
            }
            return hold(head, WaitReason::InputBox(InputBoxStep::after(waited)));
        }
        deliver(head)
    }

    /// Whether the agent is in a turn of its own, which a row for the next stop waits out. Running
    /// background work alone is none (the 2026-12-24 WHY in `assess`).
    fn lead_turn_runs(
        &self,
        key: &str,
        session: &Value,
        generated_at: &str,
        acp_channel_live: bool,
    ) -> bool {
        // Match the delivery gate. A live Native host can be idle after an approval
        // even while the last transcript row still looks like a running turn.
        !only_background_work_runs(session, generated_at)
            && (presentation_activity(session, generated_at) == "working"
                || (!acp_channel_live && self.transcript_lifecycle_is_working(key, session)))
    }

    /// The transcript read happens outside the `gates` lock, which deliveries also take.
    /// CDXC:SessionChat 2026-11-11 WHY: an agent killed mid-turn leaves a transcript that reads Working for good (a tool result with no reply), so after #551 settled its activity idle the queue still held every row behind the dead turn. Once the detection funnel confirms the agent gone (session_chat_start_failure.rs), its transcript says nothing about what runs now: the row goes to the send path, which restarts the agent on its own conversation and holds the message for its input box (`restart_exited_agent_before_send` in send_heal.rs).
    fn transcript_lifecycle_is_working(&self, key: &str, session: &Value) -> bool {
        if let (Some(project_id), Some(session_id)) = (
            session_text(session, "projectId"),
            session_text(session, "sessionId"),
        ) {
            if crate::session_chat_start_failure::agent_gone_confirmed(&project_id, &session_id) {
                return false;
            }
        }
        let mut transcript = {
            let Ok(mut gates) = self.gates.lock() else {
                return true;
            };
            std::mem::take(&mut gates.entry(key.to_string()).or_default().transcript)
        };
        let working = transcript.is_working(session);
        if let Ok(mut gates) = self.gates.lock() {
            gates.entry(key.to_string()).or_default().transcript = transcript;
        }
        working
    }

    /// The window starts when the agent's own activity record last changed to stopped
    /// (`idle_since`) when there is one, else on this first tick to see it stopped.
    /// CDXC:SessionChat 2026-12-24 WHY: the agent's record says stopped for a few milliseconds after it took a row, and that old stamp let the next row straight into the turn the first one had just started: in a new chat, the first of two messages queued with Tab left the queue at once in 7 of 10 tries.
    fn stability_window_elapsed(
        &self,
        key: &str,
        now: DateTime<Utc>,
        idle_since: Option<DateTime<Utc>>,
    ) -> bool {
        let Ok(mut gates) = self.gates.lock() else {
            return false;
        };
        let gate = gates.entry(key.to_string()).or_default();
        let delivered_at = gate.delivered_at;
        let since = *gate.stopped_since.get_or_insert_with(|| {
            idle_since
                .filter(|since| *since <= now)
                .unwrap_or(now)
                .max(delivered_at.unwrap_or_default())
        });
        now.signed_duration_since(since).num_milliseconds() >= SESSION_CHAT_QUEUE_STABILITY_MS
    }

    /// The head row waits anew: its agent is being started again.
    fn restart_wait_clock(&self, key: &str) {
        if let Ok(mut gates) = self.gates.lock() {
            if let Some(gate) = gates.get_mut(key) {
                gate.head_wait = None;
            }
        }
    }

    fn reset_gate(&self, key: &str) {
        if let Ok(mut gates) = self.gates.lock() {
            if let Some(gate) = gates.get_mut(key) {
                gate.stopped_since = None;
            }
        }
    }

    /// Records that the head row waits on a missing input box, and logs it once with the reason
    /// and the screen when it has waited a minute, so a stuck row says what it waits for.
    /// Answers how long it has waited on the box.
    fn hold_for_input_box(
        &self,
        project_id: &str,
        session_id: &str,
        prompt_id: &str,
        composer: &crate::session_chat_composer::SessionChatComposerReadiness,
        now: DateTime<Utc>,
    ) -> i64 {
        let (waited, due) = self
            .gates
            .lock()
            .map(|mut gates| {
                let gate = gates
                    .entry(session_queue_key(project_id, session_id))
                    .or_default();
                input_box_hold_log_due(&mut gate.input_box_hold, prompt_id, now)
            })
            .unwrap_or((0, false));
        if due {
            crate::session_chat_send_diagnostics::record_send_recovery_from_worker(
                "sessionChatQueueHeldForInputBox",
                project_id,
                session_id,
                composer
                    .reason
                    .as_deref()
                    .unwrap_or("The agent's input box could not be read."),
                &composer.screen_tail,
            );
        }
        waited
    }

    /// Why the head row, a "not moving" or "idle" thread report that has waited past
    /// [`STALE_REPORT_CHECK_AFTER_MS`], no longer holds for its thread, checked at most every
    /// [`STALE_REPORT_CHECK_EVERY_MS`] (CDXC:Coordinators 2026-11-08 in
    /// coordinators/stale_report.rs). Blocking: it may read the thread's transcript.
    fn stale_report(
        &self,
        db: &rusqlite::Connection,
        repository: &DomainRepository<'_>,
        key: &str,
        head: &crate::session_chat_queue::SessionChatQueuedPrompt,
        now: DateTime<Utc>,
        generated_at: &str,
    ) -> StaleReportCheck {
        let Ok(created) = chrono::DateTime::parse_from_rfc3339(&head.created_at) else {
            return StaleReportCheck::NotDue;
        };
        if now.signed_duration_since(created).num_milliseconds() < STALE_REPORT_CHECK_AFTER_MS {
            return StaleReportCheck::NotDue;
        }
        let due = self.gates.lock().ok().is_some_and(|mut gates| {
            let check = &mut gates.entry(key.to_string()).or_default().stale_report_check;
            let due = check
                .as_ref()
                .is_none_or(|(prompt_id, next)| prompt_id != &head.id || now >= *next);
            if due {
                *check = Some((
                    head.id.clone(),
                    now + chrono::Duration::milliseconds(STALE_REPORT_CHECK_EVERY_MS),
                ));
            }
            due
        });
        if !due {
            return StaleReportCheck::NotDue;
        }
        let Some(report) = crate::coordinators::parse_quiet_report(&head.text) else {
            return StaleReportCheck::CheckedStillHolds;
        };
        match self.quiet_report_stale_reason(db, repository, head, &report, generated_at) {
            Some(reason) => StaleReportCheck::Stale(reason),
            None => StaleReportCheck::CheckedStillHolds,
        }
    }

    /// CDXC:Coordinators 2026-11-24 WHY:
    /// The periodic `stale_report` check runs only after `STALE_REPORT_CHECK_AFTER_MS` and at most every `STALE_REPORT_CHECK_EVERY_MS` so held rows do not read transcripts every second.
    /// That left two windows where a queued "not moving" report still went out after its local thread (or one of its subagents) had already moved: a report delivered within its first minute (common right after a round-1 nudge wakes the thread), and a write that landed in the seconds since the last periodic check.
    /// Re-checking right before returning `Assessment::Deliver` (and before a watchdog escalation) closes both windows at one check per delivery, with no cost for non-reports; idle reports keep their periodic check only, and threads on other computers cannot be read here.
    /// SEE-ALSO: server/src/coordinators/stale_report.rs, server/src/coordinators/subagent_output.rs.
    fn stale_stall_report_at_delivery(
        &self,
        db: &rusqlite::Connection,
        repository: &DomainRepository<'_>,
        head: &crate::session_chat_queue::SessionChatQueuedPrompt,
        generated_at: &str,
    ) -> Option<String> {
        let report = crate::coordinators::parse_quiet_report(&head.text)?;
        if report.kind != crate::coordinators::QuietReportKind::Stalled {
            return None;
        }
        self.quiet_report_stale_reason(db, repository, head, &report, generated_at)
    }

    /// Blocking: reads the local thread's transcript (and, for a stall report, its subagents'
    /// transcripts via `subagent_output.rs`) and formats the drop reason when `report` no longer
    /// holds.
    fn quiet_report_stale_reason(
        &self,
        db: &rusqlite::Connection,
        repository: &DomainRepository<'_>,
        head: &crate::session_chat_queue::SessionChatQueuedPrompt,
        report: &crate::coordinators::QuietReport,
        generated_at: &str,
    ) -> Option<String> {
        let (project_id, session_id) =
            crate::coordinators::local_thread_of(&report.thread_ref, &self.server_id)?;
        let thread = crate::coordinators::read_thread(db, &project_id, &session_id)
            .ok()
            .flatten();
        let session = repository
            .get_session(&project_id, &session_id)
            .ok()
            .flatten();
        let why = crate::coordinators::quiet_report_stale_reason(
            report,
            thread.as_ref(),
            session.as_ref(),
            generated_at,
        )?;
        Some(format!(
            "Dropped a queued {} report about thread {} that waited since {}: {why}.",
            match report.kind {
                crate::coordinators::QuietReportKind::Stalled => "\"not moving\"",
                crate::coordinators::QuietReportKind::Idle => "\"idle\"",
            },
            report.thread_ref,
            head.created_at,
        ))
    }
}

/// What the scheduler does for a session that is not running, by the head of its queue.
#[derive(Debug, PartialEq, Eq)]
enum NotRunningHead<'a> {
    /// A startup send: wake the session on the wake check's backoff.
    CheckWake(&'a str),
    /// Any other row of a sleeping session: make it a startup send and wake the session now.
    HoldAndWake(&'a str),
    Wait,
}

fn not_running_head<'a>(
    lifecycle: Option<&str>,
    head: Option<&'a crate::session_chat_queue::SessionChatQueuedPrompt>,
) -> NotRunningHead<'a> {
    match head {
        Some(head) if head.startup_send => NotRunningHead::CheckWake(&head.id),
        Some(head)
            if lifecycle == Some("sleeping")
                && crate::session_chat_send_wake::prompt_wakes_sleeping_session(head) =>
        {
            NotRunningHead::HoldAndWake(&head.id)
        }
        _ => NotRunningHead::Wait,
    }
}

fn session_queue_key(project_id: &str, session_id: &str) -> String {
    format!("{project_id}\u{1f}{session_id}")
}

/// Whether a notice makes the next row fail untried. A delivery verdict never does: see
/// CDXC:SessionChat 2026-10-31 where this is asked.
fn notice_fails_a_row(notice: &crate::session_chat_notice::SessionChatTerminalNotice) -> bool {
    notice.blocks_queued_delivery()
        && notice.kind != crate::session_chat_notice::SESSION_CHAT_NOTICE_DELIVERY_FAILED
}

/// What a held startup send waits for when the screen's notice explains its unready input box,
/// or `None` to leave the row to the starting and input-box checks. An agent that could not start
/// says so on its row, not as an unreadable box.
///
/// CDXC:SessionChat 2026-11-02 WHY: a screen the chat passes keys through to (OMP's tool approval, another agent's own picker) stands in for the input box until the user answers it, the same wait the activity gate calls `Answer` for a queued row. The input-box ladder is for a box that cannot be read: a message sent during an OMP approval said "the agent's input box can't be read yet, asking it to redraw its screen", and after five minutes it would have said the box was gone (live test, 2026-11-02).
/// CDXC:Coordinators 2026-11-08 WHY: GitHub #502: a coordinator's brief to a new thread on another computer waited behind Claude Code's "Trust this folder?" and was never typed once the user answered it. The prompt has rows the chat answers itself, so it fell to the input-box ladder, whose three-minute last resort went to the send, which refuses while an answerable prompt shows ("Answer it in chat before sending") and so marked the brief Not sent for good. A user on another computer rarely answers within three minutes. A blocking prompt with rows (folder trust, a chooser) is a wait for the user's answer like a passed-through one, and the brief goes once it is answered.
fn startup_notice_wait(
    notice: &crate::session_chat_notice::SessionChatTerminalNotice,
) -> Option<WaitReason> {
    if notice.account_removed_blocking() {
        Some(WaitReason::removed(notice.removed_account_stays.clone()))
    } else if notice.missing_login() || (notice.sign_in.is_some() && notice.blocks_input()) {
        Some(WaitReason::MissingLogin)
    } else if notice.start_failed() {
        Some(WaitReason::StartFailed)
    } else if notice.exited_again() {
        Some(WaitReason::AgentExited)
    } else if notice.blocks_input() && (notice.passes_keys_through() || notice.is_answerable()) {
        Some(WaitReason::Answer)
    } else {
        None
    }
}

/// What a row waits for while the agent's account has to be ready again, or `None`. Once a chat
/// waits on the user's own sign-in (own-login card, `needsAttention`, or auto-switch off) the row
/// says "Sign in to send this."; while Ghostex is moving a saved-account chat by itself it stays
/// `AccountRecovery`.
fn sign_in_wait(
    repository: &DomainRepository<'_>,
    session: &Value,
    notice: &crate::session_chat_notice::SessionChatTerminalNotice,
) -> Option<WaitReason> {
    if !crate::accounts::recovery::holds_queue(repository, session, notice) {
        return None;
    }
    if notice.sign_in_error() {
        let needs_user_sign_in = notice.sign_in.is_some()
            || crate::session_chat_own_login::uses_own_claude_login(repository, session)
            || session
                .pointer("/runtimeSettings/accountRecovery/status")
                .and_then(Value::as_str)
                == Some("needsAttention")
            || !crate::accounts::recovery::recovery_retries(repository, session, true);
        Some(if needs_user_sign_in {
            WaitReason::MissingLogin
        } else {
            WaitReason::AccountRecovery
        })
    } else if notice.kind == crate::session_chat_notice::SESSION_CHAT_NOTICE_USAGE_LIMIT {
        Some(WaitReason::AtLimit(
            crate::accounts::limit_hold::RowWaitsFor::Account,
        ))
    } else {
        Some(WaitReason::AccountRecovery)
    }
}

/// An account switch or recovery is under way, which owns the session's next input.
fn account_recovery_waiting(session: &Value) -> bool {
    if matches!(
        session
            .pointer("/runtimeSettings/accountSwitch/phase")
            .and_then(Value::as_str),
        Some("switching" | "resuming")
    ) {
        return true;
    }
    matches!(
        session
            .pointer("/runtimeSettings/accountRecovery/status")
            .and_then(Value::as_str),
        Some("waiting" | "retrying" | "needsAttention")
    ) && !crate::accounts::limit_hold::answered_since(session)
}

/// Idle, or a finished turn's attention with no interactive card pending.
/// Working and every other attention hold the queue.
/// When the agent's recorded activity last changed, if it is recorded as stopped (idle, or the
/// attention a finished turn enters): the moment the stability window can start from. A record
/// that still says working (and only reads idle because it went stale) gives none.
fn agent_idle_since(session: &Value) -> Option<DateTime<Utc>> {
    let activity = session.pointer("/runtimeSettings/agentActivity")?;
    if !matches!(
        activity.get("activity").and_then(Value::as_str),
        Some("idle" | "attention")
    ) {
        return None;
    }
    let stamp = activity.get("lastChangedAt").and_then(Value::as_str)?;
    DateTime::parse_from_rfc3339(stamp)
        .ok()
        .map(|stamp| stamp.with_timezone(&Utc))
}

pub(crate) fn session_chat_queue_activity_is_deliverable(
    session: &Value,
    generated_at: &str,
) -> bool {
    if crate::session_approval::session_awaits_approval(session, generated_at) {
        return false;
    }
    match presentation_activity(session, generated_at).as_str() {
        "idle" => true,
        "attention" => {
            let activity = session
                .get("runtimeSettings")
                .and_then(Value::as_object)
                .and_then(|settings| settings.get("agentActivity"));
            is_turn_complete_attention(activity)
                && crate::agents::session_chat_prompt_setting(session).is_none()
        }
        _ => false,
    }
}

/// Whether the agent's own turn is over and only work it left running makes the session `working`:
/// its subagents, or background tasks its Stop listed. A message sent now starts its next turn.
fn only_background_work_runs(session: &Value, generated_at: &str) -> bool {
    presentation_activity(session, generated_at) == "working"
        && !crate::session_chat_model_selection::agent_turn_running(session, generated_at)
        && {
            let activity = session.pointer("/runtimeSettings/agentActivity");
            let stored = activity
                .and_then(|activity| activity.get("activity"))
                .and_then(Value::as_str);
            stored != Some("attention")
                || (is_turn_complete_attention(activity)
                    && crate::agents::session_chat_prompt_setting(session).is_none())
        }
}

/// CDXC:SessionChat 2026-11-07 WHY: GitHub #479: the queue read the session's activity, and
/// opening the chat acknowledges a question's attention (activity idle) while the question is
/// still open (`awaitingAnswer`, CDXC:SessionStatus 2026-10-31 in session_approval.rs), so a queued
/// message went to the send path and waited on an input box the question kept off screen. A
/// standing question card now holds the row as waiting for the answer. When the screen shows the
/// agent's input box instead, the card was left standing (an agent that exited without its hooks
/// firing): the screen wins, so a stale card cannot hold a row forever. The send path still reads
/// the screen fresh before typing.
pub(super) fn question_card_left_standing(
    session: &Value,
    composer: &crate::session_chat_composer::SessionChatComposerReadiness,
) -> bool {
    composer.state == crate::session_chat_composer::SessionChatComposerState::Ready
        && crate::session_approval::session_awaits_answer(session)
}

fn session_text(session: &Value, key: &str) -> Option<String> {
    session
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn runtime_text(session: &Value, key: &str) -> Option<String> {
    session
        .get("runtimeSettings")
        .and_then(Value::as_object)
        .and_then(|settings| settings.get(key))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

/// An Escape-safe Claude panel (its Settings screen, or an offer Claude opened by itself) that the
/// notice classifier also reads as an input-blocking dialog. The send closes it with Escape instead
/// of handing it to the user as a question or failing a queued row on it.
pub(super) fn escape_closes_claude_panel(
    composer: &crate::session_chat_composer::SessionChatComposerReadiness,
    notice: &crate::session_chat_notice::SessionChatTerminalNotice,
) -> bool {
    composer.should_dismiss()
        && notice.kind == crate::session_chat_notice::SESSION_CHAT_NOTICE_CLAUDE_INPUT_BLOCKED
}

/// A row a blocking notice failed says why in the card's own words: its title ("Trust this folder?",
/// "Claude Code stopped") and the sentence under it, since 2026-11-03 short titles read as a reason
/// only with that sentence.
fn notice_failure_reason(notice: &crate::session_chat_notice::SessionChatTerminalNotice) -> String {
    let title = notice.title.trim();
    match notice
        .detail
        .as_deref()
        .map(str::trim)
        .filter(|detail| !detail.is_empty())
    {
        Some(detail) if title.ends_with(['.', '?', '!']) => format!("{title} {detail}"),
        Some(detail) => format!("{title}. {detail}"),
        None => title.to_string(),
    }
}

#[cfg(test)]
#[path = "scheduler_tests.rs"]
mod tests;

/// How a message held for a sleeping session says why it waits. A Native chat's agent was stopped
/// by Ghostex while idle, and the message is what starts it again, so it reads as starting.
///
/// CDXC:SessionSleep 2026-11-27 DECISION: User, of a Native chat whose idle agent Ghostex stopped: "wake on send", and "I really want users to not worry about "sleeping"". Its held message shows the normal starting state, never "Asleep".
fn asleep_wait_reason(session: Option<&Value>) -> WaitReason {
    if session.is_some_and(crate::acp::session_is_non_cli) {
        WaitReason::Starting
    } else {
        WaitReason::Asleep
    }
}

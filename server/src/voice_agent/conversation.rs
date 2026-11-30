//! One voice conversation: the provider socket, the attached client (if any), the tool calls in
//! flight, playback bookkeeping for interruptions, announcements and the idle hang-up. It runs as
//! one task that owns all of that state; clients and tool tasks talk to it through `Input`.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine as _;
use bytes::Bytes;
use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt as _, StreamExt as _};
use serde_json::{json, Value};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message as WsMessage;

use super::call_language::CallLanguage;
use super::control::{self, OpenConfirm};
use super::focus::{self, FocusScope};
use super::memory;
use super::paragraphs;
use super::prompt;
use super::provider::{Provider, ProviderSocket, BYTES_PER_MS};
use super::registry;
use super::sessions::{SessionInfo, SessionsRead};
use super::talk::{Cancel, Press, Release, Talk};
use super::tool_runs::ToolRuns;
use super::tools::{self, ToolOutcome};
use crate::server::AppState;

mod announcement;
mod card;
mod sessions_context;
mod turn_word;

pub(super) use announcement::Announcement;
pub(super) use turn_word::turn_word_instructions;

/// CDXC:VoiceMode 2026-10-20 DECISION:
/// User: the voice agent "hangs up by itself after 5 minutes with nobody talking" because realtime is billed while connected. Talking is user speech the provider detected, typed text, or the agent's audio answering the user; the timer keeps running while no client is attached.
/// CDXC:VoiceMode 2026-10-20 WHY:
/// Announcements do not count as talking: with busy sessions they would otherwise keep a forgotten conversation (and its bill) open for ever.
pub(super) const IDLE_HANGUP: Duration = Duration::from_secs(5 * 60);
/// CDXC:VoiceMode 2026-10-20 DECISION:
/// User: the phone keeps the conversation going with the screen locked. A socket that closes without `end` leaves the conversation (and its provider session) open this long so the phone can reattach after a network change or a backgrounded app; captions in between are replayed.
pub(super) const DETACH_GRACE: Duration = Duration::from_secs(120);
/// Captions and announcements kept for a client that reattaches.
const REPLAY_LIMIT: usize = 50;
/// How long gxserver waits for the client's own playback position after an interruption before it
/// cuts the reply at its own estimate.
const TRUNCATE_WAIT: Duration = Duration::from_millis(400);
const TICK: Duration = Duration::from_millis(100);
/// How long gxserver waits for the provider's transcript of a cut reply before it sends its own
/// estimate.
const CUT_CAPTION_WAIT: Duration = Duration::from_millis(1_200);
/// How long gxserver waits for the provider to accept a voice change before it keeps the voice
/// for the next conversation.
const VOICE_CHANGE_WAIT: Duration = Duration::from_secs(5);
/// The words of `focusNotFound`, at the start and for a move.
pub(super) const FOCUS_NOT_FOUND: &str = "That session isn't open on this computer anymore.";
/// The client playback rates gxserver accepts (the desktop offers 1x to 2x).
const PLAYBACK_RATE_RANGE: std::ops::RangeInclusive<f64> = 0.5..=3.0;

pub(super) enum ClientFrame {
    Json(Value),
    Audio(Bytes),
    Close,
}

pub(super) enum Input {
    /// The token the client about to attach opened its socket with (`loopback::ToolCaller`).
    Caller(String),
    /// The kind of client about to attach (`client=` on `/api/voice`: `phone`, `desktop`, `cli`), for the log.
    Client(String),
    Attach {
        attach_id: u64,
        out: mpsc::UnboundedSender<ClientFrame>,
        resumed: bool,
    },
    Detach {
        attach_id: u64,
    },
    Audio(Bytes),
    /// A whole recorded turn (`clip.rs`): a client that could not stream its microphone sends what
    /// was said while Talk was held, after the release.
    ClipTurn(Bytes),
    Text(String),
    Interrupt,
    Playback {
        item_id: String,
        played_ms: u64,
    },
    End,
    /// The voice agent was turned off on Settings > Extensions (`feature.rs`): the call ends.
    TurnedOff,
    /// GBots were turned off during a call with a GBot (`gbot_call/watch.rs`): the call ends.
    GbotsOff(String),
    /// The user picked another voice for the current provider.
    Voice(String),
    /// How fast the attached client plays the agent's audio (1.0 is as the provider sent it).
    PlaybackRate(f64),
    /// The user pressed the hold button (or Space, or the Hold to Talk hotkey): a push-to-talk
    /// turn starts, or a muted Regular call listens until `TalkEnd` (`talk.rs`).
    TalkStart,
    /// The user let go: a push-to-talk turn is sent, a Regular call's hold ends.
    TalkEnd,
    /// The user slid off the button: the hold is dropped and nothing is sent.
    TalkCancel,
    /// The client's Mute; gxserver drops the microphone's audio while it is on.
    Mute(bool),
    /// `voiceAgentCallMode` was saved: `true` push-to-talk, `false` Regular (`set_call_mode`).
    CallMode(bool),
    /// Hand the remembered last conversation to the agent (Continue).
    ContinueMemory,
    /// The user forgot the remembered conversation.
    MemoryForgotten,
    Announce(Vec<Announcement>),
    /// A focused session's finished turn, with the reply the model retells (`model_text`).
    AnnounceReady(Announcement),
    /// The announcement watcher's fresh session list (a focused call follows its session in it),
    /// with the connected computers it could not read.
    Sessions(Arc<SessionsRead>),
    /// The client asked to move the call to a session (`Some(ref)`) or to all sessions (`None`).
    Focus(Option<String>),
    /// A move the client asked for, looked up: the new scope and its briefing, or the ref that
    /// names no open session.
    FocusResolved(Result<(FocusScope, String), String>),
    /// The briefing of the session a focused call started about, read once a client attached.
    Briefing(String),
    /// A client frame gxserver could not read; answered with a non-fatal `badRequest`.
    BadRequest(String),
    ToolDone {
        call_id: String,
        name: String,
        label: String,
        outcome: ToolOutcome,
    },
    /// The user pressed a button on the confirm card `id`: Stop on `Some(session)`, else Cancel.
    Confirm {
        id: String,
        session: Option<String>,
    },
    /// The stop the user's Stop on the card ran (`control.rs`).
    CardStopDone {
        call_id: String,
        title: String,
        label: String,
        outcome: ToolOutcome,
    },
}

/// The agent reply whose audio is being relayed (or was, last).
struct ItemAudio {
    item_id: String,
    audio_ms: u64,
    /// The provider sent all of this reply's audio.
    audio_done: bool,
}

/// An interrupted reply waiting for its `cut` caption: the provider's transcript of what was
/// played (xAI sends it with `conversation.item.truncated`), else gxserver's estimate.
struct CutPending {
    item_id: String,
    estimate: String,
    deadline: Instant,
}

/// A voice change sent to the provider and not answered yet.
struct VoiceChange {
    voice: String,
    event_id: String,
    deadline: Instant,
}

/// The cut caption's text when the provider gives none: the share of the reply's text that its
/// played audio covers, ended at a word. While audio was still arriving the reply's length is
/// unknown, so a speaking rate of 15 characters a second stands in.
fn played_text(text: &str, played_ms: u64, item: Option<&ItemAudio>) -> String {
    let text = text.trim();
    let total = text.chars().count();
    let chars = match item {
        Some(item) if item.audio_done && item.audio_ms > 0 => {
            (total as u64 * played_ms.min(item.audio_ms) / item.audio_ms) as usize
        }
        _ => (played_ms as usize * 15 / 1000).min(total),
    };
    if chars >= total {
        return text.to_string();
    }
    let cut: String = text.chars().take(chars).collect();
    let next_is_space = text.chars().nth(chars).is_some_and(char::is_whitespace);
    let cut = if next_is_space {
        cut
    } else {
        match cut.rfind(char::is_whitespace) {
            Some(index) => cut[..index].to_string(),
            None => String::new(),
        }
    };
    cut.trim_end_matches(|c: char| c.is_whitespace() || c == ',' || c == ';' || c == ':')
        .to_string()
}

pub(super) struct Conversation {
    id: String,
    state: Arc<AppState>,
    provider: Provider,
    voice: String,
    /// The `session.update` the conversation was configured with, resent with another voice.
    session_update: Value,
    voice_change: Option<VoiceChange>,
    voice_changes: u64,
    /// The provider has sent agent audio (OpenAI's voice is fixed from then on).
    audio_sent: bool,
    /// A push-to-talk call (no turn detection), fixed when the call started.
    push_to_talk: bool,
    /// The hold to talk and the client's Mute (`talk.rs`).
    talk: Talk,
    /// CDXC:VoiceMode 2026-10-20 WHY:
    /// The speed buttons stretch the agent's audio on the client (pitch kept), so a reply plays in less time than the provider's audio lasts. gxserver's playback clock (when the reply ends, how much was heard at an interruption, when a tool follow-up may start) runs at this rate; `playedMs` and `audio_end_ms` stay in the provider's audio time.
    playback_rate: f64,
    sink: SplitSink<ProviderSocket, WsMessage>,
    stream: SplitStream<ProviderSocket>,
    rx: mpsc::UnboundedReceiver<Input>,
    tx: mpsc::UnboundedSender<Input>,
    client: Option<(u64, mpsc::UnboundedSender<ClientFrame>)>,
    detached_since: Option<Instant>,
    replay: VecDeque<Value>,
    /// Which tool calls clients draw as one row (`tool_runs.rs`).
    tool_runs: ToolRuns,
    last_talk: Instant,
    client_state: &'static str,
    response_active: bool,
    seen_calls: HashSet<String>,
    pending_calls: HashSet<String>,
    outputs_waiting: bool,
    create_at: Option<Instant>,
    playback_end: Instant,
    item: Option<ItemAudio>,
    agent_captions: HashMap<String, String>,
    user_captions: HashMap<String, String>,
    truncate_pending: Option<(String, u64, Instant)>,
    /// The full caption text of recent agent replies, kept after `final` so a cut can be trimmed.
    agent_texts: HashMap<String, String>,
    /// Replies the user talked over: their later caption events are not passed on.
    cut_items: HashSet<String>,
    cut_pending: Option<CutPending>,
    user_speaking: bool,
    announcements: Vec<Announcement>,
    typed_turns: u64,
    memory: Arc<tools::ToolMemory>,
    /// The reply in progress was asked for by an announcement, not by the user.
    announcing: bool,
    /// What was said and done, for the summary made when the call ends.
    call_log: memory::CallLog,
    /// The session the call is about now (`focus.rs`), `None` for all sessions.
    focus: Option<FocusScope>,
    /// The call started about one session: it never offers the remembered conversation.
    started_focused: bool,
    /// The start's briefing is still to be read (on the first attach).
    briefing_pending: bool,
    scope_changes: u64,
    /// The confirm card on screen, if any (`control.rs`).
    confirm: Option<OpenConfirm>,
    /// What the log says about the call (`client_trouble` and `finish`).
    diagnostics: CallDiagnostics,
    /// The provider committed a turn the user spoke and no reply has started for it yet.
    turn_unanswered: bool,
    /// "Answer when I say "reply"" was on when the call started (`voiceAgentWaitForReply`): a
    /// Regular call answers spoken turns only after the turn word (`turn_word.rs`).
    wait_for_reply: bool,
    /// The language the call speaks and the turn words that end a spoken turn in it
    /// (`call_language.rs`), chosen when the call started.
    call_language: CallLanguage,
    /// The intro is still to be said (on the first attach).
    intro_pending: bool,
    /// Replies gxserver asked for (`response.create`) that the provider has not started yet.
    responses_requested: u32,
    /// Monotonic counter of provider responses accepted by `response.created`, used to ensure a
    /// read-out is only marked spoken by audio/transcript from a response started after delivery.
    response_seq: u64,
    /// Replies the provider started by itself while the call waits for the turn word: cancelled,
    /// and their events dropped (`unrequested_response`).
    dropped_responses: HashSet<String>,
    dropped_items: HashSet<String>,
    /// When the user last said something that did not end with the turn word.
    words_waiting_since: Option<Instant>,
    /// The call's own session list, for the model and the client (`sessions_context.rs`).
    sessions_context: sessions_context::SessionsContext,
    /// A call about all sessions says its intro once the model has the session list, or at this
    /// moment without it (`open_with_sessions`).
    intro_waits_until: Option<Instant>,
}

/// How long after a reply ends gxserver waits for the provider to answer a turn spoken during it
/// before asking for the reply itself.
///
/// CDXC:VoiceMode 2026-11-10 WHY: User: "whenever I speak and send you a message, and you speak and reply to me at the same time, if I send the message at the same time, then you are not getting my messages" (seen on Android; every client). Speech that started while a reply was still being made only cut the reply's audio on the device: the provider kept making it, so the turn it then committed got no reply of its own (it refuses a second one, `conversation_already_has_active_response`, which is ignored below) and nothing asked again. Speech now cancels a running reply at the provider too, and a committed turn with no reply started for it gets one once the running reply ends. The user then saw it in push-to-talk (2026-11-10): a held turn's reply that the provider refuses marks the turn too, since the provider may not confirm a manual commit.
const UNANSWERED_TURN_GRACE: Duration = Duration::from_millis(400);

/// A recorded turn shorter than this (a quarter second) holds no speech.
const MIN_CLIP_BYTES: usize = 250 * BYTES_PER_MS;
/// A recorded turn goes to the provider in half-second appends.
const CLIP_PIECE_BYTES: usize = 500 * BYTES_PER_MS;
/// How long spoken words still waiting for the turn word hold back an announcement, so a user who
/// pauses to think is not talked over (`voiceAgentWaitForReply`).
const TURN_WORD_HOLD: Duration = Duration::from_secs(30);

/// The quiet after a recorded turn in a Regular call, so the provider's turn detection hears it end.
const CLIP_TAIL_SILENCE_MS: usize = 1_200;

/// How long an attached client that should be streaming its microphone may send nothing before
/// the log says so.
const CLIENT_AUDIO_GAP: Duration = Duration::from_secs(4);

/// What the log says about a call: which client, how often it reattached, and whether its microphone audio stopped arriving.
///
/// CDXC:VoiceMode 2026-11-10 WHY: The user's iPhone said "The microphone stopped" over and over and its calls failed, yet neither computer's log had a line about any of it: only provider failures were logged. A call now logs how it ended when that was not the user or the idle hang-up, a reattach to a call that is gone, and an attached client whose microphone audio stops arriving while the call should be hearing it, so the next report shows when, on which computer and from which side it broke.
struct CallDiagnostics {
    client: String,
    client_remote: bool,
    started: Instant,
    attaches: u32,
    /// When the attached client's last microphone frame came, once one came since it attached.
    audio_at: Option<Instant>,
    /// The gap the log already reported, until audio comes again.
    gap_reported: bool,
}

enum Ended {
    Reason(&'static str, String),
}

impl Conversation {
    pub(super) fn new(
        id: String,
        state: Arc<AppState>,
        provider: Provider,
        voice: String,
        session_update: Value,
        push_to_talk: bool,
        wait_for_reply: bool,
        call_language: CallLanguage,
        focus: Option<FocusScope>,
        client_remote: bool,
        socket: ProviderSocket,
        tx: mpsc::UnboundedSender<Input>,
        rx: mpsc::UnboundedReceiver<Input>,
    ) -> Self {
        let (sink, stream) = socket.split();
        let now = Instant::now();
        let call_log = memory::CallLog::new(&state.paths, &id, provider);
        let memory = tools::ToolMemory::new(client_remote);
        memory.set_scope(focus.clone());
        registry::set_focus(&id, focus::client_view(focus.as_ref()));
        Self {
            id,
            state,
            provider,
            voice,
            session_update,
            voice_change: None,
            voice_changes: 0,
            audio_sent: false,
            push_to_talk,
            talk: Talk::new(push_to_talk),
            playback_rate: 1.0,
            sink,
            stream,
            rx,
            tx,
            client: None,
            detached_since: Some(now),
            replay: VecDeque::new(),
            tool_runs: ToolRuns::default(),
            last_talk: now,
            client_state: "listening",
            response_active: false,
            seen_calls: HashSet::new(),
            pending_calls: HashSet::new(),
            outputs_waiting: false,
            create_at: None,
            playback_end: now,
            item: None,
            agent_captions: HashMap::new(),
            user_captions: HashMap::new(),
            truncate_pending: None,
            agent_texts: HashMap::new(),
            cut_items: HashSet::new(),
            cut_pending: None,
            user_speaking: false,
            announcements: Vec::new(),
            typed_turns: 0,
            memory: Arc::new(memory),
            announcing: false,
            call_log,
            started_focused: focus.is_some(),
            confirm: None,
            briefing_pending: focus.is_some(),
            focus,
            scope_changes: 0,
            turn_unanswered: false,
            wait_for_reply,
            call_language,
            intro_pending: true,
            responses_requested: 0,
            response_seq: 0,
            dropped_responses: HashSet::new(),
            dropped_items: HashSet::new(),
            words_waiting_since: None,
            sessions_context: Default::default(),
            intro_waits_until: None,
            diagnostics: CallDiagnostics {
                client: "unknown".to_string(),
                client_remote,
                started: now,
                attaches: 0,
                audio_at: None,
                gap_reported: false,
            },
        }
    }

    pub(super) async fn run(mut self) {
        let mut shutdown = self.state.shutdown_tx.subscribe();
        let mut tick = crate::ticks::steady_interval(TICK);
        let ended = loop {
            let step = tokio::select! {
                frame = self.stream.next() => match frame {
                    Some(Ok(WsMessage::Text(text))) => self.on_provider_event(text.as_str()).await,
                    Some(Ok(WsMessage::Close(frame))) => Err(Ended::Reason(
                        "providerClosed",
                        frame.map(|frame| frame.reason.to_string()).filter(|reason| !reason.is_empty())
                            .unwrap_or_else(|| "The provider ended the conversation.".to_string()),
                    )),
                    Some(Ok(_)) => Ok(()),
                    Some(Err(error)) => Err(Ended::Reason("providerClosed", format!("The provider connection failed: {error}"))),
                    None => Err(Ended::Reason("providerClosed", "The provider ended the conversation.".to_string())),
                },
                input = self.rx.recv() => match input {
                    Some(input) => self.on_input(input).await,
                    None => Err(Ended::Reason("error", "The conversation lost its controller.".to_string())),
                },
                _ = tick.tick() => self.on_tick().await,
                _ = shutdown.recv() => Err(Ended::Reason("serverShutdown", "Ghostex's server is restarting.".to_string())),
            };
            if let Err(ended) = step {
                break ended;
            }
        };
        let Ended::Reason(reason, message) = ended;
        self.finish(reason, &message).await;
    }

    async fn finish(&mut self, reason: &'static str, message: &str) {
        registry::remove(&self.id);
        let details = json!({
            "provider": self.provider.id(),
            "reason": reason,
            "message": message,
            "client": self.diagnostics.client,
            "attaches": self.diagnostics.attaches,
            "seconds": self.diagnostics.started.elapsed().as_secs(),
        });
        if matches!(reason, "user" | "idle") {
            super::info(&self.state, "voiceAgent.ended", details);
        } else {
            super::warn(&self.state, "voiceAgent.ended", details);
        }
        if reason == "serverShutdown"
            && self.focus.as_ref().is_none_or(|scope| scope.gbot.is_none())
        {
            super::interrupted::remember(
                &self.state.paths,
                &self.id,
                super::interrupted::Interrupted {
                    provider: self.provider.id().to_string(),
                    push_to_talk: self.push_to_talk,
                    focus: self
                        .focus
                        .as_ref()
                        .map(|scope| format!("{}:{}", scope.project_id, scope.session_id)),
                    client_remote: self.diagnostics.client_remote,
                    ended_at_ms: 0,
                },
            );
        }
        self.to_client(json!({"type": "ended", "reason": reason, "message": message}));
        if let Some((_, out)) = &self.client {
            let _ = out.send(ClientFrame::Close);
        }
        let _ = self.sink.send(WsMessage::Close(None)).await;
        memory::call_ended(self.state.clone(), std::mem::take(&mut self.call_log));
    }

    /// Sends a JSON frame to the attached client; captions and announcements are kept for a
    /// client that reattaches.
    fn to_client(&mut self, mut frame: Value) {
        self.tool_runs.frame(&mut frame);
        if frame.get("type").and_then(Value::as_str) == Some("caption")
            && frame.get("role").and_then(Value::as_str) == Some("agent")
        {
            let parts = paragraphs::paragraphs(frame["text"].as_str().unwrap_or_default());
            if parts.len() > 1 {
                frame["paragraphs"] = json!(parts);
            }
        }
        let kind = frame
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let keep = matches!(kind, "caption" | "announcement" | "tool")
            && (kind != "caption" || frame.get("final").and_then(Value::as_bool) == Some(true));
        if keep {
            // CDXC:VoiceMode 2026-10-23 DECISION: User, asked "What should a call about one session do with the voice agent's memory of your last call?", picked "Leave it alone: no Continue card, and it does not replace the remembered call". Nothing said while the call is about one session goes into the summary.
            // CDXC:VoiceMode 2026-10-23 WHY: a call widened to all sessions partway is an all-sessions call from then on, so what is said after widening is recorded and may replace the remembered call; a call about one session the whole time records nothing and leaves it as it was. The session's own chat is the memory of the focused part.
            if self.focus.is_none() {
                self.call_log.record(&frame);
            }
            self.replay.push_back(frame.clone());
            while self.replay.len() > REPLAY_LIMIT {
                self.replay.pop_front();
            }
        }
        if let Some((_, out)) = &self.client {
            let _ = out.send(ClientFrame::Json(frame));
        }
    }

    fn set_state(&mut self, state: &'static str) {
        if self.client_state != state {
            self.client_state = state;
            self.to_client(json!({"type": "state", "state": state}));
        }
    }

    async fn provider_send(&mut self, event: Value) -> Result<(), Ended> {
        self.sink
            .send(WsMessage::Text(event.to_string().into()))
            .await
            .map_err(|error| {
                Ended::Reason(
                    "providerClosed",
                    format!("The provider connection failed: {error}"),
                )
            })
    }

    fn playing(&self) -> bool {
        self.playback_end > Instant::now()
    }

    /// Responses already started or requested before a read-out is delivered to the model.
    fn delivery_response_seq(&self) -> u64 {
        self.response_seq + u64::from(self.responses_requested)
    }

    /// Nothing is being said, generated or run: the moment for an announcement or a hang-up.
    fn quiet(&self) -> bool {
        !self.user_speaking
            && !self.response_active
            && self.pending_calls.is_empty()
            && self.create_at.is_none()
            && !self.playing()
    }

    async fn on_input(&mut self, input: Input) -> Result<(), Ended> {
        match input {
            Input::Caller(token) => self.memory.set_caller_token(token),
            Input::Client(client) => self.diagnostics.client = client,
            Input::Attach {
                attach_id,
                out,
                resumed,
            } => {
                if let Some((_, previous)) = self.client.take() {
                    let _ = previous.send(ClientFrame::Json(json!({
                        "type": "ended",
                        "reason": "replaced",
                        "message": "Another device took over this conversation.",
                    })));
                    let _ = previous.send(ClientFrame::Close);
                }
                // A call that continued the remembered conversation shows it on every attach; one
                // that did not offers it only as `memory::offered_at_start` says.
                let memory = if self.started_focused {
                    Value::Null
                } else if self.call_log.continued() {
                    memory::client_view(&self.state.paths)
                } else {
                    memory::offered_at_start(&self.state.paths)
                };
                let _ = out.send(ClientFrame::Json(self.ready_frame(resumed, memory)));
                if resumed {
                    for frame in &self.replay {
                        let _ = out.send(ClientFrame::Json(frame.clone()));
                    }
                }
                let _ = out.send(ClientFrame::Json(
                    json!({"type": "state", "state": self.client_state}),
                ));
                if let Some(frame) = self.sessions_context.last_frame() {
                    let _ = out.send(ClientFrame::Json(frame));
                }
                self.client = Some((attach_id, out));
                self.detached_since = None;
                self.talk.attached();
                self.diagnostics.attaches += 1;
                self.diagnostics.audio_at = None;
                self.diagnostics.gap_reported = false;
                if std::mem::take(&mut self.intro_pending) && !resumed {
                    if self.focus.is_none() {
                        self.intro_waits_until =
                            Some(Instant::now() + sessions_context::START_LIST_WAIT);
                    } else {
                        self.say_intro().await?;
                    }
                }
                if std::mem::take(&mut self.briefing_pending) {
                    self.read_briefing();
                }
                if self.diagnostics.attaches == 1 {
                    self.read_sessions();
                }
                // The watcher's list may be here already.
                self.open_with_sessions(Instant::now()).await?;
                // Each client reports its own playback rate after `ready`.
                self.playback_rate = 1.0;
                registry::set_attached(&self.id, true);
            }
            Input::Detach { attach_id } => {
                if self.client.as_ref().is_some_and(|(id, _)| *id == attach_id) {
                    self.client = None;
                    self.detached_since = Some(Instant::now());
                    registry::set_attached(&self.id, false);
                    // Nobody can hear the rest of the reply.
                    self.playback_end = Instant::now();
                    if let Some(release) = self.talk.detached(Instant::now()) {
                        self.apply_talk_release(release).await?;
                    }
                }
            }
            Input::Audio(bytes) => {
                self.client_audio_arrived();
                // Push-to-talk listens only while Talk is held, and nobody while muted.
                if bytes.len() >= 2 && self.talk.passes_audio((bytes.len() / BYTES_PER_MS) as u64) {
                    if self.talk.held() {
                        self.last_talk = Instant::now();
                    }
                    let even = &bytes[..bytes.len() - bytes.len() % 2];
                    let audio = base64::engine::general_purpose::STANDARD.encode(even);
                    self.provider_send(
                        json!({"type": "input_audio_buffer.append", "audio": audio}),
                    )
                    .await?;
                }
            }
            Input::ClipTurn(audio) => self.clip_turn(audio).await?,
            Input::Text(text) => {
                let text = text.trim().to_string();
                if !text.is_empty() {
                    self.last_talk = Instant::now();
                    self.memory.note_user_turn();
                    self.words_waiting_since = None;
                    self.typed_turns += 1;
                    let item_id = format!("typed-{}", self.typed_turns);
                    self.to_client(json!({"type": "caption", "role": "user", "itemId": item_id, "text": text, "final": true}));
                    if self.response_active {
                        self.provider_send(json!({"type": "response.cancel"}))
                            .await?;
                    }
                    self.stop_playback(false).await?;
                    self.provider_send(json!({
                        "type": "conversation.item.create",
                        "item": {"type": "message", "role": "user", "content": [{"type": "input_text", "text": text}]},
                    }))
                    .await?;
                    self.create_response_now().await?;
                }
            }
            Input::Interrupt => {
                if self.response_active {
                    self.provider_send(json!({"type": "response.cancel"}))
                        .await?;
                }
                self.stop_playback(true).await?;
                self.set_state("listening");
            }
            Input::Playback { item_id, played_ms } => {
                if self
                    .truncate_pending
                    .as_ref()
                    .is_some_and(|(pending, _, _)| *pending == item_id)
                {
                    let total = self
                        .item
                        .as_ref()
                        .filter(|item| item.item_id == item_id)
                        .map_or(played_ms, |item| item.audio_ms);
                    self.truncate(item_id, played_ms.min(total)).await?;
                }
            }
            Input::Voice(voice) => self.change_voice(voice).await?,
            Input::TalkStart => {
                // A hold streams the microphone from now on, whatever came before it.
                self.diagnostics.audio_at = Some(Instant::now());
                self.diagnostics.gap_reported = false;
                self.talk_start().await?
            }
            Input::TalkEnd => self.talk_end().await?,
            Input::TalkCancel => self.talk_cancel().await?,
            Input::Mute(muted) => {
                // Unmuting starts the wait for the microphone again (a muted client may send nothing).
                if !muted && self.diagnostics.audio_at.is_some() {
                    self.diagnostics.audio_at = Some(Instant::now());
                }
                if self.talk.set_muted(muted) == Cancel::Cleared {
                    self.drop_held_turn().await?;
                }
            }
            Input::CallMode(push_to_talk) => self.set_call_mode(push_to_talk).await?,
            Input::PlaybackRate(rate) => {
                let rate = rate.clamp(*PLAYBACK_RATE_RANGE.start(), *PLAYBACK_RATE_RANGE.end());
                let now = Instant::now();
                if self.playback_end > now {
                    // What is still queued now plays at the new rate.
                    let left = self.playback_end.duration_since(now).as_secs_f64();
                    self.playback_end =
                        now + Duration::from_secs_f64(left * self.playback_rate / rate);
                }
                self.playback_rate = rate;
            }
            Input::ContinueMemory if self.started_focused || self.focus.is_some() => {
                self.to_client(json!({"type": "memory", "state": "none"}));
            }
            Input::ContinueMemory => self.continue_memory().await?,
            Input::MemoryForgotten => {
                self.call_log.set_continued(false);
                self.to_client(json!({"type": "memory", "state": "forgotten"}));
            }
            Input::End => {
                return Err(Ended::Reason(
                    "user",
                    "You ended the conversation.".to_string(),
                ));
            }
            Input::GbotsOff(message) => return Err(Ended::Reason("gbotsOff", message)),
            Input::TurnedOff => {
                return Err(Ended::Reason(
                    super::feature::TURNED_OFF,
                    super::feature::voice_agent_off_message(),
                ));
            }
            Input::Announce(announcements) => {
                for announcement in announcements {
                    let wanted = match &self.focus {
                        Some(scope) => scope.wants(&announcement),
                        None => announcement.reaches_all_sessions_call(),
                    };
                    if !wanted {
                        continue;
                    }
                    let finished_focus = announcement.kind == "turnFinished"
                        && announcement.server_id.is_none()
                        && self.focus.as_ref().is_some_and(|scope| {
                            scope.project_id == announcement.project_id
                                && scope.session_id == announcement.session_id
                        });
                    // A call with a GBot shows its chat's finished turn once it knows the turn
                    // answered the call (gbot_call/reply.rs), at `AnnounceReady`.
                    let gbot_call = self
                        .focus
                        .as_ref()
                        .is_some_and(|scope| scope.gbot.is_some());
                    if !(finished_focus && gbot_call) {
                        self.to_client(announcement.client_frame());
                    }
                    if finished_focus {
                        self.read_finished_reply(announcement);
                    } else {
                        self.announcements.push(announcement);
                    }
                }
            }
            Input::AnnounceReady(announcement) => {
                if self
                    .focus
                    .as_ref()
                    .is_some_and(|scope| scope.gbot.is_some())
                {
                    self.to_client(announcement.client_frame());
                }
                self.announcements.push(announcement);
            }
            Input::Sessions(read) => {
                self.follow_focus(&read.sessions);
                self.follow_sessions(&read);
                self.open_with_sessions(Instant::now()).await?;
            }
            // A call with a GBot stays with it (gbot_call/): no widening, no moving.
            Input::Focus(_)
                if self
                    .focus
                    .as_ref()
                    .is_some_and(|scope| scope.gbot.is_some()) =>
            {
                self.to_client(json!({
                    "type": "error",
                    "code": "badRequest",
                    "message": super::gbot_call::STAYS_MESSAGE,
                    "fatal": false,
                }));
                self.to_client(
                    json!({"type": "focus", "focus": focus::client_view(self.focus.as_ref())}),
                );
            }
            Input::Focus(None) if self.focus.is_some() => {
                let previous = self.focus.as_ref().map(|scope| scope.title.clone());
                self.last_talk = Instant::now();
                self.apply_scope(None, focus::widened_message(previous.as_deref()), true)
                    .await?;
            }
            Input::Focus(request) => self.request_focus(request),
            Input::FocusResolved(Ok((scope, briefing))) => {
                self.last_talk = Instant::now();
                self.apply_scope(Some(scope), briefing, true).await?;
            }
            Input::FocusResolved(Err(reference)) => {
                self.to_client(json!({
                    "type": "error",
                    "code": "focusNotFound",
                    "message": FOCUS_NOT_FOUND,
                    "fatal": false,
                    "session": reference,
                }));
            }
            // While the call waits for the turn word, the briefing is there for the user's first
            // question instead of being read out after the intro.
            Input::Briefing(briefing) => {
                if let Some(scope) = &self.focus {
                    self.memory
                        .mark_read_delivered(&scope.reference(), self.delivery_response_seq());
                }
                let respond = !self.waits_for_word();
                self.add_scope_message(briefing, respond).await?
            }
            Input::BadRequest(message) => {
                self.to_client(json!({"type": "error", "code": "badRequest", "message": message, "fatal": false}));
            }
            Input::ToolDone {
                call_id,
                name,
                label,
                outcome,
            } => {
                // The recall ran in a task of its own: its notes go on only if the read-out
                // settings saved now still allow the memory they were read from (memory.rs,
                // `recalled_still_allowed`).
                let mut outcome = outcome;
                let mut recalled = None;
                if name == "recall_last_conversation" && outcome.ok {
                    let remembered = self.memory.take_recalled(&call_id);
                    match memory::recalled_still_allowed(&self.state.paths, remembered) {
                        Ok(remembered) => recalled = Some(remembered),
                        Err(refused) => outcome = super::tools::failure(refused),
                    }
                }
                let mut finished = json!({
                    "type": "tool",
                    "phase": "finished",
                    "callId": call_id,
                    "name": name,
                    "label": label,
                    "ok": outcome.ok,
                });
                if outcome.ok {
                    if let Some(session) = super::show::shown_session(&name, &outcome.output) {
                        // A session on another computer goes in a field of its own, so a client
                        // that would open it by its ids on this computer (the phone's chip, an
                        // older desktop) leaves it alone; the desktop shows it on that computer.
                        if session.get("serverId").is_some() {
                            finished["computerSession"] = session;
                            if name == "show_session" {
                                finished["show"] = json!("now");
                            } else if self.focus.is_none() {
                                finished["show"] = json!("follow");
                            }
                        } else {
                            finished["session"] = session;
                            // A client on another computer shows the session itself.
                            if self.memory.client_remote() {
                                if name == "show_session" {
                                    finished["show"] = json!("now");
                                } else if self.focus.is_none() {
                                    finished["show"] = json!("follow");
                                }
                            }
                        }
                    }
                }
                let mut confirm = None;
                if name == "stop_session" {
                    confirm = control::confirm_frame(&call_id, &outcome.output);
                    if confirm.is_some() {
                        finished["label"] = json!(control::UNSURE_LABEL);
                        self.close_confirm("replaced");
                    } else if let Some(stopped) = control::stopped_ref(&outcome.output) {
                        if self
                            .confirm
                            .as_ref()
                            .is_some_and(|open| open.title_of(stopped).is_some())
                        {
                            self.close_confirm("stopped");
                        }
                    }
                }
                if name == "widen_call"
                    && outcome.output.get("widened").and_then(Value::as_bool) == Some(true)
                {
                    let previous = self.focus.as_ref().map(|scope| scope.title.clone());
                    self.apply_scope(None, focus::widened_message(previous.as_deref()), false)
                        .await?;
                }
                self.to_client(finished);
                if let Some(frame) = confirm {
                    self.confirm = OpenConfirm::from_frame(&frame);
                    self.to_client(frame);
                }
                if let Some(remembered) = recalled {
                    self.memory_recalled(remembered);
                }
                self.provider_send(json!({
                    "type": "conversation.item.create",
                    "item": {"type": "function_call_output", "call_id": call_id, "output": outcome.output.to_string()},
                }))
                .await?;
                if name == "get_pending_prompt" && outcome.ok {
                    if let Some(session_ref) = outcome
                        .output
                        .pointer("/session/ref")
                        .and_then(Value::as_str)
                    {
                        self.memory
                            .mark_read_delivered(session_ref, self.delivery_response_seq());
                    }
                }
                self.pending_calls.remove(&call_id);
                self.outputs_waiting = true;
                self.schedule_response_after_tools();
            }
            Input::Confirm { id, session } => self.answer_confirm(id, session).await?,
            Input::CardStopDone {
                call_id,
                title,
                label,
                outcome,
            } => {
                self.to_client(json!({"type": "tool", "phase": "finished", "callId": call_id, "name": "stop_session", "label": label, "ok": outcome.ok}));
                self.add_user_item(control::card_stop_message(&title, &outcome.output))
                    .await?;
                self.outputs_waiting = true;
                self.schedule_response_after_tools();
            }
        }
        Ok(())
    }

    /// Once every tool of a reply has answered and the reply itself is done, ask for the next
    /// reply after the current audio has played, so the follow-up does not talk over it.
    fn schedule_response_after_tools(&mut self) {
        if self.outputs_waiting && self.pending_calls.is_empty() && !self.response_active {
            self.create_at = Some(self.playback_end.max(Instant::now()));
        }
    }

    async fn create_response_now(&mut self) -> Result<(), Ended> {
        self.responses_requested += 1;
        self.create_at = None;
        self.turn_unanswered = false;
        self.outputs_waiting = false;
        self.announcing = false;
        self.set_state("thinking");
        self.provider_send(json!({"type": "response.create"})).await
    }

    /// Stops relaying the current reply's audio: tells the client to drop what it queued and cuts
    /// the unplayed part from the conversation (now, or once the client reports where it stopped).
    async fn stop_playback(&mut self, notify: bool) -> Result<(), Ended> {
        let now = Instant::now();
        if self.playback_end > now {
            if let Some(item) = &self.item {
                let unplayed = (self.playback_end.duration_since(now).as_secs_f64()
                    * 1000.0
                    * self.playback_rate) as u64;
                let estimate = item.audio_ms.saturating_sub(unplayed);
                let item_id = item.item_id.clone();
                if notify || self.client.is_some() {
                    self.to_client(json!({"type": "interrupted", "itemId": item_id}));
                }
                // Its caption stops here; the `cut` caption follows once the cut point is known.
                self.agent_captions.remove(&item_id);
                self.cut_items.insert(item_id.clone());
                self.truncate_pending = Some((item_id, estimate, now + TRUNCATE_WAIT));
            }
            self.playback_end = now;
        }
        Ok(())
    }

    async fn truncate(&mut self, item_id: String, audio_end_ms: u64) -> Result<(), Ended> {
        self.truncate_pending = None;
        let text = self.agent_texts.get(&item_id).cloned().unwrap_or_default();
        let item = self.item.as_ref().filter(|item| item.item_id == item_id);
        self.cut_pending = Some(CutPending {
            estimate: played_text(&text, audio_end_ms, item),
            item_id: item_id.clone(),
            deadline: Instant::now() + CUT_CAPTION_WAIT,
        });
        self.provider_send(json!({
            "type": "conversation.item.truncate",
            "item_id": item_id,
            "content_index": 0,
            "audio_end_ms": audio_end_ms,
        }))
        .await
    }

    /// CDXC:VoiceMode 2026-10-20 WHY:
    /// Every interruption ends with a `cut` caption of what was actually heard. Grok finishes a reply's text well before its audio has played, so closing the growing caption at the interruption (the first version) usually sent nothing and clients showed the whole reply as heard (found by the phone thread).
    fn send_cut_caption(&mut self, provider_text: Option<String>) {
        let Some(cut) = self.cut_pending.take() else {
            return;
        };
        let text = provider_text
            .map(|text| text.trim().to_string())
            .filter(|text| !text.is_empty())
            .unwrap_or(cut.estimate);
        self.to_client(json!({
            "type": "caption",
            "role": "agent",
            "itemId": cut.item_id,
            "text": text,
            "final": true,
            "cut": true,
        }));
    }

    /// A microphone frame came: a gap the log reported is over.
    fn client_audio_arrived(&mut self) {
        let now = Instant::now();
        if std::mem::take(&mut self.diagnostics.gap_reported) {
            let gap = self
                .diagnostics
                .audio_at
                .map_or(0, |at| now.duration_since(at).as_millis() as u64);
            super::info(
                &self.state,
                "voiceAgent.clientAudioBack",
                json!({"client": self.diagnostics.client, "gapMs": gap}),
            );
        }
        self.diagnostics.audio_at = Some(now);
    }

    /// Logs once when an attached client that should be streaming its microphone (a Regular call
    /// unmuted, or a hold) has sent nothing for [`CLIENT_AUDIO_GAP`] after it had started to.
    fn watch_client_audio(&mut self, now: Instant) {
        let expecting = self.client.is_some()
            && if self.push_to_talk {
                self.talk.held()
            } else {
                !self.talk.muted() || self.talk.held()
            };
        let Some(at) = self.diagnostics.audio_at.filter(|_| expecting) else {
            return;
        };
        if self.diagnostics.gap_reported || now.duration_since(at) < CLIENT_AUDIO_GAP {
            return;
        }
        self.diagnostics.gap_reported = true;
        super::warn(
            &self.state,
            "voiceAgent.clientAudioStopped",
            json!({
                "client": self.diagnostics.client,
                "provider": self.provider.id(),
                "silentMs": now.duration_since(at).as_millis() as u64,
                "attaches": self.diagnostics.attaches,
                "pushToTalk": self.push_to_talk,
            }),
        );
    }

    async fn on_tick(&mut self) -> Result<(), Ended> {
        let now = Instant::now();
        self.watch_client_audio(now);
        self.give_sessions_context().await?;
        self.open_with_sessions(now).await?;
        if self.talk.wants_silence(now) {
            // A muted Regular call's hold ended: the provider hears the quiet it needs to end the turn.
            let silence = vec![0u8; TICK.as_millis() as usize * BYTES_PER_MS];
            let audio = base64::engine::general_purpose::STANDARD.encode(silence);
            self.provider_send(json!({"type": "input_audio_buffer.append", "audio": audio}))
                .await?;
        }
        if self
            .cut_pending
            .as_ref()
            .is_some_and(|cut| cut.deadline <= now)
        {
            self.send_cut_caption(None);
        }
        if self
            .voice_change
            .as_ref()
            .is_some_and(|change| change.deadline <= now)
        {
            let change = self.voice_change.take();
            if let Some(change) = change {
                self.voice_answer(&change.voice, "nextConversation", "noAnswer");
            }
        }
        if let Some((item_id, estimate, deadline)) = self.truncate_pending.clone() {
            if deadline <= now {
                self.truncate(item_id, estimate).await?;
            }
        }
        if self.create_at.is_some_and(|at| at <= now) {
            self.create_response_now().await?;
        }
        if self.client_state == "speaking" && !self.playing() && !self.response_active {
            let next = if self.pending_calls.is_empty() {
                "listening"
            } else {
                "toolRunning"
            };
            self.set_state(next);
        }
        if !self.announcements.is_empty() && self.quiet() && !self.words_waiting(now) {
            let lines: Vec<String> = self
                .announcements
                .drain(..)
                .map(|a| a.model_text.unwrap_or(a.text))
                .collect();
            self.provider_send(json!({
                "type": "conversation.item.create",
                "item": {"type": "message", "role": "user", "content": [{"type": "input_text", "text": prompt::announcement_message(&lines)}]},
            }))
            .await?;
            self.create_response_now().await?;
            self.announcing = true;
        }
        if let Some(since) = self.detached_since {
            if now.duration_since(since) >= DETACH_GRACE {
                return Err(Ended::Reason(
                    "detachedTooLong",
                    "No device reconnected to the conversation, so it was ended.".to_string(),
                ));
            }
        }
        if now.duration_since(self.last_talk) >= IDLE_HANGUP && self.quiet() {
            return Err(Ended::Reason(
                "idle",
                "Nobody talked for 5 minutes, so the conversation was ended.".to_string(),
            ));
        }
        Ok(())
    }

    async fn on_provider_event(&mut self, text: &str) -> Result<(), Ended> {
        let Ok(event) = serde_json::from_str::<Value>(text) else {
            return Ok(());
        };
        let kind = event
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let str_field = |key: &str| {
            event
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        if self.drops_event(kind, &event).await? {
            return Ok(());
        }
        match kind {
            "input_audio_buffer.speech_started" => {
                self.user_speaking = true;
                self.last_talk = Instant::now();
                self.memory.note_user_turn();
                // The user talks over a reply still being made: it stops at the provider too, so the
                // provider can answer this turn (`turn_unanswered`).
                if self.response_active {
                    self.provider_send(json!({"type": "response.cancel"}))
                        .await?;
                }
                self.stop_playback(true).await?;
                // The reply to this speech will see the tool results; a separate one would repeat it.
                if self.create_at.take().is_some() {
                    self.outputs_waiting = false;
                }
                self.set_state("userSpeaking");
            }
            "input_audio_buffer.speech_stopped" => {
                self.talk.speech_stopped();
                self.user_speaking = false;
                self.last_talk = Instant::now();
                // Waiting for the turn word: nothing is being thought about yet.
                self.set_state(if self.waits_for_word() {
                    "listening"
                } else {
                    "thinking"
                });
            }
            "conversation.item.input_audio_transcription.delta" => {
                let item_id = str_field("item_id");
                let caption = self.user_captions.entry(item_id.clone()).or_default();
                caption.push_str(&str_field("delta"));
                let text = caption.clone();
                self.to_client(json!({"type": "caption", "role": "user", "itemId": item_id, "text": text, "final": false}));
            }
            "conversation.item.input_audio_transcription.updated" => {
                let item_id = str_field("item_id");
                let text = str_field("transcript");
                self.to_client(json!({"type": "caption", "role": "user", "itemId": item_id, "text": text, "final": false}));
            }
            "conversation.item.input_audio_transcription.completed" => {
                let item_id = str_field("item_id");
                self.user_captions.remove(&item_id);
                let mut text = str_field("transcript").trim().to_string();
                let turn_word = if self.waits_for_word() {
                    turn_word::strip_turn_word(
                        &text,
                        &self.call_language.turn_words,
                        self.call_language.code,
                    )
                } else {
                    None
                };
                let ended = turn_word.is_some();
                if let Some(kept) = turn_word {
                    text = kept;
                } else if self.waits_for_word() && !text.is_empty() {
                    self.words_waiting_since = Some(Instant::now());
                }
                if !text.is_empty() {
                    self.to_client(json!({"type": "caption", "role": "user", "itemId": item_id, "text": text, "final": true}));
                }
                if ended {
                    self.heard_turn_word().await?;
                }
            }
            // While the call waits for the turn word, a committed turn is answered only once the
            // word is heard (`heard_turn_word`).
            "input_audio_buffer.committed" => {
                self.memory.note_user_turn();
                self.turn_unanswered = !self.waits_for_word();
            }
            "response.created" => {
                if self.responses_requested > 0 {
                    self.responses_requested -= 1;
                } else if self.waits_for_word() {
                    return self.unrequested_response(&event).await;
                }
                self.response_seq += 1;
                self.response_active = true;
                // This reply answers what is waiting: the user's turn, and any tool results.
                self.turn_unanswered = false;
                self.create_at = None;
                if self.client_state != "speaking" {
                    self.set_state("thinking");
                }
            }
            "response.output_audio.delta" | "response.audio.delta" => {
                let Ok(audio) =
                    base64::engine::general_purpose::STANDARD.decode(str_field("delta"))
                else {
                    return Ok(());
                };
                let item_id = str_field("item_id");
                let now = Instant::now();
                let ms = (audio.len() / BYTES_PER_MS) as u64;
                if !self.announcing {
                    self.last_talk = now;
                    self.memory.mark_reads_spoken(self.response_seq);
                }
                if self.item.as_ref().map(|item| item.item_id.as_str()) != Some(item_id.as_str()) {
                    self.item = Some(ItemAudio {
                        item_id: item_id.clone(),
                        audio_ms: 0,
                        audio_done: false,
                    });
                    // Only the reply being relayed can be cut from now on.
                    self.agent_texts.retain(|id, _| *id == item_id);
                    self.to_client(json!({"type": "audioStart", "itemId": item_id}));
                }
                if let Some(item) = &mut self.item {
                    item.audio_ms += ms;
                }
                self.audio_sent = true;
                if self.client.is_some() {
                    self.playback_end = self.playback_end.max(now)
                        + Duration::from_secs_f64(ms as f64 / 1000.0 / self.playback_rate);
                    if let Some((_, out)) = &self.client {
                        let _ = out.send(ClientFrame::Audio(Bytes::from(audio)));
                    }
                }
                self.set_state("speaking");
            }
            "response.output_audio.done" | "response.audio.done" => {
                let item_id = str_field("item_id");
                if let Some(item) = self.item.as_mut().filter(|item| item.item_id == item_id) {
                    item.audio_done = true;
                }
                self.to_client(json!({"type": "audioDone", "itemId": item_id}));
            }
            "response.output_audio_transcript.delta" | "response.audio_transcript.delta" => {
                let item_id = str_field("item_id");
                self.agent_texts
                    .entry(item_id.clone())
                    .or_default()
                    .push_str(&str_field("delta"));
                if self.cut_items.contains(&item_id) {
                    return Ok(());
                }
                if !self.announcing {
                    self.memory.mark_reads_spoken(self.response_seq);
                }
                let caption = self.agent_captions.entry(item_id.clone()).or_default();
                caption.push_str(&str_field("delta"));
                let text = caption.clone();
                self.to_client(json!({"type": "caption", "role": "agent", "itemId": item_id, "text": text, "final": false}));
            }
            "response.output_audio_transcript.done" | "response.audio_transcript.done" => {
                let item_id = str_field("item_id");
                let streamed = self.agent_captions.remove(&item_id).unwrap_or_default();
                let text = Some(str_field("transcript"))
                    .filter(|text| !text.trim().is_empty())
                    .unwrap_or(streamed);
                if !text.trim().is_empty() {
                    self.agent_texts.insert(item_id.clone(), text.clone());
                }
                if self.cut_items.contains(&item_id) {
                    return Ok(());
                }
                if !self.announcing && !text.trim().is_empty() {
                    self.memory.mark_reads_spoken(self.response_seq);
                }
                self.to_client(json!({"type": "caption", "role": "agent", "itemId": item_id, "text": text.trim(), "final": true}));
            }
            "session.updated" => {
                if let Some(change) = self.voice_change.take() {
                    // xAI's `session.updated` does not echo the voice; only a different one refuses.
                    match self.provider.session_voice(&event) {
                        Some(voice) if voice != change.voice => {
                            super::warn(
                                &self.state,
                                "voiceAgent.voiceChangeIgnored",
                                json!({"provider": self.provider.id(), "voice": change.voice, "sessionVoice": voice}),
                            );
                            self.voice_answer(&change.voice, "nextConversation", "refused");
                        }
                        _ => {
                            self.voice = change.voice.clone();
                            self.voice_answer(&change.voice, "now", "");
                        }
                    }
                }
            }
            "conversation.item.truncated" => {
                if self
                    .cut_pending
                    .as_ref()
                    .is_some_and(|cut| cut.item_id == str_field("item_id"))
                {
                    self.send_cut_caption(Some(str_field("transcript")));
                }
            }
            "response.function_call_arguments.done" => {
                self.start_tool(
                    str_field("call_id"),
                    str_field("name"),
                    str_field("arguments"),
                );
            }
            "response.done" => {
                self.response_active = false;
                self.announcing = false;
                // What the call has cost so far (xAI: seconds billed since it started).
                if let Some(billable) = event.pointer("/usage/billable_audio_seconds") {
                    self.to_client(json!({"type": "usage", "billableAudioSeconds": billable}));
                }
                // OpenAI also lists the reply's function calls here; start any not seen yet.
                let calls: Vec<(String, String, String)> = event
                    .pointer("/response/output")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter(|item| {
                        item.get("type").and_then(Value::as_str) == Some("function_call")
                    })
                    .map(|item| {
                        let field = |key: &str| {
                            item.get(key)
                                .and_then(Value::as_str)
                                .unwrap_or_default()
                                .to_string()
                        };
                        (field("call_id"), field("name"), field("arguments"))
                    })
                    .collect();
                for (call_id, name, arguments) in calls {
                    self.start_tool(call_id, name, arguments);
                }
                let status = event
                    .pointer("/response/status")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if status == "failed" {
                    let failure = json!({
                        "type": "response.done",
                        "error": event.pointer("/response/status_details/error").cloned().unwrap_or(Value::Null),
                    });
                    let report = self.provider.describe_error(&failure);
                    let message = if report.message == "The provider reported an error." {
                        "The provider could not answer.".to_string()
                    } else {
                        report.message.clone()
                    };
                    super::warn_error(
                        &self.state,
                        "voiceAgent.responseFailed",
                        &message,
                        report.details,
                    );
                    self.to_client(json!({"type": "error", "code": "providerError", "message": message, "fatal": false}));
                }
                self.schedule_response_after_tools();
                // A turn the user spoke while this reply ran got no reply of its own (the provider
                // refuses a second one): ask for it, unless the provider starts one in a moment.
                if self.turn_unanswered && self.create_at.is_none() && self.pending_calls.is_empty()
                {
                    self.create_at = Some(Instant::now() + UNANSWERED_TURN_GRACE);
                }
                if !self.playing() && self.pending_calls.is_empty() && self.create_at.is_none() {
                    self.set_state("listening");
                }
            }
            "error" => {
                let error = event.get("error").cloned().unwrap_or_else(|| event.clone());
                let code = error
                    .get("code")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let event_id = error
                    .get("event_id")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if let Some(change) = self
                    .voice_change
                    .take_if(|change| !event_id.is_empty() && change.event_id == event_id)
                {
                    let report = self.provider.describe_error(&event);
                    let mut details = report.details;
                    details["voice"] = json!(change.voice);
                    super::warn_error(
                        &self.state,
                        "voiceAgent.voiceChangeRefused",
                        &report.message,
                        details,
                    );
                    self.voice_answer(&change.voice, "nextConversation", "refused");
                    return Ok(());
                }
                // A reply gxserver asked for (a push-to-talk turn, a typed one, a tool follow-up) was
                // refused because another was still running: it is asked for again once that one
                // ends, or now when it already has. The provider may not confirm a manual commit
                // (`input_audio_buffer.committed`), so the refusal is what marks the turn.
                if code == "conversation_already_has_active_response" {
                    self.responses_requested = self.responses_requested.saturating_sub(1);
                    self.memory.unrequested_delivery_dropped(self.response_seq);
                    self.turn_unanswered = true;
                    if !self.response_active && self.create_at.is_none() {
                        self.create_at = Some(Instant::now() + UNANSWERED_TURN_GRACE);
                    }
                }
                // Cancelling a reply that just finished is harmless.
                if code != "response_cancel_not_active"
                    && code != "conversation_already_has_active_response"
                {
                    let message = super::warn_provider_error(
                        &self.state,
                        "voiceAgent.providerError",
                        self.provider,
                        &event,
                    )
                    .message;
                    self.to_client(json!({"type": "error", "code": "providerError", "message": message, "fatal": false}));
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// Continue: adds the remembered conversation as a `[Ghostex memory]` message (the way
    /// announcements go in) and asks for a reply, which recaps it in a sentence. Notes the
    /// read-out settings keep from the provider now are not added: the message says they are not
    /// used, and the clients are told nothing was continued (memory.rs, `notes_allowed`).
    async fn continue_memory(&mut self) -> Result<(), Ended> {
        let Some(remembered) = memory::read(&self.state.paths) else {
            self.to_client(json!({"type": "memory", "state": "none"}));
            return Ok(());
        };
        let allowed = memory::notes_allowed(&self.state.paths, &remembered);
        if !self.call_log.continued() {
            let text = if allowed {
                self.call_log.continue_with(remembered.read_out_omitted);
                memory::continue_message(&remembered)
            } else {
                memory::withheld_message()
            };
            self.last_talk = Instant::now();
            if self.response_active {
                self.provider_send(json!({"type": "response.cancel"}))
                    .await?;
            }
            self.stop_playback(false).await?;
            self.provider_send(json!({
                "type": "conversation.item.create",
                "item": {"type": "message", "role": "user", "content": [{"type": "input_text", "text": text}]},
            }))
            .await?;
            self.create_response_now().await?;
        }
        if self.call_log.continued() {
            self.to_client(
                json!({"type": "memory", "state": "continued", "memory": remembered.to_client()}),
            );
        } else {
            self.to_client(json!({"type": "memory", "state": "none"}));
        }
        Ok(())
    }

    /// The agent fetched the remembered conversation itself ("pick up where we left off"): the
    /// clients show `remembered` as continued, and this call's summary carries it forward.
    fn memory_recalled(&mut self, remembered: memory::Memory) {
        self.call_log.continue_with(remembered.read_out_omitted);
        self.to_client(
            json!({"type": "memory", "state": "continued", "memory": remembered.to_client()}),
        );
    }

    /// Reads the focused session's briefing in the background; it arrives as `Input::Briefing`.
    fn read_briefing(&self) {
        let Some(scope) = self.focus.clone() else {
            return;
        };
        let (state, memory, tx) = (self.state.clone(), self.memory.clone(), self.tx.clone());
        tokio::spawn(async move {
            let facts = tools::briefing(&state, &memory, &scope).await;
            let _ = tx.send(Input::Briefing(focus::briefing_message(
                &scope, &facts, false,
            )));
        });
    }

    /// The focused session finished its turn: reads its reply, which the model retells, and
    /// queues the announcement with it (`Input::AnnounceReady`). A chat that can't be read still
    /// announces the finished turn. In a call with a GBot, a turn that didn't answer the call is
    /// dropped (gbot_call/reply.rs).
    fn read_finished_reply(&self, mut announcement: Announcement) {
        let Some(scope) = self.focus.clone() else {
            return;
        };
        let (state, tx) = (self.state.clone(), self.tx.clone());
        tokio::spawn(async move {
            if let Some(bot) = scope.gbot.clone() {
                let ready =
                    super::gbot_call::finished_announcement(&state, &scope, &bot, announcement);
                if let Some(announcement) = ready.await {
                    let _ = tx.send(Input::AnnounceReady(announcement));
                }
                return;
            }
            let reply = tools::finished_reply(&state, &scope).await;
            announcement.model_text = Some(focus::finished_message(&scope, reply.as_deref()));
            let _ = tx.send(Input::AnnounceReady(announcement));
        });
    }

    /// A fresh session list: a focused call follows its session's title and threads, and tells
    /// the client and the model once when the session was closed. The call keeps going.
    fn follow_focus(&mut self, sessions: &[SessionInfo]) {
        let Some(scope) = self.focus.as_mut() else {
            return;
        };
        let was_closed = scope.closed;
        let changed = scope.refresh(sessions);
        let scope = scope.clone();
        self.memory.set_scope(Some(scope.clone()));
        if !changed {
            return;
        }
        registry::set_focus(&self.id, scope.to_client());
        self.to_client(json!({"type": "focus", "focus": scope.to_client()}));
        if scope.closed && !was_closed {
            self.to_client(json!({
                "type": "announcement",
                "text": format!("\"{}\" was closed.", scope.title),
                "kind": "sessionClosed",
                "projectId": scope.project_id,
                "sessionId": scope.session_id,
            }));
            self.announcements.push(Announcement {
                text: format!("\"{}\" was closed.", scope.title),
                kind: "sessionClosed",
                project_id: scope.project_id.clone(),
                session_id: scope.session_id.clone(),
                server_id: None,
                sub_thread: false,
                model_text: Some(focus::closed_message(&scope.title)),
            });
        }
    }

    /// The client's `focus` frame for a move (widening is applied in `on_input`): looks the
    /// session up and reads its briefing in the background, then arrives as
    /// `Input::FocusResolved`. Asking for the scope the call already has just answers it again.
    fn request_focus(&mut self, request: Option<String>) {
        let current = self.focus.as_ref().map(FocusScope::reference);
        let Some(reference) = request.filter(|reference| Some(reference) != current.as_ref())
        else {
            self.to_client(
                json!({"type": "focus", "focus": focus::client_view(self.focus.as_ref())}),
            );
            return;
        };
        let (state, memory, tx) = (self.state.clone(), self.memory.clone(), self.tx.clone());
        tokio::spawn(async move {
            let sessions = super::sessions::list_sessions_async(&state)
                .await
                .unwrap_or_default();
            let resolved = match FocusScope::from_sessions(&sessions, &reference) {
                Some(scope) => {
                    let facts = tools::briefing(&state, &memory, &scope).await;
                    let briefing = focus::briefing_message(&scope, &facts, true);
                    Ok((scope, briefing))
                }
                None => Err(reference),
            };
            let _ = tx.send(Input::FocusResolved(resolved));
        });
    }

    /// Sets the call's scope: resends the session configuration with the scope's instructions and
    /// tools (the way a voice change resends it), tells the client, and hands the model `message`
    /// (the briefing, or that the call is about all sessions now). `respond` asks for a reply when
    /// nothing else is going on; a tool's own follow-up reply covers it otherwise.
    async fn apply_scope(
        &mut self,
        scope: Option<FocusScope>,
        message: String,
        respond: bool,
    ) -> Result<(), Ended> {
        self.focus = scope;
        self.memory.set_scope(self.focus.clone());
        let focus_ref = self.focus.as_ref().map(FocusScope::reference);
        self.memory.clear_prompt_reads_except(focus_ref.as_deref());
        let view = focus::client_view(self.focus.as_ref());
        registry::set_focus(&self.id, view.clone());
        self.scope_changes += 1;
        // A call about all sessions again gets the whole session list; one about a session hears
        // no more of it.
        if self.focus.is_none() {
            self.sessions_context.model_restart(Instant::now());
        } else {
            self.sessions_context.model_stop();
        }
        let mut update = self.session_update.clone();
        // The new scope's instructions keep the call's language and, while the call waits for the
        // turn words, what the model is told about them (as the call started, socket.rs), and the
        // read-out settings as they are now.
        let mut instructions = prompt::instructions(self.focus.as_ref(), self.call_language.code);
        if self.wait_for_reply {
            instructions.push_str(&turn_word_instructions(&self.call_language.turn_words));
        }
        instructions.push_str(&super::read_out::ReadOut::read(&self.state.paths).instructions());
        update["session"]["instructions"] = json!(instructions);
        update["session"]["tools"] = tools::definitions(self.focus.as_ref());
        self.session_update = update.clone();
        // A voice change still waiting for its answer keeps its voice.
        if let Some(change) = &self.voice_change {
            update = self
                .provider
                .with_voice(&update, &change.voice, &change.event_id);
        } else {
            update["event_id"] = json!(format!("ghostex-scope-{}", self.scope_changes));
        }
        self.provider_send(update).await?;
        self.to_client(json!({"type": "focus", "focus": view}));
        // A call widened while nothing goes on gets the list ahead of the reply to widening; one
        // widened mid-reply or mid-tool gets it once the call is quiet (`give_sessions_context`).
        self.give_sessions_context().await?;
        if let Some(reference) = focus_ref.as_deref() {
            self.memory
                .mark_read_delivered(reference, self.delivery_response_seq());
        }
        self.add_scope_message(message, respond).await
    }

    /// Adds a `[Ghostex focus]` message to the conversation, and asks for a reply when `respond`
    /// and nobody is talking.
    async fn add_scope_message(&mut self, message: String, respond: bool) -> Result<(), Ended> {
        self.provider_send(json!({
            "type": "conversation.item.create",
            "item": {"type": "message", "role": "user", "content": [{"type": "input_text", "text": message}]},
        }))
        .await?;
        if respond && self.quiet() {
            self.create_response_now().await?;
        }
        Ok(())
    }

    /// Switches the conversation to `voice` when the provider can, else keeps it for the next
    /// conversation (the client saved it as the setting). Answers with a `voice` frame.
    async fn change_voice(&mut self, voice: String) -> Result<(), Ended> {
        let voice = voice.trim().to_ascii_lowercase();
        if !self.provider.voices().contains(&voice.as_str()) {
            self.to_client(json!({"type": "error", "code": "badRequest", "message": format!("{voice} is not a {} voice.", self.provider.label()), "fatal": false}));
            return Ok(());
        }
        if voice == self.voice {
            self.voice_change = None;
            self.voice_answer(&voice, "now", "");
            return Ok(());
        }
        if self.provider.voice_locked_after_audio() && self.audio_sent {
            self.voice_answer(&voice, "nextConversation", "providerLocksVoice");
            return Ok(());
        }
        self.voice_changes += 1;
        let event_id = format!("ghostex-voice-{}", self.voice_changes);
        let update = self
            .provider
            .with_voice(&self.session_update, &voice, &event_id);
        self.provider_send(update).await?;
        self.voice_change = Some(VoiceChange {
            voice,
            event_id,
            deadline: Instant::now() + VOICE_CHANGE_WAIT,
        });
        Ok(())
    }

    /// `applied` is `now` (the next words use `voice`) or `nextConversation` (this conversation
    /// keeps `current`); `reason` says why not now.
    fn voice_answer(&mut self, voice: &str, applied: &str, reason: &str) {
        if applied == "now" {
            self.session_update = self.provider.with_voice(&self.session_update, voice, "");
            if let Some(session) = self.session_update.as_object_mut() {
                session.remove("event_id");
            }
        }
        let current = self.voice.clone();
        self.to_client(json!({
            "type": "voice",
            "voice": voice,
            "current": current,
            "applied": applied,
            "reason": reason,
        }));
    }

    /// The saved call mode changed: the call switches now. The talk gate follows (a hold in progress
    /// is dropped), the provider's turn detection is switched with the call's own configuration, and
    /// the client hears `callMode` so its hold button and notice follow (`CDXC:VoiceMode 2026-11-10`
    /// at `talk_start`).
    async fn set_call_mode(&mut self, push_to_talk: bool) -> Result<(), Ended> {
        if self.push_to_talk == push_to_talk {
            return Ok(());
        }
        self.push_to_talk = push_to_talk;
        let dropped = self.talk.set_push_to_talk(push_to_talk) == Cancel::Cleared;
        self.session_update = self
            .provider
            .with_call_mode(&self.session_update, push_to_talk);
        if self.wait_for_reply {
            self.session_update = self
                .provider
                .waiting_for_turn_word(self.session_update.clone());
        }
        let update = self.session_update.clone();
        self.provider_send(update).await?;
        if push_to_talk || dropped {
            // What the microphone sent so far was for the other mode's turn.
            self.provider_send(json!({"type": "input_audio_buffer.clear"}))
                .await?;
            self.user_speaking = false;
        }
        self.last_talk = Instant::now();
        self.to_client(json!({
            "type": "callMode",
            "callMode": if push_to_talk { "pushToTalk" } else { "regular" },
        }));
        // CDXC:VoiceMode 2026-11-10 WHY: The phone's native call (GhostexVoice.swift / .kt, app 11.2.1) and the desktop's capture gate the microphone with the mode they read from `ready`, so after a switch to Regular they kept sending nothing until Talk was held, the very bug the user reported. Every client already takes the mode from `ready`, so the attached client gets `ready` again with the new mode: their microphone gates follow without a new app. The memory card is left out (the user already answered it) unless the call continued the last one, which keeps "Remembering last conversation".
        if let Some((_, out)) = &self.client {
            let memory = if !self.started_focused && self.call_log.continued() {
                memory::client_view(&self.state.paths)
            } else {
                Value::Null
            };
            let _ = out.send(ClientFrame::Json(self.ready_frame(true, memory)));
        }
        if self.client_state == "userSpeaking" {
            self.set_state("listening");
        }
        Ok(())
    }

    /// The `ready` frame a client gets when it attaches, and again when the call switches mode.
    fn ready_frame(&self, resumed: bool, memory: Value) -> Value {
        json!({
            "type": "ready",
            "conversationId": self.id,
            "provider": self.provider.id(),
            "voice": self.voice,
            "voiceOptions": self.provider.voices(),
            "callMode": if self.push_to_talk { "pushToTalk" } else { "regular" },
            // This gxserver switches a running call when the call mode is saved (`callMode` frames).
            "callModeLive": true,
            "resumed": resumed,
            "memoryContinued": !self.started_focused && self.call_log.continued(),
            "memory": memory,
            "focus": focus::client_view(self.focus.as_ref()),
            "idleHangupMs": IDLE_HANGUP.as_millis() as u64,
            "audio": {"encoding": "pcm16", "sampleRate": super::provider::SAMPLE_RATE, "channels": 1},
        })
    }

    /// Talk pressed. In a push-to-talk call, talking over the agent cuts its reply, as Stop does,
    /// then the microphone's audio collects in the provider's buffer until Talk is released. In a
    /// muted Regular call the hold only opens the microphone; the provider's turn detection does
    /// the rest (`talk.rs`).
    ///
    /// CDXC:VoiceMode 2026-11-10 DECISION:
    /// User: "I had push-to-talk selected, then switched to regular mode mid-conversation, and after that it kept forcing me to use hold-to-speak instead of regular. ... Please fix the mode switching so selecting regular from push-to-talk reliably switches the conversation to regular mode." Saving `voiceAgentCallMode` now switches every running call at once, both ways (`set_call_mode`), and the client is told with a `callMode` frame. Supersedes the 2026-10-21 rule that the mode is read when a call starts and never switched mid-call; the two modes themselves stay as the user set them then ("Let's just have two modes: push-to-talk and regular, and mention the pricing difference"), and mute is still a plain microphone mute in both.
    async fn talk_start(&mut self) -> Result<(), Ended> {
        match self.talk.press() {
            Press::Ignored => Ok(()),
            Press::RefusedMuted => {
                self.to_client(json!({"type": "talk", "event": "refused", "reason": "muted"}));
                Ok(())
            }
            Press::Unmute => {
                self.last_talk = Instant::now();
                Ok(())
            }
            Press::Talk => {
                if self.response_active {
                    self.provider_send(json!({"type": "response.cancel"}))
                        .await?;
                }
                self.stop_playback(true).await?;
                // The reply to this turn will see any tool results; a separate one would repeat it.
                if self.create_at.take().is_some() {
                    self.outputs_waiting = false;
                }
                self.provider_send(json!({"type": "input_audio_buffer.clear"}))
                    .await?;
                self.user_speaking = true;
                self.last_talk = Instant::now();
                self.set_state("userSpeaking");
                Ok(())
            }
        }
    }

    /// Talk released: a push-to-talk turn is committed and answered; a hold too short to hold any
    /// speech is dropped and the client told (`tooShort`).
    async fn talk_end(&mut self) -> Result<(), Ended> {
        let release = self.talk.release(Instant::now());
        self.apply_talk_release(release).await
    }

    async fn apply_talk_release(&mut self, release: Release) -> Result<(), Ended> {
        match release {
            Release::Ignored => Ok(()),
            Release::TooShort { clear } => {
                self.last_talk = Instant::now();
                if clear {
                    self.drop_held_turn().await?;
                }
                self.to_client(json!({"type": "talk", "event": "tooShort"}));
                Ok(())
            }
            Release::Unmuted => {
                self.last_talk = Instant::now();
                Ok(())
            }
            Release::Commit => {
                self.user_speaking = false;
                self.last_talk = Instant::now();
                self.memory.note_user_turn();
                self.provider_send(json!({"type": "input_audio_buffer.commit"}))
                    .await?;
                self.create_response_now().await
            }
        }
    }

    /// A recorded turn (`clip.rs`): it cuts a reply the agent is speaking, as Talk does, and is
    /// answered as soon as it is in. A push-to-talk call commits it; a Regular call's turn detection
    /// hears it end in the moment of silence after it. Mute wins, as for a hold.
    async fn clip_turn(&mut self, audio: Bytes) -> Result<(), Ended> {
        if self.talk.muted() {
            self.to_client(json!({"type": "talk", "event": "refused", "reason": "muted"}));
            return Ok(());
        }
        if audio.len() < MIN_CLIP_BYTES {
            self.to_client(json!({"type": "talk", "event": "tooShort"}));
            return Ok(());
        }
        if self.response_active {
            self.provider_send(json!({"type": "response.cancel"}))
                .await?;
        }
        self.stop_playback(true).await?;
        if self.create_at.take().is_some() {
            self.outputs_waiting = false;
        }
        self.provider_send(json!({"type": "input_audio_buffer.clear"}))
            .await?;
        self.last_talk = Instant::now();
        self.memory.note_user_turn();
        for piece in audio.chunks(CLIP_PIECE_BYTES) {
            let audio = base64::engine::general_purpose::STANDARD.encode(piece);
            self.provider_send(json!({"type": "input_audio_buffer.append", "audio": audio}))
                .await?;
        }
        // A recorded turn is a hold, so it ends the turn without the turn word too.
        if self.push_to_talk || self.waits_for_word() {
            self.user_speaking = false;
            self.words_waiting_since = None;
            self.provider_send(json!({"type": "input_audio_buffer.commit"}))
                .await?;
            return self.create_response_now().await;
        }
        let silence = vec![0u8; CLIP_TAIL_SILENCE_MS * BYTES_PER_MS];
        let audio = base64::engine::general_purpose::STANDARD.encode(silence);
        self.provider_send(json!({"type": "input_audio_buffer.append", "audio": audio}))
            .await
    }

    /// The user slid off the hold button: nothing they said is sent.
    async fn talk_cancel(&mut self) -> Result<(), Ended> {
        if self.talk.cancel() == Cancel::Cleared {
            self.drop_held_turn().await?;
            self.to_client(json!({"type": "talk", "event": "cancelled"}));
        }
        Ok(())
    }

    /// Forgets the audio of a hold that will not be answered.
    async fn drop_held_turn(&mut self) -> Result<(), Ended> {
        self.provider_send(json!({"type": "input_audio_buffer.clear"}))
            .await?;
        if self.push_to_talk {
            self.user_speaking = false;
            self.set_state("listening");
        }
        Ok(())
    }

    fn start_tool(&mut self, call_id: String, name: String, arguments: String) {
        if call_id.is_empty() || !self.seen_calls.insert(call_id.clone()) {
            return;
        }
        let args: Value = serde_json::from_str(&arguments).unwrap_or_else(|_| json!({}));
        let label = tools::label(
            &name,
            &args,
            self.focus.as_ref().map(|scope| scope.title.as_str()),
        );
        self.pending_calls.insert(call_id.clone());
        self.to_client(json!({"type": "tool", "phase": "started", "callId": call_id, "name": name, "label": label}));
        if !self.playing() {
            self.set_state("toolRunning");
        }
        let state = self.state.clone();
        let tx = self.tx.clone();
        let memory = self.memory.clone();
        tokio::spawn(async move {
            let run = super::approvals::run_in_call(state, memory, name.clone(), args, tx.clone());
            let outcome = super::tools::with_call_id(call_id.clone(), run).await;
            let _ = tx.send(Input::ToolDone {
                call_id,
                name,
                label,
                outcome,
            });
        });
    }
}

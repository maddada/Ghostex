//! Quick Compact (background compaction in the code) for a Native Claude chat: the summary is
//! written on a copy of the chat while the chat goes on, and the chat moves onto the copy at the
//! moment it would compact.
//!
//! CDXC:AgentProviders 2026-12-17 DECISION:
//! User, from the "Faster compactions: options" page (Q1826 "Port it, Experimental switch first",
//! Q1827 "Like T3: at 65% of the way"), after asking to bring T3 Code's new compaction "almost
//! exactly same to ghostex (much faster compactions)": Native Claude chats waited a median 80 s
//! for an automatic compaction and 55 s for /compact (522 measured on 2026-12-17), because Claude
//! Code's own background summary only runs in an interactive terminal. As in T3 Code, once a
//! reply ends with the chat at 65% of the way to Claude's compaction point, the host copies the
//! chat up to its newest finished row and runs Claude's own /compact on the copy in a second
//! Claude, started with the chat's flags so it hits the same prompt cache, and with Claude's own
//! background summary off. Before the next message the host moves the chat onto the copy when
//! that message would carry it past the compaction point (the last reply's growth added to the
//! size now), or at once for a bare /compact: it stops Claude, adds the rows written since the cut
//! to the copy word for word, and resumes the copy. Anything unexpected (a rewind, another model,
//! a compaction since, a copy that would not fit, a row it does not understand) drops the copy
//! and the chat compacts the normal way. Never when the account's own Claude settings say
//! `precomputeCompactionEnabled: false`. Each summary counts toward usage, even one that is never
//! used. Named Quick Compact and on by default since 2026-12-22 (Settings > Extensions > Beta,
//! `backgroundCompactionEnabled`; the user's words are in official_extensions.rs below).
//! A Claude Code that can load Ghostex's plugin takes the summary over itself since 2026-12-23,
//! also in the middle of a job and without a restart (claude_in_place_compaction.rs, where the
//! user's words are); the move by restart above is for an older one.
//! SEE-ALSO: server/src/acp/claude_prepared_compaction.rs (the transcript rules, ported from T3
//! Code, MIT), server/src/acp/driver_codex/ (Codex's own background compaction), packages/settings-catalog/src/data/official_extensions.rs (the switch).

use std::fs;
use std::sync::atomic::AtomicUsize;

use super::*;
use crate::acp::claude_in_place_compaction::{
    with_background_running_note, InPlace, Kept, Offer, Said,
};
use crate::acp::claude_prepared_compaction as rules;
use crate::acp::claude_prepared_compaction_stream as stream_rules;
use crate::acp::claude_quick_compact_lease::{
    acquire_chat_lock, default_lock_dir, LeaseError, DISK_RESERVE_BYTES,
};

/// The built-in extension id of the switch.
pub(crate) const FEATURE: &str = "backgroundCompaction";
/// A summary of a large chat takes a minute or two; one still running after this is stuck.
const PREPARE_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const WATCH_INTERVAL: Duration = Duration::from_millis(750);
/// How often a summary waiting for its compaction checks that Quick Compact is still on.
const SWITCH_CHECK_INTERVAL: Duration = Duration::from_secs(5);
/// After a summary failed in the middle of a job, how much further the chat must fill (a share of
/// the compaction point) before the next try, so a job never pays for one at every step.
const RETRY_GROWTH: f64 = 0.1;
/// The same where nothing was written, so nothing paid: the chat had no finished step to end the
/// summary at. Until 2026-12-30 that waited for [`RETRY_GROWTH`] as well, 37K tokens, which a busy
/// chat often no longer had before it compacted.
const NO_CUT_GROWTH: f64 = 0.02;

/// How far towards the size Ghostex compacts a coordinator at its summary is prepared.
///
/// CDXC:Coordinators 2026-12-26 WHY:
/// Ghostex compacted a coordinator from 200K then (server/coordinator_compaction.rs), below the
/// 239K where 65% of Claude's own 367K point starts a summary, so no coordinator ever had one
/// ready and its user waited the whole time (116 s on 2026-12-26). Later than 65%, because the
/// messages after the summary are kept word for word and count towards the next compaction: at 85%
/// about 30K tokens are left. 26K lasted five minutes or more in the 14 compactions measured, for a
/// summary that takes one to two minutes.
const COORDINATOR_START_RATIO: f64 = 0.85;

/// What the host knows about a chat's background compaction.
#[derive(Default)]
pub(super) struct BackgroundCompaction {
    /// The context size after each of the last two replies, newest last.
    usage: Vec<u64>,
    /// Claude's automatic compaction point, when it compacts automatically.
    threshold: Option<u64>,
    /// `completed_turns` when the context size was last read.
    checked_turns: u64,
    preparing: bool,
    preparing_since: Option<Instant>,
    /// Ghostex is about to compact this idle chat and wants its summary first ([`prepare_now`]).
    asked: Asked,
    /// What the plugin says about the compaction Claude is at, for the chat's label.
    said: Option<Said>,
    ready: Option<PreparedCopy>,
    /// The cut of the last copy started, so the same stretch is never summarized twice.
    tried_cut: Option<String>,
    /// The plugin's folders, when this chat's Claude was started with it.
    pub(super) in_place: Option<InPlace>,
    /// The size Ghostex itself compacts this chat at, for a coordinator ([`coordinator_point`]).
    ghostex_point: Option<u64>,
    /// The model `threshold` was read for.
    threshold_model: Option<String>,
    /// The live context size the last look in the middle of a job saw.
    checked_used: Option<u64>,
    /// The size to reach before trying again after a failure in the middle of a job.
    retry_at: Option<u64>,
    /// How often the chat compacted, so a summary started before a compaction is never used after.
    compactions: u64,
    /// Background shells and agents Claude has running (`background_tasks_changed`).
    pub(super) running_tasks: usize,
    /// The host is ending: the copy being prepared stops and is deleted.
    cancelled: Arc<AtomicBool>,
    /// Deferred copy deletions still running outside the session lock, so [`shut_down`] waits for
    /// them before exiting.
    pending_deletes: Arc<AtomicUsize>,
    /// Set if Claude reported far fewer tokens on a shortened copy than the chat held, forcing
    /// [`stream_rules::CopyScope::Full`] for this chat from then on.
    short_copy_disabled: bool,
}

/// How far a summary asked for by [`prepare_now`] is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Asked {
    #[default]
    No,
    /// The watcher starts it at its next look.
    Wanted,
    /// It was started, so the chat is not asked for another one.
    Tried,
}

/// How a chat came through a compaction.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Compacted {
    /// A summary was waiting in place.
    offered: bool,
    /// What the plugin said it did.
    said: Option<Said>,
}

#[derive(Clone, Debug)]
pub(super) struct PreparedCopy {
    source: String,
    copy: String,
    cut: String,
    path: PathBuf,
    model: Option<String>,
    effort: Option<String>,
    after_tokens: u64,
    tokens_at_cut: u64,
    /// Handed to the plugin: Claude moves onto it by itself, and the copy's file is gone.
    in_place: bool,
    /// True when the copy omitted pre-compaction history and therefore may only supply an
    /// in-place summary (never adopted as the chat's transcript on restart).
    in_place_only: bool,
    /// Base summary text extracted outside the session lock (without the running-tasks note).
    summary: Option<String>,
    /// Kept from an earlier host of this chat ([`take_kept`]).
    restored: bool,
}

/// A prepared copy file whose deletion was deferred until after the session state lock is dropped.
/// Holds an in-flight delete count so [`shut_down`] waits for removal before the host exits.
#[must_use]
#[derive(Debug)]
pub(super) struct CopyToDelete {
    path: PathBuf,
    cut: String,
    pending: Arc<AtomicUsize>,
}

impl CopyToDelete {
    pub(super) fn delete(self) {
        delete_copy(&self.path, &self.cut);
    }
}

impl Drop for CopyToDelete {
    fn drop(&mut self) {
        self.pending.fetch_sub(1, Ordering::AcqRel);
    }
}

impl BackgroundCompaction {
    fn schedule_delete(&self, path: PathBuf, cut: String) -> CopyToDelete {
        self.pending_deletes.fetch_add(1, Ordering::AcqRel);
        CopyToDelete {
            path,
            cut,
            pending: self.pending_deletes.clone(),
        }
    }
    /// Whether the running Claude takes a prepared summary over by itself.
    fn in_place_loaded(&self) -> bool {
        self.in_place.as_ref().is_some_and(InPlace::loaded)
    }

    /// How much of the transcript to copy: shortened from the last compaction only when the
    /// in-place plugin is loaded and shortened copies have not been disabled for this chat.
    fn copy_scope(&self) -> stream_rules::CopyScope {
        if self.in_place_loaded() && !self.short_copy_disabled {
            stream_rules::CopyScope::FromLastCompaction
        } else {
            stream_rules::CopyScope::Full
        }
    }

    /// Whether a job that fills `used` tokens on `model` is worth a look: far enough along, or
    /// Claude's compaction point for this model is not known yet.
    fn worth_a_look(&self, used: u64, model: Option<&str>) -> bool {
        if self.preparing || self.ready.is_some() || self.checked_used == Some(used) {
            return false;
        }
        if self.threshold_model.as_deref() != model || self.threshold_model.is_none() {
            return true;
        }
        self.due(used) && self.retry_at.is_none_or(|at| used >= at)
    }

    /// Whether a chat filling `used` tokens is far enough along to its next compaction, Claude's
    /// own or Ghostex's, to write the summary now.
    fn due(&self, used: u64) -> bool {
        self.threshold
            .is_some_and(|point| rules::should_prepare(used, point))
            || self
                .ghostex_point
                .is_some_and(|point| used as f64 >= COORDINATOR_START_RATIO * point as f64)
    }

    /// Claude compacted the chat, with the prepared summary or by itself: whatever was prepared
    /// belongs to the conversation before it. `used` is the size last seen, which stays until the
    /// next reply reports the new one. Any copy file left behind must be deleted after the state
    /// lock is dropped.
    pub(super) fn compacted(&mut self, used: Option<u64>) -> (Compacted, Option<CopyToDelete>) {
        let how = Compacted {
            offered: self.ready.as_ref().is_some_and(|ready| ready.in_place),
            said: self.in_place.as_ref().and_then(InPlace::said),
        };
        if let Some(in_place) = &self.in_place {
            in_place.forget_said();
        }
        self.said = None;
        self.asked = Asked::No;
        let stale = drop_ready(self);
        self.compactions += 1;
        self.usage.clear();
        self.tried_cut = None;
        self.retry_at = None;
        self.checked_used = used;
        (how, stale)
    }

    /// What the chat shows while Claude compacts it.
    pub(super) fn compacting_label(&self) -> &'static str {
        (self.said.and_then(Said::label)).unwrap_or("Compacting conversation")
    }

    /// A new Claude is about to start. `rewound`: on an earlier message than the summary covers.
    /// Any copy file dropped must be deleted after the state lock is dropped.
    pub(super) fn starting(&mut self, rewound: bool) -> Option<CopyToDelete> {
        let stale = if rewound { drop_ready(self) } else { None };
        self.running_tasks = 0;
        if let Some(in_place) = &self.in_place {
            in_place.starting();
        }
        stale
    }
}

fn read_settings() -> Option<Value> {
    crate::session_lifecycle::read_sidebar_settings(&crate::paths::get_gxserver_paths(None))
}

/// Whether Quick Compact is on (Settings > Extensions > Beta), as it is by default.
pub(crate) fn enabled() -> bool {
    ghostex_settings_catalog::built_in_extensions::enabled_in_value(
        read_settings().as_ref(),
        FEATURE,
    )
}

/// The size at which Ghostex compacts this chat by itself, when it is a coordinator.
fn coordinator_point() -> Option<u64> {
    if std::env::var(crate::coordinators::COORDINATOR_ROLE_ENV).as_deref() != Ok("coordinator") {
        return None;
    }
    let paths = crate::paths::get_gxserver_paths(None);
    let saved = crate::shared_settings_file::read_shared_settings(&paths);
    use crate::agents::claude_idle_compaction::{coordinator_compact_tokens, ClaudeCompaction};
    ClaudeCompaction::from_settings(saved.as_ref())
        .idle_compaction
        .then(|| coordinator_compact_tokens(saved.as_ref()))
        .flatten()
}

/// Whether the settings file itself says on, rather than the default: what a Codex chat needs where
/// Codex's own version would compact it earlier than usual (agents/codex_lean.rs).
pub(crate) fn saved_on() -> bool {
    enabled()
        && read_settings().is_some_and(|settings| {
            settings.get("backgroundCompactionEnabled") == Some(&Value::Bool(true))
        })
}

/// Whether the account's own Claude settings turn background summaries off
/// (`precomputeCompactionEnabled: false` in its settings, or the chat folder's).
fn claude_opted_out(
    cwd: &str,
    profile: &crate::acp::spec::AcpLaunchProfile,
    acp_envs: &[(String, String)],
) -> bool {
    let config_dir = crate::acp::claude_chrome::resolve_claude_config_dir(profile, acp_envs)
        .unwrap_or_else(|| crate::resume_lookup::home_dir().join(".claude"));
    let folder = Path::new(cwd).join(".claude");
    [
        config_dir.join("settings.json"),
        folder.join("settings.json"),
        folder.join("settings.local.json"),
    ]
    .iter()
    .filter_map(|path| fs::read_to_string(path).ok())
    .filter_map(|text| serde_json::from_str::<Value>(&text).ok())
    .any(|settings| settings.get("precomputeCompactionEnabled") == Some(&Value::Bool(false)))
}

/// Deletes a copy nobody uses. A file something else wrote to (the copy shows in Claude's own
/// session list, so a user can resume it) is left alone.
fn delete_copy(path: &Path, cut: &str) {
    if stream_rules::holds_only_the_copy_file(path, cut) {
        let _ = fs::remove_file(path);
    }
}

/// Before the host exits or becomes the terminal app: stops a copy still being prepared and
/// deletes the copies it made.
pub(super) fn shut_down(state: &Mutex<ClaudeState>) {
    let (cancelled, pending_deletes) = {
        let background = &lock(state).background;
        (
            background.cancelled.clone(),
            background.pending_deletes.clone(),
        )
    };
    cancelled.store(true, Ordering::Release);
    let deadline = Instant::now() + Duration::from_secs(3);
    while (lock(state).background.preparing || pending_deletes.load(Ordering::Acquire) > 0)
        && Instant::now() < deadline
    {
        thread::sleep(Duration::from_millis(50));
    }
    let (stale, in_place) = {
        let background = &mut lock(state).background;
        // The summary in place stays for the chat's next host (`InPlace::keep`).
        background.ready.take_if(|ready| ready.in_place);
        (drop_ready(background), background.in_place.clone())
    };
    if let Some(copy) = stale {
        copy.delete();
    }
    if let Some(in_place) = in_place {
        in_place.remove();
    }
}

#[must_use]
fn drop_ready(background: &mut BackgroundCompaction) -> Option<CopyToDelete> {
    let ready = background.ready.take()?;
    if let Some(in_place) = background.in_place.as_ref().filter(|_| ready.in_place) {
        in_place.withdraw();
        in_place.forget(&ready.source);
        None
    } else {
        Some(background.schedule_delete(ready.path, ready.cut))
    }
}

/// Starts this chat's Claude with the plugin that takes a prepared summary over in place, where
/// the installed Claude Code can load it. Returns the hand-over folder for its environment.
pub(super) fn add_plugin(
    background: &mut BackgroundCompaction,
    prog: &str,
    argv: &mut Vec<String>,
) -> Option<PathBuf> {
    if !enabled() || !crate::acp::claude_chrome::claude_cli_takes_hook_modules(Some(prog)) {
        return None;
    }
    if background.in_place.is_none() {
        let runtime = crate::paths::get_gxserver_paths(None).runtime_dir;
        background.in_place = InPlace::create(&runtime)
            .inspect_err(|err| eprintln!("[Claude Native] Quick Compact's plugin: {err}"))
            .ok();
    }
    let in_place = background.in_place.as_ref()?;
    // Ahead of Claude's own flags: an account wrapper's come before them, and the last ones take
    // several values.
    let at = argv.iter().position(|arg| arg == "--output-format")?;
    argv.splice(
        at..at,
        [
            "--plugin-dir".to_string(),
            in_place.plugin().to_string_lossy().into_owned(),
        ],
    );
    Some(in_place.folder().to_path_buf())
}

/// Offers the summary an earlier host of this chat left, for a Claude resumed on `session`: a chat
/// that was closed, restarted or updated after its summary was written does not wait for, or pay
/// for, a second one. The plugin still checks that it fits the conversation.
pub(super) fn take_kept(s: &mut ClaudeState, session: Option<&str>) {
    let (Some(in_place), Some(session), None) =
        (&s.background.in_place, session, &s.background.ready)
    else {
        return;
    };
    let Some(kept) = in_place.kept(session) else {
        return;
    };
    let ready = PreparedCopy {
        source: kept.offer.session.clone(),
        copy: String::new(),
        cut: kept.offer.cut.clone(),
        path: PathBuf::new(),
        model: kept.model,
        effort: kept.effort,
        after_tokens: kept.after_tokens,
        tokens_at_cut: kept.tokens_at_cut,
        in_place: true,
        in_place_only: true,
        summary: None,
        restored: true,
    };
    if !suits(s, &ready) {
        in_place.forget(session);
        return;
    }
    if in_place.offer(&kept.offer).is_ok() {
        s.background.ready = Some(ready);
    }
}

/// The chat was just put on another model or effort: a summary written for the one before is gone
/// before a `/compact` sent right behind the switch could take it.
pub(super) fn options_picked(state: &Mutex<ClaudeState>) {
    let (_, stale) = drop_left_behind(&mut lock(state));
    if let Some(copy) = stale {
        copy.delete();
    }
}

/// Ghostex is about to compact this idle chat (server/session_idle_compaction_sweep.rs): the
/// summary is written first, beside the chat, so a message sent meanwhile is answered at once and
/// the compaction itself takes a moment. `state`: `ready`, `preparing` (`forMs` long so far), or
/// `none` when this chat compacts the usual way.
pub(super) fn prepare_now(s: &mut ClaudeState) -> Value {
    let background = &mut s.background;
    if background.ready.is_some() {
        return json!({ "state": "ready" });
    }
    let can = !s.working && !s.compacting && s.child_pid != 0 && background.in_place_loaded();
    if can && !background.preparing && background.asked == Asked::No {
        background.asked = Asked::Wanted;
    }
    if background.preparing || (can && background.asked == Asked::Wanted) {
        let since = background.preparing_since.filter(|_| background.preparing);
        let ms = since.map_or(0, |since| since.elapsed().as_millis() as u64);
        return json!({ "state": "preparing", "forMs": ms });
    }
    json!({ "state": "none" })
}

/// Says in the host's log how the chat compacted. `row`: the compaction's own row id. One Claude
/// took over by itself is kept as Quick Compact's (chat_compactions.rs); a `/compact` that found
/// the summary waiting stays its sender's.
pub(super) fn report_compaction(
    how: Compacted,
    metadata: &Value,
    target: Option<&crate::acp::child_lifetime::ChildRecordTarget>,
    row: Option<&str>,
) {
    let ms = metadata.get("duration_ms").and_then(Value::as_u64);
    let Some(ms) = ms.filter(|_| how.offered || how.said.is_some()) else {
        return;
    };
    // Where the plugin could not say: writing a summary takes many seconds, taking one over
    // milliseconds.
    let took_over = (how.said).map_or(ms < 1_500, |said| said == Said::Took);
    if took_over {
        if metadata.get("trigger").and_then(Value::as_str) == Some("auto") {
            if let (Some(target), Some(row)) = (target, row) {
                keep_quick(target, vec![row.to_string()], false);
            }
        }
        println!("\r\n[Claude Native] Moved onto the summary prepared in the background, without a restart ({ms} ms).");
    } else {
        let why = (how.said.and_then(Said::why_written)).unwrap_or("the prepared one did not fit");
        println!(
            "\r\n[Claude Native] Claude wrote its own summary ({:.1}s): {why}.",
            ms as f64 / 1000.0
        );
    }
    let _ = std::io::stdout().flush();
}

/// Keeps whose compactions `rows` are, off the calling thread: it writes to gxserver's database.
fn keep_quick(
    target: &crate::acp::child_lifetime::ChildRecordTarget,
    rows: Vec<String>,
    asked: bool,
) {
    let (project, session) = (target.project_id.clone(), target.session_id.clone());
    thread::spawn(move || {
        crate::chat_compactions::record_quick(&project, &session, &rows, asked);
    });
}

/// The compaction records after the row `cut` in a prepared copy.
fn compaction_row_ids(copy: &str, cut: &str) -> Vec<String> {
    copy.lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .skip_while(|row| row.get("uuid").and_then(Value::as_str) != Some(cut))
        .filter(|row| row.get("subtype").and_then(Value::as_str) == Some("compact_boundary"))
        .filter_map(|row| row.get("uuid").and_then(Value::as_str).map(str::to_string))
        .collect()
}

/// Everything the watcher needs to start a copy the way the chat was started.
pub(super) struct Watcher {
    pub(super) spec: AcpAgentSpec,
    pub(super) parsed: HostArgs,
    pub(super) cwd: String,
    pub(super) state: Arc<Mutex<ClaudeState>>,
    pub(super) active_transport: Arc<Mutex<Option<Arc<ClaudeTransport>>>>,
    pub(super) shutting_down: Arc<AtomicBool>,
    pub(super) activity: ClaudeActivityReporter,
}

/// When the watcher looks at the chat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Look {
    /// A reply just ended.
    Reply,
    /// Ghostex asked for the summary of this idle chat ([`prepare_now`]).
    Asked,
    /// Claude is working and its context grew to this size. Only where it can take the summary
    /// over by itself: a chat moved by a restart moves between replies.
    Job(u64),
}

/// After each reply, and while Claude works on a long job: reads the chat's size and Claude's
/// compaction point, and starts a copy once the chat is far enough along.
pub(super) fn start_watcher(watcher: Watcher) {
    let watcher = Arc::new(watcher);
    let mut switch_checked = Instant::now();
    thread::spawn(move || loop {
        thread::sleep(WATCH_INTERVAL);
        if watcher.shutting_down.load(Ordering::Acquire) {
            return;
        }
        if hear_plugin(&mut lock(&watcher.state)) {
            watcher.activity.sync();
        }
        let (waiting, stale) = drop_left_behind(&mut lock(&watcher.state));
        if let Some(copy) = stale {
            copy.delete();
        }
        if waiting && switch_checked.elapsed() >= SWITCH_CHECK_INTERVAL {
            switch_checked = Instant::now();
            if !enabled() {
                let stale = drop_ready(&mut lock(&watcher.state).background);
                if let Some(copy) = stale {
                    copy.delete();
                }
            }
        }
        let Some(look) = next_look(&mut lock(&watcher.state)) else {
            continue;
        };
        if !enabled() {
            let stale = drop_ready(&mut lock(&watcher.state).background);
            if let Some(copy) = stale {
                copy.delete();
            }
            continue;
        }
        let Some(transport) = lock(&watcher.active_transport).clone() else {
            continue;
        };
        let Ok(context) = transport.control_request(
            json!({ "subtype": "get_context_usage" }),
            Duration::from_secs(15),
        ) else {
            continue;
        };
        let used = match look {
            Look::Reply | Look::Asked => context.get("totalTokens").and_then(Value::as_u64),
            Look::Job(used) => Some(used),
        };
        let threshold = (context.get("isAutoCompactEnabled") != Some(&Value::Bool(false)))
            .then(|| context.get("autoCompactThreshold").and_then(Value::as_u64))
            .flatten();
        let point = coordinator_point();
        let (start, stale) = start_summary(&mut lock(&watcher.state), look, used, threshold, point);
        if let Some(copy) = stale {
            copy.delete();
        }
        let Some(start) = start else {
            continue;
        };
        let watcher = watcher.clone();
        thread::spawn(move || {
            let started = Instant::now();
            // Whatever happens in there, a compaction waiting for this summary must hear its end.
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                prepare(
                    &watcher,
                    &start.source,
                    start.model.clone(),
                    start.effort.clone(),
                    start.read_only,
                    start.level,
                )
            }))
            .unwrap_or_else(|_| Err("it ended unexpectedly".to_string()));
            if let Some(line) = finish_summary(&watcher.state, &start, outcome, started.elapsed()) {
                println!("\r\n[Claude Native] {line}");
                let _ = std::io::stdout().flush();
            }
        });
    });
}

/// Notes what the plugin says about the compaction Claude is at; `true` when that is news.
fn hear_plugin(s: &mut ClaudeState) -> bool {
    let in_place = s.background.in_place.as_ref().filter(|_| s.compacting);
    let said = in_place.and_then(InPlace::said);
    std::mem::replace(&mut s.background.said, said) != said
}

/// Whether `ready` was written with the model and effort the chat is on.
///
/// CDXC:AgentProviders 2026-12-30 WHY:
/// One kept from before a restart carries the size limit of its model's context window (`Offer`):
/// taken over on a model with a smaller one, it could leave the chat too full to go on. So a model
/// or effort the new Claude is known to run counts at once, and only one not known yet does not
/// before the first reply. The same model can be named differently after a restart (`opus[1m]`,
/// `claude-opus-5-6[1m]`), which must not cost the chat its summary.
fn suits(s: &ClaudeState, ready: &PreparedCopy) -> bool {
    if s.current_model == ready.model && s.current_effort == ready.effort {
        return true;
    }
    if !ready.restored {
        return false;
    }
    let unknown_yet = s.completed_turns == 0;
    let model = match (s.current_model.as_deref(), ready.model.as_deref()) {
        (Some(now), Some(then)) => is_same_model(now, then),
        (None, _) => unknown_yet,
        (Some(_), None) => false,
    };
    model && (s.current_effort == ready.effort || (s.current_effort.is_none() && unknown_yet))
}

/// Whether both names mean one model with one context window.
fn is_same_model(a: &str, b: &str) -> bool {
    let long = |model: &str| model.trim().to_ascii_lowercase().ends_with("[1m]");
    let label = |model: &str| {
        crate::agent_model_catalog::resolve_acp_model("claude", Some(model), None, None)
            .map(|(_, label, _)| label)
    };
    a == b || (long(a) == long(b) && label(a).is_some_and(|name| label(b) == Some(name)))
}

/// Whether a summary waits in place; one written for another model or effort is dropped.
fn drop_left_behind(s: &mut ClaudeState) -> (bool, Option<CopyToDelete>) {
    let Some(ready) = s.background.ready.as_ref().filter(|ready| ready.in_place) else {
        return (false, None);
    };
    let current = suits(s, ready);
    let stale = if !current {
        drop_ready(&mut s.background)
    } else {
        None
    };
    (current, stale)
}

/// What the watcher looks at now, noting that it did.
fn next_look(s: &mut ClaudeState) -> Option<Look> {
    if s.child_pid == 0 {
        return None;
    }
    if !s.working {
        if !s.pending_requests.is_empty() {
            return None;
        }
        if s.completed_turns != s.background.checked_turns {
            s.background.checked_turns = s.completed_turns;
            return Some(Look::Reply);
        }
        let asked = s.background.asked == Asked::Wanted && !s.compacting;
        if !asked || !s.background.in_place_loaded() {
            return None;
        }
        s.background.asked = Asked::Tried;
        return Some(Look::Asked);
    }
    s.background.asked = Asked::No;
    let used = s.usage_used_tokens?;
    if s.compacting
        || !s.background.worth_a_look(used, s.current_model.as_deref())
        || !s.background.in_place_loaded()
    {
        return None;
    }
    s.background.checked_used = Some(used);
    Some(Look::Job(used))
}

/// A summary about to be written, and what must still hold when it is done.
struct Start {
    source: String,
    model: Option<String>,
    effort: Option<String>,
    read_only: bool,
    level: Option<AcpApprovalLevel>,
    compactions: u64,
    used: Option<u64>,
}

/// Notes the chat's size and compaction point; `Some` when a summary is to be written now.
fn start_summary(
    s: &mut ClaudeState,
    look: Look,
    used: Option<u64>,
    threshold: Option<u64>,
    ghostex_point: Option<u64>,
) -> (Option<Start>, Option<CopyToDelete>) {
    let model = s.current_model.clone();
    let background = &mut s.background;
    background.threshold = threshold;
    background.ghostex_point = ghostex_point;
    background.threshold_model = model.clone();
    let mut stale = None;
    if let Some(used) = used.filter(|_| look == Look::Reply) {
        // A compaction since the copy was cut leaves the copy behind, and one kept in place is of
        // no use to a Claude that came back without the plugin.
        let loaded = background.in_place_loaded();
        if background
            .ready
            .as_ref()
            .is_some_and(|ready| used < ready.tokens_at_cut || (ready.in_place && !loaded))
        {
            stale = drop_ready(background);
        }
        if background.usage.last().is_some_and(|last| used < *last) {
            background.usage.clear();
        }
        background.usage.push(used);
        if background.usage.len() > 2 {
            background.usage.remove(0);
        }
    }
    let rewinding = s.resume_session_at.is_some() || s.fresh_session_id.is_some();
    let wanted = !rewinding
        // A compaction that began since the look writes its own.
        && !s.compacting
        && !s.background.preparing
        && s.background.ready.is_none()
        && used.is_some_and(|used| look == Look::Asked || s.background.due(used));
    if !wanted {
        return (None, stale);
    }
    let Some(source) = s.native_session_id.clone() else {
        return (None, stale);
    };
    let start = Start {
        source,
        model,
        effort: s.current_effort.clone(),
        read_only: s.read_only,
        level: s.explicit_approval_level.then_some(s.approval_level),
        compactions: s.background.compactions,
        used,
    };
    s.background.preparing = true;
    s.background.preparing_since = Some(Instant::now());
    // A compaction that starts before it is done waits for it.
    if let Some(in_place) = &s.background.in_place {
        in_place.preparing(true);
    }
    (Some(start), stale)
}

/// Takes a finished summary over, unless the chat moved on without it, and deletes any unneeded
/// copy file only after releasing the session state lock.
fn finish_summary(
    state: &Mutex<ClaudeState>,
    start: &Start,
    outcome: Result<Option<PreparedCopy>, String>,
    took: Duration,
) -> Option<String> {
    let (line, to_delete) = finish_summary_locked(&mut lock(state), start, outcome, took);
    if let Some(copy) = to_delete {
        copy.delete();
    }
    line
}

/// State-only part of [`finish_summary`]: never reads, parses, or deletes the copy file while
/// holding the session state lock.
///
/// CDXC:AgentProviders 2026-12-29 WHY:
/// `hand_over` and `delete_copy` used to read and parse the whole copy (up to 1.7 GiB) while
/// holding `watcher.state`, blocking the chat host from answering requests. The summary is now
/// extracted once in `prepare` outside the lock, and copy cleanup runs after the lock drops.
fn finish_summary_locked(
    s: &mut ClaudeState,
    start: &Start,
    outcome: Result<Option<PreparedCopy>, String>,
    took: Duration,
) -> (Option<String>, Option<CopyToDelete>) {
    let finished = offer_summary(s, start, outcome, took);
    s.background.preparing = false;
    s.background.preparing_since = None;
    // Last: a compaction waiting for this goes on now, with the summary if it is in place.
    if let Some(in_place) = &s.background.in_place {
        in_place.preparing(false);
    }
    finished
}

/// Offers a finished summary to the chat's Claude, or keeps its copy for a restart.
fn offer_summary(
    s: &mut ClaudeState,
    start: &Start,
    outcome: Result<Option<PreparedCopy>, String>,
    took: Duration,
) -> (Option<String>, Option<CopyToDelete>) {
    let share = match &outcome {
        Ok(Some(_)) => None,
        Ok(None) => Some(NO_CUT_GROWTH),
        Err(_) => Some(RETRY_GROWTH),
    };
    if let Some(share) = share {
        let growth = s.background.threshold.unwrap_or(0) as f64 * share;
        s.background.retry_at = start.used.map(|used| used + growth as u64);
    }
    let mut ready = match outcome {
        Ok(Some(ready)) => ready,
        Ok(None) if s.background.cancelled.load(Ordering::Acquire) => return (None, None),
        Ok(None) => {
            let line = "Quick Compact: no finished step to end a new summary at yet; looking again as the chat grows.";
            return (Some(line.to_string()), None);
        }
        Err(err) => return (Some(format!("Quick Compact skipped: {err}")), None),
    };
    let still_current = s.native_session_id.as_deref() == Some(start.source.as_str())
        && s.current_model == ready.model
        && s.current_effort == ready.effort
        && s.background.compactions == start.compactions
        && s.background.ready.is_none()
        // Claude is compacting: the plugin waits for this one. Without it Claude writes its own,
        // which this one came too late for.
        && (!s.compacting || s.background.in_place_loaded())
        && !s.background.cancelled.load(Ordering::Acquire);
    if !still_current {
        return (
            None,
            Some(s.background.schedule_delete(ready.path, ready.cut)),
        );
    }
    // Guard against Claude Code failing to load the full active segment from a shortened copy:
    // if pre_tokens is under half of the chat's size, discard it and fall back to full copies.
    if ready.in_place_only {
        if let Some(used) = start
            .used
            .filter(|&used| used > 0 && ready.tokens_at_cut < used / 2)
        {
            s.background.short_copy_disabled = true;
            s.background.tried_cut = None;
            let growth = s.background.threshold.unwrap_or(0) as f64 * RETRY_GROWTH;
            s.background.retry_at = Some(used + growth as u64);
            return (
                Some(format!(
                    "Quick Compact skipped: shortened copy loaded only {} of {} tokens; falling back to full copies",
                    ready.tokens_at_cut, used
                )),
                Some(s.background.schedule_delete(ready.path, ready.cut)),
            );
        }
    }
    let to_delete = hand_over(&s.background, &mut ready);
    // A shortened copy omits pre-compaction history so it must never be adopted on restart; and
    // the copy says background work was lost, which is only true of a chat that restarts.
    if !ready.in_place && (ready.in_place_only || s.background.running_tasks > 0) {
        let to_delete =
            to_delete.unwrap_or_else(|| s.background.schedule_delete(ready.path, ready.cut));
        if ready.in_place_only {
            let growth = s.background.threshold.unwrap_or(0) as f64 * RETRY_GROWTH;
            s.background.retry_at = start.used.map(|used| used + growth as u64);
            return (
                Some(
                    "Quick Compact skipped: could not hand the shortened summary over in place"
                        .to_string(),
                ),
                Some(to_delete),
            );
        }
        return (None, Some(to_delete));
    }
    let line = format!(
        "Prepared a summary in the background ({:.1}s, {} to {} tokens).",
        took.as_secs_f64(),
        ready.tokens_at_cut,
        ready.after_tokens
    );
    s.background.ready = Some(ready);
    (Some(line), to_delete)
}

/// Gives the pre-extracted summary to the plugin where Claude loaded it, and returns the copy file
/// to delete once the session state lock is released. Otherwise the copy stays, for
/// [`apply_before_send`].
#[must_use]
fn hand_over(background: &BackgroundCompaction, ready: &mut PreparedCopy) -> Option<CopyToDelete> {
    let in_place = background.in_place.as_ref().filter(|it| it.loaded())?;
    // The lower point: a chat still near it after the move would compact again at once.
    let points = [background.threshold, background.ghostex_point];
    let threshold = points.into_iter().flatten().min()?;
    let base_summary = ready.summary.as_deref()?;
    let summary = with_background_running_note(base_summary, background.running_tasks > 0);
    let offer = Offer {
        session: ready.source.clone(),
        cut: ready.cut.clone(),
        summary,
        threshold,
    };
    if in_place.offer(&offer).is_ok() {
        ready.in_place = true;
        // For this chat's next Claude, whose background work will have ended with this one.
        let kept = Kept {
            offer: Offer {
                summary: base_summary.to_string(),
                ..offer
            },
            model: ready.model.clone(),
            effort: ready.effort.clone(),
            after_tokens: ready.after_tokens,
            tokens_at_cut: ready.tokens_at_cut,
        };
        if let Err(err) = in_place.keep(&kept) {
            eprintln!(
                "[Claude Native] Quick Compact could not keep the summary for a restart: {err}"
            );
        }
        return Some(background.schedule_delete(ready.path.clone(), ready.cut.clone()));
    }
    None
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|p| p.into_inner())
}

/// Copies the chat at its newest finished row and runs /compact on the copy in its own Claude.
/// `Ok(None)` when there is nothing to do yet (no cut, or this stretch was tried already).
fn prepare(
    watcher: &Watcher,
    source: &str,
    model: Option<String>,
    effort: Option<String>,
    read_only: bool,
    level: Option<AcpApprovalLevel>,
) -> Result<Option<PreparedCopy>, String> {
    let (cancelled, scope) = {
        let s = lock(&watcher.state);
        (s.background.cancelled.clone(), s.background.copy_scope())
    };
    if cancelled.load(Ordering::Acquire) {
        return Ok(None);
    }
    let source_path = crate::agent_transcripts::find_claude_transcript(source)
        .ok_or_else(|| "the chat's transcript was not found".to_string())?;
    let lock_dir = default_lock_dir();
    let mut lease = match acquire_chat_lock(&lock_dir, source) {
        Ok(lease) => Some(lease),
        Err(LeaseError::AlreadyPreparing) => {
            return Err("another Quick Compact is already preparing this chat".to_string());
        }
        Err(LeaseError::NotEnoughSpace {
            available,
            required,
        }) => {
            return Err(format!(
                "not enough free disk space ({} MiB available, {} MiB needed)",
                available / (1024 * 1024),
                required.div_ceil(1024 * 1024),
            ));
        }
        Err(LeaseError::Io(err)) => {
            eprintln!(
                "[Claude Native] Quick Compact lock unavailable ({err}); continuing without cross-host lock."
            );
            None
        }
    };
    let Some(plan) = stream_rules::plan_copy_file(&source_path, scope) else {
        return Ok(None);
    };
    if lock(&watcher.state).background.tried_cut.as_deref() == Some(plan.cut.as_str()) {
        return Ok(None);
    }
    let copy = uuid::Uuid::new_v4().to_string();
    let copy_path = source_path.with_file_name(format!("{copy}.jsonl"));
    let reserve_result = if let Some(lease) = lease.as_mut() {
        lease.reserve_disk_space(
            &source_path,
            &copy_path,
            plan.estimated_copy_bytes,
            DISK_RESERVE_BYTES,
            None,
        )
    } else {
        Err(LeaseError::Io("lock unavailable".to_string()))
    };
    match reserve_result {
        Ok(()) => {}
        Err(LeaseError::NotEnoughSpace {
            available,
            required,
        }) => {
            return Err(format!(
                "not enough free disk space ({} MiB available, {} MiB needed)",
                available / (1024 * 1024),
                required.div_ceil(1024 * 1024),
            ));
        }
        Err(LeaseError::AlreadyPreparing) => {
            return Err("another Quick Compact is already preparing this chat".to_string());
        }
        Err(LeaseError::Io(err)) => {
            if lease.is_some() {
                eprintln!(
                    "[Claude Native] Quick Compact budget lock unavailable ({err}); checking free space directly."
                );
            }
            let required = plan.estimated_copy_bytes.saturating_add(DISK_RESERVE_BYTES);
            if let Some(available) = crate::platform::disk_space::available_bytes(&source_path) {
                if available < required {
                    return Err(format!(
                        "not enough free disk space ({} MiB available, {} MiB needed)",
                        available / (1024 * 1024),
                        required.div_ceil(1024 * 1024),
                    ));
                }
            }
        }
    }
    {
        let mut s = lock(&watcher.state);
        if s.background.tried_cut.as_deref() == Some(plan.cut.as_str()) {
            return Ok(None);
        }
        s.background.tried_cut = Some(plan.cut.clone());
    }
    let launch = claude_launch(
        &watcher.spec,
        &watcher.parsed,
        &watcher.cwd,
        None,
        false,
        model.as_deref(),
        effort.as_deref(),
        read_only,
        level,
        &watcher.state,
    )?;
    if claude_opted_out(&watcher.cwd, &watcher.parsed.profile, &launch.acp_envs) {
        return Err("this account's Claude settings turn background summaries off".to_string());
    }
    if cancelled.load(Ordering::Acquire) {
        return Ok(None);
    }
    stream_rules::write_copy_from_plan(&source_path, &copy_path, &plan, &copy)
        .map_err(|err| err.to_string())?;
    let compacted = compact_copy(&watcher.cwd, launch, &copy, &cancelled);
    let (after_tokens, tokens_at_cut) = match compacted {
        Ok(tokens) => tokens,
        Err(err) => {
            delete_copy(&copy_path, &plan.cut);
            return Err(err);
        }
    };
    let Some(summary) =
        stream_rules::inspect_compacted_copy_file(&copy_path, &plan.cut, &copy, source)
    else {
        delete_copy(&copy_path, &plan.cut);
        return Err("Claude did not compact the copy".to_string());
    };
    Ok(Some(PreparedCopy {
        source: source.to_string(),
        copy,
        cut: plan.cut,
        path: copy_path,
        model,
        effort,
        after_tokens,
        tokens_at_cut,
        in_place: false,
        in_place_only: plan.shortened,
        summary,
        restored: false,
    }))
}

/// `settings_json` with Claude's own background summary turned off, so the copy does not prepare
/// a summary of its own.
fn without_precompute(argv: &mut Vec<String>) {
    let off = |mut settings: Map<String, Value>| {
        settings.insert("precomputeCompactionEnabled".to_string(), json!(false));
        Value::Object(settings).to_string()
    };
    if let Some(index) = argv.iter().position(|arg| arg == "--settings") {
        if let Some(value) = argv.get_mut(index + 1) {
            if let Ok(Value::Object(settings)) = serde_json::from_str::<Value>(value) {
                *value = off(settings);
                return;
            }
        }
    }
    argv.push("--settings".to_string());
    argv.push(off(Map::new()));
}

/// Runs `/compact` on the copy and returns its size after and before (`post_tokens`,
/// `pre_tokens` of the `compact_boundary`).
fn compact_copy(
    cwd: &str,
    launch: ClaudeLaunch,
    copy: &str,
    cancelled: &AtomicBool,
) -> Result<(u64, u64), String> {
    let ClaudeLaunch {
        acp_envs,
        prog,
        mut argv,
        ..
    } = launch;
    without_precompute(&mut argv);
    argv.push("--resume".to_string());
    argv.push(copy.to_string());
    let mut command = Command::new(&prog);
    if std::env::var_os("MCP_CONNECTION_NONBLOCKING").is_none()
        && !acp_envs
            .iter()
            .any(|(key, _)| key == "MCP_CONNECTION_NONBLOCKING")
    {
        command.env("MCP_CONNECTION_NONBLOCKING", "0");
    }
    let mut child = crate::acp::child_lifetime::end_with_host(&mut command)
        .env_remove(crate::acp::channel::ACP_CHANNEL_SECRET_ENV)
        .env_remove("CLAUDECODE")
        .envs(acp_envs)
        .env(PROMPT_SUGGESTION_ENV, "false")
        .args(&argv)
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|err| format!("could not start Claude for the copy: {err}"))?;
    let mut lifetime = crate::acp::child_lifetime::ChildLifetime::attach(&child, None);
    let result = read_compaction(&mut child, copy, cancelled);
    if let Some(stdin) = child.stdin.take() {
        drop(stdin);
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match child.try_wait() {
            Ok(Some(_)) | Err(_) => break,
            Ok(None) if Instant::now() >= deadline || cancelled.load(Ordering::Acquire) => {
                crate::acp::child_lifetime::force_kill_child(&mut child);
                break;
            }
            Ok(None) => thread::sleep(Duration::from_millis(50)),
        }
    }
    lifetime.cleanup();
    result
}

fn read_compaction(
    child: &mut Child,
    copy: &str,
    cancelled: &AtomicBool,
) -> Result<(u64, u64), String> {
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| "Claude's input was not available".to_string())?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "Claude's output was not available".to_string())?;
    let (tx, rx) = mpsc::channel::<Value>();
    thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if let Ok(message) = serde_json::from_str::<Value>(line.trim()) {
                if tx.send(message).is_err() {
                    break;
                }
            }
        }
    });
    let write = |stdin: &mut ChildStdin, message: Value| {
        writeln!(stdin, "{message}")
            .and_then(|()| stdin.flush())
            .map_err(|err| format!("could not write to Claude: {err}"))
    };
    write(
        &mut stdin,
        json!({ "type": "control_request", "request_id": "gx-init", "request": { "subtype": "initialize" } }),
    )?;
    write(
        &mut stdin,
        json!({
            "type": "user",
            "session_id": copy,
            "message": { "role": "user", "content": [{ "type": "text", "text": "/compact" }] },
        }),
    )?;
    let deadline = Instant::now() + PREPARE_TIMEOUT;
    let mut tokens: Option<(Option<u64>, Option<u64>)> = None;
    let mut notified = false;
    loop {
        if cancelled.load(Ordering::Acquire) {
            return Err("the chat closed".to_string());
        }
        let message = match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(message) => message,
            Err(mpsc::RecvTimeoutError::Timeout) if Instant::now() < deadline => continue,
            Err(_) => return Err("Claude did not finish compacting the copy".to_string()),
        };
        match message.get("type").and_then(Value::as_str) {
            Some("control_request") => {
                // The copy only compacts; it never runs a tool.
                if let Some(id) = message.get("request_id").and_then(Value::as_str) {
                    let _ = write(
                        &mut stdin,
                        json!({
                            "type": "control_response",
                            "response": {
                                "subtype": "success",
                                "request_id": id,
                                "response": { "behavior": "deny", "message": "Not available while compacting." },
                            },
                        }),
                    );
                }
            }
            Some("system") => match message.get("subtype").and_then(Value::as_str) {
                Some("compact_boundary") => {
                    let metadata = &message["compact_metadata"];
                    tokens = Some((
                        metadata.get("post_tokens").and_then(Value::as_u64),
                        metadata.get("pre_tokens").and_then(Value::as_u64),
                    ));
                }
                Some("task_notification") => notified = true,
                _ => {}
            },
            Some("result") => {
                let ok = message.get("subtype").and_then(Value::as_str) == Some("success")
                    && message.get("is_error") != Some(&Value::Bool(true));
                // A copy that inherits a background job first answers its notification in a turn
                // of its own; /compact runs after that turn's result.
                if notified && tokens.is_none() && ok {
                    notified = false;
                    continue;
                }
                if !ok {
                    return Err("Claude could not compact the copy".to_string());
                }
                return match tokens {
                    Some((Some(after), Some(before))) => Ok((after, before)),
                    Some(_) => Err("Claude did not report the copy's size".to_string()),
                    None => Err("Claude found nothing to compact".to_string()),
                };
            }
            _ => {}
        }
    }
}

/// The copy's file as the chat takes it over: the summary, the chat's rows since the cut and the
/// chat's own title. `None` when the chat no longer continues from the cut.
fn adopted_copy(ready: &PreparedCopy) -> Option<String> {
    let source = crate::agent_transcripts::find_claude_transcript(&ready.source)?;
    rules::adopted_copy(
        &fs::read_to_string(source).ok()?,
        &fs::read_to_string(&ready.path).ok()?,
        &ready.cut,
        &ready.source,
        &ready.copy,
    )
}

fn replace_file(path: &Path, text: &str) -> std::io::Result<()> {
    let next = path.with_extension("jsonl.ghostex-tmp");
    fs::write(&next, text)
        .and_then(|()| fs::rename(&next, path))
        .inspect_err(|_| {
            let _ = fs::remove_file(&next);
        })
}

/// What [`apply_before_send`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Applied {
    /// Nothing: send the message as usual.
    No,
    /// The message was a bare /compact and the chat is now on the summarized copy.
    Compacted,
    /// The chat is now on the summarized copy; send the message there.
    Switched,
}

/// Before a message goes out on an idle chat: moves the chat onto its prepared copy when the
/// message would carry it past the compaction point, or when it is a bare /compact.
#[allow(clippy::too_many_arguments)]
pub(super) fn apply_before_send(
    proc: &mut ClaudeProcess,
    spec: &AcpAgentSpec,
    parsed: &HostArgs,
    cwd: &str,
    spool_session_id: &str,
    record_target: Option<&crate::acp::child_lifetime::ChildRecordTarget>,
    state: &Arc<Mutex<ClaudeState>>,
    turn_notify: &Arc<Condvar>,
    activity: &ClaudeActivityReporter,
    mode_sync_lock: &Arc<Mutex<()>>,
    child_pid: &Arc<AtomicU32>,
    active_transport: &Arc<Mutex<Option<Arc<ClaudeTransport>>>>,
    process_gen: &Arc<AtomicU64>,
    text: &str,
    has_images: bool,
) -> Applied {
    let started = Instant::now();
    let message = rules::MessageKind::of(text, has_images);
    let (candidate, stale) = {
        let mut s = lock(state);
        let Some(ready) = s.background.ready.clone() else {
            return Applied::No;
        };
        let current = s.native_session_id.as_deref() == Some(ready.source.as_str())
            && suits(&s, &ready)
            && s.resume_session_at.is_none()
            && s.fresh_session_id.is_none();
        if !current || !enabled() {
            (None, drop_ready(&mut s.background))
        } else if ready.in_place || ready.in_place_only || s.background.running_tasks > 0 {
            // Claude moves onto an in-place summary by itself, a shortened copy cannot replace
            // the full transcript, and restarting would end running background tasks.
            (None, None)
        } else {
            let usage = &s.background.usage;
            let decision = rules::apply_decision(
                message,
                usage.last().copied(),
                usage
                    .len()
                    .checked_sub(2)
                    .and_then(|i| usage.get(i))
                    .copied(),
                s.background.threshold,
                ready.after_tokens,
                ready.tokens_at_cut,
            );
            match decision {
                rules::ApplyDecision::Later => (None, None),
                rules::ApplyDecision::DoesNotFit => (None, drop_ready(&mut s.background)),
                rules::ApplyDecision::Command | rules::ApplyDecision::Due => (Some(ready), None),
            }
        }
    };
    if let Some(copy) = stale {
        copy.delete();
    }
    let Some(candidate) = candidate else {
        return Applied::No;
    };
    // Checked outside the session lock before Claude stops, so a copy the chat has left behind
    // costs no restart; read again below, because Claude can still write a row while it ends.
    if adopted_copy(&candidate).is_none() {
        let stale = {
            let mut s = lock(state);
            if s.background
                .ready
                .as_ref()
                .is_some_and(|ready| ready.copy == candidate.copy)
            {
                drop_ready(&mut s.background)
            } else {
                None
            }
        };
        if let Some(copy) = stale {
            copy.delete();
        }
        return Applied::No;
    }
    let ready = {
        let mut s = lock(state);
        let still_ready = s.background.ready.as_ref().is_some_and(|ready| {
            ready.copy == candidate.copy && !ready.in_place && !ready.in_place_only
        });
        let current = s.native_session_id.as_deref() == Some(candidate.source.as_str())
            && s.current_model == candidate.model
            && s.current_effort == candidate.effort
            && s.resume_session_at.is_none()
            && s.fresh_session_id.is_none()
            && s.background.running_tasks == 0
            && !s.compacting
            && !s.working
            && s.pending_requests.is_empty();
        if !still_ready || !current || !enabled() {
            return Applied::No;
        }
        s.background.ready = None;
        if message == rules::MessageKind::Compact {
            // The move is this command's whole turn.
            s.working = true;
            s.turn_is_command = true;
            s.turn_ran_no_model = false;
            s.last_turn_interrupted = false;
            s.turn_interrupt_requested = false;
            s.last_turn_stop_error = None;
            s.last_auth_error = None;
            s.last_error = None;
        }
        s.compacting = true;
        s.compacting_started_at = Some(now_iso_rfc3339());
        candidate
    };
    activity.sync();
    process_gen.fetch_add(1, Ordering::AcqRel);
    *lock(active_transport) = None;
    stop_claude_gracefully(
        &proc.transport,
        &mut proc.child,
        &mut proc.lifetime,
        child_pid,
    );
    lock(state).child_pid = 0;
    let written = adopted_copy(&ready).filter(|text| replace_file(&ready.path, text).is_ok());
    let restart = |session: &str, proc: &mut ClaudeProcess| {
        lock(state).native_session_id = Some(session.to_string());
        restart_claude_after_stop(
            proc,
            spec,
            parsed,
            cwd,
            spool_session_id,
            record_target,
            state,
            turn_notify,
            activity,
            mode_sync_lock,
            child_pid,
            active_transport,
            process_gen,
        )
    };
    let switched = written.is_some() && restart(&ready.copy, proc).is_ok();
    if !switched {
        match &written {
            // Filled with the chat's own rows by now, so it is no longer only a copy: it goes
            // only while nothing was added to it.
            Some(text) => {
                if fs::read_to_string(&ready.path).is_ok_and(|now| now == *text) {
                    let _ = fs::remove_file(&ready.path);
                }
            }
            None => delete_copy(&ready.path, &ready.cut),
        }
        if let Err(err) = restart(&ready.source, proc) {
            eprintln!(
                "[Claude Native] Could not resume the chat after background compaction: {err}"
            );
            lock(state).child_exited = true;
        }
    }
    {
        let mut s = lock(state);
        s.compacting = false;
        s.compacting_started_at = None;
        if switched {
            s.background.usage.clear();
            s.usage_used_tokens = None;
            s.resumed_size = None;
        }
        if message == rules::MessageKind::Compact {
            s.working = false;
            s.turn_ran_no_model = true;
            if switched {
                s.completed_turns = s.completed_turns.wrapping_add(1);
            }
        }
    }
    activity.sync();
    if let (true, Some(target), Some(copy)) = (switched, record_target, &written) {
        keep_quick(
            target,
            compaction_row_ids(copy, &ready.cut),
            message == rules::MessageKind::Compact,
        );
    }
    if !switched {
        println!("\r\n[Claude Native] The summary prepared in the background could not be used; compacting the usual way.");
        let _ = std::io::stdout().flush();
        return Applied::No;
    }
    println!(
        "\r\n[Claude Native] Switched to the summary prepared in the background ({:.1}s).",
        started.elapsed().as_secs_f64()
    );
    let _ = std::io::stdout().flush();
    if message == rules::MessageKind::Compact {
        Applied::Compacted
    } else {
        Applied::Switched
    }
}

#[cfg(test)]
#[path = "driver_claude_background_compaction_tests.rs"]
mod tests;

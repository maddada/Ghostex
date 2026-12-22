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
//! SEE-ALSO: server/src/acp/claude_prepared_compaction.rs (the transcript rules, ported from T3
//! Code, MIT), server/src/acp/driver_codex.rs (Codex's own background compaction), packages/settings-catalog/src/data/official_extensions.rs (the switch).

use std::fs;

use super::*;
use crate::acp::claude_prepared_compaction as rules;

/// The built-in extension id of the switch.
pub(crate) const FEATURE: &str = "backgroundCompaction";
/// A summary of a large chat takes a minute or two; one still running after this is stuck.
const PREPARE_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const WATCH_INTERVAL: Duration = Duration::from_millis(750);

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
    ready: Option<PreparedCopy>,
    /// The cut of the last copy started, so the same stretch is never summarized twice.
    tried_cut: Option<String>,
    /// Background shells and agents Claude has running (`background_tasks_changed`).
    pub(super) running_tasks: usize,
    /// The host is ending: the copy being prepared stops and is deleted.
    cancelled: Arc<AtomicBool>,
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
    if fs::read_to_string(path).is_ok_and(|text| rules::holds_only_the_copy(&text, cut)) {
        let _ = fs::remove_file(path);
    }
}

/// Before the host exits or becomes the terminal app: stops a copy still being prepared and
/// deletes the copies it made.
pub(super) fn shut_down(state: &Mutex<ClaudeState>) {
    lock(state)
        .background
        .cancelled
        .store(true, Ordering::Release);
    let deadline = Instant::now() + Duration::from_secs(3);
    while lock(state).background.preparing && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(50));
    }
    drop_ready(&mut lock(state).background);
}

fn drop_ready(background: &mut BackgroundCompaction) {
    if let Some(ready) = background.ready.take() {
        delete_copy(&ready.path, &ready.cut);
    }
}

/// Everything the watcher needs to start a copy the way the chat was started.
pub(super) struct Watcher {
    pub(super) spec: AcpAgentSpec,
    pub(super) parsed: HostArgs,
    pub(super) cwd: String,
    pub(super) state: Arc<Mutex<ClaudeState>>,
    pub(super) active_transport: Arc<Mutex<Option<Arc<ClaudeTransport>>>>,
    pub(super) shutting_down: Arc<AtomicBool>,
}

/// After each reply: reads the chat's size and Claude's compaction point, and starts a copy once
/// the chat is far enough along.
pub(super) fn start_watcher(watcher: Watcher) {
    let watcher = Arc::new(watcher);
    thread::spawn(move || loop {
        thread::sleep(WATCH_INTERVAL);
        if watcher.shutting_down.load(Ordering::Acquire) {
            return;
        }
        let ready_turn = {
            let mut s = lock(&watcher.state);
            let idle = !s.working && s.pending_requests.is_empty() && s.child_pid != 0;
            if !idle || s.completed_turns == s.background.checked_turns {
                None
            } else {
                s.background.checked_turns = s.completed_turns;
                Some(())
            }
        };
        if ready_turn.is_none() {
            continue;
        }
        if !enabled() {
            drop_ready(&mut lock(&watcher.state).background);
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
        let used = context.get("totalTokens").and_then(Value::as_u64);
        let threshold = (context.get("isAutoCompactEnabled") != Some(&Value::Bool(false)))
            .then(|| context.get("autoCompactThreshold").and_then(Value::as_u64))
            .flatten();
        let start = {
            let mut s = lock(&watcher.state);
            let background = &mut s.background;
            background.threshold = threshold;
            if let Some(used) = used {
                // A compaction since the copy was cut leaves the copy behind.
                if background
                    .ready
                    .as_ref()
                    .is_some_and(|ready| used < ready.tokens_at_cut)
                {
                    drop_ready(background);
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
                && !s.background.preparing
                && s.background.ready.is_none()
                && used
                    .zip(threshold)
                    .is_some_and(|(used, threshold)| rules::should_prepare(used, threshold));
            if wanted {
                s.background.preparing = true;
            }
            wanted.then(|| {
                (
                    s.native_session_id.clone(),
                    s.current_model.clone(),
                    s.current_effort.clone(),
                    s.read_only,
                    s.explicit_approval_level.then_some(s.approval_level),
                )
            })
        };
        let (source, model, effort, read_only, level) = match start {
            Some((Some(source), model, effort, read_only, level)) => {
                (source, model, effort, read_only, level)
            }
            Some(_) => {
                lock(&watcher.state).background.preparing = false;
                continue;
            }
            None => continue,
        };
        let watcher = watcher.clone();
        thread::spawn(move || {
            let started = Instant::now();
            let outcome = prepare(&watcher, &source, model, effort, read_only, level);
            let mut s = lock(&watcher.state);
            match outcome {
                Ok(Some(ready)) => {
                    let still_current = s.native_session_id.as_deref() == Some(source.as_str())
                        && s.current_model == ready.model
                        && s.current_effort == ready.effort;
                    if still_current
                        && s.background.ready.is_none()
                        && !s.background.cancelled.load(Ordering::Acquire)
                    {
                        println!(
                            "\r\n[Claude Native] Prepared a summary in the background ({:.1}s, {} to {} tokens).",
                            started.elapsed().as_secs_f64(),
                            ready.tokens_at_cut,
                            ready.after_tokens
                        );
                        s.background.ready = Some(ready);
                    } else {
                        delete_copy(&ready.path, &ready.cut);
                    }
                }
                Ok(None) => {}
                Err(err) => {
                    println!("\r\n[Claude Native] Quick Compact skipped: {err}");
                }
            }
            s.background.preparing = false;
            let _ = std::io::stdout().flush();
        });
    });
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|p| p.into_inner())
}

/// Copies the chat at its newest finished row and runs /compact on the copy in its own Claude.
/// `Ok(None)` when there is nothing to do (no cut, or this stretch was tried already).
fn prepare(
    watcher: &Watcher,
    source: &str,
    model: Option<String>,
    effort: Option<String>,
    read_only: bool,
    level: Option<AcpApprovalLevel>,
) -> Result<Option<PreparedCopy>, String> {
    let source_path = crate::agent_transcripts::find_claude_transcript(source)
        .ok_or_else(|| "the chat's transcript was not found".to_string())?;
    let source_text = fs::read_to_string(&source_path).map_err(|err| err.to_string())?;
    let Some(cut) = rules::cut_point(&source_text) else {
        return Ok(None);
    };
    let cancelled = {
        let mut s = lock(&watcher.state);
        if s.background.tried_cut.as_deref() == Some(cut.as_str()) {
            return Ok(None);
        }
        s.background.tried_cut = Some(cut.clone());
        s.background.cancelled.clone()
    };
    let copy = uuid::Uuid::new_v4().to_string();
    let copy_path = source_path.with_file_name(format!("{copy}.jsonl"));
    let rows = rules::copy_rows(&source_text, &cut, &copy)
        .ok_or_else(|| "the chat's transcript could not be copied".to_string())?;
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
    if claude_opted_out(&watcher.cwd, &watcher.parsed.profile, &launch.acp_envs)
        || cancelled.load(Ordering::Acquire)
    {
        return Ok(None);
    }
    fs::write(&copy_path, rows).map_err(|err| err.to_string())?;
    let compacted = compact_copy(&watcher.cwd, launch, &copy, &cancelled);
    let (after_tokens, tokens_at_cut) = match compacted {
        Ok(tokens) => tokens,
        Err(err) => {
            delete_copy(&copy_path, &cut);
            return Err(err);
        }
    };
    let copy_text = fs::read_to_string(&copy_path).unwrap_or_default();
    if !rules::is_unused_compacted_copy(&copy_text, &cut) {
        delete_copy(&copy_path, &cut);
        return Err("Claude did not compact the copy".to_string());
    }
    Ok(Some(PreparedCopy {
        source: source.to_string(),
        copy,
        cut,
        path: copy_path,
        model,
        effort,
        after_tokens,
        tokens_at_cut,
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
    let ready = {
        let mut s = lock(state);
        let Some(ready) = s.background.ready.clone() else {
            return Applied::No;
        };
        let current = s.native_session_id.as_deref() == Some(ready.source.as_str())
            && s.current_model == ready.model
            && s.current_effort == ready.effort
            && s.resume_session_at.is_none()
            && s.fresh_session_id.is_none();
        if !current || !enabled() {
            drop_ready(&mut s.background);
            return Applied::No;
        }
        // The move restarts Claude, which would end them; Claude compacts in place instead.
        if s.background.running_tasks > 0 {
            return Applied::No;
        }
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
            rules::ApplyDecision::Later => return Applied::No,
            rules::ApplyDecision::DoesNotFit => {
                drop_ready(&mut s.background);
                return Applied::No;
            }
            rules::ApplyDecision::Command | rules::ApplyDecision::Due => {}
        }
        // Checked before Claude stops, so a copy the chat has left behind costs no restart; read
        // again below, because Claude can still write a row while it ends.
        if adopted_copy(&ready).is_none() {
            drop_ready(&mut s.background);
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
        ready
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

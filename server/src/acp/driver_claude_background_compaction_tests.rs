use super::*;

const POINT: u64 = 100_000;

/// A chat in the middle of a job at `used` tokens, whose Claude loaded the plugin.
fn job(root: &Path, used: u64) -> ClaudeState {
    let mut s = ClaudeState::new(
        None,
        false,
        root.to_path_buf(),
        Vec::new(),
        Some("claude-opus-5-6".to_string()),
        Some("high".to_string()),
    );
    let in_place = InPlace::create(root).unwrap();
    fs::write(in_place.folder().join("loaded"), "1").unwrap();
    s.background.in_place = Some(in_place);
    s.child_pid = 1;
    s.working = true;
    s.native_session_id = Some("chat".to_string());
    s.usage_used_tokens = Some(used);
    s
}

/// One look by the watcher, with Claude's compaction point at [`POINT`].
fn look(s: &mut ClaudeState) -> Option<Start> {
    let Some(Look::Job(used)) = next_look(s) else {
        return None;
    };
    let (start, stale) = start_summary(s, Look::Job(used), Some(used), Some(POINT), None);
    if let Some(copy) = stale {
        copy.delete();
    }
    start
}

fn finish(
    s: &mut ClaudeState,
    start: &Start,
    outcome: Result<Option<PreparedCopy>, String>,
    took: Duration,
) -> Option<String> {
    let (line, to_delete) = finish_summary_locked(s, start, outcome, took);
    if let Some(copy) = to_delete {
        copy.delete();
    }
    line
}

/// What `prepare` returns: the copy Claude compacted, cut at row `r1`.
fn copy(root: &Path, start: &Start) -> PreparedCopy {
    let path = root.join("copy.jsonl");
    let rows = [
        json!({ "type": "user", "uuid": "r1" }),
        json!({ "type": "custom-title", "customTitle": rules::COPY_TITLE }),
        // What Claude writes in a copy of a chat with a background agent running.
        json!({ "type": "queue-operation", "operation": "enqueue", "content": "<task-notification>\n<status>failed</status>" }),
        json!({ "type": "queue-operation", "operation": "enqueue", "content": "/compact" }),
        json!({ "type": "user", "uuid": "n", "message": { "content": "<task-notification>\n<status>failed</status>" } }),
        json!({ "type": "system", "subtype": "compact_boundary", "uuid": "b" }),
        json!({ "type": "user", "uuid": "s", "isCompactSummary": true, "message": { "content":
            "This session is being continued from a previous conversation. Steps 1 to 6 are done." } }),
    ];
    let text: String = rows.iter().map(|row| format!("{row}\n")).collect();
    let entries = rules::parse_transcript(&text, false).unwrap();
    assert!(rules::is_unused_compacted_copy_entries(&entries, "r1"));
    let summary = crate::acp::claude_in_place_compaction::summary_text_from_entries(
        &entries,
        "r1",
        "copy",
        &start.source,
        false,
    );
    fs::write(&path, text).unwrap();
    PreparedCopy {
        source: start.source.clone(),
        copy: "copy".to_string(),
        cut: "r1".to_string(),
        path,
        model: start.model.clone(),
        effort: start.effort.clone(),
        after_tokens: 5_000,
        tokens_at_cut: 65_000,
        in_place: false,
        in_place_only: false,
        summary,
        restored: false,
    }
}

fn offered(s: &ClaudeState) -> bool {
    let folder = s.background.in_place.as_ref().unwrap().folder();
    folder.join("ready.json").is_file()
}

/// A job whose summary is ready.
fn ready(root: &Path) -> ClaudeState {
    let mut s = job(root, 70_000);
    let start = look(&mut s).expect("a summary is due");
    let done = copy(root, &start);
    assert!(finish(&mut s, &start, Ok(Some(done)), Duration::ZERO).is_some());
    s
}

#[test]
fn a_job_past_the_start_size_gets_a_summary_while_it_works() {
    let root = tempfile::tempdir().unwrap();
    let mut s = job(root.path(), 40_000);
    assert!(
        look(&mut s).is_none(),
        "too early, but the point is known now"
    );
    assert!(next_look(&mut s).is_none(), "nothing changed");
    s.usage_used_tokens = Some(66_000);
    let start = look(&mut s).expect("past 65%");
    assert!(s.background.preparing);
    s.usage_used_tokens = Some(72_000);
    assert!(next_look(&mut s).is_none(), "one at a time");

    let done = copy(root.path(), &start);
    let path = done.path.clone();
    assert!(finish(&mut s, &start, Ok(Some(done)), Duration::ZERO).is_some());
    assert!(offered(&s), "Claude finds it at its next compaction");
    assert!(!path.exists(), "the copy is not needed any more");
    s.usage_used_tokens = Some(80_000);
    assert!(next_look(&mut s).is_none(), "one is waiting");

    say(&s, "took");
    let (how, stale) = s.background.compacted(s.usage_used_tokens);
    assert!(stale.is_none());
    assert!(how.offered && how.said == Some(Said::Took), "it was used");
    assert!(!offered(&s));
    assert!(next_look(&mut s).is_none(), "the old size says nothing now");
    s.usage_used_tokens = Some(68_000);
    assert!(look(&mut s).is_some(), "the job filled up again");
}

#[test]
fn without_the_plugin_a_job_compacts_the_usual_way() {
    let root = tempfile::tempdir().unwrap();
    let mut s = job(root.path(), 90_000);
    assert!(s.background.starting(false).is_none());
    assert!(next_look(&mut s).is_none(), "this Claude did not load it");
    s.background.in_place = None;
    assert!(next_look(&mut s).is_none());
    // Between replies the older way stays: the copy is kept for the restart.
    s.working = false;
    s.completed_turns = 1;
    assert_eq!(next_look(&mut s), Some(Look::Reply));
    let (start, stale) = start_summary(&mut s, Look::Reply, Some(90_000), Some(POINT), None);
    assert!(stale.is_none());
    let start = start.unwrap();
    let done = copy(root.path(), &start);
    finish(&mut s, &start, Ok(Some(done)), Duration::ZERO);
    let waiting = s.background.ready.as_ref().unwrap();
    assert!(!waiting.in_place && waiting.path.exists());
}

#[test]
fn claude_compacting_first_drops_the_summary_being_written() {
    let root = tempfile::tempdir().unwrap();
    let mut s = job(root.path(), 90_000);
    let start = look(&mut s).unwrap();
    let (how, stale) = s.background.compacted(s.usage_used_tokens);
    assert!(stale.is_none());
    assert!(!how.offered, "none was ready");
    let done = copy(root.path(), &start);
    let path = done.path.clone();
    assert!(finish(&mut s, &start, Ok(Some(done)), Duration::ZERO).is_none());
    assert!(!offered(&s) && !path.exists() && !s.background.preparing);

    // Ready while a Claude without the plugin is still at it: too late as well.
    s.usage_used_tokens = Some(80_000);
    let start = look(&mut s).unwrap();
    s.compacting = true;
    s.background.in_place.as_ref().unwrap().starting();
    let done = copy(root.path(), &start);
    assert!(finish(&mut s, &start, Ok(Some(done)), Duration::ZERO).is_none());
    assert!(!offered(&s));
}

fn say(s: &ClaudeState, word: &str) {
    let folder = s.background.in_place.as_ref().unwrap().folder();
    fs::write(folder.join("said"), word).unwrap();
}

#[test]
fn a_compaction_that_starts_meanwhile_gets_the_summary_being_written() {
    let root = tempfile::tempdir().unwrap();
    let mut s = job(root.path(), 90_000);
    let folder = s.background.in_place.as_ref().unwrap().folder().to_owned();
    let start = look(&mut s).unwrap();
    assert!(folder.join("preparing").is_file(), "the plugin sees it");
    s.compacting = true;
    say(&s, "waits");
    assert!(hear_plugin(&mut s) && !hear_plugin(&mut s), "news once");
    assert_eq!(
        s.background.compacting_label(),
        "Compacting: finishing the summary already started"
    );
    let done = copy(root.path(), &start);
    assert!(finish(&mut s, &start, Ok(Some(done)), Duration::ZERO).is_some());
    assert!(offered(&s) && !folder.join("preparing").exists());

    // One that fails lets go of the compaction too.
    s.compacting = false;
    let _ = s.background.compacted(None);
    let start = look(&mut s).unwrap();
    finish(&mut s, &start, Err("no".to_string()), Duration::ZERO);
    assert!(!offered(&s) && !folder.join("preparing").exists());
}

#[test]
fn a_summary_outlives_its_host_until_the_chat_compacts() {
    let root = tempfile::tempdir().unwrap();
    let state = Mutex::new(ready(root.path()));
    shut_down(&state);
    assert!(lock(&state).background.ready.is_none());

    // The chat comes back: a new host, which does not know the model yet.
    let mut s = job(root.path(), 70_000);
    s.working = false;
    s.current_model = None;
    s.current_effort = None;
    take_kept(&mut s, Some("another"));
    assert!(s.background.ready.is_none(), "not this chat's");
    take_kept(&mut s, Some("chat"));
    assert!(offered(&s));
    let (waiting, stale) = drop_left_behind(&mut s);
    assert!(waiting && stale.is_none() && offered(&s));
    assert!(next_look(&mut s).is_none(), "no second summary is paid for");
    // It replied on another model: judged now, as in a chat that never closed.
    s.completed_turns = 1;
    s.current_model = Some("claude-sonnet-5-6".to_string());
    let (waiting, _) = drop_left_behind(&mut s);
    assert!(!waiting && !offered(&s));

    // Used once, never again.
    let mut s = ready(root.path());
    let _ = s.background.compacted(None);
    take_kept(&mut s, Some("chat"));
    assert!(s.background.ready.is_none());
}

/// A summary that fits one model's context window can be too much for another's.
#[test]
fn a_kept_summary_never_meets_another_model_not_even_before_the_first_reply() {
    // The chat comes back on `model` and `effort`, and has not replied yet.
    let back_on = |root: &Path, kept_model: &str, model: Option<&str>, effort: Option<&str>| {
        let mut before = job(root, 70_000);
        before.current_model = Some(kept_model.to_string());
        let start = look(&mut before).expect("a summary is due");
        let done = copy(root, &start);
        assert!(finish(&mut before, &start, Ok(Some(done)), Duration::ZERO).is_some());
        shut_down(&Mutex::new(before));
        let mut s = job(root, 70_000);
        s.working = false;
        s.current_model = model.map(str::to_string);
        s.current_effort = effort.map(str::to_string);
        assert_eq!(s.completed_turns, 0);
        take_kept(&mut s, Some("chat"));
        s
    };
    let long = "claude-opus-5-6[1m]";
    let kept = |s: &ClaudeState| {
        let in_place = s.background.in_place.as_ref().unwrap();
        in_place.kept("chat").is_some()
    };

    for (model, effort) in [
        (Some("claude-sonnet-5-6"), Some("high")),
        // The same model with its small window.
        (Some("claude-opus-5-6"), Some("high")),
        (Some(long), Some("low")),
    ] {
        let root = tempfile::tempdir().unwrap();
        let s = back_on(root.path(), long, model, effort);
        assert!(!offered(&s), "{model:?} {effort:?}");
        assert!(s.background.ready.is_none() && !kept(&s));
    }

    // Not known yet: offered, until Claude names another model as it starts.
    let root = tempfile::tempdir().unwrap();
    let mut s = back_on(root.path(), long, None, None);
    assert!(offered(&s));
    s.current_model = Some("claude-sonnet-5-6".to_string());
    let (waiting, _) = drop_left_behind(&mut s);
    assert!(!waiting && !offered(&s) && !kept(&s));

    // The reader picks another one before the first message.
    let root = tempfile::tempdir().unwrap();
    let mut s = back_on(root.path(), long, Some(long), Some("high"));
    assert!(offered(&s));
    s.current_model = Some("claude-haiku-5-5".to_string());
    let state = Mutex::new(s);
    options_picked(&state);
    assert!(!offered(&lock(&state)));
}

#[test]
fn one_model_under_two_names_is_the_same_only_with_the_same_window() {
    assert!(is_same_model("claude-opus-5-6", "claude-opus-5-6"));
    assert!(!is_same_model("claude-opus-5-6[1m]", "claude-opus-5-6"));
    assert!(!is_same_model("opus[1m]", "opus"));
    assert!(!is_same_model("opus[1m]", "sonnet[1m]"));
    assert!(!is_same_model("claude-opus-5-6", "claude-opus-5-5"));
}

#[test]
fn an_idle_chat_about_to_be_compacted_gets_its_summary_first() {
    let root = tempfile::tempdir().unwrap();
    // Too small for a summary of its own accord.
    let mut s = job(root.path(), 50_000);
    assert_eq!(prepare_now(&mut s)["state"], "none", "it is working");
    s.working = false;
    assert!(next_look(&mut s).is_none());
    assert_eq!(prepare_now(&mut s)["state"], "preparing");
    assert_eq!(next_look(&mut s), Some(Look::Asked));
    let (start, _) = start_summary(&mut s, Look::Asked, Some(50_000), Some(POINT), None);
    let start = start.expect("asked for");
    assert_eq!(prepare_now(&mut s)["state"], "preparing");
    let done = copy(root.path(), &start);
    assert!(finish(&mut s, &start, Ok(Some(done)), Duration::ZERO).is_some());
    assert_eq!(prepare_now(&mut s)["state"], "ready");

    // One that fails is not asked for again and again: the chat compacts the usual way.
    let _ = s.background.compacted(None);
    assert_eq!(prepare_now(&mut s)["state"], "preparing");
    assert_eq!(next_look(&mut s), Some(Look::Asked));
    let (start, _) = start_summary(&mut s, Look::Asked, Some(50_000), Some(POINT), None);
    finish(
        &mut s,
        &start.unwrap(),
        Err("no".to_string()),
        Duration::ZERO,
    );
    assert_eq!(prepare_now(&mut s)["state"], "none");
    assert!(next_look(&mut s).is_none());
}

#[test]
fn a_chat_without_a_place_to_cut_is_looked_at_again_soon() {
    let root = tempfile::tempdir().unwrap();
    let mut s = job(root.path(), 66_000);
    let start = look(&mut s).unwrap();
    let line = finish(&mut s, &start, Ok(None), Duration::ZERO);
    assert!(line.is_some(), "the log says so");
    s.usage_used_tokens = Some(67_000);
    assert!(next_look(&mut s).is_none());
    s.usage_used_tokens = Some(68_100);
    assert!(look(&mut s).is_some());
}

#[test]
fn a_failed_summary_is_tried_again_only_after_the_job_grew() {
    let root = tempfile::tempdir().unwrap();
    let mut s = job(root.path(), 66_000);
    let start = look(&mut s).unwrap();
    let line = finish(&mut s, &start, Err("no answer".to_string()), Duration::ZERO);
    assert_eq!(line.as_deref(), Some("Quick Compact skipped: no answer"));
    s.usage_used_tokens = Some(70_000);
    assert!(next_look(&mut s).is_none());
    s.usage_used_tokens = Some(77_000);
    assert!(look(&mut s).is_some());
}

#[test]
fn stop_keeps_the_summary_and_a_restart_or_rewind_is_safe() {
    let root = tempfile::tempdir().unwrap();
    // Stop: the reply ends, the conversation is the same.
    let mut s = ready(root.path());
    s.working = false;
    s.last_turn_interrupted = true;
    let (waiting, stale) = drop_left_behind(&mut s);
    assert!(waiting && stale.is_none() && offered(&s));
    // Claude crashed and is resumed on the same conversation: still good, once it loads the plugin.
    assert!(s.background.starting(false).is_none());
    assert!(offered(&s) && !s.background.in_place_loaded());
    // A rewind goes to before what the summary covers.
    assert!(s.background.starting(true).is_none());
    assert!(!offered(&s) && s.background.ready.is_none());
}

#[test]
fn another_model_or_effort_drops_the_summary() {
    let root = tempfile::tempdir().unwrap();
    let mut s = ready(root.path());
    s.current_effort = Some("low".to_string());
    let (waiting, stale) = drop_left_behind(&mut s);
    assert!(!waiting && stale.is_none());
    assert!(!offered(&s));
    let mut s = job(root.path(), 70_000);
    let start = look(&mut s).unwrap();
    s.current_model = Some("claude-sonnet-5-6".to_string());
    let done = copy(root.path(), &start);
    assert!(finish(&mut s, &start, Ok(Some(done)), Duration::ZERO).is_none());
    assert!(!offered(&s));
}

#[test]
fn a_running_background_command_is_named_in_the_summary() {
    let root = tempfile::tempdir().unwrap();
    let mut s = job(root.path(), 70_000);
    s.background.running_tasks = 1;
    let start = look(&mut s).unwrap();
    let done = copy(root.path(), &start);
    finish(&mut s, &start, Ok(Some(done)), Duration::ZERO);
    let folder = s.background.in_place.as_ref().unwrap().folder();
    let handed = fs::read_to_string(folder.join("ready.json")).unwrap();
    assert!(handed.contains("were not stopped by it"));

    // Without the plugin the copy would tell the chat that the command was lost.
    let mut s = job(root.path(), 70_000);
    let start = look(&mut s).unwrap();
    s.background.in_place = None;
    s.background.running_tasks = 1;
    let done = copy(root.path(), &start);
    let path = done.path.clone();
    assert!(finish(&mut s, &start, Ok(Some(done)), Duration::ZERO).is_none());
    assert!(!path.exists());
}

#[test]
fn someone_elses_message_in_the_copy_is_never_taken_over() {
    let root = tempfile::tempdir().unwrap();
    let mut s = job(root.path(), 70_000);
    let start = look(&mut s).unwrap();
    let done = copy(root.path(), &start);
    let text = fs::read_to_string(&done.path).unwrap();
    let queued = json!({ "type": "queue-operation", "operation": "enqueue", "content": "hello" });
    assert!(!rules::is_unused_compacted_copy(
        &format!("{text}{queued}\n"),
        "r1"
    ));
}

#[test]
fn an_open_question_or_a_running_compaction_starts_nothing() {
    let root = tempfile::tempdir().unwrap();
    let mut s = job(root.path(), 70_000);
    s.compacting = true;
    assert!(next_look(&mut s).is_none());
    s.compacting = false;
    s.child_pid = 0;
    assert!(next_look(&mut s).is_none(), "Claude is not running");
}

#[test]
fn finish_summary_locked_offers_pre_extracted_summary_and_defers_copy_deletion() {
    let root = tempfile::tempdir().unwrap();
    let mut s = job(root.path(), 70_000);
    let start = look(&mut s).expect("a summary is due");
    let done = copy(root.path(), &start);
    let path = done.path.clone();

    // Corrupt the copy file on disk to prove `finish_summary_locked` uses the pre-extracted
    // summary and never reads `path` while holding the session lock.
    let original = fs::read_to_string(&path).unwrap();
    fs::write(&path, "not-json\n").unwrap();

    let (line, to_delete) = finish_summary_locked(&mut s, &start, Ok(Some(done)), Duration::ZERO);
    assert!(line.is_some());
    assert!(
        offered(&s),
        "summary offered without reading copy file under lock"
    );
    assert!(
        path.exists(),
        "copy file deletion is deferred until after the session lock is released"
    );
    let to_delete = to_delete.expect("in-place hand-over schedules copy deletion");

    // If someone else wrote to the copy (e.g. resumed it), deletion leaves it alone.
    let resumed = format!(
        "{original}{}\n",
        json!({ "type": "user", "uuid": "u-new", "message": { "content": "keep going" } })
    );
    fs::write(&path, resumed).unwrap();
    delete_copy(&path, "r1");
    assert!(
        path.exists(),
        "a copy someone else wrote to is never deleted"
    );

    // An untouched copy is removed once the lock is released, clearing the pending-delete count.
    fs::write(&path, original).unwrap();
    assert_eq!(s.background.pending_deletes.load(Ordering::Acquire), 1);
    to_delete.delete();
    assert!(!path.exists(), "untouched copy is deleted outside the lock");
    assert_eq!(s.background.pending_deletes.load(Ordering::Acquire), 0);
}

#[test]
fn shut_down_waits_for_deferred_copy_deletion_after_finish_summary() {
    let root = tempfile::tempdir().unwrap();
    let state = Arc::new(Mutex::new(job(root.path(), 70_000)));
    let start = look(&mut lock(&state)).expect("a summary is due");
    let done = copy(root.path(), &start);
    let path = done.path.clone();

    let (line, to_delete) =
        finish_summary_locked(&mut lock(&state), &start, Ok(Some(done)), Duration::ZERO);
    assert!(line.is_some());
    assert!(!lock(&state).background.preparing);
    let to_delete = to_delete.expect("in-place hand-over schedules copy deletion");

    let finished = Arc::new(AtomicBool::new(false));
    let state_bg = state.clone();
    let finished_bg = finished.clone();
    let shutdown_thread = thread::spawn(move || {
        shut_down(&state_bg);
        finished_bg.store(true, Ordering::Release);
    });

    // While deferred copy deletion is still under way, shut_down must wait instead of exiting.
    thread::sleep(Duration::from_millis(150));
    assert!(
        !finished.load(Ordering::Acquire),
        "shut_down must wait for deferred copy deletion to complete"
    );

    to_delete.delete();
    shutdown_thread.join().unwrap();
    assert!(finished.load(Ordering::Acquire));
    assert!(!path.exists(), "copy is deleted before shut_down returns");
}

#[test]
fn shortened_copy_is_never_kept_for_restart_adoption_if_plugin_is_unavailable() {
    let root = tempfile::tempdir().unwrap();
    let mut s = job(root.path(), 70_000);
    let start = look(&mut s).expect("a summary is due");
    // Simulate Claude restarting without the plugin while a shortened copy was being prepared.
    s.background.starting(false);
    assert!(!s.background.in_place_loaded());
    let mut done = copy(root.path(), &start);
    done.in_place_only = true;
    let path = done.path.clone();

    let line = finish(&mut s, &start, Ok(Some(done)), Duration::ZERO);
    assert_eq!(
        line.as_deref(),
        Some("Quick Compact skipped: could not hand the shortened summary over in place")
    );
    assert_eq!(
        s.background.retry_at,
        Some(70_000 + (POINT as f64 * RETRY_GROWTH) as u64),
        "failed in-place hand-over backs off via retry_at instead of retrying every step"
    );
    assert!(
        s.background.ready.is_none(),
        "a shortened copy must never be kept for restart adoption"
    );
    assert!(!path.exists(), "dropped shortened copy is cleaned up");
}

#[test]
fn shortened_copy_with_much_smaller_pre_tokens_is_dropped_and_disables_shortening() {
    let root = tempfile::tempdir().unwrap();
    let mut s = job(root.path(), 70_000);
    assert_eq!(
        s.background.copy_scope(),
        stream_rules::CopyScope::FromLastCompaction
    );
    let start = look(&mut s).expect("a summary is due");
    s.background.tried_cut = Some("r1".to_string());

    // Simulate Claude resuming a shortened copy but loading far fewer tokens than the chat held.
    let mut done = copy(root.path(), &start);
    done.in_place_only = true;
    done.tokens_at_cut = 12_000;
    let path = done.path.clone();

    let line = finish(&mut s, &start, Ok(Some(done)), Duration::ZERO);
    assert!(
        line.as_deref()
            .is_some_and(|text| text.contains("12000 of 70000") && text.contains("full copies")),
        "expected skip line naming the token mismatch, got {line:?}"
    );
    assert!(
        !offered(&s),
        "incomplete shortened summary is never offered"
    );
    assert!(s.background.ready.is_none());
    assert!(!path.exists(), "rejected shortened copy is deleted");
    assert_eq!(
        s.background.retry_at,
        Some(70_000 + (POINT as f64 * RETRY_GROWTH) as u64)
    );
    assert!(s.background.tried_cut.is_none());
    assert_eq!(
        s.background.copy_scope(),
        stream_rules::CopyScope::Full,
        "this chat falls back to full copies from then on"
    );
}

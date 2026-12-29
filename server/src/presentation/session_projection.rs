use serde_json::{json, Map, Value};

use crate::agents::session_is_draft;
use crate::session_status::{effective_working_started_at, meaningful_activity_at};

use super::*;

pub(crate) fn project_presentation_project(project: &Value) -> Value {
    let mounts = crate::project_folder_mounts::mounts();
    project_presentation_project_with_mounts(project, mounts.as_deref())
}

pub(crate) fn project_presentation_project_with_mounts(
    project: &Value,
    mounts: Option<&[crate::project_folder_mounts::Mount]>,
) -> Value {
    let mut resolver = crate::project_folder_mounts::MountResolver::new(mounts);
    let (mut value, icon) = project_presentation_project_parts(project, None, &mut resolver);
    if let (Some(obj), Some(icon)) = (value.as_object_mut(), icon) {
        obj.insert(
            "discoveredIconDataUrl".to_string(),
            Value::String(icon.data_url.to_string()),
        );
    }
    value
}

/// Projects a project row into presentation shape WITHOUT cloning `discoveredIconDataUrl` into
/// the map, returning the shared `SharedProjectIcon` separately (with its precomputed 16-char
/// SHA-256 `content_ref`) so snapshot serialization can emit inline icons, `discoveredIconRef`,
/// or `iconsByRef` with zero cloning and zero SHA-256 hashing.
pub(crate) fn project_presentation_project_parts(
    project: &Value,
    precomputed_sort_key: Option<&str>,
    resolver: &mut crate::project_folder_mounts::MountResolver<'_>,
) -> (Value, Option<crate::project_icon::SharedProjectIcon>) {
    let project_id = string_field(project, "projectId").unwrap_or_default();
    let mut output = Map::new();
    output.insert("createdAt".to_string(), value_field(project, "createdAt"));
    output.insert(
        "groupIds".to_string(),
        json!([default_group_id(&project_id)]),
    );
    if let Some(git_config) = project_presentation_git_config(project) {
        output.insert("gitConfig".to_string(), git_config);
    }
    /*
    CDXC:StateSync 2026-07-29-00:00:
    Sidebar V2 merges the same repository across machines by its `origin` remote.
    This is a READ of the background probe cache keyed by the project's family
    root path (`project_git_remote_key`) — never a probe — so building a snapshot
    stays a pure in-memory projection. `insert_present_value` is deliberate: a
    repository with no `origin` publishes an explicit `null`, while a path the
    pass has not reached, a non-git folder, and an older remote daemon all
    publish no key at all.
    */
    let git_remote_key = crate::project_git_remote::project_git_remote_key(project);
    let cached_remote = git_remote_key
        .as_deref()
        .and_then(crate::project_git_remote::cached_project_git_remote);
    if let Some(remote) = cached_remote {
        output.insert(
            "gitRemoteOriginUrl".to_string(),
            match &remote.origin_url {
                Some(url) => Value::String(url.clone()),
                None => Value::Null,
            },
        );
        /*
        CDXC:Git 2026-12-10 WHY: the hosting provider for that origin, resolved here so clients never
        guess it from the URL (a self-hosted GitLab without "gitlab" in its name is only known through
        `glab`'s signed-in hosts, which only this computer can read). Optional: older clients ignore it.
        */
        if let Some(provider) = remote
            .origin_url
            .as_deref()
            .and_then(crate::source_control::pull_request::detect_repo_provider_from_remote_url)
        {
            output.insert(
                "gitProvider".to_string(),
                Value::String(provider.wire_name().to_string()),
            );
        }
        /*
        The repository ROOT from the same cache entry. Sidebar V2's "Repository +
        path" mode measures each project's path against this to tell two
        sub-projects of one monorepo apart; with no root published the mode has
        nothing to measure and silently degrades to plain repository merging.

        There is no `null` state here: a probe that could not resolve a root simply
        publishes no key, exactly like an unprobed or non-git path.
        */
        if let Some(root_path) = remote.repository_root_path {
            output.insert(
                "gitRepositoryRootPath".to_string(),
                Value::String(root_path),
            );
        }
    }
    /*
    CDXC:MultiRepo 2026-11-27: the repos a project folder covers when it covers several
    (multi_repo/mod.rs), as `[{name, rel, kind}]`. A cache read like the origin above; absent for a
    plain single-repo project, so older phones and CLIs see nothing new.
    */
    insert_present_value(
        &mut output,
        "repos",
        crate::multi_repo::extras::repo_key(project)
            .as_deref()
            .and_then(crate::multi_repo::published_repos),
    );
    /*
    CDXC:Icons 2026-07-29 (discovered icons):
    The icon the project itself ships through a favicon, app icon, or
    the icon its HTML entry point declares — discovered server-side and published
    as a data URL. Another pure cache READ (`project_icon`), keyed on the same
    family root as the remote probe so a worktree inherits its parent checkout's
    icon.

    Two states only: a data URL, or an absent key for a project that has not been
    probed yet, has no discoverable icon, or is served by an older daemon. It is
    deliberately SEPARATE from the client-side `iconDataUrl` overlay (the icon a
    user attached by hand) so the client can RANK the two: whatever the user chose
    in Edit Project (a picture, an icon or the letter) outranks this.
    */
    let discovered_icon = git_remote_key
        .as_deref()
        .and_then(crate::project_icon::cached_project_icon_shared);
    output.insert("isFavorite".to_string(), value_field(project, "isFavorite"));
    output.insert("isPinned".to_string(), value_field(project, "isPinned"));
    // The project whose header is Main Hub's row (chief/home.rs `presents_as_home`): the home
    // project, or Ask Ghostex AI's while Main Hub is off. Present only when true.
    if crate::chief::presents_as_home(project) {
        output.insert("isHome".to_string(), Value::Bool(true));
    }
    // Ask Ghostex AI's project, never drawn as a project of its own (CDXC:Chief 2026-11-19 in
    // chief/home.rs).
    if crate::chief::is_help_home_project(project) {
        output.insert("isHelpHome".to_string(), Value::Bool(true));
    }
    // The No project project, which holds every chat without a project (no_project/project.rs).
    // Present only when true; an older client shows it as a plain project named "No project".
    if crate::no_project::is_no_project_project(project) {
        output.insert("isNoProject".to_string(), Value::Bool(true));
    }
    insert_optional_value(&mut output, "path", project.get("path").cloned());
    // The extra folders beside the main folder (domain/project_folders.rs); absent when none, so
    // older clients see nothing new.
    let extra_folders = crate::domain::project_folders::extra_folders(project);
    if !extra_folders.is_empty() {
        output.insert("extraFolders".to_string(), json!(extra_folders));
        // The ones the folder watch found gone (project_folder_problem.rs): their rows say so.
        let missing = crate::project_folder_problem::published_missing_extra_folders(project);
        if !missing.is_empty() {
            output.insert("missingExtraFolders".to_string(), json!(missing));
        }
    }
    // Whether the folder is there and why not, for the header's mark and its popover, read without
    // waking a sleeping disk or waiting on a dead share (project_folder_problem.rs).
    let (path_state, path_problem) =
        crate::project_folder_problem::published_path_state_with_resolver(project, resolver);
    output.insert(
        "pathState".to_string(),
        Value::String(path_state.as_str().to_string()),
    );
    insert_present_value(&mut output, "pathProblem", path_problem);
    output.insert("projectId".to_string(), Value::String(project_id.clone()));
    output.insert(
        "sortKey".to_string(),
        Value::String(
            precomputed_sort_key
                .map(str::to_string)
                .unwrap_or_else(|| project_sort_key(project)),
        ),
    );
    output.insert("title".to_string(), value_field(project, "name"));
    output.insert("updatedAt".to_string(), value_field(project, "updatedAt"));
    insert_optional_value(&mut output, "worktree", project.get("worktree").cloned());
    // CDXC:Bots 2026-09-26 WHY:
    // The snapshot's project row is what every client holds from its first frame; the domain row with `launchSettings` only reaches a client in a later add or update delta, so a bot flag read from there vanished on every reload.
    if let Some(profile) = crate::bot_projects::bot_profile(project) {
        output.insert("botProfile".to_string(), Value::String(profile.to_string()));
        output.insert(
            "botGatewayRunning".to_string(),
            Value::Bool(crate::bot_projects::published_bot_gateway_running(profile)),
        );
        output.insert(
            "botRunsToday".to_string(),
            Value::from(crate::bot_feed::published_bot_runs_today(profile)),
        );
    }
    // A GBot's project: its look and place under Chief of Staff (server/src/gbots/presentation.rs).
    crate::gbots::insert_gbots_project_presentation(project, &mut output);
    if let Some(project_id) = project.get("projectId").and_then(Value::as_str) {
        let tracker = crate::work_mode::cached_project_work_tracker(project_id);
        insert_issues_workflow_fields(
            &mut output,
            crate::work_mode::issues_workflow_parts(project),
            tracker,
        );
        if tracker == crate::work_mode::WorkSourceId::Jira {
            if let Some(found) = crate::work_mode::project_jira(project_id) {
                output.insert(
                    "workJiraCreateUrl".to_string(),
                    json!(crate::work_mode::jira_create_url(&found.site)),
                );
            }
        }
    }
    // The supervisor's "Autopilot" project: every sidebar hides it once (CDXC:Autopilot 2026-11-18 in server/src/autopilot/supervisor.rs).
    if crate::autopilot::is_supervisor_project(project) {
        output.insert("autopilotSupervisorProject".to_string(), Value::Bool(true));
    }
    crate::inbox_list::insert_mute(project, &mut output);
    // Settings > Autopilot covers this project and its worktrees (the sidebar's Advanced row).
    if let Some(inside) = crate::autopilot::project_presentation(project) {
        output.insert("autopilot".to_string(), Value::Bool(inside));
    }
    if crate::workspaces::workspaces_feature_enabled() {
        if let Some(workspace_id) = crate::workspaces::stored_project_workspace_id(project) {
            output.insert("workspaceId".to_string(), json!(workspace_id));
        }
    }
    (Value::Object(output), discovered_icon)
}

/// `workMode`, `workLinear`, `workGithubOff` and `workTracker` on a project row
/// (`PresentationProject` in packages/gx-protocol/src/presentation.rs): Issues Workflow is on once
/// a Linear key applies, the workspace is signed in to Jira or `gh` is signed in (CDXC:WorkMode
/// 2026-10-24 in server/src/work_mode/project.rs). `workGithubOff` is sent only when false would
/// mislead: a daemon too old to send it had no such rule, so its absence means GitHub's parts are
/// on.
///
/// CDXC:WorkMode 2026-11-28 WHY:
/// With Jira as the tracker, `workLinear` and `workLinearCreate` are left out: clients that know only Linear and GitHub read a `workTracker` they don't know as Linear's (the phone drops it, an older desktop treats anything but `github` as Linear), so they would offer Linear's Create and Link to in a Jira workspace. Without them they offer neither, and newer clients read `workTracker: "jira"` and `workJiraCreateUrl`.
pub(crate) fn insert_issues_workflow_fields(
    output: &mut Map<String, Value>,
    parts: crate::work_mode::IssuesWorkflowParts,
    tracker: crate::work_mode::WorkSourceId,
) {
    if !parts.any() {
        return;
    }
    output.insert("workMode".to_string(), Value::Bool(true));
    if parts.linear && tracker != crate::work_mode::WorkSourceId::Jira {
        output.insert("workLinear".to_string(), Value::Bool(true));
        if parts.linear_create {
            output.insert("workLinearCreate".to_string(), Value::Bool(true));
        }
    }
    if !parts.github {
        output.insert("workGithubOff".to_string(), Value::Bool(true));
    }
    output.insert("workTracker".to_string(), json!(tracker.as_wire()));
}

pub(crate) fn project_presentation_git_config(project: &Value) -> Option<Value> {
    /*
    CDXC:Git 2026-06-24-18:22:
    Presentation may expose only Git preference keys needed by reused sidebar controls. Do not forward arbitrary project gitConfig values, command text, paths, URLs, branch names, tokens, or daemon output through remote sidebar presentation.
    */
    let source = project.get("gitConfig")?.as_object()?;
    let mut output = Map::new();
    if let Some(confirm_commit) = source.get("confirmCommit").and_then(Value::as_bool) {
        output.insert("confirmCommit".to_string(), Value::Bool(confirm_commit));
    }
    if let Some(generate_commit_body) = source.get("generateCommitBody").and_then(Value::as_bool) {
        output.insert(
            "generateCommitBody".to_string(),
            Value::Bool(generate_commit_body),
        );
    }
    if let Some(primary_action) = source
        .get("primaryAction")
        .and_then(Value::as_str)
        .filter(|value| is_presentation_git_action(value))
    {
        output.insert(
            "primaryAction".to_string(),
            Value::String(primary_action.to_string()),
        );
    }
    (!output.is_empty()).then(|| Value::Object(output))
}

pub(crate) fn is_presentation_git_action(value: &str) -> bool {
    matches!(
        value,
        "commit" | "push" | "pr" | "syncRemote" | "syncMain" | "multiRelease" | "release"
    )
}

/// What a stored session row asks of the user, in any lifecycle state: its open questions and its
/// open Needs you to-dos (session_needs_you/, CDXC:Notifications 2026-11-16). The questions are the
/// open ```questions forms and question pages, counted while the agent works as well
/// (CDXC:SessionStatus 2026-10-20 in server/src/session_chat_open_questions/), and Codex's
/// asynchronous ones. The pink dot and the voice call (voice_agent/sessions.rs) both count here.
pub(crate) fn unanswered_asks(session: &Value) -> (usize, usize) {
    let questions = crate::session_chat_async_questions::pending_question_count(session)
        + crate::session_chat_open_questions::open_question_count(session);
    (questions, crate::session_needs_you::open_count(session))
}

pub(crate) fn project_presentation_session(
    project: &Value,
    group_id: &str,
    session: &Value,
    generated_at: &str,
) -> Value {
    project_presentation_session_with_local_lookups(project, group_id, session, generated_at, true)
}

/// Projects a session row into presentation shape. When `allow_local_lookups` is false (used when
/// projecting a remote peer's sessions locally for the tray menu or Live Activity), skips lookups
/// against this computer's local transcripts, GBots state, git/work/links caches, and in-memory
/// host maps so remote session IDs never trigger local `~/.claude/projects` scans or inherit this
/// host's unrelated local state.
pub(crate) fn project_presentation_session_with_local_lookups(
    project: &Value,
    group_id: &str,
    session: &Value,
    generated_at: &str,
    allow_local_lookups: bool,
) -> Value {
    let generated_at_ms = parse_iso_ms(generated_at).unwrap_or_else(now_ms);
    project_presentation_session_for_snapshot(
        project,
        group_id,
        session,
        generated_at,
        generated_at_ms,
        None,
        allow_local_lookups,
    )
    .0
}

/// Fast single-pass session projection returning `(presentation_session, clock_dependent)`.
/// Computes effective activity, lifecycle state, provider state, and work targets once per row.
/// `clock_dependent` is true whenever any field can change with wall clock or uncached disk files
/// without a DB/overlay write (so incremental snapshots always re-project those few sessions).
pub(crate) fn project_presentation_session_for_snapshot(
    project: &Value,
    group_id: &str,
    session: &Value,
    generated_at: &str,
    generated_at_ms: i64,
    precomputed_sort_key: Option<&str>,
    allow_local_lookups: bool,
) -> (Value, bool) {
    let title = project_session_title(session);
    let lifecycle_state = effective_lifecycle_state_str(session);
    let provider_state = provider_session_state_str(session);
    let raw_activity = session_agent_activity(session);
    let resolved = crate::session_status::resolve_session_activity(raw_activity, generated_at_ms);
    let waiting_card = if lifecycle_state == "running" {
        crate::connectors::waiting_connector_card(session)
            .or_else(|| crate::media::waiting_media_card(session))
    } else {
        None
    };
    let fleet_detected_at = crate::session_chat_compacting::session_chat_fleet_detected_at(session);
    let compacting_detected_at =
        crate::session_chat_compacting::session_chat_compacting_detected_at(session);
    let raw_presentation_activity = presentation_activity_from(
        session,
        lifecycle_state,
        &resolved,
        waiting_card.is_some(),
        fleet_detected_at.is_some(),
        compacting_detected_at.is_some(),
    );
    let background_only = raw_presentation_activity == "working"
        && fleet_detected_at.is_none()
        && compacting_detected_at.is_none()
        && resolved.is_background_only_working();
    let activity = if background_only {
        "idle"
    } else {
        raw_presentation_activity
    };
    let mut clock_dependent = resolved.raw_is_working
        || read_runtime_text(session, "pendingAgentTitleRequestStatus").as_deref()
            == Some("pending")
        || session
            .pointer("/runtimeSettings/sessionChatSnoozedWaits")
            .and_then(Value::as_object)
            .is_some_and(|map| !map.is_empty())
        || session
            .pointer(&format!(
                "/runtimeSettings/{}",
                crate::session_chat_open_questions::LATER_UNTIL_KEY
            ))
            .and_then(Value::as_object)
            .is_some_and(|map| !map.is_empty())
        || session
            .pointer(&format!(
                "/runtimeSettings/{}/open",
                crate::session_needs_you::RUNTIME_KEY
            ))
            .and_then(Value::as_array)
            .is_some_and(|items| {
                items
                    .iter()
                    .any(|item| item.get("snoozedUntil").is_some_and(|v| !v.is_null()))
            })
        || crate::work_mode::work_cleanup_record(session).is_some();

    let subtitle = snapshot_subtitle(project, session);
    let mut output = Map::new();
    output.insert(
        "actions".to_string(),
        presentation_actions_from(lifecycle_state, provider_state, activity),
    );
    output.insert("activity".to_string(), Value::String(activity.to_string()));
    if allow_local_lookups {
        // A GBot's chat: its bot and who opened it (server/src/gbots/presentation.rs).
        crate::gbots::insert_gbots_session_presentation(session, &mut output);
        if output.contains_key("gbotsChat") {
            clock_dependent = true;
        }
    }
    // Only a running session publishes them; `attention.kind` reads them in every lifecycle state.
    let (questions, needs_you) = unanswered_asks(session);
    // What only the user may allow (owner_asks/), whether or not the agent runs: work stopped on it.
    let pid_str = session
        .get("projectId")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let sid_str = session
        .get("sessionId")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let owner_asks = if allow_local_lookups {
        crate::owner_asks::count_in(&(pid_str.to_string(), sid_str.to_string()))
    } else {
        0
    };
    output.insert(
        "pendingQuestionCount".to_string(),
        Value::from(match lifecycle_state {
            // What only the user may allow is `awaitingApproval` below, not a question too.
            "running" => questions + needs_you,
            _ => 0,
        }),
    );
    // Present only while true, like a daemon that predates it (CDXC:SessionStatus 2026-10-27 in
    // server/src/session_approval.rs).
    // What only the user may allow asks for permission too, such as a step Autopilot held.
    let awaiting_approval = crate::session_approval::session_asks_permission(session, generated_at)
        || (owner_asks > 0 && matches!(lifecycle_state, "running" | "sleeping"));
    if awaiting_approval {
        output.insert("awaitingApproval".to_string(), Value::Bool(true));
    }
    // Present only while its project is muted: nothing of it alerts (inbox_list/mutes.rs).
    let muted = match allow_local_lookups {
        true => crate::inbox_list::is_muted(project),
        false => project["muted"] == true,
    };
    if muted {
        output.insert("muted".to_string(), Value::Bool(true));
    }
    // Present only while everything it waits on is snoozed in the Inbox: its dots stay quiet
    // (CDXC:SessionStatus 2026-12-27 in server/src/session_snoozed_waits.rs).
    if owner_asks == 0
        && allow_local_lookups
        && crate::session_snoozed_waits::all_snoozed(session, generated_at)
    {
        output.insert("waitSnoozed".to_string(), Value::Bool(true));
    }
    // Present only while the session is stuck: working with no output for long enough, or a
    // thread idle although a background job waits for it, so the sidebar draws the red
    // not-moving dot (server/src/coordinators/stall.rs, idle_wait.rs).
    if allow_local_lookups && matches!(lifecycle_state, "running" | "sleeping") {
        if let Some(since) = crate::coordinators::session_stuck_since(pid_str, sid_str)
            .and_then(crate::coordinators::iso_from_ms)
        {
            output.insert("stuckSince".to_string(), Value::String(since));
            // CDXC:Notifications 2026-11-08: the red dot shows, but alerts only once nobody heals
            // it (packages/gx-core/src/alert_rule.rs).
            if let Some(by) = super::stuck_handled_by(pid_str, sid_str) {
                output.insert("stuckHandledBy".to_string(), Value::String(by.to_string()));
            }
        }
    }
    // Present only while blocked: every account out of usage, or an error recovery could not get
    // past (CDXC:Notifications 2026-11-08 in packages/gx-core/src/alert_rule.rs).
    if let Some((since, reason)) = super::blocked_state(session) {
        output.insert("blockedSince".to_string(), Value::String(since));
        output.insert("blockedReason".to_string(), Value::String(reason));
        if crate::memory_guard::blocked_by_memory_guard(session).is_some() {
            output.insert(
                "blockedAlertedBy".to_string(),
                Value::String(crate::memory_guard::BLOCKED_ALERTED_BY.to_string()),
            );
        } else if crate::coordinators::blocked_by_restart(session).is_some() {
            output.insert(
                "blockedAlertedBy".to_string(),
                Value::String(crate::coordinators::STOPPED_BY_RESTART_ALERTED_BY.to_string()),
            );
        } else if crate::accounts::limit_wait::is_pool_blocked(session) {
            output.insert(
                "blockedAlertedBy".to_string(),
                Value::String(crate::accounts::limit_wait::POOL_BLOCKED_ALERTED_BY.to_string()),
            );
        }
    }
    // Additive quota/usage wait fields for the sidebar countdown badge (Q4460/Q4461, Q4472).
    if let Some((resets_at, wait_state)) = crate::accounts::limit_wait::presentation_fields(session)
        .or_else(|| crate::accounts::quota_wait::presentation_fields(session))
    {
        if let Some(resets_at) = resets_at {
            output.insert("quotaResetsAt".to_string(), Value::String(resets_at));
        }
        output.insert(
            "quotaWaitState".to_string(),
            Value::String(wait_state.to_string()),
        );
    }
    // Present only while true (CDXC:SessionStatus 2026-10-31 in server/src/session_approval.rs).
    if crate::session_approval::session_awaits_answer(session)
        && !crate::session_approval::session_holds_permission_card(session)
        && !crate::model_switch_question::writes_summary(session)
    {
        output.insert("awaitingAnswer".to_string(), Value::Bool(true));
    }
    insert_optional_string(
        &mut output,
        "agentName",
        session_agent_name(Some(project), session)
            .or_else(|| string_field(session, "agentId").filter(|id| !is_custom_agent_id(id)))
            .filter(|value| !value.is_empty()),
    );
    if let Some(agent_id) = string_field(session, "agentId").filter(|value| !value.is_empty()) {
        output.insert("agentId".to_string(), Value::String(agent_id.clone()));
        output.insert(
            "agentIcon".to_string(),
            Value::String(session_agent_icon(Some(project), session).unwrap_or(agent_id)),
        );
    }
    insert_optional_string(
        &mut output,
        "agentSessionId",
        read_runtime_text(session, "agentSessionId"),
    );
    insert_optional_string(
        &mut output,
        "agentSessionPath",
        read_runtime_text(session, "agentSessionPath"),
    );
    /*
    CDXC:AgentProviders 2026-09-03:
    The accounts this session can be resumed under, resolved by the daemon that
    owns the project so every surface (sidebar context menu, terminal action
    bar, chat composer) renders the same rows. ABSENT when there is nothing to
    switch to, which is also what a daemon predating the feature publishes.
    */
    for key in ["accountId", "accountName", "accountSlot"] {
        insert_optional_string(&mut output, key, read_runtime_text(session, key));
    }
    if allow_local_lookups {
        if let Some(switchable_agents) =
            crate::agents::switchable_session_agents_value(project, session)
        {
            output.insert("switchableAgents".to_string(), switchable_agents);
        }
    }
    // CDXC:AgentBox 2026-10-01 SEE-ALSO: `PresentationSession.agentbox` in packages/gx-protocol/src/presentation.rs and `GxserverPresentationSession.agentbox` in packages/shared/gxserver-protocol-presentation.ts; absent for a session that runs on this computer.
    if let Some(agentbox) = crate::agentbox::presentation_agentbox_value(session) {
        output.insert("agentbox".to_string(), agentbox);
    }
    if let Some(cloud) = crate::claude_cloud::presentation_cloud_value(session) {
        output.insert("claudeCloud".to_string(), cloud);
    }
    if let Some(cloud_box) = crate::cloud_boxes::presentation::presentation_cloud_box_value(session)
    {
        output.insert("cloudBox".to_string(), cloud_box);
    }
    // CDXC:ChatImport 2026-12-05: an imported chat whose agent history is gone opens on its chat,
    // like a Native chat, on every client (the user's pick "chat first"): it has no terminal until
    // its first message hands it over (chat_import/continued.rs).
    if crate::acp::session_is_non_cli(session) || crate::chat_import::is_read_only_import(session) {
        output.insert("nonCliMode".to_string(), Value::Bool(true));
    }
    if allow_local_lookups && !pid_str.is_empty() && !sid_str.is_empty() {
        if crate::acp::pending_switch::is_pending(pid_str, sid_str) {
            output.insert("switchToNativeQueued".to_string(), Value::Bool(true));
        }
        if crate::acp::host_mode_switching::is_raised(pid_str, sid_str) {
            output.insert("switchingHostMode".to_string(), Value::Bool(true));
        }
    }
    if activity == "attention" {
        let attention_card = if lifecycle_state == "running" {
            waiting_card
        } else {
            crate::connectors::waiting_connector_card(session)
                .or_else(|| crate::media::waiting_media_card(session))
        };
        let (attention, handover_uncached) = attention_state_from(
            session,
            generated_at,
            &resolved,
            attention_card,
            allow_local_lookups,
        );
        if handover_uncached {
            clock_dependent = true;
        }
        output.insert("attention".to_string(), attention);
    }
    /*
    CDXC:CommandPane 2026-08-08:
    Command-pane clients need the stable saved Action id to find the daemon
    session that already owns that Action. Publish only that identifier;
    command text and launch settings remain outside presentation snapshots.
    */
    insert_optional_string(&mut output, "commandId", string_field(session, "commandId"));
    // A side chat names its main session; the session lists leave it out (CDXC:SideChats
    // 2026-11-02 in server/src/side_chats/mod.rs).
    insert_optional_string(
        &mut output,
        "sideChatParentSessionId",
        crate::side_chats::parent_of(session),
    );
    // The chat that opened this terminal (agents/own_terminal.rs), named on its hover card.
    if let Some((project_id, session_id)) = crate::agents::own_terminal::opener_of(session) {
        output.insert("openedByProjectId".to_string(), project_id.into());
        output.insert("openedBySessionId".to_string(), session_id.into());
    }
    let is_flow_chat = crate::flow_agent::is_flow_chat(session);
    if is_flow_chat {
        output.insert("isFlowChat".to_string(), Value::Bool(true));
    }
    output.insert("createdAt".to_string(), value_field(session, "createdAt"));
    insert_optional_js_truthy_value(&mut output, "cwd", session.get("cwd").cloned());
    /*
    CDXC:Git 2026-07-29-00:00:
    Sidebar V2's card row reads branch / +n −n / PR badge from server-owned state.
    This is a READ of the background probe cache keyed by the session cwd — never
    a probe — so building a snapshot stays a pure in-memory projection. A cwd the
    background pass has not reached yet, a cwd outside any repository, and an
    older remote daemon all publish the same thing: no `gitStatus` key at all.

    CDXC:Git 2026-07-30 (effective cwd):
    The lookup key is the session's EFFECTIVE cwd — its own `cwd`, else the
    project's path — because agent sessions carry no cwd by design and run in the
    project root. The published `cwd` field above stays raw on purpose: V2 uses it
    to tell a managed worktree checkout apart from a project-root session.
    */
    if allow_local_lookups {
        insert_optional_value(
            &mut output,
            "gitStatus",
            crate::session_git_status::effective_session_git_cwd(session, Some(project))
                .and_then(|cwd| crate::session_git_status::published_session_git_status(&cwd)),
        );
        // Compute `work_targets` once and share it across `work` and `links`.
        let shared_targets = crate::work_mode::work_targets(project, session);
        // CDXC:WorkMode 2026-10-09 SEE-ALSO: `PresentationSession.work` in packages/gx-protocol/src/presentation.rs; absent outside work mode, and built from caches only (server/src/work_mode/).
        insert_optional_value(
            &mut output,
            "work",
            crate::work_mode::presentation_session_work_with_targets(
                project,
                session,
                &shared_targets,
            ),
        );
        // CDXC:SessionLinks 2026-10-24 SEE-ALSO: `PresentationSession.links` in packages/gx-protocol/src/presentation.rs; every session, built from caches only (server/src/session_links/).
        insert_optional_value(
            &mut output,
            "links",
            crate::session_links::presentation_session_links_with_targets(
                project,
                session,
                Some(&shared_targets),
            ),
        );
    }
    output.insert("groupId".to_string(), Value::String(group_id.to_string()));
    /*
    CDXC:SessionSleep 2026-08-22:
    `lastActiveAt` below falls back to `createdAt` so sorting and Last Active
    labels always have a timestamp, which leaves a session that has NEVER been
    active indistinguishable from one last active when it was created. Auto
    Sleep needs exactly that difference: an agent terminal nobody has prompted
    yet has no conversation to resume, because the agent publishes its session
    id at startup but writes no transcript until the first prompt. Sleeping one
    kills a provider whose stored resume reference points at a conversation
    that never existed, so the row can never be woken back into that agent.
    Publish the raw fact instead of asking clients to infer it from a timestamp
    this projection already rewrote.
    */
    output.insert(
        "hasEverBeenActive".to_string(),
        Value::Bool(
            string_field(session, "lastActiveAt").is_some_and(|value| !value.trim().is_empty()),
        ),
    );
    /*
    CDXC:Drafts 2026-08-28:
    A session created from the sidebar that has never received a user prompt.
    Published as a PRESENT-ONLY key — never `false` — so it reads identically to
    what a daemon predating drafts sends, and so promotion clears it through the
    same whole-object session upsert every other field uses. The sidebar swaps
    the agent logo for a pencil and dims the row on the strength of this alone.
    */
    if session_is_draft(session) {
        output.insert("isDraft".to_string(), Value::Bool(true));
    }
    output.insert("isFavorite".to_string(), Value::Bool(is_favorite(session)));
    /*
    CDXC:SessionTitles 2026-07-02-15:10:
    gxserver stages and submits first-prompt title commands itself through zmx, so presentation no longer carries a client Enter-submit flag. `isGeneratingFirstPromptTitle` stays published for client loading chrome only.
    */
    output.insert(
        "isGeneratingFirstPromptTitle".to_string(),
        Value::Bool(
            read_runtime_text(session, "gxserverFirstPromptAutoTitleStatus").as_deref()
                == Some("running"),
        ),
    );
    output.insert("isPinned".to_string(), value_field(session, "isPinned"));
    output.insert("isParked".to_string(), value_field(session, "isParked"));
    merge_object(&mut output, title);
    // A side chat is named by its question, not by the name its forked agent reports.
    if let Some(side_chat_title) = crate::side_chats::side_chat_title(session) {
        for key in ["title", "primaryTitle", "displayTitle"] {
            output.insert(key.to_string(), Value::String(side_chat_title.clone()));
        }
    }
    // In work mode a session the person never renamed is titled by its branch.
    if allow_local_lookups {
        if let Some(branch_title) = crate::work_mode::work_display_title(
            project,
            session,
            output.get("titleSource").and_then(Value::as_str),
        ) {
            output.insert("displayTitle".to_string(), Value::String(branch_title));
        }
    }
    output.insert("kind".to_string(), value_field(session, "kind"));
    let last_active = last_active_at(session);
    output.insert(
        "lastActiveAt".to_string(),
        Value::String(last_active.clone()),
    );
    output.insert(
        "lifecycleState".to_string(),
        Value::String(lifecycle_state.to_string()),
    );
    /*
    CDXC:AgentScreenDetection 2026-07-29-12:00:
    `meaningfulActivityAt` is the recency clients sort by: it ignores working
    blips shorter than the meaningful threshold and advances live while a
    session is meaningfully working. `workingStartedAt` lets sort layers tell
    whether the current working stint has qualified yet. `lastActiveAt` stays
    raw for auto-sleep and Last Active labels.
    */
    output.insert(
        "meaningfulActivityAt".to_string(),
        Value::String(
            resolved
                .meaningful_activity_at
                .clone()
                .unwrap_or(last_active),
        ),
    );
    output.insert(
        "providerSessionState".to_string(),
        Value::String(provider_state.to_string()),
    );
    output.insert("projectId".to_string(), value_field(session, "projectId"));
    output.insert("sessionId".to_string(), value_field(session, "sessionId"));
    // The refs this chat had before it moved to this project or computer, so an old link finds it
    // without the computer it left (gx-core session_deep_link.rs).
    if let Some(refs) = session
        .pointer(&format!(
            "/runtimeSettings/{}",
            crate::no_project::moved_refs::MOVED_FROM_REFS_KEY
        ))
        .filter(|refs| refs.as_array().is_some_and(|refs| !refs.is_empty()))
    {
        output.insert("movedFromRefs".to_string(), refs.clone());
    }
    if let Some(provider) = search_session_persistence_provider(session) {
        output.insert(
            "sessionPersistenceProvider".to_string(),
            Value::String(provider),
        );
    }
    insert_optional_js_truthy_value(
        &mut output,
        "sessionTag",
        session.get("sessionTag").cloned(),
    );
    /*
    CDXC:StateSync 2026-07-29-00:00:
    Sidebar V2's settled/snoozed shelves read server-owned lifecycle state, so
    presentation publishes it verbatim. Absent keys mean "never settled / never
    snoozed" — the same shape a pre-migration state.db and an older remote
    daemon produce. `settledOverrideAt` stays server-internal: it only exists so
    the sweep can decide when real activity has outrun an override.
    */
    insert_optional_string(&mut output, "settledAt", string_field(session, "settledAt"));
    insert_optional_string(
        &mut output,
        "settledOverride",
        string_field(session, "settledOverride"),
    );
    insert_present_value(
        &mut output,
        "sidebarOrder",
        session.get("sidebarOrder").cloned(),
    );
    // CDXC:Sidebar 2026-12-22 SEE-ALSO: server/src/domain/repository/session_manual_order.rs; when the row was lifted to the top of the Manual order, the tie-break among rows at `sidebarOrder` 0.
    insert_optional_string(
        &mut output,
        "sidebarOrderAt",
        read_runtime_text(session, crate::domain::repository::SIDEBAR_ORDER_AT_KEY),
    );
    insert_optional_string(
        &mut output,
        "lastUserMessageAt",
        read_runtime_text(
            session,
            crate::session_chat_send::sender_mark::LAST_USER_MESSAGE_AT_KEY,
        ),
    );
    insert_optional_string(&mut output, "snoozedAt", string_field(session, "snoozedAt"));
    insert_optional_string(
        &mut output,
        "snoozedUntil",
        string_field(session, "snoozedUntil"),
    );
    output.insert(
        "sortKey".to_string(),
        Value::String(
            precomputed_sort_key
                .map(str::to_string)
                .unwrap_or_else(|| session_sort_key(session)),
        ),
    );
    insert_optional_string(&mut output, "subtitle", subtitle);
    output.insert("surface".to_string(), value_field(session, "surface"));
    // Search leaves a coordinator's thread out, also one a coordinator on another computer
    // started here (CDXC:Coordinators 2026-12-05 DECISION in coordinators/user_lists.rs).
    if crate::coordinators::started_as_thread(session) {
        output.insert("startedByCoordinator".to_string(), Value::Bool(true));
    }
    insert_optional_value(
        &mut output,
        "titleObservation",
        title_observation_state(session),
    );
    output.insert(
        "tooltip".to_string(),
        Value::String(build_session_tooltip(
            project,
            session,
            output
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or_default(),
        )),
    );
    output.insert("updatedAt".to_string(), value_field(session, "updatedAt"));
    output.insert(
        "visibleInSidebarByDefault".to_string(),
        Value::Bool(
            string_field(session, "surface").as_deref() == Some("workspace")
                && matches!(lifecycle_state, "running" | "sleeping")
                && !is_flow_chat,
        ),
    );
    crate::agents::subworker_links::insert_remote_subworker_fields(&mut output, session);
    let working_started_at = if background_only {
        None
    } else {
        resolved.effective_working_started_at().or_else(|| {
            (raw_presentation_activity == "working")
                .then(|| compacting_detected_at.or(fleet_detected_at))
                .flatten()
        })
    };
    insert_optional_string(&mut output, "workingStartedAt", working_started_at);
    let background_work_detected_at = if lifecycle_state != "running" {
        None
    } else {
        crate::session_chat_compacting::session_chat_monitor_detected_at(session).or_else(|| {
            background_only
                .then(|| {
                    resolved
                        .background_only_since
                        .as_deref()
                        .filter(|since| !since.trim().is_empty())
                        .map(str::to_string)
                })
                .flatten()
        })
    };
    insert_optional_string(
        &mut output,
        "backgroundWorkDetectedAt",
        background_work_detected_at,
    );
    insert_optional_string(
        &mut output,
        "modelSelectionFailure",
        crate::session_chat_model_selection_alert::session_model_selection_failure(session),
    );
    insert_optional_string(
        &mut output,
        "sendFailure",
        crate::session_chat_send_failure::session_send_failure_dot(session),
    );
    if !pid_str.is_empty() && !sid_str.is_empty() {
        let attention_kind = output
            .get("attention")
            .and_then(|attention| attention.get("kind"))
            .and_then(Value::as_str)
            .map(str::to_string);
        let program_status = if allow_local_lookups {
            crate::program_status::presentation_program_status(pid_str, sid_str)
        } else {
            None
        }
        .or_else(|| {
            crate::program_status::native_program_status(
                session,
                activity,
                attention_kind.as_deref(),
                awaiting_approval,
                questions + needs_you,
            )
        });
        if let Some(program_status) = program_status {
            output.insert("programStatus".to_string(), program_status);
        }
    }
    output.insert("zmxName".to_string(), value_field(session, "zmxName"));
    (Value::Object(output), clock_dependent)
}

pub(crate) fn session_meaningful_activity_at(session: &Value, generated_at: &str) -> String {
    let generated_at_ms = parse_iso_ms(generated_at).unwrap_or_else(now_ms);
    meaningful_activity_at(session_agent_activity(session), generated_at_ms)
        .unwrap_or_else(|| last_active_at(session))
}

pub(crate) fn session_effective_working_started_at(
    session: &Value,
    generated_at: &str,
) -> Option<String> {
    let generated_at_ms = parse_iso_ms(generated_at).unwrap_or_else(now_ms);
    effective_working_started_at(session_agent_activity(session), generated_at_ms).or_else(|| {
        (presentation_activity(session, generated_at) == "working")
            .then(|| {
                crate::session_chat_compacting::session_chat_compacting_detected_at(session)
                    .or_else(|| {
                        crate::session_chat_compacting::session_chat_fleet_detected_at(session)
                    })
            })
            .flatten()
    })
}

/// CDXC:SessionStatus 2026-09-22 DECISION:
/// User: a Claude session whose footer still lists a background shell (or monitor) after its turn shows a grey dot in the sidebar instead of working or idle. The value is the screen detection's stable `detectedAt`, present only while the session runs and the footer still shows the line.
///
/// CDXC:SessionStatus 2026-12-14 WHY:
/// A turn that ended with only background work left (`backgroundOnlySince`: Claude's Stop with background tasks, Antigravity's "will wait" reply while its build runs) has no footer line on every agent, so it is background work too: the grey dot, never the yellow working dot. The published `activity` reads idle for such a stint (`project_presentation_session`), as the chat already did (CDXC:SessionStatus 2026-11-22 in session_chat_follower/registry.rs); before, the sidebar, phone and `ghostex sessions` kept "working" while the chat said Idle (Coordinators v2, an Antigravity thread waiting on its build).
pub(crate) fn session_background_work_detected_at(session: &Value) -> Option<String> {
    if effective_lifecycle_state(session) != "running" {
        return None;
    }
    crate::session_chat_compacting::session_chat_monitor_detected_at(session)
        .or_else(|| background_only_working_since(session))
}

/// When the current background-only stint began, while the session's working is only background
/// work its agent left running after its turn ended (`working_only_in_background`).
fn background_only_working_since(session: &Value) -> Option<String> {
    let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    if !working_only_in_background(session, &now) {
        return None;
    }
    session_agent_activity(session)
        .and_then(|activity| activity.get("backgroundOnlySince"))
        .and_then(Value::as_str)
        .filter(|since| !since.trim().is_empty())
        .map(str::to_string)
}

pub(crate) fn session_agent_activity(session: &Value) -> Option<&Value> {
    session
        .get("runtimeSettings")
        .and_then(Value::as_object)
        .and_then(|settings| settings.get("agentActivity"))
}

pub(crate) fn search_session_persistence_provider(session: &Value) -> Option<String> {
    let value = read_session_persistence_provider(session)?;
    matches!(value.as_str(), "tmux" | "zmx" | "zellij").then_some(value)
}

pub(crate) fn search_session_persistence_name(session: &Value, provider: &str) -> Option<String> {
    if provider == "zmx" {
        return read_provider_trimmed_text(session, "zmxName")
            .or_else(|| string_field(session, "zmxName"));
    }
    read_provider_trimmed_text(session, "providerName")
        .or_else(|| read_runtime_text(session, "sessionPersistenceName"))
}

pub(crate) fn read_session_persistence_provider(session: &Value) -> Option<String> {
    read_runtime_text(session, "sessionPersistenceProvider")
        .or_else(|| read_provider_trimmed_text(session, "provider"))
}

/*
CDXC:StateSync 2026-06-22-06:36:
Presentation snapshots are active-focused state, not full stopped history. Match TypeScript by keeping all active sessions, capping explicitly pinned/favorite/tagged stopped rows to the first 20 per project by presentation sort key, and treating null or empty tags as absent.
*/
pub(crate) fn select_presentation_sessions(sessions: Vec<Value>) -> Vec<Value> {
    select_presentation_sessions_generic(sessions)
}

pub(crate) fn select_presentation_sessions_generic<S: std::borrow::Borrow<Value>>(
    sessions: Vec<S>,
) -> Vec<S> {
    const RECENT_STOPPED_LIMIT_PER_PROJECT: usize = 20;
    let mut active = Vec::new();
    let mut pinned_stopped = Vec::new();
    for session in sessions {
        let value = session.borrow();
        if is_active(value) {
            active.push(session);
        } else if should_include_presentation_session(value) {
            pinned_stopped.push(session);
        }
    }
    /*
    CDXC:Sessions 2026-09-01:
    The cap picks by recency, newest first. It used to take the first 20 by
    presentation sort key, which orders lastActiveAt ascending — so in a
    project with more than 20 pinned/tagged stopped rows the OLDEST ones held
    every slot and a freshly stopped pinned session never appeared. The caller
    re-sorts the returned rows for display (snapshot.rs), so selection order
    here does not leak.
    */
    pinned_stopped.sort_by_key(|session| std::cmp::Reverse(last_active_at(session.borrow())));
    active.extend(
        pinned_stopped
            .into_iter()
            .take(RECENT_STOPPED_LIMIT_PER_PROJECT),
    );
    active
}

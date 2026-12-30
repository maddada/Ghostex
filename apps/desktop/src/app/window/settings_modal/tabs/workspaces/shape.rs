//! How many rows Settings > Workspaces has, by its answers alone: for the first visit ever, whose
//! skeletons would else be a guess. It gives the numbers that the drawn page remembers itself
//! ([`WorkspacesTab::remember`] in coming.rs), and nothing else of an answer.
use super::super::accounts;
use super::claude_accounts::{AccountsOf, WorkspaceAccountInfo, parse_accounts};
use super::coming::{list_of, unseen_among};
use super::*;

/// One of the page's reads: its path, its parameters and its answer, `None` when it failed.
pub(crate) type Answered = (&'static str, Value, Option<Value>);

const FOR_ALL: [&str; 3] = [
    "/api/readWorkspaces",
    "/api/readWorkModeStatus",
    "/api/readWorkspaceInstructions",
];
/// Stands in the remembered counts once the accounts were counted, for how many workspaces: one
/// that is on another computer has no accounts here.
pub(crate) const ACCOUNTS: &str = "workspaces/accounts";
const TRACKER: &str = "/api/readWorkTracker";
const TEAM: &str = "/api/readTeamSyncStatus";
const STEPS: &str = "/api/readTeamFlow";
const SLACK_FLOW: &str = "/api/readSlackFlowSettings";

fn answer<'a>(answered: &'a [Answered], path: &str, workspace_id: &str) -> Option<&'a Value> {
    let of = |params: &Value| text(params, "workspaceId") == workspace_id;
    let read = answered.iter().find(|read| read.0 == path && of(&read.1))?;
    read.2.as_ref()
}

fn workspaces_of(answered: &[Answered]) -> Vec<Value> {
    let answer = answer(answered, FOR_ALL[0], "");
    ordered(answer.and_then(|answer| answer.get("sidebarWorkspaces")))
}

/// The page's next read after those that ended, the same ones as when it opens but for the accounts
/// ([`next_accounts_read`]); `None` when there is no other.
pub(crate) fn next_read(answered: &[Answered]) -> Option<(&'static str, Value)> {
    let mut reads: Vec<(&str, Value)> = FOR_ALL.map(|path| (path, json!({}))).into();
    for workspace in workspaces_of(answered) {
        let id = text(&workspace, "workspaceId");
        reads.push((TRACKER, json!({ "workspaceId": id })));
        if text(&workspace, "kind") != "work" {
            continue;
        }
        reads.push((TEAM, json!({ "workspaceId": id, "live": true })));
        reads.push((STEPS, json!({ "workspaceId": id })));
        let team = answer(answered, TEAM, &id).map(team::TeamConnectionState::of);
        if team.is_some_and(|team| team.connected()) {
            reads.push((SLACK_FLOW, json!({ "workspaceId": id })));
        }
    }
    let ended = |read: &(&str, Value)| {
        let mut answered = answered.iter();
        answered.any(|(path, params, _)| *path == read.0 && *params == read.1)
    };
    reads.into_iter().find(|read| !ended(read))
}

/// Every list whose length these answers give, for `SettingsStore::remember_rows`.
pub(crate) fn shape(answered: &[Answered]) -> Vec<(String, usize)> {
    let workspaces = workspaces_of(answered);
    if workspaces.is_empty() {
        return Vec::new();
    }
    let mut rows = vec![(WORKSPACES.to_string(), workspaces.len())];
    for (at, workspace) in workspaces.iter().enumerate() {
        let id = text(workspace, "workspaceId");
        let mut has = |list: &str, count: usize| rows.push((list_of(at, list), count));
        let work = text(workspace, "kind") == "work";
        has("work", usize::from(work));
        if let Some(tracker) = answer(answered, TRACKER, &id) {
            has("tracker", 1 + usize::from(tracker::scope_missing(tracker)));
        }
        if let Some(status) = answer(answered, FOR_ALL[1], "") {
            let linear = linear_key_in(status.get("linearKeys"), &id);
            has("linear", usize::from(linear));
            let jira = jira::sign_in_of(status.get("jira"), &id);
            has("jira", usize::from(jira.is_some()));
        }
        // What only the workspace's own computer has isn't on the page of another.
        let here = text(workspace, "homeMachineId").trim().is_empty();
        let file = answer(answered, FOR_ALL[2], "").filter(|_| here);
        if let Some(file) = file.and_then(|files| files.get("workspaces")?.get(&id)) {
            has("lines", lines_of(file, "content", instructions::LINES));
        }
        if !work {
            continue;
        }
        let steps = answer(answered, STEPS, &id);
        if let Some(steps) = steps.filter(|steps| !flow_steps::stand_in_for_the_teams(steps)) {
            has("steps", steps["steps"].as_array().map_or(0, Vec::len));
        }
        let Some(team) = answer(answered, TEAM, &id).map(team::TeamConnectionState::of) else {
            continue;
        };
        if let Some(count) = coming::team_rows_of(&team) {
            has("team", count);
        }
        if let Some(flow) = answer(answered, SLACK_FLOW, &id).filter(|_| team.connected()) {
            has(
                "channels",
                flow["channelRepos"].as_array().map_or(0, Vec::len),
            );
            let lines = slack_flow::TEAM_INSTRUCTIONS_LINES;
            has("team-lines", lines_of(flow, "instructions", lines));
        }
    }
    rows
}

/// The reads that say how many accounts each workspace shows. The page's own read of them starts
/// Claude Swap and Codex Swap when they weren't read yet; this one waits until they were, so it is
/// asked apart from the others.
pub(crate) fn next_accounts_read(answered: &[Answered]) -> Option<(&'static str, Value)> {
    let reads = [
        (FOR_ALL[0], json!({})),
        (accounts::SHAPE, json!({ "forWorkspaces": true })),
    ];
    reads.into_iter().nth(answered.len())
}

/// The rows [`WorkspacesTab::remember_accounts`] keeps, by the answers of [`next_accounts_read`],
/// and [`ACCOUNTS`].
pub(crate) fn accounts_shape(answered: &[Answered]) -> Vec<(String, usize)> {
    let Some(accounts) = answer(answered, accounts::SHAPE, "") else {
        return Vec::new();
    };
    let of = |of| parse_accounts(accounts, of);
    let claude = of(AccountsOf::Claude);
    let shown = |accounts: &[WorkspaceAccountInfo]| {
        let shown = accounts.iter().filter(|account| !account.user_disabled);
        shown.count()
    };
    let (codex, grok) = (shown(&of(AccountsOf::Codex)), shown(&of(AccountsOf::Grok)));
    let mut rows = Vec::new();
    let mut counted = 0;
    for (at, workspace) in workspaces_of(answered).iter().enumerate() {
        if !text(workspace, "homeMachineId").trim().is_empty() {
            continue;
        }
        let unseen = unseen_among(&claude, &AccountsOf::Claude.selected(workspace));
        rows.extend([
            (list_of(at, "unseen"), unseen),
            (list_of(at, "claude"), shown(&claude)),
            (list_of(at, "codex"), codex),
            (list_of(at, "grok"), grok),
        ]);
        counted += 1;
    }
    rows.push((ACCOUNTS.to_string(), counted));
    rows
}

/// How many lines a box shows. Which of them wrap isn't known before the box is drawn.
fn lines_of(answer: &Value, key: &str, (least, most): (usize, usize)) -> usize {
    let lines = text(answer, key).split('\n').count();
    lines.clamp(least, most)
}

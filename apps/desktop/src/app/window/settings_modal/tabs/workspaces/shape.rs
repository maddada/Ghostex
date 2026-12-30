//! How many rows Settings > Workspaces has, by its answers alone: for the first visit ever, whose
//! skeletons would else be a guess. It gives the numbers that the drawn page remembers itself
//! ([`WorkspacesTab::remember`] in coming.rs), and nothing else of an answer.
use super::claude_accounts::{AccountsOf, parse_accounts};
use super::coming::{list_of, unseen_among};
use super::*;

/// One of the page's reads: its path, its parameters and its answer, `None` when it failed.
pub(crate) type Answered = (&'static str, Value, Option<Value>);

const FOR_ALL: [&str; 4] = [
    "/api/readWorkspaces",
    "/api/readWorkModeStatus",
    "/api/agentAccounts",
    "/api/readWorkspaceInstructions",
];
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

/// The page's next read after those that ended, the same ones as when it opens; `None` when there
/// is no other.
pub(crate) fn next_read(answered: &[Answered]) -> Option<(&'static str, Value)> {
    let mut reads: Vec<(&str, Value)> = FOR_ALL.map(|path| (path, json!({}))).into();
    reads[2].1 = json!({ "operation": "list", "cachedOnly": true });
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
        if let Some(accounts) = answer(answered, FOR_ALL[2], "").filter(|_| here) {
            let mut claude = parse_accounts(accounts, AccountsOf::Claude);
            let mut codex = parse_accounts(accounts, AccountsOf::Codex);
            let pinned = AccountsOf::Claude.selected(workspace);
            has("unseen", unseen_among(&claude, &pinned));
            claude.retain(|account| !account.user_disabled);
            codex.retain(|account| !account.user_disabled);
            has("claude", claude.len());
            has("codex", codex.len());
        }
        let file = answer(answered, FOR_ALL[3], "").filter(|_| here);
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

/// How many lines a box shows. Which of them wrap isn't known before the box is drawn.
fn lines_of(answer: &Value, key: &str, (least, most): (usize, usize)) -> usize {
    let lines = text(answer, key).split('\n').count();
    lines.clamp(least, most)
}

//! What of the page an answer still brings, as skeletons as large as the real rows
//! (CDXC:Settings 2026-12-30 in fields/steady.rs). The functions that draw the rows draw these too,
//! from a likely answer (`coming_rows` in fields/row.rs). It is there under a stand-in id and for
//! that call only, so nothing of it is saved, kept or read. How many rows each part had the last
//! time comes from the store, which keeps only the numbers.
use super::super::super::fields::{coming_rows, textarea_height, waiting_bar, waiting_name};
use super::claude_accounts::{AccountsOf, WorkspaceAccountInfo, parse_accounts};
use super::flow_steps::FlowStepsState;
use super::slack_flow::SlackFlowState;
use super::team::TeamConnectionState;
use super::tracker::TrackerState;
use super::*;
use gpui_component::input::TextareaState;
use gpui_component::v_flex;

const STAND_IN: &str = "coming-";
/// Marks the likely workspace that stands in for the default one.
pub(super) const LIKELY_DEFAULT: &str = "likelyDefault";
/// The rows of a workspace that has a team, as a member sees them; an owner has one more.
const MEMBER_ROWS: usize = 6;
/// The rows of one without a team: join one, or set one up.
const NO_TEAM_ROWS: usize = 2;
/// As many steps as every team begins with (server/src/work_mode/team_flow.rs).
const FIRST_STEPS: usize = 9;

/// The id that the workspace at `at` has while its skeletons are drawn.
pub(super) fn stand_in(at: usize) -> String {
    format!("{STAND_IN}{at}")
}

pub(super) fn is_stand_in(workspace_id: &str) -> bool {
    workspace_id.starts_with(STAND_IN)
}

pub(super) fn list_of(at: usize, list: &str) -> String {
    format!("workspaces/{at}/{list}")
}

/// How many of the accounts a workspace shows, the `pinned` ones or else all, have connectors that
/// were never seen.
pub(super) fn unseen_among(accounts: &[WorkspaceAccountInfo], pinned: &[String]) -> usize {
    let shown = accounts
        .iter()
        .filter(|account| !account.user_disabled)
        .filter(|account| pinned.is_empty() || pinned.contains(&account.id));
    shown.filter(|account| !account.connectors.detected).count()
}

/// How many rows a workspace's team has; `None` while its server didn't say whether the user owns
/// it.
pub(super) fn team_rows_of(team: &TeamConnectionState) -> Option<usize> {
    match (team.connected(), team.is_owner()) {
        (false, _) => Some(NO_TEAM_ROWS),
        (true, _) if team.unreachable() => None,
        (true, owner) => Some(MEMBER_ROWS + usize::from(owner)),
    }
}

/// `section` with a skeleton for its heading too, whose words it leaves blank.
pub(super) fn heading_comes(p: &SettingsPalette, at: usize, section: AnyElement) -> AnyElement {
    let heading = v_flex()
        .absolute()
        .top_0()
        .left(px(2.0))
        .gap(px(4.0))
        .child(waiting_name(p, at, 20.8))
        .when(!p.narrow, |heading| {
            heading.child(waiting_bar(p, 112.0, 18.85))
        });
    div()
        .relative()
        .w_full()
        .child(section)
        .child(heading)
        .into_any_element()
}

impl WorkspacesTab {
    /// How many rows `list` of the workspace at `at` had the last time, else `guess`.
    pub(super) fn last_rows(&self, at: usize, list: &str, guess: usize, cx: &App) -> usize {
        self.store.read(cx).skeleton_rows(&list_of(at, list), guess)
    }

    pub(super) fn remember(&self, at: usize, list: &str, rows: usize, cx: &mut App) {
        self.store.update(cx, |store, cx| {
            store.remember_rows(&list_of(at, list), rows, cx);
        });
    }

    /// Only how many lines the box shows, once it was drawn.
    pub(super) fn remember_lines(
        &self,
        at: usize,
        list: &str,
        text: &Entity<TextareaState>,
        (least, most): (usize, usize),
        cx: &mut App,
    ) {
        let text = text.read(cx);
        if text.text_bounds().is_none() {
            return;
        }
        let lines = text.display_map().wrap_row_count();
        self.remember(at, list, lines.clamp(least, most), cx);
    }

    /// The least height of `list`'s box. A box counts its lines when it is drawn, so until then, and
    /// as long as it only gives a skeleton its size, it is as high as the last time.
    pub(super) fn box_height(
        &self,
        at: usize,
        list: &str,
        text: &Entity<TextareaState>,
        (least, most): (usize, usize),
        cx: &App,
    ) -> f32 {
        let lines = match text.read(cx).text_bounds() {
            Some(_) => least,
            None => self.last_rows(at, list, least, cx).clamp(least, most),
        };
        textarea_height(lines)
    }

    /// The workspaces while not even they are known: nothing but how many there were and which of
    /// them were for work.
    pub(super) fn likely_workspaces(&self, cx: &App) -> Value {
        let count = self.store.read(cx).skeleton_rows(WORKSPACES, 1).max(1);
        let for_work = |at: &usize| self.last_rows(*at, "work", 0, cx) > 0;
        // The one everybody has is Personal.
        let default = (0..count).find(|at| !for_work(at));
        let mut workspaces = serde_json::Map::new();
        for at in 0..count {
            let workspace = json!({
                "workspaceId": stand_in(at),
                "kind": if for_work(&at) { "work" } else { "personal" },
                LIKELY_DEFAULT: default == Some(at),
            });
            workspaces.insert(stand_in(at), workspace);
        }
        let order: Vec<String> = (0..count).map(stand_in).collect();
        json!({ "order": order, "workspaces": workspaces })
    }

    pub(super) fn coming_tracker_rows(
        &mut self,
        p: &SettingsPalette,
        at: usize,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let id = stand_in(at);
        let scope_missing = self.last_rows(at, "tracker", 1, cx) > 1;
        self.trackers
            .insert(id.clone(), TrackerState::likely(scope_missing));
        let rows = coming_rows(|| self.tracker_rows(p, &id, cx));
        self.trackers.remove(&id);
        rows
    }

    /// The accounts of `workspace`. The sidebar knows most of them, so they get their real sizes.
    pub(super) fn coming_accounts_rows(
        &mut self,
        p: &SettingsPalette,
        at: usize,
        workspace: &Value,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let claude = self.likely_accounts(at, AccountsOf::Claude, workspace, cx);
        let codex = self.likely_accounts(at, AccountsOf::Codex, workspace, cx);
        let grok = self.likely_accounts(at, AccountsOf::Grok, workspace, cx);
        let claude = std::mem::replace(&mut self.claude_accounts, claude);
        let codex = std::mem::replace(&mut self.codex_accounts, codex);
        let grok = std::mem::replace(&mut self.grok_accounts, grok);
        let rows = coming_rows(|| self.accounts_rows(p, workspace, cx));
        self.claude_accounts = claude;
        self.codex_accounts = codex;
        self.grok_accounts = grok;
        rows
    }

    fn likely_accounts(
        &self,
        at: usize,
        of: AccountsOf,
        workspace: &Value,
        cx: &App,
    ) -> Vec<WorkspaceAccountInfo> {
        let in_sidebar: Vec<&Value> = (self.store.read(cx).request().sidebar_accounts.iter())
            .filter(|account| {
                account["titlebarMachine"] == ghostex_gx_core::LOCAL_MACHINE_ID
                    && account["hub"] != true
                    && account["usageOnly"] != true
            })
            .collect();
        let mut accounts = parse_accounts(&json!({ "accounts": in_sidebar }), of);
        accounts.retain(|account| !account.user_disabled);
        let pinned = of.selected(workspace);
        let mut missing = pinned.clone();
        missing.retain(|id| accounts.iter().all(|account| &account.id != id));
        let (list, guess) = match of {
            AccountsOf::Claude => ("claude", 1),
            AccountsOf::Codex => ("codex", 0),
            AccountsOf::Grok => ("grok", 0),
        };
        let count = self
            .last_rows(at, list, guess, cx)
            .max(accounts.len() + missing.len());
        // An account whose connectors were never seen has one line more.
        let unseen = unseen_among(&accounts, &pinned);
        let mut unseen_left = self.last_rows(at, "unseen", 0, cx).saturating_sub(unseen);
        for more in accounts.len()..count {
            let id = missing.pop().unwrap_or_else(|| stand_in(more));
            accounts.push(WorkspaceAccountInfo::likely(id, unseen_left == 0));
            unseen_left = unseen_left.saturating_sub(1);
        }
        accounts
    }

    pub(super) fn remember_accounts(&self, at: usize, workspace: &Value, cx: &mut App) {
        let shown = |accounts: &[WorkspaceAccountInfo]| {
            let shown = accounts.iter().filter(|account| !account.user_disabled);
            shown.count()
        };
        let pinned = AccountsOf::Claude.selected(workspace);
        let unseen = unseen_among(&self.claude_accounts, &pinned);
        self.remember(at, "unseen", unseen, cx);
        self.remember(at, "claude", shown(&self.claude_accounts), cx);
        self.remember(at, "codex", shown(&self.codex_accounts), cx);
        self.remember(at, "grok", shown(&self.grok_accounts), cx);
    }

    /// Whether the workspace `id` has a team and whether the user owns it: as it is, or as it was
    /// the last time.
    fn likely_team(&self, at: usize, id: &str, cx: &App) -> (bool, bool) {
        match self.team.get(id).filter(|team| team.answered()) {
            Some(team) => (team.connected(), team.is_owner()),
            None => {
                let rows = self.last_rows(at, "team", NO_TEAM_ROWS, cx);
                (rows >= MEMBER_ROWS, rows > MEMBER_ROWS)
            }
        }
    }

    pub(super) fn coming_team_rows(
        &mut self,
        p: &SettingsPalette,
        at: usize,
        workspace_name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let id = stand_in(at);
        let (connected, owner) = self.likely_team(at, &id, cx);
        self.team
            .insert(id.clone(), TeamConnectionState::likely(connected, owner));
        let rows = coming_rows(|| self.team_rows(p, &id, workspace_name, window, cx));
        self.team.remove(&id);
        rows
    }

    /// The Team flow section of the workspace `of`, where it has a team.
    pub(super) fn coming_slack_flow(
        &mut self,
        p: &SettingsPalette,
        at: usize,
        of: &str,
        workspace_name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (connected, owner) = self.likely_team(at, of, cx);
        if !connected {
            return None;
        }
        let id = stand_in(at);
        let channels = self.last_rows(at, "channels", 0, cx);
        self.team
            .insert(id.clone(), TeamConnectionState::likely(true, owner));
        self.slack_flows
            .insert(id.clone(), SlackFlowState::likely(owner, channels));
        let section =
            coming_rows(|| self.slack_flow_section(p, at, &id, workspace_name, window, cx));
        self.team.remove(&id);
        self.slack_flows.remove(&id);
        section
    }

    /// The Team-flow steps section of the workspace `of`.
    pub(super) fn coming_flow_steps(
        &mut self,
        p: &SettingsPalette,
        at: usize,
        of: &str,
        workspace_name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (team, owner) = self.likely_team(at, of, cx);
        let steps = self.last_rows(at, "steps", FIRST_STEPS, cx);
        let id = stand_in(at);
        self.flow_steps.insert(
            id.clone(),
            FlowStepsState::likely(team, owner || !team, steps),
        );
        let section = coming_rows(|| self.flow_steps_section(p, &id, workspace_name, window, cx));
        self.flow_steps.remove(&id);
        section
    }
}

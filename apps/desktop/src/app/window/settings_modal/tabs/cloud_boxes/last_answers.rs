//! What keeps the page still while its answers come in (fields/steady.rs has the user's decision).
//! The first visit after the app's start draws the whole page from the first frame, in the shape the
//! last visit left (which services were on, how many rows each list had), with a skeleton for each
//! thing only an answer brings ([`CloudBoxesTab::to_come`]). A read that fails leaves its skeletons,
//! and the line under the page's title says why. Opened again, the page starts with what it knew,
//! which is only drawn: its buttons wait for this visit's own answer (`CloudState::held`).
use super::super::super::fields::{keep_answer, last_answer, say_unread, unread_line};
use super::super::super::palette::SettingsPalette;
use super::CloudBoxesTab;
use super::cloud_limit::DailyLimit;
use super::cloud_state::{AGENTBOX_BOXES, AGENTBOX_STATUS, CloudState};
use super::model::{BoxRow, ProviderKind, provider_rows, status_summary};
use ghostex_gx_protocol::cloud_box::{
    CloudAgentLogin, CloudBox, CloudBoxSessionRow, CloudBoxSize, CloudPrices, CloudProvider,
    CloudRunBox, CloudSpend, ServiceAbout,
};
use gpui::{App, Context};
use serde_json::Value;
use std::collections::HashSet;

/// The page's name for the app's memory of answers.
const PAGE: &str = "cloudBoxes";
const KEY: &str = "answers";

/// The lists that remember how many rows they had (`SettingsStore::skeleton_rows`).
pub(super) const AWAKE_BOXES: &str = "cloudBoxes/awake";
pub(super) const ASLEEP_BOXES: &str = "cloudBoxes/asleep";
pub(super) const ACCOUNTS: &str = "cloudBoxes/accounts";
/// With the group's heading: 0 without AgentBox, which has no such group.
pub(super) const AGENTBOX_ROWS: &str = "cloudBoxes/agentbox";
pub(super) const SERVERS: &str = "cloudBoxes/servers";

/// The reads that say which shape the page has (service_groups.rs).
const FIRST_READS: [&str; 7] = [
    "providers",
    "sizes",
    "runLimit",
    "spend",
    "list",
    "runs",
    "agentLogins",
];

#[derive(Clone)]
pub(super) struct LastAnswers {
    providers: Option<Vec<CloudProvider>>,
    spend: Option<CloudSpend>,
    boxes: Option<Vec<CloudBox>>,
    run_boxes: Option<Vec<CloudRunBox>>,
    logins: Option<Vec<CloudAgentLogin>>,
    limit: Option<DailyLimit>,
    sizes: Vec<CloudBoxSize>,
    prices: Vec<CloudPrices>,
    about: Vec<ServiceAbout>,
    /// `/api/agentbox`'s `status` and `list`.
    pub(super) agentbox: Option<Value>,
    pub(super) agentbox_boxes: Option<Vec<BoxRow>>,
}

impl LastAnswers {
    pub(super) fn read() -> Option<Self> {
        last_answer(PAGE, None, KEY)
    }
}

impl CloudState {
    /// The state a page opens with.
    pub(super) fn starting_from(last: Option<LastAnswers>) -> Self {
        let mut state = Self {
            unanswered: HashSet::from(FIRST_READS),
            ..Self::default()
        };
        let Some(last) = last else {
            return state;
        };
        let complete = last.providers.is_some()
            && last.spend.is_some()
            && last.boxes.is_some()
            && last.run_boxes.is_some()
            && last.logins.is_some()
            && last.limit.is_some()
            && !last.about.is_empty();
        if complete {
            state.unanswered.clear();
        }
        state.providers = last.providers;
        state.spend = last.spend;
        state.boxes = last.boxes;
        state.run_boxes = last.run_boxes;
        state.logins = last.logins;
        state.limit = last.limit;
        state.sizes = last.sizes;
        state.prices = last.prices;
        state.about = last.about;
        state
    }
}

/// The accounts without the page of a sign-in that is under way: it belongs to that sign-in, which
/// can be over by the next visit.
fn without_sign_in_pages(mut logins: Vec<CloudAgentLogin>) -> Vec<CloudAgentLogin> {
    for login in &mut logins {
        login.auth_url = None;
    }
    logins
}

/// What the page draws of a service: the account's id at the service and what the key is for aren't.
fn drawn_service(provider: CloudProvider) -> CloudProvider {
    CloudProvider {
        org_id: None,
        connected_at: None,
        purpose: None,
        ..provider
    }
}

/// What the page draws of a chat's box: how to reach it, its folders and its repository aren't.
fn drawn_box(row: CloudBox) -> CloudBox {
    CloudBox {
        // Only whether there is one.
        provider_box_id: row.provider_box_id.map(|_| String::new()),
        // Its last part stands for the project's name.
        project_key: (row.project_key.trim_end_matches('/').rsplit('/').next())
            .unwrap_or_default()
            .to_string(),
        snapshot_id: None,
        tailcat_address: None,
        gxserver_version: None,
        private_dir: None,
        created_by: None,
        snapshot_update_reason: None,
        sessions: (row.sessions.into_iter())
            .map(|chat| CloudBoxSessionRow {
                branch: None,
                agent_session_id: None,
                home_session_id: None,
                ..chat
            })
            .collect(),
        ..row
    }
}

/// The boxes without the address of what runs in them: it can carry a key, and it ends with the box.
fn without_addresses(mut boxes: Vec<BoxRow>) -> Vec<BoxRow> {
    for row in &mut boxes {
        row.web_url = None;
    }
    boxes
}

impl CloudBoxesTab {
    /// Keeps what the page knows for the next time it opens, and how long its lists are also for the
    /// next start of the app.
    pub(super) fn remember_answers(&self, cx: &mut Context<Self>) {
        let cloud = &self.cloud;
        let answers = LastAnswers {
            providers: (cloud.providers.clone())
                .map(|rows| rows.into_iter().map(drawn_service).collect()),
            spend: cloud.spend.clone(),
            boxes: (cloud.boxes.clone()).map(|rows| rows.into_iter().map(drawn_box).collect()),
            run_boxes: cloud.run_boxes.clone(),
            logins: cloud.logins.clone().map(without_sign_in_pages),
            limit: cloud.limit.clone(),
            sizes: cloud.sizes.clone(),
            prices: cloud.prices.clone(),
            about: cloud.about.clone(),
            agentbox: self.status.clone(),
            agentbox_boxes: self.boxes.clone().map(without_addresses),
        };
        keep_answer(PAGE, None, KEY, answers);
        let (awake, asleep) = self.box_counts().unzip();
        let servers = |status: &Value| {
            let rows = provider_rows(Some(status));
            let servers = rows
                .iter()
                .filter(|row| row.kind == ProviderKind::RemoteDocker);
            servers.count()
        };
        let accounts = |logins: &Vec<CloudAgentLogin>| {
            let listed =
                |login: &&CloudAgentLogin| matches!(login.agent.as_str(), "claude" | "codex");
            logins.iter().filter(listed).count()
        };
        let agentbox = self.status.as_ref().and_then(|status| {
            let summary = status_summary(Some(status));
            if !summary.supported || summary.installed == Some(false) {
                return Some(0);
            }
            self.boxes.as_ref().map(|boxes| boxes.len() + 1)
        });
        let lists = [
            (AWAKE_BOXES, awake),
            (ASLEEP_BOXES, asleep),
            (ACCOUNTS, cloud.logins.as_ref().map(accounts)),
            (AGENTBOX_ROWS, agentbox),
            (SERVERS, self.status.as_ref().map(servers)),
        ];
        self.store.update(cx, |store, cx| {
            for (list, rows) in lists {
                if let Some(rows) = rows {
                    store.remember_rows(list, rows, cx);
                }
            }
        });
    }

    /// How many rows the skeleton of `list` has: as many as the last visit saw, else `guess`.
    pub(super) fn rows_to_come(&self, list: &str, guess: usize, cx: &App) -> usize {
        self.store.read(cx).skeleton_rows(list, guess)
    }

    /// Whether nothing is known of what `read` brings, also when it failed: a skeleton stands there.
    /// Without a server no answer comes, and the rows say so.
    pub(super) fn to_come(&self, read: &str, cx: &App) -> bool {
        let cloud = &self.cloud;
        self.rpc_available(cx)
            && match read {
                "providers" => cloud.providers.is_none(),
                "sizes" => cloud.about.is_empty() && cloud.heard.get("sizes") != Some(&true),
                "runLimit" => cloud.limit.is_none(),
                "spend" => cloud.spend.is_none(),
                // Both kinds of boxes stand in one list. With one of them it is shown, also when
                // the other couldn't be read.
                "list" => {
                    let (chats, runs) = (cloud.boxes.as_deref(), cloud.run_boxes.as_deref());
                    let some = chats.is_some_and(|rows| !rows.is_empty())
                        || runs.is_some_and(|rows| !rows.is_empty());
                    (chats.is_none() && (!some || cloud.boxes_error.is_none()))
                        || (runs.is_none() && (!some || cloud.runs_error.is_none()))
                }
                "agentLogins" => cloud.logins.is_none(),
                AGENTBOX_STATUS => self.status.is_none(),
                AGENTBOX_BOXES => self.boxes.is_none(),
                _ => false,
            }
    }

    /// Says under the page's title what couldn't be read, while its skeletons stay. What an earlier
    /// visit knew says it in its own part, and AgentBox in its row.
    pub(super) fn say_what_is_unread(&self, p: &SettingsPalette, cx: &mut Context<Self>) {
        let cloud = &self.cloud;
        let words = [
            (
                "providers",
                &cloud.providers_error,
                "Ghostex could not read the services: {error}",
            ),
            (
                "sizes",
                &cloud.sizes_error,
                "Ghostex could not read the services: {error}",
            ),
            (
                "list",
                &cloud.boxes_error,
                "Ghostex could not read your boxes: {error}",
            ),
            (
                "list",
                &cloud.runs_error,
                "Ghostex could not read your boxes: {error}",
            ),
            (
                "runLimit",
                &cloud.limit_error,
                "Ghostex could not read today's costs: {error}",
            ),
            (
                "spend",
                &cloud.spend_error,
                "Ghostex could not read this month's costs: {error}",
            ),
            (
                "agentLogins",
                &cloud.logins_error,
                "Ghostex could not read your accounts: {error}",
            ),
        ];
        let app: &App = cx;
        let failed = (words.into_iter())
            .filter(|(read, ..)| self.to_come(read, app))
            .find_map(|(read, error, words)| Some((read, error.as_ref()?, words)));
        let Some((read, error, words)) = failed else {
            return;
        };
        let line = unread_line(
            p,
            "cloud-boxes-unread",
            &ghostex_i18n::tr_args(words, &[("error", error)]),
            cloud.loading.contains(read),
            |page: &mut Self, _window, cx| {
                page.cloud.regroup = true;
                page.refresh_all(cx);
            },
            cx,
        );
        say_unread(line, cx);
    }

    /// Whether the page still waits for its first answers. One that failed counts too.
    pub(super) fn waits_for_answers(&self, cx: &App) -> bool {
        self.rpc_available(cx) && !self.cloud.unanswered.is_empty()
    }

    /// Whether nothing is known about AgentBox yet.
    pub(super) fn checks_agentbox(&self, cx: &App) -> bool {
        self.rpc_available(cx) && self.status.is_none() && self.status_error.is_none()
    }
}

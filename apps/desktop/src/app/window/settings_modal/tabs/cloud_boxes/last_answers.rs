//! What keeps the page still while its answers come in (fields/steady.rs has the user's decision).
//! Everything of `/api/cloudBoxes` that the page starts with comes from gxserver's own database, so
//! the page is drawn once, when all of it is there: a notice, a longer list or another set of
//! services would push what stands below it. `agentbox doctor` can take many seconds; its row and
//! the Advanced part keep their own room. Opened again, the page starts with what it knew, which is
//! only drawn: its buttons wait for this visit's own answer (`CloudState::held`).
use super::super::super::fields::{keep_answer, last_answer};
use super::super::super::palette::SettingsPalette;
use super::CloudBoxesTab;
use super::cloud_limit::DailyLimit;
use super::cloud_state::CloudState;
use super::model::BoxRow;
use crate::app::window::hsla;
use ghostex_gx_protocol::cloud_box::{
    CloudAgentLogin, CloudBox, CloudBoxSize, CloudPrices, CloudProvider, CloudRunBox, CloudSpend,
    ServiceAbout,
};
use gpui::{AnyElement, App, IntoElement as _, ParentElement as _, Styled as _, div, px};
use serde_json::Value;
use std::collections::HashSet;

/// The page's name for the app's memory of answers.
const PAGE: &str = "cloudBoxes";
const KEY: &str = "answers";

/// The reads the page waits for before its first draw.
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

/// The boxes without the address of what runs in them: it can carry a key, and it ends with the box.
fn without_addresses(mut boxes: Vec<BoxRow>) -> Vec<BoxRow> {
    for row in &mut boxes {
        row.web_url = None;
    }
    boxes
}

impl CloudBoxesTab {
    /// Keeps what the page knows for the next time it opens.
    pub(super) fn remember_answers(&self) {
        let cloud = &self.cloud;
        let answers = LastAnswers {
            providers: cloud.providers.clone(),
            spend: cloud.spend.clone(),
            boxes: cloud.boxes.clone(),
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

/// The quiet words at the end of the page while what comes there isn't known.
pub(super) fn waiting_words(p: &SettingsPalette, words: &'static str) -> AnyElement {
    div()
        .px(px(2.0))
        .text_size(px(13.0))
        .line_height(px(18.85))
        .text_color(hsla(p.muted))
        .child(ghostex_i18n::tr(words))
        .into_any_element()
}

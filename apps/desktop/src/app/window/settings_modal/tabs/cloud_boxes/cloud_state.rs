//! What the Cloud Boxes part of the page (Instabox, Boat, and the debug-only Local provider)
//! reads from gxserver's `/api/cloudBoxes`, and the reads themselves. The shapes are
//! `ghostex_gx_protocol::cloud_box`; a read that fails keeps the last answer and shows the error.
use super::super::super::fields::{ListItemStatus, Off, OpenMenu, Wait};
use super::super::super::store::store_gxserver_rpc;
use super::CloudBoxesTab;
use super::rows::Line;
use ghostex_gx_protocol::cloud_box::{
    AgentLoginsResult, CloudAgentLogin, CloudAgentLoginState, CloudBox, CloudBoxSize, CloudPrices,
    CloudProvider, CloudRunBox, CloudSpend, ListResult, ProvidersResult, ServiceAbout, SizesResult,
};
use gpui::{App, Context, Entity, Task};
use gpui_component::input::InputState;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
use std::time::Duration;

pub(super) const CLOUD_BOXES_ROUTE: &str = ghostex_gx_protocol::cloud_box::CLOUD_BOXES_ROUTE;
/// The names of `/api/agentbox`'s two reads in [`CloudState::held`].
pub(super) const AGENTBOX_STATUS: &str = "agentbox status";
pub(super) const AGENTBOX_BOXES: &str = "agentbox list";
const READ_TIMEOUT: Duration = Duration::from_secs(30);
/// While a sign-in waits for the browser or a box is on its way, the page re-reads this often.
const MOVING_INTERVAL: Duration = Duration::from_secs(3);
/// While a box is awake its state and its cost change by themselves.
const AWAKE_INTERVAL: Duration = Duration::from_secs(15);

/// Which Connect form is open under a provider row.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum ConnectForm {
    /// Paste an API key.
    Key,
    /// Boat's browser sign-in asks for the account's email first.
    Email,
    /// A browser sign-in is waiting for the user.
    Waiting {
        connect_id: String,
        auth_url: Option<String>,
        user_code: Option<String>,
    },
}

#[derive(Default)]
pub(super) struct CloudState {
    pub(super) providers: Option<Vec<CloudProvider>>,
    pub(super) providers_error: Option<String>,
    pub(super) sizes_error: Option<String>,
    pub(super) limit_error: Option<String>,
    pub(super) spend: Option<CloudSpend>,
    pub(super) spend_error: Option<String>,
    pub(super) boxes: Option<Vec<CloudBox>>,
    pub(super) boxes_error: Option<String>,
    /// The boxes agents run commands on.
    pub(super) run_boxes: Option<Vec<CloudRunBox>>,
    pub(super) runs_error: Option<String>,
    /// The boxes that are asleep show under their fold.
    pub(super) asleep_open: bool,
    pub(super) logins: Option<Vec<CloudAgentLogin>>,
    pub(super) logins_error: Option<String>,
    /// The Claude account whose Remove was pressed once: its row says the token still works at
    /// Claude and asks again.
    pub(super) removing_login: Option<String>,
    /// The open form for a Claude token the user already has.
    pub(super) token_paste: Option<super::super::accounts::token_paste::TokenPaste>,
    pub(super) sizes: Vec<CloudBoxSize>,
    pub(super) prices: Vec<CloudPrices>,
    pub(super) about: Vec<ServiceAbout>,
    /// service_groups.rs: the services on top at the last draw, the ones that moved there during
    /// this visit, and whether the fold of the others started open.
    pub(super) shown_on: Option<Vec<&'static str>>,
    pub(super) moved: Vec<&'static str>,
    pub(super) rest_open: Option<bool>,
    /// An answer sorted them; until then only what the last visit saw did.
    pub(super) sorted: bool,
    pub(super) limit: Option<super::cloud_limit::DailyLimit>,
    /// The daily limit's number box and the number it was given.
    pub(super) limit_input: Option<(Entity<InputState>, String)>,
    /// The monthly limit's.
    pub(super) cap_input: Option<(Entity<InputState>, String)>,
    /// The row whose ⋯ menu is open.
    pub(super) more_menu: Option<OpenMenu>,
    /// Reads in flight, by action.
    pub(super) loading: HashSet<&'static str>,
    /// Since when the boxes or their costs are being read, for Refresh.
    pub(super) refreshing: Wait,
    /// Those of them that a change made here has overtaken: their answer can be from before it, so
    /// it isn't used and another read follows.
    pub(super) overtaken: HashSet<&'static str>,
    /// The reads that answered on this visit, by name, and whether one of each worked.
    pub(super) heard: HashMap<&'static str, bool>,
    /// Since when this visit waits for them.
    pub(super) wait: Wait,
    /// The first reads that haven't answered: until then the page may still change its shape
    /// (last_answers.rs).
    pub(super) unanswered: HashSet<&'static str>,
    /// A deep link's section, kept until the page knows whether it has it.
    pub(super) linked: Option<String>,
    /// What the first draw showed stays for the visit: whether it is a first visit
    /// (service_groups.rs), and the notices at the top, by id (notices.rs).
    pub(super) first_visit: Option<bool>,
    pub(super) top_notices: Option<Vec<String>>,
    /// The user connected, disconnected or set something up: the next draw sorts the services anew.
    pub(super) regroup: bool,
    /// Provider ids, box ids and account ids with an action in flight.
    pub(super) busy: HashSet<String>,
    /// The last action that failed: the row it was pressed on and what to say there. The app's own
    /// messages would come up behind Settings in the browser version.
    pub(super) failed: Option<(String, String)>,
    /// The provider whose Connect form is open, and the form.
    pub(super) connect: Option<(String, ConnectForm)>,
    pub(super) connect_error: Option<String>,
    /// The masked key box and the email box of the open form (made on first render, which has
    /// the window).
    pub(super) key_input: Option<Entity<InputState>>,
    pub(super) email_input: Option<Entity<InputState>>,
    /// The box whose Delete waits for its confirmation.
    pub(super) confirm_delete: Option<String>,
    /// Boxes whose delete was refused (unpushed work): the reason, and Delete Anyway is offered.
    pub(super) needs_force: HashMap<String, String>,
    /// The next read, and how long it waits.
    pub(super) poll: Option<(Duration, Task<()>)>,
    /// The page was drawn since the last read: a page out of view stops reading.
    pub(super) drawn: bool,
}

impl CloudState {
    /// Something on the page is still moving: a browser sign-in, a Claude box token being made, or
    /// a box starting, stopping or deleting.
    fn moving(&self) -> bool {
        matches!(self.connect, Some((_, ConnectForm::Waiting { .. })))
            || self.logins.as_ref().is_some_and(|logins| {
                logins
                    .iter()
                    .any(|login| login.state == CloudAgentLoginState::Waiting)
            })
            || self.boxes.as_ref().is_some_and(|boxes| {
                boxes.iter().any(|row| {
                    row.state.is_starting()
                        || matches!(row.state.as_str(), "deleting" | "creating" | "booting")
                })
            })
    }

    fn poll_interval(&self) -> Option<Duration> {
        let awake = || {
            let mut chats = self.boxes.iter().flatten();
            let mut runs = self.run_boxes.iter().flatten();
            chats.any(|row| row.state.is_reachable()) || runs.any(super::run_boxes::awake)
        };
        if self.moving() {
            Some(MOVING_INTERVAL)
        } else {
            awake().then_some(AWAKE_INTERVAL)
        }
    }

    /// Notes that this visit's own `read` answered.
    pub(super) fn note_answer(&mut self, read: &'static str, worked: bool) {
        *self.heard.entry(read).or_default() |= worked;
    }

    /// Why what the page shows of `read` can't be used yet: an earlier visit knew it, and this
    /// one's own read is still out or failed. A button says it as the reason it is off.
    pub(super) fn held(&self, read: &'static str) -> Option<&'static str> {
        match self.heard.get(read) {
            Some(true) => None,
            Some(false) => Some("Last check failed"),
            None => Some("Checking…"),
        }
    }

    /// Whether what acts on `read` is off, as [`Self::held`] says why.
    pub(super) fn off(&self, read: &'static str, cx: &App) -> Off {
        let heard = self.heard.get(read).copied();
        (self.wait).off(heard == Some(true), heard == Some(false), cx)
    }

    /// What Refresh reads is on its way.
    fn reads_boxes(&self) -> bool {
        self.loading.contains("list") || self.loading.contains("spend")
    }

    /// Whether Refresh is off. The page also reads by itself, so it dims only when that takes long.
    pub(super) fn refresh_off(&self, cx: &App) -> Off {
        self.refreshing.off(!self.reads_boxes(), false, cx)
    }

    /// A change made here is done: `read`, if it is out, is from before it.
    pub(super) fn overtake(&mut self, read: &'static str) {
        if self.loading.contains(read) {
            self.overtaken.insert(read);
        }
    }

    /// What gxserver says about the service.
    pub(super) fn about(&self, id: &str) -> Option<&ServiceAbout> {
        self.about
            .iter()
            .find(|about| about.provider.as_str() == id)
    }

    pub(super) fn provider(&self, id: &str) -> Option<&CloudProvider> {
        self.providers
            .as_ref()?
            .iter()
            .find(|provider| provider.id.as_str() == id)
    }
}

fn parse<T: DeserializeOwned>(result: Result<Value, String>) -> Result<T, String> {
    let value = result.map_err(|error| {
        if error.trim().is_empty() {
            ghostex_i18n::tr("gxserver did not answer.").to_string()
        } else {
            error
        }
    })?;
    serde_json::from_value(value).map_err(|error| {
        ghostex_i18n::tr_args(
            "Unexpected answer: {error}",
            &[("error", &error.to_string())],
        )
    })
}

impl CloudBoxesTab {
    /// Says on row `id` that something pressed there failed, until the next thing is pressed. Gx
    /// Air's page has rows of its own, so there it is one of the app's messages.
    pub(super) fn fail(&mut self, id: &str, title: &str, error: &str, cx: &mut Context<Self>) {
        if self.store.read(cx).request().air {
            self.toast("error", title, error, cx);
        }
        // What follows is for an agent that got this answer: which command to run.
        let error = error.split(" Run `ghostex").next().unwrap_or(error);
        let error = ghostex_i18n::tr_sent(error);
        self.cloud.failed = Some((id.to_string(), format!("{title}: {error}")));
        cx.notify();
    }

    /// The words of a failure on row `id`.
    pub(super) fn failure_of(&self, id: &str) -> Option<&str> {
        (self.cloud.failed.as_ref())
            .filter(|(failed, _)| failed == id)
            .map(|(_, words)| words.as_str())
    }

    /// What row `id` says instead of its own line after a failure.
    pub(super) fn failed_line(&self, id: &str) -> Option<Line> {
        (self.failure_of(id)).map(|words| Line::new(ListItemStatus::Warning, words))
    }

    /// One `/api/cloudBoxes` call; `reply` runs on the page.
    pub(super) fn cloud_rpc(
        &self,
        action: &str,
        params: Value,
        timeout: Duration,
        reply: impl FnOnce(&mut Self, Result<Value, String>, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let mut body = match params {
            Value::Object(map) => map,
            _ => Map::new(),
        };
        body.insert("action".into(), json!(action));
        let this = cx.weak_entity();
        store_gxserver_rpc(
            &self.store.clone(),
            CLOUD_BOXES_ROUTE,
            Value::Object(body),
            timeout,
            move |result, cx: &mut App| {
                let _ = this.update(cx, |page, cx| {
                    reply(page, result, cx);
                    page.remember_answers(cx);
                    page.cloud_watch(cx);
                    cx.notify();
                });
            },
            cx,
        );
    }

    pub(super) fn cloud_read<T: DeserializeOwned + 'static>(
        &mut self,
        action: &'static str,
        params: Value,
        apply: impl FnOnce(&mut CloudState, Result<T, String>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let was_reading = self.cloud.reads_boxes();
        if !self.rpc_available(cx) || !self.cloud.loading.insert(action) {
            return;
        }
        if !was_reading && self.cloud.reads_boxes() {
            self.cloud.refreshing = Wait::begin(cx);
        }
        self.cloud_rpc(
            action,
            params,
            READ_TIMEOUT,
            move |page, result, cx| {
                page.cloud.loading.remove(action);
                if page.cloud.overtaken.remove(action) {
                    page.read_again(action, cx);
                    return;
                }
                page.cloud.unanswered.remove(action);
                let result = parse(result);
                page.cloud.note_answer(action, result.is_ok());
                apply(&mut page.cloud, result);
            },
            cx,
        );
    }

    fn read_again(&mut self, read: &'static str, cx: &mut Context<Self>) {
        match read {
            "providers" | "sizes" => self.load_cloud_providers(cx),
            "runLimit" => self.load_cloud_limit(cx),
            "spend" => self.load_cloud_spend(false, cx),
            "list" => self.load_cloud_boxes(false, cx),
            "runs" => self.load_run_boxes(cx),
            "agentLogins" => self.load_cloud_logins(cx),
            _ => {}
        }
    }

    /// Reads what a change made here has changed, after the read that may be out already.
    pub(super) fn read_after_change(&mut self, read: &'static str, cx: &mut Context<Self>) {
        self.cloud.overtake(read);
        if !self.cloud.loading.contains(read) {
            self.read_again(read, cx);
        }
    }

    pub(super) fn load_cloud_providers(&mut self, cx: &mut Context<Self>) {
        self.cloud_read::<ProvidersResult>(
            "providers",
            json!({}),
            |cloud, result| match result {
                Ok(answer) => {
                    cloud.providers = Some(answer.providers);
                    cloud.providers_error = None;
                }
                Err(error) => cloud.providers_error = Some(error),
            },
            cx,
        );
        self.cloud_read::<SizesResult>(
            "sizes",
            json!({}),
            |cloud, result| match result {
                Ok(answer) => {
                    cloud.sizes = answer.sizes;
                    cloud.prices = answer.prices;
                    cloud.about = answer.about;
                    cloud.sizes_error = None;
                }
                Err(error) => cloud.sizes_error = Some(error),
            },
            cx,
        );
    }

    pub(super) fn load_cloud_spend(&mut self, refresh: bool, cx: &mut Context<Self>) {
        self.load_cloud_limit(cx);
        self.cloud_read::<CloudSpend>(
            "spend",
            json!({ "refresh": refresh }),
            |cloud, result| match result {
                Ok(spend) => {
                    cloud.spend = Some(spend);
                    cloud.spend_error = None;
                }
                Err(error) => cloud.spend_error = Some(error),
            },
            cx,
        );
    }

    pub(super) fn load_cloud_boxes(&mut self, refresh: bool, cx: &mut Context<Self>) {
        self.cloud_read::<ListResult>(
            "list",
            json!({ "refresh": refresh }),
            |cloud, result| match result {
                Ok(answer) => {
                    cloud.boxes = Some(answer.boxes);
                    cloud.boxes_error = None;
                }
                Err(error) => cloud.boxes_error = Some(error),
            },
            cx,
        );
    }

    pub(super) fn load_cloud_logins(&mut self, cx: &mut Context<Self>) {
        self.cloud_read::<AgentLoginsResult>(
            "agentLogins",
            json!({}),
            |cloud, result| match result {
                Ok(answer) => {
                    cloud.logins = Some(answer.logins);
                    cloud.logins_error = None;
                }
                Err(error) => cloud.logins_error = Some(error),
            },
            cx,
        );
    }

    pub(super) fn load_cloud_all(&mut self, cx: &mut Context<Self>) {
        self.load_cloud_providers(cx);
        self.load_cloud_spend(false, cx);
        self.load_cloud_boxes(false, cx);
        self.load_run_boxes(cx);
        self.load_cloud_logins(cx);
    }

    /// Reads again after a while what changes by itself, until nothing does.
    pub(super) fn cloud_watch(&mut self, cx: &mut Context<Self>) {
        let Some(wait) = self.cloud.poll_interval() else {
            return;
        };
        if (self.cloud.poll.as_ref()).is_some_and(|(waiting, _)| *waiting <= wait) {
            return;
        }
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update(cx, |page, cx| {
                page.cloud.poll = None;
                let moving = page.cloud.moving();
                if !std::mem::take(&mut page.cloud.drawn) && !moving {
                    return;
                }
                page.poll_connect(cx);
                page.load_cloud_boxes(false, cx);
                page.load_run_boxes(cx);
                page.load_cloud_limit(cx);
                if moving {
                    page.load_cloud_logins(cx);
                }
                page.cloud_watch(cx);
            });
        });
        self.cloud.poll = Some((wait, task));
    }
}

//! The Cloud Boxes page. Its top part is Cloud Boxes proper (Instabox, Boat, Agent 37, and the
//! debug-only Local provider) over `/api/cloudBoxes`: what is wrong (notices.rs), what it costs, every
//! box, the services, the accounts boxes may use, and when boxes start and stop (the `cloud_*`
//! files). Someone new sees what boxes are for and the services instead (first_visit.rs). Under
//! Advanced sits "More providers
//! (agentbox)": running agent sessions in an agentbox sandbox on this computer (Docker) or in the
//! cloud. That part reads `/api/agentbox` (`status`, `list`, `openTarget`, `stop`, `destroy`) from
//! gxserver, and every setup step opens in a Main Hub terminal with its command typed in: the page
//! posts `runAgentboxTerminalCommand` with the step's name and gxserver works out the command text,
//! so a page can never make the app type text of its choosing. "Set it up for me" posts
//! `setUpAgentboxWithAgent`, which starts an agent session that does the whole setup.
//!
//! CDXC:CloudBoxes 2026-12-28 DECISION:
//! User picked "one page" of three layouts on the page "Settings: a clearer Cloud Boxes page": what it costs comes first, then the boxes, and the services after them, since they are set up once and the other two are looked at every day. It supersedes "Instabox and Boat first on this page" (2026-11-02) and Prices as a group of its own (2026-12-25); everything else of those stays.
//! CDXC:AgentBox 2026-10-01 DECISION:
//! User: Cloud Boxes "has a new page in settings", and "we need explanation in the app on how to configure it (or a prompt to an agent that configures it with computer use would be even better)". The page explains boxes in plain words, shows what is set up, runs each setup step in a terminal, and offers "Set it up for me", which hands the whole setup to an agent.
//! SEE-ALSO: docs/2026-10-01/agentbox/PLAN.md (wire contract 3), server/src (the `/api/agentbox` endpoint), apps/desktop/src/app/os_integration/agentbox_settings.rs (the terminal commands and the setup chat), packages/core-ui/settings-modal/tabs/cloud-boxes.tsx (deleted 2026-10-01) (the React twin that feeds search, Help and Storybook).
use super::super::super::native_modal_kit::ui_focus_ring_inset;
use super::super::fields::{
    ButtonVariant, FieldStates, HasMoreMenu, ListItemStatus, MenuRow, MoreMenu, OpenMenu,
    SettingsPage, Wait, card_inset, description_info_button, hold_link, info_button,
    plain_fold_header, settings_button, settings_icon, settings_list_item, settings_more_menu,
    settings_section, skeleton, tooltip_text,
};
use super::super::model::SettingsTabId;
use super::super::page::{PageBlock, settings_page};
use super::super::palette::SettingsPalette;
use super::super::rail::{rail_pages, render_no_matches};
use super::super::search::TabSearch;
use super::super::store::{SettingsStore, post_store_message, store_gxserver_rpc};
use gpui::{
    AnyElement, AnyView, App, AppContext as _, Context, ElementId, Entity, FocusHandle,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Task, Window, div, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::{Map, Value, json};
use std::collections::HashSet;
use std::time::Duration;
use web_time::Instant;

mod air;
mod boxes;
mod cloud_box_list;
mod cloud_limit;
mod cloud_logins;
mod cloud_prices;
mod cloud_providers;
mod cloud_spend;
mod cloud_state;
mod first_visit;
#[cfg(all(test, feature = "modal-demo-snapshot"))]
mod kept_tests;
mod last_answers;
mod model;
mod notices;
mod preferences;
mod providers;
mod rows;
mod run_boxes;
mod service_groups;
mod shape;

pub(crate) use cloud_logins::CLAUDE_TOKENS_URL;
use cloud_state::{AGENTBOX_BOXES, AGENTBOX_STATUS};
use last_answers::AGENTBOX_ROWS;
pub(crate) use last_answers::{ACCOUNTS, ASLEEP_BOXES, AWAKE_BOXES};
use model::{BoxRow, ProviderKind, StatusSummary, provider_rows, status_summary};
use rows::{Line, Row, RowIcon};
pub(crate) use shape::{CloudBoxesShape, shape_of};

const ICON_BOX: &str = "modals/settings/box.svg";
const ICON_SPARKLES: &str = "modals/settings/sparkles.svg";
const ICON_ARROW_UP_RIGHT: &str = "modals/settings/arrow-up-right.svg";
const ICON_EXTERNAL: &str = "modals/settings/external-link.svg";
const ICON_INFO: &str = "modals/settings/info-circle.svg";

/// `agentbox doctor` behind `status` can take a while on a cold Docker or a slow cloud API.
const STATUS_TIMEOUT: Duration = Duration::from_secs(45);
const LIST_TIMEOUT: Duration = Duration::from_secs(30);
/// While a setup step started here may still be running in its terminal, the page re-reads the
/// status this often, for at most `WATCH_WINDOW`.
const WATCH_INTERVAL: Duration = Duration::from_secs(10);
const WATCH_WINDOW: Duration = Duration::from_secs(5 * 60);

const AGENTBOX_REPO_URL: &str = "https://github.com/madarco/agentbox";
const AGENTBOX_HOMEPAGE: &str = "https://agent-box.sh";

pub(crate) fn cloud_boxes_tab_view(
    store: &Entity<SettingsStore>,
    window: &mut Window,
    cx: &mut App,
) -> AnyView {
    cx.new(|cx| CloudBoxesTab::new(store.clone(), window, cx))
        .into()
}

pub(crate) struct CloudBoxesTab {
    store: Entity<SettingsStore>,
    fields: FieldStates,
    /// The last `/api/agentbox status` answer.
    status: Option<Value>,
    /// Why the last status read failed (the endpoint is missing, gxserver is down, ...).
    status_error: Option<String>,
    status_loading: bool,
    boxes: Option<Vec<BoxRow>>,
    boxes_error: Option<String>,
    boxes_loading: bool,
    /// Since when, for its Refresh.
    boxes_wait: Wait,
    /// A box was stopped or destroyed while the list was being read: that answer can still have it,
    /// so it isn't used and another read follows.
    boxes_overtaken: bool,
    /// Re-reads the status while a setup step started here may still be running.
    watch: Option<Task<()>>,
    watch_until: Option<Instant>,
    /// The Add Server form under "Your own server (SSH)".
    adding_server: bool,
    server_alias: String,
    server_ssh: String,
    /// The box whose Destroy is waiting for its confirmation.
    confirm_destroy: Option<String>,
    /// Boxes with a stop, destroy or open in flight.
    busy_boxes: HashSet<String>,
    /// The Cloud Boxes part (`/api/cloudBoxes`).
    cloud: cloud_state::CloudState,
    /// Gx Air's page shows the services to pick from (air.rs).
    air_picking: bool,
    /// The pop-up with every price (cloud_prices.rs).
    prices_open: bool,
    prices_focus: FocusHandle,
}

impl HasMoreMenu for CloudBoxesTab {
    fn open_more_menu(&mut self) -> &mut Option<OpenMenu> {
        &mut self.cloud.more_menu
    }
}

impl CloudBoxesTab {
    fn new(store: Entity<SettingsStore>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |page: &mut Self, store, cx| {
            // A link's section that still waits for the first answers ends when the user leaves.
            if store.read(cx).active_tab() != SettingsTabId::CloudBoxes {
                page.cloud.linked = None;
            }
            cx.notify();
        })
        .detach();
        // The card that raises the daily limit is answered in another window.
        cx.observe_window_activation(window, |page: &mut Self, window, cx| {
            if window.is_window_active() {
                page.load_cloud_limit(cx);
            }
        })
        .detach();
        // The preview binary's states with the Add Server form or the prices open.
        let preview = store.read(cx).request().preview_state.clone();
        let adding_server = preview.as_deref() == Some("cloud-boxes-add-server");
        let prices_open = preview.as_deref() == Some("cloud-boxes-prices");
        // Read after the window being built reaches its host, as Integrations does.
        cx.spawn(async move |page, cx| {
            let _ = page.update(cx, |page, cx| {
                page.load_cloud_all(cx);
                page.load_status(false, cx);
                page.load_boxes(cx);
            });
        })
        .detach();
        let mut last = last_answers::LastAnswers::read();
        let mut page = Self {
            store,
            fields: FieldStates::default(),
            status: last.as_mut().and_then(|last| last.agentbox.take()),
            status_error: None,
            status_loading: false,
            boxes: last.as_mut().and_then(|last| last.agentbox_boxes.take()),
            boxes_error: None,
            boxes_loading: false,
            boxes_wait: Wait::default(),
            boxes_overtaken: false,
            watch: None,
            watch_until: None,
            adding_server,
            server_alias: String::new(),
            server_ssh: String::new(),
            confirm_destroy: None,
            busy_boxes: HashSet::new(),
            cloud: cloud_state::CloudState::starting_from(last),
            air_picking: false,
            prices_open,
            prices_focus: cx.focus_handle(),
        };
        page.cloud.wait = Wait::begin(cx);
        // The Add Server form the last visit left open (settings_modal/restore.rs).
        if let Some(form) = page.store.update(cx, |store, _| {
            store.open_forms_mut().take(SettingsTabId::CloudBoxes)
        }) {
            let text = |key: &str| {
                form.get(key)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .trim()
                    .to_string()
            };
            page.adding_server = true;
            page.server_alias = text("alias");
            page.server_ssh = text("ssh");
        }
        page
    }

    fn rpc_available(&self, cx: &App) -> bool {
        self.store.read(cx).request().gxserver_rpc_available
    }

    fn toast(&self, level: &str, title: &str, description: &str, cx: &mut App) {
        self.store
            .update(cx, |store, cx| store.toast(level, title, description, cx));
    }

    /// `/api/agentbox status`; `refresh` re-runs `agentbox doctor` instead of the ~30s cache.
    fn load_status(&mut self, refresh: bool, cx: &mut Context<Self>) {
        if !self.rpc_available(cx) || self.status_loading {
            return;
        }
        self.status_loading = true;
        cx.notify();
        let this = cx.weak_entity();
        store_gxserver_rpc(
            &self.store.clone(),
            "/api/agentbox",
            json!({ "action": "status", "refresh": refresh }),
            STATUS_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    page.status_loading = false;
                    match result {
                        Ok(status) => {
                            page.cloud.note_answer(AGENTBOX_STATUS, true);
                            page.status = Some(status);
                            page.status_error = None;
                            // Something the user started or asked for may have changed it.
                            page.cloud.regroup |= refresh;
                            page.remember_answers(cx);
                        }
                        Err(error) => {
                            page.cloud.note_answer(AGENTBOX_STATUS, false);
                            page.status_error = Some(if error.trim().is_empty() {
                                ghostex_i18n::tr("gxserver did not answer.").to_string()
                            } else {
                                error
                            });
                        }
                    }
                    cx.notify();
                });
            },
            cx,
        );
    }

    /// `/api/agentbox list`.
    fn load_boxes(&mut self, cx: &mut Context<Self>) {
        if !self.rpc_available(cx) || self.boxes_loading {
            return;
        }
        self.boxes_loading = true;
        self.boxes_wait = Wait::begin(cx);
        cx.notify();
        let this = cx.weak_entity();
        store_gxserver_rpc(
            &self.store.clone(),
            "/api/agentbox",
            json!({ "action": "list" }),
            LIST_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    page.boxes_loading = false;
                    if std::mem::take(&mut page.boxes_overtaken) {
                        page.load_boxes(cx);
                        return;
                    }
                    match result {
                        Ok(list) => {
                            page.cloud.note_answer(AGENTBOX_BOXES, true);
                            page.boxes = Some(model::box_rows(&list));
                            page.boxes_error = None;
                            page.remember_answers(cx);
                        }
                        Err(error) => {
                            page.cloud.note_answer(AGENTBOX_BOXES, false);
                            page.boxes_error = Some(if error.trim().is_empty() {
                                ghostex_i18n::tr("gxserver did not answer.").to_string()
                            } else {
                                error
                            });
                        }
                    }
                    cx.notify();
                });
            },
            cx,
        );
    }

    /// Reads everything the page shows, with a new check of AgentBox: its Refresh and each Try Again.
    fn refresh_all(&mut self, cx: &mut Context<Self>) {
        self.load_cloud_all(cx);
        self.load_status(true, cx);
        self.load_boxes(cx);
    }

    /// Opens one setup step in a Main Hub terminal, typed in. Only the step's name and its validated
    /// arguments leave the page; the app asks gxserver for the command text itself.
    pub(super) fn run_terminal_command(
        &mut self,
        command: &str,
        arguments: &[(&str, &str)],
        cx: &mut Context<Self>,
    ) {
        let mut message = Map::new();
        message.insert("type".into(), json!("runAgentboxTerminalCommand"));
        message.insert("command".into(), json!(command));
        for (key, value) in arguments {
            message.insert((*key).to_string(), json!(value));
        }
        post_store_message(&self.store, Value::Object(message), cx);
        self.watch_status(cx);
    }

    /// Re-reads the status every `WATCH_INTERVAL` for `WATCH_WINDOW` after a setup step started,
    /// so the page shows its result without a Refresh. Another step extends the window.
    fn watch_status(&mut self, cx: &mut Context<Self>) {
        self.watch_until = Some(Instant::now() + WATCH_WINDOW);
        if self.watch.is_some() {
            return;
        }
        self.watch = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(WATCH_INTERVAL).await;
                let keep_going = this
                    .update(cx, |page, cx| {
                        let open = page.watch_until.is_some_and(|until| Instant::now() < until);
                        if open {
                            page.load_status(true, cx);
                        } else {
                            page.watch = None;
                            page.watch_until = None;
                        }
                        open
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        }));
    }

    /// "Set it up for me": an agent session in the Ghostex folder project does the whole setup.
    /// Settings closes so the new session is in view: the window is removed here, as the shell's
    /// own close does (settings_modal/shell.rs), since the store's close only tells the app.
    fn set_up_with_agent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        post_store_message(&self.store, json!({ "type": "setUpAgentboxWithAgent" }), cx);
        window.remove_window();
        self.store.update(cx, |store, cx| store.close(cx));
    }

    fn open_url(&self, url: &str, cx: &mut App) {
        post_store_message(
            &self.store,
            json!({ "type": "openExternalUrl", "url": url }),
            cx,
        );
    }
}

impl super::HoldsUnsavedInput for CloudBoxesTab {
    /// The Add Server form, a Connect form, a pasted token, or a Destroy or Delete confirmation is
    /// open.
    fn holds_unsaved_input(&self, cx: &gpui::App) -> bool {
        self.adding_server
            || self
                .cloud
                .token_paste
                .as_ref()
                .is_some_and(|paste| !paste.is_empty(cx))
            || self.confirm_destroy.is_some()
            || self.cloud.connect.is_some()
            || self.cloud.confirm_delete.is_some()
    }
}

impl super::open_forms::RemembersOpenForm for CloudBoxesTab {
    /// The Add Server form: the server's name and its SSH target (`user@host`, `host:port` or an
    /// ~/.ssh/config name), which hold no secret.
    fn open_form(&self, _cx: &gpui::App) -> Option<Value> {
        self.adding_server.then(
            || json!({ "kind": "server", "alias": self.server_alias, "ssh": self.server_ssh }),
        )
    }
}

impl SettingsPage for CloudBoxesTab {
    fn settings_store(&self) -> &Entity<SettingsStore> {
        &self.store
    }

    fn field_states(&mut self) -> &mut FieldStates {
        &mut self.fields
    }
}

/// The buttons of [`info_row`]s are at least this wide, so they line up from row to row.
const INFO_ROW_BUTTON_WIDTH: f32 = 120.0;

/// A list row of the Advanced part, and of a group that couldn't be read (the other rows are
/// rows.rs): the label with the hover-revealed info icon whose tooltip explains the
/// row, an optional one-line live state under it (the item's own data, like the Tools rows'
/// versions), and the controls.
///
/// CDXC:Settings 2026-10-01 SEE-ALSO: rows show no subtitle text (the 2026-09-09 decision in packages/core-ui/settings-modal/fields/primitives.tsx (deleted 2026-10-01)); every explanation on this page sits behind the info icon, and a row's detail line carries only its short state.
#[allow(clippy::too_many_arguments)]
pub(super) fn info_row(
    p: &SettingsPalette,
    id: &str,
    status: Option<ListItemStatus>,
    icon: &'static str,
    title: impl Into<SharedString>,
    tooltip: impl Into<SharedString>,
    state: Option<String>,
    controls: Vec<AnyElement>,
) -> AnyElement {
    let title = info_title(p, id, title, tooltip);
    let state = (state.filter(|state| !state.is_empty())).map(|state| {
        div()
            .child(crate::app::window::native_modal_kit::tr_text(state))
            .into_any_element()
    });
    info_row_of(p, id, status, icon, title, state, controls)
}

/// The name of an [`info_row`] with its (i).
fn info_title(
    p: &SettingsPalette,
    id: &str,
    title: impl Into<SharedString>,
    tooltip: impl Into<SharedString>,
) -> AnyElement {
    let info = description_info_button(
        p,
        ElementId::Name(format!("cloud-boxes-row-{id}-info").into()),
        format!("cloud-boxes-row-{id}").into(),
        tooltip,
    );
    h_flex()
        .min_w_0()
        .items_center()
        .gap(px(4.0))
        .child(
            div()
                .min_w_0()
                .child(crate::app::window::native_modal_kit::tr_text(title)),
        )
        .child(info)
        .into_any_element()
}

/// [`info_row`] with parts drawn already, such as skeletons.
fn info_row_of(
    p: &SettingsPalette,
    id: &str,
    status: Option<ListItemStatus>,
    icon: &'static str,
    title: AnyElement,
    state: Option<AnyElement>,
    controls: Vec<AnyElement>,
) -> AnyElement {
    let group: SharedString = format!("cloud-boxes-row-{id}").into();
    let icon = settings_icon(icon, 17.0, p.muted).into_any_element();
    let controls = (!controls.is_empty()).then(|| {
        h_flex()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap(px(8.0))
            .children(
                (controls.into_iter())
                    .map(|control| v_flex().min_w(px(INFO_ROW_BUTTON_WIDTH)).child(control)),
            )
            .into_any_element()
    });
    div()
        .id(ElementId::Name(group.clone()))
        .group(group)
        .w_full()
        .child(settings_list_item(
            p,
            status,
            Some(icon),
            title,
            state,
            controls,
        ))
        .into_any_element()
}

/// A service's name as the link to its homepage, which opens in the user's browser. Its tooltip and
/// its name for a screen reader say which site.
///
/// CDXC:CloudBoxes 2026-12-26 DECISION:
/// User: "for each option please make it have link to their homepage (in settings)". Then, instead of a link beside the name: "Let's make their name the link, actually, with the arrow next to it. That would be best, but let's just put an underline without changing the color of the name or the arrow."
pub(super) fn homepage_link(
    p: &SettingsPalette,
    id: &str,
    name: &'static str,
    url: &'static str,
    cx: &mut Context<CloudBoxesTab>,
) -> AnyElement {
    let address = url
        .trim_start_matches("https://")
        .trim_start_matches("www.");
    let ring = ui_focus_ring_inset(p.ring);
    h_flex()
        .id(SharedString::from(format!("cloud-boxes-homepage-{id}")))
        .role(gpui::Role::Link)
        .aria_label(format!("{name}, {address}"))
        .focusable()
        .tab_stop(true)
        .focus_visible(move |this| this.rounded(px(4.0)).shadow(ring))
        .on_mouse_down(gpui::MouseButton::Left, |_, window, _| {
            window.prevent_default()
        })
        .flex_shrink_0()
        .items_center()
        .gap(px(2.0))
        .border_b_1()
        .border_color(gpui::Hsla::from(p.foreground))
        .cursor_pointer()
        .child(name)
        .child(settings_icon(ICON_ARROW_UP_RIGHT, 14.0, p.foreground))
        .tooltip(tooltip_text(address))
        .on_click(cx.listener(move |page, _, _, cx| page.open_url(url, cx)))
        .into_any_element()
}

impl CloudBoxesTab {
    /// The AgentBox row: installed or not, its version, Docker, and the status read's failure.
    ///
    /// CDXC:AgentBox 2026-12-25 DECISION:
    /// User: "add this to supported agent boxes https://agent-box.sh/". So AgentBox is a row of Providers like the paid services; what is behind it (its clouds, servers and sign-ins) stays under Advanced (Q997). User, on a row that also spelled out the install command, the cost and the sign-ins: "bro way too much text under them wtf?". So the row has one short line, and the rest is behind its (i).
    pub(super) fn status_row(
        &mut self,
        p: &SettingsPalette,
        summary: &StatusSummary,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let connected = self.rpc_available(cx);
        let checking = self.checks_agentbox(cx);
        // What the last visit saw says what will most likely stand here.
        let was_on = self.was_on("agentbox", cx);
        let offer = || match self.cloud.about("agentbox").map(|about| &about.offer) {
            Some(offer) if !offer.is_empty() => ghostex_i18n::tr_sent(offer),
            _ => "Not installed".to_string(),
        };
        let mut to_come = None;
        // (dot, the row's short state, the full sentence for its tooltip)
        let (dot, state, mut full) = if !connected {
            (
                ListItemStatus::Warning,
                "Server not reachable".to_string(),
                "Ghostex could not reach its server on this computer.".to_string(),
            )
        } else if let Some(error) = self.status_error.as_ref().filter(|_| self.status.is_none()) {
            (
                ListItemStatus::Warning,
                // One line, as while it waited. Why stands over the services.
                "Last check failed".to_string(),
                ghostex_i18n::tr_args(
                    "Ghostex could not read agentbox status: {error}",
                    &[("error", &error)],
                ),
            )
        } else if checking {
            to_come = Some(if was_on {
                [
                    ghostex_i18n::tr("Docker running"),
                    ghostex_i18n::tr("No cloud set up"),
                ]
                .join(" · ")
            } else {
                self.likely_offer("agentbox")
            });
            (ListItemStatus::Neutral, String::new(), String::new())
        } else if !summary.supported {
            (
                ListItemStatus::Warning,
                "Needs macOS or Linux".to_string(),
                "Boxes run on macOS and Linux. On Windows, use Ghostex inside WSL.".to_string(),
            )
        } else if summary.installed == Some(false) {
            to_come = (self.to_come("sizes", cx)).then(|| self.likely_offer("agentbox"));
            (ListItemStatus::Neutral, offer(), String::new())
        } else if summary.too_old.is_some() {
            let version = summary.version.as_deref().unwrap_or("here");
            (
                ListItemStatus::Warning,
                ghostex_i18n::tr_args("Version {version} is too old", &[("version", &version)]),
                String::new(),
            )
        } else {
            // The clouds the user signed in to. Docker matters only to someone who has none.
            let mut state: Vec<String> = provider_rows(self.status.as_ref())
                .into_iter()
                .filter(|row| row.kind == ProviderKind::Cloud && row.configured == Some(true))
                .map(|row| row.label)
                .collect();
            let clouds = !state.is_empty();
            if !clouds {
                match summary.docker_ready {
                    Some(true) => state.push(ghostex_i18n::tr("Docker running").to_string()),
                    Some(false) => state.push(ghostex_i18n::tr("Docker not running").to_string()),
                    None => {}
                }
                state.push(ghostex_i18n::tr("No cloud set up").to_string());
            }
            let mut full = String::new();
            let error = self.status_error.as_ref().or(summary.error.as_ref());
            if let Some(error) = error {
                state.push(ghostex_i18n::tr("Last check failed").to_string());
                full =
                    ghostex_i18n::tr_args("The last check failed: {error}", &[("error", &error)]);
            }
            let dot = if error.is_some() || (!clouds && summary.docker_ready == Some(false)) {
                ListItemStatus::Warning
            } else {
                ListItemStatus::Success
            };
            (dot, state.join(" · "), full)
        };
        if full.is_empty()
            && let Some(error) = &self.status_error
        {
            full = ghostex_i18n::tr_args("The last check failed: {error}", &[("error", &error)]);
        }
        let installed = summary.installed == Some(true);
        let price = self.service_price(p, "agentbox", cx);
        let mut controls: Vec<AnyElement> = price.into_iter().collect();
        let missing = summary.installed == Some(false) || summary.too_old.is_some();
        if connected && (missing || (checking && !was_on)) && summary.supported {
            let held = self.cloud.held(AGENTBOX_STATUS);
            let off = self.cloud.off(AGENTBOX_STATUS, cx);
            let button = settings_button(
                p,
                "cloud-boxes-install",
                if installed { "Update…" } else { "Install…" },
                None,
                ButtonVariant::Outline,
                off,
                held.map(Into::into),
                |page: &mut Self, _window, cx| page.run_terminal_command("install", &[], cx),
                cx,
            );
            controls.push(if checking {
                skeleton(p, button).into_any_element()
            } else {
                button
            });
        }
        if checking && was_on {
            controls.push(skeleton(p, div().size(px(32.0))).into_any_element());
        } else if connected && (installed || (self.status.is_none() && !checking)) {
            let mut menu = vec![
                MenuRow::action("Refresh", |page: &mut Self, cx| page.refresh_all(cx))
                    .enabled(!self.status_loading),
            ];
            if installed && summary.supported {
                menu.push(MenuRow::action("Run Check", |page: &mut Self, cx| {
                    page.run_terminal_command("doctor", &[], cx)
                }));
            }
            controls.push(settings_more_menu(
                self,
                p,
                MoreMenu {
                    page: "cloud-boxes",
                    key: "agentbox",
                    tooltip: "More".into(),
                    size: 32.0,
                },
                menu,
                cx,
            ));
        }
        // What went wrong stands in for the last lines.
        let mut lines = self.about_lines("agentbox");
        if !full.is_empty() {
            lines.truncate(2);
            lines.push(full.into());
        }
        let info = self.service_info(p, "agentbox", "AgentBox", lines, window, cx);
        Row {
            id: "agentbox",
            icon: RowIcon::Plain(ICON_BOX),
            title: homepage_link(p, "agentbox", "AgentBox", AGENTBOX_HOMEPAGE, cx),
            info,
            line: match to_come {
                Some(likely) => Line::to_come(likely),
                None => Line::new(dot, state),
            },
            controls,
        }
        .render(p)
    }

    /// What gxserver says about a service (packages/gx-cloud `services`, which has the user's
    /// decision and the sources).
    pub(super) fn about_lines(&self, id: &str) -> Vec<SharedString> {
        (self.cloud.about(id).into_iter())
            .flat_map(|about| about.lines.iter().cloned().map(SharedString::from))
            .collect()
    }

    /// The (i) beside a service's name.
    pub(super) fn service_info(
        &self,
        p: &SettingsPalette,
        id: &str,
        name: &str,
        lines: Vec<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        (!lines.is_empty()).then(|| {
            info_button(
                p,
                ElementId::Name(format!("cloud-boxes-about-{id}").into()),
                ghostex_i18n::tr_args("About {name}", &[("name", &name)]),
                lines,
                window,
                cx,
            )
        })
    }

    fn set_up_row(&mut self, p: &SettingsPalette, cx: &mut Context<Self>) -> AnyElement {
        let button = settings_button(
            p,
            "cloud-boxes-set-up-for-me",
            "Set It Up for Me",
            Some(ICON_SPARKLES),
            ButtonVariant::Outline,
            false,
            None,
            |page: &mut Self, window, cx| page.set_up_with_agent(window, cx),
            cx,
        );
        info_row(
            p,
            "set-up-for-me",
            None,
            ICON_SPARKLES,
            "Set it up for me",
            "An agent installs agentbox, asks which clouds you want, creates the API tokens in your browser, and signs Claude and Codex in for boxes. It asks before anything that costs money.",
            None,
            vec![button],
        )
    }

    fn learn_more_row(&mut self, p: &SettingsPalette, cx: &mut Context<Self>) -> AnyElement {
        let button = settings_button(
            p,
            "cloud-boxes-learn-more",
            "agentbox on GitHub",
            Some(ICON_EXTERNAL),
            ButtonVariant::Ghost,
            false,
            None,
            |page: &mut Self, _window, cx| page.open_url(AGENTBOX_REPO_URL, cx),
            cx,
        );
        info_row(
            p,
            "what-is-a-box",
            None,
            ICON_INFO,
            "What is a box?",
            "An isolated copy of your project where an agent works without touching this computer. Your agent's settings, skills and Codex sign-in go with it, and the box's web app opens here on your computer.",
            None,
            vec![button],
        )
    }

    fn overview_section(
        &mut self,
        p: &SettingsPalette,
        summary: &StatusSummary,
        show: impl Fn(&str) -> bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let mut rows = Vec::new();
        if show("agentboxSetUpForMe") && summary.supported {
            rows.push(self.set_up_row(p, cx));
        }
        if show("agentboxWhatIsABox") {
            rows.push(self.learn_more_row(p, cx));
        }
        settings_section(
            p,
            "More providers (agentbox)",
            Some(
                "Docker here, Hetzner, Vercel, Daytona, E2B, DigitalOcean or your own server, through agentbox (free, open source)."
                    .into(),
            ),
            None,
            rows,
        )
        .map(IntoElement::into_any_element)
    }

    /// "How it works": three short sentences as one text block, not rows.
    fn how_to_section(
        &mut self,
        p: &SettingsPalette,
        show: impl Fn(&str) -> bool,
    ) -> Option<AnyElement> {
        let mut lines: Vec<&str> = Vec::new();
        if show("agentboxStartThread") {
            lines.push("Start a box: in a new chat, pick a box under More providers in the setup bar, or choose Run in a Box in a project header's chat menu.");
        }
        if show("agentboxWebApp") {
            lines.push(
                "Open its web app: right-click the session and choose Open Box Web App. An agentbox.yaml with services.web.expose.port starts your dev server.",
            );
        }
        if show("agentboxBilling") {
            lines.push(
                "Cloud boxes bill until you stop or destroy them. Deleting a session stops its box.",
            );
        }
        if lines.is_empty() {
            return None;
        }
        let block = v_flex()
            .w_full()
            .gap(px(6.0))
            .text_size(px(13.0))
            .line_height(px(18.85))
            .text_color(gpui::Hsla::from(p.muted))
            .children(
                lines
                    .into_iter()
                    .map(|line| div().whitespace_normal().child(line)),
            );
        settings_section(p, "How it works", None, None, vec![card_inset(block)])
            .map(IntoElement::into_any_element)
    }
}

/// The Cloud Boxes sections, in page order.
#[derive(Clone, Copy, PartialEq, Eq)]
enum CloudSection {
    Spending,
    Boxes,
    Services,
    Logins,
    Lifetime,
}

const CLOUD_SECTIONS: [(&str, CloudSection); 5] = [
    ("cloudSpending", CloudSection::Spending),
    ("cloudBoxList", CloudSection::Boxes),
    ("cloudProviders", CloudSection::Services),
    ("cloudAgentLogins", CloudSection::Logins),
    ("cloudLifetime", CloudSection::Lifetime),
];

impl Render for CloudBoxesTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.store.read(cx).request().air {
            return self.render_air(window, cx).into_any_element();
        }
        let (p, search, matching) = {
            let store = self.store.read(cx);
            let matching: Vec<SettingsTabId> = if store.is_searching() {
                rail_pages(store).into_iter().map(|page| page.tab).collect()
            } else {
                Vec::new()
            };
            (
                store.palette(),
                store.tab_search(SettingsTabId::CloudBoxes),
                matching,
            )
        };
        let summary = status_summary(self.status.as_ref());
        let mut blocks: Vec<PageBlock> = Vec::new();
        if search.tab.is_searching && !search.tab.has_visible() {
            let store = self.store.clone();
            blocks.push(PageBlock::plain(render_no_matches(
                &p,
                SettingsTabId::CloudBoxes,
                &matching,
                move |tab, _window, cx| store.update(cx, |store, cx| store.set_active_tab(tab, cx)),
            )));
        }
        let visible = |section: &'static str| {
            let search = search.clone();
            move |key: &str| search.row_visible(section, key)
        };
        self.cloud.drawn = true;
        self.cloud_watch(cx);
        let tracker = (self.store).update(cx, |store, _| store.tracker(SettingsTabId::CloudBoxes));
        self.say_what_is_unread(&p, cx);
        let first_visit = self.first_visit(cx);
        self.cloud.first_visit = Some(first_visit);
        // Someone new doesn't have the part a link may go to, and the answers say who is new.
        let shape_known = !first_visit || !self.waits_for_answers(cx);
        hold_link(&tracker, &mut self.cloud.linked, shape_known);
        let first_visit = first_visit && !search.tab.is_searching;
        if first_visit {
            blocks.extend(self.is_it_for_you(&p, cx).map(PageBlock::plain));
        } else if !search.tab.is_searching {
            blocks.extend(self.cloud_notices(&p, cx).into_iter().map(PageBlock::plain));
        }
        for (id, kind) in CLOUD_SECTIONS {
            if !search.section(id).has_visible() || (first_visit && kind != CloudSection::Services)
            {
                continue;
            }
            let show = visible(id);
            let element = match kind {
                CloudSection::Spending => self.cloud_spending_section(&p, show, window, cx),
                CloudSection::Boxes => self.cloud_box_list_section(&p, show, cx),
                CloudSection::Services => self.cloud_providers_section(&p, show, window, cx),
                CloudSection::Logins => self.cloud_logins_section(&p, show, window, cx),
                CloudSection::Lifetime => self.cloud_lifetime_section(&p, show, window, cx),
            };
            blocks.extend(element.map(|element| PageBlock::section(id, element)));
        }
        // CDXC:CloudBoxes 2026-11-02 DECISION: the user put today's agentbox providers (Docker, your SSH server, Hetzner, Vercel, Daytona, E2B, DigitalOcean) under Advanced (Q997 "advanced"): they keep working unchanged in the fold, and a search still shows their matching rows in place.
        // A deep link to a section the fold holds opens it.
        let linked = tracker.borrow().pending_scroll.clone();
        if linked.is_some_and(|section| ADVANCED_SECTIONS.contains(&section.as_str())) {
            self.store.update(cx, |store, _| {
                store.open_advanced_fold(SettingsTabId::CloudBoxes)
            });
        }
        let advanced_open = search.tab.is_searching
            || self
                .store
                .read(cx)
                .advanced_fold_open(SettingsTabId::CloudBoxes);
        if !search.tab.is_searching {
            blocks.push(PageBlock::section(
                "advancedFold",
                plain_fold_header(
                    &p,
                    "cloud-boxes-advanced-fold",
                    ghostex_i18n::tr("Advanced: your own server and more clouds"),
                    None,
                    advanced_open,
                    |page: &mut Self, _window, cx| {
                        let store = page.store.clone();
                        store.update(cx, |store, cx| {
                            store.toggle_advanced_fold(SettingsTabId::CloudBoxes, cx)
                        });
                    },
                    cx,
                ),
            ));
        }
        if advanced_open {
            self.push_advanced(&p, &summary, &search, &mut blocks, window, cx);
        }
        if !self.cloud.loading.contains("providers") {
            self.cloud.regroup = false;
        }
        let prices = self.render_prices(&p, window, cx);
        v_flex()
            .size_full()
            .child(settings_page(
                &self.store,
                SettingsTabId::CloudBoxes,
                &p,
                blocks,
                cx,
            ))
            .children(prices)
            .into_any_element()
    }
}

/// The groups of the Advanced fold, in the order [`CloudBoxesTab::push_advanced`] draws them.
const ADVANCED_SECTIONS: [&str; 6] = [
    "overview",
    "providers",
    "agentSignIn",
    "newThreads",
    "boxes",
    "howTo",
];

impl CloudBoxesTab {
    /// The groups of the Advanced fold.
    fn push_advanced(
        &mut self,
        p: &SettingsPalette,
        summary: &StatusSummary,
        search: &TabSearch,
        blocks: &mut Vec<PageBlock>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Until AgentBox answers, whether it is installed is what the last visit saw.
        let to_come = self.to_come(AGENTBOX_STATUS, cx);
        let ready_to_use = summary.supported
            && if to_come {
                self.rows_to_come(AGENTBOX_ROWS, 0, cx) > 0
            } else {
                summary.installed != Some(false)
            };
        let visible = |section: &'static str| {
            let search = search.clone();
            move |key: &str| search.row_visible(section, key)
        };
        if search.section("overview").has_visible() {
            blocks.extend(
                self.overview_section(p, summary, visible("overview"), cx)
                    .map(|element| PageBlock::section("overview", element)),
            );
        }
        // The page forgets a link to a group it doesn't draw; this one may still come.
        if self.checks_agentbox(cx) && !ready_to_use {
            let tracker =
                (self.store).update(cx, |store, _| store.tracker(SettingsTabId::CloudBoxes));
            let mut tracker = tracker.borrow_mut();
            if tracker.pending_scroll.as_deref() == Some("boxes") {
                self.cloud.linked = tracker.pending_scroll.take();
            }
        }
        if summary.supported && search.section("providers").has_visible() {
            blocks.extend(
                self.providers_section(p, summary, visible("providers"), window, cx)
                    .map(|element| PageBlock::section("providers", element)),
            );
        }
        if summary.supported && search.section("agentSignIn").has_visible() {
            blocks.extend(
                self.sign_in_section(p, summary, visible("agentSignIn"), cx)
                    .map(|element| PageBlock::section("agentSignIn", element)),
            );
        }
        if summary.supported && search.section("newThreads").has_visible() {
            blocks.extend(
                self.default_location_section(p, visible("newThreads"), window, cx)
                    .map(|element| PageBlock::section("newThreads", element)),
            );
        }
        if ready_to_use && search.section("boxes").has_visible() {
            blocks.extend(
                self.boxes_section(p, visible("boxes"), cx)
                    .map(|element| PageBlock::section("boxes", element)),
            );
        }
        if search.section("howTo").has_visible() {
            blocks.extend(
                self.how_to_section(p, visible("howTo"))
                    .map(|element| PageBlock::section("howTo", element)),
            );
        }
    }
}

//! The Updates page: what this computer uses that Ghostex can update, as a grid of cards (problems
//! first, then updates), one Update all, an "Update automatically" switch per card, and one Up to
//! date card for the rest. It draws the app's `updatesState` (app/updates/) and posts `updates`
//! messages back; the app runs every update through the path its own Settings row uses.
//!
//! CDXC:Updates 2026-11-05 DECISION:
//! User (Q1360): the Updates page is a Settings tab, first in the rail with a count. The cards follow
//! the look the user approved (updates-page-v2): Settings' own palette, raised cards with a hairline
//! and no coloured borders, the real agent logos, and status as one word beside the name (only
//! Failed gets a red dot). Q1365: every card has an "Update automatically" switch, off by default.
//!
//! CDXC:Updates 2026-11-07 DECISION:
//! User: "I need to make it show all connected machines" and "We also need the ability to install
//! agents/etc that aren't installed already on each machine through update page". With remote
//! computers connected, the page is grouped by computer (this one first; the `computers` the app
//! sends), each with its own cards, Up to date pills, and a quieter Not installed part whose pills
//! install on a click on that computer. An offline computer, or one whose Ghostex is too old, shows
//! its one plain line. Alone, the page looks as it did, plus Not installed.
//!
//! CDXC:Updates 2026-11-09 DECISION:
//! User: "on the update page in settings we should show a dropdown at the top that lets me select
//! which machine we're configuring updates for", "also we should have a button to update all
//! machines". The computer is picked in the page's title (CDXC:Settings 2026-12-28 in
//! ../computer_title.rs) and the page shows only its cards, Up to date and Not installed. Update all
//! on it names that computer; "Update all computers" at the top updates every connected one, and a
//! line per computer under it says how that went (a failure names its computer and why). With one
//! computer neither shows, and Update all is this computer's.
//! SEE-ALSO: server/src/updates/mod.rs (all of the user's picks), app/updates/mod.rs.
mod card;
mod checks;
mod downloads;
mod release_notes;
mod still;
pub(super) mod switch;
mod this_version;

pub(super) use card::spinner;

use super::super::super::native_modal_kit::*;
use super::super::catalog::SettingOption;
use super::super::fields::FieldStates;
use super::super::fields::ROW_PADDING_X;
use super::super::fields::settings_segmented;
use super::super::fields::{
    ButtonSize, ButtonVariant, RowSpec, SettingsPage, setting_row, settings_button_sized,
    settings_section, skeleton, unread_line,
};
use super::super::model::SettingsTabId;
use super::super::page::{PageBlock, settings_page};
use super::super::palette::SettingsPalette;
use super::super::rail::{rail_pages, render_no_matches};
use super::super::store::{SettingsStore, SettingsStoreEvent, post_store_message};
use super::extensions::cards::{GridCell, grid_columns, page_column_width};
use super::machine_picker;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AnyView, App, AppContext as _, Context, Entity, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};
use std::collections::HashMap;
use still::{Coming, list_unknown};

pub(crate) fn updates_tab_view(store: &Entity<SettingsStore>, cx: &mut App) -> AnyView {
    cx.new(|cx| UpdatesTab::new(store.clone(), cx)).into()
}

pub(crate) struct UpdatesTab {
    store: Entity<SettingsStore>,
    fields: FieldStates,
    /// The group the cards are filtered to: `all`, `ghostex`, `agents`, `tools` or `extensions`.
    filter: String,
    /// Switches flipped here, shown until the app's next list confirms them.
    pending_auto: HashMap<String, bool>,
    /// The last "Update all machines": each computer's id and name with the ids it was sent, so
    /// the lines under the picker can say how each went. Kept until the page closes.
    all_run: Vec<(String, String, Vec<String>)>,
    /// The Linux Ghostex card whose update command was just copied (its id).
    linux_command_copied: Option<String>,
    /// Checking for updates is open (closed by default, checks.rs).
    checks_open: bool,
    /// The card whose "Switch, no more passwords" confirmation shows (its id, switch.rs).
    confirm_switch: Option<String>,
    /// Try again was pressed after a read that failed, until the app's next list.
    trying_again: bool,
}

impl SettingsPage for UpdatesTab {
    fn settings_store(&self) -> &Entity<SettingsStore> {
        &self.store
    }

    fn field_states(&mut self) -> &mut FieldStates {
        &mut self.fields
    }
}

/// The groups the filter offers, in order, with their labels.
const GROUPS: [(&str, &str); 4] = [
    ("ghostex", "Ghostex"),
    ("agents", "Agents"),
    ("tools", "Tools"),
    ("extensions", "Extensions"),
];

/// A card shows in the grid while there is something to see or do; the rest go in Up to date
/// (an install stays a pill in Not installed while it runs).
fn on_card(item: &Value) -> bool {
    matches!(
        item["state"].as_str(),
        Some("available" | "updating" | "failed" | "needsYou")
    ) && !installing(item)
}

/// A Not installed item whose install runs (gxserver lists it `updating` until it lands).
pub(super) fn installing(item: &Value) -> bool {
    item["state"] == "updating" && item["canInstall"] == true
}

/// The computer an item is on (`local` for this one).
fn computer_of(item: &Value) -> &str {
    item["computer"].as_str().unwrap_or(THIS_COMPUTER)
}

const THIS_COMPUTER: &str = "local";

/// What Update all runs.
fn updatable(item: &Value) -> bool {
    matches!(item["state"].as_str(), Some("available" | "failed"))
        && (item["canUpdate"] == true || item["passwordUpdate"] == true)
}

impl UpdatesTab {
    fn new(store: Entity<SettingsStore>, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        cx.subscribe(
            &store,
            |tab: &mut Self, _store, event: &SettingsStoreEvent, cx| {
                let SettingsStoreEvent::HostPayload(kind) = event;
                if kind == "updatesState" {
                    tab.pending_auto.clear();
                    tab.trying_again = false;
                    tab.remember_lengths(cx);
                    cx.notify();
                }
            },
        )
        .detach();
        post_store_message(&store, json!({ "type": "updates", "op": "refresh" }), cx);
        machine_picker::request_machine_states(&store, cx);
        // The preview binary's `updates-computers-run`: an Update all machines that is running.
        let all_run = match store.read(cx).request().preview_state.as_deref() {
            Some("updates-computers-run") => vec![
                (
                    THIS_COMPUTER.to_string(),
                    "Mac Studio".to_string(),
                    vec!["app".to_string(), "agent:claude".to_string()],
                ),
                (
                    "remote-linux-box".to_string(),
                    "Linux box".to_string(),
                    vec!["remote:remote-linux-box:agent:claude".to_string()],
                ),
                (
                    "remote-air".to_string(),
                    "MacBook Air".to_string(),
                    Vec::new(),
                ),
                (
                    "remote-mini".to_string(),
                    "Old Mini".to_string(),
                    Vec::new(),
                ),
            ],
            _ => Vec::new(),
        };
        // The preview binary's `updates-checks`: Checking for updates open.
        let checks_open =
            store.read(cx).request().preview_state.as_deref() == Some("updates-checks");
        Self {
            store,
            fields: FieldStates::default(),
            filter: "all".to_string(),
            pending_auto: HashMap::new(),
            all_run,
            linux_command_copied: None,
            confirm_switch: None,
            trying_again: false,
            checks_open,
        }
    }

    pub(super) fn post(&self, message: Value, cx: &mut App) {
        post_store_message(&self.store, message, cx);
    }

    pub(super) fn install(&self, id: &str, cx: &mut App) {
        self.post(
            json!({ "type": "updates", "op": "install", "ids": [id] }),
            cx,
        );
    }

    pub(super) fn dismiss(&self, id: &str, error: &str, cx: &mut App) {
        self.post(
            json!({ "type": "updates", "op": "dismiss", "id": id, "error": error }),
            cx,
        );
    }

    pub(super) fn set_auto(&mut self, id: &str, enabled: bool, cx: &mut Context<Self>) {
        self.pending_auto.insert(id.to_string(), enabled);
        self.post(
            json!({ "type": "updates", "op": "setAuto", "id": id, "enabled": enabled }),
            cx,
        );
        cx.notify();
    }

    pub(super) fn auto(&self, item: &Value) -> bool {
        let id = item["id"].as_str().unwrap_or_default();
        self.pending_auto
            .get(id)
            .copied()
            .unwrap_or(item["auto"] == true)
    }

    /// An item's Review…: the page where the user finishes it (an extension's new permissions).
    pub(super) fn review(&self, item: &Value, cx: &mut App) {
        let other_computer = item["computer"]
            .as_str()
            .is_some_and(|computer| computer != "local");
        let tab = match item["kind"].as_str() {
            // Another computer's item is finished on that computer, reached from Settings > Devices.
            _ if other_computer => SettingsTabId::Remote,
            // The Easy Connect helper (server/src/updates/items.rs) lives on Settings > Devices >
            // Ways to connect.
            _ if item["id"] == "easyConnect" => SettingsTabId::DevicesPairing,
            Some("extension") => SettingsTabId::Extensions,
            Some("agent") => SettingsTabId::Agents,
            Some("helper") => SettingsTabId::Accounts,
            Some("machine") => SettingsTabId::Remote,
            // Cua Driver and SpaceO are on Settings > Computer Use (CDXC:Settings 2026-12-09).
            _ if matches!(item["id"].as_str(), Some("trycua" | "spaceo")) => {
                SettingsTabId::ComputerUse
            }
            _ => SettingsTabId::Integrations,
        };
        self.store
            .update(cx, |store, cx| store.set_active_tab(tab, cx));
    }

    fn header(
        &self,
        p: &SettingsPalette,
        payload: Option<&Value>,
        items: &[&Value],
        shown: &[&Value],
        coming: Option<&Coming>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let running = payload.is_some_and(|payload| payload["running"] == true)
            || items.iter().any(|item| item["state"] == "updating");
        let checked = match payload {
            None => ghostex_i18n::tr("Checking for updates…").to_string(),
            Some(_) if running => ghostex_i18n::tr("Updating…").to_string(),
            Some(payload) => checked_line(payload),
        };
        let unread = payload
            .and_then(|payload| payload["error"].as_str())
            .map(|error| {
                unread_line(
                    p,
                    "updates-unread",
                    &ghostex_i18n::tr_args(
                        "Couldn't check: {error}",
                        &[("error", &ghostex_i18n::tr_sent(error))],
                    ),
                    self.trying_again,
                    |tab: &mut Self, _, cx| {
                        tab.trying_again = true;
                        tab.post(json!({ "type": "updates", "op": "check" }), cx);
                        cx.notify();
                    },
                    cx,
                )
            });
        // The cards shown: the shown machine's updates in the picked group (Update all computers,
        // above them, runs every machine's).
        //
        // CDXC:Updates 2026-11-17 FIX: User: Update all updates exactly the rows shown. WHY: with
        // a group picked (Agents, say), Update all also ran the hidden groups' updates.
        let update_ids: Vec<String> = shown
            .iter()
            .filter(|item| updatable(item))
            .filter_map(|item| item["id"].as_str().map(str::to_string))
            .collect();
        let update_all = coming.map_or(update_ids.len(), |coming| coming.cards);
        let all = items.iter().filter(|item| on_card(item)).count();
        let mut options = vec![SettingOption {
            label: format!(
                "{} {}",
                ghostex_i18n::tr("All"),
                coming.map_or(all, |coming| coming.cards)
            ),
            value: "all".to_string(),
        }];
        for (index, (group, label)) in GROUPS.into_iter().enumerate() {
            let count = match coming {
                Some(coming) => coming.groups[index],
                None => items
                    .iter()
                    .filter(|item| on_card(item) && item["group"] == group)
                    .count(),
            };
            if count > 0 {
                options.push(SettingOption {
                    label: format!("{} {count}", ghostex_i18n::tr(label)),
                    value: group.to_string(),
                });
            }
        }
        let filter = if options.iter().any(|option| option.value == self.filter) {
            self.filter.clone()
        } else {
            "all".to_string()
        };
        // How many there are comes with the list, and with it the width of both.
        let until_known = |control: AnyElement| match coming {
            Some(_) => skeleton(p, control).into_any_element(),
            None => control,
        };
        h_flex()
            .w_full()
            .items_end()
            .justify_between()
            .flex_wrap()
            .gap_x(px(16.0))
            .gap_y(px(10.0))
            .px(px(2.0))
            .child(
                v_flex()
                    .min_w_0()
                    // A long reason is cut, it doesn't push the buttons under it.
                    .when(unread.is_some(), |this| this.flex_1())
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_size(px(16.0))
                            .line_height(px(20.8))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(hsla(p.foreground))
                            .child(ghostex_i18n::tr("Updates")),
                    )
                    .child(match unread {
                        Some(unread) => div().w_full().h(px(18.85)).child(unread),
                        None => h_flex()
                            .gap(px(4.0))
                            .text_size(px(13.0))
                            .line_height(px(18.85))
                            .text_color(hsla(p.muted))
                            .child(crate::app::window::native_modal_kit::tr_text(checked))
                            .when(!running, |this| {
                                let hover = p.foreground;
                                this.child("·").child(
                                    div()
                                        .id("updates-check-now")
                                        .cursor_pointer()
                                        .underline()
                                        .hover(move |this| this.text_color(hsla(hover)))
                                        .on_click(cx.listener(|tab, _, _, cx| {
                                            tab.post(
                                                json!({ "type": "updates", "op": "check" }),
                                                cx,
                                            );
                                        }))
                                        .child(ghostex_i18n::tr("Check now")),
                                )
                            }),
                    }),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .max_w_full()
                    .ml_auto()
                    .flex_wrap()
                    .items_center()
                    .justify_end()
                    .gap(px(8.0))
                    .when(options.len() > 2, |this| {
                        this.child(until_known(settings_segmented(
                            p,
                            "updates-filter",
                            &options,
                            Some(filter.as_str()),
                            |tab: &mut Self, value, _window, cx| {
                                tab.filter = value;
                                cx.notify();
                            },
                            cx,
                        )))
                    })
                    .child(until_known(settings_button_sized(
                        p,
                        "updates-update-all",
                        {
                            let words = machine_picker::label_naming(
                                "Update all",
                                "on",
                                machine_picker::changed_computer(self.store.read(cx)).as_deref(),
                            );
                            let words = ghostex_i18n::tr(&words).to_string();
                            if update_all > 0 {
                                format!("{words} · {update_all}")
                            } else {
                                words
                            }
                        },
                        Some("modals/settings/download.svg"),
                        ButtonVariant::Default,
                        ButtonSize::Sm,
                        update_all == 0,
                        Some("Everything here is up to date.".into()),
                        move |tab: &mut Self, _window, cx| {
                            tab.post(
                                json!({ "type": "updates", "op": "install", "ids": update_ids }),
                                cx,
                            );
                        },
                        cx,
                    ))),
            )
            .into_any_element()
    }

    /// The Up to date card: a wrap of pills (logo, name, version), then a row for each item
    /// Ghostex can't read the version of.
    ///
    /// CDXC:Updates 2026-11-06 DECISION:
    /// User: "are u fking serious with the list of up to date ones there at the bottom???? why not
    /// pills or something nicer". Each current item is a soft pill in Settings' muted fill (no
    /// border, no dark fill) with the same logo its card would use, its name, and its version in the
    /// muted tone; the rows under them use the cards' logo tile and type sizes.
    fn up_to_date(
        &self,
        p: &SettingsPalette,
        items: &[&Value],
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let pills: Vec<AnyElement> = items
            .iter()
            .filter(|item| item["state"] == "upToDate")
            .map(|item| card::up_to_date_pill(p, item))
            .collect();
        let mut rows: Vec<AnyElement> = Vec::new();
        if !pills.is_empty() {
            rows.push(self.keep_pill_lines(still::CURRENT_LINES, pill_row(pills), cx));
        }
        for item in items
            .iter()
            .filter(|item| matches!(item["state"].as_str(), Some("unknown" | "checking")))
        {
            let id = item["id"].as_str().unwrap_or_default().to_string();
            let detail = if item["state"] == "checking" {
                let note = item["note"].as_str();
                ghostex_i18n::tr_sent(note.unwrap_or("Checking for an update…"))
            } else {
                let why = item["error"].as_str().or(item["note"].as_str());
                let why = why.unwrap_or("Ghostex can't tell its version from outside.");
                ghostex_i18n::tr_sent(why)
            };
            let control = (item["state"] == "unknown"
                && item["kind"] == "agent"
                && item["canUpdate"] == true)
                .then(|| {
                    let id = id.clone();
                    settings_button_sized(
                        p,
                        SharedString::from(format!("updates-run-{id}")),
                        "Run its updater",
                        None,
                        ButtonVariant::Default,
                        ButtonSize::Xs,
                        false,
                        None,
                        move |tab: &mut Self, _window, cx| tab.install(&id, cx),
                        cx,
                    )
                });
            rows.push(card::up_to_date_row(p, item, detail, control));
        }
        settings_section(p, "Up to date", None, None, rows).map(IntoElement::into_any_element)
    }
}

impl UpdatesTab {
    /// Not installed: what the machine could have that Ghostex installs there, as quiet pills that
    /// install on a click (never through Update all), and a row for each install that failed,
    /// saying why, with Retry.
    fn not_installed(
        &self,
        p: &SettingsPalette,
        items: &[&Value],
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let missing: Vec<&&Value> = items
            .iter()
            .filter(|item| item["state"] == "notInstalled")
            .collect();
        // An install that runs stays here as a pill with a spinner until it lands.
        let pills: Vec<AnyElement> = items
            .iter()
            .filter(|item| {
                installing(item) || (item["state"] == "notInstalled" && !item["error"].is_string())
            })
            .map(|item| card::install_pill(p, item, cx))
            .collect();
        let mut rows: Vec<AnyElement> = Vec::new();
        if !pills.is_empty() {
            rows.push(self.keep_pill_lines(still::MISSING_LINES, pill_row(pills), cx));
        }
        for item in missing.iter().filter(|item| item["error"].is_string()) {
            let id = item["id"].as_str().unwrap_or_default().to_string();
            let error = item["error"].as_str().unwrap_or_default();
            let detail = ghostex_i18n::tr_args(
                "Install failed: {error}",
                &[("error", &ghostex_i18n::tr_sent(error))],
            );
            let retry = settings_button_sized(
                p,
                SharedString::from(format!("updates-install-{id}")),
                "Retry",
                None,
                ButtonVariant::Default,
                ButtonSize::Xs,
                false,
                None,
                move |tab: &mut Self, _window, cx| tab.install(&id, cx),
                cx,
            );
            rows.push(card::up_to_date_row(p, item, detail, Some(retry)));
        }
        // CDXC:Updates 2026-11-09 DECISION: User: "please don't say 'Nothing installs until you
        // click on it' that's clear man". The heading says what the part is.
        settings_section(p, "Not installed", None, None, rows).map(IntoElement::into_any_element)
    }

    /// Every connected computer at once: Update all computers and, after a run, a line per computer
    /// saying how it went. `None` while no other computer is saved.
    fn all_computers(
        &mut self,
        p: &SettingsPalette,
        items: &[Value],
        computers: &[Value],
        unknown: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if machine_picker::store_choices(self.store.read(cx)).len() < 2 {
            return None;
        }
        // Every connected machine's updates, by machine (an offline one has no items listed).
        let plan: Vec<(String, String, Vec<String>)> = computers
            .iter()
            .map(|computer| {
                let id = computer["id"].as_str().unwrap_or(THIS_COMPUTER).to_string();
                let name = computer["name"].as_str().unwrap_or("Computer").to_string();
                let ids = items
                    .iter()
                    .filter(|item| computer_of(item) == id && updatable(item))
                    .filter_map(|item| item["id"].as_str().map(str::to_string))
                    .collect();
                (id, name, ids)
            })
            .collect();
        let total: usize = if unknown {
            self.coming(true, cx).cards
        } else {
            plan.iter().map(|(_, _, ids)| ids.len()).sum()
        };
        let button = settings_button_sized(
            p,
            "updates-update-all-machines",
            if total > 0 {
                format!("{} · {total}", ghostex_i18n::tr("Update all computers"))
            } else {
                "Update all computers".to_string()
            },
            Some("modals/settings/download.svg"),
            ButtonVariant::Default,
            ButtonSize::Sm,
            total == 0,
            Some("Every connected computer is up to date.".into()),
            move |tab: &mut Self, _window, cx| {
                let ids: Vec<String> = plan
                    .iter()
                    .flat_map(|(_, _, ids)| ids.iter().cloned())
                    .collect();
                tab.all_run = plan.clone();
                tab.post(
                    json!({ "type": "updates", "op": "install", "ids": ids }),
                    cx,
                );
                cx.notify();
            },
            cx,
        );
        let mut rows = vec![setting_row::<Self>(
            p,
            "updates-all-computers",
            RowSpec::new("All your computers")
                .description("Updates every computer that is connected right now, not only the one in the title.")
                .coming(unknown),
            None,
            button,
            cx,
        )];
        rows.extend(self.all_run.iter().map(|(id, name, sent)| {
            let computer = computers
                .iter()
                .find(|computer| computer["id"] == id.as_str());
            let (line, outcome) = run_line(computer, sent, items);
            run_row(p, id, name, line, outcome)
        }));
        settings_section(p, "", None, None, rows).map(IntoElement::into_any_element)
    }
}

/// One plain line in a raised panel (no cards, an offline computer, a too-old Ghostex).
fn plain_line(p: &SettingsPalette, line: impl IntoElement) -> AnyElement {
    div()
        .w_full()
        .rounded(px(MODAL_RADIUS_SECTION))
        .border_1()
        .border_color(hsla(p.hairline))
        .bg(hsla(p.raised))
        .px(px(16.0))
        .py(px(18.0))
        .text_size(px(13.0))
        .line_height(px(18.85))
        .text_color(hsla(p.muted))
        .child(line)
        .into_any_element()
}

/// A wrap of pills with even gaps, inset like Settings' rows.
fn pill_row(pills: Vec<AnyElement>) -> AnyElement {
    h_flex()
        .w_full()
        .flex_wrap()
        .gap(px(still::PILL_GAP))
        .px(px(ROW_PADDING_X))
        .py(px(still::PILLS_PADDING))
        .children(pills)
        .into_any_element()
}

/// How one machine's part of the last "Update all machines" went, from the list now: `None`
/// while it runs (with the line), `Some(false)` when something failed, `Some(true)` when done.
fn run_line(computer: Option<&Value>, sent: &[String], items: &[Value]) -> (String, Option<bool>) {
    let skipped = match computer.and_then(|computer| computer["state"].as_str()) {
        Some("offline") => Some(ghostex_i18n::tr("Skipped: not connected").to_string()),
        Some("tooOld") => {
            Some(ghostex_i18n::tr("Skipped: its Ghostex is too old to list updates").to_string())
        }
        Some("failed") => computer
            .and_then(|computer| computer["line"].as_str())
            .map(|line| {
                ghostex_i18n::tr_args("Skipped. {line}", &[("line", &ghostex_i18n::tr_sent(line))])
            }),
        _ => None,
    };
    if let Some(skipped) = skipped {
        if sent.is_empty() {
            // Nothing was sent there: a quiet line, not a failure.
            return (skipped, Some(true));
        }
        // It dropped while its updates ran: this page can't see how they end.
        return (
            ghostex_i18n::tr("Lost the connection; its updates may still finish there").to_string(),
            Some(false),
        );
    }
    if sent.is_empty() {
        return (
            ghostex_i18n::tr("Nothing to update").to_string(),
            Some(true),
        );
    }
    let sent_items: Vec<&Value> = items
        .iter()
        .filter(|item| {
            item["id"]
                .as_str()
                .is_some_and(|id| sent.iter().any(|sent| sent == id))
        })
        .collect();
    // Another computer's Ghostex whose question isn't answered yet, or was with Cancel (remote_conn/app_update_question.rs): it stays available without running.
    let question = |state: &str| {
        sent_items
            .iter()
            .filter(|item| item["state"] == "available" && item["question"] == state)
            .count()
    };
    let (asked, declined) = (question("open"), question("declined"));
    let running = sent_items
        .iter()
        .filter(|item| matches!(item["state"].as_str(), Some("updating" | "available")))
        .count()
        - asked
        - declined;
    let failed: Vec<&&Value> = sent_items
        .iter()
        .filter(|item| item["state"] == "failed")
        .collect();
    let done = sent.len() - running - failed.len() - asked - declined;
    if running > 0 {
        return (
            ghostex_i18n::tr_args(
                "Updating {number} of {count}…",
                &[
                    ("number", &(sent.len() - running - asked + 1).to_string()),
                    ("count", &sent.len().to_string()),
                ],
            ),
            None,
        );
    }
    if asked > 0 {
        return (ghostex_i18n::tr("Waiting for you").to_string(), Some(true));
    }
    if declined > 0 && done == 0 && failed.is_empty() {
        return (ghostex_i18n::tr("Cancelled").to_string(), Some(true));
    }
    let updated = match done {
        1 => ghostex_i18n::tr("Updated 1").to_string(),
        done => ghostex_i18n::tr_args("Updated {count}", &[("count", &done.to_string())]),
    };
    let went_wrong = match failed.as_slice() {
        [] => return (updated, Some(true)),
        [only] => ghostex_i18n::tr_args(
            "{name} failed: {error}",
            &[
                (
                    "name",
                    only["name"]
                        .as_str()
                        .unwrap_or(ghostex_i18n::tr("An update")),
                ),
                (
                    "error",
                    &only["error"].as_str().map_or_else(
                        || ghostex_i18n::tr("it stopped").to_string(),
                        ghostex_i18n::tr_sent,
                    ),
                ),
            ],
        ),
        many => ghostex_i18n::tr_args(
            "{count} failed; their cards say why",
            &[("count", &many.len().to_string())],
        ),
    };
    let line = if done > 0 {
        format!("{updated}, {went_wrong}")
    } else {
        went_wrong
    };
    (line, Some(false))
}

/// One machine's line under the picker: its name, then how its updates went.
fn run_row(
    p: &SettingsPalette,
    id: &str,
    name: &str,
    line: String,
    outcome: Option<bool>,
) -> AnyElement {
    h_flex()
        .w_full()
        .min_w_0()
        .items_center()
        .gap(px(10.0))
        .px(px(ROW_PADDING_X))
        .py(px(10.0))
        .text_size(px(13.0))
        .line_height(px(18.0))
        .child(match outcome {
            None => card::spinner(p, &format!("updates-run-{id}"), 13.0),
            Some(ok) => div()
                .flex_shrink_0()
                .size(px(7.0))
                .mx(px(3.0))
                .rounded_full()
                .bg(hsla(if ok { p.muted } else { p.destructive }))
                .into_any_element(),
        })
        .child(
            div()
                .flex_shrink_0()
                .font_weight(FontWeight::MEDIUM)
                .text_color(hsla(p.foreground))
                .child(name.to_string()),
        )
        .child(
            div()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_color(hsla(p.muted))
                .child(crate::app::window::native_modal_kit::tr_text(line)),
        )
        .into_any_element()
}

/// "Checked 4 min ago", and the kinds not checked yet because Checking for updates says Only on
/// Check now for them (gxserver's `unchecked`).
fn checked_line(payload: &Value) -> String {
    let unchecked: Vec<&str> = payload["unchecked"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter_map(|group| {
            GROUPS
                .iter()
                .find(|(id, _)| *id == group)
                .map(|(_, label)| ghostex_i18n::tr(label))
        })
        .collect();
    let checked_at = payload["checkedAt"].as_i64();
    if unchecked.is_empty() {
        return checked_ago(checked_at);
    }
    let names = match unchecked.as_slice() {
        [one] => one.to_string(),
        [rest @ .., last] => ghostex_i18n::tr_args(
            "{names} and {last}",
            &[("names", &rest.join(", ")), ("last", last)],
        ),
        [] => String::new(),
    };
    match checked_at {
        None => ghostex_i18n::tr("Not checked yet").to_string(),
        Some(_) => format!(
            "{} · {}",
            checked_ago(checked_at),
            ghostex_i18n::tr_args("{names} not checked yet", &[("names", &names)])
        ),
    }
}

/// "Checked 4 min ago" from milliseconds since 1970.
fn checked_ago(at_ms: Option<i64>) -> String {
    let Some(at_ms) = at_ms else {
        return ghostex_i18n::tr("Checking for updates…").to_string();
    };
    let minutes = (chrono::Utc::now().timestamp_millis() - at_ms).max(0) / 60_000;
    match minutes {
        0 => ghostex_i18n::tr("Checked just now").to_string(),
        1..=59 => ghostex_i18n::tr_args(
            "Checked {count} min ago",
            &[("count", &minutes.to_string())],
        ),
        _ => ghostex_i18n::tr_args(
            "Checked {count} h ago",
            &[("count", &(minutes / 60).to_string())],
        ),
    }
}

impl Render for UpdatesTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (p, search, matching, payload) = {
            let store = self.store.read(cx);
            let matching: Vec<SettingsTabId> = if store.is_searching() {
                rail_pages(store).into_iter().map(|page| page.tab).collect()
            } else {
                Vec::new()
            };
            (
                store.palette(),
                store.tab_search(SettingsTabId::Updates),
                matching,
                store.host_payload("updatesState").cloned(),
            )
        };
        let mut blocks: Vec<PageBlock> = Vec::new();
        if search.tab.is_searching && !search.tab.has_visible() {
            let store = self.store.clone();
            blocks.push(PageBlock::plain(render_no_matches(
                &p,
                SettingsTabId::Updates,
                &matching,
                move |tab, _window, cx| store.update(cx, |store, cx| store.set_active_tab(tab, cx)),
            )));
            return settings_page(&self.store, SettingsTabId::Updates, &p, blocks, cx);
        }
        let items: Vec<Value> = payload
            .as_ref()
            .and_then(|payload| payload["items"].as_array().cloned())
            .unwrap_or_default();
        let computers: Vec<Value> = payload
            .as_ref()
            .and_then(|payload| payload["computers"].as_array().cloned())
            .unwrap_or_default();

        // The machine the page shows: the picker's (shared with Agents and Integrations), or this
        // computer.
        let picked = machine_picker::picked_machine_choice(&self.store, cx);
        let shown_id = picked
            .as_ref()
            .and_then(|choice| choice.machine_id.clone())
            .unwrap_or_else(|| THIS_COMPUTER.to_string());
        let computer = computers
            .iter()
            .find(|computer| computer["id"] == shown_id.as_str());
        // It is connected, and its first list is on the way.
        let reading = computer.is_some_and(|computer| computer["state"] == "checking");
        // A machine that can't be read shows its one line, never items from before.
        let line: Option<String> = match computer {
            _ if shown_id == THIS_COMPUTER || reading => None,
            Some(computer) => computer["line"].as_str().map(ghostex_i18n::tr_sent),
            None => picked
                .as_ref()
                .and_then(|choice| choice.unavailable.clone())
                .or_else(|| payload.is_some().then(|| "Not connected".to_string())),
        };
        // The list of the computer shown, and this computer's, which the app reads first.
        let unknown = list_unknown(payload.as_ref());
        let waits = if shown_id == THIS_COMPUTER {
            unknown
        } else {
            reading || (payload.is_none() && line.is_none())
        };
        let coming = waits.then(|| self.coming(shown_id == THIS_COMPUTER, cx));
        let here: Vec<&Value> = items
            .iter()
            .filter(|item| line.is_none() && computer_of(item) == shown_id)
            .collect();
        let shown: Vec<&Value> = here
            .iter()
            .copied()
            .filter(|item| self.filter == "all" || item["group"] == self.filter.as_str())
            .collect();

        if let Some(all) = self.all_computers(&p, &items, &computers, unknown, cx) {
            blocks.push(PageBlock::section("allComputers", all));
        }

        let header = self.header(&p, payload.as_ref(), &here, &shown, coming.as_ref(), cx);
        let columns = grid_columns(page_column_width(window));
        let mut cards: Vec<GridCell> = Vec::new();
        let mut last: Vec<GridCell> = Vec::new();
        for item in shown.iter().filter(|item| on_card(item)) {
            let card = GridCell::card(self.card(&p, item, cx));
            // Among those still to come: a computer's Ghostex leads its list, what only this app
            // can update ends it.
            if coming.is_some() && item["kind"] != "machine" {
                last.push(card);
            } else {
                cards.push(card);
            }
        }
        if let Some(coming) = &coming {
            let known = cards.len() + last.len();
            cards.extend(coming.cards(&p, columns, cards.len(), known));
        }
        cards.extend(last);
        let mut top = v_flex().w_full().gap(px(12.0)).child(header);
        if !cards.is_empty() {
            top = top.child(self.update_grid(cards, columns, coming.is_none(), cx));
        } else {
            let up_to_date = if shown_id == THIS_COMPUTER {
                "Everything Ghostex can update is up to date."
            } else {
                "Everything here is up to date."
            };
            top = top.child(match (&coming, &line) {
                (Some(_), _) => plain_line(&p, still::line_to_come(&p, up_to_date)),
                (None, line) => {
                    let line = line.as_deref().unwrap_or(up_to_date);
                    plain_line(&p, ghostex_i18n::tr(line).to_string())
                }
            });
        }
        blocks.push(PageBlock::section("updates", top));
        let current = match &coming {
            Some(coming) => coming.current(&p),
            None => self.up_to_date(&p, &shown, cx),
        };
        if let Some(section) = current {
            blocks.push(PageBlock::section("upToDate", section));
        }
        let missing = match &coming {
            Some(coming) => coming.missing(&p),
            None => self.not_installed(&p, &shown, cx),
        };
        if let Some(section) = missing {
            blocks.push(PageBlock::section("notInstalled", section));
        }
        if let Some(section) = self.release_notes_section(&p, cx) {
            blocks.push(PageBlock::section("releaseNotes", section));
        }
        // How often this computer checks (only its own page: the settings are this computer's).
        if shown_id == THIS_COMPUTER
            && let Some(fold) = self.checks_fold(&p, window, cx)
        {
            blocks.push(PageBlock::section(checks::CHECKS_SECTION, fold));
        }
        if shown_id == THIS_COMPUTER
            && let Some(section) = self.downloads_section(&p, window, cx)
        {
            blocks.push(PageBlock::section(downloads::DOWNLOADS_SECTION, section));
        }
        if shown_id == THIS_COMPUTER
            && let Some(section) = self.this_version_section(&p, payload.as_ref(), cx)
        {
            blocks.push(PageBlock::section("thisVersion", section));
        }
        blocks.push(PageBlock::plain(
            div()
                .w_full()
                .px(px(2.0))
                .text_size(px(12.0))
                .line_height(px(17.14))
                .text_color(hsla(p.muted))
                .child(ghostex_i18n::tr(
                    "Kept current with Ghostex, not listed here: agent hooks and plugins, bundled skills and connectors.",
                )),
        ));
        settings_page(&self.store, SettingsTabId::Updates, &p, blocks, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_computers_line_says_what_its_question_says() {
        let line = |sent: &[&str], items: Value| {
            let sent: Vec<String> = sent.iter().map(|id| id.to_string()).collect();
            run_line(None, &sent, items.as_array().unwrap())
        };
        let pc = |state: &str, question: Value| json!({ "id": "machine:pc", "state": state, "question": question });
        let sent = ["machine:pc"];
        assert_eq!(
            line(&sent, json!([pc("available", Value::Null)])),
            ("Updating 1 of 1…".to_string(), None)
        );
        assert_eq!(
            line(&sent, json!([pc("available", json!("open"))])),
            ("Waiting for you".to_string(), Some(true))
        );
        assert_eq!(
            line(&sent, json!([pc("available", json!("declined"))])),
            ("Cancelled".to_string(), Some(true))
        );
        assert_eq!(
            line(&sent, json!([pc("upToDate", Value::Null)])),
            ("Updated 1".to_string(), Some(true))
        );
        // The rest of that computer's updates run on beside the question.
        let both = ["machine:pc", "agent"];
        let agent = |state: &str| json!({ "id": "agent", "state": state });
        assert_eq!(
            line(
                &both,
                json!([pc("available", json!("open")), agent("updating")])
            ),
            ("Updating 1 of 2…".to_string(), None)
        );
        assert_eq!(
            line(
                &both,
                json!([pc("available", json!("declined")), agent("upToDate")])
            ),
            ("Updated 1".to_string(), Some(true))
        );
    }
}

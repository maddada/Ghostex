//! The computer Settings changes, in every page's title: "Accounts on [Studio ⌄]", kept above the
//! page while its rows scroll. With one computer nothing of this shows and the page draws its plain
//! title (`page_header`).
//!
//! CDXC:Settings 2026-12-28 DECISION:
//! User (Q3284 "In the page's title", Q3285 "This computer, unless the button fixes something on another one"), after "whenever i access the accounts page on mac14 it defaults to showing me my mac16 accounts.. this is annoying": the picked computer stands in the title of every page, which is its one picker, with Back to this computer beside it while it is another one. Pages that hold for all computers, or only for this one, say so in the same place. The pick stays while going from page to page and is gone when Settings closes. Supersedes the "Computer / Editing settings for" card at the top of each page (2026-10-26).
//! A picked computer that disconnects stays picked and the page is locked until it is back; it no longer falls back to this computer (2026-11-10, Q2108), which put a button meant for the other computer under the pointer for this one. The list still shows only connected computers.
//! SEE-ALSO: tabs/machine_picker.rs, apps/mobile/app/src/settings/settingsComputer.ts.
use super::super::native_modal_kit::*;
use super::fields::primary_line::main_computer;
use super::fields::{
    ComputerDropdownLook, SizedButtonSize, SizedButtonVariant, computer_dropdown, settings_icon,
    settings_list_item, settings_section, settings_sized_button, title_badge,
};
use super::model::SettingsTabId;
use super::off_page::page_is_off;
use super::page::{CONTENT_GUTTER, CONTENT_MAX_WIDTH, TITLE_ROW_HEIGHT};
use super::palette::SettingsPalette;
use super::shell::{BODY_PADDING, GpuiSettingsModalWindow};
use super::store::SettingsStore;
use super::tabs::machine_picker::{
    MachineChoice, THIS_COMPUTER, machine_status, states_known, store_choices,
};
use crate::app::gx_chat::session_directory::this_computer_icon;
use ghostex_gx_core::computer_icons::{COMPUTER_ICONS, ComputerIcon, computer_icon};
use ghostex_gx_core::settings_sync::{
    ALWAYS_CATEGORY, EVERYTHING_ELSE_CATEGORY, SYNC_CATEGORIES, category_setting_keys,
};
use ghostex_settings_catalog::{
    Platform, defaults, extra_pages, general_sections, layout::general_group,
};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, Entity, Global, IntoElement, ParentElement as _, Styled as _, Window,
    div, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::Value;
use std::collections::HashSet;

/// Space above the title row, below the search field.
pub(crate) const TITLE_TOP: f32 = 8.0;

const PICKER_ID: &str = "settings-machine-picker";

/// Whom a change on a page reaches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reach {
    /// The computer picked in the title.
    Picked,
    ThisComputer,
    AllComputers,
}

fn reach(store: &SettingsStore, tab: SettingsTabId) -> Reach {
    let synced = |switch: &str| {
        if store.bool(switch) {
            Reach::AllComputers
        } else {
            Reach::ThisComputer
        }
    };
    // A page whose extension is off here offers to turn it on here (off_page.rs).
    if page_is_off(store, tab) {
        return Reach::ThisComputer;
    }
    match tab.id() {
        // Only Executor's sign-ins can be another computer's (tabs/connectors).
        "connectors" if store.connectors_sign_ins() && !store.is_searching() => Reach::Picked,
        "accounts" | "agents" | "autopilot" | "browserUse" | "computerUse" | "coordinators"
        | "dictation" | "extensions" | "integrations" | "permissions" | "secrets" | "updates"
        | "voiceAgent" => Reach::Picked,
        // Each lists its computers itself, or is one setting for all of them.
        "broadcastMode" | "cloudBoxes" | "mediaGen" | "sync" => Reach::AllComputers,
        "theme" => synced("syncAppearance"),
        "sidebar" => synced("syncSpaces"),
        "boosts" => synced("syncBoosts"),
        "hotkeys" => synced("syncKeybindings"),
        "backgroundModel" => synced("syncAgentDefaults"),
        "notifications" => synced("syncSoundsAndNotifications"),
        "browser" | "chat" | "chatBox" | "chatTranscript" | "experience" | "sessions"
        | "sidebarLook" | "terminal" | "tools" => synced("syncEverythingElse"),
        _ => Reach::ThisComputer,
    }
}

/// [`reach`], with Everything else on only while a main computer is set.
fn reach_now(store: &SettingsStore, tab: SettingsTabId, has_main: bool) -> Reach {
    let everything_else = matches!(
        tab.id(),
        "browser"
            | "chat"
            | "chatBox"
            | "chatTranscript"
            | "experience"
            | "sessions"
            | "sidebarLook"
            | "terminal"
            | "tools"
    );
    if everything_else && !has_main {
        return Reach::ThisComputer;
    }
    reach(store, tab)
}

/// Whether the window draws `tab`'s title, with its computer, so the page leaves its own out.
/// Devices names its computers in its own bar, and Permissions picks among Macs only.
pub(crate) fn draws_title(store: &SettingsStore, tab: SettingsTabId) -> bool {
    // The simple settings name a computer only while it is another one, in their own title.
    if store.request().air {
        return super::air::page_title(tab).is_none() && other_computer(store, tab).is_some();
    }
    !tab.is_devices_page() && tab != SettingsTabId::MacPermissions && names_computers(store)
}

/// Whether the pages' titles name a computer: there is more than one.
pub(crate) fn names_computers(store: &SettingsStore) -> bool {
    !store.request().air && store_choices(store).len() > 1
}

/// The name of the other computer `tab` changes; `None` while it changes this one.
pub(crate) fn other_computer(store: &SettingsStore, tab: SettingsTabId) -> Option<String> {
    if reach(store, tab) != Reach::Picked {
        return None;
    }
    machine_status(store, store.picked_machine()?).map(|(name, _)| name)
}

/// The picked computer's name while `tab` changes it and it can't be reached.
fn unreachable(store: &SettingsStore, tab: SettingsTabId) -> Option<String> {
    if reach(store, tab) != Reach::Picked {
        return None;
    }
    let (name, reachable) = machine_status(store, store.picked_machine()?)?;
    (reachable == Some(false)).then_some(name)
}

/// The open page's rows that reach further, or less far, than its title says: they carry it
/// beside their label.
#[derive(Default)]
struct RowsElsewhere {
    /// The page, whom its title names and the Sync switches `rows` was read for.
    read_for: Option<(SettingsTabId, Option<Reach>, Vec<bool>)>,
    rows: HashSet<&'static str>,
    says: Option<Elsewhere>,
}

/// The icon and words of a row that isn't changed where its page's title says.
#[derive(Clone, Copy)]
pub(crate) struct Elsewhere {
    pub(crate) icon: &'static str,
    pub(crate) tooltip: &'static str,
}

const ALL_COMPUTERS: Elsewhere = Elsewhere {
    icon: "titlebar/computers/world.svg",
    tooltip: "Changes all your computers",
};
const ONLY_THIS_COMPUTER: Elsewhere = Elsewhere {
    icon: "titlebar/computers/device-laptop.svg",
    tooltip: "Changes only this computer",
};

impl Global for RowsElsewhere {}

/// What the row of `setting` shows beside its label when it isn't changed where the title says.
pub(crate) fn row_elsewhere(setting: &str, cx: &App) -> Option<Elsewhere> {
    cx.try_global::<RowsElsewhere>()
        .filter(|shown| shown.rows.contains(setting))
        .and_then(|shown| shown.says)
}

/// The settings `tab`'s own rows change, for the pages the settings catalog lists by section.
fn page_settings(tab: SettingsTabId) -> Vec<&'static str> {
    // The Interface group's sections are pages of their own.
    let own = [match tab.id() {
        "theme" => "theming",
        id => id,
    }];
    let sections = general_group(tab.id()).map_or(&own[..], |page| page.sections);
    general_sections(Platform::current())
        .iter()
        .filter(|entry| sections.contains(&entry.id))
        .flat_map(|entry| entry.settings.iter().map(|row| row.key))
        .collect()
}

/// The same for a page the catalog lists by itself (Grok Bot, Broadcast Mode). Its rows that are no
/// setting, such as a button, are left out.
fn own_page_settings(tab: SettingsTabId) -> Vec<&'static str> {
    extra_pages(Platform::current())
        .iter()
        .filter(|page| page.id == tab.id())
        .flat_map(|page| page.sections.iter())
        .flat_map(|section| section.settings.iter().map(|row| row.key))
        .filter(|key| defaults().iter().any(|(setting, _)| setting == key))
        .collect()
}

fn read_rows_elsewhere(store: &Entity<SettingsStore>, tab: SettingsTabId, cx: &mut App) {
    let has_main = main_computer(cx).is_some();
    let (reach, switches) = {
        let store = store.read(cx);
        (
            draws_title(store, tab).then(|| reach_now(store, tab, has_main)),
            SYNC_CATEGORIES
                .iter()
                .map(|category| {
                    category.available
                        && store.bool(category.setting_key)
                        && (has_main || category.prefix != EVERYTHING_ELSE_CATEGORY)
                })
                .collect::<Vec<bool>>(),
        )
    };
    let read_for = Some((tab, reach, switches.clone()));
    if cx.default_global::<RowsElsewhere>().read_for == read_for {
        return;
    }
    let synced: HashSet<&'static str> = SYNC_CATEGORIES
        .iter()
        .zip(switches)
        .filter(|(_, on)| *on)
        .flat_map(|(category, _)| category_setting_keys(category.prefix))
        .chain(category_setting_keys(ALWAYS_CATEGORY))
        .collect();
    // Cloud Boxes, Media Gen and Sync name the computer of each row themselves.
    let own = reach == Some(Reach::ThisComputer) || tab.id() == "broadcastMode";
    let settings = page_settings(tab)
        .into_iter()
        .chain(own.then(|| own_page_settings(tab)).unwrap_or_default());
    let (rows, says) = match reach {
        Some(Reach::ThisComputer) => (
            settings.filter(|key| synced.contains(key)).collect(),
            Some(ALL_COMPUTERS),
        ),
        Some(Reach::AllComputers) => (
            settings.filter(|key| !synced.contains(key)).collect(),
            Some(ONLY_THIS_COMPUTER),
        ),
        _ => (HashSet::new(), None),
    };
    cx.set_global(RowsElsewhere {
        read_for,
        rows,
        says,
    });
}

/// Back to this computer, for a title that names another one.
pub(crate) fn back_to_this_computer<V: 'static>(
    p: &SettingsPalette,
    store: &Entity<SettingsStore>,
    cx: &mut Context<V>,
) -> AnyElement {
    let store = store.clone();
    settings_sized_button(
        p,
        "settings-back-to-this-computer",
        "Back to this computer",
        None,
        None,
        SizedButtonVariant::Outline,
        SizedButtonSize::Sm,
        false,
        None,
        move |_: &mut V, _window, cx| {
            store.update(cx, |store, cx| store.set_picked_machine(None, cx));
        },
        cx,
    )
}

/// "on" or "for" between a page's name and its computer. Other languages put such a word elsewhere
/// in the sentence or bend the name, so they get a dot.
pub(crate) fn title_word(word: &'static str) -> &'static str {
    match ghostex_i18n::language() {
        ghostex_i18n::Language::English => word,
        _ => "\u{b7}",
    }
}

/// The title line: the page's name, "on" or "for", the computer, and what stands at the right.
pub(crate) fn title_line(
    p: &SettingsPalette,
    tab: SettingsTabId,
    word: &'static str,
    computer: AnyElement,
    info: Option<AnyElement>,
    right: Option<AnyElement>,
) -> gpui::Div {
    let text = || {
        div()
            .flex_shrink_0()
            .text_size(px(20.0))
            .line_height(px(26.0))
    };
    h_flex()
        .w_full()
        .min_h(px(TITLE_ROW_HEIGHT))
        .px(px(2.0))
        .gap_x(px(9.0))
        .gap_y(px(6.0))
        .flex_wrap()
        .items_center()
        .child(
            text()
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(hsla(p.foreground))
                .child(ghostex_i18n::tr(tab.title())),
        )
        .when_some(tab.badge(), |line, badge| line.child(title_badge(badge, p)))
        .child(text().text_color(hsla(p.muted)).child(title_word(word)))
        .child(div().min_w_0().child(computer))
        .children(info)
        .child(div().flex_1())
        .children(right)
}

impl GpuiSettingsModalWindow {
    /// Before a page is drawn: a pick that is no longer saved is dropped, the pages of a computer
    /// that went away are closed (their open questions with them), and the rows learn which of
    /// them reach further than the title says.
    pub(crate) fn settle_computer(&mut self, tab: SettingsTabId, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let (gone, away) = {
            let store = store.read(cx);
            let picked = store.picked_machine();
            let status = picked.map(|picked| machine_status(store, picked));
            (
                matches!(status, Some(None)),
                matches!(status, Some(Some((_, Some(false))))),
            )
        };
        if gone {
            store.update(cx, |store, cx| store.set_picked_machine(None, cx));
        }
        if away {
            // Accounts keeps its page: a sign-in may be running there, and it says itself that the
            // computer can't be reached (Q2781). Connectors keeps its own: only its Sign-ins are the
            // picked computer's, and a page opened anew starts on this computer's list.
            let pages: Vec<SettingsTabId> = {
                let store = store.read(cx);
                self.open_tabs()
                    .filter(|tab| {
                        !matches!(tab, SettingsTabId::Accounts | SettingsTabId::Connectors)
                            && reach(store, *tab) == Reach::Picked
                    })
                    .collect()
            };
            self.close_tabs(&pages, cx);
        }
        read_rows_elsewhere(&store, tab, cx);
    }

    /// Whether `tab` waits for its computer to be back, with the card said in its place.
    pub(crate) fn waits_for_computer(&self, tab: SettingsTabId, cx: &App) -> bool {
        tab != SettingsTabId::Accounts && unreachable(self.store.read(cx), tab).is_some()
    }

    /// The card shown instead of a page whose computer can't be reached.
    pub(crate) fn computer_away_card(
        &self,
        p: &SettingsPalette,
        tab: SettingsTabId,
        cx: &App,
    ) -> Option<AnyElement> {
        let name = unreachable(self.store.read(cx), tab)?;
        let card = settings_section(
            p,
            "",
            None,
            None,
            vec![settings_list_item(
                p,
                Some(super::fields::ListItemStatus::Warning),
                None,
                ghostex_i18n::tr_args(
                    "Can't reach {computer} right now",
                    &[("computer", name.as_str())],
                ),
                Some(
                    div()
                        .child(ghostex_i18n::tr(
                            "Nothing here can be changed until it's connected again.",
                        ))
                        .into_any_element(),
                ),
                None,
            )],
        )?;
        Some(self.title_column(card.into_any_element()))
    }

    fn title_column(&self, inner: AnyElement) -> AnyElement {
        h_flex()
            .w_full()
            .flex_shrink_0()
            .justify_center()
            .pr(px(BODY_PADDING))
            .child(
                div()
                    .w_full()
                    .max_w(px(CONTENT_MAX_WIDTH + CONTENT_GUTTER * 2.0))
                    .px(px(CONTENT_GUTTER))
                    .child(inner),
            )
            .into_any_element()
    }

    /// The page's title with its computer; `None` while the page draws its own (`draws_title`).
    pub(crate) fn render_computer_title(
        &mut self,
        p: &SettingsPalette,
        tab: SettingsTabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let store = self.store.clone();
        let (reach, picked) = {
            let store = store.read(cx);
            if !draws_title(store, tab) {
                return None;
            }
            (
                reach_now(store, tab, main_computer(cx).is_some()),
                store.picked_machine().map(str::to_string),
            )
        };
        let (word, computer) = match reach {
            Reach::Picked => ("on", self.computer_list(p, picked.as_deref(), window, cx)),
            Reach::ThisComputer => (
                "on",
                this_computer(p, icon_here(store.read(cx)), no_row_elsewhere(cx)),
            ),
            Reach::AllComputers => ("for", all_computers(p)),
        };
        let back = (reach == Reach::Picked && picked.is_some())
            .then(|| back_to_this_computer(p, &store, cx));
        let info = super::page::catalog_page_info(p, tab);
        let line = title_line(p, tab, word, computer, info, back);
        Some(self.title_column(line.mt(px(TITLE_TOP)).into_any_element()))
    }

    fn computer_list(
        &mut self,
        p: &SettingsPalette,
        picked: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let known = states_known(self.store.read(cx));
        let icon = icon_here(self.store.read(cx));
        // Until the states arrive every computer reads as not connected, so the picked one says
        // nothing about it yet.
        let options = store_choices(self.store.read(cx))
            .into_iter()
            .filter(|choice| choice.unavailable.is_none() || choice.machine_id.as_deref() == picked)
            .map(|choice| MachineChoice {
                unavailable: choice.unavailable.filter(|_| known),
                ..choice
            })
            .map(|choice| {
                let mut option = choice.option();
                if option.this_computer {
                    option.icon = Some(icon);
                }
                option
            })
            .collect();
        // An `open_select` deep link naming the picker opens it (the preview binary's open state).
        let open_now = self.store.update(cx, |store, _| {
            let request = store.request_mut();
            let named = request.open_select.as_deref() == Some(PICKER_ID);
            if named {
                request.open_select = None;
            }
            named
        });
        computer_dropdown(
            p,
            PICKER_ID,
            options,
            picked.unwrap_or(THIS_COMPUTER),
            ComputerDropdownLook {
                footer: Some("Only connected computers shown".into()),
                open_now,
                ..ComputerDropdownLook::default()
            },
            |shell: &mut Self, value: String, _window, cx| {
                let machine = (value != THIS_COMPUTER).then_some(value);
                shell
                    .store
                    .clone()
                    .update(cx, |store, cx| store.set_picked_machine(machine, cx));
            },
            window,
            cx,
        )
    }
}

/// A computer (or all of them) that can't be picked on this page: its icon and name.
fn fixed_computer(p: &SettingsPalette, icon: AnyElement, name: String) -> gpui::Div {
    h_flex()
        .h(px(32.0))
        .min_w_0()
        .gap(px(7.0))
        .items_center()
        .text_size(px(14.0))
        .text_color(hsla(p.foreground))
        .child(icon)
        .child(div().min_w_0().truncate().child(name))
}

fn no_row_elsewhere(cx: &App) -> bool {
    cx.try_global::<RowsElsewhere>()
        .is_none_or(|shown| shown.rows.is_empty())
}

/// The icon that stood beside this computer's name the last time, by its id in gx-core
/// computer_icons.rs (`computerIcon` in `settingsModalNavigation`, without its letters).
fn kept_icon(navigation: &Value) -> Option<&'static ComputerIcon> {
    computer_icon(navigation["computerIcon"].as_str()?)
}

/// The id of this computer's icon for the next start, as its gxserver said it, else as it was kept.
pub(super) fn icon_to_keep(navigation: &Value) -> Option<&'static str> {
    icon_after(this_computer_icon(), navigation)
}

fn icon_after(answered: Option<ComputerGlyph>, navigation: &Value) -> Option<&'static str> {
    let icon = match answered {
        Some(glyph) => COMPUTER_ICONS.iter().find(|icon| icon.asset == glyph.asset),
        None => kept_icon(navigation),
    };
    icon.map(|icon| icon.id)
}

/// This computer's icon beside its name: until its gxserver answers, the one it had the last time.
pub(crate) fn icon_here(store: &SettingsStore) -> ComputerGlyph {
    this_computer_icon()
        .unwrap_or_else(|| icon_before_an_answer(&store.value("settingsModalNavigation")))
}

fn icon_before_an_answer(navigation: &Value) -> ComputerGlyph {
    kept_icon(navigation).map_or(ComputerGlyph::PLAIN, |icon| ComputerGlyph::bare(icon.asset))
}

/// `only`: no row of the page reaches further, so the title says Only here.
fn this_computer(p: &SettingsPalette, icon: ComputerGlyph, only: bool) -> AnyElement {
    let icon = icon
        .element(16.0, 1.0, hsla(p.foreground))
        .into_any_element();
    fixed_computer(p, icon, crate::host_name::local_computer_name())
        .when(only, |line| {
            line.child(
                div()
                    .flex_shrink_0()
                    .text_size(px(12.5))
                    .text_color(hsla(p.muted))
                    .child(ghostex_i18n::tr("Only here")),
            )
        })
        .into_any_element()
}

fn all_computers(p: &SettingsPalette) -> AnyElement {
    let icon = settings_icon("titlebar/computers/world.svg", 16.0, p.foreground).into_any_element();
    fixed_computer(p, icon, ghostex_i18n::tr("All your computers").to_string()).into_any_element()
}

/// The page body's place while its computer can't be reached.
pub(crate) fn away_body(card: AnyElement) -> AnyElement {
    v_flex()
        .size_full()
        .pt(px(16.0))
        .child(card)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_icon_beside_the_name_is_known_before_an_answer() {
        let arch = computer_icon("arch").expect("an icon Settings offers");
        let answered = Some(ComputerGlyph::new(arch.asset, Some("MB")));
        let kept = icon_after(answered, &json!({ "computerIcon": "apple" }));
        assert_eq!(kept, Some("arch"), "the answer wins");

        // The app's next start, before anybody answered.
        let memory = json!({ "computerIcon": kept });
        assert_eq!(icon_before_an_answer(&memory).asset, arch.asset);
        assert_eq!(icon_after(None, &memory), Some("arch"), "it stays kept");
        for unknown in [json!({}), json!({ "computerIcon": "no such icon" })] {
            assert_eq!(icon_before_an_answer(&unknown), ComputerGlyph::PLAIN);
            assert_eq!(icon_after(None, &unknown), None);
        }
    }
}

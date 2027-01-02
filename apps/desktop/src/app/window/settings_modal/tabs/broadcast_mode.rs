//! Settings > Interface > Broadcast Mode: its switches (Broadcast mode, turning it on by itself,
//! Agents hide private things in pictures, Hide emails), then what Broadcast mode hides and what still shows. The lists are plain words,
//! not settings: they name what the screen mask and the covers do today, so change them together.
//!
//! CDXC:ScreenshotMode 2026-12-23 SEE-ALSO: app/screenshot_mode.rs (the decisions and the switch),
//! packages/gx-chat-core/src/screen_mask/ (what is masked in text), app/broadcast_cover.rs (what is
//! covered until shown), packages/settings-catalog/src/pages/broadcast_mode.rs (the search rows),
//! server/src/ghostex_cli/guide/features.md (the same facts in the guide).
use super::super::fields::{
    FieldStates, RowSpec, SettingsPage, explained, settings_list_item, settings_section,
    toggle_field,
};
use super::super::model::SettingsTabId;
use super::super::page::{PageBlock, settings_page};
use super::super::palette::SettingsPalette;
use super::super::rail::{rail_pages, render_no_matches};
use super::super::search::{should_show_section, should_show_setting};
use super::super::store::SettingsStore;
use gpui::{
    AnyElement, AnyView, App, AppContext as _, Context, Entity, IntoElement, ParentElement as _,
    Render, Window,
};

const TAB: SettingsTabId = SettingsTabId::BroadcastMode;
const SECTION: &str = "broadcastMode";

/// The switches: key, label and what it does.
const SWITCHES: [(&str, &str, &str); 4] = [
    (
        "screenshotMode",
        "Broadcast mode",
        "Hide everything listed below on this screen. A red Broadcasting pill shows while it is on. Syncs to your other computers and your phone.",
    ),
    (
        "broadcastAutoOn",
        "Turn on Broadcast mode automatically",
        "While Ghostex shares this computer's screen, or your phone records its screen. It turns off again when that stops.",
    ),
    (
        "agentsHideInPictures",
        "Agents hide private things in pictures",
        "On, agents blur or cover names, emails and keys in the pictures they show you. Off, pictures stay as they are, which saves tokens.",
    ),
    (
        "hideAccountEmails",
        "Hide emails",
        "Mask your account emails but keep account names, also while Broadcast mode is off.",
    ),
];

/// One group of what Broadcast mode does.
struct InfoGroup {
    anchor: &'static str,
    title: &'static str,
    description: Option<&'static str>,
    rows: &'static [(&'static str, &'static str)],
}

const INFO_GROUPS: [InfoGroup; 4] = [
    InfoGroup {
        anchor: "broadcastMasked",
        title: "Masked in text",
        description: Some(
            "In chats, terminals, Files, Changes, Settings, the Inbox, menus, notifications and Live pages.",
        ),
        rows: &[
            (
                "Emails and account names",
                "An account shows as Account and a number. Its short badge on the agent logo stays.",
            ),
            (
                "Keys, tokens and secrets",
                "The start of a key stays readable, so you can tell which kind it is.",
            ),
            (
                "IP addresses, hosts and SSH users",
                "Your computers' names stay readable.",
            ),
            (
                "Pairing codes and passcodes",
                "The codes that connect a device or open a shared link.",
            ),
            (
                "Your user name and home folder",
                "The home folder shows as ~.",
            ),
        ],
    },
    InfoGroup {
        anchor: "broadcastCovered",
        title: "Covered until you show it",
        description: None,
        rows: &[
            (
                "Web pages",
                "Browser tabs, the Code tab, built-in sites and extension views, until you press Show this tab. Your own pages on localhost stay visible.",
            ),
            (
                "Files that hold secrets",
                "Files such as .env, and in Agents Hub any file with a key in it, until you press Show this file.",
            ),
        ],
    },
    InfoGroup {
        anchor: "broadcastHidden",
        title: "Hidden completely",
        description: None,
        rows: &[
            (
                "Account tiles",
                "The usage tiles at the bottom of the sidebar.",
            ),
            ("Your other workspaces", "Only the one you are in is named."),
            (
                "Live page pictures",
                "The preview pictures on Live page cards.",
            ),
        ],
    },
    InfoGroup {
        anchor: "broadcastStillShows",
        title: "What still shows",
        description: None,
        rows: &[
            (
                "It can't catch everything",
                "Pictures, other apps and passwords that look like words still show.",
            ),
            (
                "Only the screen changes",
                "Agents still get the real text, and Copy copies it. To see a hidden value, turn Broadcast mode off.",
            ),
        ],
    },
];

pub(crate) fn broadcast_mode_tab_view(store: &Entity<SettingsStore>, cx: &mut App) -> AnyView {
    cx.new(|cx| BroadcastModeTab::new(store.clone(), cx)).into()
}

pub(crate) struct BroadcastModeTab {
    store: Entity<SettingsStore>,
    fields: FieldStates,
}

impl SettingsPage for BroadcastModeTab {
    fn settings_store(&self) -> &Entity<SettingsStore> {
        &self.store
    }

    fn field_states(&mut self) -> &mut FieldStates {
        &mut self.fields
    }
}

impl BroadcastModeTab {
    fn new(store: Entity<SettingsStore>, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        Self {
            store,
            fields: FieldStates::default(),
        }
    }
}

fn info_section(p: &SettingsPalette, group: &InfoGroup) -> Option<PageBlock> {
    let rows: Vec<AnyElement> = group
        .rows
        .iter()
        .map(|(title, detail)| {
            settings_list_item(
                p,
                None,
                None,
                explained(p, *title, *title, *detail),
                None,
                None,
            )
        })
        .collect();
    settings_section(
        p,
        group.title,
        group.description.map(Into::into),
        None,
        rows,
    )
    .map(|section| PageBlock::section(group.anchor, section))
}

impl Render for BroadcastModeTab {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (p, search, searching, values) = {
            let store = self.store.read(cx);
            (
                store.palette(),
                store.tab_search(TAB),
                store.is_searching(),
                store.values(),
            )
        };
        let result = search.section(SECTION);
        let mut blocks: Vec<PageBlock> = Vec::new();
        if !should_show_section(&result, None) {
            let store = self.store.clone();
            let matching: Vec<SettingsTabId> = rail_pages(self.store.read(cx))
                .into_iter()
                .map(|page| page.tab)
                .collect();
            blocks.push(PageBlock::plain(render_no_matches(
                &p,
                TAB,
                &matching,
                move |tab, _, cx| store.update(cx, |store, cx| store.set_active_tab(tab, cx)),
            )));
            return settings_page(&self.store, TAB, &p, blocks, cx);
        }
        let rows: Vec<AnyElement> = SWITCHES
            .into_iter()
            .filter(|(key, _, _)| should_show_setting(&result, key, None))
            .map(|(key, label, about)| {
                let on = self.store.read(cx).bool(key);
                toggle_field(
                    self,
                    &p,
                    key,
                    RowSpec::new(label).description(about).keyed(&values, key),
                    on,
                    cx,
                )
            })
            .collect();
        if let Some(section) = settings_section(&p, "", None, None, rows) {
            blocks.push(PageBlock::section(SECTION, section));
        }
        // A search lists settings; these lists are not settings.
        if !searching {
            blocks.extend(
                INFO_GROUPS
                    .iter()
                    .filter_map(|group| info_section(&p, group)),
            );
        }
        settings_page(&self.store, TAB, &p, blocks, cx)
    }
}

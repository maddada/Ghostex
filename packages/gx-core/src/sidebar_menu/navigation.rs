//! The sidebar's own "more" menu and the Sort & Filter page inside it.
//!
//! Ported from the TypeScript sidebar page (frozen in the deleted
//! `tooling/gx-core/sidebar-page-frozen/navigation.ts`; see git history).

use ghostex_gx_protocol::coordinator_icon::COORDINATOR_ICON;

use crate::app_lifecycle::APP_LIFECYCLE_ACTIONS;
use crate::sidebar_actions::{
    GROUP_SESSIONS_BY_TAGS_ACTION, GROUP_WORKING_SESSIONS_ACTION,
    HIDE_PROJECTS_WITHOUT_SESSIONS_ACTION, PINNED_ORDER_MANUAL_ACTION, PINNED_ORDER_RECENT_ACTION,
    PROJECT_SESSION_ORDER_ALPHABETICAL_ACTION, PROJECT_SESSION_ORDER_CREATED_ACTION,
    PROJECT_SESSION_ORDER_MANUAL_ACTION, PROJECT_SESSION_ORDER_RECENT_ACTION,
    SESSION_ORDER_ALPHABETICAL_ACTION, SESSION_ORDER_CREATED_ACTION, SESSION_ORDER_RECENT_ACTION,
    SWITCH_SIDEBAR_VIEW_ACTION, UNIFIED_GROUP_BY_PROJECT_ACTION, UNIFIED_WORKING_SECTION_ACTION,
};
use crate::sidebar_rail::GBOTS_PLACE_LABEL;
use crate::sidebar_view::tags::{
    normalize_tag_list_items, tag_list_item_filter, tag_list_item_label, tag_presentation,
    TagCatalog, TagListItemKind,
};
use crate::sidebar_view::{SidebarSettings, SidebarUiState, LOCAL_MACHINE_ID};

use super::commands::{message, MenuCommand};
use super::host::MenuHost;
use super::item::MenuItem;

/// The Unified sidebar's Collapse All row, which folds its project groups.
pub const UNIFIED_TOGGLE_GROUPS_ACTION: &str = "toggleUnifiedGroups";
/// The Project sidebar's Collapse All and Expand Previous.
pub const TOGGLE_PROJECTS_ACTION: &str = "toggleProjects";

/// CDXC:Sidebar 2026-11-21 DECISION: User: "icon for collapse all needs to change please, arrows need to be flipped, expand all can keep this icon … then the icon needs to be different than expand all". Collapse All shows the inward arrows on the same diagonal; Expand All and Expand Previous keep the outward ones, and the host's Expand All swap changes the icon with the label.
pub const COLLAPSE_ALL_ICON: &str = "arrows-diagonal-minimize-2";
/// The outward arrows Expand All and Expand Previous show (see [`COLLAPSE_ALL_ICON`]).
pub const EXPAND_ALL_ICON: &str = "arrows-diagonal";

/// The Sort & Filter page's last row, the submenu of tag filters (CDXC:Sidebar 2026-12-05 in
/// `more_menu`). The renderer keeps its tick current while the menu is open by this label.
pub const SHOW_ONLY_TAGGED_LABEL: &str = "Show only tagged";

/// The menu's Commands row, which opens Quick Access on its Commands tab; the host adds the
/// hotkey's current binding as the row's hint.
pub const COMMANDS_ACTION: &str = "commands";
/// New Space, while there is none: the desktop makes it in the sidebar's own place
/// (apps/desktop/src/app/native_sidebar/space_start/).
pub const NEW_SPACE_ACTION: &str = "newSpace";
/// Opens the Import Chats window (CDXC:ChatImport).
pub const IMPORT_CHATS_ACTION: &str = "importChats";

/// The menu's Add Project row, always its first.
pub const ADD_PROJECT_ACTION: &str = "addProject";

/// Opens Settings > Updates, from the Updates menu.
pub const UPDATE_SETTINGS_ACTION: &str = "updateSettings";
/// Opens "Say hello to Ghostex Flow" from Classic (`checkOutFlow`).
pub const CHECK_OUT_FLOW_ACTION: &str = "checkOutFlow";
/// What leads from Classic to Flow is called everywhere: the sidebar's row, this menu, the search.
pub const CHECK_OUT_FLOW_LABEL: &str = "Check out Flow mode";

/// The menu's Coordinator row, which opens a new draft with Coordinator mode enabled.
pub const NEW_COORDINATOR_ACTION: &str = "newCoordinator";
/// "AI Adds a Project": Add Project, open on Ask an agent.
pub const ASK_FOR_PROJECT_ACTION: &str = "askForProject";

/// The message a row for one of the app's panels posts: `{ type, panel }`, `panel` being one of
/// the `MENU_PANEL_*` ids. Only a host that says it has those panels gets the rows
/// (`MenuHost::menu_panels`).
pub const MENU_PANEL_MESSAGE_TYPE: &str = "openSidebarMenuPanel";
/// Switches this window between Gx Max and Gx Air (`{ type, on }`).
pub const GX_AIR_MESSAGE_TYPE: &str = "switchGxAir";
/// Folds every group of Gx Air's sidebar, or opens them again (`{ type }`).
pub const GX_AIR_FOLD_MESSAGE_TYPE: &str = "foldGxAirGroups";
pub const MENU_PANEL_HELP: &str = "help";
pub const MENU_PANEL_RESOURCES: &str = "resources";
pub const MENU_PANEL_DEV_SERVERS: &str = "devServers";
pub const MENU_PANEL_EXTENSIONS: &str = "extensions";

const DISCORD_URL: &str = "https://discord.gg/df7b3G92CS";

/// `KEEP_AWAKE_DURATION_OPTIONS`.
const KEEP_AWAKE_OPTIONS: [(&str, i64); 3] =
    [("Indefinitely", 0), ("2 hours", 120), ("5 hours", 300)];

fn order_menu(label: &str, icon: &str, mut choices: Vec<MenuItem>) -> MenuItem {
    for choice in &mut choices {
        choice.keep_open = true;
    }
    let suffix = choices
        .iter()
        .find(|row| row.checked)
        .and_then(|row| row.label.clone());
    MenuItem {
        suffix,
        ..MenuItem::submenu(label, icon, choices).with_beside()
    }
}

/// Everything the more menu reads.
pub struct MoreMenuInput<'a> {
    pub ui: &'a SidebarUiState,
    pub settings: &'a SidebarSettings,
    /// What a tag id resolves to for its label and its icon: every machine's catalog.
    pub catalog: &'a TagCatalog,
    /// Which filter rows exist at all, and which of them are enabled: this computer's catalog.
    pub filter_catalog: &'a TagCatalog,
    pub host: &'a MenuHost,
    /// The project group ids the list draws.
    pub drawn_project_group_ids: &'a [String],
    /// The list draws a Cloud Box session, so the Cloud Box filter is offered.
    pub cloud_box_rows: bool,
    /// The computers the list can be narrowed to (`SidebarView::computers`).
    pub computers: &'a [crate::sidebar_view::ListedComputer],
    /// The list holds Ghostex Flow's lanes: they have one view, no computer's tab and no empty
    /// projects, and the host adds what folds them.
    pub lanes: bool,
}

/// `createNativeNavigation(...).moreMenu`.
pub fn more_menu(input: &MoreMenuInput<'_>) -> Vec<MenuItem> {
    let ui = input.ui;
    let is_local = ui.selected_machine_id == LOCAL_MACHINE_ID;
    let intent = |label: &str, icon: &str, action: &str| {
        MenuItem::row(label, icon, MenuCommand::sidebar_action(action))
    };

    let switch_view = MenuCommand::sidebar_action(SWITCH_SIDEBAR_VIEW_ACTION);
    let lanes = input.lanes;
    let unified = input.settings.unified_sidebar && !lanes;
    let mut sort: Vec<MenuItem> = Vec::new();
    if let Some(computers) = super::computers::computers_menu(input.computers) {
        sort.push(computers);
        sort.push(MenuItem::separator());
    }
    /*
    CDXC:Sidebar 2026-10-31 DECISION:
    User (issue #359): Collapse All and the Sort & Filter rows that do nothing mustn't act on a hidden list while Unified is on. The Unified sidebar builds its own list across every machine, so here Show Hidden stays and shows on every machine tab (User, Q852: Unified respects Hide), Group by Project and Working Section take Group Working Sessions' place because that is what shapes this list, and the tag rows leave, since tags don't filter it (User, Q853, "hint and heading", left tags out of Unified). A row in this menu always changes what is on screen.
    */
    /*
    CDXC:Sidebar 2026-10-31 DECISION:
    User: "let's please add an item under sort and filter to switch between unified and project views". The row opens the page in both views and says where it goes, writing `sidebarView`, the setting Settings > Sidebar picks. The whole sidebar changes under it, so unlike the page's other rows it closes the menu.
    */
    if !lanes {
        sort.push(intent(
            if unified {
                "Switch to Project View"
            } else {
                "Switch to Unified View"
            },
            "switch-horizontal",
            SWITCH_SIDEBAR_VIEW_ACTION,
        ));
        sort.push(MenuItem::separator());
    }
    if is_local || unified || lanes {
        sort.push(intent("Show Hidden", "eye", "showHidden").with_checked(ui.show_hidden));
    }
    // CDXC:Sidebar 2026-12-13 DECISION: Show the current orders in Sort & Filter and
    // disclose their choices on demand. Keep the menu open as each choice takes effect.
    // SEE-ALSO: SessionsScreenOverlays.tsx on the phone and SidebarMenuState::refresh.
    let mut session_choices = Vec::new();
    if unified {
        sort.push(
            intent(
                "Group by Project",
                "folder",
                UNIFIED_GROUP_BY_PROJECT_ACTION,
            )
            .with_checked(input.settings.unified_group_by_project),
        );
        sort.push(
            intent("Group by tags", "tag", GROUP_SESSIONS_BY_TAGS_ACTION)
                .with_checked(input.settings.group_sessions_by_tags),
        );
        // CDXC:Sidebar 2026-11-14 DECISION: User: while Group sessions by tags is on there is no Moving section, since its Working group already lists those sessions, and the Moving section's setting keeps its value in Settings. Its row leaves this menu while grouping is on, because a row here always changes what is on screen (the 2026-10-31 decision above, kept).
        if !input.settings.group_sessions_by_tags {
            sort.push(
                intent("Moving Section", "stack", UNIFIED_WORKING_SECTION_ACTION)
                    .with_checked(input.settings.unified_working_section),
            );
        }
        // Session order, three choices in Unified (CDXC:Sidebar 2026-11-17 in
        // unified_sidebar/build.rs `unified_session_cmp`).
        let order = input.settings.unified_session_order;
        for (label, icon, action, value) in [
            (
                "Recent activity",
                "clock",
                SESSION_ORDER_RECENT_ACTION,
                crate::sidebar_view::UnifiedSessionOrder::Recent,
            ),
            (
                "Alphabetical",
                "letter-case",
                SESSION_ORDER_ALPHABETICAL_ACTION,
                crate::sidebar_view::UnifiedSessionOrder::Alphabetical,
            ),
            (
                "Created",
                "plus",
                SESSION_ORDER_CREATED_ACTION,
                crate::sidebar_view::UnifiedSessionOrder::Created,
            ),
        ] {
            session_choices.push(intent(label, icon, action).with_checked(order == value));
        }
    } else {
        // The Settings > Sidebar switch writes the same setting (CDXC:Sidebar 2026-10-05 in
        // sidebar_view/ordering.rs `is_grouped_working`).
        sort.push(
            intent(
                "Group working sessions",
                "stack",
                GROUP_WORKING_SESSIONS_ACTION,
            )
            .with_checked(input.settings.group_working_sessions),
        );
        if !lanes {
            sort.push(
                intent(
                    "Hide empty projects",
                    "folder",
                    HIDE_PROJECTS_WITHOUT_SESSIONS_ACTION,
                )
                .with_checked(input.settings.hide_projects_without_sessions),
            );
        }
        // The Project sidebar's Session order, ticked choices like the Unified one above
        // (CDXC:Sidebar 2026-12-05 in sidebar_view/ordering.rs). Manual, the default since
        // 2026-12-22 (sidebar_view/inputs.rs), comes first.
        let order = input.settings.project_session_order;
        for (label, icon, action, value) in [
            (
                "Manual",
                "grip-vertical",
                PROJECT_SESSION_ORDER_MANUAL_ACTION,
                crate::sidebar_view::ProjectSessionOrder::Manual,
            ),
            (
                "Recent activity",
                "clock",
                PROJECT_SESSION_ORDER_RECENT_ACTION,
                crate::sidebar_view::ProjectSessionOrder::Recent,
            ),
            (
                "Alphabetical",
                "letter-case",
                PROJECT_SESSION_ORDER_ALPHABETICAL_ACTION,
                crate::sidebar_view::ProjectSessionOrder::Alphabetical,
            ),
            (
                "Created",
                "plus",
                PROJECT_SESSION_ORDER_CREATED_ACTION,
                crate::sidebar_view::ProjectSessionOrder::Created,
            ),
        ] {
            session_choices.push(intent(label, icon, action).with_checked(order == value));
        }
    }
    sort.push(MenuItem::separator());
    let recent =
        input.settings.pinned_session_order == crate::sidebar_view::PinnedSessionOrder::Recent;
    sort.push(order_menu(
        "Pinned order",
        "pin-outline",
        vec![
            intent("Manual", "pin-outline", PINNED_ORDER_MANUAL_ACTION).with_checked(!recent),
            intent("Last updated", "clock", PINNED_ORDER_RECENT_ACTION).with_checked(recent),
        ],
    ));
    sort.push(order_menu("Session order", "arrows-sort", session_choices));
    if !unified {
        sort.push(MenuItem::separator());
        // The Cloud filter of Q1015 (CDXC:CloudBoxes in cloud_boxes.rs): offered on this
        // computer's tab while a box session is listed, or while it is ticked.
        let cloud_ticked = ui
            .selected_tag_filters
            .iter()
            .any(|tag| tag == crate::cloud_boxes::CLOUD_BOX_FILTER);
        if (is_local || lanes) && (input.cloud_box_rows || cloud_ticked) {
            sort.push(
                MenuItem::row(
                    "Cloud Box Sessions",
                    "cloud",
                    MenuCommand::toggle_tag_filter(crate::cloud_boxes::CLOUD_BOX_FILTER),
                )
                .with_checked(cloud_ticked),
            );
            sort.push(MenuItem::separator());
        }
        /*
        CDXC:Sidebar 2026-12-05 DECISION:
        User, of the page's "Show only sessions tagged" section: "remove these rows from here and move them to a new sub menu at the bottom pls". The tag rows (Favorite, the status tags, the other tags and No tag, with their lines) open from one row at the end of the page, "Show only tagged", beside the menu like Tools and Keep Awake, in the same order with the same icons and ticks, and the row is ticked while one of them filters the list. Its name says what the rows do, so the submenu has no heading of its own (supersedes the 2026-10-31 heading over the rows on the page, User Q853). The Cloud Box Sessions row stays on the page.
        */
        let mut tag_rows: Vec<MenuItem> = Vec::new();
        // CDXC:SessionTags 2026-11-27 DECISION: User: "also dont show it here by default": the
        // whole Show only tagged submenu is left out while Session Tags is off.
        let tag_list_items = if input.settings.session_tags_enabled {
            normalize_tag_list_items(&input.settings.tag_list_items, Some(input.filter_catalog))
        } else {
            Vec::new()
        };
        for item in tag_list_items {
            // The status entries (sidebar_view/status_tags.rs) follow the agent, so they are never
            // a tag to filter by, whether or not Group sessions by tags is on.
            if !item.visible || item.kind == TagListItemKind::Status {
                continue;
            }
            if item.kind == TagListItemKind::Separator {
                if item.enabled {
                    tag_rows.push(MenuItem::separator());
                }
                continue;
            }
            let Some(tag) = tag_list_item_filter(&item).map(str::to_string) else {
                continue;
            };
            tag_rows.push(
                MenuItem {
                    label: Some(tag_list_item_label(&item, input.catalog)),
                    command: Some(MenuCommand::toggle_tag_filter(&tag)),
                    // Ticking a tag keeps the submenu open, as the rows did on the page.
                    keep_open: true,
                    ..MenuItem::default()
                }
                .with_tag_presentation(tag_presentation(Some(&tag), input.catalog).as_ref())
                .with_checked(ui.selected_tag_filters.contains(&tag))
                .with_disabled(!item.enabled),
            );
        }
        while tag_rows.first().is_some_and(|item| item.separator) {
            tag_rows.remove(0);
        }
        while tag_rows.last().is_some_and(|item| item.separator) {
            tag_rows.pop();
        }
        if !tag_rows.is_empty() {
            // The page already ends on a line here (after Session order or Cloud Box Sessions).
            let filtering = tag_rows.iter().any(|item| item.checked);
            sort.push(
                MenuItem::submenu(SHOW_ONLY_TAGGED_LABEL, "tag", tag_rows)
                    .with_beside()
                    .with_checked(filtering),
            );
        }
    }

    /*
    CDXC:Sidebar 2026-09-21 DECISION:
    User: "Remove the manual sorting and last active sorting. I don't care about them right now."
    The two rows did nothing on desktop (the runtime had no handler for the sort mode). Without
    them the page can start or end on a separator, or be empty on a remote tab with no tag rows,
    so those separators are trimmed and an empty page is not drawn.
    The frozen TypeScript twin of this page (`tooling/gx-core/sidebar-page-frozen/navigation.ts`) is deleted; this is the only builder.
    */
    while sort.first().is_some_and(|item| item.separator) {
        sort.remove(0);
    }
    while sort.last().is_some_and(|item| item.separator) {
        sort.pop();
    }
    /*
    CDXC:Sidebar 2026-11-11 DECISION:
    User (main menu page, Q2500 B, Q2501 C, Q2502 and its notes): the sidebar's menu and the three dots above the chat are one menu, "the shortest: three doors at the end". Sort & Filter comes first, under Add Project (the first row since 2026-12-30: CDXC:Sidebar 2026-12-30 DECISION in apps/desktop/src/app/native_sidebar/fold_all.rs), and Collapse All, a button of the sidebar's top row since that day, follows it only while the top row is too narrow for that button, which the host decides when the menu opens; then Agents Hub, All Automations, Connect a Device and Keep Awake; then three submenus: Tools (Search by Prompt, Import Sessions, and the Extensions, Dev servers and Resources panels the three dots held), Help (Ask Ghostex, Join Discord, Send Bug / Feedback; Tips & Tricks left it on 2026-11-11, see below) and Ghostex (New Window, Check for Updates, Restart and the two Quits, where the host is the desktop app; Check for Updates left it for the Updates submenu on 2026-12-30); and last, alone in its own group, Settings ("also let's move settings to a new item by itself bottom of menu"). Sessions leaves (the Search button beside the menu opens the same window), Import Sessions stays. Customize has no row: Settings and the Extensions panel's "Browse extensions…" open the same page. The Ghostex row wears the app's mark in one colour ("the ghostex icon but as svg", the phone's status bar shape).
    This supersedes the 2026-09-21 rule that the menu has no Settings entry (the gear left the sidebar's bottom the same day: CDXC:Sidebar 2026-11-11 DECISION in apps/desktop/src/app/native_sidebar/usage.rs), the 2026-09-30 rule that the app rows end the menu flat below Join Discord (they are the Ghostex submenu; Windows and Linux, which have no menu bar, find them there), and the 2026-10-16 rule that Send Bug / Feedback is the top-level row under Join Discord (both are in Help, in that order). About and the Hide rows stay in the macOS menu bar only.
    CDXC:Onboarding 2026-11-11 DECISION: User (first-run page, step 19): "let's remove tips and tricks modal from the whole app, we should the help on new chats instead". Help keeps Ask Ghostex, Join Discord and Send Bug / Feedback; the tips are a card on new chats (packages/gx-chat-core/src/extras/new_chat_tips.rs).
    Tools, Help and Ghostex open beside the menu, to its right, as the page drew them (confirmed for Q2503), so an open submenu covers nothing; Keep Awake opens the same way, so every submenu of this menu behaves alike, and Sort & Filter stays a page inside the menu. Where the host has no room beside the menu on either side, the submenu opens under its row as the sidebar's other submenus do (apps/desktop/src/app/native_sidebar/menu_state.rs `SidebarMenuPlacement::Beside`).
    SEE-ALSO: packages/gx-core/src/app_lifecycle.rs (the app rows, shared with Quick Access's Commands tab), apps/desktop/src/app/titlebar/menu_panels.rs (the panels, and which of them a project is offered), apps/desktop/src/app/native_sidebar/menus.rs `native_sidebar_more_menu_now` (what the host takes out when the menu opens).
    */
    let mut more: Vec<MenuItem> = Vec::new();
    if is_local || input.host.machine_connected {
        more.push(intent("Add Project", "plus", ADD_PROJECT_ACTION));
    }
    if !sort.is_empty() {
        more.push(
            MenuItem::submenu(
                "Sort & Filter",
                "filter",
                sort.into_iter()
                    .map(|item| {
                        // The view switch closes the menu.
                        let switches =
                            (item.command.as_ref()).is_some_and(|command| *command == switch_view);
                        let stays_open = !switches && item.command.is_some();
                        MenuItem {
                            keep_open: stays_open,
                            ..item
                        }
                    })
                    .collect(),
            )
            .with_page(),
        );
    }
    if unified {
        // CDXC:Sidebar 2026-10-31 DECISION: User (issue #359): Collapse All mustn't act on a hidden list while Unified is on. It folds the project groups you can see, so it is only offered while Group by Project is on, and the flat list has nothing to fold. The host says Expand All instead when every group is folded, because folding does not rebuild this menu (native_sidebar/fold_all.rs, whose button in the top row goes by this row).
        // While Group sessions by tags is on, the project headings sit inside the status groups and
        // neither of them folds (unified_sidebar/status_groups.rs), so there is nothing to collapse.
        if input.settings.unified_group_by_project && !input.settings.group_sessions_by_tags {
            more.push(intent(
                "Collapse All",
                COLLAPSE_ALL_ICON,
                UNIFIED_TOGGLE_GROUPS_ACTION,
            ));
        }
    } else if !lanes && !input.drawn_project_group_ids.is_empty() {
        let any_expanded = input
            .drawn_project_group_ids
            .iter()
            .any(|group_id| !ui.collapse.collapsed_groups.contains(group_id));
        let (label, icon) = crate::fold_all::fold_all_look(any_expanded);
        more.push(intent(label, icon, TOGGLE_PROJECTS_ACTION));
    }
    if input.host.new_space_offered && is_local {
        more.push(intent("New Space", "stack", NEW_SPACE_ACTION));
    }
    if !is_local && !lanes {
        more.push(intent("Edit Machine", "pencil", "editMachine"));
    }
    if !more.is_empty() {
        more.push(MenuItem::separator());
    }
    // CDXC:Sidebar 2026-11-27 DECISION:
    // User: "Add a "New" label above these so it's clear what they do". A "New" heading, in the
    // menu's own heading style, sits over what `new_session_menu` starts. Since 2026-12-25 these rows
    // are here only while the New session button, which has them in its own menu, is turned off.
    if !input.settings.show_new_session_button {
        more.push(MenuItem::heading("New"));
        more.extend(new_session_menu(input.settings));
        more.push(MenuItem::separator());
    }
    // CDXC:GxAir 2026-12-26 DECISION: User: "put switch to Gx Air in the hamburger menu in the
    // sidebar pls". Only while the Gx Air beta is on in Settings > Extensions.
    if input.host.gx_air_offered {
        more.push(MenuItem::row(
            "Switch to Bots mode",
            "switch-horizontal",
            MenuCommand::command(message::switch_gx_air(true)),
        ));
    }
    // Only in Classic, and only while the row at the sidebar's bottom is hidden: the host takes it
    // out until then (CDXC:Islands 2026-12-29 in native_sidebar/check_out_flow.rs).
    if input.host.flow_offered && !lanes {
        more.push(intent(
            CHECK_OUT_FLOW_LABEL,
            "islands",
            CHECK_OUT_FLOW_ACTION,
        ));
    }
    // CDXC:Sidebar 2026-11-11 DECISION: User (sidebar bottom page, Q2530 A and Q2531): the row of buttons under the usage meters goes away, and Commands, its lightning button, becomes a row of this menu, above Agents Hub, with its hotkey as the hint. Settings, the gear of that row, is already this menu's last row.
    more.push(intent("Commands", "bolt", COMMANDS_ACTION));
    more.push(intent("Agents Hub", "users-group", "agentsHub"));
    if crate::sidebar_rail::rail_item_ready("allAutomations") {
        more.push(MenuItem::row(
            "All Automations",
            "clock",
            MenuCommand::command(message::open_automations_page()),
        ));
    }
    if input.settings.gbots_enabled {
        more.push(gbots_row(GBOTS_PLACE_LABEL, "ghost", "all"));
    }
    // CDXC:RemotePairing 2026-11-14 DECISION: User, on the Easy Connect page (Q4 "Two items"):
    // separate Connect a Phone and Connect a Computer, here and on Settings > Devices. Connect a
    // Computer opens the Connect a computer window. Supersedes the 2026-11-11 single "Connect a
    // Device" row.
    more.push(intent("Connect a Phone", "devices", "remoteSetup"));
    more.push(intent(
        "Connect a Computer",
        "device-laptop",
        "connectComputer",
    ));
    // CDXC:ChatImport 2026-12-03 DECISION: User (import page Q6000 A): Import Chats... sits right
    // below Connect a Computer, grouping the rows that bring things into Ghostex, and
    // the old Tools > Import Sessions row leaves Tools so there is one place only.
    // User, 2026-12-27, of its New tag: "remove new from this".
    // It reads this computer's folders, so only the desktop app offers it (not a page in a browser).
    if input.host.app_lifecycle {
        more.push(intent("Import Chats...", "download", IMPORT_CHATS_ACTION));
    }
    if input.host.keep_awake_supported && !input.settings.hide_keep_awake_titlebar_control {
        let active = input.host.keep_awake_minutes;
        let mut children: Vec<MenuItem> = KEEP_AWAKE_OPTIONS
            .iter()
            .map(|(label, minutes)| {
                MenuItem::row(
                    label,
                    "coffee",
                    MenuCommand::command(message::start_keep_awake(*minutes)),
                )
                .with_checked(active == Some(*minutes))
            })
            .collect();
        if active.is_some() {
            children.push(MenuItem::row(
                "Don't Keep Awake",
                "moon",
                MenuCommand::command(message::stop_keep_awake()),
            ));
        }
        children.push(MenuItem::separator());
        children.push(intent("Power Settings", "settings", "powerSettings"));
        more.push(
            MenuItem::submenu(
                "Keep Awake",
                if active.is_some() { "coffee" } else { "moon" },
                children,
            )
            .with_beside(),
        );
    }
    more.push(MenuItem::separator());

    // CDXC:Sidebar 2026-11-12 DECISION: User: Ask Ghostex AI, Join Discord and Send Bug / Feedback leave the Help submenu and sit in the main menu itself, directly below Keep Awake, with a line above and below the three. Help held nothing else, so it is gone; this supersedes the three-submenu shape (Tools, Help, Ghostex) of the 2026-11-11 DECISION above and its Help rows. Ask Ghostex AI has no row here since 2026-12-27 (`more_menu_row_rail_key` below).
    // The separator after Keep Awake (or after Connect a Device while Keep Awake is off) is the line above; the one below follows the three.
    more.push(MenuItem::row(
        "Join Discord",
        "users-group",
        MenuCommand::command(message::open_external_url(DISCORD_URL)),
    ));
    // Opens the Send Bug / Feedback pop-up (apps/desktop/src/app/window/feedback_modal/).
    more.push(intent(
        "Send Bug / Feedback with AI",
        "message-circle",
        "feedback",
    ));
    more.push(MenuItem::separator());

    // The Tools submenu (Extensions, Dev servers, Resources) left for the rail's ⋯ menu on
    // 2026-12-19 (CDXC:Sidebar on `sidebar_rail::RAIL_MENU_GROUPS`).
    if input.host.app_lifecycle {
        // Updates and Ghostex: CDXC:Updates 2026-12-30 DECISION on `APP_LIFECYCLE_ACTIONS`.
        let mut updates = Vec::new();
        let mut app = Vec::new();
        for action in APP_LIFECYCLE_ACTIONS {
            // A line sets Restart and the two Quits apart from New Window and How Ghostex Works.
            if action.id == "restart" {
                app.push(MenuItem::separator());
            }
            let row = MenuItem::row(
                action.title,
                action.icon,
                MenuCommand::command(message::app_lifecycle(action.id)),
            );
            if action.in_updates_menu() {
                updates.push(row);
                continue;
            }
            // CDXC:ContextMenus 2026-12-06 DECISION:
            // User (Q615): Restart and the two Quits ask "Are you sure?" in their own row before they run, the same confirm-in-place as the other menu rows (crate::confirm_in_place); they acted at once before. The other rows still run on the first press.
            app.push(
                if matches!(action.id, "restart" | "quit" | "quitWithBackgroundServices") {
                    row.with_confirm()
                } else {
                    row
                },
            );
        }
        updates.push(MenuItem::separator());
        updates.push(intent(
            "Update Settings",
            "settings",
            UPDATE_SETTINGS_ACTION,
        ));
        more.push(MenuItem::submenu("Updates", "refresh", updates).with_beside());
        more.push(MenuItem::submenu("Ghostex", "ghostex", app).with_beside());
    }
    more.push(MenuItem::separator());
    more.push(intent("Settings", "settings", "settings"));
    more
}

/// The menu of the arrow beside New session: everything else the sidebar starts.
///
/// CDXC:Sidebar 2026-12-26 DECISION:
/// User, of the New session button: it should "have a dropdown next to it" with a row for getting a project by chatting. They picked "Everything you can start" for the rest (Terminal, Coordinator and Browser moved here from New in the ☰ menu) and asked to "put agent adds a project under a separator line as the last optino in this menu", then renamed that row: "AI Adds a Project" not "Agent Adds a Project".
pub fn new_session_menu(settings: &SidebarSettings) -> Vec<MenuItem> {
    let intent = |label: &str, icon: &str, action: &str| {
        MenuItem::row(label, icon, MenuCommand::sidebar_action(action))
    };
    let mut rows = vec![
        MenuItem::row(
            "Terminal",
            "terminal-2",
            MenuCommand::command(message::create_session()),
        )
        .with_hotkey("createSession"),
        intent("Coordinator", COORDINATOR_ICON, NEW_COORDINATOR_ACTION),
    ];
    if settings.gbots_enabled {
        rows.push(gbots_row("New GBot…", "ghost", "newGbot"));
    }
    if !settings.browser_view_tab_hidden {
        rows.push(
            MenuItem::row(
                "Browser",
                "world",
                MenuCommand::command(message::open_browser_chat()),
            )
            .with_hotkey("openBrowserPane"),
        );
    }
    rows.push(MenuItem::separator());
    rows.push(intent(
        "AI Adds a Project",
        "folder-plus",
        ASK_FOR_PROJECT_ACTION,
    ));
    rows
}

/// A row for one of the desktop's GBots commands (native_sidebar/gbots_rows.rs).
fn gbots_row(label: &str, icon: &str, op: &str) -> MenuItem {
    let command = MenuCommand::host(serde_json::json!({ "type": "gbots", "op": op }));
    MenuItem::row(label, icon, command)
}

/// The rail item (`sidebar_rail::RAIL_ITEMS` key) that opens what this More menu row opens, as the row's JSON (`menu_to_json`) has it; `None` for a row the rail can't reach.
///
/// CDXC:Sidebar 2026-11-27 DECISION:
/// User: "also i see a lot of duplicates between the dropdown in the sidebar and the rail pls remove from the sidebar menu". While the rail is on, the host leaves out every ☰ row the rail reaches, pinned or under its ⋯ (whatever the user pinned): Commands, Agents Hub, All Automations and Tools > Search by Prompt. Settings stays (the user kept it), as do the New rows, Sort & Filter, Collapse All, Connect a Phone and Connect a Computer (not rail items), Keep Awake, Join Discord, Send Bug / Feedback and the Ghostex submenu (Tools moved to the rail's ⋯ on 2026-12-19).
/// The menu has no Ask Ghostex AI row either: it opened the sample-question popup under the name of the sidebar's own Ghostex AI row, which always shows (that row left the rail on 2026-12-27; Ask Ghostex Help in Commands, and its `openGhostexHelp` hotkey, still open the popup).
/// SEE-ALSO: apps/desktop/src/app/native_sidebar/menus.rs `native_sidebar_more_menu_now` (where the rows leave), apps/desktop/src/app/sidebar_rail/host.rs `sidebar_rail_item_state` (whether the rail offers the item).
pub fn more_menu_row_rail_key(row: &serde_json::Value) -> Option<&'static str> {
    let command = &row["command"];
    if command["type"] == "sidebarAction" {
        return match command["action"].as_str()? {
            COMMANDS_ACTION => Some("commands"),
            "agentsHub" => Some("agentsHub"),
            _ => None,
        };
    }
    let message = &command["message"];
    match message["type"].as_str()? {
        "openAutomationsPage" => Some("allAutomations"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidebar_view::tags::TagCatalog;

    fn page(settings: &SidebarSettings, host: &MenuHost) -> (Vec<String>, Vec<String>) {
        let ui = SidebarUiState::default();
        let catalog = TagCatalog::default();
        let drawn = vec!["project:a".to_string()];
        let more = more_menu(&MoreMenuInput {
            ui: &ui,
            settings,
            catalog: &catalog,
            filter_catalog: &catalog,
            host,
            drawn_project_group_ids: &drawn,
            cloud_box_rows: false,
            computers: &[],
            lanes: false,
        });
        let top = more.iter().filter_map(|item| item.label.clone()).collect();
        let sort = more
            .iter()
            .find(|item| item.label.as_deref() == Some("Sort & Filter"))
            .and_then(|item| item.children.clone())
            .unwrap_or_default()
            .iter()
            .flat_map(|item| {
                let choices = item
                    .children
                    .iter()
                    .filter(|_| item.suffix.is_some())
                    .flatten();
                std::iter::once(item).chain(choices)
            })
            .filter_map(|item| item.label.clone())
            .collect();
        (top, sort)
    }

    #[test]
    fn the_project_sidebars_page_has_the_hide_switch_and_its_tags_in_a_submenu() {
        // The tag rows show while Session Tags is on (off by default since 2026-11-27).
        let settings = SidebarSettings {
            session_tags_enabled: true,
            ..SidebarSettings::default()
        };
        let (top, sort) = page(&settings, &MenuHost::default());
        assert!(top.iter().any(|label| label == "Collapse All"));
        assert_eq!(sort[0], "Switch to Unified View");
        assert_eq!(sort[1], "Show Hidden");
        assert_eq!(sort[2], "Group working sessions");
        assert_eq!(sort[3], "Hide empty projects");
        assert_eq!(sort[4], "Pinned order");
        assert_eq!(sort[5], "Manual");
        assert_eq!(sort[6], "Last updated");
        assert_eq!(sort[7], "Session order");
        assert_eq!(sort[8], "Manual");
        assert_eq!(sort[9], "Recent activity");
        assert_eq!(sort[10], "Alphabetical");
        assert_eq!(sort[11], "Created");
        // The tag rows are one submenu at the end (CDXC:Sidebar 2026-12-05 above).
        assert_eq!(sort[12], SHOW_ONLY_TAGGED_LABEL);
        assert_eq!(sort.len(), 13, "the tag rows are in the submenu: {sort:?}");
    }

    #[test]
    fn the_menu_offers_a_space_only_while_there_is_none() {
        let settings = SidebarSettings::default();
        let (without, _) = page(&settings, &MenuHost::default());
        assert!(!without.iter().any(|label| label == "New Space"));
        let host = MenuHost {
            new_space_offered: true,
            ..MenuHost::default()
        };
        let (with, _) = page(&settings, &host);
        assert!(with.iter().any(|label| label == "New Space"));
    }

    #[test]
    fn the_unified_page_only_offers_what_changes_its_list() {
        let settings = SidebarSettings {
            unified_sidebar: true,
            ..SidebarSettings::default()
        };
        let (top, sort) = page(&settings, &MenuHost::default());
        // No tags and no Group Working Sessions, whose list is hidden here.
        assert_eq!(
            sort,
            [
                "Switch to Project View",
                "Show Hidden",
                "Group by Project",
                "Group by tags",
                "Moving Section",
                "Pinned order",
                "Manual",
                "Last updated",
                "Session order",
                "Recent activity",
                "Alphabetical",
                "Created"
            ]
        );
        // Flat: nothing to fold, though the hidden Project list has a group.
        assert!(!top.iter().any(|label| label == "Collapse All"));
        assert!(!top.iter().any(|label| label == "Expand Previous"));
    }

    #[test]
    fn only_the_view_switch_closes_the_page() {
        let settings = SidebarSettings::default();
        let ui = SidebarUiState::default();
        let catalog = TagCatalog::default();
        let more = more_menu(&MoreMenuInput {
            ui: &ui,
            settings: &settings,
            catalog: &catalog,
            filter_catalog: &catalog,
            host: &MenuHost::default(),
            drawn_project_group_ids: &[],
            cloud_box_rows: false,
            computers: &[],
            lanes: false,
        });
        let rows = more
            .iter()
            .find(|item| item.label.as_deref() == Some("Sort & Filter"))
            .and_then(|item| item.children.clone())
            .unwrap();
        assert!(!rows[0].keep_open);
        assert!(rows
            .iter()
            .skip(1)
            .filter(|row| row.command.is_some())
            .all(|row| row.keep_open));
    }

    #[test]
    fn collapse_all_folds_the_unified_groups_while_they_are_on() {
        let settings = SidebarSettings {
            unified_sidebar: true,
            unified_group_by_project: true,
            ..SidebarSettings::default()
        };
        let (top, _) = page(&settings, &MenuHost::default());
        assert!(top.iter().any(|label| label == "Collapse All"));
    }
}

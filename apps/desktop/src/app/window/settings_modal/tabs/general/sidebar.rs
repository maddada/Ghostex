//! The Sidebar group of General: Sidebar, Spaces, Session Cards and Sidebar Tags.
use super::super::super::catalog::{SettingOption, module, settings_catalog};
use super::super::super::fields::{
    Chip, HoverStripKind, PageAction, RowSpec, SettingsPage as _, card_inset, chips_field,
    custom_note, hover_actions_field, hover_buttons_are_default, normalize_hover_buttons,
    reset_key, segmented_field, select_field, settings_note_row, settings_section, tag_list_field,
    toggle_field_with,
};
use super::super::super::page::PageBlock;
use super::super::super::store::SettingsStore;
use super::{GeneralCx, GeneralTab, save};
use gpui::{AnyElement, Context, Window};
use serde_json::{Map, Value, json};
use std::rc::Rc;

/// `SIDEBAR_SETTINGS_PRESETS` as `(id, label, settings)`.
fn presets() -> Vec<(String, String, Map<String, Value>)> {
    settings_catalog()
        .module_value(module::SETTINGS, "SIDEBAR_SETTINGS_PRESETS")
        .and_then(Value::as_array)
        .map(|presets| {
            presets
                .iter()
                .filter_map(|preset| {
                    Some((
                        preset.get("id")?.as_str()?.to_string(),
                        preset.get("label")?.as_str()?.to_string(),
                        preset.get("settings")?.as_object()?.clone(),
                    ))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// `getSidebarSettingsPresetId`: the preset whose every controlled key matches, if any.
fn active_preset(g: &GeneralCx) -> Option<String> {
    let keys =
        settings_catalog().string_list(module::SETTINGS, "SIDEBAR_SETTINGS_PRESET_KEYS", None);
    presets().into_iter().find_map(|(id, _, settings)| {
        keys.iter()
            .all(|key| {
                settings
                    .get(key)
                    .is_some_and(|value| *value == g.values.value(key))
            })
            .then_some(id)
    })
}

/// `updateSidebarSettingsPreset(presetId)`: the whole draft with the preset's keys applied.
fn apply_preset(page: &mut GeneralTab, preset_id: &str, cx: &mut Context<GeneralTab>) {
    let Some((_, _, preset)) = presets().into_iter().find(|(id, _, _)| id == preset_id) else {
        return;
    };
    let store = page.store.clone();
    store.update(cx, |store: &mut SettingsStore, cx| {
        let mut settings = store.settings().clone();
        for (key, value) in preset {
            settings.insert(key, value);
        }
        store.apply_settings(settings, "settings:bulk", cx);
    });
}

fn sidebar_section(
    page: &mut GeneralTab,
    g: &GeneralCx,
    window: &mut Window,
    cx: &mut Context<GeneralTab>,
) -> Option<PageBlock> {
    if !g.search.subsection_visible("sidebar", g.power_visible) {
        return None;
    }
    let s = "sidebar";
    let mut rows: Vec<AnyElement> = Vec::new();
    // CDXC:Settings 2026-06-12-07:10: Preset leads the Sidebar section.
    if g.visible(s, "sidebarSettingsPreset") {
        let active = active_preset(g);
        let options: Vec<SettingOption> = presets()
            .into_iter()
            .map(|(id, label, _)| SettingOption { label, value: id })
            .collect();
        let spec = RowSpec::new("Preset")
            .description("Apply a sidebar UI preset.")
            .modified(active.as_deref() != Some("recommended"));
        rows.push(segmented_field(
            &g.p,
            "sidebarSettingsPreset",
            spec,
            Some(Rc::new(
                |page: &mut GeneralTab, _window, cx: &mut Context<GeneralTab>| {
                    apply_preset(page, "recommended", cx)
                },
            )),
            &options,
            active.as_deref(),
            active.is_none().then(|| custom_note(&g.p)),
            |page: &mut GeneralTab, next, _window, cx| apply_preset(page, &next, cx),
            cx,
        ));
    }
    // The Project / Unified switch lives here only (CDXC:Sidebar 2026-10-30 on SIDEBAR_VIEW_OPTIONS).
    if g.visible(s, "sidebarView") {
        let spec = RowSpec::new("Sidebar")
            .description("Project sidebar lists each project with its sessions under it. Unified sidebar shows every session in one list, with the ones that need you on top. Both show every connected computer together unless Computers is set to A tab each.")
            .modified(g.values.is_modified("sidebarView"));
        rows.extend(page.segmented(
            g,
            s,
            "sidebarView",
            spec,
            Some(reset_key::<GeneralTab>("sidebarView")),
            g.options("SIDEBAR_VIEW_OPTIONS"),
            cx,
        ));
    }
    // Rail or Classic (CDXC:Sidebar 2026-11-20 on SIDEBAR_LAYOUT_OPTIONS).
    if g.visible(s, "sidebarLayout") {
        let spec = RowSpec::new("Sidebar layout")
            .description("Rail adds a narrow column of icons at the window's left edge for Search, Ghostex AI, Agents Hub, All Automations, Hermes, Claude and Grok Bot, with everything else under its ⋯ menu, where you pin, unpin and drag icons into your own order, Toggle sidebar at its top and the account usage switch at its foot. It stays when the sidebar is hidden. Classic is the sidebar without the rail, with Toggle sidebar, Search and the bell in its top row.")
            .modified(g.values.is_modified("sidebarLayout"));
        rows.extend(page.segmented(
            g,
            s,
            "sidebarLayout",
            spec,
            Some(reset_key::<GeneralTab>("sidebarLayout")),
            g.options("SIDEBAR_LAYOUT_OPTIONS"),
            cx,
        ));
    }
    // One list for every computer unless this is on (CDXC:RemoteMachines 2026-11-05 in gx-core
    // sidebar_view/merged.rs).
    rows.extend(page.bool_choice(
        g,
        s,
        "sidebarSeparateByMachine",
        "Computers",
        "One list (the default): every connected computer in one list, where a project on several computers is one entry with the sessions of all of them, and Spaces and project groups are shared by all of them. A tab each: one computer at a time, each with its own tab, project list and Spaces.",
        [("One list", false), ("A tab each", true)],
        false,
        cx,
    ));
    // CDXC:RemoteMachines 2026-11-09 DECISION in gx-core sidebar_view/merged.rs (on by default);
    // Separate by machine already keeps every copy apart.
    if !g.values.bool("sidebarSeparateByMachine") {
        rows.extend(page.toggle(
            g,
            s,
            "sidebarMergeRepositoryCopies",
            "Merge copies of the same repository",
            "Show two folders on this computer that are copies of the same repository (the same git remote, opened at the same folder inside it) as one project, with the sessions of both. Turn off to give each folder its own project with only its own sessions. Copies on different computers are one project either way. The phone follows this.",
            false,
            cx,
        ));
    }
    // The Unified sidebar's own Working section switch, under the switch that selects it (CDXC:Sidebar
    // 2026-10-30 in gx-core unified_sidebar/build.rs `unified_shelf`).
    if g.values.string("sidebarView") == "unified" {
        let grouping = g.values.bool("groupSessionsByTags");
        // Turning grouping on also stores the Session Tags list with its status entries, ahead of
        // the switch in one patch, as the Sort & Filter row does (gx-core
        // `group_sessions_by_tags_list`, which leaves a list never changed here to sync).
        if g.visible(s, "groupSessionsByTags") {
            rows.push(toggle_field_with(
                &g.p,
                "groupSessionsByTags",
                g.spec(
                    "groupSessionsByTags",
                    "Group sessions by tags",
                    "Group Unified by the Session Tags order. Change the order in Session Tags.",
                )
                .dependent(),
                grouping,
                Some(reset_key::<GeneralTab>("groupSessionsByTags")),
                |page: &mut GeneralTab, checked, _window, cx| {
                    let store = page.settings_store().clone();
                    let saved = store.read(cx).settings().clone();
                    let mut patch = Map::new();
                    patch.extend(ghostex_gx_core::group_sessions_by_tags_list(
                        checked, &saved,
                    ));
                    patch.insert("groupSessionsByTags".to_string(), json!(checked));
                    store.update(cx, |store, cx| {
                        store.apply_patch(patch, "settings:control", cx)
                    });
                },
                cx,
            ));
        }
        rows.extend(page.toggle(
            g,
            s,
            "unifiedGroupByProject",
            "Group by project",
            "Put every machine's sessions of one repository under one header, with its Moving, Snoozed and Parked sections inside it. Drag the headers to arrange them. Drafts stay above the groups. While Group sessions by tags is on, each group lists its sessions under their projects' headings instead, and Pinned, Snoozed and Parked stay above and below the groups. Also in the sidebar's Sort & Filter menu. Shown while the Unified sidebar is selected.",
            false,
            cx,
        ));
        rows.extend(page.toggle(
            g,
            s,
            "unifiedWorkingSection",
            "Group busy sessions in a Moving section",
            "In the Unified sidebar, move sessions whose agent is currently working (or running background tasks) into a collapsible Moving section at the bottom, so the top stays focused on sessions that need you. They jump back up when done or waiting for you. Shown while the Unified sidebar is selected.",
            true,
            cx,
        ));
        // CDXC:Sidebar 2026-11-14 DECISION: User (the approved Settings screen): while grouping is on, a visible line under the Working section says that section is not shown and its setting is kept. It is a note row, not a row subtitle (CDXC:Settings 2026-09-09 in fields/row.rs keeps rows without subtitles).
        if grouping && g.visible(s, "unifiedWorkingSection") {
            rows.push(settings_note_row(
                &g.p,
                "The Moving section is not shown while grouping is on. Its setting is kept.",
            ));
        }
        // CDXC:Sidebar 2026-11-17 DECISION in gx-core unified_sidebar/build.rs
        // `unified_session_cmp` (Recent activity by default; the phone follows it).
        rows.extend(page.select(
            g,
            s,
            "unifiedSessionOrder",
            "Session order",
            "Order sessions by recent activity (a session moves to the top when you send it a message and when it finishes or needs you), alphabetically by title, or by when each was created, newest first. Alphabetical and Created never move a session when it works or finishes; turn off the Moving section too for a list that never moves. Pinned sessions follow Pinned order. Also in the sidebar's Sort & Filter menu.",
            g.options("UNIFIED_SESSION_ORDER_OPTIONS"),
            Some(256.0),
            false,
            window,
            cx,
        ));
    }
    // CDXC:Settings 2026-10-29 DECISION (wording Q23): Sidebar visibility memory, a select of Same in
    // every view / Remembered per view, is the switch Remember sidebar per view; the key keeps its
    // two values.
    if g.visible(s, "sidebarVisibilityMemory") {
        let per_view = g.values.string("sidebarVisibilityMemory") == "perView";
        rows.push(toggle_field_with(
            &g.p,
            "sidebarVisibilityMemory",
            g.spec(
                "sidebarVisibilityMemory",
                "Remember sidebar per view",
                "Off: hiding the sidebar hides it everywhere. On: Agents and the wide views (Browser, VS Code, Files and other side views) each keep their own open or hidden sidebar; the Commands pane follows the same split.",
            ),
            per_view,
            Some(reset_key::<GeneralTab>("sidebarVisibilityMemory")),
            |page: &mut GeneralTab, checked, _window, cx| {
                save(
                    page,
                    "sidebarVisibilityMemory",
                    json!(if checked { "perView" } else { "shared" }),
                    cx,
                )
            },
            cx,
        ));
    }
    // CDXC:Settings 2026-10-29 DECISION (cleanup Q13): the six card-detail switches are one Card
    // details row of chips; each chip still writes its own key, so presets keep working. Q18: the
    // Show Menu Bar Session Indicators row is gone with its setting.
    // Wording Q28: Show untracked lines without tracked changes moved here from Files & Links > Editor.
    const CARD_DETAILS: [(&str, &str, bool); 7] = [
        ("showProjectIcons", "Project icons", false),
        ("hideSessionAgentIconUntilHover", "Agent icon", true),
        ("hideBrowserFaviconUntilHover", "Browser favicon", true),
        ("hideLastActiveTimeOnSessionCards", "Last active time", true),
        ("hideProjectHeaderDiffStats", "Project git stats", true),
        (
            "showProjectEditorDiffFileCount",
            "Changed-file count",
            false,
        ),
        (
            "showUntrackedProjectDiffWhenNoTrackedChanges",
            "Untracked lines",
            false,
        ),
    ];
    // CDXC:Settings 2026-11-27: Untracked lines is a Power User Flag, so its chip shows in the
    // page's Power User Flags and the other six stay here (`GeneralCx::chip_visible`).
    if CARD_DETAILS.iter().any(|(key, _, _)| g.visible(s, key)) {
        let chips: Vec<Chip> = CARD_DETAILS
            .iter()
            .filter(|(key, _, _)| g.chip_visible(s, key))
            .map(|(key, label, inverted)| Chip {
                id: key,
                label,
                on: g.values.bool(key) != *inverted,
            })
            .collect();
        let spec = g
            .spec(
                "showProjectIcons",
                "Card details",
                "What session and project cards show: project icons, the agent icon and the browser favicon (shown on hover when off), the last active time, the project's git stats, its changed-file count, and untracked lines in the git stats when the tracked diff is +0 -0.",
            )
            .modified(CARD_DETAILS.iter().any(|(key, _, _)| g.values.is_modified(key)));
        let reset: PageAction<GeneralTab> = Rc::new(|page: &mut GeneralTab, _window, cx| {
            let store = page.store.clone();
            store.update(cx, |store, cx| {
                for (key, _, _) in CARD_DETAILS {
                    store.reset_setting(key, cx);
                }
            });
        });
        rows.push(chips_field(
            &g.p,
            g.pass_id("sidebarCardDetails", "sidebarCardDetailsFlags"),
            spec,
            Some(reset),
            chips,
            |page: &mut GeneralTab, key, on, _window, cx| {
                let inverted = CARD_DETAILS
                    .iter()
                    .any(|(candidate, _, inverted)| *candidate == key && *inverted);
                save(page, key, json!(on != inverted), cx)
            },
            cx,
        ));
    }
    rows.extend(page.toggle(
        g,
        s,
        "highlightPendingQuestions",
        "Highlight unanswered questions",
        "Give sessions with a detected unanswered question a soft pink background, including while the agent keeps working. Currently supports Codex asynchronous questions.",
        false,
        cx,
    ));
    // Sidebar width on double-click, Animations and Close side panel with its last tab are on Size &
    // Zoom and Window & Layout since CDXC:Settings 2026-11-19 (the settings catalog's general/theme.rs).
    // CDXC:Settings 2026-10-29 DECISION (cleanup Q14): the old tab strip's Hide New Terminal and
    // Hide New Browser Tab rows are gone with it.
    // The sidebar's Sort & Filter menu writes the same setting (CDXC:Sidebar 2026-10-05 in gx-core
    // sidebar_view/ordering.rs `is_grouped_working`).
    rows.extend(page.toggle(
        g,
        s,
        "groupWorkingSessions",
        "Group working sessions",
        "Move sessions into a collapsed Working section under their project while their agent works; they return to Sessions when it stops or needs you. Also in the sidebar's Sort & Filter menu.",
        false,
        cx,
    ));
    // The Project sidebar's own; the Unified sidebar lists sessions, so it has no empty projects.
    if g.values.string("sidebarView") != "unified" {
        rows.extend(page.toggle(
            g,
            s,
            "sidebarHideProjectsWithoutSessions",
            "Hide projects without sessions",
            "Leave projects with no sessions out of the Project sidebar, whatever state a session is in; the open project always stays, and a Show all projects row at the end of the list brings them back. Also in the sidebar's Sort & Filter menu.",
            false,
            cx,
        ));
        // CDXC:Sidebar 2026-12-03 SEE-ALSO: gx-core sidebar_view/ordering.rs (Recent activity by
        // default); the Unified sidebar's own row is `unifiedSessionOrder`.
        rows.extend(page.select(
            g,
            s,
            "projectSessionOrder",
            "Session order",
            "Order the Working and Sessions sections by recent activity (a session moves up when it needs you, starts working or you send it a message), alphabetically by title, or by when each was created, newest first. Alphabetical and Created never move a session when it works, finishes or you open it. Manual never moves one on its own either: drag sessions to arrange them, and a new session appears at the top. With Group working sessions on, a session still moves between Working and Sessions when it starts or stops working; the order within each section stays fixed. Pinned, Drafts, Parked and Snoozed sessions keep their own order. Applies to the phone too. Also in the sidebar's Sort & Filter menu.",
            g.options("PROJECT_SESSION_ORDER_OPTIONS"),
            Some(256.0),
            false,
            window,
            cx,
        ));
        // CDXC:Worktrees 2026-11-06 DECISION in gx-core sidebar_view/worktree_fold.rs (an
        // advanced row, on by default); the Unified sidebar groups worktrees by repository itself.
        rows.extend(page.bool_choice(
            g,
            s,
            "worktreeSessionsInProject",
            "Worktree sessions",
            "In their repository: a session started in a worktree is listed under its repository's project, with the worktree's branch on its row; the session still works in the worktree's folder. Own project: each worktree shows as its own project under its repository.",
            [("In their repository", true), ("Own project", false)],
            false,
            cx,
        ));
        // CDXC:RemoteMachines 2026-11-15 DECISION in gx-core sidebar_view/merged.rs (an advanced
        // row, off by default); Separate by machine gives each computer its own tab instead.
        if !g.values.bool("sidebarSeparateByMachine") {
            rows.extend(page.toggle(
                g,
                s,
                "sidebarHideDisconnectedMachines",
                "Hide sessions and projects from computers that aren't connected",
                "Leave a computer that isn't connected out of the Project sidebar: its sessions leave every project, and a project only it has is hidden. They come back when it reconnects. Off: its last sessions stay, faded. The Unified sidebar always leaves it out. The phone follows this.",
                false,
                cx,
            ));
        }
    }
    // CDXC:RemoteMachines 2026-11-22 DECISION in native_sidebar/computer_mark.rs: on by default,
    // beside Mark the computer you're on; applies to project headers, session rows, coordinators
    // and Unified cards.
    rows.extend(page.toggle(
        g,
        s,
        "hideComputerIconUntilHover",
        "Show computer icons only on hover",
        "Hide each computer's icon on sidebar project and session rows until you point at the row. Turn off to always show computer icons on rows while more than one computer is connected.",
        false,
        cx,
    ));
    // CDXC:RemoteMachines 2026-11-20 DECISION in native_sidebar/computer_mark.rs: on by default,
    // with the other computer rows; both sidebars draw the dot.
    rows.extend(page.toggle(
        g,
        s,
        "markComputerYouAreOn",
        "Mark the computer you're on",
        "Show a small faint dot under the icon of the computer you're on, like the macOS Dock's, wherever computer icons show (the sidebar's computer tiles, session rows and project headers, the chat's where pill, Session details and Settings > Remote), while another computer is connected. Turn off to show none.",
        false,
        cx,
    ));
    // CDXC:Sidebar 2026-11-07 DECISION in gx-core sidebar_view/inputs.rs (an advanced row, Manual by
    // default); both sidebars and the phone follow it.
    rows.extend(page.select(
        g,
        s,
        "pinnedSessionOrder",
        "Pinned order",
        "Keep pinned sessions in the order you drag them into, or put the pinned session that came back to you last (started, sent a message, or finished a turn) first. With Most recently updated, pinned sessions can't be dragged to rearrange them. Also in the sidebar's Sort & Filter menu.",
        g.options("PINNED_SESSION_ORDER_OPTIONS"),
        Some(256.0),
        false,
        window,
        cx,
    ));
    rows.extend(page.toggle(
        g,
        s,
        "createSessionOnSidebarDoubleClick",
        "Double-click empty sidebar space to create a session",
        "Create a session from empty sidebar space.",
        false,
        cx,
    ));
    // CDXC:Sessions 2026-10-09 DECISION: the New-session cleanup is an Advanced setting, off by default, that only runs for Chat; gxserver enforces the Chat condition. It sits here, not on Chat, since CDXC:Settings 2026-11-11 (model.rs `RailTier`, Q2511): it closes sessions in the sidebar's list.
    // CDXC:Settings 2026-11-14 DECISION (AGENTS.md; Q3110, user: "fix all these too but make sure ux makes sense after fix"): the cleanup only runs for an agent that opens in Chat (server/src/empty_session_cleanup.rs `cleanup_applies`), so the row shows only while some agent does: the app-wide default is Chat, or an agent is set to Chat on its own.
    let some_agent_opens_in_chat = g.values.string("preferredAgentInterface") != "terminal"
        || g.values
            .value("preferredAgentInterfaceOverrides")
            .as_object()
            .is_some_and(|overrides| overrides.values().any(|view| view == "chat"));
    if some_agent_opens_in_chat {
        rows.extend(page.toggle(g, s, "closeEmptySessionsOnNew", "Close empty sessions when starting a new one", "When you start a new session, close this project's other sessions that have nothing typed, drafted or queued. Only applies when Chat is the default view for that agent; with Terminal it never runs.", false, cx));
    }
    let parking_on = g.values.bool("enableSessionParking");
    rows.extend(page.toggle(g, s, "enableSessionParking", "Enable session parking", "Add Park to session menus and move parked sessions into a collapsible section at the bottom of the sidebar.", false, cx));
    if g.values.bool("enableSessionParking") {
        rows.extend(page.toggle(
            g,
            s,
            "sleepSessionWhenParking",
            "Sleep session when parking",
            "Sleep a session through its normal lifecycle immediately after it is parked.",
            true,
            cx,
        ));
        // CDXC:Sessions 2026-12-03 DECISION in server/src/server/session_auto_park.rs (Q5429, tidy idle
        // chats; two rows under parking, options page Q5883, user's pick: "two rows"; on at 7 days, Q5884, "on, 7 days").
        rows.extend(page.select(
            g,
            s,
            "autoParkIdleSessions",
            "Park idle sessions after",
            "Move a session to Parked when nothing has happened in it for this long. Never a session that is working or waiting for you, pinned, snoozed, or a coordinator's.",
            g.options("AUTO_PARK_IDLE_OPTIONS"),
            Some(160.0),
            true,
            window,
            cx,
        ));
        rows.extend(page.toggle(
            g,
            s,
            "autoParkWhenPullRequestMerges",
            "Park a session when its pull request merges",
            "Move a session to Parked when the pull request shown on its row is merged.",
            true,
            cx,
        ));
    }
    // CDXC:Settings 2026-11-14 DECISION (AGENTS.md; Q3110, user: "fix all these too but make sure ux makes sense after fix"; supersedes the 2026-09-12 decision that kept it under parking, ↳ and all, while parking was off): the tag menu serves Park and Snooze, and Snooze works with parking off (packages/gx-core/src/sidebar_menu/session.rs). So the parking half hides with parking: while it is on the row is "↳ Ask for a tag when parking or snoozing" under it; while it is off the row is a plain "Ask for a tag when snoozing", the only thing it still does.
    if parking_on {
        rows.extend(page.toggle(
            g,
            s,
            "showTagMenuWhenParking",
            "Ask for a tag when parking or snoozing",
            "Open the Tag as menu when a session is parked or snoozed so it can be tagged right away.",
            true,
            cx,
        ));
    } else {
        rows.extend(page.toggle(
            g,
            s,
            "showTagMenuWhenParking",
            "Ask for a tag when snoozing",
            "Open the Tag as menu when a session is snoozed so it can be tagged right away.",
            false,
            cx,
        ));
    }
    if g.values.bool("enableSessionParking") {
        rows.extend(page.toggle(g, s, "unparkAfterSendingMessage", "Unpark after sending a message", "Move a parked session out of the Parked section when you send it a message from chat or its terminal.", true, cx));
    }
    if g.visible(s, "renameSessionOnDoubleClick") {
        let label = settings_catalog().text(
            module::SETTINGS_TYPES,
            "RENAME_SESSION_ON_DOUBLE_CLICK_SETTING_LABEL",
        );
        let subtitle = settings_catalog().text(
            module::SETTINGS_TYPES,
            "RENAME_SESSION_ON_DOUBLE_CLICK_SETTING_SUBTITLE",
        );
        let spec = g
            .spec(
                "renameSessionOnDoubleClick",
                &label,
                "Rename sessions directly from their cards.",
            )
            .subtitle(subtitle);
        rows.push(toggle_field_with(
            &g.p,
            "renameSessionOnDoubleClick",
            spec,
            g.values.bool("renameSessionOnDoubleClick"),
            Some(reset_key::<GeneralTab>("renameSessionOnDoubleClick")),
            |page: &mut GeneralTab, checked, _window, cx| {
                save(page, "renameSessionOnDoubleClick", json!(checked), cx)
            },
            cx,
        ));
    }
    settings_section(
        &g.p,
        g.section_title("sidebar", "Sidebar"),
        None,
        None,
        rows,
    )
    .map(|section| PageBlock::section("sidebar", section))
}

/// The Spaces section: its switch, then the two Space rows while it is on (CDXC:Spaces 2026-11-10
/// DECISION in packages/settings-catalog/src/spaces.rs).
fn spaces_section(
    page: &mut GeneralTab,
    g: &GeneralCx,
    window: &mut Window,
    cx: &mut Context<GeneralTab>,
) -> Option<PageBlock> {
    if !g.search.subsection_visible("spaces", g.power_visible) {
        return None;
    }
    let s = "spaces";
    let mut rows: Vec<AnyElement> = Vec::new();
    rows.extend(page.toggle(
        g,
        s,
        ghostex_settings_catalog::spaces::SWITCH_KEY,
        "Spaces",
        "Group projects into Spaces and switch between them from a row of icons at the top of the sidebar, or by swiping. On by default; your saved Spaces are kept while it is off.",
        false,
        cx,
    ));
    // CDXC:Settings 2026-09-11 DECISION: dependent rows are hidden, not disabled, while their parent is off.
    if ghostex_settings_catalog::spaces::enabled_with(|key| Some(g.values.bool(key))) {
        rows.extend(page.toggle(
            g,
            s,
            ghostex_settings_catalog::spaces::ACTIVE_PROJECTS_KEY,
            "Show the Active projects star in the Spaces bar",
            "Add a star tab at the start of the Spaces bar that pulls together every project you are currently working on across all Spaces (any project with a busy or waiting session, or used in the last 8 hours), so you can switch between them without changing Spaces. Right-click the star to hide it.",
            true,
            cx,
        ));
        rows.extend(page.toggle(
            g,
            s,
            ghostex_settings_catalog::spaces::TINT_KEY,
            "Tint the app with the Space's colour",
            "Give the sidebar, the top of the window and the selected rows a soft wash of the selected Space's colour, so you can see at a glance which Space you are in. Text keeps its colour.",
            true,
            cx,
        ));
        rows.extend(page.select(
            g,
            s,
            "sidebarSpaceSwitchBehavior",
            "When switching to a Space",
            "Reopen the session you last had open in a Space when you switch to it, in the view its project was in. If that session is closed, the one before it is used; a Space with nothing remembered opens its first project.",
            g.options("SIDEBAR_SPACE_SWITCH_BEHAVIOR_OPTIONS"),
            Some(256.0),
            true,
            window,
            cx,
        ));
        rows.extend(page.toggle(
            g,
            s,
            "sidebarSpaceFollowActiveSession",
            "Switch Space when opening a session from another Space",
            "Switch the selected Space to the one that owns a session you open from outside it, such as through Back/Forward, a notification, or the Sessions search.",
            true,
            cx,
        ));
    }
    settings_section(&g.p, g.section_title("spaces", "Spaces"), None, None, rows)
        .map(|section| PageBlock::section("spaces", section))
}

fn session_cards_section(
    page: &mut GeneralTab,
    g: &GeneralCx,
    window: &mut Window,
    cx: &mut Context<GeneralTab>,
) -> Option<PageBlock> {
    if !g.search.subsection_visible("sessionCards", g.power_visible) {
        return None;
    }
    let s = "sessionCards";
    let mut rows: Vec<AnyElement> = Vec::new();
    // CDXC:Sidebar 2026-10-31 DECISION: User (Q846): "we show the strip related to the currently active sidebar in the settings. and we have a button that allows copying from the other view (just icon button pls with tooltip)".
    let unified = g.values.string("sidebarView") == "unified";
    let strip = if unified {
        HoverStripKind::Unified
    } else {
        HoverStripKind::Project
    };
    if g.visible(s, strip.key()) {
        let value = g.values.value(strip.key());
        let items = normalize_hover_buttons(&value);
        let spec = g
            .spec(
                strip.key(),
                "Session hover buttons (click to toggle, drag to reorder)",
                strip.description(),
            )
            .modified(!hover_buttons_are_default(&items, strip));
        let other = g.values.value(strip.other().key());
        rows.push(hover_actions_field(
            page,
            &g.p,
            spec,
            Some(reset_key::<GeneralTab>(strip.key())),
            &value,
            strip,
            &other,
            cx,
        ));
    }
    rows.extend(page.select(
        g,
        s,
        "sidebarSessionLinks",
        "Session links in the sidebar",
        "How a session card shows the pull requests, issues and Linear tickets it is linked to. Always: a line of them under every card that has any. Selected session: that line only under the session you have open. Badge: a small count on the card, coloured by the most pressing one, grey once all are merged or closed. Open work only: a line of the ones still open, none once they are all merged or closed. Hovering a card with links shows them all in a card beside the sidebar, except with Off, which shows nothing.",
        g.options("SIDEBAR_SESSION_LINKS_OPTIONS"),
        None,
        false,
        window,
        cx,
    ));
    rows.extend(page.toggle(
        g,
        s,
        "titleSessionsByBranch",
        "Title sessions by their branch",
        "Name a session after the branch it works on, without your name and the ticket number (yahia/spx-1245-copy-link shows as copy-link), until you rename it yourself. Sessions on main keep their own title.",
        false,
        cx,
    ));
    rows.extend(page.toggle(
        g,
        s,
        "offerCleanupWhenPrMerges",
        "Offer Clean up when a PR merges",
        "When a session's pull request is merged, its card asks once whether to clean up (remove the session's worktree and park the session; a worktree with uncommitted changes is kept) or keep it.",
        false,
        cx,
    ));
    rows.extend(page.toggle(
        g,
        s,
        "cleanUpMergedThreads",
        "Clean up merged threads by themselves",
        "A coordinator's thread whose pull request is merged has its worktree removed and goes to sleep by itself, but only when the worktree has no uncommitted or unpushed changes and the thread neither works nor waits on you. The coordinator's Links pop-out (hover the coordinator; Links sheet on the phone) lists which ones were cleaned up, with Undo; the rest wait under Merged worktrees for Clean up or Keep.",
        false,
        cx,
    ));
    rows.extend(page.toggle(
        g,
        s,
        "showSessionCardHoverButtonsInContextMenu",
        "Hover buttons also in context menu",
        "Also list the enabled hover buttons in the session right-click menu, in their usual place in the menu. Close is never listed while it is on the card. Turn off to leave every button out of the menu once it is on the card.",
        false,
        cx,
    ));
    // CDXC:Coordinators 2026-11-15 DECISION (issue #618, Q3275): coordinators stand apart without
    // bold; bold is opt-in. The phone has it under Settings > Advanced > Sessions list; the computer
    // has no Sessions list section, so it sits with the other session-card looks here.
    rows.extend(page.toggle(
        g,
        s,
        "sessionsBoldCoordinatorTitle",
        "Bold coordinator title",
        "Draw each coordinator's title in bold in the sidebar. Off, a coordinator stands apart from its threads by its crown, its brighter title and its threads' dimmer titles.",
        false,
        cx,
    ));
    // CDXC:Settings 2026-10-29 DECISION (cleanup Q13): Session tooltips and Tooltip Delay are one
    // select: Off, or the delay before the tooltip shows.
    if g.any_visible(s, &["showSidebarSessionTooltips", "sidebarTooltipDelayMs"])
        || (g.search.is_searching() && g.visible("sidebar", "sidebarTooltipDelayMs"))
    {
        let delay = g.values.f64("sidebarTooltipDelayMs").round().max(0.0) as i64;
        let mut options: Vec<SettingOption> = [
            ("Off", "off"),
            ("Instant", "0"),
            ("After 300 ms", "300"),
            ("After 600 ms", "600"),
            ("After 1 second", "1000"),
            ("After 2 seconds", "2000"),
        ]
        .into_iter()
        .map(|(label, value)| SettingOption {
            label: label.to_string(),
            value: value.to_string(),
        })
        .collect();
        if !options
            .iter()
            .any(|option| option.value == delay.to_string())
        {
            options.insert(
                2,
                SettingOption {
                    label: format!("After {delay} ms"),
                    value: delay.to_string(),
                },
            );
        }
        let value = if g.values.bool("showSidebarSessionTooltips") {
            delay.to_string()
        } else {
            "off".to_string()
        };
        let spec = g
            .spec(
                "showSidebarSessionTooltips",
                "Session tooltips",
                "Show a tooltip with the full session name when you hover a session in the sidebar, after this delay. Off shows none; the other sidebar tooltips stay and wait the same delay.",
            )
            .modified(
                g.values.is_modified("showSidebarSessionTooltips")
                    || g.values.is_modified("sidebarTooltipDelayMs"),
            );
        let reset: PageAction<GeneralTab> = Rc::new(|page: &mut GeneralTab, _window, cx| {
            let store = page.store.clone();
            store.update(cx, |store, cx| {
                store.reset_setting("showSidebarSessionTooltips", cx);
                store.reset_setting("sidebarTooltipDelayMs", cx);
            });
        });
        rows.push(select_field(
            page,
            &g.p,
            "showSidebarSessionTooltips",
            spec,
            Some(reset),
            &options,
            &value,
            None,
            |page: &mut GeneralTab, next, _window, cx| {
                let mut patch = Map::new();
                if next == "off" {
                    patch.insert("showSidebarSessionTooltips".to_string(), json!(false));
                } else if let Ok(delay) = next.parse::<i64>() {
                    patch.insert("showSidebarSessionTooltips".to_string(), json!(true));
                    patch.insert("sidebarTooltipDelayMs".to_string(), json!(delay));
                }
                let store = page.store.clone();
                store.update(cx, |store, cx| {
                    store.apply_patch(patch, "settings:control", cx)
                });
            },
            window,
            cx,
        ));
    }
    settings_section(
        &g.p,
        g.section_title("sessionCards", "Session Cards"),
        None,
        None,
        rows,
    )
    .map(|section| PageBlock::section("sessionCards", section))
}

fn sidebar_tags_section(
    page: &mut GeneralTab,
    g: &GeneralCx,
    window: &mut Window,
    cx: &mut Context<GeneralTab>,
) -> Option<PageBlock> {
    if !g.search.subsection_visible("sidebarTags", g.power_visible) {
        return None;
    }
    let mut rows: Vec<AnyElement> = Vec::new();
    if g.visible("sidebarTags", "sidebarSessionTagListItems") {
        let value = g.values.value("sidebarSessionTagListItems");
        let grouping =
            g.values.string("sidebarView") == "unified" && g.values.bool("groupSessionsByTags");
        // The approved Session Tags screen explains the handle, and while grouping is on the status
        // entries, in visible lines above the list (note rows, as under the Working section).
        rows.push(settings_note_row(
            &g.p,
            "Drag a handle to reorder, or tap it for Move Up and Move Down.",
        ));
        if grouping {
            rows.push(settings_note_row(
                &g.p,
                "Status follows the agent. These entries are never offered in Tag As. The first enabled entry that applies sets the group.",
            ));
        }
        rows.push(card_inset(tag_list_field(
            page,
            &g.p,
            "Reorder, hide, or disable sidebar tag filters and separators.",
            &value,
            g.create_tag,
            grouping,
            reset_key::<GeneralTab>("sidebarSessionTagListItems"),
            window,
            cx,
        )));
    }
    settings_section(
        &g.p,
        g.section_title("sidebarTags", "Session Tags"),
        None,
        None,
        rows,
    )
    .map(|section| PageBlock::section("sidebarTags", section))
}

pub(super) fn sections(
    page: &mut GeneralTab,
    g: &GeneralCx,
    window: &mut Window,
    cx: &mut Context<GeneralTab>,
) -> Vec<PageBlock> {
    [
        sidebar_section(page, g, window, cx),
        spaces_section(page, g, window, cx),
        session_cards_section(page, g, window, cx),
        sidebar_tags_section(page, g, window, cx),
        // CDXC:Settings 2026-10-29 (model.rs): Sleeping Sessions left the Advanced group for this page.
        super::system::sleeping_sessions_section(page, g, cx),
    ]
    .into_iter()
    .flatten()
    .collect()
}

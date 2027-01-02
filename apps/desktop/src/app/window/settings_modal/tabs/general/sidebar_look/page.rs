//! Settings > Sidebar: a preview of the sidebar on the left and every setting that changes how it
//! looks on the right. Each row saves at once, like the rest of Settings, and the preview moves
//! with it (`motion.rs`): what a change brings in grows in with a highlight, what it takes away is
//! outlined, then folds out, and the line under the preview names it. Pointing at a row outlines
//! the parts of the preview it changes. Rows that are Power User Flags or Advanced fold at the
//! bottom of the page as on every page, and the preview still shows them.
//!
//! CDXC:Settings 2026-12-07 DECISION:
//! User (#1353): "i want to have a page like the experience once called \"Sidebar\" which lets the user just customize how their sidebar looks with example thread shown and transitions between enabling/disabling something it should have all the settings shown there in the preview on the left and should be very clear when something disabled/enabled like we did for experience page". The preview is on the left, the rows on the right; the coordinator chose desktop only, no phone part.
use super::super::super::super::super::native_modal_kit::*;
use super::super::super::super::catalog::{SettingOption, module, settings_catalog};
use super::super::super::super::fields::{
    Chip, PageAction, RowSpec, SettingsPage as _, chips_field, reset_key, segmented_field,
    select_field, settings_note_row, settings_section, toggle_field_with,
};
use super::super::super::super::page::{PageBlock, PinnedPreview, preview_with_caption};
use super::super::super::super::palette::SettingsPalette;
use super::super::super::super::store::SettingsStore;
use super::super::{GeneralCx, GeneralTab, save};
use super::motion::{Layout, Part};
use super::preview::{FULL_HEIGHT, PreviewState, WIDTH, preview};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::h_flex;
use serde_json::{Map, Value, json};
use std::rc::Rc;

const SECTION: &str = "sidebarLook";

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

/// A row that outlines its parts in the preview while the pointer is on it.
fn lit_row(key: &'static str, row: AnyElement, cx: &mut Context<GeneralTab>) -> AnyElement {
    div()
        .id(SharedString::from(format!("sidebar-look-row-{key}")))
        .w_full()
        .on_hover(
            cx.listener(move |page: &mut GeneralTab, hovered: &bool, _, cx| {
                if *hovered {
                    page.sidebar_look.lit = Some(key);
                    cx.notify();
                } else if page.sidebar_look.lit == Some(key) {
                    page.sidebar_look.lit = None;
                    cx.notify();
                }
            }),
        )
        .child(row)
        .into_any_element()
}

/// The page's rows that belong to this pass (the page body, or one of the folds at its bottom).
fn rows(
    page: &mut GeneralTab,
    g: &GeneralCx,
    window: &mut Window,
    cx: &mut Context<GeneralTab>,
) -> Vec<AnyElement> {
    let s = SECTION;
    let mut rows: Vec<(&'static str, AnyElement)> = Vec::new();
    // CDXC:Settings 2026-06-12-07:10: Preset leads the sidebar's look.
    if g.visible(s, "sidebarSettingsPreset") {
        let active = active_preset(g);
        let options: Vec<SettingOption> = presets()
            .into_iter()
            .map(|(id, label, _)| SettingOption { label, value: id })
            .collect();
        let spec = RowSpec::new("Preset")
            .description(
                "Apply a sidebar UI preset. None is picked while your settings match no preset.",
            )
            .modified(active.as_deref() != Some("recommended"));
        rows.push((
            "sidebarSettingsPreset",
            segmented_field(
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
                // The control fills this page's narrower column, so no Custom note beside it.
                None,
                |page: &mut GeneralTab, next, _window, cx| apply_preset(page, &next, cx),
                cx,
            ),
        ));
    }
    layout_rows(page, g, window, cx, &mut rows);
    // CDXC:Projects 2026-12-30 DECISION in native_sidebar/header_click.rs.
    if let Some(row) = page.toggle(
        g,
        s,
        "sidebarProjectClickOpens",
        "Click a project to open it",
        "The first click brings back its chats as you left them, a second one folds or unfolds it. The arrow folds right away. Off: every click folds or unfolds. GBots always open first.",
        false,
        cx,
    ) {
        rows.push(("sidebarProjectClickOpens", row));
    }
    // CDXC:Sidebar 2026-12-07 DECISION in native_sidebar/new_session_row.rs (#1353).
    if let Some(row) = page.toggle(
        g,
        s,
        "sidebarShowNewSessionButton",
        "New session button",
        "The wide button at the top of the sidebar. While it is hidden, its shortcut still starts a session, and each project's header starts one in that project.",
        false,
        cx,
    ) {
        rows.push(("sidebarShowNewSessionButton", row));
    }
    // CDXC:Sidebar 2026-12-07 DECISION in native_sidebar/project_header.rs (#1353).
    if let Some(row) = page.toggle(
        g,
        s,
        "sidebarHeaderNewSessionAlwaysShown",
        "Always show new session on headers",
        "Keep the new chat button and its menu on every project and group header, not only while you point at it.",
        false,
        cx,
    ) {
        rows.push(("sidebarHeaderNewSessionAlwaysShown", row));
    }
    // CDXC:Settings 2026-10-29 DECISION (cleanup Q13): the card-detail switches are one Card
    // details row of chips; each chip still writes its own key, so presets keep working. Wording
    // Q28: Untracked lines moved here from Files & Links > Editor. CDXC:Settings 2026-11-27: it is a
    // Power User Flag, so its chip shows in the page's Power User Flags (`GeneralCx::chip_visible`).
    const CARD_DETAILS: [(&str, &str, bool); 6] = [
        ("showProjectIcons", "Project icons", false),
        ("hideSessionAgentIconUntilHover", "Agent icon", true),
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
                "What session and project cards show: project icons, the agent icon (shown on hover when off), the last active time, the project's git stats, its changed-file count, and untracked lines in the git stats when the tracked diff is +0 -0.",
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
        rows.push((
            "sidebarCardDetails",
            chips_field(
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
            ),
        ));
    }
    if let Some(row) = page.toggle(
        g,
        s,
        "highlightPendingQuestions",
        "Highlight unanswered questions",
        "Give sessions with a detected unanswered question a soft pink background, including while the agent keeps working. Currently supports Codex asynchronous questions.",
        false,
        cx,
    ) {
        rows.push(("highlightPendingQuestions", row));
    }
    // CDXC:Coordinators 2026-11-15 DECISION (issue #618, Q3275): coordinators stand apart without
    // bold; bold is opt-in. The phone has it under Settings > Advanced > Sessions list.
    if let Some(row) = page.toggle(
        g,
        s,
        "sessionsBoldCoordinatorTitle",
        "Bold coordinator title",
        "Draw each coordinator's title in bold in the sidebar. Off, a coordinator stands apart from its threads by its crown, its brighter title and its threads' dimmer titles.",
        false,
        cx,
    ) {
        rows.push(("sessionsBoldCoordinatorTitle", row));
    }
    if let Some(row) = page.toggle(
        g,
        s,
        "showCoordinatorLinks",
        "Show links on coordinator sessions",
        "Show pull request badges, issues, the Links popover, chat pill and Link to menu on coordinators. Their worker threads keep their own links either way.",
        false,
        cx,
    ) {
        rows.push(("showCoordinatorLinks", row));
    }
    if let Some(row) = page.select(
        g,
        s,
        "sidebarSessionLinks",
        "Session links in the sidebar",
        "How a session card shows the pull requests, issues and Linear tickets it is linked to. Always: a line of them under every card that has any. Selected session: that line only under the session you have open. Badge: the number of one link on the card, with + and how many more there are, coloured by the most pressing one, grey once all are merged or closed. Open work only: a line of the ones still open, none once they are all merged or closed. Badge while open: the badge, gone once they are all merged or closed. Hovering a card with links shows them all in a card beside the sidebar, except with Off, which shows nothing: they are then under Links in the session's right-click menu and in its chat.",
        g.options("SIDEBAR_SESSION_LINKS_OPTIONS"),
        None,
        false,
        window,
        cx,
    ) {
        rows.push(("sidebarSessionLinks", row));
    }
    // CDXC:RemoteMachines 2026-11-22 DECISION in native_sidebar/computer_mark.rs: on by default,
    // beside Mark the computer you're on; applies to project headers, session rows, coordinators
    // and Unified cards.
    if let Some(row) = page.toggle(
        g,
        s,
        "hideComputerIconUntilHover",
        "Show computer icons only on hover",
        "Hide each computer's icon on sidebar project and session rows until you point at the row. Turn off to always show computer icons on rows while more than one computer is connected.",
        false,
        cx,
    ) {
        rows.push(("hideComputerIconUntilHover", row));
    }
    // CDXC:RemoteMachines 2026-11-20 DECISION in native_sidebar/computer_mark.rs: on by default,
    // with the other computer rows; both sidebars draw the dot.
    if let Some(row) = page.toggle(
        g,
        s,
        "markComputerYouAreOn",
        "Mark the computer you're on",
        "Show a small faint dot under the icon of the computer you're on, like the macOS Dock's, wherever computer icons show (the sidebar's computer tiles, session rows and project headers, the chat's where pill, Session details and Settings > Devices), while another computer is connected. Turn off to show none.",
        false,
        cx,
    ) {
        rows.push(("markComputerYouAreOn", row));
    }
    // CDXC:Sidebar 2026-12-07 DECISION in gx-core sidebar_view/inputs.rs: a Power User Flag, off by
    // default; while it is off the session menu has no Move to New Group.
    if let Some(row) = page.toggle(
        g,
        s,
        "allowSubprojectSessionGroups",
        "Allow subproject session groups",
        "Let a session's menu put it in a group of sessions inside its project (Move to New Group, Move to Group). Off: those rows are gone; sessions already in a group stay there, and their menu offers Remove from Group.",
        false,
        cx,
    ) {
        rows.push(("allowSubprojectSessionGroups", row));
    }
    // CDXC:Settings 2026-12-08 DECISION: the user picked the Settings page names review's move (thread G44xk): Session tooltips (with its delay), Dim sleeping sessions and Dim inactive projects only change how the sidebar looks, so they left Sessions (formerly Sidebar & Sessions) for this page. Keys, defaults and their Power User Flag level are unchanged.
    if let Some(row) = session_tooltips_row(page, g, window, cx) {
        rows.push(("showSidebarSessionTooltips", row));
    }
    if let Some(row) = page.toggle(
        g,
        s,
        "dimSleepingSessions",
        "Dim sleeping sessions",
        "Fade sleeping sessions in the sidebar so they stand apart from awake ones.",
        false,
        cx,
    ) {
        rows.push(("dimSleepingSessions", row));
    }
    if let Some(row) = page.toggle(
        g,
        s,
        "dimInactiveProjects",
        "Dim inactive projects",
        "Fade a project in the sidebar when all its sessions are asleep or closed, none is working and none waits on you, so projects you are not using stand apart. A project with no sessions counts as inactive.",
        false,
        cx,
    ) {
        rows.push(("dimInactiveProjects", row));
    }
    // CDXC:Settings 2027-01-02 DECISION: User: "Pls put this on phone and on pc to be last setting
    // under power user flags on both". So a new row of this page goes above it.
    if let Some(row) = page.toggle(
        g,
        s,
        "showShortSessionIds",
        "Show short session IDs",
        "Show the short ID beside each chat in the sidebar and find the chat by typing its full ID in search.",
        false,
        cx,
    ) {
        rows.push(("showShortSessionIds", row));
    }
    rows.into_iter()
        .map(|(key, row)| lit_row(key, row, cx))
        .collect()
}

/// Session tooltips and their delay, one select (Off or the delay before a tooltip shows).
fn session_tooltips_row(
    page: &mut GeneralTab,
    g: &GeneralCx,
    window: &mut Window,
    cx: &mut Context<GeneralTab>,
) -> Option<AnyElement> {
    // CDXC:Settings 2026-10-29 DECISION (cleanup Q13): Session tooltips and Tooltip Delay are one
    // select: Off, or the delay before the tooltip shows.
    if !g.any_visible(
        SECTION,
        &["showSidebarSessionTooltips", "sidebarTooltipDelayMs"],
    ) {
        return None;
    }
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
                label: ghostex_i18n::tr_args(
                    "After {milliseconds} ms",
                    &[("milliseconds", &delay.to_string())],
                ),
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
    Some(select_field(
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
    ))
}

/// Which sidebar, how it groups and orders its sessions, and the computers: the rows that arrange
/// the sidebar, each moving the preview's list.
///
/// CDXC:Settings 2026-12-07 DECISION:
/// User: "also please move more settings from "Sidebar & Sessions" to "Sidebar" and have previews for them (example unified or project based sidebar) and many others". The layout rows (Sidebar, Computers, the Unified sidebar's grouping, Moving section and order, Group working sessions, Hide projects without sessions, the Project sidebar's order, Hide disconnected computers, Merge copies, and the Spaces switch with its star and tint per CDXC:Spaces 2026-12-07) moved here from Sidebar & Sessions with their preview parts; rows about what sessions do (closing, parking, pinned order, worktree placement, what switching Spaces does) stay there.
fn layout_rows(
    page: &mut GeneralTab,
    g: &GeneralCx,
    window: &mut Window,
    cx: &mut Context<GeneralTab>,
    rows: &mut Vec<(&'static str, AnyElement)>,
) {
    let s = SECTION;
    let unified = g.values.string("sidebarView") == "unified";
    // The Project / Unified switch (CDXC:Sidebar 2026-10-30 on SIDEBAR_VIEW_OPTIONS).
    if g.visible(s, "sidebarView") {
        let spec = RowSpec::new("Sidebar")
            .description("Project sidebar lists each project with its sessions under it. Unified sidebar shows every session in one list, with the ones that need you on top. Both show every connected computer together unless Computers is set to A tab each.")
            .modified(g.values.is_modified("sidebarView"));
        if let Some(row) = page.segmented(
            g,
            s,
            "sidebarView",
            spec,
            Some(reset_key::<GeneralTab>("sidebarView")),
            g.options("SIDEBAR_VIEW_OPTIONS"),
            cx,
        ) {
            rows.push(("sidebarView", row));
        }
    }
    // The Unified sidebar's own rows, under the switch that selects it (CDXC:Sidebar 2026-10-30 in
    // gx-core unified_sidebar/build.rs `unified_shelf`).
    if unified {
        let grouping = g.values.bool("groupSessionsByTags");
        // Turning grouping on also stores the Session Tags list with its status entries, ahead of
        // the switch in one patch, as the Sort & Filter row does (gx-core
        // `group_sessions_by_tags_list`, which leaves a list never changed here to sync).
        if g.visible(s, "groupSessionsByTags") {
            rows.push((
                "groupSessionsByTags",
                toggle_field_with(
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
                ),
            ));
        }
        if let Some(row) = page.toggle(
            g,
            s,
            "unifiedGroupByProject",
            "Group by project",
            "Put every machine's sessions of one repository under one header, with its Moving, Snoozed and Parked sections inside it. Drag the headers to arrange them. Drafts stay above the groups. While Group sessions by tags is on, each group lists its sessions under their projects' headings instead, and Pinned, Snoozed and Parked stay above and below the groups. Also in the sidebar's Sort & Filter menu. Shown while the Unified sidebar is selected.",
            true,
            cx,
        ) {
            rows.push(("unifiedGroupByProject", row));
        }
        if let Some(row) = page.toggle(
            g,
            s,
            "unifiedWorkingSection",
            "Group busy sessions in a Moving section",
            "In the Unified sidebar, move sessions whose agent is currently working (or running background tasks) into a collapsible Moving section at the bottom, so the top stays focused on sessions that need you. They jump back up when done or waiting for you. Shown while the Unified sidebar is selected.",
            // A ↳ of Sidebar in the page body, not in the Power User Flags fold.
            !g.search.is_fold_pass(),
            cx,
        ) {
            rows.push(("unifiedWorkingSection", row));
        }
        // CDXC:Sidebar 2026-11-14 DECISION: User (the approved Settings screen): while grouping is on, a visible line under the Working section says that section is not shown and its setting is kept. It is a note row, not a row subtitle (CDXC:Settings 2026-09-09 in fields/row.rs keeps rows without subtitles).
        if grouping && g.visible(s, "unifiedWorkingSection") {
            rows.push((
                "unifiedWorkingSectionNote",
                settings_note_row(
                    &g.p,
                    "The Moving section is not shown while grouping is on. Its setting is kept.",
                ),
            ));
        }
        // CDXC:Sidebar 2026-11-17 DECISION in gx-core unified_sidebar/build.rs
        // `unified_session_cmp` (Recent activity by default; the phone follows it).
        if let Some(row) = page.select(
            g,
            s,
            "unifiedSessionOrder",
            "Session order",
            "Order sessions by recent activity (a session moves to the top when you send it a message and when it finishes or needs you), alphabetically by title, or by when each was created, newest first. Alphabetical and Created never move a session when it works or finishes; turn off the Moving section too for a list that never moves. Pinned sessions follow Pinned order. Also in the sidebar's Sort & Filter menu.",
            g.options("UNIFIED_SESSION_ORDER_OPTIONS"),
            Some(256.0),
            true,
            window,
            cx,
        ) {
            rows.push(("unifiedSessionOrder", row));
        }
        // CDXC:Sidebar 2026-12-10 DECISION in native_sidebar/unified/cards.rs `one_line_cards` (#1548).
        if let Some(row) = page.toggle(
            g,
            s,
            "unifiedOneLineCards",
            "One-line cards",
            "Show each session on one line: its agent icon, title and status or last active time. Off: cards also show the project above the title and the branch below it. Pointing at a card still shows its project and branch.",
            true,
            cx,
        ) {
            rows.push(("unifiedOneLineCards", row));
        }
    }
    // The Project sidebar's own rows, right under the switch that selects it so their ↳ sits
    // under Sidebar, as the Unified sidebar's do; the Unified sidebar lists sessions, so it has no
    // empty projects.
    if !unified {
        if let Some(row) = page.toggle(
            g,
            s,
            "sidebarHideProjectsWithoutSessions",
            "Hide projects without sessions",
            "Leave projects with no sessions out of the Project sidebar, whatever state a session is in; the open project always stays, and a Show all projects row at the end of the list brings them back. Also in the sidebar's Sort & Filter menu.",
            true,
            cx,
        ) {
            rows.push(("sidebarHideProjectsWithoutSessions", row));
        }
        // CDXC:Sidebar 2026-12-03 SEE-ALSO: gx-core sidebar_view/ordering.rs (Manual by default
        // since 2026-12-22, sidebar_view/inputs.rs); the Unified sidebar's own row is
        // `unifiedSessionOrder`.
        if let Some(row) = page.select(
            g,
            s,
            "projectSessionOrder",
            "Session order",
            "Manual, the default, keeps the Working and Sessions sections in the order you drag sessions into: a new session goes to the top when you send its first message, and after that only dragging moves it. Or order them by recent activity (a session moves up when it needs you, starts working or you send it a message), alphabetically by title, or by when each was created, newest first. Alphabetical and Created never move a session when it works, finishes or you open it. Switching to Manual starts from the order the list shows at that moment. With Group working sessions on, a session still moves between Working and Sessions when it starts or stops working; the order within each section stays fixed. Pinned, Drafts, Parked and Snoozed sessions keep their own order. Applies to the phone too. Also in the sidebar's Sort & Filter menu.",
            g.options("PROJECT_SESSION_ORDER_OPTIONS"),
            Some(256.0),
            true,
            window,
            cx,
        ) {
            rows.push(("projectSessionOrder", row));
        }
    }
    #[cfg(not(ghostex_web))]
    if g.visible(s, "sidebarWhenClosed") {
        let picked = g.values.string("sidebarWhenClosed");
        rows.push((
            "sidebarWhenClosed",
            segmented_field(
                &g.p,
                "sidebarWhenClosed",
                RowSpec::new("When the sidebar is closed")
                    .description("Hide the sidebar fully (the default), or keep a narrow column of your projects beside the icons.")
                    .modified(g.values.is_modified("sidebarWhenClosed")),
                Some(reset_key::<GeneralTab>("sidebarWhenClosed")),
                &g.options("SIDEBAR_WHEN_CLOSED_OPTIONS"),
                Some(picked.as_str()),
                None,
                |page: &mut GeneralTab, next, _window, cx| {
                    save(page, "sidebarWhenClosed", json!(next), cx)
                },
                cx,
            ),
        ));
    }
    // After the Sidebar switch's own rows (Unified's and Project's), so their ↳ sits under it. One list for every
    // computer unless this is on (CDXC:RemoteMachines 2026-11-05 in gx-core
    // sidebar_view/merged.rs).
    if let Some(row) = page.bool_choice(
        g,
        s,
        "sidebarSeparateByMachine",
        "Computers",
        "One list (the default): every connected computer in one list, where a project on several computers is one entry with the sessions of all of them, and Spaces and project groups are shared by all of them. A tab each: one computer at a time, each with its own tab, project list and Spaces.",
        [("One list", false), ("A tab each", true)],
        false,
        cx,
    ) {
        rows.push(("sidebarSeparateByMachine", row));
    }
    // CDXC:RemoteMachines 2026-11-09 DECISION in gx-core sidebar_view/merged.rs (on by default);
    // A tab each already keeps every copy apart.
    if !g.values.bool("sidebarSeparateByMachine") {
        if let Some(row) = page.toggle(
            g,
            s,
            "sidebarMergeRepositoryCopies",
            "Merge copies of the same repository",
            "Show two folders on this computer that are copies of the same repository (the same git remote, opened at the same folder inside it) as one project, with the sessions of both. Turn off to give each folder its own project with only its own sessions. Copies on different computers are one project either way. The phone follows this.",
            true,
            cx,
        ) {
            rows.push(("sidebarMergeRepositoryCopies", row));
        }
    }
    if !unified {
        // CDXC:RemoteMachines 2026-11-15 DECISION in gx-core sidebar_view/merged.rs (an advanced
        // row, off by default); Separate by machine gives each computer its own tab instead.
        if !g.values.bool("sidebarSeparateByMachine") {
            if let Some(row) = page.toggle(
                g,
                s,
                "sidebarHideDisconnectedMachines",
                "Hide sessions and projects from computers that aren't connected",
                "Leave a computer that isn't connected out of the Project sidebar: its sessions leave every project, and a project only it has is hidden. They come back when it reconnects. Off: its last sessions stay, faded. The Unified sidebar always leaves it out. The phone follows this.",
                true,
                cx,
            ) {
                rows.push(("sidebarHideDisconnectedMachines", row));
            }
        }
    }
    // The sidebar's Sort & Filter menu writes the same setting (CDXC:Sidebar 2026-10-05 in gx-core
    // sidebar_view/ordering.rs `is_grouped_working`).
    if let Some(row) = page.toggle(
        g,
        s,
        "groupWorkingSessions",
        "Group working sessions",
        "Move sessions into a collapsed Working section under their project while their agent works; they return to Sessions when it stops or needs you. Also in the sidebar's Sort & Filter menu.",
        false,
        cx,
    ) {
        rows.push(("groupWorkingSessions", row));
    }
    // The Spaces switch, then its look rows while it is on (CDXC:Spaces 2026-12-07 DECISION in
    // packages/settings-catalog/src/spaces.rs). What switching Spaces does stays on Sessions.
    if let Some(row) = page.toggle(
        g,
        s,
        ghostex_settings_catalog::spaces::SWITCH_KEY,
        "Spaces",
        "Group projects into Spaces and switch between them from a row of icons at the top of the sidebar, or by swiping. Spaces starts off on new installs. Turning it off keeps your saved Spaces.",
        false,
        cx,
    ) {
        rows.push(("sidebarSpacesEnabled", row));
    }
    // CDXC:Settings 2026-09-11 DECISION: dependent rows are hidden, not disabled, while their parent is off.
    if ghostex_settings_catalog::spaces::enabled_with(|key| Some(g.values.bool(key))) {
        if let Some(row) = page.toggle(
            g,
            s,
            ghostex_settings_catalog::spaces::ACTIVE_PROJECTS_KEY,
            "Show the Active projects star in the Spaces bar",
            "Add a star tab at the start of the Spaces bar that pulls together every project you are currently working on across all Spaces (any project with a busy session, one that started waiting for you in the last 24 hours, or used in the last 8 hours), so you can switch between them without changing Spaces. Right-click the star to hide it.",
            // A ↳ of Spaces in the page body; in the Power User Flags fold Spaces is not above it.
            !g.search.is_fold_pass(),
            cx,
        ) {
            rows.push(("sidebarActiveProjects", row));
        }
        if let Some(row) = page.toggle(
            g,
            s,
            ghostex_settings_catalog::spaces::TINT_KEY,
            "Tint the app with the Space's colour",
            "Give the sidebar, the top of the window and the selected rows a soft wash of the selected Space's colour, so you can see at a glance which Space you are in. Text keeps its colour.",
            // A ↳ of Spaces in the page body; in the Power User Flags fold Spaces is not above it.
            !g.search.is_fold_pass(),
            cx,
        ) {
            rows.push(("sidebarSpaceTint", row));
        }
    }
}

/// A small label naming a change the preview just showed: `+` for a part that now shows, `−` for
/// one that went away.
fn change_chip(p: &SettingsPalette, part: Part, shown: bool) -> AnyElement {
    let text = format!(
        "{} {}",
        if shown { "+" } else { "−" },
        ghostex_i18n::tr(part.label())
    );
    div()
        .flex_shrink_0()
        .h(px(20.0))
        .px(px(7.0))
        .flex()
        .items_center()
        .rounded(px(6.0))
        .text_size(px(11.5))
        .whitespace_nowrap()
        .when_else(
            shown,
            |this| {
                this.bg(hsla(p.foreground_alpha(0.08)))
                    .text_color(hsla(p.foreground))
            },
            |this| {
                this.border_1()
                    .border_color(hsla(p.hairline))
                    .text_color(hsla(p.muted))
                    .line_through()
            },
        )
        .child(text)
        .into_any_element()
}

/// The Settings window's width from which the rows have room beside the preview; under it the
/// preview is above them, and lower so they keep some of the window.
const BESIDE_FROM: f32 = 980.0;
/// The height from which that preview stays in view; in a lower window it scrolls with the rows,
/// which would have no room under it.
const PINNED_FROM: f32 = 640.0;

/// The preview and the line under it that names what just changed.
fn preview_column(
    page: &GeneralTab,
    g: &GeneralCx,
    shown: std::collections::HashMap<Part, bool>,
    height: f32,
    cx: &mut gpui::App,
) -> AnyElement {
    let motion = &page.sidebar_look;
    let state = PreviewState {
        shown,
        motion,
        layout: Layout::of(&g.values),
    };
    let recent = motion.recent();
    let caption: AnyElement = if recent.is_empty() {
        div()
            .text_size(px(12.5))
            .line_height(px(17.0))
            .text_color(hsla(g.p.muted))
            .child(ghostex_i18n::tr(
                "Point at a setting to outline what it changes here.",
            ))
            .into_any_element()
    } else {
        h_flex()
            .flex_wrap()
            .gap(px(4.0))
            .children(
                recent
                    .into_iter()
                    .take(3)
                    .map(|(part, shown)| change_chip(&g.p, part, shown)),
            )
            .into_any_element()
    };
    preview_with_caption(preview(&g.p, &state, height, cx), caption)
        .w(px(WIDTH))
        .max_w_full()
        .into_any_element()
}

pub(in super::super) fn sections(
    page: &mut GeneralTab,
    g: &GeneralCx,
    window: &mut Window,
    cx: &mut Context<GeneralTab>,
) -> Vec<PageBlock> {
    if !g.search.subsection_visible(SECTION) {
        return Vec::new();
    }
    let rows = rows(page, g, window, cx);
    // A fold at the bottom of the page lists its rows only; the preview above shows them too.
    if g.search.is_fold_pass() {
        return settings_section(
            &g.p,
            g.section_title(SECTION, "Sidebar look"),
            None,
            None,
            rows,
        )
        .map(|section| vec![PageBlock::section(SECTION, section)])
        .unwrap_or_default();
    }
    let shown = page.sidebar_look.observe(&g.values, !cx.reduce_motion());
    if page.sidebar_look.animating() {
        window.request_animation_frame();
    }
    let size = window.viewport_size();
    let mut blocks = Vec::new();
    if f32::from(size.width) >= BESIDE_FROM {
        // The preview stays in view while only the rows and their fold scroll (page.rs).
        page.pinned = Some(PinnedPreview::Left(preview_column(
            page,
            g,
            shown,
            FULL_HEIGHT,
            cx,
        )));
    } else {
        let height = (f32::from(size.height) * 0.35).min(FULL_HEIGHT);
        let preview = preview_column(page, g, shown, height, cx);
        if f32::from(size.height) >= PINNED_FROM {
            page.pinned = Some(PinnedPreview::Top(preview));
        } else {
            blocks.push(PageBlock::plain(div().flex_shrink_0().child(preview)));
        }
    }
    blocks.extend(
        settings_section(&g.p, "", None, None, rows)
            .map(|section| PageBlock::section(SECTION, section)),
    );
    blocks
}

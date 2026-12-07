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
    Chip, PageAction, RowSpec, chips_field, reset_key, segmented_field, settings_section,
};
use super::super::super::super::page::PageBlock;
use super::super::super::super::palette::SettingsPalette;
use super::super::super::super::store::SettingsStore;
use super::super::{GeneralCx, GeneralTab, save};
use super::motion::Part;
use super::preview::{PreviewState, WIDTH, preview};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::{h_flex, v_flex};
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
    // Rail or Classic (CDXC:Sidebar 2026-11-20 on SIDEBAR_LAYOUT_OPTIONS).
    if g.visible(s, "sidebarLayout") {
        let spec = RowSpec::new("Sidebar layout")
            .description("Rail adds a narrow column of icons at the window's left edge for Search, Ghostex AI, Agents Hub and more, with everything else under its ⋯ menu. It stays when the sidebar is hidden. Classic is the sidebar without the rail, with Toggle sidebar, Search and the bell in its top row.")
            .modified(g.values.is_modified("sidebarLayout"));
        if let Some(row) = page.segmented(
            g,
            s,
            "sidebarLayout",
            spec,
            Some(reset_key::<GeneralTab>("sidebarLayout")),
            g.options("SIDEBAR_LAYOUT_OPTIONS"),
            cx,
        ) {
            rows.push(("sidebarLayout", row));
        }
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
    if let Some(row) = page.select(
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
        "Show a small faint dot under the icon of the computer you're on, like the macOS Dock's, wherever computer icons show (the sidebar's computer tiles, session rows and project headers, the chat's where pill, Session details and Settings > Remote), while another computer is connected. Turn off to show none.",
        false,
        cx,
    ) {
        rows.push(("markComputerYouAreOn", row));
    }
    rows.into_iter()
        .map(|(key, row)| lit_row(key, row, cx))
        .collect()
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

/// The preview and the line under it that names what just changed.
fn preview_column(
    page: &GeneralTab,
    g: &GeneralCx,
    shown: std::collections::HashMap<Part, bool>,
) -> AnyElement {
    let motion = &page.sidebar_look;
    let state = PreviewState { shown, motion };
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
    v_flex()
        .flex_shrink_0()
        .w(px(WIDTH))
        .gap(px(10.0))
        .child(preview(&g.p, &state))
        .child(div().px(px(4.0)).child(caption))
        .into_any_element()
}

pub(in super::super) fn sections(
    page: &mut GeneralTab,
    g: &GeneralCx,
    window: &mut Window,
    cx: &mut Context<GeneralTab>,
) -> Vec<PageBlock> {
    if !g.search.subsection_visible(SECTION, g.power_visible) {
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
    let preview = preview_column(page, g, shown);
    let settings = settings_section(&g.p, "", None, None, rows);
    vec![PageBlock::section(
        SECTION,
        h_flex()
            .w_full()
            .items_start()
            .gap(px(16.0))
            .child(preview)
            .child(div().flex_1().min_w_0().children(settings)),
    )]
}

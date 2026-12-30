//! The Two-Mode Customize Coordinator modal opened from Settings > Coordinators:
//! - Scope selector: `All projects (default)` or any non-worktree project (worktrees inherit
//!   their parent repo).
//! - 2-way Mode switch: `Ghostex Coordinator` (override shipped v2 playbook sections in place,
//!   append extra & worker rules, tune guards while untouched sections keep v2 updates) vs
//!   `Custom Coordinator` (write your own coordinator + worker prompts, opt into Work items,
//!   Inbox & Live pages, Auto-heal, and guards; wire/protocol framing always stays protected).
//! - Inline editing plus optional `"Edit as files"` markdown sync (`~/.config/ghostex/coordinator/`
//!   or `<project>/.ghostex/coordinator/`) with live reload.
//!
//! CDXC:Coordinators 2026-12-12 DECISION (Q1108-Q1111):
//! User chose `two-mode-modal`, `inline-plus-files`, `minimal-opt-in`, and
//! `consolidate-into-modal`, replacing the split Playbook sheets and buried Power User Flags >
//! Checks per project section with one consolidated "Customize coordinator" row in
//! Settings > Coordinators.
use super::super::super::super::native_modal_kit::hsla;
use super::super::super::fields::{
    RowSpec, setting_row, settings_select_in_dialog, switch_control,
};
use super::super::super::palette::SettingsPalette;
use gpui::{
    AnyElement, Context, FontWeight, IntoElement, ParentElement as _, Styled as _, Window, div, px,
};
use gpui_component::v_flex;

use super::model::*;

pub(super) fn render_guards_and_features<V: HasCustomizeCoordinator>(
    page: &mut V,
    p: &SettingsPalette,
    draft: &CustomizeDraft,
    window: &mut Window,
    cx: &mut Context<V>,
) -> AnyElement {
    let mut blocks: Vec<AnyElement> = Vec::new();
    let is_custom = draft.mode == CoordinatorModeKind::Custom;

    if is_custom {
        let mut feature_rows: Vec<AnyElement> = Vec::new();
        let work_items_ctrl = switch_control(
            p,
            "customize-feature-work-items",
            "Work items",
            draft.work_items,
            false,
            None,
            |page: &mut V, next, _window, cx| {
                if let Some(sheet) = page.customize_coordinator().sheet.as_mut() {
                    sheet.draft.work_items = next;
                    sheet.saved_note = None;
                }
                cx.notify();
            },
            cx,
        );
        feature_rows.push(setting_row(
            p,
            "customize-feature-work-items-row",
            RowSpec::new("Work items").description(
                "Track work on the Work items board and include item commands in your Custom Coordinator's tools.",
            ),
            None,
            work_items_ctrl,
            cx,
        ));
        let inbox_ctrl = switch_control(
            p,
            "customize-feature-inbox-pages",
            "Inbox & Live pages",
            draft.inbox_and_pages,
            false,
            None,
            |page: &mut V, next, _window, cx| {
                if let Some(sheet) = page.customize_coordinator().sheet.as_mut() {
                    sheet.draft.inbox_and_pages = next;
                    sheet.saved_note = None;
                }
                cx.notify();
            },
            cx,
        );
        feature_rows.push(setting_row(
            p,
            "customize-feature-inbox-pages-row",
            RowSpec::new("Inbox & Live pages").description(
                "Surface decisions in Needs you and let your Custom Coordinator publish Live pages.",
            ),
            None,
            inbox_ctrl,
            cx,
        ));
        let auto_heal_ctrl = switch_control(
            p,
            "customize-feature-auto-heal",
            "Auto-heal stuck threads",
            draft.auto_heal,
            false,
            None,
            |page: &mut V, next, _window, cx| {
                if let Some(sheet) = page.customize_coordinator().sheet.as_mut() {
                    sheet.draft.auto_heal = next;
                    sheet.saved_note = None;
                }
                cx.notify();
            },
            cx,
        );
        feature_rows.push(setting_row(
            p,
            "customize-feature-auto-heal-row",
            RowSpec::new("Auto-heal stuck threads").description(
                "Nudge or recover worker threads that stall or exit before reporting back.",
            ),
            None,
            auto_heal_ctrl,
            cx,
        ));

        blocks.push(
            v_flex()
                .w_full()
                .gap(px(6.0))
                .child(
                    div()
                        .text_size(px(14.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(hsla(p.foreground))
                        .child(ghostex_i18n::tr("Opt-in Ghostex features")),
                )
                .child(
                    v_flex()
                        .w_full()
                        .rounded(px(8.0))
                        .border_1()
                        .border_color(hsla(p.hairline))
                        .bg(hsla(p.raised))
                        .px(px(12.0))
                        .py(px(4.0))
                        .children(feature_rows),
                )
                .into_any_element(),
        );
    }

    let mut guard_rows: Vec<AnyElement> = Vec::new();
    let reply_ctrl = switch_control(
        p,
        "customize-guard-reply-length",
        "Reply-length check",
        draft.reply_length_check,
        false,
        None,
        |page: &mut V, next, _window, cx| {
            if let Some(sheet) = page.customize_coordinator().sheet.as_mut() {
                sheet.draft.reply_length_check = next;
                sheet.draft.guards_touched = true;
                sheet.saved_note = None;
            }
            cx.notify();
        },
        cx,
    );
    guard_rows.push(setting_row(
        p,
        "customize-guard-reply-length-row",
        RowSpec::new("Reply-length check").description(if is_custom {
            "Off by default in Custom mode. Turn on to nudge long replies toward a Live page."
        } else {
            "Asks coordinators and threads to shorten long replies or put details on a Live page."
        }),
        None,
        reply_ctrl,
        cx,
    ));

    // CDXC:Settings 2026-11-14 DECISION (Q3107): line and char limits show only while Reply-length check is on.
    if draft.reply_length_check {
        let line_opts = limit_options(&LINE_CHOICES, draft.reply_max_lines, "lines");
        let line_val = draft
            .reply_max_lines
            .map_or_else(|| "default".to_string(), |n| n.to_string());
        let line_select = settings_select_in_dialog(
            page,
            p,
            "customize-guard-max-lines",
            &line_opts,
            &line_val,
            Some(190.0),
            false,
            None,
            |page: &mut V, next, _window, cx| {
                if let Some(sheet) = page.customize_coordinator().sheet.as_mut() {
                    sheet.draft.reply_max_lines = next.parse::<usize>().ok();
                    sheet.draft.guards_touched = true;
                    sheet.saved_note = None;
                }
                cx.notify();
            },
            window,
            cx,
        );
        guard_rows.push(setting_row(
            p,
            "customize-guard-max-lines-row",
            RowSpec::new("Most lines")
                .description("Maximum lines before the reply-length check asks to shorten. Ghostex's default is 8.")
                .dependent(),
            None,
            line_select,
            cx,
        ));

        let char_opts = limit_options(&CHAR_CHOICES, draft.reply_max_chars, "characters");
        let char_val = draft
            .reply_max_chars
            .map_or_else(|| "default".to_string(), |n| n.to_string());
        let char_select = settings_select_in_dialog(
            page,
            p,
            "customize-guard-max-chars",
            &char_opts,
            &char_val,
            Some(190.0),
            false,
            None,
            |page: &mut V, next, _window, cx| {
                if let Some(sheet) = page.customize_coordinator().sheet.as_mut() {
                    sheet.draft.reply_max_chars = next.parse::<usize>().ok();
                    sheet.draft.guards_touched = true;
                    sheet.saved_note = None;
                }
                cx.notify();
            },
            window,
            cx,
        );
        guard_rows.push(setting_row(
            p,
            "customize-guard-max-chars-row",
            RowSpec::new("Most characters")
                .description("Maximum visible characters before asking to shorten. Ghostex's default is 1,000.")
                .dependent(),
            None,
            char_select,
            cx,
        ));
    }

    let reminders_ctrl = switch_control(
        p,
        "customize-guard-reminders",
        "Coordinator reminders",
        draft.reminders,
        false,
        None,
        |page: &mut V, next, _window, cx| {
            if let Some(sheet) = page.customize_coordinator().sheet.as_mut() {
                sheet.draft.reminders = next;
                sheet.draft.guards_touched = true;
                sheet.saved_note = None;
            }
            cx.notify();
        },
        cx,
    );
    guard_rows.push(setting_row(
        p,
        "customize-guard-reminders-row",
        RowSpec::new("Coordinator reminders").description(if is_custom {
            "Off by default in Custom mode. Adds drift reminders and R# request tracking under user messages."
        } else {
            "Adds reminders under user messages (open questions, unlinked pages, playbook slips) and R# request tracking."
        }),
        None,
        reminders_ctrl,
        cx,
    ));

    let subagent_ctrl = switch_control(
        p,
        "customize-guard-block-subagents",
        "Block built-in subagent tools",
        draft.block_subagents,
        false,
        None,
        |page: &mut V, next, _window, cx| {
            if let Some(sheet) = page.customize_coordinator().sheet.as_mut() {
                sheet.draft.block_subagents = next;
                sheet.draft.guards_touched = true;
                sheet.saved_note = None;
            }
            cx.notify();
        },
        cx,
    );
    guard_rows.push(setting_row(
        p,
        "customize-guard-block-subagents-row",
        RowSpec::new("Block built-in subagent tools").description(if is_custom {
            "Off by default in Custom mode. Turn on to stop coordinators from using harness subagents instead of worker threads."
        } else {
            "Stops coordinators from calling Claude, Codex or Antigravity built-in subagents so work stays in Ghostex worker threads."
        }),
        None,
        subagent_ctrl,
        cx,
    ));

    blocks.push(
        v_flex()
            .w_full()
            .gap(px(6.0))
            .child(
                div()
                    .text_size(px(14.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(hsla(p.foreground))
                    .child(ghostex_i18n::tr("Guards & limits")),
            )
            .child(
                v_flex()
                    .w_full()
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(hsla(p.hairline))
                    .bg(hsla(p.raised))
                    .px(px(12.0))
                    .py(px(4.0))
                    .children(guard_rows),
            )
            .into_any_element(),
    );

    if is_custom {
        blocks.push(
            div()
                .w_full()
                .px(px(12.0))
                .py(px(10.0))
                .rounded(px(8.0))
                .border_1()
                .border_color(hsla(p.hairline))
                .text_size(px(13.0))
                .line_height(px(18.0))
                .text_color(hsla(p.muted))
                .child(ghostex_i18n::tr("Always protected: Ghostex wire framing (<ghostex-system>, <ghostex-page-answers>, sender headers) and phone compatibility (11.2.1+) stay active in every mode."))
                .into_any_element(),
        );
    }

    v_flex()
        .w_full()
        .gap(px(12.0))
        .children(blocks)
        .into_any_element()
}

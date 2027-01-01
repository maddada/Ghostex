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
use super::super::super::super::native_modal_kit::*;
use super::super::super::super::new_coordinator_modal::old_copies_note;
use super::super::super::catalog::SettingOption;
use super::super::super::fields::{
    ButtonVariant, Options, icon, settings_button, settings_dialog_sheet,
    settings_dialog_sheet_close_shown, settings_segmented, settings_select_in_dialog,
    settings_textarea, skeleton,
};
use super::super::super::palette::SettingsPalette;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::{h_flex, v_flex};

use super::actions::*;
use super::guards::render_guards_and_features;
use super::model::*;

pub(super) fn rail_group_label(
    p: &SettingsPalette,
    label: &'static str,
    top_gap: bool,
) -> AnyElement {
    div()
        .w_full()
        .when(top_gap, |this| this.pt(px(10.0)))
        .pb(px(4.0))
        .px(px(8.0))
        .text_size(px(13.0))
        .line_height(px(16.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(hsla(p.muted))
        .child(crate::app::window::native_modal_kit::tr_text(label))
        .into_any_element()
}

pub(super) fn rail_item<V: HasCustomizeCoordinator>(
    p: &SettingsPalette,
    id: impl Into<SharedString>,
    label: String,
    badge: Option<&'static str>,
    active: bool,
    target: CustomizePane,
    cx: &mut Context<V>,
) -> AnyElement {
    let p = *p;
    div()
        .id(id.into())
        .w_full()
        .min_h(px(32.0))
        .px(px(10.0))
        .py(px(6.0))
        .rounded(px(6.0))
        .cursor_pointer()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(6.0))
        .when(active, |this| {
            this.bg(hsla(p.raised_hover))
                .text_color(hsla(p.foreground))
                .font_weight(FontWeight::MEDIUM)
        })
        .when(!active, |this| {
            this.text_color(hsla(p.foreground))
                .hover(move |this| this.bg(hsla(p.raised)))
        })
        .on_press(cx, move |page: &mut V, _window, cx| {
            select_pane(page, target.clone(), cx);
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(13.5))
                .line_height(px(18.0))
                .child(label),
        )
        .when_some(badge, |this, badge| {
            this.child(
                div()
                    .flex_shrink_0()
                    .px(px(6.0))
                    .py(px(1.0))
                    .rounded(px(4.0))
                    .bg(hsla(p.raised))
                    .border_1()
                    .border_color(hsla(p.hairline))
                    .text_size(px(13.0))
                    .line_height(px(16.0))
                    .text_color(hsla(p.muted))
                    .child(badge),
            )
        })
        .into_any_element()
}

/// The Two-Mode Customize Coordinator modal sheet, rendered over Settings when open.
pub(crate) fn render_customize_sheet<V: HasCustomizeCoordinator>(
    page: &mut V,
    p: &SettingsPalette,
    window: &mut Window,
    cx: &mut Context<V>,
) -> Option<AnyElement> {
    let p = &p.nested_dialog();
    apply_pending_text(page, window, cx);

    let hud = page.settings_store().read(cx).hud().cloned();
    let projects = scope_projects(hud.as_ref());

    let (
        focus,
        scope_project_id,
        pane,
        loaded,
        draft,
        input,
        show_default_diff,
        loading,
        saving,
        error,
        saved_note,
        armed,
    ) = {
        let sheet = page.customize_coordinator().sheet.as_ref()?;
        (
            sheet.focus.clone(),
            sheet.scope_project_id.clone(),
            sheet.pane.clone(),
            sheet.loaded.clone(),
            sheet.draft.clone(),
            sheet.input.as_ref().map(|(i, _)| i.clone()),
            sheet.show_default_diff,
            sheet.loading,
            sheet.saving,
            sheet.error.clone(),
            sheet.saved_note.clone(),
            sheet.switch_armed,
        )
    };

    let customized_ids = loaded
        .as_ref()
        .map(|l| l.customized_project_ids.clone())
        .unwrap_or_default();
    let mut scope_options = vec![SettingOption {
        label: ghostex_i18n::tr("All projects (default)").to_string(),
        value: ALL_PROJECTS_VALUE.to_string(),
    }];
    for (pid, name) in &projects {
        let suffix = if customized_ids.iter().any(|c| c == pid) {
            format!(" · {}", ghostex_i18n::tr("Edited"))
        } else {
            String::new()
        };
        scope_options.push(SettingOption {
            label: format!("{name}{suffix}"),
            value: pid.clone(),
        });
    }
    let scope_value = scope_project_id
        .clone()
        .unwrap_or_else(|| ALL_PROJECTS_VALUE.to_string());
    let scope_select = settings_select_in_dialog(
        page,
        p,
        "customize-coord-scope",
        Options::said(&scope_options),
        &scope_value,
        Some(248.0),
        loading || saving,
        None,
        |page: &mut V, next, _window, cx| {
            let target = (next != ALL_PROJECTS_VALUE).then_some(next);
            load_scope(page, target, cx);
        },
        window,
        cx,
    );

    let mode_options = vec![
        SettingOption {
            label: "Ghostex Coordinator".to_string(),
            value: "ghostex".to_string(),
        },
        SettingOption {
            label: "Custom Coordinator".to_string(),
            value: "custom".to_string(),
        },
    ];
    let mode_toggle = settings_segmented(
        p,
        "customize-coord-mode",
        &mode_options,
        Some(draft.mode.as_str()),
        |page: &mut V, next, _window, cx| {
            switch_mode(page, CoordinatorModeKind::parse(&next), cx);
        },
        cx,
    );

    let top_bar = h_flex()
        .w_full()
        .gap(px(12.0))
        .items_center()
        .justify_between()
        .pb(px(10.0))
        .border_b_1()
        .border_color(hsla(p.hairline))
        .child(
            h_flex()
                .gap(px(8.0))
                .items_center()
                .child(
                    div()
                        .text_size(px(13.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(hsla(p.muted))
                        .child(ghostex_i18n::tr("Scope")),
                )
                .child(scope_select),
        )
        .child(mode_toggle);

    // Left rail
    let mut rail_items: Vec<AnyElement> = Vec::new();
    match draft.mode {
        CoordinatorModeKind::Ghostex => {
            if let Some(ref loaded) = loaded {
                if !loaded.sections.is_empty() {
                    rail_items.push(rail_group_label(p, "Playbook sections", false));
                    for section in &loaded.sections {
                        let edited_in_draft = draft
                            .section_texts
                            .get(&section.id)
                            .is_some_and(|t| t.trim() != section.default_text.trim())
                            || section.overridden;
                        let badge = if section.orphaned {
                            Some("Old")
                        } else if section.overridden && section.default_changed {
                            Some("Updated")
                        } else if edited_in_draft && !section.default_text.is_empty() {
                            Some("Edited")
                        } else {
                            None
                        };
                        rail_items.push(rail_item(
                            p,
                            format!("customize-rail-sec-{}", section.id),
                            section.heading.clone(),
                            badge,
                            pane == CustomizePane::Section(section.id.clone()),
                            CustomizePane::Section(section.id.clone()),
                            cx,
                        ));
                    }
                }
            }
            rail_items.push(rail_group_label(p, "Rules & guards", true));
            rail_items.push(rail_item(
                p,
                "customize-rail-extra",
                "Extra rules".to_string(),
                (!draft.extra_rules.trim().is_empty()).then_some("Edited"),
                pane == CustomizePane::ExtraRules,
                CustomizePane::ExtraRules,
                cx,
            ));
            rail_items.push(rail_item(
                p,
                "customize-rail-worker",
                "Worker rules".to_string(),
                (!draft.worker_rules.trim().is_empty()).then_some("Edited"),
                pane == CustomizePane::WorkerRules,
                CustomizePane::WorkerRules,
                cx,
            ));
            let guards_customized = !draft.reply_length_check
                || !draft.reminders
                || !draft.block_subagents
                || draft.reply_max_lines.is_some()
                || draft.reply_max_chars.is_some();
            rail_items.push(rail_item(
                p,
                "customize-rail-guards",
                "Guards & limits".to_string(),
                guards_customized.then_some("Custom"),
                pane == CustomizePane::Guards,
                CustomizePane::Guards,
                cx,
            ));
            rail_items.push(rail_item(
                p,
                "customize-rail-preview",
                "Effective preview".to_string(),
                None,
                pane == CustomizePane::Preview,
                CustomizePane::Preview,
                cx,
            ));
        }
        CoordinatorModeKind::Custom => {
            rail_items.push(rail_group_label(p, "Custom prompts", false));
            rail_items.push(rail_item(
                p,
                "customize-rail-custom-coord",
                "Coordinator prompt".to_string(),
                (!draft.custom_coordinator_prompt.trim().is_empty()).then_some("Edited"),
                pane == CustomizePane::CustomCoordinator,
                CustomizePane::CustomCoordinator,
                cx,
            ));
            rail_items.push(rail_item(
                p,
                "customize-rail-custom-worker",
                "Worker prompt".to_string(),
                (!draft.worker_rules.trim().is_empty()).then_some("Edited"),
                pane == CustomizePane::CustomWorker,
                CustomizePane::CustomWorker,
                cx,
            ));
            rail_items.push(rail_group_label(p, "Ghostex options", true));
            let opted_in_guards =
                draft.reply_length_check || draft.reminders || draft.block_subagents;
            rail_items.push(rail_item(
                p,
                "customize-rail-features-guards",
                "Features & guards".to_string(),
                opted_in_guards.then_some("Custom"),
                pane == CustomizePane::FeaturesAndGuards,
                CustomizePane::FeaturesAndGuards,
                cx,
            ));
            rail_items.push(rail_item(
                p,
                "customize-rail-custom-preview",
                "Effective preview".to_string(),
                None,
                pane == CustomizePane::Preview,
                CustomizePane::Preview,
                cx,
            ));
        }
    }

    let left_rail = v_flex()
        .id("customize-coord-rail")
        .w(px(236.0))
        .flex_shrink_0()
        .h_full()
        .overflow_y_scroll()
        .pr(px(10.0))
        .border_r_1()
        .border_color(hsla(p.hairline))
        .gap(px(2.0))
        .children(rail_items);

    // Right pane
    let live_preview = draft.live_preview(loaded.as_ref());
    let live_words = live_preview.split_whitespace().count();
    let live_chars = live_preview.chars().count();

    let mut right_children: Vec<AnyElement> = Vec::new();
    if loading {
        right_children.push(
            div()
                .w_full()
                .py(px(24.0))
                .text_size(px(13.5))
                .text_color(hsla(p.muted))
                .child(ghostex_i18n::tr("Loading coordinator configuration..."))
                .into_any_element(),
        );
    } else {
        match &pane {
            CustomizePane::Section(sec_id) => {
                let sec = loaded.as_ref().and_then(|l| l.section(sec_id)).cloned();
                let heading = sec
                    .as_ref()
                    .map(|s| s.heading.clone())
                    .unwrap_or_else(|| sec_id.to_string());
                let status = sec
                    .as_ref()
                    .map(|s| {
                        if s.orphaned {
                            "Removed upstream (reset to clear)"
                        } else if s.overridden && s.default_changed {
                            "Overridden · Default updated upstream"
                        } else if s.overridden {
                            "Overridden"
                        } else {
                            "Shipped default"
                        }
                    })
                    .unwrap_or("Shipped default");
                let mut header = h_flex().w_full().gap(px(8.0)).items_center().child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(px(14.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(hsla(p.foreground))
                                .child(heading),
                        )
                        .child(
                            div()
                                .text_size(px(13.0))
                                .text_color(hsla(p.muted))
                                .child(crate::app::window::native_modal_kit::tr_text(status)),
                        ),
                );
                if let Some(ref sec) = sec {
                    if sec.overridden && !sec.default_text.is_empty() {
                        header = header.child(settings_button(
                            p,
                            "customize-toggle-default-diff",
                            if show_default_diff {
                                "Hide default"
                            } else {
                                "Show default"
                            },
                            None,
                            ButtonVariant::Outline,
                            saving,
                            None,
                            |page: &mut V, _window, cx| {
                                if let Some(sheet) = page.customize_coordinator().sheet.as_mut() {
                                    sheet.show_default_diff = !sheet.show_default_diff;
                                }
                                cx.notify();
                            },
                            cx,
                        ));
                    }
                    if sec.overridden {
                        header = header.child(settings_button(
                            p,
                            "customize-reset-section",
                            "Reset section",
                            None,
                            ButtonVariant::Outline,
                            saving,
                            None,
                            |page: &mut V, _window, cx| reset_active_section(page, cx),
                            cx,
                        ));
                    }
                }
                right_children.push(header.into_any_element());
                if show_default_diff {
                    if let Some(ref sec) = sec {
                        right_children.push(
                            v_flex()
                                .w_full()
                                .gap(px(4.0))
                                .p(px(10.0))
                                .rounded(px(8.0))
                                .bg(hsla(p.raised))
                                .border_1()
                                .border_color(hsla(p.hairline))
                                .child(
                                    div()
                                        .text_size(px(13.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(hsla(p.muted))
                                        .child(ghostex_i18n::tr("Shipped Ghostex v2 default")),
                                )
                                .child(
                                    MarkdownBox::new(
                                        "customize-default-text",
                                        sec.default_text.clone(),
                                        p,
                                    )
                                    .scrolls_within(140.0),
                                )
                                .into_any_element(),
                        );
                    }
                }
                if let Some(ref input) = input {
                    right_children.push(settings_textarea(
                        p, input, 230.0, MOST_LINES, false, saving, window, cx,
                    ));
                }
                right_children.push(
                    div()
                        .text_size(px(13.0))
                        .line_height(px(18.0))
                        .text_color(hsla(p.muted))
                        .child(ghostex_i18n::tr("Replaces only this section in this scope. Untouched sections continue receiving Ghostex Coordinator v2 updates."))
                        .into_any_element(),
                );
            }
            CustomizePane::ExtraRules => {
                let mut header = h_flex().w_full().gap(px(8.0)).items_center().child(
                    div()
                        .flex_1()
                        .text_size(px(14.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(hsla(p.foreground))
                        .child(ghostex_i18n::tr("Extra rules")),
                );
                if !draft.extra_rules.trim().is_empty() {
                    header = header.child(settings_button(
                        p,
                        "customize-clear-extra",
                        "Clear",
                        None,
                        ButtonVariant::Outline,
                        saving,
                        None,
                        |page: &mut V, _window, cx| {
                            if let Some(sheet) = page.customize_coordinator().sheet.as_mut() {
                                sheet.draft.extra_rules.clear();
                                sheet.pending_text = Some(String::new());
                            }
                            cx.notify();
                        },
                        cx,
                    ));
                }
                right_children.push(header.into_any_element());
                if let Some(ref input) = input {
                    right_children.push(settings_textarea(
                        p, input, 240.0, MOST_LINES, false, saving, window, cx,
                    ));
                }
                right_children.push(
                    div()
                        .text_size(px(13.0))
                        .line_height(px(18.0))
                        .text_color(hsla(p.muted))
                        .child(ghostex_i18n::tr("Appended after Ghostex's playbook and ranked above it. Leave blank for no extra rules."))
                        .into_any_element(),
                );
            }
            CustomizePane::WorkerRules => {
                let mut header = h_flex().w_full().gap(px(8.0)).items_center().child(
                    div()
                        .flex_1()
                        .text_size(px(14.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(hsla(p.foreground))
                        .child(ghostex_i18n::tr("Worker rules")),
                );
                if !draft.worker_rules.trim().is_empty() {
                    header = header.child(settings_button(
                        p,
                        "customize-clear-worker",
                        "Clear",
                        None,
                        ButtonVariant::Outline,
                        saving,
                        None,
                        |page: &mut V, _window, cx| {
                            if let Some(sheet) = page.customize_coordinator().sheet.as_mut() {
                                sheet.draft.worker_rules.clear();
                                sheet.pending_text = Some(String::new());
                            }
                            cx.notify();
                        },
                        cx,
                    ));
                }
                right_children.push(header.into_any_element());
                if let Some(ref input) = input {
                    right_children.push(settings_textarea(
                        p, input, 240.0, MOST_LINES, false, saving, window, cx,
                    ));
                }
                right_children.push(
                    div()
                        .text_size(px(13.0))
                        .line_height(px(18.0))
                        .text_color(hsla(p.muted))
                        .child(ghostex_i18n::tr("Appended to the brief of every worker thread started by coordinators in this scope."))
                        .into_any_element(),
                );
            }
            CustomizePane::CustomCoordinator => {
                let starter_text = loaded
                    .as_ref()
                    .map(|l| l.minimal_coordinator_starter.clone())
                    .unwrap_or_default();
                let copy_v2_text = loaded
                    .as_ref()
                    .map(|l| l.shipped_full_playbook.clone())
                    .unwrap_or_default();
                let header = h_flex()
                    .w_full()
                    .gap(px(8.0))
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(14.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(hsla(p.foreground))
                            .child(ghostex_i18n::tr("Coordinator prompt")),
                    )
                    .child(settings_button(
                        p,
                        "customize-starter-minimal",
                        "Minimal starter",
                        None,
                        ButtonVariant::Outline,
                        saving,
                        None,
                        move |page: &mut V, _window, cx| {
                            if let Some(sheet) = page.customize_coordinator().sheet.as_mut() {
                                sheet.draft.custom_coordinator_prompt = starter_text.clone();
                                sheet.pending_text = Some(starter_text.clone());
                            }
                            cx.notify();
                        },
                        cx,
                    ))
                    .child(settings_button(
                        p,
                        "customize-starter-copy-v2",
                        "Copy Ghostex v2",
                        None,
                        ButtonVariant::Outline,
                        saving || copy_v2_text.is_empty(),
                        None,
                        move |page: &mut V, _window, cx| {
                            if let Some(sheet) = page.customize_coordinator().sheet.as_mut() {
                                sheet.draft.custom_coordinator_prompt = copy_v2_text.clone();
                                sheet.pending_text = Some(copy_v2_text.clone());
                            }
                            cx.notify();
                        },
                        cx,
                    ))
                    .child(settings_button(
                        p,
                        "customize-starter-clear",
                        "Clear",
                        None,
                        ButtonVariant::Outline,
                        saving || draft.custom_coordinator_prompt.trim().is_empty(),
                        None,
                        |page: &mut V, _window, cx| {
                            if let Some(sheet) = page.customize_coordinator().sheet.as_mut() {
                                sheet.draft.custom_coordinator_prompt.clear();
                                sheet.pending_text = Some(String::new());
                            }
                            cx.notify();
                        },
                        cx,
                    ));
                right_children.push(header.into_any_element());
                if let Some(ref input) = input {
                    right_children.push(settings_textarea(
                        p, input, 240.0, MOST_LINES, false, saving, window, cx,
                    ));
                }
                right_children.push(
                    div()
                        .text_size(px(13.0))
                        .line_height(px(18.0))
                        .text_color(hsla(p.muted))
                        .child(ghostex_i18n::tr("Replaces Ghostex's shipped coordinator workflow for this scope. Leave blank to use the minimal starter."))
                        .into_any_element(),
                );
            }
            CustomizePane::CustomWorker => {
                let worker_starter = loaded
                    .as_ref()
                    .map(|l| l.minimal_worker_starter.clone())
                    .unwrap_or_default();
                let header = h_flex()
                    .w_full()
                    .gap(px(8.0))
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(14.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(hsla(p.foreground))
                            .child(ghostex_i18n::tr("Worker prompt")),
                    )
                    .child(settings_button(
                        p,
                        "customize-worker-starter",
                        "Minimal starter",
                        None,
                        ButtonVariant::Outline,
                        saving,
                        None,
                        move |page: &mut V, _window, cx| {
                            if let Some(sheet) = page.customize_coordinator().sheet.as_mut() {
                                sheet.draft.worker_rules = worker_starter.clone();
                                sheet.pending_text = Some(worker_starter.clone());
                            }
                            cx.notify();
                        },
                        cx,
                    ))
                    .child(settings_button(
                        p,
                        "customize-worker-clear",
                        "Clear",
                        None,
                        ButtonVariant::Outline,
                        saving || draft.worker_rules.trim().is_empty(),
                        None,
                        |page: &mut V, _window, cx| {
                            if let Some(sheet) = page.customize_coordinator().sheet.as_mut() {
                                sheet.draft.worker_rules.clear();
                                sheet.pending_text = Some(String::new());
                            }
                            cx.notify();
                        },
                        cx,
                    ));
                right_children.push(header.into_any_element());
                if let Some(ref input) = input {
                    right_children.push(settings_textarea(
                        p, input, 240.0, MOST_LINES, false, saving, window, cx,
                    ));
                }
                right_children.push(
                    div()
                        .text_size(px(13.0))
                        .line_height(px(18.0))
                        .text_color(hsla(p.muted))
                        .child(ghostex_i18n::tr("Replaces Ghostex's default worker-thread brief rules in Custom mode. Leave blank for no extra worker rules."))
                        .into_any_element(),
                );
            }
            CustomizePane::Guards | CustomizePane::FeaturesAndGuards => {
                right_children.push(render_guards_and_features(page, p, &draft, window, cx));
            }
            CustomizePane::Preview => {
                right_children.push(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(14.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(hsla(p.foreground))
                                .child(ghostex_i18n::tr("Effective guide preview")),
                        )
                        .child(div().text_size(px(13.0)).text_color(hsla(p.muted)).child(
                            ghostex_i18n::tr_args(
                                "~{words} words · {characters} chars",
                                &[
                                    ("words", &with_commas(live_words)),
                                    ("characters", &with_commas(live_chars)),
                                ],
                            ),
                        ))
                        .into_any_element(),
                );
                right_children.push(
                    MarkdownBox::new(
                        "customize-preview",
                        if live_preview.is_empty() {
                            "No guide text loaded yet.".to_string()
                        } else {
                            live_preview
                        },
                        p,
                    )
                    .framed()
                    .scrolls_within(420.0)
                    .into_any_element(),
                );
            }
        }
    }

    if let Some(ref note) = saved_note {
        right_children.push(
            div()
                .text_size(px(13.0))
                .line_height(px(18.0))
                .text_color(hsla(p.muted))
                .child(note.clone())
                .into_any_element(),
        );
    } else if let Some(ref loaded) = loaded {
        if let Some(old_note) = old_copies_note(&loaded.old_copies) {
            right_children.push(
                div()
                    .text_size(px(13.0))
                    .line_height(px(18.0))
                    .text_color(hsla(p.muted))
                    .child(old_note)
                    .into_any_element(),
            );
        }
    }
    if let Some(ref err) = error {
        right_children.push(
            div()
                .text_size(px(13.0))
                .line_height(px(18.0))
                .text_color(hsla(p.destructive))
                .child(err.clone())
                .into_any_element(),
        );
    }

    let right_pane = v_flex()
        .id("customize-coord-right")
        .flex_1()
        .min_w_0()
        .h_full()
        .overflow_y_scroll()
        .gap(px(10.0))
        .children(right_children);

    let workspace = h_flex()
        .w_full()
        .flex_1()
        .min_h(px(360.0))
        .gap(px(14.0))
        .items_start()
        .child(left_rail)
        .child(right_pane);

    // Footer
    let mut footer = h_flex().w_full().gap(px(8.0)).items_center();
    let files_exist = loaded
        .as_ref()
        .is_some_and(|l| l.files_exists || l.files_enabled);
    let has_project_overrides = loaded.as_ref().is_some_and(|l| l.has_project_overrides);
    let has_old_copies = loaded.as_ref().is_some_and(|l| !l.old_copies.is_empty());

    footer = footer.child(settings_button(
        p,
        "customize-edit-as-files",
        "Edit as files",
        Some(icon::FOLDER_OPEN),
        ButtonVariant::Outline,
        loading || saving,
        None,
        |page: &mut V, _window, cx| export_files(page, cx),
        cx,
    ));
    if files_exist {
        footer = footer.child(settings_button(
            p,
            "customize-reload-files",
            "Reload files",
            None,
            ButtonVariant::Outline,
            loading || saving,
            None,
            |page: &mut V, _window, cx| reload_files(page, cx),
            cx,
        ));
    }
    if scope_project_id.is_some() && has_project_overrides {
        footer = footer.child(settings_button(
            p,
            "customize-reset-project",
            "Reset project",
            None,
            ButtonVariant::Outline,
            loading || saving,
            None,
            |page: &mut V, _window, cx| reset_project_scope(page, cx),
            cx,
        ));
    }
    if has_old_copies {
        footer = footer.child(
            div()
                .id("customize-use-ghostex-wrap")
                .on_hover(cx.listener(|page: &mut V, hovered: &bool, _window, cx| {
                    if !*hovered {
                        disarm_switch(page, None, cx);
                    }
                }))
                .child(settings_button(
                    p,
                    "customize-use-ghostex",
                    if armed {
                        USE_GHOSTEX_CONFIRM
                    } else {
                        USE_GHOSTEX
                    },
                    None,
                    if armed {
                        ButtonVariant::Primary
                    } else {
                        ButtonVariant::Outline
                    },
                    loading || saving,
                    None,
                    |page: &mut V, _window, cx| press_use_ghostex(page, cx),
                    cx,
                )),
        );
    }

    let scope_status = if loaded.as_ref().is_some_and(|l| l.inherits_mode) {
        ghostex_i18n::tr_args(
            "~{words} words · Inheriting default",
            &[("words", &with_commas(live_words))],
        )
    } else {
        ghostex_i18n::tr_args("~{words} words", &[("words", &with_commas(live_words))])
    };
    let close_btn = settings_button(
        p,
        "customize-coord-close",
        "Close",
        None,
        ButtonVariant::Outline,
        false,
        None,
        |page: &mut V, _window, cx| close_sheet(page, cx),
        cx,
    );
    let save_btn = settings_button(
        p,
        "customize-coord-save",
        if saving { "Saving..." } else { "Save" },
        None,
        ButtonVariant::Primary,
        loading || saving,
        None,
        |page: &mut V, _window, cx| save_all(page, cx),
        cx,
    );
    let footer = footer
        .child(div().flex_1())
        .child(
            div()
                .text_size(px(13.0))
                .text_color(hsla(p.muted))
                .child(scope_status),
        )
        .child(close_btn)
        .child(save_btn)
        .into_any_element();

    let body = vec![top_bar.into_any_element(), workspace.into_any_element()];
    let max_height = f32::from(window.viewport_size().height) * 0.90;
    let close_shown = page
        .settings_store()
        .read(cx)
        .request()
        .preview_state
        .as_deref()
        .is_some_and(preview_opens_customize);
    let title = "Customize coordinator";
    let description = Some(
        div()
            .child(ghostex_i18n::tr("Use Ghostex Coordinator v2 with section overrides, or switch to a Custom Coordinator. Changes apply per project or across all projects."))
            .into_any_element(),
    );
    let on_close = |page: &mut V, _window: &mut Window, cx: &mut Context<V>| close_sheet(page, cx);
    Some(if close_shown {
        settings_dialog_sheet_close_shown(
            p,
            "customize-coordinator-modal",
            &focus,
            title,
            description,
            960.0,
            Some(max_height),
            20.0,
            12.0,
            body,
            Some(footer),
            on_close,
            window,
            cx,
        )
    } else {
        settings_dialog_sheet(
            p,
            "customize-coordinator-modal",
            &focus,
            title,
            description,
            960.0,
            Some(max_height),
            20.0,
            12.0,
            false,
            body,
            Some(footer),
            on_close,
            window,
            cx,
        )
    })
}

/// The consolidated row's right-side control on Settings > Coordinators (`Q1111`):
/// concise status badge + "Customize..." button.
pub(crate) fn customize_coordinator_control<V: HasCustomizeCoordinator>(
    p: &SettingsPalette,
    id: &'static str,
    summary: Option<&str>,
    rpc_available: bool,
    cx: &mut Context<V>,
) -> AnyElement {
    let label = div()
        .max_w(px(300.0))
        .overflow_hidden()
        .text_ellipsis()
        .whitespace_nowrap()
        .text_size(px(13.0))
        .text_color(hsla(p.muted))
        .child(
            summary
                .unwrap_or("Ghostex Coordinator v2 · Default")
                .to_string(),
        );
    // Which one is chosen is still to come: only its room is known.
    let label = if summary.is_none() && rpc_available {
        skeleton(p, label)
    } else {
        label
    };
    let open = settings_button(
        p,
        format!("{id}-customize"),
        "Customize...",
        None,
        ButtonVariant::Outline,
        !rpc_available,
        None,
        |page: &mut V, window, cx| open_customize_sheet(page, None, false, false, window, cx),
        cx,
    );
    h_flex()
        .max_w_full()
        .flex_wrap()
        .justify_end()
        .gap(px(10.0))
        .items_center()
        .child(label)
        .child(open)
        .into_any_element()
}

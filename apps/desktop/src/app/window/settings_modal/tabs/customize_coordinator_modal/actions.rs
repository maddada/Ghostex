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
use super::super::super::store::store_gxserver_rpc;
use gpui::{AppContext as _, Context, Window};
use gpui_component::input::{InputEvent, TextareaState};
use serde_json::{Value, json};

use super::model::*;

pub(crate) fn preview_opens_customize(state: &str) -> bool {
    state.contains("orchestrator-playbook")
        && (state.ends_with("-edit")
            || state.ends_with("-armed")
            || state.ends_with("-custom")
            || state.ends_with("-guards")
            || state.ends_with("-view"))
}

pub(crate) fn preview_arm_switch<V: HasCustomizeCoordinator>(page: &mut V) {
    if let Some(sheet) = page.customize_coordinator().sheet.as_mut() {
        sheet.switch_armed = true;
    }
}

pub(crate) fn ensure_summary_loaded<V: HasCustomizeCoordinator>(
    page: &mut V,
    cx: &mut Context<V>,
) -> Option<String> {
    let state = page.customize_coordinator();
    if let Some(badge) = state.summary_badge.clone() {
        return Some(badge);
    }
    if !state.requested {
        state.requested = true;
        refresh_summary(page, cx);
    }
    None
}

pub(super) fn refresh_summary<V: HasCustomizeCoordinator>(page: &mut V, cx: &mut Context<V>) {
    let store = page.settings_store().clone();
    if !store.read(cx).request().gxserver_rpc_available {
        return;
    }
    let this = cx.weak_entity();
    store_gxserver_rpc(
        &store,
        "/api/readCoordinatorPlaybook",
        json!({}),
        RPC_TIMEOUT,
        move |result, cx| {
            let _ = this.update(cx, |page, cx| {
                let state = page.customize_coordinator();
                match result {
                    Ok(view) => {
                        let loaded = CustomizeLoaded::from_view(&view);
                        state.summary_badge = Some(loaded.summary_badge);
                        state.old_copies = loaded.old_copies;
                    }
                    // Nothing waits any longer, and nothing is claimed.
                    Err(_) => _ = state.summary_badge.get_or_insert_default(),
                }
                cx.notify();
            });
        },
        cx,
    );
}

pub(crate) fn open_customize_sheet<V: HasCustomizeCoordinator>(
    page: &mut V,
    initial_mode: Option<CoordinatorModeKind>,
    open_preview_tab: bool,
    open_guards_tab: bool,
    window: &mut Window,
    cx: &mut Context<V>,
) {
    let focus = cx.focus_handle();
    focus.focus(window, cx);
    let initial_pane = if open_preview_tab {
        Some(CustomizePane::Preview)
    } else if open_guards_tab {
        Some(match initial_mode {
            Some(CoordinatorModeKind::Custom) => CustomizePane::FeaturesAndGuards,
            _ => CustomizePane::Guards,
        })
    } else {
        None
    };
    let default_pane = initial_pane.clone().unwrap_or_else(|| match initial_mode {
        Some(CoordinatorModeKind::Custom) => CustomizePane::CustomCoordinator,
        _ => CustomizePane::ExtraRules,
    });
    page.customize_coordinator().sheet = Some(CustomizeSheet {
        focus,
        scope_project_id: None,
        pane: default_pane,
        loaded: None,
        draft: CustomizeDraft::default(),
        input: None,
        pending_text: None,
        show_default_diff: false,
        loading: true,
        saving: false,
        error: None,
        saved_note: None,
        switch_armed: false,
        switch_generation: 0,
        initial_preview_pane: initial_pane,
        initial_preview_mode: initial_mode,
    });
    load_scope(page, None, cx);
    cx.notify();
}

pub(super) fn load_scope<V: HasCustomizeCoordinator>(
    page: &mut V,
    project_id: Option<String>,
    cx: &mut Context<V>,
) {
    let store = page.settings_store().clone();
    if let Some(sheet) = page.customize_coordinator().sheet.as_mut() {
        sheet.scope_project_id = project_id.clone();
        sheet.loading = true;
        sheet.error = None;
        sheet.saved_note = None;
        sheet.show_default_diff = false;
    }
    let params = match &project_id {
        Some(pid) => json!({ "projectId": pid }),
        None => json!({}),
    };
    let this = cx.weak_entity();
    store_gxserver_rpc(
        &store,
        "/api/readCoordinatorPlaybook",
        params,
        RPC_TIMEOUT,
        move |result, cx| {
            let _ = this.update(cx, |page, cx| {
                let state = page.customize_coordinator();
                match result {
                    Ok(view) => {
                        let loaded = CustomizeLoaded::from_view(&view);
                        state.summary_badge = Some(loaded.summary_badge.clone());
                        state.old_copies = loaded.old_copies.clone();
                        if let Some(sheet) = state.sheet.as_mut() {
                            let mut draft = CustomizeDraft::from_loaded(&loaded);
                            if let Some(forced) = sheet.initial_preview_mode.take() {
                                if draft.mode != forced {
                                    draft.mode = forced;
                                    let guard_def = forced == CoordinatorModeKind::Ghostex;
                                    draft.reply_length_check = guard_def;
                                    draft.reminders = guard_def;
                                    draft.block_subagents = guard_def;
                                }
                            }
                            let next_pane =
                                if let Some(forced_pane) = sheet.initial_preview_pane.take() {
                                    forced_pane
                                } else {
                                    default_pane_for_mode(draft.mode, &loaded)
                                };
                            let next_text = draft.text_for(&next_pane);
                            sheet.pane = next_pane;
                            sheet.draft = draft;
                            sheet.loaded = Some(loaded);
                            sheet.loading = false;
                            sheet.pending_text = Some(next_text);
                        }
                    }
                    Err(message) => {
                        if let Some(sheet) = state.sheet.as_mut() {
                            sheet.loading = false;
                            sheet.error = Some(message);
                        }
                    }
                }
                cx.notify();
            });
        },
        cx,
    );
}

pub(super) fn default_pane_for_mode(
    mode: CoordinatorModeKind,
    loaded: &CustomizeLoaded,
) -> CustomizePane {
    match mode {
        CoordinatorModeKind::Custom => CustomizePane::CustomCoordinator,
        CoordinatorModeKind::Ghostex => loaded
            .sections
            .iter()
            .find(|s| s.overridden)
            .or_else(|| loaded.sections.first())
            .map(|s| CustomizePane::Section(s.id.clone()))
            .unwrap_or(CustomizePane::ExtraRules),
    }
}

pub(super) fn close_sheet<V: HasCustomizeCoordinator>(page: &mut V, cx: &mut Context<V>) {
    page.field_states().close_select();
    page.customize_coordinator().sheet = None;
    cx.notify();
}

pub(super) fn select_pane<V: HasCustomizeCoordinator>(
    page: &mut V,
    pane: CustomizePane,
    cx: &mut Context<V>,
) {
    if let Some(sheet) = page.customize_coordinator().sheet.as_mut() {
        sheet.pane = pane.clone();
        sheet.show_default_diff = false;
        sheet.error = None;
        if pane.is_text_pane() {
            sheet.pending_text = Some(sheet.draft.text_for(&pane));
        }
    }
    cx.notify();
}

pub(super) fn switch_mode<V: HasCustomizeCoordinator>(
    page: &mut V,
    mode: CoordinatorModeKind,
    cx: &mut Context<V>,
) {
    if let Some(sheet) = page.customize_coordinator().sheet.as_mut() {
        if sheet.draft.mode == mode {
            return;
        }
        sheet.draft.mode = mode;
        if !sheet.draft.guards_touched {
            let guard_default = mode == CoordinatorModeKind::Ghostex;
            sheet.draft.reply_length_check = guard_default;
            sheet.draft.reminders = guard_default;
            sheet.draft.block_subagents = guard_default;
        }
        let next_pane = match &sheet.loaded {
            Some(loaded) => default_pane_for_mode(mode, loaded),
            None => match mode {
                CoordinatorModeKind::Custom => CustomizePane::CustomCoordinator,
                CoordinatorModeKind::Ghostex => CustomizePane::ExtraRules,
            },
        };
        sheet.pane = next_pane.clone();
        sheet.show_default_diff = false;
        sheet.saved_note = None;
        if next_pane.is_text_pane() {
            sheet.pending_text = Some(sheet.draft.text_for(&next_pane));
        }
    }
    cx.notify();
}

pub(super) fn build_customize_payload(sheet: &CustomizeSheet) -> Value {
    let scope_name = if sheet.scope_project_id.is_some() {
        "project"
    } else {
        "allProjects"
    };
    let mut section_overrides = Vec::new();
    if let Some(loaded) = &sheet.loaded {
        for section in &loaded.sections {
            if let Some(draft_text) = sheet.draft.section_texts.get(&section.id) {
                if draft_text.trim() != section.text.trim() {
                    let reset = draft_text.trim().is_empty()
                        || (!section.default_text.is_empty()
                            && draft_text.trim() == section.default_text.trim());
                    section_overrides.push(json!({
                        "section": section.id,
                        "text": draft_text.trim(),
                        "reset": reset,
                    }));
                }
            }
        }
    }
    let mut cust = json!({
        "scope": scope_name,
        "mode": sheet.draft.mode.as_str(),
        "customCoordinatorPrompt": sheet.draft.custom_coordinator_prompt.trim(),
        "workerRules": sheet.draft.worker_rules.trim(),
        "extraRules": sheet.draft.extra_rules.trim(),
        "guards": {
            "replyLengthCheck": sheet.draft.reply_length_check,
            "replyMaxLines": sheet.draft.reply_max_lines,
            "replyMaxChars": sheet.draft.reply_max_chars,
            "reminders": sheet.draft.reminders,
            "blockSubagents": sheet.draft.block_subagents,
        },
        "features": {
            "workItems": sheet.draft.work_items,
            "inboxAndPages": sheet.draft.inbox_and_pages,
            "autoHeal": sheet.draft.auto_heal,
        },
    });
    if let Some(pid) = &sheet.scope_project_id {
        cust["projectId"] = json!(pid);
    }
    if !section_overrides.is_empty() {
        cust["sectionOverrides"] = Value::Array(section_overrides);
    }
    cust
}

pub(super) fn send_customize<V: HasCustomizeCoordinator>(
    page: &mut V,
    params: Value,
    open_exported_dir: bool,
    status_note: Option<String>,
    cx: &mut Context<V>,
) {
    let store = page.settings_store().clone();
    let Some(sheet) = page.customize_coordinator().sheet.as_mut() else {
        return;
    };
    if sheet.saving {
        return;
    }
    sheet.saving = true;
    sheet.error = None;
    let this = cx.weak_entity();
    store_gxserver_rpc(
        &store,
        "/api/setCoordinatorPlaybook",
        params,
        RPC_TIMEOUT,
        move |result, cx| {
            let _ = this.update(cx, |page, cx| {
                let state = page.customize_coordinator();
                match result {
                    Ok(view) => {
                        let loaded = CustomizeLoaded::from_view(&view);
                        state.summary_badge = Some(loaded.summary_badge.clone());
                        state.old_copies = loaded.old_copies.clone();
                        let exported = view["exportedDir"]
                            .as_str()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string);
                        let saved_files: Vec<&str> = view["savedFiles"]
                            .as_array()
                            .map(|files| files.iter().filter_map(Value::as_str).collect())
                            .unwrap_or_default();
                        if let Some(sheet) = state.sheet.as_mut() {
                            sheet.saving = false;
                            let draft = CustomizeDraft::from_loaded(&loaded);
                            let keep_pane = match &sheet.pane {
                                CustomizePane::Section(id)
                                    if loaded.section(id).is_some()
                                        && draft.mode == CoordinatorModeKind::Ghostex =>
                                {
                                    sheet.pane.clone()
                                }
                                CustomizePane::ExtraRules
                                | CustomizePane::WorkerRules
                                | CustomizePane::Guards
                                    if draft.mode == CoordinatorModeKind::Ghostex =>
                                {
                                    sheet.pane.clone()
                                }
                                CustomizePane::CustomCoordinator
                                | CustomizePane::CustomWorker
                                | CustomizePane::FeaturesAndGuards
                                    if draft.mode == CoordinatorModeKind::Custom =>
                                {
                                    sheet.pane.clone()
                                }
                                CustomizePane::Preview => CustomizePane::Preview,
                                _ => default_pane_for_mode(draft.mode, &loaded),
                            };
                            let next_text = draft.text_for(&keep_pane);
                            sheet.pane = keep_pane.clone();
                            sheet.draft = draft;
                            sheet.loaded = Some(loaded);
                            if keep_pane.is_text_pane() {
                                sheet.pending_text = Some(next_text);
                            }
                            if !saved_files.is_empty() {
                                sheet.saved_note = Some(format!(
                                    "Switched to Ghostex's playbook. Old copies saved in {}.",
                                    saved_files.join(", ")
                                ));
                            } else if let Some(ref dir) = exported {
                                #[cfg(not(ghostex_web))]
                                if open_exported_dir {
                                    if let Ok(url) = gpui::http_client::Url::from_directory_path(
                                        std::path::Path::new(dir),
                                    ) {
                                        cx.open_url(url.as_str());
                                    }
                                }
                                #[cfg(ghostex_web)]
                                let _ = open_exported_dir;
                                sheet.saved_note = Some(format!(
                                    "Files ready in {dir} (coordinator.md, worker.md, extra.md). Edits reload automatically."
                                ));
                            } else {
                                sheet.saved_note = status_note.clone();
                            }
                        }
                    }
                    Err(message) => {
                        if let Some(sheet) = state.sheet.as_mut() {
                            sheet.saving = false;
                            sheet.error = Some(message);
                        }
                    }
                }
                cx.notify();
            });
        },
        cx,
    );
    cx.notify();
}

pub(super) fn save_all<V: HasCustomizeCoordinator>(page: &mut V, cx: &mut Context<V>) {
    let Some(sheet) = page.customize_coordinator().sheet.as_ref() else {
        return;
    };
    let cust = build_customize_payload(sheet);
    send_customize(
        page,
        json!({ "customize": cust }),
        false,
        Some("Saved. Running coordinators pick up changes on their next turn.".to_string()),
        cx,
    );
}

pub(super) fn export_files<V: HasCustomizeCoordinator>(page: &mut V, cx: &mut Context<V>) {
    let Some(sheet) = page.customize_coordinator().sheet.as_ref() else {
        return;
    };
    let mut cust = build_customize_payload(sheet);
    cust["exportFiles"] = json!(true);
    send_customize(page, json!({ "customize": cust }), true, None, cx);
}

pub(super) fn reload_files<V: HasCustomizeCoordinator>(page: &mut V, cx: &mut Context<V>) {
    let Some(sheet) = page.customize_coordinator().sheet.as_ref() else {
        return;
    };
    let mut cust = json!({
        "scope": if sheet.scope_project_id.is_some() { "project" } else { "allProjects" },
        "syncFromFiles": true,
    });
    if let Some(pid) = &sheet.scope_project_id {
        cust["projectId"] = json!(pid);
    }
    send_customize(
        page,
        json!({ "customize": cust }),
        false,
        Some("Reloaded markdown files from disk.".to_string()),
        cx,
    );
}

pub(super) fn reset_project_scope<V: HasCustomizeCoordinator>(page: &mut V, cx: &mut Context<V>) {
    let Some(pid) = page
        .customize_coordinator()
        .sheet
        .as_ref()
        .and_then(|s| s.scope_project_id.clone())
    else {
        return;
    };
    send_customize(
        page,
        json!({
            "customize": {
                "scope": "project",
                "projectId": pid,
                "resetProjectScope": true,
            }
        }),
        false,
        Some("Project reset. It now inherits All projects (default).".to_string()),
        cx,
    );
}

pub(super) fn reset_active_section<V: HasCustomizeCoordinator>(page: &mut V, cx: &mut Context<V>) {
    let (section_id, scope_project_id) = {
        let Some(sheet) = page.customize_coordinator().sheet.as_ref() else {
            return;
        };
        let CustomizePane::Section(id) = &sheet.pane else {
            return;
        };
        (id.clone(), sheet.scope_project_id.clone())
    };
    let mut entry = json!({
        "section": section_id,
        "reset": true,
        "scope": if scope_project_id.is_some() { "project" } else { "allProjects" },
    });
    if let Some(pid) = scope_project_id {
        entry["projectId"] = json!(pid);
    }
    send_customize(
        page,
        json!({ "sectionOverride": entry }),
        false,
        Some("Reset section to Ghostex's default.".to_string()),
        cx,
    );
}

pub(super) fn press_use_ghostex<V: HasCustomizeCoordinator>(page: &mut V, cx: &mut Context<V>) {
    let Some(sheet) = page.customize_coordinator().sheet.as_mut() else {
        return;
    };
    if sheet.switch_armed {
        sheet.switch_armed = false;
        send_customize(page, json!({ "retireOldCopies": true }), false, None, cx);
        return;
    }
    sheet.switch_armed = true;
    sheet.switch_generation += 1;
    let generation = sheet.switch_generation;
    cx.spawn(async move |page, cx| {
        cx.background_executor().timer(SWITCH_ARM_TIMEOUT).await;
        let _ = page.update(cx, |page, cx| disarm_switch(page, Some(generation), cx));
    })
    .detach();
    cx.notify();
}

pub(super) fn disarm_switch<V: HasCustomizeCoordinator>(
    page: &mut V,
    generation: Option<u64>,
    cx: &mut Context<V>,
) {
    if let Some(sheet) = page.customize_coordinator().sheet.as_mut()
        && sheet.switch_armed
        && generation.is_none_or(|armed_at| armed_at == sheet.switch_generation)
    {
        sheet.switch_armed = false;
        cx.notify();
    }
}

pub(super) fn apply_pending_text<V: HasCustomizeCoordinator>(
    page: &mut V,
    window: &mut Window,
    cx: &mut Context<V>,
) {
    let Some(sheet) = page.customize_coordinator().sheet.as_mut() else {
        return;
    };
    if !sheet.pane.is_text_pane() {
        return;
    }
    let Some(text) = sheet.pending_text.take() else {
        return;
    };
    if let Some((input, _)) = &sheet.input {
        let input = input.clone();
        input.update(cx, |input, cx| input.set_value(text, window, cx));
        return;
    }
    let input = cx.new(|cx| {
        TextareaState::new(window, cx)
            .auto_grow(10, 18)
            .placeholder("Write instructions here...")
            .default_value(text)
    });
    let subscription = cx.subscribe_in(
        &input,
        window,
        |page: &mut V, input, event: &InputEvent, _window, cx| {
            if matches!(event, InputEvent::Change) {
                let value = input.read(cx).value().to_string();
                if let Some(sheet) = page.customize_coordinator().sheet.as_mut() {
                    let pane = sheet.pane.clone();
                    sheet.draft.set_text_for(&pane, value);
                    sheet.saved_note = None;
                }
                cx.notify();
            }
        },
    );
    if let Some(sheet) = page.customize_coordinator().sheet.as_mut() {
        sheet.input = Some((input, subscription));
    }
}

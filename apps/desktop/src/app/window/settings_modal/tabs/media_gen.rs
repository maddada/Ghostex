//! Settings > Media Gen (id `mediaGen`): main computer selection, Direct API keys (OpenRouter,
//! Google AI Studio, fal.ai — sealed in Vault or 1Password `op://`), subscription worker toggles
//! (Antigravity `agy`, Codex `codex`), Main + Secondary fallback default models per kind (Image,
//! Edit, Video, Audio), per-call video model prompt toggle, and spending guardrails ($0.25 / $5.00).

use super::super::super::native_modal_kit::*;
use super::super::catalog::SettingOption;
use super::super::fields::{
    ButtonVariant, ComputerDropdownLook, ComputerOption, FieldStates, ListItemStatus, RowSpec,
    SettingsPage, computer_dropdown, setting_row, settings_button,
    settings_list_item_wrapped_with_status, settings_section, settings_select, settings_text_input,
    switch_control,
};
use super::super::model::SettingsTabId;
use super::super::page::{PageBlock, settings_page};
use super::super::palette::SettingsPalette;
use super::super::store::{SettingsStore, store_gxserver_rpc};
use super::extensions::place::{extension_place, open_button};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AnyView, App, AppContext as _, Context, Div, Entity, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Window, div, px,
};
use gpui_component::input::InputState;
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};
use std::time::Duration;

const READ_TIMEOUT: Duration = Duration::from_secs(15);
const SAVE_KEY_TIMEOUT: Duration = Duration::from_secs(90);
const SAVE_CFG_TIMEOUT: Duration = Duration::from_secs(20);

const API_PROVIDERS: [(&str, &str, &str); 3] = [
    (
        "openrouter",
        "OpenRouter",
        "sk-or-... or op://vault/item/field",
    ),
    (
        "gemini",
        "Google AI Studio",
        "AIza... or op://vault/item/field",
    ),
    (
        "fal",
        "fal.ai",
        "key_id:key_secret or op://vault/item/field",
    ),
];

pub(crate) fn media_gen_tab_view(
    store: &Entity<SettingsStore>,
    window: &mut Window,
    cx: &mut App,
) -> AnyView {
    cx.new(|cx| MediaGenTab::new(store.clone(), window, cx))
        .into()
}

struct KeyRowState {
    provider_id: &'static str,
    input: Entity<InputState>,
    busy: bool,
    note: Option<(bool, String)>,
}

pub(crate) struct MediaGenTab {
    store: Entity<SettingsStore>,
    fields: FieldStates,
    snapshot: Option<Value>,
    loading: bool,
    read_error: Option<String>,
    keys: Vec<KeyRowState>,
    custom_image_primary: Entity<InputState>,
    custom_edit_primary: Entity<InputState>,
    custom_video_primary: Entity<InputState>,
    custom_audio_primary: Entity<InputState>,
    confirm_above_input: Entity<InputState>,
    daily_cap_input: Entity<InputState>,
    output_dir_input: Entity<InputState>,
    inputs_synced: bool,
    saving_config: bool,
    config_note: Option<(bool, String)>,
    was_active: bool,
}

impl SettingsPage for MediaGenTab {
    fn settings_store(&self) -> &Entity<SettingsStore> {
        &self.store
    }

    fn field_states(&mut self) -> &mut FieldStates {
        &mut self.fields
    }
}

fn text_field(v: &Value, key: &str) -> String {
    v.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .to_string()
}

fn flag_field(v: &Value, key: &str) -> bool {
    v.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn model_spec_of(v: Option<&Value>) -> String {
    let Some(obj) = v.and_then(Value::as_object) else {
        return String::new();
    };
    let p = obj.get("provider").and_then(Value::as_str).unwrap_or("");
    let m = obj.get("model").and_then(Value::as_str).unwrap_or("");
    if p.is_empty() || m.is_empty() {
        String::new()
    } else {
        format!("{p}:{m}")
    }
}

impl MediaGenTab {
    fn new(store: Entity<SettingsStore>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |page: &mut Self, store, cx| {
            let active = store.read(cx).active_tab() == SettingsTabId::MediaGen;
            if active && !page.was_active {
                page.reload(cx);
            }
            page.was_active = active;
            cx.notify();
        })
        .detach();

        let keys = API_PROVIDERS
            .into_iter()
            .map(|(id, _, placeholder)| KeyRowState {
                provider_id: id,
                input: cx.new(|cx| {
                    InputState::new(window, cx)
                        .masked(true)
                        .placeholder(placeholder)
                }),
                busy: false,
                note: None,
            })
            .collect();

        let mk_input = |placeholder: &'static str, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
        };

        let mut page = Self {
            store,
            fields: FieldStates::default(),
            snapshot: None,
            loading: false,
            read_error: None,
            keys,
            custom_image_primary: mk_input(
                "Or type provider:model (e.g. openrouter:...)",
                window,
                cx,
            ),
            custom_edit_primary: mk_input("Or type provider:model for editing", window, cx),
            custom_video_primary: mk_input("Or type provider:model for video", window, cx),
            custom_audio_primary: mk_input("Or type provider:model for audio", window, cx),
            confirm_above_input: mk_input("0.25", window, cx),
            daily_cap_input: mk_input("5.00", window, cx),
            output_dir_input: mk_input("Default (~/.ghostex/media/files)", window, cx),
            inputs_synced: false,
            saving_config: false,
            config_note: None,
            was_active: true,
        };
        page.reload(cx);
        page
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        if !self.store.read(cx).request().gxserver_rpc_available {
            self.read_error = Some("Ghostex's background service is not reachable.".to_string());
            cx.notify();
            return;
        }
        self.loading = true;
        self.read_error = None;
        let this = cx.weak_entity();
        store_gxserver_rpc(
            &self.store.clone(),
            "/api/readMediaGen",
            json!({}),
            READ_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    page.loading = false;
                    match result {
                        Ok(value) => {
                            page.snapshot = Some(value);
                            page.inputs_synced = false;
                            page.read_error = None;
                        }
                        Err(err) => {
                            page.read_error = Some(err);
                        }
                    }
                    cx.notify();
                });
            },
            cx,
        );
    }

    fn sync_inputs_if_needed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.inputs_synced {
            return;
        }
        let Some(ref snap) = self.snapshot else {
            return;
        };
        self.inputs_synced = true;
        let confirm = snap
            .pointer("/config/confirmAboveUsd")
            .and_then(Value::as_f64)
            .unwrap_or(0.25);
        let daily = snap
            .pointer("/config/dailyCapUsd")
            .and_then(Value::as_f64)
            .unwrap_or(5.0);
        let out_dir = snap
            .pointer("/config/outputDir")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();

        self.confirm_above_input
            .update(cx, |i, cx| i.set_value(format!("{confirm:.2}"), window, cx));
        self.daily_cap_input
            .update(cx, |i, cx| i.set_value(format!("{daily:.2}"), window, cx));
        self.output_dir_input
            .update(cx, |i, cx| i.set_value(out_dir, window, cx));
    }

    fn save_api_key(
        &mut self,
        provider_id: &'static str,
        remove: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(row) = self.keys.iter_mut().find(|k| k.provider_id == provider_id) else {
            return;
        };
        let raw_key = row.input.read(cx).value().to_string();
        if !remove && raw_key.trim().is_empty() {
            row.note = Some((
                false,
                "Paste an API key or op:// reference first.".to_string(),
            ));
            cx.notify();
            return;
        }
        row.busy = true;
        row.note = Some((
            true,
            if remove {
                "Removing key...".to_string()
            } else {
                "Checking key with provider...".to_string()
            },
        ));
        if !remove {
            row.input
                .update(cx, |input, cx| input.set_value(String::new(), window, cx));
        }
        cx.notify();

        let params = if remove {
            json!({ "provider": provider_id, "remove": true })
        } else {
            json!({ "provider": provider_id, "apiKey": raw_key.trim() })
        };
        let this = cx.weak_entity();
        store_gxserver_rpc(
            &self.store.clone(),
            "/api/setMediaGenKey",
            params,
            SAVE_KEY_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    if let Some(row) = page.keys.iter_mut().find(|k| k.provider_id == provider_id) {
                        row.busy = false;
                        match result {
                            Ok(val) => {
                                let detail = val
                                    .get("detail")
                                    .and_then(Value::as_str)
                                    .unwrap_or("Saved.")
                                    .to_string();
                                row.note = Some((true, detail));
                            }
                            Err(err) => {
                                row.note = Some((false, err));
                            }
                        }
                    }
                    page.reload(cx);
                });
            },
            cx,
        );
    }

    fn save_config_patch(&mut self, patch: Value, ok_msg: &'static str, cx: &mut Context<Self>) {
        self.saving_config = true;
        self.config_note = None;
        cx.notify();
        let this = cx.weak_entity();
        store_gxserver_rpc(
            &self.store.clone(),
            "/api/setMediaGenConfig",
            patch,
            SAVE_CFG_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    page.saving_config = false;
                    match result {
                        Ok(_) => {
                            page.config_note = Some((true, ok_msg.to_string()));
                            page.reload(cx);
                        }
                        Err(err) => {
                            page.config_note = Some((false, err));
                            cx.notify();
                        }
                    }
                });
            },
            cx,
        );
    }

    fn set_main_computer(&mut self, pick: String, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        store_gxserver_rpc(
            &self.store.clone(),
            "/api/setMediaMainComputer",
            json!({ "pick": pick }),
            SAVE_CFG_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    if let Err(err) = result {
                        page.store.update(cx, |store, cx| {
                            store.toast("error", "Couldn't change the main computer", &err, cx)
                        });
                    }
                    page.reload(cx);
                });
            },
            cx,
        );
    }

    fn model_options(&self, kind: &str, include_none: bool) -> Vec<SettingOption> {
        let mut opts = vec![SettingOption {
            label: if include_none {
                "None (no fallback)".to_string()
            } else if kind == "video" {
                "Unset (ask with options)".to_string()
            } else {
                "Unset (ask on first use)".to_string()
            },
            value: String::new(),
        }];
        let Some(ref snap) = self.snapshot else {
            return opts;
        };
        let ready_set: std::collections::HashSet<String> = snap["providers"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|p| flag_field(p, "ready"))
            .map(|p| text_field(p, "id"))
            .collect();

        if let Some(models) = snap["models"].as_array() {
            for m in models {
                let supports = m["kinds"]
                    .as_array()
                    .is_some_and(|ks| ks.iter().any(|k| k.as_str() == Some(kind)));
                if !supports {
                    continue;
                }
                let spec = text_field(m, "spec");
                let label = text_field(m, "label");
                let price = text_field(m, "priceLabel");
                let prov = text_field(m, "provider");
                let ready_tag = if ready_set.contains(&prov) {
                    ""
                } else {
                    " [not configured]"
                };
                opts.push(SettingOption {
                    label: format!("{label} · {price}{ready_tag}"),
                    value: spec,
                });
            }
        }
        opts
    }

    fn main_computer_section(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let main = self
            .snapshot
            .as_ref()
            .and_then(|s| s.get("mediaMain"))
            .filter(|m| m.is_object())?
            .clone();
        let choices = main["choices"].as_array().cloned().unwrap_or_default();
        let sync_main = main
            .get("syncMain")
            .filter(|s| s.is_object())
            .map(|s| text_field(s, "name"))
            .unwrap_or_else(|| "this computer".to_string());

        let mut options = vec![ComputerOption::choice(
            "auto",
            format!("Auto ({sync_main})"),
        )];
        // This computer first, whatever the answer's order is.
        options.push(ComputerOption {
            id: "this".to_string(),
            name: crate::host_name::local_computer_name(),
            icon: Some(crate::app::gx_chat::session_directory::machine_icon(
                ghostex_gx_core::LOCAL_MACHINE_ID,
            )),
            this_computer: true,
            unavailable: None,
        });
        for choice in choices
            .iter()
            .filter(|choice| !flag_field(choice, "thisComputer"))
        {
            let id = text_field(choice, "serverId");
            // One that is away can still be picked, as before, so it is named, not greyed.
            let name = text_field(choice, "name");
            options.push(ComputerOption {
                name: if flag_field(choice, "connected") {
                    name
                } else {
                    format!("{name} (offline)")
                },
                icon: Some(crate::app::gx_chat::session_directory::computer_icon(&id)),
                this_computer: false,
                unavailable: None,
                id,
            });
        }
        let value = match text_field(&main, "pick").as_str() {
            "computer" if flag_field(&main, "thisComputer") => "this".to_string(),
            "computer" => text_field(&main, "serverId"),
            other => other.to_string(),
        };
        let status = match text_field(&main, "state").as_str() {
            "paused" | "older" => ListItemStatus::Warning,
            _ => ListItemStatus::Success,
        };
        let control = if choices.len() > 1 || !flag_field(&main, "thisComputer") {
            Some(computer_dropdown(
                p,
                "media-gen-main-computer",
                options,
                &value,
                ComputerDropdownLook::fixed(220.0),
                |page: &mut Self, pick, _w, cx| page.set_main_computer(pick, cx),
                window,
                cx,
            ))
        } else {
            None
        };
        let msg = text_field(&main, "message");
        let rows = vec![settings_list_item_wrapped_with_status(
            p,
            status,
            "Main computer for Media Gen",
            div()
                .text_size(px(12.5))
                .text_color(hsla(p.muted))
                .child(msg)
                .into_any_element(),
            control,
        )];
        settings_section(
            p,
            "Main computer",
            Some(
                "Keys, default models, spending limits, and your unified gallery live once on the main computer."
                    .into(),
            ),
            None,
            rows,
        )
    }

    fn providers_section(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let providers = self
            .snapshot
            .as_ref()
            .and_then(|s| s.get("providers"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        let mut rows: Vec<AnyElement> = Vec::new();

        // Direct API providers (OpenRouter, Google AI Studio, fal.ai)
        for (idx, (prov_id, prov_label, _)) in API_PROVIDERS.into_iter().enumerate() {
            let info = providers
                .iter()
                .find(|entry| text_field(entry, "id") == prov_id);
            let configured = info.is_some_and(|i| flag_field(i, "configured"));
            let unreadable = info.is_some_and(|i| flag_field(i, "unreadable"));
            let badge = info
                .map(|i| text_field(i, "costBadge"))
                .unwrap_or_else(|| "Costs money per use".to_string());
            let detail_text = info
                .map(|i| text_field(i, "detail"))
                .unwrap_or_else(|| "Not set".to_string());
            let status = if unreadable {
                ListItemStatus::Warning
            } else if configured {
                ListItemStatus::Success
            } else {
                ListItemStatus::Neutral
            };

            let key_input = self.keys[idx].input.clone();
            let busy = self.keys[idx].busy;
            let note = self.keys[idx].note.clone();

            let input_el = settings_text_input(p, &key_input, Some(230.0), true, window, cx);
            let save_btn = settings_button(
                p,
                SharedString::from(format!("media-save-{prov_id}")),
                if busy {
                    "Checking..."
                } else if configured {
                    "Update & Test"
                } else {
                    "Save & Test"
                },
                None,
                ButtonVariant::Primary,
                busy,
                None,
                move |page: &mut Self, window, cx| page.save_api_key(prov_id, false, window, cx),
                cx,
            );
            let mut controls = h_flex()
                .max_w_full()
                .flex_wrap()
                .justify_end()
                .gap(px(8.0))
                .items_center()
                .child(input_el)
                .child(save_btn);
            if configured || unreadable {
                controls = controls.child(settings_button(
                    p,
                    SharedString::from(format!("media-rm-{prov_id}")),
                    "Remove",
                    None,
                    ButtonVariant::Ghost,
                    busy,
                    None,
                    move |page: &mut Self, window, cx| page.save_api_key(prov_id, true, window, cx),
                    cx,
                ));
            }

            let detail = v_flex()
                .gap(px(4.0))
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(hsla(p.muted))
                        .child(format!("{badge} · {detail_text}")),
                )
                .when_some(note, |el, (ok, msg)| {
                    el.child(
                        div()
                            .text_size(px(12.0))
                            .text_color(hsla(if ok {
                                p.modal.success
                            } else {
                                p.modal.destructive
                            }))
                            .child(msg),
                    )
                })
                .into_any_element();

            rows.push(settings_list_item_wrapped_with_status(
                p,
                status,
                prov_label,
                detail,
                Some(controls.into_any_element()),
            ));
        }

        // Subscription workers (Antigravity agy & OpenAI codex)
        for (prov_id, prov_label, cfg_key) in [
            (
                "antigravity",
                "Antigravity worker (agy)",
                "antigravityEnabled",
            ),
            ("codex", "Codex worker (codex)", "codexEnabled"),
        ] {
            let info = providers
                .iter()
                .find(|entry| text_field(entry, "id") == prov_id);
            let ready = info.is_some_and(|i| flag_field(i, "ready"));
            let installed = info.is_some_and(|i| flag_field(i, "configured"));
            let enabled = info.map(|i| flag_field(i, "enabled")).unwrap_or(true);
            let detail_text = info
                .map(|i| text_field(i, "detail"))
                .unwrap_or_else(|| "Checking CLI...".to_string());
            let badge = info
                .map(|i| text_field(i, "costBadge"))
                .unwrap_or_else(|| "Included in your plan".to_string());
            let status = if ready {
                ListItemStatus::Success
            } else if installed {
                ListItemStatus::Neutral
            } else {
                ListItemStatus::Warning
            };
            let sw = switch_control(
                p,
                SharedString::from(format!("media-worker-{prov_id}")),
                prov_label,
                enabled,
                self.saving_config,
                None,
                move |page: &mut Self, next, _w, cx| {
                    page.save_config_patch(
                        json!({ cfg_key: next }),
                        "Updated subscription worker setting.",
                        cx,
                    );
                },
                cx,
            );
            let (sw_el, _) = sw.into_row_parts();
            let detail = div()
                .text_size(px(12.5))
                .text_color(hsla(p.muted))
                .child(format!("{badge} · {detail_text}"))
                .into_any_element();
            rows.push(settings_list_item_wrapped_with_status(
                p,
                status,
                prov_label,
                detail,
                Some(sw_el),
            ));
        }

        settings_section(
            p,
            "Providers & API keys",
            Some(
                "API keys are sealed in Ghostex Vault (or read from 1Password op:// references) on the main computer and are never visible to agents."
                    .into(),
            ),
            None,
            rows,
        )
    }

    fn defaults_section(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let snap = self.snapshot.clone().unwrap_or(Value::Null);
        let mut rows: Vec<AnyElement> = Vec::new();

        for (kind, title, custom_input) in [
            (
                "image",
                "Image generation",
                self.custom_image_primary.clone(),
            ),
            ("edit", "Image editing", self.custom_edit_primary.clone()),
            (
                "video",
                "Video generation",
                self.custom_video_primary.clone(),
            ),
            (
                "audio",
                "Audio generation",
                self.custom_audio_primary.clone(),
            ),
        ] {
            // A main computer from before sound keeps no models for it.
            if snap.pointer(&format!("/config/{kind}")).is_none() {
                continue;
            }
            let cur_primary = model_spec_of(snap.pointer(&format!("/config/{kind}/primary")));
            let cur_secondary = model_spec_of(snap.pointer(&format!("/config/{kind}/secondary")));

            let mut primary_opts = self.model_options(kind, false);
            if !cur_primary.is_empty() && !primary_opts.iter().any(|o| o.value == cur_primary) {
                primary_opts.push(SettingOption {
                    label: format!("Custom: {cur_primary}"),
                    value: cur_primary.clone(),
                });
            }
            let mut secondary_opts = self.model_options(kind, true);
            if !cur_secondary.is_empty() && !secondary_opts.iter().any(|o| o.value == cur_secondary)
            {
                secondary_opts.push(SettingOption {
                    label: format!("Custom: {cur_secondary}"),
                    value: cur_secondary.clone(),
                });
            }

            let primary_sel = settings_select(
                self,
                p,
                SharedString::from(format!("media-primary-{kind}")),
                &primary_opts,
                &cur_primary,
                Some(270.0),
                self.saving_config,
                None,
                move |page: &mut Self, picked, _w, cx| {
                    let val = if picked.is_empty() {
                        Value::Null
                    } else {
                        json!(picked)
                    };
                    page.save_config_patch(
                        json!({ "kind": kind, "primary": val }),
                        "Saved main model.",
                        cx,
                    );
                },
                window,
                cx,
            );
            let secondary_sel = settings_select(
                self,
                p,
                SharedString::from(format!("media-secondary-{kind}")),
                &secondary_opts,
                &cur_secondary,
                Some(270.0),
                self.saving_config,
                None,
                move |page: &mut Self, picked, _w, cx| {
                    let val = if picked.is_empty() {
                        Value::Null
                    } else {
                        json!(picked)
                    };
                    page.save_config_patch(
                        json!({ "kind": kind, "secondary": val }),
                        "Saved secondary fallback model.",
                        cx,
                    );
                },
                window,
                cx,
            );

            let custom_el = settings_text_input(p, &custom_input, Some(220.0), true, window, cx);
            let custom_input_for_btn = custom_input.clone();
            let set_custom_btn = settings_button(
                p,
                SharedString::from(format!("media-custom-btn-{kind}")),
                "Use custom",
                None,
                ButtonVariant::Secondary,
                self.saving_config,
                None,
                move |page: &mut Self, _w, cx| {
                    let raw = custom_input_for_btn.read(cx).value().trim().to_string();
                    if raw.is_empty() {
                        return;
                    }
                    page.save_config_patch(
                        json!({ "kind": kind, "primary": raw }),
                        "Saved custom main model.",
                        cx,
                    );
                },
                cx,
            );

            let detail =
                v_flex()
                    .gap(px(8.0))
                    .child(div().text_size(px(12.5)).text_color(hsla(p.muted)).child(
                        "Main runs first; if it fails, Ghostex automatically tries Secondary.",
                    ))
                    .child(
                        h_flex()
                            .gap(px(10.0))
                            .flex_wrap()
                            .items_center()
                            .child(
                                v_flex()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(hsla(p.muted))
                                            .child("Main model"),
                                    )
                                    .child(primary_sel),
                            )
                            .child(
                                v_flex()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(hsla(p.muted))
                                            .child("Secondary fallback"),
                                    )
                                    .child(secondary_sel),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap(px(8.0))
                            .flex_wrap()
                            .items_center()
                            .child(custom_el)
                            .child(set_custom_btn),
                    )
                    .into_any_element();

            rows.push(settings_list_item_wrapped_with_status(
                p,
                if cur_primary.is_empty() {
                    ListItemStatus::Neutral
                } else {
                    ListItemStatus::Success
                },
                title,
                detail,
                None,
            ));
        }

        // Video ask-every-time switch
        let video_ask = snap
            .pointer("/config/videoAskBeforePick")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let sw = switch_control(
            p,
            "media-video-ask-each-time",
            "Ask which video model to use each time",
            video_ask,
            self.saving_config,
            None,
            |page: &mut Self, next, _w, cx| {
                page.save_config_patch(
                    json!({ "videoAskBeforePick": next }),
                    "Saved video picker setting.",
                    cx,
                );
            },
            cx,
        );
        let (sw_el, _) = sw.into_row_parts();
        rows.push(settings_list_item_wrapped_with_status(
            p,
            if video_ask {
                ListItemStatus::Success
            } else {
                ListItemStatus::Neutral
            },
            "Ask which video model each time (recommended)",
            div()
                .text_size(px(12.5))
                .text_color(hsla(p.muted))
                .child("Because video quality and price vary widely across OpenRouter, fal.ai, and Google AI Studio, show options with prices in chat before generating.")
                .into_any_element(),
            Some(sw_el),
        ));

        settings_section(
            p,
            "Default models (Main & Secondary fallback)",
            Some(
                "Leave unset to have Ghostex ask you in chat on first use (with options + write-your-own) and save your pick."
                    .into(),
            ),
            None,
            rows,
        )
    }

    fn spending_section(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let today_spend = self
            .snapshot
            .as_ref()
            .and_then(|s| s.get("todaySpendUsd"))
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let daily_cap = self
            .snapshot
            .as_ref()
            .and_then(|s| s.pointer("/config/dailyCapUsd"))
            .and_then(Value::as_f64)
            .unwrap_or(5.0);
        let total_items = self
            .snapshot
            .as_ref()
            .and_then(|s| s.get("totalCount"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let effective_dir = self
            .snapshot
            .as_ref()
            .and_then(|s| s.get("effectiveOutputDir"))
            .and_then(Value::as_str)
            .unwrap_or("~/.ghostex/media/files")
            .to_string();

        let confirm_el =
            settings_text_input(p, &self.confirm_above_input, Some(96.0), true, window, cx);
        let cap_el = settings_text_input(p, &self.daily_cap_input, Some(96.0), true, window, cx);
        let out_el = settings_text_input(p, &self.output_dir_input, Some(280.0), true, window, cx);

        let save_btn = settings_button(
            p,
            "media-save-guardrails",
            if self.saving_config {
                "Saving..."
            } else {
                "Save limits & folder"
            },
            None,
            ButtonVariant::Primary,
            self.saving_config,
            None,
            |page: &mut Self, _w, cx| {
                let confirm: f64 = page
                    .confirm_above_input
                    .read(cx)
                    .value()
                    .trim()
                    .trim_start_matches('$')
                    .parse()
                    .unwrap_or(0.25);
                let daily: f64 = page
                    .daily_cap_input
                    .read(cx)
                    .value()
                    .trim()
                    .trim_start_matches('$')
                    .parse()
                    .unwrap_or(5.0);
                let out_raw = page.output_dir_input.read(cx).value().trim().to_string();
                let out_val = if out_raw.is_empty() {
                    Value::Null
                } else {
                    json!(out_raw)
                };
                page.save_config_patch(
                    json!({
                        "confirmAboveUsd": confirm,
                        "dailyCapUsd": daily,
                        "outputDir": out_val,
                    }),
                    "Saved spending guardrails and save folder.",
                    cx,
                );
            },
            cx,
        );

        let rows = vec![
            settings_list_item_wrapped_with_status(
                p,
                if today_spend >= daily_cap && daily_cap > 0.0 {
                    ListItemStatus::Warning
                } else {
                    ListItemStatus::Success
                },
                "Paid spend guardrails",
                v_flex()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(hsla(p.muted))
                            .child(format!(
                                "Today's paid spend: ${today_spend:.2} of ${daily_cap:.2} daily cap ({total_items} items in main gallery). Antigravity and Codex workers count as $0."
                            )),
                    )
                    .child(
                        h_flex()
                            .gap(px(14.0))
                            .flex_wrap()
                            .items_end()
                            .child(
                                v_flex()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(hsla(p.muted))
                                            .child("Confirm single call above ($)"),
                                    )
                                    .child(confirm_el),
                            )
                            .child(
                                v_flex()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(hsla(p.muted))
                                            .child("Daily spending cap ($)"),
                                    )
                                    .child(cap_el),
                            ),
                    )
                    .into_any_element(),
                None,
            ),
            settings_list_item_wrapped_with_status(
                p,
                ListItemStatus::Neutral,
                "Gallery save folder (on main computer)",
                v_flex()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(hsla(p.muted))
                            .child(format!("Currently saving to: {effective_dir}")),
                    )
                    .child(h_flex().gap(px(8.0)).items_center().child(out_el).child(save_btn))
                    .when_some(self.config_note.clone(), |el, (ok, msg)| {
                        el.child(
                            div()
                                .text_size(px(12.0))
                                .text_color(hsla(if ok {
                                    p.modal.success
                                } else {
                                    p.modal.destructive
                                }))
                                .child(msg),
                        )
                    })
                    .into_any_element(),
                None,
            ),
        ];

        settings_section(
            p,
            "Spending guardrails & gallery",
            Some(
                "All generations from every computer are saved in the main computer's Media Gen gallery (open Media Gen from the left rail)."
                    .into(),
            ),
            None,
            rows,
        )
    }
}

impl Render for MediaGenTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_inputs_if_needed(window, cx);
        let p = self.store.read(cx).palette();
        let mut blocks: Vec<PageBlock> = Vec::new();

        if let Some(ref err) = self.read_error {
            blocks.push(PageBlock::plain(
                div()
                    .p(px(12.0))
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(hsla(p.modal.destructive))
                    .text_size(px(12.5))
                    .text_color(hsla(p.modal.destructive))
                    .child(err.clone()),
            ));
        }

        if let Some((message, line)) = extension_place(self, "mediaGen", cx) {
            let open = open_button(&p, "media-gen-open", message, cx);
            let spec = RowSpec::new("Media Gen")
                .description("Your gallery, and where you make a picture, video or sound.")
                .hint(line);
            let row = setting_row(&p, "mediaGenOpen", spec, None, open, cx);
            blocks.extend(
                settings_section(&p, "", None, None, vec![row])
                    .map(|section| PageBlock::section("mediaGenOpen", section)),
            );
        }

        if let Some(sec) = self.main_computer_section(&p, window, cx) {
            blocks.push(PageBlock::section("mediaGenMainComputer", sec));
        }
        if let Some(sec) = self.providers_section(&p, window, cx) {
            blocks.push(PageBlock::section("mediaGenProviders", sec));
        }
        if let Some(sec) = self.defaults_section(&p, window, cx) {
            blocks.push(PageBlock::section("mediaGenDefaults", sec));
        }
        if let Some(sec) = self.spending_section(&p, window, cx) {
            blocks.push(PageBlock::section("mediaGenSpending", sec));
        }

        settings_page(&self.store, SettingsTabId::MediaGen, &p, blocks, cx)
    }
}

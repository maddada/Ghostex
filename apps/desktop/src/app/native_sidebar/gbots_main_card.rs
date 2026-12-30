//! The GBots space's main computer: the "On <computer>" pill in its header, whose menu picks the
//! main computer, and one card at its top: pick your main computer, move your GBots there, the
//! move's progress, and the move done.
//!
//! CDXC:GBots 2026-12-10 DECISION in server/src/gbots/main_computer/mod.rs (the main computer, the
//! card asking before a move, a GBot finishing its reply first, waiting for a computer that is off).
//! A pick that changes settings on another computer is asked in Settings > Sync, with the list of
//! what changes (CDXC:SettingsSync 2026-12-28 DECISION in settings_modal/tabs/sync/turn_on.rs).
//! SEE-ALSO: apps/mobile/app/src/components/sessions/GbotsMainCard.tsx (the phone's same card).

use std::sync::Mutex;
use std::time::Duration;

use web_time::Instant;

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    StatefulInteractiveElement, Styled, div, px,
};
use gpui_component::{ElementExt as _, h_flex, v_flex};
use serde_json::{Value, json};

use super::appearance::SidebarAppearance;
use super::gbots_rows::gbots_command;
use crate::GhostexGpuiApp;
use crate::app::helpers::*;
use crate::app::window::settings_modal::tabs::sync::turn_on::WhatChanges;

/// How long the card trusts gxserver's last answer; shorter while a move runs.
const FRESH: Duration = Duration::from_secs(20);
const FRESH_MOVING: Duration = Duration::from_secs(3);

#[derive(Default)]
struct MainCardState {
    status: Option<Value>,
    at: Option<Instant>,
    asking: bool,
}

static STATE: Mutex<Option<MainCardState>> = Mutex::new(None);

fn with_state<R>(change: impl FnOnce(&mut MainCardState) -> R) -> R {
    let mut guard = STATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    change(guard.get_or_insert_with(MainCardState::default))
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn plural(count: u64, word: &str) -> String {
    if count == 1 {
        format!("1 {word}")
    } else {
        format!("{count} {word}s")
    }
}

/// The computers to pick from, the main one checked.
fn pick_menu(status: &Value) -> Value {
    let main = text(&status["main"], "serverId");
    let items: Vec<Value> = status["computers"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|computer| {
            let label = if computer["thisComputer"] == true {
                format!("{} (this computer)", text(computer, "name"))
            } else {
                text(computer, "name").to_string()
            };
            json!({
                "label": label,
                "icon": "device-desktop",
                "checked": text(computer, "serverId") == main,
                "disabled": computer["connected"] != true && computer["thisComputer"] != true,
                "command": gbots_command("mainPick", json!({ "serverId": text(computer, "serverId") })),
            })
        })
        .collect();
    Value::Array(items)
}

/// One button of the card (the sidebar cards' look, with a label of its own).
fn button(
    id: impl Into<gpui::ElementId>,
    label: String,
    primary: bool,
    appearance: &SidebarAppearance,
) -> gpui::Stateful<gpui::Div> {
    let scale = appearance.scale;
    let color = if primary {
        appearance.foreground
    } else {
        appearance.muted
    };
    let button = h_flex()
        .id(id)
        .h(px(24.0 * scale))
        .px(px(9.0 * scale))
        .rounded(px(6.0 * scale))
        .text_size(px(12.0 * scale))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(color)
        .cursor_pointer()
        .hover(|button| button.bg(appearance.hover));
    if primary {
        button
            .bg(appearance.foreground.opacity(0.08))
            .border_1()
            .border_color(appearance.foreground.opacity(0.12))
            .child(label)
    } else {
        button.child(label)
    }
}

/// The main computer was picked in Settings: the card's answer is from before it.
pub(crate) fn forget_main_computer() {
    with_state(|state| state.at = None);
}

impl GhostexGpuiApp {
    /// gxserver's main computer answer (`/api/gbots` `main`), asked again when it is stale.
    pub(crate) fn native_gbots_main_status(&self, cx: &mut gpui::Context<Self>) -> Option<Value> {
        with_state(|state| {
            let moving = state
                .status
                .as_ref()
                .is_some_and(|status| status["move"].is_object());
            let fresh = if moving { FRESH_MOVING } else { FRESH };
            if !state.asking && state.at.is_none_or(|at| at.elapsed() > fresh) {
                state.asking = true;
                self.ask_native_gbots_main(json!({ "op": "main" }), cx);
            }
            state.status.clone()
        })
    }

    fn ask_native_gbots_main(&self, params: Value, cx: &mut gpui::Context<Self>) {
        // A plain read that fails (a computer from before main computers) shows nothing; only a
        // pick or a move the user asked for says why it failed.
        let user_action = params["op"] != "main";
        let title = if params["op"] == "mainPick" {
            "Main computer not changed"
        } else {
            "GBots not moved"
        };
        cx.spawn(async move |this, cx| {
            let picked = text(&params, "serverId").to_string();
            let result = crate::app::gx_store::gx_rpc(None, "/api/gbots", params).await;
            // Something would change by now after all: nothing was picked.
            let asks = result
                .as_ref()
                .is_ok_and(|answer| answer.get("lookAgain").is_some());
            let failure = result
                .as_ref()
                .err()
                .filter(|_| user_action)
                .map(|error| error.message.clone());
            with_state(|state| {
                state.asking = false;
                state.at = Some(Instant::now());
                if let Ok(status) = result
                    && !asks
                {
                    state.status = Some(status);
                }
            });
            let _ = this.update(cx, |app, cx| {
                if asks {
                    app.ask_about_main_computer(&picked, cx);
                }
                if let Some(message) = failure {
                    app.dispatch_gpui_app_modal_toast("warning", title, &message, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// `{ type: "gbots", op: "main…" }` from the card and the pill's menu: sent to this computer's
    /// gxserver, which passes it to the main computer when that is another one.
    pub(crate) fn run_native_gbots_main_command(
        &mut self,
        command: &Value,
        cx: &mut gpui::Context<Self>,
    ) {
        let mut params = command.clone();
        if let Some(params) = params.as_object_mut() {
            params.remove("type");
        }
        if params["op"] == "mainPick" {
            self.pick_native_gbots_main(params, cx);
            return;
        }
        with_state(|state| state.asking = true);
        self.ask_native_gbots_main(params, cx);
    }

    /// Opens Settings > Sync with the question whether `server_id` becomes the main computer.
    fn ask_about_main_computer(&mut self, server_id: &str, cx: &mut gpui::Context<Self>) {
        self.open_gpui_settings_modal(
            crate::app::model::GpuiAppModalKind::Settings,
            &json!({
                "type": "open", "modal": "settings", "initialTab": "sync",
                "initialMainComputer": server_id,
            }),
            cx,
        );
    }

    /// Reads what a pick changes on the other computers: it is made at once when nothing does,
    /// else Settings > Sync asks about it.
    fn pick_native_gbots_main(&self, params: Value, cx: &mut gpui::Context<Self>) {
        cx.spawn(async move |this, cx| {
            let server_id = text(&params, "serverId").to_string();
            let answer = crate::app::gx_store::gx_rpc(
                None,
                "/api/previewSettingsSync",
                json!({ "mainServerId": &server_id }),
            )
            .await;
            let _ = this.update(cx, |app, cx| match answer {
                Ok(answer) => {
                    let changes = WhatChanges::of(&answer, |_| true);
                    if changes.nothing {
                        with_state(|state| state.asking = true);
                        let mut params = params;
                        params["seen"] = json!(changes.marks);
                        app.ask_native_gbots_main(params, cx);
                    } else {
                        app.ask_about_main_computer(&server_id, cx);
                    }
                }
                Err(error) => app.dispatch_gpui_app_modal_toast(
                    "warning",
                    "Main computer not changed",
                    &error.message,
                    cx,
                ),
            });
        })
        .detach();
    }

    /// "On <computer>" (or "Pick main computer") beside the header's title; a menu picks the main
    /// computer. Hidden while this is the user's only computer.
    pub(crate) fn render_native_gbots_main_pill(
        &self,
        status: Option<&Value>,
        appearance: &SidebarAppearance,
        _cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        let status = status?;
        let computers = status["computers"].as_array().map_or(0, Vec::len);
        if computers < 2 {
            return None;
        }
        let scale = appearance.scale;
        let label = match status["main"].as_object() {
            Some(main) => format!(
                "On {}",
                main.get("name").and_then(Value::as_str).unwrap_or_default()
            ),
            None => "Pick main computer".to_string(),
        };
        let menu = pick_menu(status);
        let owner = super::menus::MenuOwner::default();
        let menu_owner = owner.clone();
        Some(
            h_flex()
                .id("native-sidebar-gbots-main-pill")
                .on_prepaint(super::menus::record_menu_owner(&owner))
                .role(gpui::Role::Button)
                .aria_label("Main computer")
                .flex_none()
                .h(px(22.0 * scale))
                .px(px(8.0 * scale))
                .gap(px(4.0 * scale))
                .items_center()
                .rounded_full()
                .border_1()
                .border_color(appearance.foreground.opacity(0.12))
                .text_size(px(11.0 * scale))
                .text_color(appearance.muted)
                .whitespace_nowrap()
                .cursor_pointer()
                .hover(|pill| pill.bg(appearance.hover))
                .child(label)
                .child(titlebar_svg_icon(
                    "titlebar/chevron-down.svg",
                    10.0 * scale,
                    appearance.muted,
                ))
                .tooltip(|window, cx| {
                    super::tooltips::sidebar_style_tooltip(
                        "Your GBots live and run on your main computer".to_string(),
                        window,
                        cx,
                    )
                })
                .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                    cx.stop_propagation();
                    Self::show_native_sidebar_context_menu(
                        &menu,
                        menu_owner.get(),
                        event.position,
                        scale,
                        window,
                        cx,
                    );
                })
                .into_any_element(),
        )
    }

    /// The one card at the top of the GBots space, when something waits: a pick, a move, its
    /// progress, or the move done.
    pub(crate) fn render_native_gbots_main_card(
        &self,
        status: Option<&Value>,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        let status = status?;
        let main_name = text(&status["main"], "name").to_string();
        if status["needsPick"] == true {
            let suggested = text(status, "suggested").to_string();
            let name = status["computers"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|computer| text(computer, "serverId") == suggested)
                .map(|computer| text(computer, "name").to_string())
                .unwrap_or_default();
            let count = status["computers"].as_array().map_or(0, Vec::len) as u64;
            let menu = pick_menu(status);
            return Some(self.native_gbots_main_card_frame(
                "Pick your main computer",
                format!(
                    "Your GBots live and run there. You have {}.",
                    plural(count, "computer")
                ),
                None,
                vec![
                    button("gbots-main-use", format!("Use {name}"), true, appearance)
                        .on_click(cx.listener(move |app, _, _, cx| {
                            cx.stop_propagation();
                            app.run_native_gbots_main_command(
                                &gbots_command("mainPick", json!({ "serverId": suggested })),
                                cx,
                            );
                        }))
                        .into_any_element(),
                    menu_button("gbots-main-choose", "Choose…", menu, appearance),
                    button("gbots-main-pick-later", "Not now".to_string(), false, appearance)
                        .on_click(cx.listener(|app, _, _, cx| {
                            cx.stop_propagation();
                            app.run_native_gbots_main_command(
                                &gbots_command("mainPickLater", json!({})),
                                cx,
                            );
                        }))
                        .into_any_element(),
                ],
                appearance,
            ));
        }
        if let Some(job) = status["move"].as_object() {
            let job = Value::Object(job.clone());
            let from = text(&job, "fromName").to_string();
            let progress = job["progress"].as_array().cloned().unwrap_or_default();
            let moved = progress
                .iter()
                .filter(|bot| text(bot, "state") == "moved")
                .count();
            let (title, line) = match text(&job, "state") {
                "waiting" => (
                    format!("Waiting for {from}"),
                    format!(
                        "{from} is off, so its GBots can't move yet. They move as soon as it's back."
                    ),
                ),
                "failed" => (
                    ghostex_i18n::tr("GBots didn't move").to_string(),
                    ghostex_i18n::tr_sent(text(&job, "message")),
                ),
                _ => (
                    if progress.is_empty() {
                        "Moving GBots".to_string()
                    } else {
                        format!("Moving GBots · {moved} of {}", progress.len())
                    },
                    format!(
                        "Each GBot finishes its reply first. Its routines wait and run on {main_name}."
                    ),
                ),
            };
            let rows: Vec<(String, String)> = progress
                .iter()
                .map(|bot| {
                    let state = match text(bot, "state") {
                        "moved" => format!("On {main_name}"),
                        "finishing" => "Finishing its reply".to_string(),
                        "moving" => "Moving".to_string(),
                        _ => "Waiting".to_string(),
                    };
                    (text(bot, "name").to_string(), state)
                })
                .collect();
            let label = if text(&job, "state") == "failed" {
                ghostex_i18n::tr("Try Again")
            } else {
                ghostex_i18n::tr("Cancel Move")
            };
            let retry = text(&job, "state") == "failed";
            let from_id = text(&job, "from").to_string();
            return Some(self.native_gbots_main_card_frame(
                &title,
                line,
                Some(rows),
                vec![
                    button("gbots-main-move-stop", label.to_string(), retry, appearance)
                        .on_click(cx.listener(move |app, _, _, cx| {
                            cx.stop_propagation();
                            let command = if retry {
                                gbots_command("mainMove", json!({ "from": from_id }))
                            } else {
                                gbots_command("mainMoveCancel", json!({}))
                            };
                            app.run_native_gbots_main_command(&command, cx);
                        }))
                        .into_any_element(),
                ],
                appearance,
            ));
        }
        if let Some(done) = status["done"].as_object() {
            let progress = done
                .get("progress")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let notes: Vec<(String, String)> = progress
                .iter()
                .filter_map(|bot| {
                    bot.get("note")
                        .and_then(Value::as_str)
                        .map(|note| (text(bot, "name").to_string(), note.to_string()))
                })
                .collect();
            return Some(self.native_gbots_main_card_frame(
                &format!("Your GBots moved to {main_name}"),
                format!(
                    "{} now live and run on {main_name}.",
                    plural(progress.len() as u64, "GBot")
                ),
                (!notes.is_empty()).then_some(notes),
                vec![
                    button("gbots-main-done", "OK".to_string(), false, appearance)
                        .on_click(cx.listener(|app, _, _, cx| {
                            cx.stop_propagation();
                            app.run_native_gbots_main_command(
                                &gbots_command("mainMoveSeen", json!({})),
                                cx,
                            );
                        }))
                        .into_any_element(),
                ],
                appearance,
            ));
        }
        let away = status["away"].as_array()?.first()?.clone();
        let count = away["bots"].as_u64().unwrap_or_default();
        let from_id = text(&away, "serverId").to_string();
        let from = text(&away, "name").to_string();
        let mut choose: Vec<Value> = Vec::new();
        // Each GBot by name: the computer holding it finds it by its name (main_computer/peer.rs).
        for name in away["names"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            choose.push(json!({
                "label": format!("Move {name}"),
                "icon": "robot",
                "command": gbots_command("mainMove", json!({ "from": from_id, "bots": [name] })),
            }));
        }
        let move_from = from_id.clone();
        let later_from = from_id.clone();
        let mut buttons = vec![
            button(
                "gbots-main-move",
                format!("Move {}", plural(count, "GBot")),
                true,
                appearance,
            )
            .on_click(cx.listener(move |app, _, _, cx| {
                cx.stop_propagation();
                app.run_native_gbots_main_command(
                    &gbots_command("mainMove", json!({ "from": move_from })),
                    cx,
                );
            }))
            .into_any_element(),
        ];
        if choose.len() > 1 {
            buttons.push(menu_button(
                "gbots-main-move-choose",
                "Choose GBots…",
                Value::Array(choose),
                appearance,
            ));
        }
        buttons.push(
            button(
                "gbots-main-move-later",
                "Not now".to_string(),
                false,
                appearance,
            )
            .on_click(cx.listener(move |app, _, _, cx| {
                cx.stop_propagation();
                app.run_native_gbots_main_command(
                    &gbots_command("mainMoveLater", json!({ "from": later_from })),
                    cx,
                );
            }))
            .into_any_element(),
        );
        Some(self.native_gbots_main_card_frame(
            &format!("Move your GBots to {main_name}"),
            format!(
                "{} live on {from}. Move them so they run on {main_name}, your main computer.",
                plural(count, "GBot")
            ),
            None,
            buttons,
            appearance,
        ))
    }

    fn native_gbots_main_card_frame(
        &self,
        title: &str,
        line: String,
        rows: Option<Vec<(String, String)>>,
        buttons: Vec<AnyElement>,
        appearance: &SidebarAppearance,
    ) -> AnyElement {
        let scale = appearance.scale;
        v_flex()
            .id("native-sidebar-gbots-main-card")
            .flex_shrink_0()
            .mb(px(8.0 * scale))
            .px(px(10.0 * scale))
            .pt(px(8.0 * scale))
            .pb(px(9.0 * scale))
            .rounded(px(9.0 * scale))
            .border_1()
            .border_color(appearance.foreground.opacity(0.12))
            .bg(super::github_star::card_fill(appearance))
            .text_size(px(12.0 * scale))
            .child(
                div()
                    .text_size(px(12.5 * scale))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(appearance.foreground)
                    .child(crate::app::screenshot_mode::masked_string(title)),
            )
            .when(!line.is_empty(), |card| {
                card.child(
                    div()
                        .mt(px(3.0 * scale))
                        .text_color(appearance.muted)
                        .child(crate::app::screenshot_mode::masked_string(line)),
                )
            })
            .when_some(rows, |card, rows| {
                card.child(v_flex().mt(px(6.0 * scale)).children(rows.into_iter().map(
                    |(name, state)| {
                        h_flex()
                            .py(px(3.0 * scale))
                            .gap(px(8.0 * scale))
                            .border_t_1()
                            .border_color(appearance.foreground.opacity(0.08))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_color(appearance.foreground)
                                    .child(crate::app::screenshot_mode::masked_string(name)),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .whitespace_nowrap()
                                    .text_color(appearance.muted)
                                    .child(crate::app::screenshot_mode::masked_string(state)),
                            )
                    },
                )))
            })
            .when(!buttons.is_empty(), |card| {
                card.child(
                    h_flex()
                        .mt(px(8.0 * scale))
                        .gap(px(6.0 * scale))
                        .flex_wrap()
                        .children(buttons),
                )
            })
            .into_any_element()
    }
}

/// A card button that opens `menu`.
fn menu_button(
    id: &'static str,
    label: &str,
    menu: Value,
    appearance: &SidebarAppearance,
) -> AnyElement {
    let scale = appearance.scale;
    let owner = super::menus::MenuOwner::default();
    let menu_owner = owner.clone();
    button(id, label.to_string(), false, appearance)
        .on_prepaint(super::menus::record_menu_owner(&owner))
        .on_mouse_down(MouseButton::Left, move |event, window, cx| {
            cx.stop_propagation();
            GhostexGpuiApp::show_native_sidebar_context_menu(
                &menu,
                menu_owner.get(),
                event.position,
                scale,
                window,
                cx,
            );
        })
        .into_any_element()
}

//! A GBot's row in the rail's GBots space (gbots_space.rs draws it): its look as its project
//! row carries it, its menu (New Chat, Pin, Pause, Clear Chat, Change Face, GBot Settings…,
//! Memory…, Department…, Computer…, Remove GBot…), its other chats folding under it, and the
//! `gbots` commands those run. Department sub-headings are gbots_departments.rs.
//!
//! CDXC:GBots 2026-12-10 DECISION in packages/gx-core/src/sidebar_view/gbots.rs: the bots left
//! Main Hub for their own space; a row opens the bot's main chat and its other chats fold under
//! it. Supersedes the 2026-11-09 Q2101 A rows under Chief of Staff. Still from 2026-11-09 (Q2102 A, Q2104 A): a bot is marked by its colour, and its settings open "in their own window from its row" (right-click, GBot Settings…).
//! SEE-ALSO: packages/gx-core/src/sidebar_view/gbots.rs (which groups, in what order), server/src/gbots/ (`/api/gbots`), apps/desktop/src/app/gbot_settings_modal_lifecycle.rs (the settings window), apps/mobile/app/src/components/sessions/GbotsRows.tsx (the phone's same rows).

use std::sync::Arc;

use gpui::{AnyElement, IntoElement, ParentElement, Styled, div, px};
use gpui_component::v_flex;
use serde_json::{Value, json};

use super::appearance::SidebarAppearance;
use super::model::{NativeSidebarGroup, NativeSidebarSnapshot};
use crate::GhostexGpuiApp;

/// A GBot's look as its project row carries it (gx-core `ProjectContextView::gbot`).
#[derive(Clone, Debug, Default)]
pub(crate) struct GbotLook {
    pub(crate) bot_id: String,
    pub(crate) name: String,
    pub(crate) title: String,
    pub(crate) icon: String,
    pub(crate) color: gpui::Hsla,
    pub(crate) paused: bool,
    /// It leads its department (a small crown after its name).
    pub(crate) is_lead: bool,
    /// Where its chats run when not here: `computer` or `cloudBox`, and its name (a chip after
    /// its name, gbots/computer/).
    pub(crate) computer: Option<(String, String)>,
    /// It may use that computer's screen and apps.
    pub(crate) computer_use: bool,
    /// Its face: `ghost:<expression>`, `emoji:<emoji>` or `picture` (server/src/gbots/look.rs).
    pub(crate) face: String,
    /// The picture a `picture` face shows (a data URL).
    pub(crate) picture: Option<String>,
    pub(crate) pinned: bool,
    /// Its next routine run: name, ISO time and schedule in words.
    pub(crate) next_run: Option<(String, String, String)>,
}

impl GbotLook {
    /// From the project row itself, for a list that has no [`NativeSidebarGroup`] (Gx Air's).
    #[cfg_attr(ghostex_web, allow(dead_code))]
    pub(crate) fn of(bot: &ghostex_gx_protocol::presentation::PresentationGbotsBot) -> Self {
        Self::read(&serde_json::to_value(bot).unwrap_or_default())
    }

    /// The line under its name before it has said anything.
    pub(crate) fn quiet_line(&self) -> String {
        match () {
            _ if self.paused => ghostex_i18n::tr("Paused").to_string(),
            _ if !self.title.is_empty() => self.title.clone(),
            _ => ghostex_i18n::tr("Say hi").to_string(),
        }
    }

    pub(super) fn read(gbot: &Value) -> Self {
        let text = |key: &str| gbot.get(key).and_then(Value::as_str).unwrap_or_default();
        let color = gpui::Rgba::try_from(text("colorHex"))
            .map(gpui::Hsla::from)
            .unwrap_or_else(|_| gpui::rgb(0x9fb0ff).into());
        let icon = text("icon");
        Self {
            bot_id: text("id").to_string(),
            name: text("name").to_string(),
            title: text("title").to_string(),
            icon: if icon.is_empty() { "robot" } else { icon }.to_string(),
            color,
            paused: gbot.get("paused").and_then(Value::as_bool) == Some(true),
            is_lead: gbot.get("isLead").and_then(Value::as_bool) == Some(true),
            computer: gbot
                .get("computer")
                .map(|computer| {
                    let field = |key: &str| {
                        computer
                            .get(key)
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string()
                    };
                    (field("kind"), field("name"))
                })
                .filter(|(kind, name)| kind != "this" && !name.is_empty()),
            computer_use: gbot
                .pointer("/computer/computerUse")
                .and_then(Value::as_bool)
                == Some(true),
            face: text("face").to_string(),
            picture: Some(text("picture").to_string()).filter(|picture| !picture.is_empty()),
            pinned: gbot.get("pinned").and_then(Value::as_bool) == Some(true),
            next_run: gbot.get("nextRun").and_then(|next| {
                let field = |key: &str| {
                    next.get(key)
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string()
                };
                Some((
                    field("name"),
                    Some(field("at")).filter(|at| !at.is_empty())?,
                    field("schedule"),
                ))
            }),
        }
    }
}

impl NativeSidebarGroup {
    /// The GBot this group is the project of; `None` for every other group.
    pub(crate) fn gbot(&self) -> Option<GbotLook> {
        Some(GbotLook::read(self.project_context.as_ref()?.get("gbot")?))
    }

    /// The machine tab this group is on (`local` for this computer).
    pub(super) fn machine_id(&self) -> String {
        self.remote_machine_context
            .as_ref()
            .and_then(|context| context.get("machineId"))
            .and_then(Value::as_str)
            .unwrap_or(ghostex_gx_core::LOCAL_MACHINE_ID)
            .to_string()
    }
}

/// The small "Chief" tag after the title of a GBot chat Chief of Staff opened, in the muted text
/// a Cloud Box row names its box with.
pub(crate) fn opened_by_chief_tag(
    session: &super::model::NativeSidebarSession,
    appearance: &SidebarAppearance,
) -> Option<AnyElement> {
    if session.details.get("openedByChief") != Some(&Value::Bool(true)) {
        return None;
    }
    let scale = appearance.scale;
    Some(
        div()
            .flex_shrink_0()
            .px(px(4.0 * scale))
            .rounded(px(4.0 * scale))
            .border_1()
            .border_color(appearance.muted.opacity(0.35))
            .text_size(px(11.0 * scale))
            .text_color(appearance.muted)
            .child(ghostex_i18n::tr("Chief"))
            .into_any_element(),
    )
}

/// Whether GBots are on in this computer's settings (server/src/gbots/feature.rs reads the same
/// switch).
pub(crate) fn gbots_on() -> bool {
    use ghostex_settings_catalog::built_in_extensions::{GBOTS, on_with};
    let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
    let settings = settings.object();
    on_with(GBOTS, |key| settings.get(key).and_then(Value::as_bool))
}

/// What a folded GBots heading shows of the bots under it.
#[derive(Default)]
pub(super) struct FoldedSummary {
    pub(super) bots: usize,
    pub(super) working: bool,
    pub(super) attention: bool,
    pub(super) background_work: bool,
    pub(super) question: bool,
    pub(super) approval: bool,
}

impl FoldedSummary {
    pub(super) fn any(&self) -> bool {
        self.working || self.attention || self.background_work || self.question || self.approval
    }
}

pub(super) fn folded_summary(
    snapshot: &NativeSidebarSnapshot,
    group_ids: &[String],
) -> FoldedSummary {
    let mut summary = FoldedSummary {
        bots: group_ids.len(),
        ..FoldedSummary::default()
    };
    for group in snapshot
        .groups
        .iter()
        .filter(|group| group_ids.contains(&group.group_id))
    {
        let count = |key: &str| group.summary[key].as_u64().unwrap_or_default() > 0;
        summary.working |= count("workingCount");
        summary.attention |= count("attentionCount");
        summary.background_work |= count("backgroundWorkCount");
        summary.question |= count("questionCount");
        summary.approval |= count("approvalCount");
    }
    summary
}

pub(super) fn gbots_command(op: &str, extra: Value) -> Value {
    let mut command = json!({ "type": "gbots", "op": op });
    if let (Some(command), Some(extra)) = (command.as_object_mut(), extra.as_object()) {
        command.extend(extra.clone());
    }
    command
}

/// A bot row's menu (the sessions sidebar's menu builder draws it).
pub(crate) fn gbot_menu(look: &GbotLook, machine_id: &str) -> Value {
    let target = json!({ "botId": look.bot_id, "name": look.name, "machineId": machine_id });
    let with = |extra: Value| {
        let mut target = target.clone();
        if let (Some(target), Some(extra)) = (target.as_object_mut(), extra.as_object()) {
            target.extend(extra.clone());
        }
        target
    };
    let mut items = vec![
        json!({ "label": "New Chat", "icon": "plus", "disabled": look.paused, "command": gbots_command("newChat", target.clone()) }),
    ];
    items.extend(call_item(look, &target));
    items.extend([
        json!({ "label": if look.pinned { "Unpin" } else { "Pin" }, "icon": if look.pinned { "pin-outline" } else { "pin-filled" }, "command": gbots_command("pin", with(json!({ "pinned": !look.pinned }))) }),
        json!({ "label": if look.paused { "Resume" } else { "Pause" }, "icon": if look.paused { "player-play" } else { "player-pause" }, "command": gbots_command("pause", with(json!({ "paused": !look.paused }))) }),
        json!({ "label": "Clear Chat", "icon": "eraser", "disabled": look.paused, "command": gbots_command("clearMain", target.clone()) }),
        json!({ "label": "Change Face…", "icon": "ghost", "command": gbots_command("settings", target.clone()) }),
        json!({ "separator": true }),
        json!({ "label": "GBot Settings…", "icon": "settings", "command": gbots_command("settings", target.clone()) }),
        json!({ "label": "Memory…", "icon": "brain", "command": gbots_command("memory", target.clone()) }),
        json!({ "label": "Department…", "icon": "users", "command": gbots_command("department", target.clone()) }),
        json!({ "label": "Computer…", "icon": "device-laptop", "command": gbots_command("computer", target.clone()) }),
        json!({ "separator": true }),
        json!({ "label": "Remove GBot…", "icon": "trash", "command": gbots_command("remove", target) }),
    ]);
    Value::Array(items)
}

/// The menu of a bot's header among the projects: its own, with where it is in the sidebar
/// (gx-core's part of it) above Remove.
pub(super) fn bot_header_menu(
    look: &GbotLook,
    group: &NativeSidebarGroup,
    under_star: bool,
) -> Arc<Value> {
    let mut items = match gbot_menu(look, &group.machine_id()) {
        Value::Array(items) => items,
        _ => Vec::new(),
    };
    let mut places = group.menu.as_array().cloned().unwrap_or_default();
    if under_star {
        let target = json!({ "botId": look.bot_id, "machineId": group.machine_id() });
        let leave = json!({
            "label": "Remove from Active Projects",
            "icon": "x",
            "command": gbots_command("leaveActive", target),
        });
        places.insert(0, leave);
    }
    let is_line = |item: &Value| item["separator"] == true;
    let remove = items.iter().rposition(is_line).unwrap_or(items.len());
    let line = (!places.is_empty()).then(|| json!({ "separator": true }));
    items.splice(remove..remove, line.into_iter().chain(places));
    Arc::new(Value::Array(items))
}

/// The buttons of a bot's header among the projects: the ⋯ of its menu, and New Chat.
pub(super) fn bot_header_actions(
    look: &GbotLook,
    group: &NativeSidebarGroup,
    menu: &Value,
) -> Arc<Vec<Value>> {
    let target =
        json!({ "botId": look.bot_id, "name": look.name, "machineId": group.machine_id() });
    let more = json!({ "label": "More", "icon": "dots", "children": menu });
    let new_chat = json!({
        "label": "New Chat",
        "icon": "plus",
        "startsSession": true,
        "command": gbots_command("newChat", target),
    });
    let mut actions = vec![more];
    actions.extend((!look.paused).then_some(new_chat));
    Arc::new(actions)
}

/// What the row of a bot's main chat says under its header: the last thing it said (Q4034 C).
pub(super) fn bot_line(session: &super::model::NativeSidebarSession) -> Option<&str> {
    let is_main = session.details.get("gbotsMain") == Some(&Value::Bool(true));
    let says = session.details.get("gbotsLastMessage")?.as_str()?.trim();
    (is_main && !says.is_empty()).then_some(says)
}

/// Call (a call with the GBot through the Voice agent, voice_agent/gbot_call.rs): shown only while
/// the Voice agent is on (GBots are, or this row would not be drawn), so never on the web build,
/// which has no voice panel; greyed for a GBot whose chats run on another computer, which a call
/// can't reach.
fn call_item(look: &GbotLook, target: &Value) -> Option<Value> {
    #[cfg(not(ghostex_web))]
    let on = crate::app::voice_agent::gbot_call::gbot_calls_on();
    #[cfg(ghostex_web)]
    let on = false;
    on.then(|| {
        json!({ "label": "Call", "icon": "headset", "disabled": look.computer.is_some(), "command": gbots_command("call", target.clone()) })
    })
}

impl GhostexGpuiApp {
    /// The bot blocks of `group_ids`, in that order.
    pub(super) fn render_native_gbot_blocks(
        &self,
        group_ids: &[String],
        snapshot: &NativeSidebarSnapshot,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<AnyElement> {
        group_ids
            .iter()
            .filter_map(|group_id| {
                let group = snapshot
                    .groups
                    .iter()
                    .find(|group| &group.group_id == group_id)?;
                Some(self.render_native_gbot_block(group, appearance, cx))
            })
            .collect()
    }

    /// One bot: its friendly row (gbots_space.rs) and, while unfolded, its chats other than the
    /// main one.
    fn render_native_gbot_block(
        &self,
        group: &NativeSidebarGroup,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let key = format!("group:{}", group.group_id);
        let main = super::gbots_space::main_session(group).map(|main| main.session_id.clone());
        let others: Vec<_> = group
            .sessions
            .iter()
            .filter(|session| Some(&session.session_id) != main.as_ref())
            .cloned()
            .collect();
        let body = (!others.is_empty())
            .then(|| {
                self.native_sidebar
                    .disclosures
                    .present(&key, group.collapsed)
                    .then(|| {
                        let content = div()
                            .w_full()
                            .pl(px(44.0 * appearance.scale))
                            .child(self.render_native_session_rows(group, others, appearance, cx))
                            .into_any_element();
                        self.render_native_disclosure(key, content, cx)
                    })
            })
            .flatten();
        v_flex()
            .w_full()
            .flex_shrink_0()
            .child(self.render_native_gbot_friendly_row(group, appearance, cx))
            .children(body)
            .into_any_element()
    }

    /// Runs `{ type: "gbots", op, botId?, name?, machineId? }` from the GBots rows and menus.
    pub(crate) fn run_native_sidebar_gbots_command(
        &mut self,
        command: &Value,
        #[cfg_attr(ghostex_web, allow(unused_variables))] window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let text = |key: &str| {
            command
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        let machine = Some(text("machineId"))
            .filter(|machine| !machine.is_empty())
            .unwrap_or_else(|| ghostex_gx_core::LOCAL_MACHINE_ID.to_string());
        let bot_id = text("botId");
        match text("op").as_str() {
            "all" => self.show_native_sidebar_gbots(true, cx),
            "newGbot" => self.open_gpui_new_gbot_modal(cx),
            // The main computer's card and pill (gbots_main_card.rs).
            op if op.starts_with("main") => self.run_native_gbots_main_command(command, cx),
            "importTeam" => self.open_gpui_gbot_team_import(cx),
            "exportTeam" => self.open_gpui_gbot_team_export(cx),
            "settings" => self.open_gpui_gbot_settings_modal(bot_id, machine, cx),
            "department" => self.open_gpui_gbot_settings_modal_on(
                bot_id,
                machine,
                crate::app::window::GbotSettingsTab::Department,
                cx,
            ),
            "computer" => self.open_gpui_gbot_settings_modal_on(
                bot_id,
                machine,
                crate::app::window::GbotSettingsTab::Computer,
                cx,
            ),
            "removeDepartment" => self.remove_native_sidebar_gbots_department(
                machine,
                text("departmentId"),
                text("name"),
                cx,
            ),
            "memory" => self.open_gpui_gbot_settings_modal_on(
                bot_id,
                machine,
                crate::app::window::GbotSettingsTab::Memory,
                cx,
            ),
            "newChat" => self.start_native_sidebar_gbot_chat(&machine, bot_id, cx),
            "pin" | "pause" => {
                let (key, failed) = if text("op") == "pin" {
                    ("pinned", "GBot not pinned")
                } else {
                    ("paused", "GBot not paused")
                };
                let on = command.get(key).and_then(Value::as_bool).unwrap_or(true);
                self.call_native_sidebar_gbots(
                    &machine,
                    json!({ "op": text("op"), "bot": bot_id, key: on }),
                    failed,
                    |_, _, _| {},
                    cx,
                );
            }
            // Takes it out from under the star until the user writes to it again (gx-core
            // `bot_keeps_active`).
            "leaveActive" => self.call_native_sidebar_gbots(
                &machine,
                json!({ "op": "leaveActive", "bot": bot_id }),
                "GBot not removed from Active projects",
                |_, _, _| {},
                cx,
            ),
            "clearMain" => {
                let name = text("name");
                self.gx_store_confirm_in_app(
                    ghostex_gx_core::CloseConfirmation {
                        title: format!("Clear your chat with {name}?"),
                        message: "The chat closes and a fresh one starts. Its memory stays."
                            .to_owned(),
                        confirm_label: "Clear Chat".to_owned(),
                    },
                    Box::new(move |app, cx| {
                        app.clear_native_sidebar_gbot_main(&machine, bot_id, cx)
                    }),
                    cx,
                );
            }
            #[cfg(not(ghostex_web))]
            "call" => self.call_gbot(&machine, bot_id, text("name"), window, cx),
            "remove" => {
                let name = text("name");
                self.gx_store_confirm_in_app(
                    ghostex_gx_core::CloseConfirmation {
                        title: format!("Remove {name}?"),
                        message: "Its chats close and its folder goes to the Trash.".to_owned(),
                        confirm_label: "Remove GBot".to_owned(),
                    },
                    Box::new(move |app, cx| {
                        app.call_native_sidebar_gbots(
                            &machine,
                            json!({ "op": "remove", "bot": bot_id }),
                            "GBot not removed",
                            |_, _, _| {},
                            cx,
                        );
                    }),
                    cx,
                );
            }
            _ => {}
        }
    }

    /// New Chat: opens another chat with the bot and focuses it.
    fn start_native_sidebar_gbot_chat(
        &mut self,
        machine: &str,
        bot_id: String,
        cx: &mut gpui::Context<Self>,
    ) {
        self.open_native_sidebar_gbot_chat_op(
            machine,
            json!({ "op": "newChat", "bot": bot_id }),
            "Chat not opened",
            cx,
        );
    }

    /// The bot's main chat, opened when it has none yet, and focused (its row's click).
    pub(crate) fn open_native_sidebar_gbot_main(
        &mut self,
        machine: &str,
        bot_id: String,
        cx: &mut gpui::Context<Self>,
    ) {
        self.open_native_sidebar_gbot_chat_op(
            machine,
            json!({ "op": "openMain", "bot": bot_id }),
            "Chat not opened",
            cx,
        );
    }

    /// Clear Chat: closes the main chat, starts a fresh one and focuses it.
    fn clear_native_sidebar_gbot_main(
        &mut self,
        machine: &str,
        bot_id: String,
        cx: &mut gpui::Context<Self>,
    ) {
        self.open_native_sidebar_gbot_chat_op(
            machine,
            json!({ "op": "clearMain", "bot": bot_id }),
            "Chat not cleared",
            cx,
        );
    }

    /// Runs an `/api/gbots` op that answers with `chat` and focuses that chat's row.
    fn open_native_sidebar_gbot_chat_op(
        &mut self,
        machine: &str,
        params: Value,
        failed: &'static str,
        cx: &mut gpui::Context<Self>,
    ) {
        let machine_for_row = machine.to_string();
        self.call_native_sidebar_gbots(
            machine,
            params,
            failed,
            move |app, result, cx| {
                let chat = &result["chat"];
                if let (Some(project_id), Some(session_id)) =
                    (chat["projectId"].as_str(), chat["sessionId"].as_str())
                {
                    let machine = if machine_for_row == ghostex_gx_core::LOCAL_MACHINE_ID {
                        ghostex_gx_core::MachineId::Local
                    } else {
                        ghostex_gx_core::MachineId::Remote(machine_for_row.clone())
                    };
                    let row_id = ghostex_gx_core::SessionKey {
                        machine,
                        project_id: project_id.to_string(),
                        session_id: session_id.to_string(),
                    }
                    .to_sidebar_session_id();
                    app.focus_native_sidebar_gbot_chat(&row_id, cx);
                }
            },
            cx,
        );
    }

    /// Calls `/api/gbots` on `machine` and hands the answer to `done`; a refusal shows as a toast
    /// titled `failed` with gxserver's sentence.
    pub(crate) fn call_native_sidebar_gbots(
        &mut self,
        machine: &str,
        params: Value,
        failed: &'static str,
        done: impl FnOnce(&mut Self, &Value, &mut gpui::Context<Self>) + 'static,
        cx: &mut gpui::Context<Self>,
    ) {
        let target = if machine.is_empty() || machine == ghostex_gx_core::LOCAL_MACHINE_ID {
            None
        } else {
            match self.gpui_remote_gxserver_request_target(machine) {
                Some(target) => Some(target),
                None => {
                    self.dispatch_gpui_sidebar_toast(
                        "warning",
                        "That computer is not connected",
                        "",
                        cx,
                    );
                    return;
                }
            }
        };
        cx.spawn(async move |this, cx| {
            let answer = crate::app::gx_store::gx_rpc(target, "/api/gbots", params).await;
            let _ = this.update(cx, |app, cx| match answer {
                Ok(result) => done(app, &result, cx),
                Err(error) => {
                    app.dispatch_gpui_sidebar_toast("warning", failed, &error.message, cx)
                }
            });
        })
        .detach();
    }
}

//! The settings of one agent, sorted into the groups its page shows (groups.rs draws them,
//! own_page.rs is the page). While the agent is off only its memory, skills and program are left
//! (`off_note`). While it is on: what a custom agent is (Name, Works like, Command), New chats
//! (model, what it may do), Long chats (Claude Code's in claude_context.rs; Antigravity's,
//! OpenCode's and Grok's in idle_compaction.rs), In the chat, What it knows, Its program and, for
//! agents that run in a terminal, their view, Session mode and resume hook.
use super::super::super::super::native_modal_kit::*;
use super::super::super::catalog::SettingOption;
use super::super::super::fields::{
    ButtonSize, ButtonVariant, MenuRow, ROW_PADDING_X, RowSpec, SELECT_WIDTH, setting_row,
    settings_button_sized, settings_select_described, toggle_field, wrapped_tooltip_text,
};
use super::super::super::palette::SettingsPalette;
use super::AgentsTab;
use super::groups::{AgentGroups, Group};
use super::icons;
use super::kept_list::typed_text_id;
use super::model::{
    AgentButton, HookStatusItem, auto_permission_family, default_agents, hook_removable,
    inherit_value, non_cli_mode_family, preferred_interface_override_options, session_mode_native,
    session_mode_options, supports_accept_all, supports_chat_view,
};
use super::row_controls::{ModelControl, PAGE_MODEL_WIDTH};
use super::select::DropdownOption;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    Animation, AnimationExt as _, AnyElement, Context, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    px,
};
use gpui_component::h_flex;
use serde_json::{Map, Value, json};
use std::time::Duration;

/// Where an agent's name starts in its row (roster.rs): the grip, the gaps and the logo tile.
/// Its rows start there too.
pub(super) const PANEL_INDENT: f32 = 94.0;

/// A setting row or list item inside the page's card: the row's own 20px sides are given back.
pub(super) fn panel_child(element: AnyElement) -> AnyElement {
    div()
        .mx(px(-ROW_PADDING_X))
        .child(element)
        .into_any_element()
}

/// The small heading of a group under an agent's row while a search shows it.
pub(super) fn group_title(p: &SettingsPalette, title: &'static str) -> AnyElement {
    div()
        .pt(px(14.0))
        .pb(px(2.0))
        .text_size(px(11.5))
        .line_height(px(16.0))
        .text_color(hsla(css_fade(p.muted, 0.85)))
        .child(title.to_uppercase())
        .into_any_element()
}

/// What a turned-off agent's page says in place of the rows that only matter while it is on.
///
/// CDXC:Settings 2026-11-14 DECISION:
/// User (W440, Q3107 "Also fix existing ones now"): a setting that only matters when its parent switch is on is hidden while it is off. A turned-off agent's panel showed every row as usable and only dimmed its header. Now, while an agent is off, its panel hides Start (Name, Works like, Command, Permission mode, Default interface), Context (Claude Code's idle compaction) and Session resume hook, and Reset to defaults with them, and says to turn the agent on to change them. It keeps what manages the agent while it is off: the CLI group (install, update, uninstall), Duplicate as custom agent and, for a custom agent, Delete agent. The switch in the row's header turns it back on.
pub(super) fn off_note(name: &str) -> String {
    ghostex_i18n::tr_args(
        "{name} is off. Turn it on to change its model and other settings.",
        &[("name", name)],
    )
}

/// The room for a hook's state and button in a row drawn before the state was known.
const LATE_HOOK_ROOM: f32 = 150.0;
/// Width of the Name and Command inputs.
const INPUT_WIDTH: f32 = 300.0;
/// Whether the user's own Codex chats show in the Codex app (server/src/codex_workers/launch.rs).
pub(super) const CODEX_SHOW_GHOSTEX_CHATS: &str = "codexShowGhostexChats";
/// Whether Native Codex chats run in one Codex (server/src/acp/codex_share/identity.rs).
pub(super) const CODEX_SHARED_BY_NATIVE_CHATS: &str = "codexSharedByNativeChats";

/// The warning dot's tooltip on an Antigravity command that runs a custom agent.
const ANTIGRAVITY_AGENT_FLAG_WARNING: &str = "Antigravity bills custom agents (--agent) at about 4x the usual quota. Put your instructions in AGENTS.md, GEMINI.md or a skill instead.";

/// Whether `command` passes Antigravity's `--agent` flag (`--agent x` or `--agent=x`) as a word of
/// its own, not inside another word (`--agents`, `x--agent`).
fn has_agent_flag(command: &str) -> bool {
    command
        .split_whitespace()
        .map(|word| word.trim_matches(|c| c == '"' || c == '\''))
        .any(|word| word == "--agent" || word.starts_with("--agent="))
}

/// The small yellow dot inside the Command field of an Antigravity command that uses `--agent`,
/// pulsing softly (opacity 100% to 40%, 1.2 s a cycle), with the warning as its tooltip.
///
/// CDXC:AgentProviders 2026-11-28 DECISION:
/// Antigravity bills a conversation run by a custom agent (`--agent <name>`, `.agents/agents/*`,
/// plugin agents and their subagents) at about 4 times the usual quota
/// (google-antigravity/antigravity-cli#1890, closed as intended). Ghostex never adds `--agent`, but
/// a user can type it into Antigravity's Command or a custom agent that works like Antigravity. The
/// user's design: "make it a yellow flashing dot on the field, when u hover it then it shows that
/// warning". The dot is a bright yellow (SettingsPalette::agent_flag_warning_yellow), at the field's right end, and only shows while
/// the command (as typed, before it is saved) has the flag. SEE-ALSO: the "Custom flags ignored"
/// card in server/src/session_chat_options/detection.rs.
fn agent_flag_dot(p: &SettingsPalette, agent_id: &str) -> AnyElement {
    let colour = hsla(p.agent_flag_warning_yellow());
    div()
        .id(SharedString::from(format!(
            "agent-command-agent-flag-{agent_id}"
        )))
        .size(px(16.0))
        .flex()
        .items_center()
        .justify_center()
        .cursor_default()
        .child(
            div()
                .size(px(8.0))
                .rounded_full()
                .bg(colour)
                .with_animation(
                    SharedString::from(format!("agent-command-agent-flag-pulse-{agent_id}")),
                    Animation::new(Duration::from_millis(1200))
                        .repeat()
                        .with_max_fps(crate::app::helpers::INDICATOR_MAX_FPS),
                    |dot, delta| {
                        // Bright, fading to 40% and back, eased like a breath.
                        let wave = 0.5 + 0.5 * (delta * std::f32::consts::TAU).cos();
                        dot.opacity(0.4 + 0.6 * wave)
                    },
                ),
        )
        .tooltip(wrapped_tooltip_text(ANTIGRAVITY_AGENT_FLAG_WARNING))
        .into_any_element()
}

impl AgentsTab {
    /// `saveAgent` for a changed permission mode: the agent as it is with the new mode.
    pub(super) fn save_agent_mode(
        &mut self,
        agent: &AgentButton,
        mode: String,
        cx: &mut Context<Self>,
    ) {
        let Some(agent) = self.row_to_save(&agent.agent_id, cx) else {
            return;
        };
        self.pending_modes
            .insert(agent.agent_id.clone(), mode.clone());
        self.settle_after_write(vec![agent.agent_id.clone()], cx);
        let mut message = json!({
            "acceptAllMode": mode,
            "agentId": agent.agent_id,
            "command": agent.command.clone().unwrap_or_default(),
            "name": agent.name,
            "type": "saveSidebarAgent",
        });
        if let Some(icon) = &agent.icon {
            message["icon"] = json!(icon);
        }
        self.post(message, cx);
        cx.notify();
    }

    /// Saves a changed name, command or "Works like" type, keeping the permission mode. False when
    /// the list of this visit isn't there yet, so nothing was sent.
    fn save_agent_fields(
        &mut self,
        agent_id: &str,
        name: Option<String>,
        command: Option<String>,
        icon: Option<String>,
        cx: &mut Context<Self>,
    ) -> bool {
        // A text box still holds the row it was made with, so the others are read here.
        let Some(agent) = self.row_to_save(agent_id, cx) else {
            return false;
        };
        let mut message = json!({
            "agentId": agent.agent_id,
            "command": command.or_else(|| agent.command.clone()).unwrap_or_default(),
            "name": name.unwrap_or_else(|| agent.name.clone()),
            "type": "saveSidebarAgent",
        });
        if let Some(icon) = icon.or_else(|| agent.icon.clone()) {
            message["icon"] = json!(icon);
        }
        self.post(message, cx);
        cx.notify();
        true
    }

    /// Deletes one of the user's own agents. `restore` is what the notice's Undo saves again, its
    /// row and off if it is off now; `order` says beside whom it stood
    /// (app/delayed_send/deleted_agent.rs).
    fn delete_agent(&mut self, agent: &AgentButton, cx: &mut Context<Self>) {
        let Some(agent) = self.row_to_save(&agent.agent_id, cx) else {
            return;
        };
        let mut row = json!({
            "acceptAllMode": agent.accept_all_mode.as_deref().unwrap_or("inherit"),
            "agentId": agent.agent_id,
            "command": agent.command.clone().unwrap_or_default(),
            "name": agent.name,
            "type": "saveSidebarAgent",
        });
        if let Some(icon) = &agent.icon {
            row["icon"] = json!(icon);
        }
        let mut restore = vec![row];
        if !agent.enabled {
            restore.push(json!({
                "agentIds": [agent.agent_id],
                "enabled": false,
                "type": "setSidebarAgentsEnabled",
            }));
        }
        let order = self.order_now(cx);
        self.post(
            json!({
                "agentId": agent.agent_id,
                "name": agent.name,
                "order": order,
                "restore": restore,
                "type": "deleteSidebarAgent",
            }),
            cx,
        );
    }

    /// Reset to defaults: a built-in agent's own name and command, and the app's approvals.
    fn reset_agent(&mut self, agent: &AgentButton, cx: &mut Context<Self>) {
        let (Some(name), Some(command)) = (&agent.default_name, &agent.default_command) else {
            return;
        };
        let mut message = json!({
            "acceptAllMode": "inherit",
            "agentId": agent.agent_id,
            "command": command,
            "name": name,
            "type": "saveSidebarAgent",
        });
        if let Some(icon) = &agent.icon {
            message["icon"] = json!(icon);
        }
        self.post(message, cx);
        // The defaults count from now on, not what was typed or what the list still has.
        for (field, text) in [("name", name), ("command", command)] {
            let id = typed_text_id(field, &agent.agent_id);
            self.inline_inputs.remove(&id);
            self.inline_committed.insert(id, text.clone());
        }
        let family = super::model::default_model_key(agent).to_string();
        let mut defaults = self
            .store
            .read(cx)
            .value("agentDefaultModels")
            .as_object()
            .cloned()
            .unwrap_or_default();
        if defaults.remove(&family).is_some() {
            self.save("agentDefaultModels", Value::Object(defaults), cx);
        }
        let mut efforts = self
            .store
            .read(cx)
            .value(super::default_model_picker::AGENT_DEFAULT_EFFORTS)
            .as_object()
            .cloned()
            .unwrap_or_default();
        if efforts.remove(&family).is_some() {
            self.save(
                super::default_model_picker::AGENT_DEFAULT_EFFORTS,
                Value::Object(efforts),
                cx,
            );
        }
        cx.notify();
    }

    /// CDXC:AgentProviders 2026-08-27 (agents.tsx): Inherit is an absent key, never a stored
    /// third value, so an untouched agent keeps following the global Default Agent View.
    fn set_interface_override(&mut self, agent_id: &str, value: String, cx: &mut Context<Self>) {
        let mut overrides: Map<String, Value> = self
            .store
            .read(cx)
            .value("preferredAgentInterfaceOverrides")
            .as_object()
            .cloned()
            .unwrap_or_default();
        if value == inherit_value() {
            overrides.remove(agent_id);
        } else {
            overrides.insert(agent_id.to_string(), json!(value));
        }
        self.save(
            "preferredAgentInterfaceOverrides",
            Value::Object(overrides),
            cx,
        );
    }

    fn set_session_mode(&mut self, family: &str, mode: String, cx: &mut Context<Self>) {
        let (mut map, legacy_map) = {
            let store = self.store.read(cx);
            let modes = store
                .value("agentSessionMode")
                .as_object()
                .cloned()
                .unwrap_or_default();
            let legacy = store.value("agentAcpMode").as_object().cloned();
            (modes, legacy)
        };
        let normalized = if mode == "non-cli" {
            "non-cli"
        } else {
            "agent-cli"
        };
        map.insert(family.to_string(), json!(normalized));
        let mut patch = Map::new();
        patch.insert("agentSessionMode".to_string(), Value::Object(map));
        if let Some(mut legacy) = legacy_map {
            if legacy.remove(family).is_some() {
                patch.insert("agentAcpMode".to_string(), Value::Object(legacy));
            }
        }
        self.store.update(cx, |store, cx| {
            store.apply_patch(patch, "settings:control", cx)
        });
        // Back on Terminal-based, the hook's real state is read again (gxserver marked it not
        // needed while Native).
        self.refresh_hooks_after_switch(cx);
    }

    pub(super) fn set_default_model(
        &mut self,
        family: &str,
        model: String,
        cx: &mut Context<Self>,
    ) {
        let mut map = self
            .store
            .read(cx)
            .value("agentDefaultModels")
            .as_object()
            .cloned()
            .unwrap_or_default();
        if ghostex_gx_chat_core::menus::catalog::is_placeholder_model_value(&model) {
            map.remove(family);
        } else {
            map.insert(family.to_string(), json!(model));
        }
        self.save("agentDefaultModels", Value::Object(map), cx);
    }

    #[allow(clippy::too_many_arguments)]
    /// Every setting of one agent, in the groups its page shows them in (groups.rs).
    pub(super) fn agent_groups(
        &mut self,
        p: &SettingsPalette,
        agent: &AgentButton,
        hook_agent: Option<&str>,
        hook_status: Option<&HookStatusItem>,
        pending: bool,
        cli_agent: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AgentGroups {
        let agent_id = agent.agent_id.clone();
        let loading = self.hook_status_loading;
        let mut groups = AgentGroups::default();
        // Name, Works like and Command: a custom agent is made of them; a built-in one's are for
        // power users.
        let mut start: Vec<AnyElement> = Vec::new();
        let waits = self.list_waits();
        if agent.enabled {
            let name_agent = agent_id.clone();
            let name_input = self.inline_input(
                p,
                typed_text_id("name", &agent_id),
                &agent.name,
                "Name",
                INPUT_WIDTH,
                false,
                move |page: &mut Self, name, cx| {
                    page.save_agent_fields(&name_agent, Some(name), None, None, cx)
                },
                window,
                cx,
            );
            start.push(setting_row(
                p,
                SharedString::from(format!("agent-name-row-{agent_id}")),
                RowSpec::new("Name"),
                None,
                name_input,
                cx,
            ));
            if !agent.is_default {
                let current = agent.icon.clone().unwrap_or_else(|| "custom".to_string());
                // Offered for every custom agent, so an Any ACP agent (or one that works like
                // another agent) can go back to a plain command; gxserver reads `custom` as "no
                // type" (sidebar_hud/mutations.rs).
                let mut options = vec![DropdownOption {
                    value: "custom".to_string(),
                    label: "Plain command".to_string(),
                    icon: Some("custom".to_string()),
                }];
                // "Any ACP agent" (CDXC:AgentProviders 2026-11-29 in editor.rs).
                options.push(DropdownOption {
                    value: "acp".to_string(),
                    label: "Any ACP agent".to_string(),
                    icon: Some("acp".to_string()),
                });
                options.extend(default_agents().iter().map(|default| DropdownOption {
                    value: default.icon.clone(),
                    label: default.name.clone(),
                    icon: Some(default.icon.clone()),
                }));
                let works_agent = agent_id.clone();
                let works_like = self.dropdown(
                    p,
                    SharedString::from(format!("agent-works-like-{agent_id}")),
                    &options,
                    Some(&current),
                    "",
                    true,
                    Some(SELECT_WIDTH),
                    waits.is_some(),
                    waits.clone(),
                    move |page, value, _window, cx| {
                        page.save_agent_fields(&works_agent, None, None, Some(value), cx);
                    },
                    window,
                    cx,
                );
                start.push(setting_row(
                    p,
                    SharedString::from(format!("agent-works-like-row-{agent_id}")),
                    RowSpec::new("Works like").description(
                        "Gives it that agent's logo, chat view, resume hook and permission handling.",
                    ),
                    None,
                    works_like,
                    cx,
                ));
            }
            let command_agent = agent_id.clone();
            let antigravity = auto_permission_family(&agent.agent_id, agent.icon.as_deref())
                == Some("antigravity");
            let dot_palette = *p;
            let dot_agent_id = agent_id.clone();
            let command_input = self.inline_input_with_trailing(
                p,
                typed_text_id("command", &agent_id),
                agent.command.as_deref().unwrap_or_default(),
                "Command",
                INPUT_WIDTH,
                true,
                move |page: &mut Self, command, cx| {
                    page.save_agent_fields(&command_agent, None, Some(command), None, cx)
                },
                antigravity.then_some(move |command: &str| {
                    has_agent_flag(command).then(|| agent_flag_dot(&dot_palette, &dot_agent_id))
                }),
                window,
                cx,
            );
            start.push(setting_row(
                p,
                SharedString::from(format!("agent-command-row-{agent_id}")),
                RowSpec::new("Command").description("What Ghostex runs for a new session."),
                None,
                command_input,
                cx,
            ));
            let acp_agent = agent.icon.as_deref() == Some("acp");
            // An ACP agent takes the chat's own Mode menu instead.
            if !acp_agent {
                let accept_supported = supports_accept_all(&agent.agent_id, agent.icon.as_deref());
                let inherits = super::row_controls::follows_every_agent(agent);
                let width = self.permission_width([agent], SELECT_WIDTH, window, cx);
                let control = self.permission_control(p, agent, width, window, cx);
                let spec = RowSpec::new("What it may do")
                    .description("What the agent does without asking you when Ghostex starts it.");
                let row = setting_row(
                    p,
                    SharedString::from(format!("agent-permission-row-{agent_id}")),
                    if inherits && accept_supported {
                        spec.hint("Same for every agent.")
                    } else {
                        spec
                    },
                    None,
                    control,
                    cx,
                );
                // One the agent has no choice for (the row says so) isn't worth the front.
                groups.push(
                    if accept_supported {
                        Group::NewChats
                    } else {
                        Group::Flags
                    },
                    row,
                );
            }
            // An ACP agent runs only in Chat View, so it has no choice to make here.
            // Nor while agents in the terminal are hidden (Settings > General).
            let family = non_cli_mode_family(&agent.agent_id, agent.icon.as_deref());
            let native = family.is_some_and(|family| {
                let store = self.store.read(cx);
                session_mode_native(
                    &store.value("agentSessionMode"),
                    &store.value("agentAcpMode"),
                    family,
                )
            });
            // Nor for one that runs as a normal chat, which has no terminal view (CDXC:Settings
            // 2026-11-14 on `off_note`).
            if !acp_agent
                && !native
                && supports_chat_view(&agent.agent_id, agent.icon.as_deref())
                && !self.panel_flag_hidden("preferredAgentInterfaceOverrides", cx)
            {
                let (global, overrides) = {
                    let store = self.store.read(cx);
                    (
                        store.string("preferredAgentInterface"),
                        store.value("preferredAgentInterfaceOverrides"),
                    )
                };
                let value = overrides
                    .get(&agent_id)
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .unwrap_or_else(inherit_value);
                let interface_agent = agent_id.clone();
                // Grey while it follows Open their chats in, like What it may do (row_controls.rs).
                let quiet = (value == inherit_value()).then(|| {
                    SharedString::from(if global == "terminal" {
                        "Terminal"
                    } else {
                        "Chat"
                    })
                });
                let options: Vec<(SettingOption, Option<String>)> =
                    preferred_interface_override_options(&global)
                        .into_iter()
                        .map(|option| (option, None))
                        .collect();
                let select = settings_select_described(
                    self,
                    p,
                    SharedString::from(format!("agent-interface-{agent_id}")),
                    &options,
                    &value,
                    Some(SELECT_WIDTH),
                    false,
                    None,
                    quiet,
                    move |page: &mut Self, value, _window, cx| {
                        page.set_interface_override(&interface_agent, value, cx)
                    },
                    window,
                    cx,
                );
                groups.push(
                    Group::Terminal,
                    setting_row(
                        p,
                        SharedString::from(format!("agent-interface-row-{agent_id}")),
                        RowSpec::new("Opens as").description(
                            "Open this agent in Chat or Terminal, or follow Open their chats in on the Agents page.",
                        ),
                        None,
                        select,
                        cx,
                    ),
                );
            }
            if let Some(family) = family {
                let current_mode = if native { "non-cli" } else { "agent-cli" };
                let control = settings_select_described(
                    self,
                    p,
                    SharedString::from(format!("agent-session-mode-{agent_id}")),
                    &session_mode_options(),
                    current_mode,
                    Some(SELECT_WIDTH),
                    false,
                    None,
                    None,
                    move |page: &mut Self, value, _window, cx| {
                        page.set_session_mode(family, value, cx);
                    },
                    window,
                    cx,
                );
                let session_mode_row = setting_row(
                    p,
                    SharedString::from(format!("agent-session-mode-row-{agent_id}")),
                    RowSpec::new("Runs as").description(if family == "antigravity" {
                        // CDXC:AgentProviders 2026-11-27: Native Antigravity refuses agy older
                        // than 1.5.1 (server/src/acp/startup_error.rs), so its row says so.
                        "Native is best for most people. Ghostex talks to the agent directly, so it's more stable. It's the default, and needs Antigravity CLI 1.5.1 or newer.\n\nTerminal-based is best if you prefer the terminal. It runs the agent's own CLI with all its options, and you can switch between Chat and Terminal at any time. Applies to new or resumed sessions."
                    } else {
                        "Native is best for most people. Ghostex talks to the agent directly, so it's more stable. It's the default.\n\nTerminal-based is best if you prefer the terminal. It runs the agent's own CLI with all its options, and you can switch between Chat and Terminal at any time. Applies to new or resumed sessions."
                    }),
                    None,
                    control,
                    cx,
                );
                if !self.panel_flag_hidden("agentSessionMode", cx) {
                    groups.push_first(Group::Terminal, session_mode_row);
                }
                if family == "codex" {
                    let values = self.store.read(cx).values();
                    let row = toggle_field(
                        self,
                        p,
                        CODEX_SHOW_GHOSTEX_CHATS,
                        RowSpec::new("Show my chats in the Codex app")
                            .description("Codex chats you start in Ghostex also show in the Codex app and in codex resume.\n\nTurn it off to keep that list to the chats you started in Codex. New ones, coordinators included, then stay in Ghostex, with the same sign-in, settings and connectors. Chats you already have stay where they are. Codex reads its memories in them but doesn't learn from them. Chats a coordinator's workers start never show there.")
                            .keyed(&values, CODEX_SHOW_GHOSTEX_CHATS),
                        values.bool(CODEX_SHOW_GHOSTEX_CHATS),
                        cx,
                    );
                    groups.push(Group::Flags, row);
                    if !self.panel_flag_hidden(CODEX_SHARED_BY_NATIVE_CHATS, cx) {
                        let row = toggle_field(
                            self,
                            p,
                            CODEX_SHARED_BY_NATIVE_CHATS,
                            RowSpec::new("Share one Codex between Native chats")
                                .description("Every open Native Codex chat runs a Codex of its own. With this on, they run in one together, which takes much less memory: ten chats took 132 MB instead of 414 MB. If that Codex stops, all of these chats stop with it and come back by themselves.\n\nNew, and off until you turn it on. A chat changes over the next time it starts, also when you turn this off again. Terminal-based chats and chats in your home folder always keep their own.")
                                .keyed(&values, CODEX_SHARED_BY_NATIVE_CHATS),
                            values.bool(CODEX_SHARED_BY_NATIVE_CHATS),
                            cx,
                        );
                        groups.push(Group::Program, row);
                    }
                }
            }
            match self.model_control(p, agent, PAGE_MODEL_WIDTH, true, window, cx) {
                Some(ModelControl::Pick {
                    control,
                    description,
                    error,
                }) => {
                    let mut spec = RowSpec::new("Model").description(description);
                    if let Some(error) = error {
                        spec = spec.hint(error);
                    }
                    groups.push_first(
                        Group::NewChats,
                        setting_row(
                            p,
                            SharedString::from(format!("agent-default-model-row-{agent_id}")),
                            spec,
                            None,
                            control,
                            cx,
                        ),
                    );
                }
                Some(ModelControl::NoNeonModels) => groups.push_first(
                    Group::NewChats,
                    setting_row(
                        p,
                        SharedString::from(format!("agent-default-model-row-{agent_id}")),
                        RowSpec::new("Model").hint(
                            "OpenCode lists no Neon models yet. Set up Neon's AI Gateway in OpenCode first: neon.com/guides/opencode-neon-ai-gateway",
                        ),
                        None,
                        div().into_any_element(),
                        cx,
                    ),
                ),
                None => {}
            }
            // Claude Code's idle compaction and prompt cache length (claude_context.rs).
            if agent.is_default && agent_id == super::claude_context::CLAUDE_AGENT_ID {
                self.claude_context_rows(p, &mut groups, window, cx);
                self.claude_chat_rows(p, &mut groups, window, cx);
            }
            // Compact idle chats, for the agents Ghostex compacts itself (idle_compaction.rs).
            // A Power User Flag since CDXC:Settings 2026-12-10 (claude_context.rs `panel_flag_hidden`).
            if let Some(row) = super::idle_compaction::row_for(agent)
                && !self.panel_flag_hidden(row.key, cx)
            {
                for row in self.idle_compaction_rows(p, row, window, cx) {
                    groups.push(Group::LongChats, row);
                }
            }
            // What a message sent to a busy OMP or Pi does (pi_messages.rs). A Power User Flag
            // that stays on the agent's page and shows only with the page's flags (CDXC:Settings
            // 2026-11-27 in packages/settings-catalog/src/pages/agents.rs).
            if super::pi_messages::is_pi_like(agent)
                && !self
                    .store
                    .read(cx)
                    .general_search()
                    .hidden_keys
                    .contains(&"piMessagesWhileWorking")
            {
                let row = self.pi_messages_row(p, &agent_id, window, cx);
                groups.push(Group::InTheChat, row);
            }
            groups.push_start(!agent.is_default, start);
        }
        // Claude Code's and Codex's own memory on this computer (memory.rs). It changes the
        // agent's own files, so it shows whether or not the agent is on in Ghostex.
        if agent.is_default
            && let Some(memory_agent) = super::memory::memory_agent(&agent_id)
        {
            for row in self.memory_rows(p, memory_agent, cx) {
                groups.push(Group::Knows, row);
            }
        }
        // The agent's skills in Agent Sync (skills.rs `render_skills_row`).
        let late = self.held.own_page.as_ref().is_some_and(|page| !page.skills);
        if !late && let Some(row) = self.render_skills_row(p, agent, cx) {
            groups.push(Group::Knows, row);
        }
        let missing = self.cli_missing(cli_agent, hook_status.map(|status| status.status.as_str()));
        if let Some(program) = self.render_program(p, cli_agent, missing, window, cx) {
            // A program that is missing or whose install went wrong is what the agent needs now.
            groups.push(Group::Program, program);
            // It keeps that place while the page is open.
            let first = agent.enabled && (missing || self.cli_job_failed(cli_agent));
            groups.program_first = match &mut self.held.own_page {
                Some(page) => *page.program_first.get_or_insert(first),
                None => first,
            };
        }
        // A Native agent's hook does not matter, so its page says nothing about it
        // (CDXC:AgentHooks 2026-11-30 in server/src/agent_hooks/native_mode.rs).
        let hook_matters = self.agent_hook_matters(agent, cx);
        if let Some(hook) = hook_agent.filter(|_| agent.enabled && hook_matters) {
            let state = hook_status.map(|status| status.status.as_str());
            let installed = state == Some("installed");
            // Ghostex follows this agent without its hook (Use agent hooks off): nothing to
            // install.
            let not_required = state == Some("notRequired");
            let install_hook = hook.to_string();
            let install = (!installed && !not_required && !pending).then(|| {
                let install_hook = install_hook.clone();
                settings_button_sized(
                    p,
                    SharedString::from(format!("agent-hook-install-{agent_id}")),
                    if state == Some("updateRequired") {
                        "Update"
                    } else {
                        "Install"
                    },
                    Some(icons::DOWNLOAD),
                    ButtonVariant::Outline,
                    ButtonSize::Sm,
                    loading,
                    Some("Hook status is being checked.".into()),
                    move |page: &mut Self, _window, cx| {
                        page.install_hooks(Some(vec![install_hook.clone()]), cx);
                        cx.notify();
                    },
                    cx,
                )
            });
            let mut menu = Vec::new();
            if installed {
                menu.push(
                    MenuRow::action("Install it again", move |page: &mut Self, cx| {
                        page.install_hooks(Some(vec![install_hook.clone()]), cx)
                    })
                    .enabled(!loading),
                );
            }
            if hook_removable(hook_status) {
                let uninstall_hook = hook.to_string();
                menu.push(
                    MenuRow::action("Uninstall it", move |page: &mut Self, cx| {
                        page.uninstall_hooks(Some(vec![uninstall_hook.clone()]), cx)
                    })
                    .enabled(!loading),
                );
            }
            let more = (!menu.is_empty())
                .then(|| self.render_more_menu(p, &format!("hook-{agent_id}"), "More", menu, cx));
            let word = if pending {
                Some("Checking…")
            } else {
                (installed || not_required).then_some("Ready")
            };
            let mut spec = RowSpec::new(super::hooks_card::PICK_UP_LABEL)
                .description(super::hooks_card::PICK_UP_DETAIL);
            // What is wrong, in the hook check's own words, unless it comes after the row was drawn.
            let late = self.held.own_page.as_ref().is_some_and(|page| !page.hook);
            if install.is_some()
                && !late
                && let Some(status) = hook_status.filter(|status| !status.detail.is_empty())
            {
                spec = spec.hint(status.detail.clone());
            }
            groups.push(
                Group::Terminal,
                setting_row(
                    p,
                    SharedString::from(format!("agent-hook-row-{agent_id}")),
                    spec,
                    None,
                    h_flex()
                        .flex_shrink_0()
                        .gap(px(10.0))
                        .items_center()
                        .when(late, |this| this.min_w(px(LATE_HOOK_ROOM)).justify_end())
                        .children(word.map(|word| super::status::problem_label(p, word)))
                        .children(install)
                        .children(more)
                        .into_any_element(),
                    cx,
                ),
            );
        }
        groups
    }

    /// An agent's ⋯ menu: Duplicate, Reset to defaults (built-in agents) and Delete (custom
    /// agents only: a built-in agent is turned off with its switch).
    pub(super) fn agent_menu(
        &mut self,
        p: &SettingsPalette,
        agent: &AgentButton,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // Each row is made of the whole agent.
        let known = self.list_is_current();
        let duplicate = agent.clone();
        let mut rows = vec![
            MenuRow::action_in(
                "Duplicate as your own agent",
                move |page: &mut Self, window, cx| {
                    page.close_agent(cx);
                    page.open_editor_from(&duplicate, window, cx);
                },
            )
            .enabled(known),
        ];
        let customized = agent
            .default_name
            .as_ref()
            .is_some_and(|name| name != &agent.name)
            || agent.default_command.as_ref().is_some_and(|command| {
                Some(command.as_str()) != agent.command.as_deref().map(str::trim)
            })
            || agent.accept_all_mode.is_some();
        if agent.enabled && agent.is_default && customized {
            let reset = agent.clone();
            rows.push(
                MenuRow::action("Reset to defaults", move |page: &mut Self, cx| {
                    page.reset_agent(&reset, cx)
                })
                .enabled(known),
            );
        }
        if !agent.is_default {
            let deleted = agent.clone();
            rows.push(
                MenuRow::action("Delete agent", move |page: &mut Self, cx| {
                    page.delete_agent(&deleted, cx);
                    page.close_agent(cx);
                })
                .destructive()
                .enabled(known)
                .group(),
            );
        }
        let key = format!("agent-{}", agent.agent_id);
        self.render_more_menu(p, &key, "More", rows, cx)
    }
}

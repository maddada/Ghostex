//! Native GPUI New GBot dialog: a GBot's name, its role, its instructions and the agent it runs
//! on. Its look (icon and colour) and the rest are set in GBot Settings afterwards.
//!
//! CDXC:GBots 2026-11-30 DECISION:
//! User, on running GBots on other agents: "allow all please". Runs on lists every agent turned on in Settings > Agents (`gbotAgents` of `/api/chief {op:"status"}`), so it is the select GBot Settings uses rather than a segmented pick, opening on the user's default agent. Supersedes the 2026-11-06 decision ("creating a bot (name, instructions, agent)", Claude Code or Codex as a segmented pick).
//! CDXC:GBots 2026-11-09 DECISION:
//! Plan piece 13: New GBot offers the built-in presets and the ones you kept (server/src/gbots/team_file/presets.rs) under Start from. Picking one fills the name, role and instructions, which you can still change; the preset's look, description and starter notes come with it when you create. Blank clears what a preset filled.
//! SEE-ALSO: apps/desktop/src/app/new_gbot_modal_lifecycle.rs (open), apps/desktop/src/app/gx_store/create/bot.rs (`gx_store_create_gbot`, the gxserver call), server/src/gbots/ (what a new bot gets).
use super::native_modal_kit::*;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext as _, ClickEvent, Context, Entity, FocusHandle,
    Focusable as _, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, WeakEntity, Window,
    div, px, rgb, svg,
};
use gpui_component::input::{Enter, Escape, InputEvent, InputState, TextareaState};
use gpui_component::{h_flex, v_flex};
use serde_json::Value;
use std::rc::Rc;

pub(crate) const NEW_GBOT_MODAL_WIDTH: f32 = 540.0;
pub(crate) const NEW_GBOT_MODAL_INITIAL_HEIGHT: f32 = 670.0;

const TITLE: &str = "New GBot";
const DESCRIPTION: &str = "A GBot keeps its name, instructions and memory in every chat. It runs on your own agent and sits under Ghostex AI.";
const FIELD_NAME: &str = "Name";
const NAME_PLACEHOLDER: &str = "e.g. Researcher";
const FIELD_ROLE: &str = "Role";
const ROLE_PLACEHOLDER: &str = "e.g. Finds and compares options";
const FIELD_INSTRUCTIONS: &str = "Instructions";
const INSTRUCTIONS_PLACEHOLDER: &str =
    "What this GBot does, e.g. Compare flights and hotels and bring me a short list with prices.";
const FIELD_AGENT: &str = "Runs on";
const FIELD_START_FROM: &str = "Start from";
const BLANK: &str = "Blank";
const CANCEL: &str = "Cancel";
const CREATE: &str = "Create GBot";

/// The agents offered when gxserver's list can't be read: gxserver's id and the label.
const FALLBACK_AGENTS: [(&str, &str); 2] = [("claude", "Claude Code"), ("codex", "Codex")];

pub(crate) enum NewGbotModalCommand {
    Create {
        name: String,
        title: String,
        instructions: String,
        agent: String,
        /// The preset it starts from (`/api/gbots` `create` `preset`).
        preset: Option<String>,
        reply: NewGbotCreateReply,
    },
    Cancel,
}

/// Where Create's outcome goes: the dialog that sent it, in its own window.
pub(crate) struct NewGbotCreateReply {
    pub(crate) view: WeakEntity<GpuiNewGbotModalWindow>,
    pub(crate) window: AnyWindowHandle,
}

impl NewGbotCreateReply {
    /// Created closes the dialog; a refusal keeps it open with gxserver's reason, so nothing typed
    /// is lost. Returns whether the dialog was still there to take it.
    pub(crate) fn finish(self, result: Result<(), String>, cx: &mut App) -> bool {
        let view = self.view;
        self.window
            .update(cx, |_root, window, cx| {
                view.update(cx, |dialog, cx| dialog.finish_create(result, window, cx))
                    .is_ok()
            })
            .unwrap_or(false)
    }
}

pub(crate) type NewGbotModalHost = Rc<dyn Fn(NewGbotModalCommand, &mut App)>;

pub(crate) struct NewGbotModalConfig {
    pub(crate) palette: ModalPalette,
    /// `/api/gbots` `presets`' list; empty when it couldn't be read.
    pub(crate) presets: Vec<Value>,
    /// `(agentId, name)` a GBot may run on (`gbot_agent_choices`); empty when it couldn't be read.
    pub(crate) agents: Vec<(String, String)>,
    /// The agent it opens on when it is in the list (the user's default agent).
    pub(crate) default_agent: Option<String>,
}

pub(crate) struct GpuiNewGbotModalWindow {
    host: NewGbotModalHost,
    palette: ModalPalette,
    name_input: Entity<InputState>,
    title_input: Entity<InputState>,
    instructions_input: Entity<TextareaState>,
    name: String,
    agents: Vec<(String, String)>,
    agent: usize,
    agent_select: ModalSelect,
    presets: Vec<Value>,
    /// The picked preset's index in `presets`.
    preset: Option<usize>,
    /// Create was sent and gxserver hasn't answered yet.
    pending: bool,
    /// Why the last Create was refused, gxserver's own words.
    error: Option<String>,
    fit: ModalFit,
    focus_handle: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl GpuiNewGbotModalWindow {
    pub(crate) fn new(
        config: NewGbotModalConfig,
        host: NewGbotModalHost,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name_input = cx.new(|cx| InputState::new(window, cx).placeholder(NAME_PLACEHOLDER));
        let title_input = cx.new(|cx| InputState::new(window, cx).placeholder(ROLE_PLACEHOLDER));
        let instructions_input =
            cx.new(|cx| TextareaState::new(window, cx).placeholder(INSTRUCTIONS_PLACEHOLDER));
        let name_subscription = cx.subscribe_in(
            &name_input,
            window,
            |this: &mut Self, input, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.name = input.read(cx).value().to_string();
                    cx.notify();
                }
            },
        );
        name_input.update(cx, |input, cx| input.focus(window, cx));
        let agents = if config.agents.is_empty() {
            FALLBACK_AGENTS
                .iter()
                .map(|(id, name)| (id.to_string(), name.to_string()))
                .collect()
        } else {
            config.agents
        };
        let agent = config
            .default_agent
            .as_deref()
            .and_then(|default| agents.iter().position(|(id, _)| id == default))
            .or_else(|| agents.iter().position(|(id, _)| id == "claude"))
            .unwrap_or(0);
        Self {
            host,
            palette: config.palette,
            name_input,
            title_input,
            instructions_input,
            name: String::new(),
            agents,
            agent,
            agent_select: ModalSelect::new(),
            presets: config.presets,
            preset: None,
            pending: false,
            error: None,
            fit: ModalFit::fixed(),
            focus_handle: cx.focus_handle(),
            _subscriptions: vec![name_subscription],
        }
    }

    fn close_window_and_send(
        &mut self,
        command: NewGbotModalCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.remove_window();
        (self.host)(command, cx);
    }

    /// Closes the dialog, except while gxserver is creating the GBot: closing then would leave a
    /// GBot made that the user meant to cancel.
    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending {
            return;
        }
        self.close_window_and_send(NewGbotModalCommand::Cancel, window, cx);
    }

    fn create(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.name.trim().to_string();
        if name.is_empty() || self.pending {
            return;
        }
        let title = self.title_input.read(cx).value().trim().to_string();
        let instructions = self.instructions_input.read(cx).value().trim().to_string();
        let Some(agent) = self.agents.get(self.agent).map(|(id, _)| id.clone()) else {
            return;
        };
        let preset = self
            .preset
            .and_then(|index| self.presets.get(index))
            .and_then(|preset| preset["presetId"].as_str())
            .map(str::to_string);
        self.pending = true;
        self.error = None;
        cx.notify();
        (self.host)(
            NewGbotModalCommand::Create {
                name,
                title,
                instructions,
                agent,
                preset,
                reply: NewGbotCreateReply {
                    view: cx.entity().downgrade(),
                    window: window.window_handle(),
                },
            },
            cx,
        );
    }

    fn finish_create(
        &mut self,
        result: Result<(), String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pending = false;
        match result {
            Ok(()) => window.remove_window(),
            Err(refusal) => {
                self.error = Some(refusal);
                cx.notify();
            }
        }
    }

    /// Enter in the name or role field creates; in the instructions it is a new line, and Cmd/Ctrl+Enter
    /// creates.
    fn on_enter_action(&mut self, action: &Enter, window: &mut Window, cx: &mut Context<Self>) {
        let in_name = self.name_input.read(cx).focus_handle(cx).is_focused(window)
            || self
                .title_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window);
        if !action.secondary && !in_name {
            cx.propagate();
            return;
        }
        cx.stop_propagation();
        self.create(window, cx);
    }

    fn on_escape_action(&mut self, _: &Escape, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        if self.agent_select.open {
            self.agent_select.close();
            cx.notify();
            return;
        }
        self.cancel(window, cx);
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match self
            .agent_select
            .handle_key(event.keystroke.key.as_str(), self.agents.len())
        {
            ModalSelectKey::Consumed => {
                cx.notify();
                cx.stop_propagation();
                return;
            }
            ModalSelectKey::Choose(index) => {
                self.choose_agent(index, cx);
                cx.stop_propagation();
                return;
            }
            ModalSelectKey::Ignored => {}
        }
        match event.keystroke.key.as_str() {
            "escape" => self.cancel(window, cx),
            "enter" if event.keystroke.modifiers.secondary(cx) && !event.is_held => {
                self.create(window, cx)
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn choose_agent(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.agents.len() {
            self.agent = index;
        }
        self.agent_select.close();
        cx.notify();
    }

    /// The Runs on select: every agent a GBot may run on.
    fn render_agent_trigger(&self, cx: &mut Context<Self>) -> AnyElement {
        let value = self.agents.get(self.agent).map(|(_, name)| name.clone());
        let trigger = modal_select_trigger(
            &self.palette,
            &self.agent_select,
            "new-gbot-agent",
            value,
            "Pick an agent",
            false,
            |this: &mut Self, _window, cx| {
                let selected = Some(this.agent);
                this.agent_select.toggle(selected);
                cx.notify();
            },
            cx,
        );
        h_flex()
            .w_full()
            .on_children_prepainted(capture_child_bounds(
                self.agent_select.trigger_bounds.clone(),
                0,
            ))
            .child(trigger)
            .into_any_element()
    }

    /// The open agent list, drawn over the dialog.
    fn render_agent_menu(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let labels: Vec<String> = self.agents.iter().map(|(_, name)| name.clone()).collect();
        modal_select_menu(
            &self.palette,
            &self.agent_select,
            "new-gbot-agent-menu",
            &labels,
            Some(self.agent),
            |this: &mut Self, index, _window, cx| this.choose_agent(index, cx),
            |this: &mut Self, _window, cx| {
                this.agent_select.close();
                cx.notify();
            },
            window,
            cx,
        )
    }

    /// Fills the fields from preset `index` (`None`: Blank empties them).
    fn pick_preset(&mut self, index: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let field = |key: &str| {
            index
                .and_then(|index| self.presets.get(index))
                .and_then(|preset| preset[key].as_str())
                .unwrap_or_default()
                .to_string()
        };
        let (name, title, instructions) = (field("name"), field("title"), field("instructions"));
        self.name_input
            .update(cx, |input, cx| input.set_value(name.clone(), window, cx));
        self.title_input
            .update(cx, |input, cx| input.set_value(title, window, cx));
        self.instructions_input
            .update(cx, |input, cx| input.set_value(instructions, window, cx));
        self.name = name;
        self.preset = index;
        cx.notify();
    }

    /// Blank and each preset, as chips that wrap.
    fn render_start_from(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let chip = |id: usize, label: String, icon: Option<(String, u32)>, picked: bool| {
            h_flex()
                .id(("new-gbot-preset", id))
                .gap(px(6.0))
                .px(px(10.0))
                .h(px(28.0))
                .rounded(px(8.0))
                .border_1()
                .border_color(p.hairline)
                .bg(if picked {
                    p.card_picked_fill()
                } else {
                    p.raised
                })
                .hover(|chip| chip.bg(p.raised_hover))
                .cursor_pointer()
                .text_size(px(12.5))
                .children(icon.map(|(icon, hex)| {
                    svg()
                        .size(px(14.0))
                        .path(format!("titlebar/{icon}.svg"))
                        .text_color(rgb(hex))
                }))
                .child(label)
        };
        let mut chips = vec![
            chip(0, BLANK.to_string(), None, self.preset.is_none())
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.pick_preset(None, window, cx)
                }))
                .into_any_element(),
        ];
        for (index, preset) in self.presets.iter().enumerate() {
            let hex = preset["colorHex"]
                .as_str()
                .and_then(|hex| u32::from_str_radix(hex.trim_start_matches('#'), 16).ok())
                .unwrap_or(0x9fb0ff);
            let icon = preset["icon"].as_str().unwrap_or("robot").to_string();
            chips.push(
                chip(
                    index + 1,
                    preset["name"].as_str().unwrap_or_default().to_string(),
                    Some((icon, hex)),
                    self.preset == Some(index),
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.pick_preset(Some(index), window, cx)
                }))
                .into_any_element(),
            );
        }
        let description = self
            .preset
            .and_then(|index| self.presets.get(index))
            .and_then(|preset| preset["description"].as_str())
            .filter(|description| !description.is_empty())
            .map(str::to_string);
        v_flex()
            .gap(px(8.0))
            .child(modal_section_title(&p, FIELD_START_FROM))
            .child(div().flex().flex_wrap().gap(px(6.0)).children(chips))
            .when_some(description, |column, description| {
                column.child(modal_hint(&p, description))
            })
            .into_any_element()
    }

    fn render_body(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        v_flex()
            .w_full()
            .flex_1()
            .min_h_0()
            .gap(px(16.0))
            .when(!self.presets.is_empty(), |body| {
                body.child(self.render_start_from(cx))
            })
            .child(
                v_flex()
                    .gap(px(8.0))
                    .child(modal_section_title(&p, FIELD_NAME))
                    .child(modal_text_input(&p, &self.name_input, false, window, cx)),
            )
            .child(
                v_flex()
                    .gap(px(8.0))
                    .child(modal_section_title(&p, FIELD_ROLE))
                    .child(modal_text_input(&p, &self.title_input, false, window, cx)),
            )
            .child(
                v_flex()
                    .gap(px(8.0))
                    .child(modal_section_title(&p, FIELD_AGENT))
                    .child(self.render_agent_trigger(cx)),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .gap(px(8.0))
                    .line_height(px(20.3))
                    .child(modal_section_title(&p, FIELD_INSTRUCTIONS))
                    .child(modal_text_area(
                        &p,
                        &self.instructions_input,
                        None,
                        false,
                        window,
                        cx,
                    )),
            )
            .when_some(self.error.clone(), |body, error| {
                body.child(modal_error(&p, SharedString::from(error)))
            })
            .into_any_element()
    }

    fn render_footer(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let cancel = modal_action_button(
            &p,
            "new-gbot-cancel",
            CANCEL,
            None,
            ModalButtonTone::Neutral,
            self.pending,
            |this, window, cx| this.cancel(window, cx),
            cx,
        );
        let create = modal_action_button(
            &p,
            "new-gbot-create",
            CREATE,
            None,
            ModalButtonTone::Primary,
            self.name.trim().is_empty() || self.pending,
            |this, window, cx| this.create(window, cx),
            cx,
        );
        modal_footer(vec![cancel, create])
    }
}

impl Render for GpuiNewGbotModalWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let content = vec![
            modal_header(&p, TITLE, Some(DESCRIPTION)),
            self.render_body(window, cx),
        ];
        let footer = self.render_footer(cx);
        let menu = self.render_agent_menu(window, cx);
        modal_shell(
            &p,
            "ghostex-gpui-new-gbot-modal",
            &self.focus_handle,
            &self.fit,
            Self::on_key_down,
            content,
            footer,
            menu,
            cx,
        )
        .capture_action(cx.listener(Self::on_enter_action))
        .capture_action(cx.listener(Self::on_escape_action))
    }
}

impl ModalCornerClose for GpuiNewGbotModalWindow {
    fn close_from_corner(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel(window, cx);
    }
}

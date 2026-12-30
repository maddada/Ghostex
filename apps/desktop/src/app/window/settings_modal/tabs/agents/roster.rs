//! Your agents, the middle of Settings > Agents: one drag-to-reorder row per agent with its model,
//! what it may do, its switch and an arrow to its own page (own_page.rs). Above it an agent that
//! doesn't work waits under Needs you (status.rs), below it the ones that are off and were never
//! used under Add an agent (chips.rs).
//!
//! CDXC:Settings 2026-12-28 DECISION:
//! User, on the Agents page layouts ("agents: keeping in mind that for agents, if the user picks
//! that they use the terminal, like agent CLI, rarely, then we can really simplify that page"):
//! picked "A. One row per agent": the three things people come for are on the row (model, what it
//! may do, on or off), so all agents compare at a glance; in a narrow window each row takes two
//! lines. Agents that were never used are always in view under Add an agent instead of behind
//! More agents, and Your own agent is the last tile there. What stays from 2026-10-06: agents that
//! are off but were used before stay dimmed in their place, and custom agents sit among the others
//! with a Custom tag.
//!
//! CDXC:AgentLauncher 2026-10-06 DECISION:
//! User: "ok implement the plan", choosing A1, B2, C1 and D3 of the Agents page mockup (docs/2026-10-06/agents-settings/). A1: agents that are off but were used before stay dimmed in place in the list. B2: agents that are off and never used are a compact chip grid under "More agents"; a click turns one on. C1: custom agents sit in the same list with a Custom tag and are the only rows with Delete; "Add custom agent" is the last row. D3: a row speaks only when something is wrong, with one summary line and Fix all above the list. Every agent has a switch; built-in agents can only be turned off, never removed.
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::notice::settings_notice_colors;
use super::super::super::fields::{
    reorder_handle, reorder_order, reorder_row, reorder_scroll_container, settings_icon,
    settings_section, skeleton, switch_control, waiting_bar, waiting_name, wrapped_tooltip_text,
};
use super::super::super::model::SettingsTabId;
use super::super::super::palette::SettingsPalette;
use super::AgentsTab;
use super::cli::{cli_definition, ghost_icon_button, update_button_width};
use super::icons;
use super::logos::agent_icon_tile;
use super::model::{AgentButton, HookStatus, hook_agent_id, last_used_label, supports_accept_all};
use super::row_controls::{
    ROW_CONTROL_GAP, ROW_MODEL_WIDTH, ROW_MODEL_WIDTH_LEAST, ROW_PERMISSION_WIDTH,
};
use super::status::RowProblem;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, px, rgb,
};
use gpui_component::{h_flex, v_flex};

pub(super) const LIST: &str = "settings-agents";
/// What a row holds right of the two dropdowns (gap, switch, gap, arrow, the row's side), so their
/// column names sit over them.
const COLUMNS_END: f32 = 96.0;

/// The violet of the Custom tag.
fn custom_tag_color(p: &SettingsPalette) -> gpui::Rgba {
    if p.light {
        rgb(0x6d28d9)
    } else {
        rgb(0xc4b5fd)
    }
}

/// Below this width of the list the two dropdowns take a line of their own.
const WIDE_LIST: f32 = 820.0;
/// What a row holds beside its name, its button and the two dropdowns: borders, sides, grip,
/// logo, switch, arrow and gaps.
const ROW_AROUND: f32 = 246.0;
/// The least room for a name ("Antigravity"); its versions then stand on two lines.
const ROW_NAME_ROOM: f32 = 74.0;
/// A row's name and a line of its second line.
const NAME_LINE: f32 = 20.0;
const NOTE_LINE: f32 = 18.5714;
/// Above and below them: the row's own, and the button's that opens the agent.
const ROW_PAD: f32 = 6.0;
const NAME_PAD: f32 = 8.0;
/// A row without dropdowns below it.
const ROW_HEIGHT: f32 = 2.0 * (ROW_PAD + NAME_PAD) + NAME_LINE + NOTE_LINE;
/// The grip and the arrow at a row's ends.
const ROW_END: f32 = 28.0;
/// About "Version 2.1.267".
pub(super) const WAITING_NOTE: f32 = 92.0;
/// The logo tile of a row and what is left of it, which the second line starts under.
const NARROW_INDENT: f32 = 94.0;

/// Where a row's two dropdowns stand and how wide they are, the same for every row.
#[derive(Clone, Copy)]
pub(super) struct RowLayout {
    list: Option<gpui::Pixels>,
    /// The room of the widest button.
    button: f32,
    /// On a line of their own.
    narrow: bool,
    model: f32,
    permission: f32,
}

impl RowLayout {
    /// The model takes its whole width where the name, the row's button (`button`) and what the
    /// agent may do leave it; they move below the name only where its least width has no room
    /// either.
    fn new(list: Option<gpui::Pixels>, button: f32, permission: f32) -> Self {
        let layout = |narrow, model| Self {
            list,
            button,
            narrow,
            model,
            permission,
        };
        let Some(width) = list.map(f32::from) else {
            return layout(false, ROW_MODEL_WIDTH);
        };
        let fits = |model: f32| width - ROW_AROUND - button - permission - model >= ROW_NAME_ROOM;
        if width < WIDE_LIST || !fits(ROW_MODEL_WIDTH_LEAST) {
            layout(true, ROW_MODEL_WIDTH)
        } else if fits(ROW_MODEL_WIDTH) {
            layout(false, ROW_MODEL_WIDTH)
        } else {
            layout(false, ROW_MODEL_WIDTH_LEAST)
        }
    }

    /// The room of a row's words beside a button this wide and both dropdowns.
    pub(super) fn least_words(list: Option<gpui::Pixels>, button: f32, permission: f32) -> f32 {
        Self::new(list, button, permission).words(Some(button), true, true)
    }

    /// The room of a row's words beside its button (`None` without one) and its dropdowns.
    fn words(self, button: Option<f32>, model: bool, menus: bool) -> f32 {
        let list = self.list.map_or(0.0, f32::from);
        let mut room = list - ROW_AROUND - button.unwrap_or(-ROW_CONTROL_GAP);
        if !self.narrow && menus {
            room -= self.permission + if model { self.model } else { -ROW_CONTROL_GAP };
        }
        room
    }
}

/// A row's second line, and what its tooltip says.
#[derive(Default)]
pub(super) struct RowNote {
    pub(super) line: String,
    pub(super) words: String,
    /// What is left of `line` where all of it has no room.
    pub(super) start: Option<String>,
    /// As many lines as the row has room for on this visit (still.rs); at most two without it.
    pub(super) lines: Option<usize>,
    /// The words are still being read: a quiet bar stands in for them.
    pub(super) waiting: bool,
}

impl From<String> for RowNote {
    fn from(line: String) -> Self {
        Self {
            words: line.clone(),
            line,
            ..Self::default()
        }
    }
}

impl RowNote {
    pub(super) fn waiting() -> Self {
        Self {
            waiting: true,
            ..Self::default()
        }
    }

    /// `parts` behind each other. The problem is what is left where not all of them have room.
    pub(super) fn of(parts: Vec<NotePart>) -> Option<Self> {
        let joined = |text: fn(&Self) -> &str| {
            let texts: Vec<&str> = parts.iter().map(|(_, note)| text(note)).collect();
            texts.join(" · ")
        };
        let problem = parts.iter().find(|(part, _)| *part == PROBLEM);
        (!parts.is_empty()).then(|| Self {
            line: joined(|note| &note.line),
            words: joined(|note| &note.words),
            start: problem.map(|(_, note)| note.line.clone()),
            ..Self::default()
        })
    }
}

/// One thing a row's second line says, and its name in still.rs `hold_note`.
pub(super) type NotePart = (&'static str, RowNote);
const PROBLEM: &str = "problem";

/// A phrase in the middle of a line; only its first letter, since German nouns keep theirs.
pub(super) fn lower_first(text: &str) -> String {
    let mut letters = text.chars();
    letters
        .next()
        .map(|first| first.to_lowercase().chain(letters).collect())
        .unwrap_or_default()
}

impl AgentsTab {
    /// Opens an agent's own page (own_page.rs). It stays until its Back, another page, another
    /// computer or another search.
    pub(super) fn open_agent(&mut self, agent_id: &str, cx: &mut Context<Self>) {
        self.leave_agent();
        let query = self.store.read(cx).search_query().to_string();
        self.open_agent = Some((agent_id.to_string(), query));
        self.page_changed(cx);
    }

    pub(super) fn close_agent(&mut self, cx: &mut Context<Self>) {
        if self.open_agent.is_some() {
            self.leave_agent();
            self.page_changed(cx);
        }
    }

    /// Forgets the open agent and what only its page showed.
    pub(super) fn leave_agent(&mut self) {
        if self.open_agent.take().is_some() {
            self.cli_close_page();
        }
        self.held.own_page = None;
        self.program_details = false;
        self.open_menu = None;
    }

    /// The page shows other blocks now: it starts at its top, or back where the list was.
    fn page_changed(&mut self, cx: &mut Context<Self>) {
        let opened = self.open_agent.is_some();
        let list_scroll = &mut self.list_scroll;
        self.store.update(cx, |store, _| {
            store.blocks_changed();
            let handle = store.scroll_handle(SettingsTabId::Agents);
            if opened {
                *list_scroll = handle.offset();
                handle.set_offset(gpui::point(px(0.0), px(0.0)));
            } else {
                handle.set_offset(*list_scroll);
            }
        });
        cx.notify();
    }

    /// The agents of the list on this pass: every listed one but those under Needs you.
    pub(super) fn listed_agents(&mut self, cx: &Context<Self>) -> Vec<AgentButton> {
        let broken = self.needs_you(cx).agents;
        let mut agents: Vec<AgentButton> = self
            .ordered_agents(cx)
            .into_iter()
            .filter(|agent| !agent.enabled || !broken.contains(&agent.agent_id))
            .collect();
        if let Some(first) = &self.held.first {
            agents.sort_by_key(|agent| {
                let place = first.rows.iter().position(|id| *id == agent.agent_id);
                place.unwrap_or(usize::MAX)
            });
        }
        agents
    }

    pub(super) fn render_roster(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let status = self.local_hook_status(cx);
        let loading = self.hook_status_loading;
        let all = self.all_agents(cx);
        let any_listed = !self.ordered_agents(cx).is_empty();
        let agents = self.listed_agents(cx);
        let unlisted = self.unlisted_agents(cx);
        let to_come = self.rows_to_come(agents.len(), cx);
        self.hold_first_rows(&agents, &unlisted, cx);
        let mut rows: Vec<AnyElement> = Vec::new();
        // Known only after the rows were drawn, the offer waits for the next visit: it leads them.
        if self.held.first.is_none()
            && let Some(tidy) = self.render_tidy_up(p, &all, cx)
        {
            rows.push(tidy);
        }
        // No agent on: a notice card in the list's place.
        // A Settings search shows only matching rows, so the card waits until the search is cleared.
        let searching = self.store.read(cx).is_searching();
        let notice = (!any_listed && !searching && to_come == 0)
            .then(|| self.render_no_agents_notice(p, !unlisted.is_empty(), cx));
        let permission_width = self.permission_width(
            agents.iter().filter(|agent| agent.enabled),
            ROW_PERMISSION_WIDTH,
            window,
            cx,
        );
        let button = self.held_button_room(&agents, status.as_ref(), loading, window, cx);
        let layout = RowLayout::new(self.list_width.get(), button, permission_width);
        if !agents.is_empty() || to_come > 0 {
            let handle = self
                .store
                .update(cx, |store, _| store.scroll_handle(SettingsTabId::Agents));
            reorder_scroll_container(self, LIST, handle);
            let order = reorder_order(self, LIST, agents.len(), cx);
            let place = |slot: usize| {
                div().w_full().px(px(16.0)).when(slot > 0, |this| {
                    this.border_t_1().border_color(hsla(p.hairline))
                })
            };
            let mut list = v_flex().w_full();
            for (slot, index) in order.iter().copied().enumerate() {
                let agent = agents[index].clone();
                let row = self.render_agent_row(
                    p,
                    &agent,
                    index,
                    status.as_ref(),
                    loading,
                    layout,
                    window,
                    cx,
                );
                let wrapped = reorder_row(
                    self,
                    LIST,
                    index,
                    slot,
                    row,
                    |page: &mut Self, from, to, _window, cx| page.move_agent(from, to, cx),
                    cx,
                );
                list = list.child(place(slot).child(wrapped));
            }
            for slot in agents.len()..agents.len() + to_come {
                let row = self.waiting_agent_row(p, slot, cx);
                list = list.child(place(slot).child(row));
            }
            rows.push(list.into_any_element());
        }
        // The dropdowns' column names, over them while they sit on the row.
        let columns = (!layout.narrow && agents.iter().any(|agent| agent.enabled)).then(|| {
            let column = |label: &'static str, width: f32| {
                div()
                    .w(px(width))
                    .pl(px(12.0))
                    .text_size(px(13.0))
                    .line_height(px(18.0))
                    .text_color(hsla(p.muted))
                    .child(ghostex_i18n::tr(label))
            };
            h_flex()
                .gap(px(ROW_CONTROL_GAP))
                .pr(px(COLUMNS_END))
                .child(column("Model", layout.model))
                .child(column("What it may do", layout.permission))
                .into_any_element()
        });
        let section = settings_section(p, "Your agents", None, columns, rows);
        if section.is_none() && notice.is_none() {
            return None;
        }
        let width = self.list_width.clone();
        let page = cx.weak_entity();
        Some(
            v_flex()
                .w_full()
                .gap(px(12.0))
                .on_children_prepainted(move |bounds, _window, cx| {
                    let Some(now) = bounds.first().map(|bounds| bounds.size.width) else {
                        return;
                    };
                    // The rows are measured at their real width before an answer comes.
                    if width.replace(Some(now)) != Some(now) {
                        let page = page.clone();
                        cx.defer(move |cx| {
                            let _ = page.update(cx, |_, cx| cx.notify());
                        });
                    }
                })
                .children(notice)
                .children(section)
                .into_any_element(),
        )
    }

    /// A row that only gxserver's list knows, until it is there: an agent of the user's own that is
    /// off. Every part stands where the real one has it.
    fn waiting_agent_row(
        &self,
        p: &SettingsPalette,
        index: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let switch = switch_control(
            p,
            SharedString::from(format!("agent-to-come-{index}")),
            "",
            false,
            true,
            None,
            |_: &mut Self, _, _window, _cx| {},
            cx,
        );
        waiting_agent(p, index, true)
            .child(skeleton(p, switch).flex_shrink_0())
            .child(div().flex_shrink_0().size(px(ROW_END)))
            .into_any_element()
    }

    /// "No agents are on": the agents to turn on are right below it, and Add your own while its
    /// form is not open.
    fn render_no_agents_notice(
        &mut self,
        p: &SettingsPalette,
        has_more: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut card = NoticeCard::new("agents-none-on", "titlebar/robot.svg", "No agents are on")
            .body(if has_more {
                "Turn one on under Add an agent, or add your own."
            } else {
                "Add your own to start a chat."
            });
        if self.editor.is_none() {
            card = card.action(NoticeAction::secondary(
                "Add your own agent",
                bind_press(cx, |page: &mut Self, window, cx| {
                    page.open_editor(None, window, cx);
                    cx.notify();
                }),
            ));
        }
        card.render(&settings_notice_colors(p))
    }

    /// An agent's logo, name and second line, which open its page. `faded` while it is off.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn agent_row_name(
        &mut self,
        p: &SettingsPalette,
        agent_id: &str,
        name: &str,
        icon: Option<&str>,
        tag: Option<AnyElement>,
        note: Option<RowNote>,
        faded: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = agent_id.to_string();
        h_flex()
            .id(SharedString::from(format!("agent-row-open-{agent_id}")))
            .role(gpui::Role::Button)
            .aria_label(SharedString::from(ghostex_i18n::tr_args(
                "{name} settings",
                &[("name", name)],
            )))
            .flex_1()
            .flex_basis(px(164.0))
            .min_w_0()
            .p(px(NAME_PAD))
            .gap(px(12.0))
            .items_center()
            .rounded(px(MODAL_RADIUS_CONTROL))
            .cursor_pointer()
            .when(faded, |this| this.opacity(0.55))
            .on_press(cx, move |page, _window, cx| page.open_agent(&open, cx))
            .child(agent_icon_tile(icon, p))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    // A row is as high with one line as with two.
                    .min_h(px(NAME_LINE + NOTE_LINE))
                    .justify_center()
                    .child(
                        h_flex()
                            .min_w_0()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .text_size(px(14.0))
                                    .line_height(px(NAME_LINE))
                                    .text_color(hsla(p.foreground))
                                    .child(name.to_string()),
                            )
                            .children(tag),
                    )
                    .children(note.map(|note| {
                        if note.waiting {
                            return waiting_bar(p, WAITING_NOTE, NOTE_LINE).into_any_element();
                        }
                        div()
                            .id(SharedString::from(format!("agent-row-subtitle-{agent_id}")))
                            .min_w_0()
                            .overflow_hidden()
                            .line_clamp(note.lines.unwrap_or(2))
                            .when_some(note.lines, |this, lines| {
                                this.h(px(NOTE_LINE * lines as f32))
                            })
                            .text_ellipsis()
                            .text_size(px(13.0))
                            .line_height(px(NOTE_LINE))
                            .text_color(hsla(p.muted))
                            .when(!note.words.is_empty(), |this| {
                                this.tooltip(wrapped_tooltip_text(note.words))
                            })
                            .child(tr_text(note.line))
                            .into_any_element()
                    })),
            )
            .into_any_element()
    }

    /// The arrow at the end of a row, to the agent's page.
    pub(super) fn agent_row_arrow(
        &mut self,
        p: &SettingsPalette,
        agent_id: &str,
        name: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = agent_id.to_string();
        ghost_icon_button(
            p,
            SharedString::from(format!("agent-row-chevron-{agent_id}")),
            ghostex_i18n::tr_args("{name} settings", &[("name", name)]),
            settings_icon(icons::CHEVRON_RIGHT, 16.0, p.muted).into_any_element(),
            false,
            false,
            move |page: &mut Self, _window, cx| page.open_agent(&open, cx),
            cx,
        )
    }

    /// An agent's switch, on its row and on its page.
    pub(super) fn agent_switch(
        &mut self,
        p: &SettingsPalette,
        agent: &AgentButton,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let switch_agent = agent.clone();
        switch_control(
            p,
            SharedString::from(format!("agent-enabled-{}", agent.agent_id)),
            SharedString::from(agent.name.clone()),
            agent.enabled,
            false,
            None,
            move |page: &mut Self, on, _window, cx| {
                if on {
                    page.turn_on_agent(&switch_agent, cx);
                } else {
                    page.set_agents_enabled(vec![switch_agent.agent_id.clone()], false, cx);
                }
            },
            cx,
        )
        .into_any_element()
    }

    /// The row's second line: what a custom agent is, or the version of a built-in one and the
    /// newer one that is out. The version is last, as it is what comes last.
    fn row_note(
        &mut self,
        agent: &AgentButton,
        cli_agent: &str,
        cx: &mut Context<Self>,
    ) -> Vec<NotePart> {
        if !agent.enabled {
            let off = match &agent.last_used_at {
                Some(at) => format!(
                    "{} · {}",
                    ghostex_i18n::tr("Off"),
                    lower_first(&last_used_label(at))
                ),
                None => "Off".to_string(),
            };
            return vec![("off", off.into())];
        }
        if !agent.is_default {
            if agent.terminal_only && !self.terminal_agents_shown(cx) {
                let hidden = "Runs only in a terminal, and Settings > General hides those";
                return vec![("hidden", hidden.to_string().into())];
            }
            let works_like = match agent.icon.as_deref() {
                Some("acp") => "Any ACP agent".to_string(),
                icon => match super::model::default_agent_by_icon(icon) {
                    Some(default) => {
                        ghostex_i18n::tr_args("Works like {name}", &[("name", &default.name)])
                    }
                    None => agent
                        .command
                        .clone()
                        .filter(|command| !command.trim().is_empty())
                        .unwrap_or_else(|| "No command yet".to_string()),
                },
            };
            return vec![("works like", works_like.into())];
        }
        let mut parts: Vec<NotePart> = Vec::new();
        if agent.terminal_only {
            let words = ghostex_i18n::tr("Terminal only").to_string();
            parts.push(("terminal", words.into()));
        }
        let memory_on = super::memory::memory_agent(&agent.agent_id).is_some_and(|memory_agent| {
            self.ensure_memory_status(cx);
            self.memory_warning(memory_agent)
        });
        if memory_on {
            let words = ghostex_i18n::tr("Memory is on").to_string();
            parts.push(("memory", words.into()));
        }
        let version = self.cli_version_note(cli_agent);
        parts.extend(version.map(|version| ("version", version)));
        parts
    }

    #[allow(clippy::too_many_arguments)]
    fn render_agent_row(
        &mut self,
        p: &SettingsPalette,
        agent: &AgentButton,
        index: usize,
        status: Option<&HookStatus>,
        loading: bool,
        layout: RowLayout,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let narrow = layout.narrow;
        let agent_id = agent.agent_id.clone();
        let cli_agent = self.cli_agent_id(agent);
        let name = agent.name.clone();
        let waits = self.list_waits().is_some();
        let grip = div()
            .size(px(ROW_END))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(MODAL_RADIUS_CONTROL))
            .child(settings_icon(icons::GRIP_VERTICAL, 16.0, p.muted));
        let grip = if waits {
            grip.flex_shrink_0().opacity(0.5).into_any_element()
        } else {
            let grip = grip.hover(|this| {
                this.bg(hsla(if p.light {
                    rgb(0xf1f1f1)
                } else {
                    css_fade(rgb(0x262626), 0.5)
                }))
            });
            reorder_handle(p, LIST, index, name.clone(), grip.into_any_element())
        };
        let row_status = self.render_row_status(p, agent, status, loading, cx);
        let mut has_model = false;
        let pickers = agent.enabled.then(|| {
            // Side by side on a line of their own, else under their column names.
            let slot = |width: f32, control: Option<AnyElement>| {
                div()
                    .min_w_0()
                    .when(!narrow, |this| this.w(px(width)).flex_shrink_0())
                    .children(control)
            };
            let model = match self.model_control(p, agent, layout.model, false, window, cx) {
                Some(super::row_controls::ModelControl::Pick { control, .. }) => Some(control),
                _ => None,
            };
            let permission = (agent.icon.as_deref() != Some("acp")
                && supports_accept_all(&agent.agent_id, agent.icon.as_deref()))
            .then(|| self.permission_control(p, agent, layout.permission, window, cx));
            has_model = model.is_some();
            let empty = model.is_none() && permission.is_none();
            // Without a model the version line gets its room; What it may do keeps its own, so a
            // model stays under its column's name. With neither, the line gets both.
            (!empty).then(|| {
                h_flex()
                    .gap(px(ROW_CONTROL_GAP))
                    .when(narrow, |this| {
                        this.w_full().flex_wrap().pl(px(NARROW_INDENT)).pb(px(12.0))
                    })
                    .when(!narrow, |this| this.flex_shrink_0())
                    .children(model.map(|model| slot(layout.model, Some(model))))
                    .when(!narrow || permission.is_some(), |this| {
                        this.child(slot(layout.permission, permission))
                    })
            })
        });
        let pickers = pickers.flatten();
        let problem = self.row_problem(agent, status, loading);
        let mut parts = self.row_note(agent, &cli_agent, cx);
        if let Some(word) = self.row_problem_word(agent, status, loading) {
            parts.insert(0, (PROBLEM, word.to_string().into()));
        }
        let mut note = self.hold_note(&agent_id, parts);
        if agent.enabled {
            let button = (!row_status.is_empty()).then(|| match problem {
                Some(RowProblem::HookOff { .. }) => layout.button,
                _ => update_button_width(window),
            });
            let room = layout.words(button, has_model, pickers.is_some());
            note = match note.or_else(|| self.note_to_come(agent, &cli_agent, cx)) {
                // An agent without a program Ghostex knows has no second line.
                None if cli_definition(&cli_agent).is_none() => {
                    self.hold_no_lines(&agent_id);
                    None
                }
                // With nothing to say yet it stays empty: the name is where it will be over words.
                note => self.hold_lines(&agent_id, note.unwrap_or_default(), room, window),
            };
        }
        let main = self.agent_row_name(
            p,
            &agent_id,
            &name,
            agent.icon.as_deref(),
            custom_tag(p, agent),
            note,
            !agent.enabled,
            cx,
        );
        let switch = self.agent_switch(p, agent, cx);
        let arrow = self.agent_row_arrow(p, &agent_id, &name, cx);
        let hover = p.raised_hover;
        let (beside, below) = if narrow {
            (None, pickers)
        } else {
            (pickers, None)
        };
        let header = h_flex()
            .id(SharedString::from(format!("agent-row-{agent_id}")))
            .mx(px(-16.0))
            .px(px(16.0))
            .py(px(ROW_PAD))
            .min_h(px(56.0))
            .gap_x(px(10.0))
            .items_center()
            .child(grip)
            .child(main)
            .children(row_status)
            .children(beside)
            .child(switch)
            .child(arrow);
        let mut row = v_flex().w_full().child(
            v_flex()
                .id(SharedString::from(format!("agent-row-lines-{agent_id}")))
                .mx(px(-16.0))
                .px(px(16.0))
                .hover(move |this| this.bg(hsla(hover)))
                .child(header)
                .children(below),
        );
        if let Some(step) = self.render_turn_on_step(p, agent, window, cx) {
            row = row.child(step);
        }
        // A search shows the settings it found in place (groups.rs).
        if self.search_opens(agent) {
            let hook_agent = hook_agent_id(agent);
            let hook_status = hook_agent
                .as_deref()
                .and_then(|hook| status.and_then(|status| status.item(hook)));
            let groups = self.agent_groups(
                p,
                agent,
                hook_agent.as_deref(),
                hook_status,
                loading && status.is_none(),
                &cli_agent,
                window,
                cx,
            );
            row = row.child(self.render_search_panel(p, groups));
        }
        row.into_any_element()
    }

    /// The search on now found a setting that sits on this agent's page.
    fn search_opens(&self, agent: &AgentButton) -> bool {
        (self.search_opens_claude
            && agent.is_default
            && agent.agent_id == super::claude_context::CLAUDE_AGENT_ID)
            || (self.search_opens_pi && super::pi_messages::is_pi_like(agent))
            || (agent.is_default
                && self
                    .search_opens_idle_compaction
                    .contains(&agent.agent_id.as_str()))
            || (self.search_opens_session_mode
                && super::model::non_cli_mode_family(&agent.agent_id, agent.icon.as_deref())
                    .is_some())
    }
}

/// A row that is still to come, up to the end of its name and second line. What stands behind them
/// follows. `grip`: with the room of one at its start.
pub(super) fn waiting_agent(p: &SettingsPalette, index: usize, grip: bool) -> gpui::Div {
    h_flex()
        .w_full()
        .h(px(ROW_HEIGHT))
        .gap_x(px(10.0))
        .items_center()
        .when(grip, |this| {
            this.child(div().flex_shrink_0().size(px(ROW_END)))
        })
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .px(px(NAME_PAD))
                .gap(px(12.0))
                .items_center()
                .child(skeleton(p, div().size(px(36.0))).flex_shrink_0())
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(waiting_name(p, index, NAME_LINE))
                        .child(waiting_bar(p, WAITING_NOTE, NOTE_LINE)),
                ),
        )
}

/// The Custom tag of the user's own agents.
pub(super) fn custom_tag(p: &SettingsPalette, agent: &AgentButton) -> Option<AnyElement> {
    (!agent.is_default).then(|| {
        let color = custom_tag_color(p);
        div()
            .flex_shrink_0()
            .px(px(6.0))
            .py(px(1.0))
            .rounded(px(6.0))
            .border_1()
            .border_color(hsla(css_fade(color, 0.35)))
            .text_size(px(11.0))
            .line_height(px(15.0))
            .text_color(hsla(color))
            .child(ghostex_i18n::tr("Custom"))
            .into_any_element()
    })
}

#[cfg(all(test, feature = "modal-demo-snapshot"))]
mod tests {
    use super::super::super::super::model::{GxserverRpcReply, SettingsTabId};
    use super::super::super::sync::tests::{Host, settings};
    use super::AgentsTab;
    use gpui::{AppContext as _, TestAppContext};
    use serde_json::json;
    use std::cell::RefCell;
    use std::rc::Rc;

    const READ: &str = "/api/readSidebarHud";

    fn reads(host: &Rc<RefCell<Host>>) -> usize {
        let host = host.borrow();
        host.asked.iter().filter(|(path, _)| path == READ).count()
    }

    fn oldest_read(host: &Rc<RefCell<Host>>) -> GxserverRpcReply {
        let mut host = host.borrow_mut();
        let at = host.asked.iter().position(|(path, _)| path == READ);
        host.asked.remove(at.expect("the list was asked for")).1
    }

    /// No list of new chats has it, so only the notice that something changed brings it.
    #[gpui::test]
    fn an_own_agent_no_new_chat_offers_gets_its_row_and_the_reason(cx: &mut TestAppContext) {
        use ghostex_settings_catalog::agents_in_terminal;
        let (store, host) = settings(cx);
        store.update(cx, |store, cx| {
            store.update_setting(agents_in_terminal::KEY, json!("rarely"), cx);
            store.set_active_tab(SettingsTabId::Agents, cx);
        });
        let cx = cx.add_empty_window();
        let page = cx.update(|window, cx| cx.new(|cx| AgentsTab::new(store.clone(), window, cx)));
        cx.run_until_parked();
        let claude = json!({
            "agentId": "claude", "name": "Claude", "enabled": true, "isDefault": true,
        });
        let own = json!({
            "agentId": "custom-1", "name": "Notes", "command": "notes", "enabled": true,
            "terminalOnly": true,
        });
        let before = json!({ "agentRoster": [claude.clone()] });
        let after = json!({ "agentRoster": [claude, own] });
        let first = oldest_read(&host);
        cx.update(|_, cx| first(Ok(before.clone()), cx));
        cx.run_until_parked();
        assert_eq!(reads(&host), 0);

        // Two changes: the second one while the list is being read.
        let changed = json!({ "type": "agentRosterChanged" });
        for _ in 0..2 {
            store.update(cx, |store, cx| {
                store.receive_host_payload(changed.clone(), cx)
            });
            cx.run_until_parked();
        }
        assert_eq!(reads(&host), 1);
        let second = oldest_read(&host);
        cx.update(|_, cx| second(Ok(before), cx));
        cx.run_until_parked();
        assert_eq!(reads(&host), 1);
        let third = oldest_read(&host);
        cx.update(|_, cx| third(Ok(after), cx));
        cx.run_until_parked();
        assert_eq!(reads(&host), 0);

        page.update(cx, |page, cx| {
            let agents = page.ordered_agents(cx);
            let own = agents.iter().find(|agent| agent.agent_id == "custom-1");
            let note = page.row_note(own.expect("it has a row"), "custom-1", cx);
            let parts: Vec<&str> = note.iter().map(|(part, _)| *part).collect();
            assert_eq!(parts, ["hidden"]);
        });
    }
}

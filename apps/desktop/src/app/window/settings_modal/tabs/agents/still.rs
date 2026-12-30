//! What keeps this page still while its answers come in (CDXC:Settings 2026-12-29 DECISION in
//! fields/steady.rs): the last answers it starts with, and what one visit to it holds on to.
//!
//! The first drawing of a visit decides which agents stand under Needs you, the order of the tiles,
//! the room for a row's button and how many lines its second line has. An answer that comes later
//! changes words and buttons in place; what would move the page waits for the next visit. So an
//! agent found broken only after the page was drawn says so in its row, with its button, and leads
//! the page from the next visit on.
//!
//! Before gxserver's list is there the app knows the agents that are on and every built-in one that
//! isn't, so those stand from the first frame. Only the user's own agents that are off are still to
//! come: they have skeletons at the list's end, and come in there. A built-in one that is off keeps
//! its tile under Add an agent on this visit, also when it was used before
//! (CDXC:Settings 2026-12-30 DECISION in fields/steady.rs).
use super::super::super::super::native_modal_kit::tr_text;
use super::super::super::fields::{last_answer, settings_text_width, waiting_bar};
use super::super::super::palette::SettingsPalette;
use super::AgentsTab;
use super::cli::cli_definition;
use super::model::{AgentButton, HookStatus, agents_from_hud, roster_from_hud_answer};
use super::roster::{NotePart, RowNote, WAITING_NOTE};
use super::row_controls::ROW_PERMISSION_WIDTH;
use gpui::{
    AnyElement, Context, FontWeight, IntoElement as _, ParentElement as _, Pixels, Styled as _,
    Window, div, px,
};
use serde_json::Value;
use std::collections::HashMap;

/// The height of a list item's second line (fields/row.rs).
const PROGRAM_LINE: f32 = 18.2;

/// This page's name among the last answers.
pub(super) const PAGE: &str = "agents";
/// The keys of its answers. A picked computer has programs, hooks and memory of its own.
pub(super) const ROSTER: &str = "roster";
pub(super) const PROGRAMS: &str = "programs";
pub(super) const HOOKS: &str = "hooks";
pub(super) const MEMORY: &str = "memory";
pub(super) const SKILLS: &str = "skills";
pub(super) const DEFAULT_AGENT: &str = "default agent";

/// Your agents, whose number of rows is remembered (`SettingsStore::skeleton_rows`).
const ROWS: &str = "agents/list";
/// How many agents are likely on while not even that is known.
const LIKELY_ON: usize = 3;

/// The roster as gxserver told it last.
#[derive(Clone)]
pub(super) struct KnownRoster {
    /// The `hud.agents` it was read against: with other agents since, it says nothing any more.
    hud: Vec<AgentButton>,
    pub(super) agents: Vec<AgentButton>,
    pub(super) pins: HashMap<String, String>,
}

impl KnownRoster {
    /// A `readSidebarHud { includeAgentRoster }` answer; `None` from a gxserver without a roster.
    pub(super) fn read(answer: &Value, hud: Option<&Value>) -> Option<Self> {
        let pins = answer.get("agentModelPins").and_then(Value::as_object);
        Some(Self {
            hud: agents_from_hud(hud),
            agents: roster_from_hud_answer(answer)?,
            pins: pins
                .into_iter()
                .flatten()
                .filter_map(|(family, pin)| {
                    let model = pin.get("model").and_then(Value::as_str)?;
                    (!ghostex_gx_chat_core::menus::catalog::is_placeholder_model_value(model))
                        .then(|| (family.clone(), model.to_string()))
                })
                .collect(),
        })
    }
}

/// What this visit to the page was drawn with first.
#[derive(Default)]
pub(super) struct Held {
    needs_you: Option<NeedsYou>,
    /// The page was drawn before gxserver's list was there.
    pub(super) first: Option<FirstRows>,
    /// Add an agent's tiles, or the picked computer's agents.
    order: Vec<String>,
    list: Option<HeldList>,
    /// What each row's second line says, in the order it came.
    notes: HashMap<String, Vec<String>>,
    /// The Windows links notice was known already, so it leads the page; else it comes last.
    notice_leads: Option<bool>,
    /// Install in the hooks card keeps its room, because the card was drawn before its status came.
    install_room: Option<bool>,
    /// The open agent's page (own_page.rs).
    pub(super) own_page: Option<HeldPage>,
}

/// The agents of Your agents and Add an agent as they stood before gxserver's list was there. The
/// rows it adds follow these on this visit, wherever their place is.
#[derive(Default)]
pub(super) struct FirstRows {
    pub(super) rows: Vec<String>,
    tiles: Vec<String>,
}

/// Needs you: the agents that didn't work, and the ones turned on from another computer whose
/// program isn't on this one.
#[derive(Clone, Default)]
pub(super) struct NeedsYou {
    pub(super) agents: Vec<String>,
    pub(super) from_sync: Vec<AgentButton>,
}

/// What the rows of Your agents go by, at one width of the list.
struct HeldList {
    width: Option<Pixels>,
    /// The room of the widest button.
    button: f32,
    /// The button that installs a hook has its long words.
    long_hook: bool,
    /// How many lines each second line has.
    lines: HashMap<String, usize>,
}

/// What an agent's own page was drawn with first.
pub(super) struct HeldPage {
    pub(super) program_first: Option<bool>,
    /// Its program has a second line.
    program_line: Option<bool>,
    /// Known when it opened; a card or row that depends on it doesn't join later.
    pub(super) skills: bool,
    pub(super) memory: bool,
    pub(super) memory_error: bool,
    pub(super) hook: bool,
}

/// `items` in the order this visit drew them first; the ones that came since follow.
fn in_held_order<T>(held: &mut Vec<String>, items: &mut [T], id: impl Fn(&T) -> &str) {
    items.sort_by_key(|item| {
        held.iter()
            .position(|known| known == id(item))
            .unwrap_or(usize::MAX)
    });
    for item in items.iter() {
        if !held.iter().any(|known| known == id(item)) {
            held.push(id(item).to_string());
        }
    }
}

impl AgentsTab {
    /// Starts a visit to the page, or to another computer's: with the answers this app knows.
    pub(super) fn recall(&mut self, cx: &Context<Self>) {
        let computer = self.shown_machine.clone();
        let computer = computer.as_deref();
        self.held = Held::default();
        self.cli_reset();
        self.cli.list = last_answer(PAGE, computer, PROGRAMS).unwrap_or_default();
        self.recall_memory();
        self.recall_skill_agents();
        self.remote_hooks = computer.and_then(|_| last_answer(PAGE, computer, HOOKS));
        self.roster_unread = false;
        self.roster_error = None;
        if computer.is_some() {
            return;
        }
        if let Some(facts) = last_answer(PAGE, None, DEFAULT_AGENT) {
            self.default_agent_facts = facts;
        }
        self.roster_answered = false;
        self.roster_fresh = false;
        self.roster_late = false;
        self.roster = None;
        let on = agents_from_hud(self.store.read(cx).hud());
        if let Some(known) =
            last_answer::<KnownRoster>(PAGE, None, ROSTER).filter(|known| known.hud == on)
        {
            self.roster = Some(known.agents);
            self.agent_model_pins = known.pins;
        }
        self.roster_unread = self.roster.is_none() && self.cli_connected(cx);
    }

    /// Not even which agents are on is known yet: Settings opened before the app had read anything.
    pub(super) fn agents_unknown(&self, cx: &gpui::App) -> bool {
        self.roster_unread && agents_from_hud(self.store.read(cx).hud()).is_empty()
    }

    /// The agent's place is Your agents, not Add an agent.
    pub(super) fn has_row(&self, agent: &AgentButton) -> bool {
        let first_a_tile =
            (self.held.first.as_ref()).is_some_and(|first| first.tiles.contains(&agent.agent_id));
        agent.listed() && (agent.enabled || !first_a_tile)
    }

    /// Notes the page as it stands while gxserver's list is on its way.
    pub(super) fn hold_first_rows(
        &mut self,
        rows: &[AgentButton],
        tiles: &[AgentButton],
        cx: &gpui::App,
    ) {
        if !self.roster_unread {
            return;
        }
        let ids = |agents: &[AgentButton]| -> Vec<String> {
            agents.iter().map(|agent| agent.agent_id.clone()).collect()
        };
        self.held.first = Some(match self.agents_unknown(cx) {
            true => FirstRows::default(),
            false => FirstRows {
                rows: ids(rows),
                tiles: ids(tiles),
            },
        });
    }

    /// How many rows gxserver's list is likely to add to the `shown` ones.
    pub(super) fn rows_to_come(&self, shown: usize, cx: &gpui::App) -> usize {
        if !self.roster_unread {
            return 0;
        }
        let guess = match self.agents_unknown(cx) {
            true => LIKELY_ON,
            false => shown,
        };
        let likely = self.store.read(cx).skeleton_rows(ROWS, guess);
        likely.saturating_sub(shown)
    }

    /// Remembers for the next first visit how many rows the list then has.
    pub(super) fn remember_roster_rows(&mut self, cx: &mut Context<Self>) {
        let agents = self.all_agents(cx);
        let rows = agents
            .iter()
            .filter(|agent| agent.enabled || !agent.is_default);
        let rows = rows.count();
        self.store
            .update(cx, |store, cx| store.remember_rows(ROWS, rows, cx));
    }

    /// The agents' hooks as the app says them now, or as it said them last while it still looks.
    pub(super) fn hook_payload(&self, cx: &gpui::App) -> Option<Value> {
        let now = self.store.read(cx).host_payload("agentHookStatus");
        if let Some(status) = now.filter(|status| status_complete(status)) {
            return Some(status.clone());
        }
        last_answer(PAGE, None, HOOKS).or_else(|| now.cloned())
    }

    /// Needs you as this visit drew it first.
    pub(super) fn needs_you(&mut self, cx: &Context<Self>) -> NeedsYou {
        if let Some(held) = &self.held.needs_you {
            return held.clone();
        }
        let agents = self.ordered_agents(cx);
        let status = self.local_hook_status(cx);
        let loading = self.hook_status_loading;
        let held = NeedsYou {
            agents: self
                .problems(&agents, status.as_ref(), loading)
                .into_iter()
                .map(|(agent, _)| agent.agent_id)
                .collect(),
            from_sync: self.missing_from_sync(&agents, status.as_ref(), loading),
        };
        self.held.needs_you = Some(held.clone());
        held
    }

    /// The tiles of Add an agent, or the picked computer's agents, in this visit's order.
    pub(super) fn hold_order<T>(&mut self, items: &mut [T], id: impl Fn(&T) -> &str) {
        in_held_order(&mut self.held.order, items, id);
    }

    /// The room for a row's button at this width of the list.
    pub(super) fn held_button_room(
        &mut self,
        agents: &[AgentButton],
        status: Option<&HookStatus>,
        loading: bool,
        window: &Window,
        cx: &Context<Self>,
    ) -> f32 {
        let width = self.list_width.get();
        if let Some(held) = self.held.list.as_ref().filter(|held| held.width == width) {
            return held.button;
        }
        let permission = self.permission_width(
            agents.iter().filter(|agent| agent.enabled),
            ROW_PERMISSION_WIDTH,
            window,
            cx,
        );
        let (button, long_hook) =
            self.row_button_width(agents, status, loading, permission, window);
        self.held.list = Some(HeldList {
            width,
            button,
            long_hook,
            lines: HashMap::new(),
        });
        button
    }

    /// Whether a row's button that installs a hook has its long words on this visit: not where it
    /// was found off only after the row was drawn, nor where they leave too little room beside them.
    pub(super) fn long_hook_button(&self) -> bool {
        self.held.list.as_ref().is_some_and(|held| held.long_hook)
    }

    /// The second line of the row `key`. What comes later in this visit joins at its end, so the
    /// words that are there stay where they are.
    pub(super) fn hold_note(&mut self, key: &str, mut parts: Vec<NotePart>) -> Option<RowNote> {
        let order = self.held.notes.entry(key.to_string()).or_default();
        in_held_order(order, &mut parts, |(part, _)| part);
        RowNote::of(parts)
    }

    /// `note` with as many lines as `key` had when this visit drew it first, `room` being the
    /// width it has: only its start where the rest would need another line. `None` where the row
    /// was drawn without a second line.
    pub(super) fn hold_lines(
        &mut self,
        key: &str,
        mut note: RowNote,
        room: f32,
        window: &Window,
    ) -> Option<RowNote> {
        let width = self.list_width.get();
        let Some(held) = self
            .held
            .list
            .as_mut()
            .filter(|held| width.is_some() && held.width == width)
        else {
            return Some(note);
        };
        let fits = |line: &String| {
            let words = tr_text(line.clone());
            settings_text_width(&words, 13.0, FontWeight::NORMAL, window) <= room
        };
        if !fits(&note.line)
            && let Some(start) = note.start.take().filter(fits)
        {
            note.line = start;
        }
        let lines = *held
            .lines
            .entry(key.to_string())
            .or_insert_with(|| if fits(&note.line) { 1 } else { 2 });
        note.lines = Some(lines);
        (lines > 0).then_some(note)
    }

    /// The row `key` has no second line on this visit.
    pub(super) fn hold_no_lines(&mut self, key: &str) {
        if let Some(held) = &mut self.held.list {
            held.lines.entry(key.to_string()).or_insert(0);
        }
    }

    /// A row's second line until the versions are read (kept_list.rs says why they can't be): `None`
    /// for an agent that has none.
    pub(super) fn note_to_come(
        &self,
        agent: &AgentButton,
        cli_agent: &str,
        cx: &gpui::App,
    ) -> Option<RowNote> {
        (agent.is_default
            && self.cli.list.is_empty()
            && self.cli_connected(cx)
            && cli_definition(cli_agent).is_some())
        .then(RowNote::waiting)
    }

    /// Whether the Windows links notice leads the page on this visit.
    pub(super) fn notice_leads(&mut self) -> bool {
        let known = !self.cli.list.is_empty();
        *self.held.notice_leads.get_or_insert(known)
    }

    /// Whether Install in the hooks card keeps its room on this visit; `unknown` while the card
    /// can't say yet whether it is needed.
    pub(super) fn install_keeps_room(&mut self, unknown: bool) -> bool {
        *self.held.install_room.get_or_insert(unknown)
    }

    /// The second line of Its program: `note`, a bar while that is being read, or nothing in its
    /// place. `None` where the page was drawn without it.
    pub(super) fn hold_program_line(
        &mut self,
        p: &SettingsPalette,
        note: Option<String>,
        known: bool,
        cx: &gpui::App,
    ) -> Option<AnyElement> {
        let failed = self.cli.list_error.is_some();
        let waiting = !known && !failed && self.cli_connected(cx);
        let note = note.or_else(|| (!known && failed).then(|| "Couldn't check".to_string()));
        let line = note.is_some() || waiting;
        let line = match &mut self.held.own_page {
            Some(page) => *page.program_line.get_or_insert(line),
            None => line,
        };
        line.then(|| match note {
            Some(note) => div().child(tr_text(note)).into_any_element(),
            None if waiting => waiting_bar(p, WAITING_NOTE, PROGRAM_LINE).into_any_element(),
            None => div().h(px(PROGRAM_LINE)).into_any_element(),
        })
    }

    /// The user asked for the versions again: what comes may give Its program its second line.
    pub(super) fn free_program_line(&mut self) {
        if let Some(page) = &mut self.held.own_page {
            page.program_line = None;
        }
    }

    /// Notes what is known when an agent's own page is drawn first.
    pub(super) fn hold_own_page(&mut self, hook_known: bool) {
        if self.held.own_page.is_some() {
            return;
        }
        let (memory, memory_error) = self.memory_known();
        self.held.own_page = Some(HeldPage {
            program_first: None,
            program_line: None,
            skills: self.skill_agents_known(),
            memory,
            memory_error,
            hook: hook_known,
        });
    }
}

/// The host's walk over every agent is done: a post on the way says `complete: false`.
pub(super) fn status_complete(status: &Value) -> bool {
    status.get("complete").and_then(Value::as_bool) != Some(false)
}

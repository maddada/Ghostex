//! The Thread models rows: each kind of work with the models its threads start on, and the dialog
//! with the rest of it (its name and when it counts, another provider than the work, which model it
//! starts with, the computer). Settings > Coordinators (settings_modal/tabs/coordinators.rs) and a
//! coordinator's Control panel (coordinator_control.rs) draw the same ones: the owner hands them
//! what to show ([`WorkKindsLook`]) each time it draws, puts [`WorkKinds::rows`] in its section and
//! [`WorkKinds::dialog`] over its page, and saves what a [`WorkKindsEvent`] says.
//!
//! A model is picked in the new session's model picker (settings_modal/fields/model_picker.rs),
//! which gxserver projects over the agents that can start threads (`/api/coordinatorWorkMenu`,
//! server/src/server/coordinator_work_menu.rs). It only answers the pick (`draft`): the whole kind
//! is saved by the owner. A Ghostex from before own kinds saves it itself and answers its page.
//!
//! See CDXC:Coordinators 2026-12-08 DECISION in server/src/server/coordinator_work_menu.rs, and
//! CDXC:Coordinators 2027-01-02 DECISION in server/src/coordinators/kinds.rs for what a kind has.
//!
//! CDXC:Coordinators 2027-01-01 DECISION:
//! User, of the row with several models: "i dont like the ui here for one that has multiple models please make this look better", then picked "Title on top, models across the full width" (Q4261) and "Grey, with No room" (Q4262). Every kind of work has Add model at the right of its title and its models below it as the lines of one full-width list, also with a single model; the grip and the x show when a line is pointed at, and a model with no room is grey and says until when. Supersedes the look picked for GitHub discussion #3600 the same day (buttons below each other with "then" between them, a single model as a button beside its title, Add another model in the picker). Kept from it: the models stand below each other, in the order they are used in (server/src/coordinators/setup_lineup.rs).

use super::native_modal_kit::{MODAL_RADIUS_CONTROL, bind_press, hsla, tr_text};
use super::settings_modal::catalog::SettingOption;
use super::settings_modal::fields::model_picker::{
    ModelPickerConfig, ModelPickerEvent, ModelPickerField, PickerAction, PickerHost, PickerLine,
};
use super::settings_modal::fields::row::{Here, here_line, setting_row_with_aside};
use super::settings_modal::fields::{
    ButtonSize, ButtonVariant, ComputerDropdownLook, ComputerOption, FieldStates, Off, RowSpec,
    SelectOwner, computer_dropdown, editor_row, editor_switch_row, icon, move_index,
    reorder_handle, reorder_is_dragging, reorder_order, reorder_row, settings_button,
    settings_button_sized, settings_dialog_sheet, settings_icon, settings_section,
    settings_segmented, settings_text_input, switch_control,
};
use super::settings_modal::palette::SettingsPalette;
use crate::app::helpers::clock;
use chrono::{DateTime, Local};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable as _,
    InteractiveElement as _, IntoElement as _, ParentElement as _, SharedString, Styled as _,
    Window, div, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};
use std::collections::HashMap;

const ENDPOINT: &str = "/api/coordinatorWorkMenu";

/// How many models a kind of work can name (server/src/coordinators/setup_lineup.rs).
const MODELS_MAX: usize = 6;
/// Where a line's grip stands, in the row's own side padding, so the list keeps the title's edges.
const GRIP_WIDTH: f32 = 20.0;
const DIALOG_WIDTH: f32 = 600.0;
const FIELD_WIDTH: f32 = 320.0;
const REMOVE: PickerAction = PickerAction {
    id: "remove",
    label: "Remove",
    icon: icon::TRASH,
};
const FIRST: &str = "first";
const MOST_LEFT: &str = "mostLeft";

/// The fixed kinds of work: the setup's key, what `--work` takes, the row's title.
pub(crate) const KINDS: [(&str, &str, &str); 3] = [
    ("large", "large", "Large and complex work"),
    ("hard", "focused", "Hard, focused work"),
    ("simple", "simple", "Simple work"),
];

/// The rows that Settings and the Control panel both have beside the kinds: title and explanation.
pub(crate) const CARRY_ON: (&str, &str) = (
    "Go on with the next model",
    "When a thread's model runs out while it works, the thread goes on with the next model in its list. Off, it waits and you pick on its card.",
);
pub(crate) const SWITCH_TO: (&str, &str) = (
    "Switch to",
    "Each kind of work moves to this agent's model and effort for that kind.",
);
pub(crate) const CONTINUE_WORKERS: (&str, &str) = (
    "Continue worker threads after Ghostex closes",
    "Worker threads that were working when Ghostex or the computer closed continue by themselves when it starts again, compacting long ones first. Off, their coordinator asks you first with Continue and Not now.",
);
pub(crate) const CLOSE_FINISHED: (&str, &str) = (
    "Close finished workers",
    "A worker's chat closes by itself two hours after it finishes. Its coordinator first gets anything still open and asks you what it can't settle. Pinned chats and chats with unmerged work stay open, and a closed chat opens again with its history.",
);
/// What happens when an agent runs low, and when a computer may be used: value and label.
pub(crate) const LOW_USAGE: [(&str, &str); 3] = [
    ("switch", "Switch agent"),
    ("ask", "Ask me"),
    ("stay", "Wait for reset"),
];
pub(crate) const RULES: [(&str, &str); 3] = [
    ("always", "Always"),
    ("away", "Only when I'm away"),
    ("never", "Never"),
];

pub(crate) fn low_usage_words(choice: &str) -> &'static str {
    match choice {
        "switch" => {
            "Once every account of an agent has little room left, new threads start on the agent you pick below."
        }
        "stay" => "New threads stay on the same agent and wait for its usage to reset.",
        _ => "The coordinator asks you once before it starts new threads on another agent.",
    }
}

/// One row: the kind as gxserver has it (server/src/coordinators/kinds.rs `Kind`), and in a
/// Control panel how it stands to Settings.
#[derive(Clone, Default)]
pub(crate) struct KindRow {
    pub(crate) kind: Value,
    pub(crate) only: bool,
    pub(crate) changed: bool,
    /// Settings' models for it, when those are what differs.
    pub(crate) settings: Option<SharedString>,
}

/// What the rows show, from the owner each time it draws.
#[derive(Clone)]
pub(crate) struct WorkKindsLook {
    pub(crate) palette: SettingsPalette,
    pub(crate) rows: Vec<KindRow>,
    pub(crate) agents: Vec<Value>,
    /// `noRoom` of the page's answer: the models that new threads skip now.
    pub(crate) no_room: Value,
    /// The computers a kind can be given to, this one first.
    pub(crate) computers: Vec<ComputerOption>,
    /// That computer's Ghostex knows own kinds, lists of models.
    pub(crate) own_kinds: bool,
    pub(crate) lists: bool,
    /// The rows are still to come: skeletons.
    pub(crate) coming: bool,
}

pub(crate) enum WorkKindsEvent {
    /// A kind as it should be now, whole. Without an `id` it is a new one in Settings. `work` is
    /// the same change for a Ghostex from before own kinds.
    Put {
        kind: Value,
        work: Option<Value>,
    },
    /// Takes an own kind out.
    Remove(String),
    /// A Control panel's row goes back to Settings.
    UseSettings(String),
    /// An older Ghostex saved the pick and answered its page.
    Page(Value),
    Failed(String),
}

impl EventEmitter<WorkKindsEvent> for WorkKinds {}

/// The open dialog.
struct Editing {
    id: String,
    /// A kind being added, not saved yet.
    new: Option<Value>,
    /// What was typed and isn't saved yet.
    name: Option<String>,
    when: Option<String>,
}

/// Which picker: in the dialog, the kind's id, the place in its list.
type PickerKey = (bool, String, usize);

pub(crate) struct WorkKinds {
    host: PickerHost,
    /// In a coordinator's Control panel.
    panel: bool,
    machine: Option<String>,
    look: Option<WorkKindsLook>,
    fields: FieldStates,
    pickers: HashMap<PickerKey, Entity<ModelPickerField>>,
    editing: Option<Editing>,
    close_after_pick: bool,
    focus: FocusHandle,
}

impl SelectOwner for WorkKinds {
    fn select_fields(&mut self) -> &mut FieldStates {
        &mut self.fields
    }
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn fixed(id: &str) -> Option<&'static (&'static str, &'static str, &'static str)> {
    KINDS.iter().find(|(key, ..)| *key == id)
}

/// What a row and a request call the kind.
fn word(id: &str) -> &str {
    fixed(id).map_or(id, |(_, word, _)| word)
}

fn models(kind: &Value) -> Vec<Value> {
    kind["models"].as_array().cloned().unwrap_or_default()
}

fn same_model(one: &Value, two: &Value) -> bool {
    ["agent", "model", "effort"]
        .iter()
        .all(|key| text(one, key) == text(two, key))
}

/// Whether two kinds say the same: what a Control panel's row differs in from Settings'.
pub(crate) fn same_kind(one: &Value, two: &Value) -> bool {
    let (mine, theirs) = (models(one), models(two));
    one["unused"] != true
        && ["when", "computer"]
            .iter()
            .all(|key| text(one, key) == text(two, key))
        && ["otherProvider", "mostLeft"]
            .iter()
            .all(|key| (one[*key] == true) == (two[*key] == true))
        && mine.len() == theirs.len()
        && mine
            .iter()
            .zip(&theirs)
            .all(|(one, two)| same_model(one, two))
}

/// The kinds of a setup as gxserver answers it, the fixed ones first. A Ghostex from before own
/// kinds has the fixed ones' models under `work` and `then`.
pub(crate) fn kinds_of(setup: &Value) -> Vec<Value> {
    if let Some(kinds) = setup["allKinds"].as_array() {
        return kinds.clone();
    }
    KINDS
        .iter()
        .map(|(key, _, name)| {
            let mut models = vec![setup["work"][*key].clone()];
            models.extend(
                setup["then"][*key]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .cloned(),
            );
            models.truncate(MODELS_MAX);
            json!({ "id": key, "name": name, "models": models })
        })
        .collect()
}

/// Whether some kind of work has a list of models.
pub(crate) fn names_several(kinds: &[Value]) -> bool {
    kinds
        .iter()
        .any(|kind| kind["models"].as_array().is_some_and(|list| list.len() > 1))
}

/// "Claude" for "Claude CLI".
pub(crate) fn agent_name(name: &str) -> &str {
    name.strip_suffix(" CLI").unwrap_or(name)
}

fn name_or_id<'a>(pick: &'a Value, name: &str, id: &str) -> &'a str {
    Some(text(pick, name))
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| text(pick, id))
}

/// A pick with its agent, and by its ids where the agent that suggests it gave no names.
pub(crate) fn pick_in_full(pick: &Value) -> String {
    [
        agent_name(name_or_id(pick, "agentLabel", "agent")),
        name_or_id(pick, "modelLabel", "model"),
        name_or_id(pick, "effortLabel", "effort"),
    ]
    .into_iter()
    .filter(|part| !part.is_empty())
    .collect::<Vec<_>>()
    .join(" · ")
}

/// How a saved pick reads on its button: the model and effort ("Opus 5.5 · High") beside the
/// agent's logo, or the agent's name when it starts on its own model.
pub(crate) fn pick_label(pick: &Value) -> String {
    let (mut model, mut effort) = (text(pick, "modelLabel"), text(pick, "effortLabel"));
    if model.is_empty() {
        // What an agent wrote down may have no names.
        model = text(pick, "model");
        effort = name_or_id(pick, "effortLabel", "effort");
    }
    match (model.is_empty(), effort.is_empty()) {
        (true, _) => agent_name(name_or_id(pick, "agentLabel", "agent")).to_string(),
        (false, true) => model.to_string(),
        (false, false) => format!("{model} · {effort}"),
    }
}

/// The models of `kind` in a few words, for a line that is there to compare with: its first two and
/// how many more.
pub(crate) fn models_in_short(kind: &Value) -> String {
    let all: Vec<String> = models(kind).iter().map(pick_label).collect();
    let mut short = all.iter().take(2).cloned().collect::<Vec<_>>().join(", ");
    if all.len() > 2 {
        short.push_str(&format!(" +{}", all.len() - 2));
    }
    short
}

/// Whether both start the same models in the same order.
pub(crate) fn same_models(one: &Value, two: &Value) -> bool {
    let (mine, theirs) = (models(one), models(two));
    mine.len() == theirs.len() && mine.iter().zip(&theirs).all(|(a, b)| same_model(a, b))
}

/// What a line says of a model that new threads skip now: a row of `noRoom`
/// (server/src/coordinators/agent_room.rs `models_without_room`), `None` with room.
fn no_room(rows: &Value, pick: &Value) -> Option<SharedString> {
    let row = rows
        .as_array()?
        .iter()
        .find(|row| row["agent"] == pick["agent"] && row["model"] == pick["model"])?;
    if row["signedOut"] == true {
        return Some(ghostex_i18n::tr("Signed out").to_string().into());
    }
    let Ok(until) = DateTime::parse_from_rfc3339(text(row, "until")) else {
        return Some(ghostex_i18n::tr("No room").to_string().into());
    };
    let (until, now) = (until.with_timezone(&Local), Local::now());
    if until <= now {
        // An answer from before its usage was reset.
        return None;
    }
    let days = (until.date_naive() - now.date_naive()).num_days();
    let pattern = match days {
        0 => "{time}",
        1..=6 => "%a, {time}",
        _ => "%b %-d, {time}",
    };
    let time = clock::moment(&until, pattern);
    Some(ghostex_i18n::tr_args("No room until {time}", &[("time", &time)]).into())
}

/// The computers a kind of work can be given to, from the rows with when each may be used.
pub(crate) fn computer_options(computers: &Value) -> Vec<ComputerOption> {
    let rows = computers.as_array().into_iter().flatten();
    rows.filter(|row| !text(row, "serverId").is_empty())
        .map(|row| ComputerOption {
            id: text(row, "serverId").to_string(),
            name: text(row, "name").to_string(),
            icon: Some(crate::app::gx_chat::session_directory::place_icon(text(
                row, "serverId",
            ))),
            this_computer: false,
            unavailable: (row["offline"] == true)
                .then(|| ghostex_i18n::tr("Not connected").to_string()),
        })
        .collect()
}

/// The short lines below a kind's title.
pub(crate) fn kind_notes(kind: &Value, computers: &[ComputerOption]) -> Vec<SharedString> {
    let said = |words: &str| SharedString::from(ghostex_i18n::tr(words).to_string());
    let mut notes = Vec::new();
    if kind["unused"] == true {
        notes.push(said("Not used here"));
        return notes;
    }
    let when = text(kind, "when").trim();
    if !when.is_empty() {
        notes.push(when.to_string().into());
    }
    if kind["otherProvider"] == true {
        notes.push(said("Another provider than the work"));
    }
    if kind["mostLeft"] == true && models(kind).len() > 1 {
        notes.push(said("Most left to use first"));
    }
    let computer = text(kind, "computer");
    if !computer.is_empty() {
        notes.extend(
            computer_choices(computers, computer)
                .into_iter()
                .find(|option| option.id == computer)
                .map(|option| option.name.into()),
        );
    }
    notes
}

/// The choices of a kind's computer: what is no single computer, then the computers. One that is
/// saved and no longer there stays in the list, greyed.
fn computer_choices(computers: &[ComputerOption], saved: &str) -> Vec<ComputerOption> {
    let choice = |id: &str, words: &str| ComputerOption::choice(id, ghostex_i18n::tr(words));
    let mut options = vec![
        choice("", "Default computer"),
        choice("auto", "Any free computer"),
    ];
    if saved == "main" {
        options.push(choice("main", "Main computer"));
    }
    options.extend(computers.iter().cloned());
    if !options.iter().any(|option| option.id == saved) {
        let mut gone = choice(saved, "Another computer");
        gone.unavailable = Some(ghostex_i18n::tr("Not connected").to_string());
        options.push(gone);
    }
    options
}

impl WorkKinds {
    pub(crate) fn new(host: PickerHost, panel: bool, cx: &mut Context<Self>) -> Self {
        Self {
            host,
            panel,
            machine: None,
            look: None,
            fields: FieldStates::default(),
            pickers: HashMap::new(),
            editing: None,
            close_after_pick: false,
            focus: cx.focus_handle(),
        }
    }

    pub(crate) fn show(&mut self, look: WorkKindsLook) {
        self.look = Some(look);
    }

    /// Settings shows another computer's setup (`None` is this one's).
    pub(crate) fn set_machine(&mut self, machine: Option<String>) {
        if self.machine != machine {
            self.machine = machine;
            self.pickers.clear();
            self.close_after_pick = false;
            self.editing = None;
        }
    }

    pub(crate) fn is_editing(&self) -> bool {
        self.editing.is_some()
    }

    /// Whether a kind of work is open, or a model that was picked is still looked up.
    pub(crate) fn is_busy(&self, cx: &App) -> bool {
        let mut pickers = self.pickers.values();
        self.editing.is_some() || pickers.any(|field| field.read(cx).resolving_draft())
    }

    fn row_of(&self, id: &str) -> Option<KindRow> {
        if let Some(new) = self
            .editing
            .as_ref()
            .and_then(|editing| editing.new.as_ref().filter(|_| editing.id == id))
        {
            return Some(KindRow {
                kind: new.clone(),
                only: self.panel,
                ..KindRow::default()
            });
        }
        let look = self.look.as_ref()?;
        look.rows
            .iter()
            .find(|row| text(&row.kind, "id") == id)
            .cloned()
    }

    /// Changes one kind: shown at once, then the owner saves it. One that is being added is only
    /// kept here until its dialog closes.
    fn change(
        &mut self,
        id: &str,
        work: Option<Value>,
        change: impl FnOnce(&mut Value),
        cx: &mut Context<Self>,
    ) {
        if let Some(new) = self
            .editing
            .as_mut()
            .filter(|editing| editing.id == id)
            .and_then(|editing| editing.new.as_mut())
        {
            change(new);
            cx.notify();
            return;
        }
        let Some(row) = self
            .look
            .as_mut()
            .and_then(|look| look.rows.iter_mut().find(|row| text(&row.kind, "id") == id))
        else {
            return;
        };
        let before = row.kind.clone();
        change(&mut row.kind);
        if row.kind != before {
            let kind = row.kind.clone();
            cx.emit(WorkKindsEvent::Put { kind, work });
        }
        cx.notify();
    }

    fn put_model(&mut self, id: &str, at: usize, pick: Value, cx: &mut Context<Self>) {
        let listed = self.row_of(id).map(|row| models(&row.kind));
        let twice = listed.into_iter().flatten().enumerate();
        if twice
            .filter(|(other, _)| *other != at)
            .any(|(_, other)| same_model(&other, &pick))
        {
            let words = ghostex_i18n::tr_args(
                "{model} is already in this list.",
                &[("model", &pick_label(&pick))],
            );
            cx.emit(WorkKindsEvent::Failed(words));
            return;
        }
        self.change(
            id,
            None,
            |kind| {
                let mut list = models(kind);
                match list.get_mut(at) {
                    Some(model) => *model = pick,
                    None => list.push(pick),
                }
                kind["models"] = json!(list);
            },
            cx,
        );
    }

    fn remove_model(&mut self, id: &str, at: usize, cx: &mut Context<Self>) {
        self.change(
            id,
            Some(json!({ "kind": word(id), "at": at, "remove": true })),
            |kind| {
                let mut list = models(kind);
                if at < list.len() && list.len() > 1 {
                    list.remove(at);
                }
                kind["models"] = json!(list);
            },
            cx,
        );
    }

    fn move_model(&mut self, id: &str, from: usize, to: usize, cx: &mut Context<Self>) {
        self.change(
            id,
            Some(json!({ "kind": word(id), "at": from, "moveTo": to })),
            |kind| kind["models"] = json!(move_index(&models(kind), from, to)),
            cx,
        );
    }

    fn set(&mut self, id: &str, key: &'static str, value: Value, cx: &mut Context<Self>) {
        self.change(id, None, |kind| kind[key] = value, cx);
    }

    fn element_id(&self, id: &str) -> String {
        // Another computer's rows carry another id, so this computer's "From <main>" line
        // (fields/primary_line.rs) stays off them, as off a Control panel's.
        if self.panel {
            format!("coordinator-panel-work-{}", word(id))
        } else if self.machine.is_some() {
            format!("coordinatorWork-{}-remote", word(id))
        } else {
            format!("coordinatorWork-{}", word(id))
        }
    }

    fn picker(&mut self, key: &PickerKey, cx: &mut Context<Self>) -> Entity<ModelPickerField> {
        if let Some(picker) = self.pickers.get(key) {
            return picker.clone();
        }
        let (dialog, id, at) = key.clone();
        let element = format!(
            "{}{}-{at}",
            self.element_id(&id),
            if dialog { "-dialog" } else { "" }
        );
        let host = self.host.clone();
        let field = cx.new(|_| {
            let field = ModelPickerField::on(
                host,
                ModelPickerConfig {
                    id: element.into(),
                    endpoint: ENDPOINT,
                    menu_op: "menu",
                    pick_op: "pick",
                    extra: None,
                },
            );
            if dialog { field.in_dialog() } else { field }
        });
        let machine = self.machine.clone();
        field.update(cx, |field, _| field.set_machine(machine));
        cx.subscribe(
            &field,
            move |this: &mut Self, _, event: &ModelPickerEvent, cx| match event {
                ModelPickerEvent::Picked(answer) if answer["page"].is_object() => {
                    cx.emit(WorkKindsEvent::Page(answer["page"].clone()));
                }
                ModelPickerEvent::Picked(answer) if answer["pick"].is_object() => {
                    let Some(row) = this.row_of(&id) else { return };
                    let list = models(&row.kind);
                    let slot = match answer.get("draftFrom") {
                        Some(old) if old.is_object() => {
                            list.iter().position(|pick| same_model(old, pick))
                        }
                        Some(_) => Some(list.len()),
                        None => Some(at),
                    };
                    if let Some(slot) = slot {
                        this.put_model(&id, slot, answer["pick"].clone(), cx);
                    }
                    if this.close_after_pick {
                        this.close(cx);
                    }
                }
                ModelPickerEvent::Picked(_) => {}
                ModelPickerEvent::Failed(error) => {
                    this.close_after_pick = false;
                    cx.emit(WorkKindsEvent::Failed(error.clone()));
                }
                ModelPickerEvent::Action(_) => this.remove_model(&id, at, cx),
            },
        )
        .detach();
        // The row shows the line of a model to come only while its picker is open.
        cx.observe(&field, |_, _, cx| cx.notify()).detach();
        self.pickers.insert(key.clone(), field.clone());
        field
    }

    /// What a picker sends with every call.
    fn params(id: &str, at: usize, pick: Option<&Value>) -> Value {
        json!({ "kind": word(id), "at": at, "draft": true, "from": pick })
    }

    /// "Add model" at the right of a title.
    fn add_model(
        &mut self,
        p: &SettingsPalette,
        dialog: bool,
        id: &str,
        count: usize,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if count >= MODELS_MAX || !self.look.as_ref().is_some_and(|look| look.lists) {
            return None;
        }
        let key = (dialog, id.to_string(), count);
        let adds = self.is_open(&key, cx);
        Some(settings_button_sized(
            p,
            SharedString::from(format!(
                "{}{}-add",
                self.element_id(id),
                if dialog { "-dialog" } else { "" }
            )),
            "Add model",
            Some(icon::PLUS),
            ButtonVariant::Ghost,
            ButtonSize::Sm,
            adds,
            None,
            move |this: &mut Self, window, cx| {
                let params = Self::params(&key.1, key.2, None);
                let picker = this.picker(&key, cx);
                picker.update(cx, |picker, cx| picker.open_now(params, window, cx));
                cx.notify();
            },
            cx,
        ))
    }

    fn is_open(&self, key: &PickerKey, cx: &Context<Self>) -> bool {
        self.pickers
            .get(key)
            .is_some_and(|picker| picker.read(cx).is_open())
    }

    /// The models of a kind as the lines of one list, each a button that opens its picker; with
    /// the line of one that is being added.
    fn models_list(
        &mut self,
        p: &SettingsPalette,
        dialog: bool,
        kind: &Value,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = text(kind, "id").to_string();
        let models = models(kind);
        let count = models.len();
        let several = count > 1;
        // Where the one with the most left goes first, the order says nothing.
        let grips = several && kind["mostLeft"] != true;
        let adds = self.is_open(&(dialog, id.clone(), count), cx);
        let list = format!(
            "{}{}-models",
            self.element_id(&id),
            if dialog { "-dialog" } else { "" }
        );
        let lines = count + usize::from(adds);
        let order = reorder_order(self, &list, count, cx);
        // A list with grips reaches into the row's side padding, where they stand.
        let mut stack = v_flex()
            .flex_1()
            .min_w_0()
            .when(grips, |stack| stack.ml(px(-GRIP_WIDTH)));
        for (slot, at) in order.into_iter().chain(adds.then_some(count)).enumerate() {
            let pick = models.get(at);
            let lifted = reorder_is_dragging(self, &list, at);
            let (first, last) = (slot == 0 || lifted, slot + 1 == lines || lifted);
            let group = SharedString::from(format!("{list}-line-{at}"));
            let line = PickerLine {
                group: group.clone(),
                no_room: None,
                removes: several && pick.is_some(),
                first,
                last,
            };
            let button = self.model_line(p, dialog, &id, at, pick, line, cx);
            let body = div()
                .flex_1()
                .min_w_0()
                .border_x_1()
                .border_b_1()
                .when(first, |body| {
                    body.border_t_1().rounded_t(px(MODAL_RADIUS_CONTROL))
                })
                .when(last, |body| body.rounded_b(px(MODAL_RADIUS_CONTROL)))
                .border_color(hsla(p.hairline))
                // Over the others while it is dragged, so they don't show through.
                .when(lifted, |body| body.bg(hsla(p.popup_background)).shadow_lg())
                .child(button);
            let Some(pick) = pick.filter(|_| grips) else {
                stack = stack.child(
                    h_flex()
                        .group(group)
                        .w_full()
                        .when(grips, |line| line.pl(px(GRIP_WIDTH)))
                        .child(body),
                );
                continue;
            };
            let hover = p.raised_hover;
            let grip = div()
                .w(px(GRIP_WIDTH))
                .h(px(24.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(MODAL_RADIUS_CONTROL))
                .cursor_grab()
                .opacity(if lifted { 1.0 } else { 0.0 })
                .group_hover(group.clone(), |this| this.opacity(1.0))
                .hover(move |this| this.bg(hsla(hover)))
                .child(settings_icon(icon::GRIP_VERTICAL, 14.0, p.muted));
            let row = h_flex()
                .group(group)
                .w_full()
                .items_center()
                .child(reorder_handle(
                    p,
                    &list,
                    at,
                    pick_label(pick),
                    grip.into_any_element(),
                ))
                .child(body);
            let id = id.clone();
            stack = stack.child(reorder_row(
                self,
                &list,
                at,
                slot,
                row.into_any_element(),
                move |this: &mut Self, from, to, _window, cx| this.move_model(&id, from, to, cx),
                cx,
            ));
        }
        stack.into_any_element()
    }

    /// The picker at place `at` as a line of the list, showing `pick`, or asking for one that is
    /// added.
    #[allow(clippy::too_many_arguments)]
    fn model_line(
        &mut self,
        p: &SettingsPalette,
        dialog: bool,
        id: &str,
        at: usize,
        pick: Option<&Value>,
        mut line: PickerLine,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let logo = pick.and_then(|pick| {
            let agents = self.look.iter().flat_map(|look| &look.agents);
            agents
                .filter(|agent| text(agent, "agentId") == text(pick, "agent"))
                .map(|agent| text(agent, "icon").to_string())
                .find(|icon| !icon.is_empty())
                .or_else(|| Some(text(pick, "agent").to_string()).filter(|id| !id.is_empty()))
        });
        let label = pick.map_or_else(
            || ghostex_i18n::tr("Choose a model").to_string(),
            pick_label,
        );
        line.no_room = pick
            .zip(self.look.as_ref())
            .and_then(|(pick, look)| no_room(&look.no_room, pick));
        let params = Self::params(id, at, pick);
        let field = self.picker(&(dialog, id.to_string(), at), cx);
        field.update(cx, |field, _| {
            field.sync(p, label, logo, params, false);
            field.set_actions(if line.removes {
                vec![REMOVE]
            } else {
                Vec::new()
            });
            field.set_line(line);
        });
        field.into_any_element()
    }

    fn notes(&self, kind: &Value) -> Vec<SharedString> {
        let computers = self.look.as_ref().map(|look| look.computers.as_slice());
        kind_notes(kind, computers.unwrap_or_default())
    }

    fn here(&self, row: &KindRow, cx: &mut Context<Self>) -> Option<Here> {
        if !self.panel {
            return None;
        }
        if row.only {
            return Some(Here::Only);
        }
        let id = text(&row.kind, "id").to_string();
        row.changed.then(|| {
            let back = bind_press(cx, move |this: &mut Self, _, cx| {
                if let Some(editing) = this.editing.as_mut() {
                    editing.when = None;
                }
                cx.emit(WorkKindsEvent::UseSettings(id.clone()));
                cx.notify();
            });
            Here::Changed(back, row.settings.clone())
        })
    }

    /// One row per kind, for the owner's section. `shown` leaves out those its search hides.
    pub(crate) fn rows(
        &mut self,
        shown: impl Fn(&str) -> bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(look) = self.look.clone() else {
            return Vec::new();
        };
        look.rows
            .iter()
            .filter(|row| shown(word(text(&row.kind, "id"))))
            .map(|row| self.row(&look, row, cx))
            .collect()
    }

    fn row(&mut self, look: &WorkKindsLook, row: &KindRow, cx: &mut Context<Self>) -> AnyElement {
        let p = &look.palette;
        let kind = &row.kind;
        let id = text(kind, "id").to_string();
        let unused = kind["unused"] == true;
        let mut spec = match fixed(&id) {
            Some((_, _, title)) => RowSpec::new(*title),
            None => RowSpec::named(text(kind, "name").to_string()),
        }
        .coming(look.coming)
        .wide()
        .notes(self.notes(kind))
        .here(self.here(row, cx))
        .quiet(unused)
        .held(Off::from(unused));
        if look.own_kinds && !look.coming {
            let id = id.clone();
            spec = spec.opens(bind_press(cx, move |this: &mut Self, window, cx| {
                this.open(&id, window, cx)
            }));
        }
        let add = self.add_model(p, false, &id, models(kind).len(), cx);
        let list = self.models_list(p, false, kind, cx);
        setting_row_with_aside(p, self.element_id(&id), spec, None, add, list, cx)
    }

    fn open(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.editing = Some(Editing {
            id: id.to_string(),
            new: None,
            name: None,
            when: None,
        });
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// Keep an unsaved Settings addition editable if the server refused it.
    pub(crate) fn restore_add(&mut self, mut kind: Value, cx: &mut Context<Self>) {
        if self.editing.is_some() {
            return;
        }
        let id = format!("kind-{}", &uuid::Uuid::new_v4().simple().to_string()[..12]);
        kind["id"] = json!(id);
        self.editing = Some(Editing {
            id,
            new: Some(kind),
            name: None,
            when: None,
        });
        cx.notify();
    }

    /// "Add kind of work": opens the dialog of a new one, which is saved once it has a name.
    pub(crate) fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(look) = self.look.as_ref().filter(|look| look.own_kinds) else {
            return;
        };
        let first = look
            .rows
            .iter()
            .find(|row| text(&row.kind, "id") == "hard")
            .and_then(|row| models(&row.kind).into_iter().next());
        let id = format!("kind-{}", &uuid::Uuid::new_v4().simple().to_string()[..12]);
        let mut kind = json!({
            "id": id,
            "name": "",
            "when": "",
            "models": first.into_iter().collect::<Vec<_>>(),
            "otherProvider": false,
            "mostLeft": false,
            "computer": "",
        });
        if self.panel {
            kind["only"] = json!(true);
        }
        self.editing = Some(Editing {
            id: id.clone(),
            new: Some(kind),
            name: None,
            when: None,
        });
        let name = self.typed(&id, "name", window, cx);
        let focus = name.read(cx).focus_handle(cx);
        focus.focus(window, cx);
        cx.notify();
    }

    /// The text field of an own kind's name or when.
    fn typed(
        &mut self,
        id: &str,
        key: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<gpui_component::input::InputState> {
        let saved = self
            .row_of(id)
            .map(|row| text(&row.kind, key).to_string())
            .unwrap_or_default();
        let editing = self.editing.as_ref().filter(|editing| editing.id == id);
        let value = editing
            .and_then(|editing| match key {
                "name" => editing.name.clone(),
                _ => editing.when.clone(),
            })
            .unwrap_or(saved);
        let field = SharedString::from(format!("{}-{key}", self.element_id(id)));
        let of = id.to_string();
        FieldStates::text_state(
            self,
            &field,
            &value,
            Some(match key {
                "name" => "Name",
                _ => "What the work is about",
            }),
            move |this: &mut Self, typed, _window, cx| {
                let Some(editing) = this.editing.as_mut().filter(|editing| editing.id == of) else {
                    return;
                };
                match key {
                    "name" => editing.name = Some(typed),
                    _ => editing.when = Some(typed),
                }
                // Both owners save at once, so only what is done typing.
                cx.notify();
            },
            window,
            cx,
        )
    }

    /// Puts what was typed into the kind. An emptied name stays what it was.
    fn keep_typed(&mut self, cx: &mut Context<Self>) {
        let Some(editing) = self.editing.as_mut() else {
            return;
        };
        let id = editing.id.clone();
        let name = editing.name.take().map(|name| name.trim().to_string());
        let when = editing.when.take().map(|when| when.trim().to_string());
        let name = name.filter(|name| !name.is_empty() || editing.new.is_some());
        if name.is_none() && when.is_none() {
            return;
        }
        self.change(
            &id,
            None,
            |kind| {
                if let Some(name) = name {
                    kind["name"] = json!(name);
                }
                if let Some(when) = when {
                    kind["when"] = json!(when);
                }
            },
            cx,
        );
    }

    /// Done, Escape, the X or a press beside the dialog: saves what was typed, and the new kind
    /// when it has a name.
    pub(crate) fn close(&mut self, cx: &mut Context<Self>) {
        self.close_after_pick = self.editing.as_ref().is_some_and(|editing| {
            self.pickers
                .iter()
                .any(|((_, id, _), field)| id == &editing.id && field.read(cx).resolving_draft())
        });
        if self.close_after_pick {
            return;
        }
        self.keep_typed(cx);
        self.fields.close_select();
        let new = self.editing.take().and_then(|editing| editing.new);
        if let Some(mut kind) = new.filter(|kind| !text(kind, "name").is_empty()) {
            if !self.panel
                && let Some(kind) = kind.as_object_mut()
            {
                // Settings gives it its own.
                kind.remove("id");
            }
            cx.emit(WorkKindsEvent::Put { kind, work: None });
        }
        cx.notify();
    }

    /// The open kind's dialog, over the whole window.
    pub(crate) fn dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let id = self.editing.as_ref()?.id.clone();
        let look = self.look.clone()?;
        let Some(row) = self.row_of(&id) else {
            // Removed meanwhile, here or on another computer.
            self.editing = None;
            return None;
        };
        let p = &look.palette;
        let kind = &row.kind;
        let own = fixed(&id).is_none();
        let adding = self
            .editing
            .as_ref()
            .is_some_and(|editing| editing.new.is_some());
        // Of a kind from Settings a Control panel changes everything but the name.
        let shared = self.panel && !row.only;
        let element = format!("{}-dialog", self.element_id(&id));
        let part = |name: &str| SharedString::from(format!("{element}-{name}"));
        let mut rows = Vec::new();
        if shared {
            rows.push(self.switch(
                p,
                part("used"),
                RowSpec::new("Use in this coordinator"),
                kind["unused"] != true,
                &id,
                |kind, on| kind["unused"] = json!(!on),
                cx,
            ));
        }
        if !shared || kind["unused"] != true {
            if own && !shared {
                let name = self.typed(&id, "name", window, cx);
                rows.push(editor_row(
                    p,
                    part("name"),
                    RowSpec::new("Name"),
                    settings_text_input(p, &name, Some(FIELD_WIDTH), false, window, cx),
                ));
            }
            if own {
                let when = self.typed(&id, "when", window, cx);
                rows.push(editor_row(
                    p,
                    part("when"),
                    RowSpec::new("When"),
                    settings_text_input(p, &when, Some(FIELD_WIDTH), false, window, cx),
                ));
            }
            let several = models(kind).len() > 1;
            let add = self.add_model(p, true, &id, models(kind).len(), cx);
            let list = self.models_list(p, true, kind, cx);
            rows.push(setting_row_with_aside(
                p,
                part("models"),
                RowSpec::new("Models").wide(),
                None,
                add,
                list,
                cx,
            ));
            if own {
                rows.push(
                    self.switch(
                        p,
                        part("other-provider"),
                        RowSpec::new("Another provider than the work")
                            .hint("Skips models of the provider that did the work."),
                        kind["otherProvider"] == true,
                        &id,
                        |kind, on| kind["otherProvider"] = json!(on),
                        cx,
                    ),
                );
            }
            if several {
                let option = |label: &str, value: &str| SettingOption {
                    label: label.to_string(),
                    value: value.to_string(),
                };
                let of = id.clone();
                let starts = settings_segmented(
                    p,
                    &part("starts"),
                    &[
                        option("First with room", FIRST),
                        option("Most left to use", MOST_LEFT),
                    ],
                    Some(if kind["mostLeft"] == true {
                        MOST_LEFT
                    } else {
                        FIRST
                    }),
                    move |this: &mut Self, next, _, cx| {
                        this.set(&of, "mostLeft", json!(next == MOST_LEFT), cx)
                    },
                    cx,
                );
                rows.push(editor_row(
                    p,
                    part("start"),
                    RowSpec::new("Start with"),
                    starts,
                ));
            }
            let computer = text(kind, "computer").to_string();
            if look.computers.len() > 1 || !computer.is_empty() {
                let of = id.clone();
                let pick = computer_dropdown(
                    p,
                    part("computer-pick"),
                    computer_choices(&look.computers, &computer),
                    &computer,
                    ComputerDropdownLook::default(),
                    move |this: &mut Self, computer, _, cx| {
                        this.set(&of, "computer", json!(computer), cx)
                    },
                    window,
                    cx,
                );
                rows.push(editor_row(
                    p,
                    part("computer"),
                    RowSpec::new("Computer"),
                    pick,
                ));
            }
        }
        let body = settings_section(p, "", None, None, rows)?.into_any_element();

        let remove = (own && !shared && !adding).then(|| {
            settings_button(
                p,
                part("remove"),
                "Remove",
                Some(icon::TRASH),
                ButtonVariant::Ghost,
                false,
                None,
                move |this: &mut Self, _, cx| {
                    this.editing = None;
                    cx.emit(WorkKindsEvent::Remove(id.clone()));
                    cx.notify();
                },
                cx,
            )
        });
        let named = self.editing.as_ref().is_some_and(|editing| {
            let typed = editing.name.as_deref().unwrap_or(text(kind, "name"));
            !adding || !typed.trim().is_empty()
        });
        let done = settings_button(
            p,
            part("done"),
            "Done",
            None,
            ButtonVariant::Primary,
            !named,
            Some("Enter a name first.".into()),
            |this: &mut Self, _, cx| this.close(cx),
            cx,
        );
        let footer = h_flex()
            .w_full()
            .items_center()
            .children(remove)
            .child(div().flex_1())
            .child(done);
        let title = match fixed(text(kind, "id")) {
            Some((_, _, title)) => tr_text(*title),
            None if text(kind, "name").is_empty() => tr_text("New kind of work"),
            None => SharedString::from(text(kind, "name").to_string()),
        };
        let here = self
            .here(&row, cx)
            .filter(|_| !adding)
            .map(|here| here_line(p, &part("here"), here).into_any_element());
        let focus = self.focus.clone();
        Some(settings_dialog_sheet(
            p,
            element,
            &focus,
            title,
            here,
            DIALOG_WIDTH,
            Some(f32::from(window.viewport_size().height) - 48.0),
            16.0,
            12.0,
            true,
            vec![body],
            Some(footer.into_any_element()),
            |this: &mut Self, _, cx| this.close(cx),
            window,
            cx,
        ))
    }

    #[allow(clippy::too_many_arguments)]
    fn switch(
        &mut self,
        p: &SettingsPalette,
        element: SharedString,
        spec: RowSpec,
        on: bool,
        id: &str,
        change: impl Fn(&mut Value, bool) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let of = id.to_string();
        let control = switch_control(
            p,
            SharedString::from(format!("{element}-switch")),
            spec.label.clone(),
            on,
            false,
            None,
            move |this: &mut Self, next, _window, cx| {
                this.change(&of, None, |kind| change(kind, next), cx)
            },
            cx,
        );
        editor_switch_row(p, element, spec, control)
    }
}

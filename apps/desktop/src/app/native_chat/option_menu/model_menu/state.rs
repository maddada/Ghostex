use super::super::super::{mode_section::mode_row_view, state::NativeChatView};
use super::super::window::{ChatOptionMenu, ChatOptionMenuPanel};
use super::bottom_line::{LINE_HEIGHT, on_the_line};
use super::style::{
    BAR_HEIGHT, BUTTON_GAP, CARD_WIDTH, ERROR_HEIGHT, LIST_HEIGHT, MODE_NOTE_HEIGHT, SEARCH_HEIGHT,
    TRAIT_ROW_HEIGHT, button_lines,
};
use crate::app::window::native_modal_kit::EffortDrag;
use gpui::{
    AppContext as _, Bounds, Context, Entity, Focusable as _, Pixels, ScrollStrategy, Subscription,
    UniformListScrollHandle, Window,
};
use gpui_component::input::{InputEvent, InputState};
use serde_json::{Value, json};

/// Where the picker's keyboard and pointer are.
#[derive(Debug, Default)]
pub(super) struct ListCursor {
    /// Model rows first, then the Legacy models row, the Mode button and the footer buttons, as one cursor the arrows walk straight through.
    pub(super) active: usize,
    /// The user put the cursor on `active` with the arrow keys, Option+1 to Option+9 or by typing in the search field.
    ///
    /// CDXC:SessionChat 2026-12-25 DECISION:
    /// User: "this session switched the model to haiku 5.5 out of no where when i came back to it today (I didn't do this) ... this is a huge deal". Pointing at a row used to move this cursor and Enter picked it, so an Enter meant for the message changed a coordinator's model for 14 hours. The pointer now only shades a row, and Enter acts only on a stop reached by keys; before that it closes the list and changes nothing. Supersedes hover moving the keyboard cursor.
    pub(super) reached: bool,
    /// Left or Right moved the chat's own level while its model isn't drawn (`ownHidden`): no row is reached, and Enter sends that level.
    pub(super) own_level: bool,
    /// The model row under the pointer, which only the degraded note follows.
    pub(super) pointed: Option<usize>,
}

impl ListCursor {
    /// The pointer is over a model row: only the note about the model follows.
    pub(super) fn point_at(&mut self, row: usize) {
        self.pointed = Some(row);
    }

    /// The keys moved something here, so typed letters are for this card, not the message.
    pub(super) fn keys_used(&self) -> bool {
        self.reached || self.own_level
    }

    /// The stop Enter acts on: none until a key reached one (`reached`).
    pub(super) fn enter_stop(&self) -> Option<usize> {
        self.reached.then_some(self.active)
    }
}

/// CDXC:SessionChat 2026-09-21 SEE-ALSO:
/// What the picker shows (tabs, row order, search ranking, favorites, the footer rows and the pill's label) is decided in the core (packages/gx-chat-core/src/menus/picker/model_menu.rs) and projected as the snapshot's `modelMenu`; the core answers `modelMenuView`, `modelMenuPick`, `modelMenuTrait` and `modelMenuFavorite`. This side owns only the cursor and the open side list.
pub(in crate::app::native_chat::option_menu) struct ModelMenuState {
    /// The snapshot's `modelMenu` this panel last drew, with the chat's `mode` in it (`menu_view`).
    pub(super) view: Value,
    pub(super) cursor: ListCursor,
    pub(super) flyout: Option<usize>,
    /// Actual button positions after the model list shrinks or scrolls.
    pub(super) button_tops: std::rc::Rc<std::cell::RefCell<Vec<Pixels>>>,
    /// The Mode row's, likewise.
    pub(super) mode_top: std::rc::Rc<std::cell::Cell<Pixels>>,
    pub(super) scroll: UniformListScrollHandle,
    /// The tab row, which scrolls sideways when the agents do not fit.
    pub(super) tab_scroll: gpui::ScrollHandle,
    /// The open tab (its place and id) the row last scrolled into view, so a new one, or one a
    /// reorder moved, is brought into view once.
    pub(super) tab_in_view: Option<String>,
    /// The model row the cursor last rested on, which the slider follows while the cursor is on the footer.
    pub(super) last_row: Option<String>,
    /// When Left or Right last hit an end, which plays the slider's shake.
    pub(super) shake_at: Option<web_time::Instant>,
    pub(super) effort_drag: Entity<EffortDrag>,
    /// The search field a list longer than six models shows (`searchEnabled`); its text is the
    /// core's `modelMenuView` query.
    pub(super) search: Entity<InputState>,
    _search_subscription: Subscription,
}

/// The core's `modelMenu` with the chat's mode (`mode_section::mode_row_view`) under `mode`, so the
/// open pop-up follows a mode the agent changes itself.
fn menu_view(snapshot: &Value) -> Value {
    let mut view = snapshot["modelMenu"].clone();
    if view.is_object() {
        view["mode"] = mode_row_view(snapshot);
        split_effort(&mut view);
    }
    view
}

/// Takes Reasoning out of the footer's settings and into `effort`, which the slider draws, and puts
/// the buttons that share its line first, so Left and Right walk the buttons as they are drawn.
fn split_effort(view: &mut Value) {
    let Some(traits) = view["traits"].as_array_mut() else {
        return;
    };
    let effort = traits
        .iter()
        .position(|setting| setting["id"] == "effort")
        .map(|index| traits.remove(index));
    traits.sort_by_key(|setting| !on_the_line(setting));
    view["effort"] = effort.unwrap_or(Value::Null);
}

fn live_view(menu: &Entity<ChatOptionMenu>, cx: &gpui::App) -> Value {
    menu.read(cx)
        .chat
        .upgrade()
        .map(|chat| menu_view(&chat.read(cx).snapshot))
        .unwrap_or(Value::Null)
}

/// The parts of the view that change the card's height, carried on the panel's row so the window
/// is measured before it exists and re-placed when they change.
fn shape(view: &Value) -> Value {
    json!({
        "lines": button_lines(
            view["traits"]
                .as_array()
                .map_or(0, |traits| traits.iter().filter(|setting| !on_the_line(setting)).count()),
        )
        .0,
        "error": view["error"].is_string(),
        "search": view["searchEnabled"] == true,
        "note": view["mode"]["note"].is_string(),
    })
}

/// Where the footer buttons start in the cursor's one run of positions (models, the Legacy models
/// row when the tab has one, Mode when the agent has modes, then the buttons).
pub(super) fn footer_start(view: &Value) -> usize {
    view["rows"].as_array().map_or(0, Vec::len)
        + usize::from(view["legacy"].is_object())
        + usize::from(view["mode"].is_object())
}

/// The cursor position of the Mode button, the last one before the other buttons.
fn mode_stop(view: &Value) -> Option<usize> {
    view["mode"].is_object().then(|| footer_start(view) - 1)
}

/// The first button of the bottom line: Mode where the agent has modes, else the first setting.
fn line_start(view: &Value) -> usize {
    mode_stop(view).unwrap_or_else(|| footer_start(view))
}

/// Where the open Legacy models list starts in `rows` (the core marks its models `legacy`), which
/// is where the list draws the Legacy models row, its models following under it. `None` while the
/// tab has no fold or it is shut, when that row is pinned under the list instead.
pub(super) fn fold_split(view: &Value) -> Option<usize> {
    if view["legacy"]["open"] != true {
        return None;
    }
    let rows = view["rows"].as_array().map_or(&[][..], Vec::as_slice);
    Some(
        rows.iter()
            .position(|row| row["legacy"] == true)
            .unwrap_or(rows.len()),
    )
}

/// The scrolling list's item that draws cursor position `stop`: a model, or the open Legacy models
/// row (the item before its first model, its models one item further down). `None` for the shut
/// Legacy models row and the footer buttons, which the list does not draw.
pub(super) fn list_item(view: &Value, stop: usize) -> Option<usize> {
    let rows = view["rows"].as_array().map_or(0, Vec::len);
    match fold_split(view) {
        Some(split) if stop < rows => Some(if stop < split { stop } else { stop + 1 }),
        Some(split) if stop == rows => Some(split),
        None if stop < rows => Some(stop),
        _ => None,
    }
}

/// The cursor positions above the footer in the order they are drawn: the current models, the
/// Legacy models row (cursor position `rows.len()`), its models once it is open. Up and Down walk
/// this order, so the keyboard follows what is on screen; the line under them is `line_start`.
pub(super) fn drawn_stops(view: &Value) -> Vec<usize> {
    let rows = view["rows"].as_array().map_or(0, Vec::len);
    let split = fold_split(view).unwrap_or(rows);
    let mut stops: Vec<usize> = (0..split).collect();
    if view["legacy"].is_object() {
        stops.push(rows);
    }
    stops.extend(split..rows);
    stops
}

fn selected_row(view: &Value) -> usize {
    view["rows"]
        .as_array()
        .and_then(|rows| rows.iter().position(|row| row["selected"] == true))
        .unwrap_or(0)
}

/// The cursor position a reopened card takes over from the one it replaces (`cursor` on its row).
fn kept_stop(view: &Value, cursor: &Value) -> Option<usize> {
    if cursor["mode"] == true {
        return mode_stop(view);
    }
    let rows = view["rows"].as_array().map_or(0, Vec::len);
    if cursor["fold"] == true {
        return view["legacy"].is_object().then_some(rows);
    }
    if let Some(button) = cursor["button"].as_u64() {
        let button = button as usize;
        let buttons = view["traits"].as_array().map_or(0, Vec::len);
        return (button < buttons).then(|| footer_start(view) + button);
    }
    let key = cursor["row"].as_str()?;
    view["rows"]
        .as_array()?
        .iter()
        .position(|row| row["key"].as_str() == Some(key))
}

/// The card's height without the 14px of padding and border `open_panel_at` adds for a row menu.
pub(in crate::app::native_chat::option_menu) fn menu_height(marker: &Value) -> f32 {
    let lines = marker["lines"].as_u64().unwrap_or(0) as f32;
    let tray = if lines > 0.0 {
        lines * (TRAIT_ROW_HEIGHT + BUTTON_GAP)
    } else {
        0.0
    };
    let error = if marker["error"] == true {
        ERROR_HEIGHT
    } else {
        0.0
    };
    let search = if marker["search"] == true {
        SEARCH_HEIGHT
    } else {
        0.0
    };
    let note = if marker["note"] == true {
        MODE_NOTE_HEIGHT
    } else {
        0.0
    };
    2.0 + BAR_HEIGHT + search + error + LIST_HEIGHT + LINE_HEIGHT + note + tray - 14.0
}

impl ModelMenuState {
    pub(in crate::app::native_chat::option_menu) fn new(
        rows: &[Value],
        menu: &Entity<ChatOptionMenu>,
        window: &mut Window,
        cx: &mut Context<ChatOptionMenuPanel>,
    ) -> Option<Self> {
        rows.first()?.get("modelMenu")?.as_object()?;
        let view = live_view(menu, cx);
        // Key presses reach the card only through the window's native keyboard owner, which a GPUI focus handle alone does not claim (native_chat/focus.rs).
        crate::app::native_chat::focus::reclaim_keyboard_focus(window);
        // A card re-placed while a filter is typed keeps it.
        let query = view["query"].as_str().unwrap_or_default().to_owned();
        let filtered = !query.is_empty();
        let placeholder = view["placeholder"].as_str().unwrap_or_default().to_owned();
        let search = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(placeholder)
                .default_value(query)
        });
        let search_subscription = cx.subscribe_in(
            &search,
            window,
            |panel: &mut ChatOptionMenuPanel, input, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    let query = input.read(cx).value().to_string();
                    if let Some(state) = panel.model_menu.as_mut() {
                        state.cursor.active = 0;
                        state.cursor.reached = !query.is_empty();
                        state.cursor.pointed = None;
                        state.scroll.scroll_to_item(0, ScrollStrategy::Top);
                    }
                    panel.model_menu_send(json!({"type":"modelMenuView","query":query}), cx);
                }
            },
        );
        if view["searchEnabled"] == true {
            search.read(cx).focus_handle(cx).focus(window, cx);
        }
        let cursor = &rows[0]["modelMenu"]["cursor"];
        let kept = kept_stop(&view, cursor);
        let state = Self {
            cursor: ListCursor {
                active: kept.unwrap_or_else(|| selected_row(&view)),
                reached: filtered || (kept.is_some() && cursor["reached"] == true),
                own_level: cursor["ownLevel"] == true,
                pointed: None,
            },
            view,
            flyout: None,
            button_tops: Default::default(),
            mode_top: Default::default(),
            scroll: UniformListScrollHandle::new(),
            tab_scroll: gpui::ScrollHandle::new(),
            tab_in_view: None,
            last_row: cursor["lastRow"].as_str().map(str::to_owned),
            shake_at: None,
            effort_drag: EffortDrag::new(cx),
            search,
            _search_subscription: search_subscription,
        };
        if let Some(stop) = kept {
            state.scroll_to_stop(stop, ScrollStrategy::Nearest);
        }
        Some(state)
    }

    pub(super) fn rows(&self) -> &[Value] {
        self.view["rows"].as_array().map_or(&[], Vec::as_slice)
    }

    pub(super) fn traits(&self) -> &[Value] {
        self.view["traits"].as_array().map_or(&[], Vec::as_slice)
    }

    /// Whether the open tab folds older models under a Legacy models row, which the cursor visits
    /// as one stop between the current models and the legacy ones (or the footer while it is shut).
    pub(super) fn has_fold(&self) -> bool {
        self.view["legacy"].is_object()
    }

    pub(super) fn fold_open(&self) -> bool {
        self.view["legacy"]["open"] == true
    }

    /// The cursor position of the Legacy models row, when the tab has one.
    pub(super) fn fold_stop(&self) -> Option<usize> {
        self.has_fold().then(|| self.rows().len())
    }

    /// The cursor position of the Mode button, when the agent has modes.
    pub(super) fn mode_stop(&self) -> Option<usize> {
        mode_stop(&self.view)
    }

    /// The cursor position of the bottom line's first button; Left and Right walk on from it.
    pub(super) fn line_start(&self) -> usize {
        line_start(&self.view)
    }

    /// The cursor position of the first footer button: the models, the fold's one stop, Mode's.
    pub(super) fn footer_start(&self) -> usize {
        footer_start(&self.view)
    }

    /// Where the open Legacy models list starts in `rows`; see [`fold_split`].
    pub(super) fn fold_split(&self) -> Option<usize> {
        fold_split(&self.view)
    }

    /// The scrolling list's item that draws cursor position `stop`; see [`list_item`].
    pub(super) fn list_item(&self, stop: usize) -> Option<usize> {
        list_item(&self.view, stop)
    }

    /// Scrolls the list so cursor position `stop` shows, when the list draws it.
    pub(super) fn scroll_to_stop(&self, stop: usize, strategy: ScrollStrategy) {
        if let Some(item) = self.list_item(stop) {
            self.scroll.scroll_to_item(item, strategy);
        }
    }

    /// The cursor positions above the footer in drawn order; see [`drawn_stops`].
    pub(super) fn drawn_stops(&self) -> Vec<usize> {
        drawn_stops(&self.view)
    }

    /// The stop drawn as the keyboard's, the one Enter acts on.
    pub(super) fn shown_stop(&self) -> usize {
        self.cursor.enter_stop().unwrap_or(usize::MAX)
    }

    /// Whether the rows shown answer what the search field holds now. Rows arrive a moment after a
    /// key, and Enter in that moment would pick from the list as it was.
    pub(super) fn search_settled(&self, cx: &gpui::App) -> bool {
        self.view["searchEnabled"] != true
            || self.view["query"].as_str().unwrap_or_default()
                == self.search.read(cx).value().as_ref()
    }

    /// The row the slider follows: the highlighted model, else the one the cursor last
    /// rested on, else the model in use. None while that one isn't drawn (`ownHidden`) and no key
    /// reached another: the slider is about the chat's own model then, not the first row's.
    pub(super) fn browsed_row(&self) -> Option<&Value> {
        if self.on_hidden_own() {
            return None;
        }
        let rows = self.rows();
        rows.get(self.cursor.active)
            .or_else(|| {
                let key = self.last_row.as_deref()?;
                rows.iter().find(|row| row["key"].as_str() == Some(key))
            })
            .or_else(|| rows.iter().find(|row| row["selected"] == true))
    }

    /// The chat's own model isn't drawn and no key reached another: Left and Right move its level.
    pub(super) fn on_hidden_own(&self) -> bool {
        self.view["ownHidden"] == true && !self.cursor.reached
    }

    /// The level a pick of `row` carries: where Left and Right (or the slider) last left it
    /// when `row` offers that level, else the row's own.
    ///
    /// CDXC:SessionChat 2026-10-01 DECISION:
    /// User: "if i'm on sonnet and i change it from low to high then i press up arrow to move to opus, we should stay on high, not go back to low". The level picked this visit follows the highlight to every model that offers it, instead of being remembered per row.
    pub(super) fn effort_for(&self, row: &Value, effort: Option<&str>) -> String {
        effort
            .filter(|effort| offers_effort(row, effort))
            .or_else(|| row["effort"].as_str())
            .unwrap_or_default()
            .to_owned()
    }

    /// A coordinator picker's note ("You might get a degraded experience.") while the browsed row,
    /// at the level a pick of it carries, is marked degraded (gx-chat-core `mark_degraded`).
    pub(super) fn degraded_note(&self, effort: Option<&str>) -> Option<String> {
        let note = self.view["degradedNote"].as_str()?;
        let row = self
            .cursor
            .pointed
            .and_then(|index| self.rows().get(index))
            .or_else(|| self.browsed_row())?;
        let level = self.effort_for(row, effort);
        let degraded = row["efforts"]
            .as_array()
            .and_then(|efforts| {
                efforts
                    .iter()
                    .find(|entry| entry["value"] == level.as_str())
            })
            .map_or(row["degraded"] == true, |entry| entry["degraded"] == true);
        degraded.then(|| note.to_owned())
    }

    /// The Reasoning setting as the slider draws it: it follows the browsed row.
    pub(super) fn display_effort(&self, effort: Option<&str>) -> Value {
        let Some(row) = self.browsed_row() else {
            return with_level(&self.view["effort"], effort);
        };
        let effort = self.effort_for(row, effort);
        reasoning_for(&self.view["effort"], Some(row), Some(&effort))
    }
}

/// The chat's own Reasoning setting with a level on its way to the chat marked, when it has it.
fn with_level(setting: &Value, level: Option<&str>) -> Value {
    let mut setting = setting.clone();
    let Some(choices) = setting.get_mut("choices").and_then(Value::as_array_mut) else {
        return setting;
    };
    let Some(label) = level.and_then(|level| {
        choices
            .iter()
            .find(|choice| choice["value"] == level)
            .map(|choice| choice["label"].clone())
    }) else {
        return setting;
    };
    for choice in choices.iter_mut() {
        choice["selected"] = (choice["value"].as_str() == level).into();
    }
    setting["valueLabel"] = label;
    setting
}

/// The level Left or Right moves `setting` to from the one it is on.
pub(super) fn step_setting(setting: &Value, forward: bool) -> Option<String> {
    let choices = &setting["choices"];
    let current = choices
        .as_array()?
        .iter()
        .find(|choice| choice["selected"] == true)
        .and_then(|choice| choice["value"].as_str())
        .unwrap_or_default();
    step_effort(&json!({"efforts": choices}), current, forward)
}

/// The Reasoning setting for the highlighted model: its levels, with the one Left and Right moved to
/// marked.
fn reasoning_for(setting: &Value, row: Option<&Value>, effort: Option<&str>) -> Value {
    let (Some(row), Some(effort), true) = (row, effort, setting.is_object()) else {
        return setting.clone();
    };
    let Some(efforts) = row["efforts"]
        .as_array()
        .filter(|efforts| !efforts.is_empty())
    else {
        // CDXC:SessionChat 2026-11-25 WHY:
        // User: "doing left/right arrow here doesn't work". Left and Right follow the keyboard cursor, so with it on a model without levels (Antigravity's Orchestrator rows) Left and Right only shook while the button still showed the session's level ("High"), as if they could change it. The button now says that model has no level to move, like a session on such a model shows it.
        if setting["id"] == "effort" && row["selected"] != true {
            return no_levels(setting);
        }
        return setting.clone();
    };
    let selected = row["selected"] == true;
    if setting["id"] != "effort"
        || (selected
            && setting["choices"].as_array().is_some_and(|choices| {
                choices
                    .iter()
                    .any(|choice| choice["selected"] == true && choice["value"] == effort)
            }))
    {
        return setting.clone();
    }
    let mut setting = setting.clone();
    setting["disabled"] = false.into();
    if let Some(label) = efforts
        .iter()
        .find(|entry| entry["value"] == effort)
        .and_then(|entry| entry["label"].as_str())
    {
        setting["valueLabel"] = label.into();
    }
    setting["choices"] = efforts
        .iter()
        .map(|entry| {
            // The level's own words (badge, info, description, setApart) come along.
            let mut choice = entry.clone();
            choice["selected"] = (entry["value"] == effort).into();
            choice["isDefault"] = false.into();
            choice
        })
        .collect();
    if let Some(object) = setting.as_object_mut() {
        object.remove("toggle");
        object.remove("intro");
    }
    if row["effortIntro"].is_string() {
        setting["intro"] = row["effortIntro"].clone();
    }
    setting
}

/// The Reasoning setting for a model with no levels: dimmed at Default, as gx-chat-core's
/// `unavailable` draws it for a session on such a model.
fn no_levels(setting: &Value) -> Value {
    let mut setting = setting.clone();
    setting["disabled"] = true.into();
    setting["valueLabel"] = "Default".into();
    setting["choices"] = json!([]);
    if let Some(object) = setting.as_object_mut() {
        object.remove("toggle");
    }
    setting
}

fn offers_effort(row: &Value, effort: &str) -> bool {
    row["efforts"]
        .as_array()
        .is_some_and(|efforts| efforts.iter().any(|entry| entry["value"] == effort))
}

/// Whether the chat ran on the held level and no longer does. Until it first runs on it the level is
/// only on its way, and on another tab the setting is another agent's.
fn level_left(before: &Value, next: &Value, held: Option<&str>) -> bool {
    let on = |view: &Value| {
        view["effort"]["choices"]
            .as_array()
            .and_then(|choices| choices.iter().find(|choice| choice["selected"] == true))
            .and_then(|choice| choice["value"].as_str().map(str::to_owned))
    };
    held.is_some()
        && before["tab"] == next["tab"]
        && on(before).as_deref() == held
        && on(next).as_deref() != held
}

/// The level Left or Right moves `row` to from `current`, or `None` at an end or on a model without
/// levels. With no level set yet either one starts at the first.
pub(super) fn step_effort(row: &Value, current: &str, forward: bool) -> Option<String> {
    let efforts = row["efforts"]
        .as_array()
        .filter(|efforts| !efforts.is_empty())?;
    let position = efforts.iter().position(|entry| entry["value"] == current);
    // Levels this chat can't use are passed over.
    let usable = |entry: &&Value| !entry["unavailable"].is_string();
    let next = if forward || position.is_none() {
        efforts[position.map_or(0, |index| index + 1)..]
            .iter()
            .find(usable)
    } else {
        efforts[..position.unwrap_or(0)].iter().rev().find(usable)
    };
    next?["value"].as_str().map(str::to_owned)
}

impl ChatOptionMenuPanel {
    pub(super) fn model_menu_send(&mut self, command: Value, cx: &mut Context<Self>) {
        self.menu.update(cx, |menu, cx| menu.dispatch(command, cx));
    }

    /// The chat published a new snapshot: redraw from it, and re-place the card when its height changed.
    pub(in crate::app::native_chat::option_menu) fn model_menu_changed(
        &mut self,
        cx: &mut Context<Self>,
    ) {
        let next = live_view(&self.menu, cx);
        let Some(state) = self.model_menu.as_mut() else {
            return;
        };
        if !next.is_object() {
            self.menu.update(cx, |menu, cx| menu.close(None, cx));
            return;
        }
        if next == state.view {
            return;
        }
        // A level the agent refused, or took and then left, is not the one it runs on: the knob
        // follows the chat again.
        let left = level_left(
            &state.view,
            &next,
            self.menu.read(cx).model_effort.as_deref(),
        );
        if left || (next["error"].is_string() && next["error"] != state.view["error"]) {
            self.menu.update(cx, |menu, _| menu.model_effort = None);
        }
        let mut marker = shape(&next);
        let current = &self.rows[0]["modelMenu"];
        // A model with a different set of context variants can insert or remove a button.
        // Rebuild the cursor and any side list instead of assigning its index to another action.
        let buttons_changed = state
            .traits()
            .iter()
            .map(|item| &item["id"])
            .ne(next["traits"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|item| &item["id"]));
        if buttons_changed
            || marker["lines"] != current["lines"]
            || marker["error"] != current["error"]
            || marker["search"] != current["search"]
            || marker["note"] != current["note"]
        {
            marker["reopen"] = true.into();
            // The card made again for the Mode row's note keeps its cursor (`kept_stop`).
            if !buttons_changed && next["tab"] == state.view["tab"] {
                let stop = if state.mode_stop() == Some(state.cursor.active) {
                    json!({"mode": true})
                } else if state.fold_stop() == Some(state.cursor.active) {
                    json!({"fold": true})
                } else if let Some(row) = state.rows().get(state.cursor.active) {
                    json!({"row": row["key"]})
                } else {
                    json!({"button": state.cursor.active.saturating_sub(state.footer_start())})
                };
                marker["cursor"] = stop;
                marker["cursor"]["lastRow"] = json!(state.last_row);
                marker["cursor"]["reached"] = state.cursor.reached.into();
                marker["cursor"]["ownLevel"] = state.cursor.own_level.into();
            }
            let depth = self.depth;
            self.menu.update(cx, |menu, cx| {
                menu.reopen(depth, vec![json!({"modelMenu":marker})], cx)
            });
            return;
        }
        let moved = next["tab"] != state.view["tab"];
        // The model in use came into view with the Legacy models: the slider goes on being its own.
        let own_shown = state.on_hidden_own() && next["ownHidden"] != true;
        let (old_fold, old_mode, old_footer, was_open) = (
            state.fold_stop(),
            state.mode_stop(),
            state.footer_start(),
            state.fold_open(),
        );
        state.view = next;
        state.cursor.pointed = None;
        if moved {
            state.cursor.active = selected_row(&state.view);
            state.cursor.reached = false;
            state.scroll_to_stop(state.cursor.active, ScrollStrategy::Top);
        } else {
            // The Legacy models row opening or closing moves the rows and the buttons after it:
            // the cursor stays on the same row, the fold or the same button.
            let new_footer = state.footer_start();
            if own_shown {
                state.cursor.active = selected_row(&state.view);
                // Enter still sends a level the keys moved, unless the list lost the chat's model
                // (Fetch latest models): the first row is not what was meant then.
                state.cursor.reached = std::mem::take(&mut state.cursor.own_level)
                    && state
                        .rows()
                        .get(state.cursor.active)
                        .is_some_and(|row| row["selected"] == true);
            } else if old_fold == Some(state.cursor.active) {
                state.cursor.active = state.fold_stop().unwrap_or(state.cursor.active);
            } else if old_mode == Some(state.cursor.active) {
                state.cursor.active = state.mode_stop().unwrap_or(state.cursor.active);
            } else if state.cursor.active >= old_footer {
                state.cursor.active = new_footer + (state.cursor.active - old_footer);
            } else if state.cursor.active >= state.rows().len() {
                state.cursor.active = state.fold_stop().unwrap_or(new_footer);
            }
            // Opening the list scrolls to the Legacy models row, its models under it, so the click
            // or the key shows what it added.
            if !was_open
                && let Some(fold) = state.fold_stop()
                && state.fold_open()
            {
                state.scroll_to_stop(fold, ScrollStrategy::Top);
            }
        }
        let count = state.footer_start() + state.traits().len();
        state.cursor.active = state.cursor.active.min(count.saturating_sub(1));
        cx.notify();
    }

    /// Picks row `index`, true when the pick was sent. `effort` is the level the pick carries (the
    /// keyboard's, or the slider's); `None` leaves the model's level as a
    /// plain click always did.
    pub(super) fn model_menu_pick(
        &mut self,
        index: usize,
        secondary: bool,
        effort: Option<String>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(state) = self.model_menu.as_ref() else {
            return false;
        };
        if state.view["disabled"] == true {
            return false;
        }
        let Some(key) = state.rows().get(index).map(|row| row["key"].clone()) else {
            return false;
        };
        let mut command = json!({"type":"modelMenuPick","key":key,"secondary":secondary});
        if let Some(effort) = effort {
            command["effort"] = effort.into();
        }
        self.model_menu_send(command, cx);
        true
    }

    /// The slider was let go on `value`: the model in use takes the level at once and the card stays
    /// open; any other highlighted model takes it along when it is picked.
    pub(super) fn set_model_effort(
        &mut self,
        value: String,
        secondary: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.model_menu.as_mut() else {
            return;
        };
        if state.view["disabled"] == true {
            return;
        }
        state.cursor.own_level = false;
        let in_use = state
            .browsed_row()
            .is_none_or(|row| row["selected"] == true);
        // Held here too, so the knob stays where it was let go until the chat answers.
        self.menu
            .update(cx, |menu, _| menu.model_effort = Some(value.clone()));
        if in_use {
            self.model_menu_send(
                json!({"type":"modelMenuTrait","id":"effort","value":value,"secondary":secondary}),
                cx,
            );
        }
        cx.notify();
    }

    /// The pick the keyboard makes: the row with the level Left and Right left it on.
    pub(super) fn model_menu_pick_with_effort(
        &mut self,
        index: usize,
        secondary: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let effort = self.model_menu.as_ref().and_then(|state| {
            let row = state.rows().get(index)?;
            row["efforts"]
                .as_array()
                .is_some_and(|efforts| !efforts.is_empty())
                .then(|| state.effort_for(row, self.menu.read(cx).model_effort.as_deref()))
        });
        self.model_menu_pick(index, secondary, effort, cx)
    }

    /// The level a mouse pick of row `index` carries: only one the keyboard or the slider
    /// moved, and only when that row offers it.
    pub(super) fn model_menu_browsed_effort(&self, index: usize, cx: &gpui::App) -> Option<String> {
        let state = self.model_menu.as_ref()?;
        let row = state.rows().get(index)?;
        self.menu
            .read(cx)
            .model_effort
            .clone()
            .filter(|effort| offers_effort(row, effort))
    }
}

impl NativeChatView {
    /// Opens the model pop-up from Option+P or a terminal's model pill, or closes it when it is up.
    /// `trigger` is the terminal pill's frame in `window`; `None` anchors to the composer's model pill.
    /// A view that has no snapshot yet (created for this press) opens it as soon as one arrives.
    /// The next menu this view opens belongs to another surface; see `ChatOptionMenu::is_outside_pane`.
    pub(crate) fn mark_menu_outside_pane(&mut self) {
        self.menu_outside_pane = true;
    }

    pub(crate) fn toggle_model_menu(
        &mut self,
        trigger: Option<Bounds<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let trigger = trigger.unwrap_or_else(|| self.model_pill_bounds.get());
        if !self.snapshot["modelMenu"].is_object() {
            self.pending_model_menu = Some((trigger, window.window_handle()));
            return;
        }
        self.pending_model_menu = None;
        self.show_model_menu(trigger, window, cx);
    }

    /// Opens a pop-up asked for before the first snapshot, once the snapshot carries the picker.
    pub(in crate::app::native_chat) fn open_pending_model_menu(&mut self, cx: &mut Context<Self>) {
        // A pop-up the terminal view asked for is hosted by this hidden view on purpose; only the
        // pane's own pending pop-up is dropped when the pane goes off screen.
        if self.pane_hidden && !self.menu_outside_pane {
            self.pending_model_menu = None;
            return;
        }
        if !self.snapshot["modelMenu"].is_object() {
            return;
        }
        let Some((trigger, handle)) = self.pending_model_menu.take() else {
            return;
        };
        let chat = cx.entity();
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| {
                chat.update(cx, |chat, cx| chat.show_model_menu(trigger, window, cx));
            });
        });
    }

    pub(in crate::app::native_chat) fn show_model_menu(
        &mut self,
        trigger: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.snapshot["modelMenu"].is_object() {
            return;
        }
        if self.chat_menu_toggled_shut(
            super::super::super::menu_toggle::option_pill_trigger_id("model"),
            cx,
        ) {
            return;
        }
        super::keys::register(cx);
        // Every visit starts on the session's own agent with an empty search.
        self.invoke(json!({"type":"modelMenuView","tab":null,"query":""}), cx);
        let marker = shape(&menu_view(&self.snapshot));
        self.menu_side = Some(super::super::MenuSide::Left);
        self.show_chat_menu(
            vec![json!({"modelMenu":marker})],
            trigger,
            CARD_WIDTH,
            window,
            cx,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ListCursor, drawn_stops, fold_split, footer_start, level_left, line_start, list_item,
        step_effort, step_setting, with_level,
    };
    use serde_json::{Value, json};

    /// A Claude tab: four current models and, when `open`, Fable 5.1 from its Legacy models list.
    fn claude_tab(open: bool) -> Value {
        let mut rows = vec![
            json!({"key":"claude:fable-5-2"}),
            json!({"key":"claude:opus-5-5"}),
            json!({"key":"claude:sonnet-5-5"}),
            json!({"key":"claude:haiku-5-5"}),
        ];
        if open {
            rows.push(json!({"key":"claude:fable-5-1","legacy":true}));
        }
        json!({"rows": rows, "legacy": {"label":"Legacy models","count":1,"open":open}})
    }

    /// The level the chat's own setting is on, in a menu state of `tab`.
    fn runs_on(tab: &str, level: Option<&str>) -> Value {
        let choices: Vec<Value> = ["low", "high", "max"]
            .iter()
            .map(|value| json!({"value": value, "selected": Some(*value) == level}))
            .collect();
        json!({"tab": tab, "effort": {"choices": choices}})
    }

    /// The knob stayed on Max while the chat had gone back to its default.
    #[test]
    fn the_slider_lets_go_of_a_level_the_chat_left() {
        let (high, max, none) = (
            runs_on("claude", Some("high")),
            runs_on("claude", Some("max")),
            runs_on("claude", None),
        );
        // On its way: the chat still runs on the old level, then takes the new one.
        assert!(!level_left(&high, &high, Some("max")));
        assert!(!level_left(&high, &max, Some("max")));
        assert!(level_left(&max, &none, Some("max")));
        assert!(level_left(&max, &high, Some("max")));
        // Another agent's tab has a setting of its own, and nothing held is nothing to let go of.
        assert!(!level_left(&max, &runs_on("codex", None), Some("max")));
        assert!(!level_left(&max, &none, None));
    }

    /// Dragged to Max with the chat's model under the shut Legacy models: the knob stays there.
    #[test]
    fn a_level_on_its_way_is_marked_on_the_chats_own_setting() {
        let setting = runs_on("claude", Some("high"))["effort"].clone();
        let on = |setting: &Value| {
            let choices = setting["choices"].as_array().cloned().unwrap_or_default();
            choices
                .into_iter()
                .filter(|choice| choice["selected"] == true)
                .map(|choice| choice["value"].clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(on(&with_level(&setting, Some("max"))), vec![json!("max")]);
        assert_eq!(
            on(&with_level(&setting, Some("ultra"))),
            vec![json!("high")]
        );
        assert_eq!(with_level(&setting, None), setting);
    }

    /// Left and Right with the chat's model under the shut Legacy models: they used to go to the first
    /// model, and Enter then switched the chat to it.
    #[test]
    fn the_arrow_keys_step_the_chats_own_level() {
        let setting = runs_on("claude", Some("high"))["effort"].clone();
        assert_eq!(step_setting(&setting, false).as_deref(), Some("low"));
        assert_eq!(step_setting(&setting, true).as_deref(), Some("max"));
        // From a level the keys already moved to, not from the chat's.
        let held = with_level(&setting, Some("max"));
        assert_eq!(step_setting(&held, false).as_deref(), Some("high"));
        assert_eq!(step_setting(&held, true), None);
        assert_eq!(step_setting(&json!({}), true), None);
    }

    #[test]
    fn left_and_right_start_at_the_first_level_when_none_is_set() {
        let row = json!({"efforts": [{"value":"low"}, {"value":"high"}, {"value":"ultracode"}]});
        for forward in [false, true] {
            assert_eq!(step_effort(&row, "", forward).as_deref(), Some("low"));
        }
        assert_eq!(step_effort(&row, "high", false).as_deref(), Some("low"));
        assert_eq!(step_effort(&row, "low", false), None);
        assert_eq!(step_effort(&row, "ultracode", true), None);
    }

    #[test]
    fn shut_fold_is_the_last_stop_and_not_a_list_item() {
        let view = claude_tab(false);
        assert_eq!(fold_split(&view), None);
        assert_eq!(drawn_stops(&view), vec![0, 1, 2, 3, 4]);
        assert_eq!(footer_start(&view), 5);
        assert_eq!(list_item(&view, 3), Some(3));
        assert_eq!(list_item(&view, 4), None);
    }

    #[test]
    fn open_fold_draws_its_models_under_its_row() {
        let view = claude_tab(true);
        assert_eq!(fold_split(&view), Some(4));
        // Cursor 5 is the Legacy models row; Fable 5.1 (row 4) comes after it.
        assert_eq!(drawn_stops(&view), vec![0, 1, 2, 3, 5, 4]);
        assert_eq!(footer_start(&view), 6);
        assert_eq!(list_item(&view, 3), Some(3));
        assert_eq!(list_item(&view, 5), Some(4));
        assert_eq!(list_item(&view, 4), Some(5));
        assert_eq!(list_item(&view, 6), None);
    }

    #[test]
    fn mode_starts_the_bottom_line() {
        let mut view = claude_tab(true);
        assert_eq!(line_start(&view), 6);
        view["mode"] = json!({"label":"Auto","rows":[{"id":"mode-heading"}]});
        assert_eq!(drawn_stops(&view), vec![0, 1, 2, 3, 5, 4]);
        assert_eq!(line_start(&view), 6);
        assert_eq!(footer_start(&view), 7);
        assert_eq!(list_item(&view, 6), None);
    }

    #[test]
    fn a_tab_without_a_fold_is_its_rows() {
        let view = json!({"rows":[{"key":"a"},{"key":"b"}]});
        assert_eq!(drawn_stops(&view), vec![0, 1]);
        assert_eq!(list_item(&view, 1), Some(1));
        assert_eq!(list_item(&view, 2), None);
    }

    /// CDXC:SessionChat 2026-12-25 DECISION: see `ListCursor::reached`. This fault ran unseen for 14 hours, so the rule has a test.
    #[test]
    fn enter_never_picks_a_row_the_mouse_only_pointed_at() {
        let mut cursor = ListCursor::default();
        cursor.point_at(3);
        assert_eq!(cursor.enter_stop(), None);

        cursor.active = 1;
        cursor.reached = true;
        cursor.point_at(3);
        assert_eq!(cursor.enter_stop(), Some(1));
    }
}

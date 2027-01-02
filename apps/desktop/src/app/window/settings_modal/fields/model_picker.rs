//! The new session's model picker as a Settings control: a button with the pick's agent logo,
//! model and effort that opens the picker under it (agent tabs, search on a long list, starred
//! rows, Legacy models, the effort slider and Context Window, the ⓘ with the keys). gxserver projects what
//! it shows (gx-chat-core `menus/picker/standalone.rs`) and answers a pick; the page that owns the
//! row saves it. Settings > Autopilot's supervisor rows (tabs/autopilot/supervisor_picker.rs),
//! Settings > Background model (tabs/background_model.rs) and the Thread models of Settings >
//! Coordinators and of a coordinator's Control panel (window/work_kinds.rs) use it.
//!
//! CDXC:Autopilot 2026-11-26 DECISION:
//! Issue #765, user: "show the model picker we show when user is on new session, he can pick any agent and any model and any effort there". Mockup answers: Q5008 "picker" (the Supervisor model row opens the new session's picker) and Q5009 "fallback row" (a "When it's at its limit" row with the same picker, plus an "Automatic" row at its top). The card keeps the chat picker's sizes (native_chat/option_menu/model_menu/style.rs: 304px card, 12px radius, 40px tab bar, 36px search, 216px list, 30px buttons, 26px key reminder) in Settings' own palette, and, as on the mockup, the open tab's underline is the text colour, not the accent.
//! SEE-ALSO: native_chat/option_menu/model_menu/render.rs (the chat's picker this one draws like).

use super::super::model::SettingsTabId;
use super::super::palette::SettingsPalette;
use super::super::saves::{Call, Notice, send};
use super::super::store::{SettingsStore, store_machine_gxserver_rpc};
use super::icon;
use super::row::{CONTROL_HEIGHT, settings_icon, with_tooltip};
use super::steady::waiting_bar;
use crate::app::gx_store::gx_rpc_with_timeout;
use crate::app::helpers::ThrottledAnimationExt as _;
use crate::app::model::GpuiRemoteGxserverRequestTarget;
use crate::app::window::native_modal_kit::{
    EffortDrag, EffortLook, EffortStep, HelpIcon, HelpKey, HelpLook, MODAL_RADIUS_CONTROL,
    SideListPlace, capture_child_bounds, effort_slider, hsla, icons_and_keys,
    icons_and_keys_spoken, side_list_choice_spoken, side_list_choice_words, side_list_divider,
    side_list_intro, side_list_place,
};
use ghostex_gx_chat_core::menus::picker::model_menu::MODEL_MENU_FAVORITES_TAB;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnchoredPositionMode, AnyElement, App, AppContext as _, Bounds, Context, Entity, EventEmitter,
    FocusHandle, Hsla, InteractiveElement as _, IntoElement, KeyDownEvent, MouseDownEvent,
    ParentElement as _, Pixels, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, anchored, deferred, div,
    point, px, rgb, svg,
};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::{Sizable as _, Size as ComponentSize};
use serde_json::{Value, json};
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

const CARD_WIDTH: f32 = 304.0;
/// Numbers each Fetch latest models read (`OpenPicker::refreshing`).
static NEXT_REFRESH: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
const FLYOUT_WIDTH: f32 = 232.0;
const FLYOUT_GAP: f32 = 4.0;
const WINDOW_MARGIN: f32 = 8.0;
const CARD_RADIUS: f32 = crate::app::window::native_modal_kit::UI_RADIUS_PANEL;
const ITEM_RADIUS: f32 = crate::app::window::native_modal_kit::UI_RADIUS_SMALL;
const BAR_HEIGHT: f32 = 40.0;
const SEARCH_HEIGHT: f32 = 36.0;
const LIST_HEIGHT: f32 = 216.0;
const TRAIT_ROW_HEIGHT: f32 = 30.0;
pub(crate) const MODEL_PICKER_BUTTON_WIDTH: f32 = 240.0;
const CALL_TIMEOUT: Duration = Duration::from_secs(10);
/// Reading an agent's list from its CLI opens its own picker in a hidden terminal.
const FETCH_TIMEOUT: Duration = Duration::from_secs(120);

/// A row the card shows above the agent tabs, with no model of its own.
pub(crate) struct ExtraRow {
    pub(crate) label: &'static str,
    pub(crate) detail: &'static str,
    /// The menu answer's key that is true while this row is the pick.
    pub(crate) selected_key: &'static str,
    /// What a click on it sends with the pick call.
    pub(crate) change: Value,
}

/// Where a control's calls go and what it shows besides the models.
pub(crate) struct ModelPickerConfig {
    /// Element id prefix, unique in the window.
    pub(crate) id: SharedString,
    pub(crate) endpoint: &'static str,
    pub(crate) menu_op: &'static str,
    pub(crate) pick_op: &'static str,
    pub(crate) extra: Option<ExtraRow>,
}

/// A row at the card's bottom that does something with the pick itself (Settings > Coordinators'
/// "Add another model" and "Remove").
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct PickerAction {
    pub(crate) id: &'static str,
    pub(crate) label: &'static str,
    pub(crate) icon: &'static str,
}

/// How the button looks as one line of a list (Settings > Coordinators' Thread models): as wide as
/// the list, without a border of its own.
#[derive(Clone, Default)]
pub(crate) struct PickerLine {
    /// The hover group of the line, which shows its x.
    pub(crate) group: SharedString,
    /// Greyed, with this said at its right.
    pub(crate) no_room: Option<SharedString>,
    /// An x that emits the "remove" [`PickerAction`].
    pub(crate) removes: bool,
    pub(crate) first: bool,
    pub(crate) last: bool,
}
pub(crate) const PICKER_LINE_HEIGHT: f32 = 36.0;

/// What the owning page hears: a pick's answer (the page saves it or reads its new state), a call
/// that failed, or the [`PickerAction`] that was pressed, by its id.
pub(crate) enum ModelPickerEvent {
    Picked(Value),
    Failed(String),
    Action(&'static str),
}

/// The open picker: what gxserver last projected and what this side owns (the open tab, the
/// search text, the Legacy fold, the keyboard cursor, the level Left and Right moved to, the open
/// side list).
struct OpenPicker {
    menu: Value,
    extra_selected: bool,
    tab: Option<String>,
    legacy_open: bool,
    active: usize,
    /// A key put the highlight on `active`. Until then no row has it while the saved model isn't
    /// drawn (the core's `ownHidden`), so the slider stays that model's.
    reached: bool,
    browsed_effort: Option<String>,
    flyout: Option<usize>,
    effort_drag: Entity<EffortDrag>,
    search: Entity<InputState>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    /// Where the side list was last drawn, outside the card's own bounds.
    flyout_frame: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// The Fetch latest models read in flight, by its number ([`NEXT_REFRESH`]), so a read started
    /// on an earlier card that answers late leaves this card's spinner alone.
    refreshing: Option<u64>,
    /// Why the last Fetch latest models read brought no list, shown above the rows until the next
    /// read or another tab.
    fetch_error: Option<String>,
    /// The tab gxserver was last told is open ([`ModelPickerField::tell_opened`]).
    told_tab: Option<String>,
    _search_subscription: Subscription,
}

/// Whose gxserver a picker asks.
#[derive(Clone)]
pub(crate) enum PickerHost {
    /// The Settings window: this computer's, or the one [`ModelPickerField::set_machine`] names.
    Settings(Entity<SettingsStore>),
    /// A window of its own (a coordinator's Control panel), on the computer it is about.
    Window(Option<GpuiRemoteGxserverRequestTarget>),
}

pub(crate) struct ModelPickerField {
    host: PickerHost,
    /// How its card stands over what is deferred around it: more in a dialog.
    priority: usize,
    config: ModelPickerConfig,
    /// What the page adds to every call (Autopilot's slot and log size, the title agent's pick).
    params: Value,
    /// The computer whose gxserver answers (`None` is this computer; Settings › Coordinators with
    /// another computer picked, tabs/machine_picker.rs).
    machine: Option<String>,
    label: String,
    label_coming: bool,
    icon: Option<String>,
    show_extra: bool,
    actions: Vec<PickerAction>,
    no_agent_hint: Option<&'static str>,
    width: f32,
    line: Option<PickerLine>,
    palette: Option<SettingsPalette>,
    trigger: Rc<Cell<Option<Bounds<Pixels>>>>,
    open: Option<OpenPicker>,
    /// A work list may move or close while its draft pick is being resolved.
    draft_pick: Option<Value>,
}

impl EventEmitter<ModelPickerEvent> for ModelPickerField {}

struct Tones {
    text: Hsla,
    muted: Hsla,
    surface: Hsla,
    star: Hsla,
    ink: Hsla,
}

impl Tones {
    fn new(p: &SettingsPalette) -> Self {
        let text = hsla(p.foreground);
        let ink: Hsla = rgb(if p.light { 0x000000 } else { 0xffffff }).into();
        Self {
            text,
            muted: hsla(p.muted),
            surface: hsla(p.popup_background),
            star: rgb(if p.light { 0xd97706 } else { 0xfbbf24 }).into(),
            ink,
        }
    }

    fn ink(&self, alpha: f32) -> Hsla {
        self.ink.opacity(alpha)
    }
}

/// An agent's logo in its brand tone; a white mark turns dark on the light surface (the chat
/// picker's `agent_logo`).
fn agent_logo(icon: &str, light: bool) -> gpui::Svg {
    let color = crate::app::helpers::workspace_tab_agent_icon_accent_color(icon);
    let color = if light && matches!(color, 0xffffff | 0xedecec) {
        0x27272a
    } else {
        color
    };
    svg()
        .path(format!("agent-icons/{icon}.svg"))
        .flex_shrink_0()
        .text_color(rgb(color))
}

fn rows(menu: &Value) -> &[Value] {
    menu["rows"].as_array().map_or(&[][..], Vec::as_slice)
}

fn traits(menu: &Value) -> &[Value] {
    menu["traits"].as_array().map_or(&[][..], Vec::as_slice)
}

fn selected_row(menu: &Value) -> usize {
    rows(menu)
        .iter()
        .position(|row| row["selected"] == true)
        .unwrap_or(0)
}

impl OpenPicker {
    fn highlighted(&self) -> Option<usize> {
        (self.reached || self.menu["ownHidden"] != true).then_some(self.active)
    }
}

/// The level Left or Right moves `row` to from `current` (the chat picker's `step_effort`).
fn step_effort(row: &Value, current: &str, forward: bool) -> Option<String> {
    let efforts = row["efforts"]
        .as_array()
        .filter(|efforts| !efforts.is_empty())?;
    let value = |index: usize| efforts.get(index)?["value"].as_str().map(str::to_owned);
    match efforts.iter().position(|entry| entry["value"] == current) {
        None => value(0),
        Some(index) if forward => value(index + 1),
        Some(index) => index.checked_sub(1).and_then(value),
    }
}

/// The level the saved model's own setting shows: one held here (on its way, or moved by the keys)
/// comes before the one it still has.
fn setting_level(choices: &Value, held: Option<&str>) -> String {
    let list = choices.as_array();
    list.into_iter()
        .flatten()
        .find(|choice| held.is_some() && choice["value"].as_str() == held)
        .or_else(|| {
            list.into_iter()
                .flatten()
                .find(|choice| choice["selected"] == true)
        })
        .and_then(|choice| choice["value"].as_str())
        .unwrap_or_default()
        .to_owned()
}

fn offers_effort(row: &Value, effort: &str) -> bool {
    row["efforts"]
        .as_array()
        .is_some_and(|efforts| efforts.iter().any(|entry| entry["value"] == effort))
}

/// Why a Fetch latest models read of `agent` brought no list: the call's own error, or its CLI not
/// answering (`answered: false`).
fn fetch_failure(result: &Result<Value, String>, agent: &str) -> Option<String> {
    match result {
        Err(error) => Some(error.clone()),
        Ok(answer) if answer["answered"] == false => Some(ghostex_i18n::tr_args(
            "{agent} didn't send its model list. Check that it is installed and signed in, then try again.",
            &[("agent", agent)],
        )),
        Ok(_) => None,
    }
}

impl ModelPickerField {
    pub(crate) fn new(store: Entity<SettingsStore>, config: ModelPickerConfig) -> Self {
        Self::on(PickerHost::Settings(store), config)
    }

    pub(crate) fn on(host: PickerHost, config: ModelPickerConfig) -> Self {
        Self {
            host,
            priority: 1,
            config,
            params: json!({}),
            machine: None,
            label: String::new(),
            label_coming: false,
            icon: None,
            show_extra: true,
            actions: Vec::new(),
            no_agent_hint: None,
            width: MODEL_PICKER_BUTTON_WIDTH,
            line: None,
            palette: None,
            trigger: Rc::new(Cell::new(None)),
            open: None,
            draft_pick: None,
        }
    }

    /// The label is still to come: the button is there, with a quiet bar for its words.
    pub(crate) fn wait_for_label(&mut self, waits: bool) {
        self.label_coming = waits;
    }

    /// Guidance when Favorites has no agent tab to point to.
    pub(crate) fn with_no_agent_hint(mut self, hint: &'static str) -> Self {
        self.no_agent_hint = Some(hint);
        self
    }

    /// The button stands in a dialog over the page (fields/dialog.rs).
    pub(crate) fn in_dialog(mut self) -> Self {
        self.priority = 3;
        self
    }

    /// How wide the button is where it shares a row with other controls (Settings > Agents).
    pub(crate) fn set_width(&mut self, width: f32) {
        self.width = width;
    }

    /// Draws the button as a line of a list.
    pub(crate) fn set_line(&mut self, line: PickerLine) {
        self.line = Some(line);
    }

    /// The x at the end of a [`PickerLine`].
    fn line_remove(
        &self,
        p: &SettingsPalette,
        line: &PickerLine,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let hover = p.raised_hover;
        let words = ghostex_i18n::tr("Remove");
        with_tooltip(
            div()
                .id(SharedString::from(format!("{}-x", self.config.id)))
                .role(gpui::Role::Button)
                .aria_label(words)
                .flex_shrink_0()
                .size(px(24.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(MODAL_RADIUS_CONTROL))
                .opacity(if self.open.is_some() { 1.0 } else { 0.0 })
                .group_hover(line.group.clone(), |this| this.opacity(1.0))
                .hover(move |this| this.bg(hsla(hover)))
                .on_click(cx.listener(|page, _, _, cx| {
                    cx.stop_propagation();
                    page.close_picker(cx);
                    cx.emit(ModelPickerEvent::Action("remove"));
                }))
                .child(settings_icon(icon::X, 14.0, p.muted)),
            words,
        )
        .into_any_element()
    }

    /// What the button shows and what every call carries, set by the page each time it draws.
    pub(crate) fn sync(
        &mut self,
        p: &SettingsPalette,
        label: String,
        icon: Option<String>,
        params: Value,
        show_extra: bool,
    ) {
        self.palette = Some(*p);
        self.label = label;
        self.icon = icon;
        self.params = params;
        self.show_extra = show_extra;
    }

    /// The rows at the card's bottom.
    pub(crate) fn set_actions(&mut self, actions: Vec<PickerAction>) {
        self.actions = actions;
    }

    /// Opens the card as a press on the button does. `params` is what [`Self::sync`] gives it:
    /// a control opened before it was ever drawn has none yet.
    pub(crate) fn open_now(&mut self, params: Value, window: &mut Window, cx: &mut Context<Self>) {
        if self.open.is_none() {
            self.params = params;
            self.open_picker(window, cx);
        }
    }

    /// Sends this control's calls to `machine`'s gxserver (`None` is this computer); a change
    /// closes an open card, whose models were the other computer's.
    pub(crate) fn set_machine(&mut self, machine: Option<String>) {
        if self.machine != machine {
            self.machine = machine;
            self.open = None;
            self.draft_pick = None;
        }
    }

    pub(crate) fn resolving_draft(&self) -> bool {
        self.draft_pick.is_some()
    }

    pub(crate) fn is_open(&self) -> bool {
        self.open.is_some()
    }

    fn open_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let search = cx.new(|cx| {
            InputState::new(window, cx).placeholder(crate::app::window::native_modal_kit::tr_text(
                "Search models…",
            ))
        });
        let subscription = cx.subscribe_in(
            &search,
            window,
            |page: &mut Self, _, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    page.refresh(cx);
                }
            },
        );
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        self.open = Some(OpenPicker {
            menu: Value::Null,
            extra_selected: false,
            tab: None,
            legacy_open: false,
            active: 0,
            reached: false,
            browsed_effort: None,
            flyout: None,
            effort_drag: EffortDrag::new(cx),
            search,
            focus,
            scroll: ScrollHandle::new(),
            flyout_frame: Rc::new(Cell::new(None)),
            refreshing: None,
            fetch_error: None,
            told_tab: None,
            _search_subscription: subscription,
        });
        self.refresh(cx);
        cx.notify();
    }

    fn close_picker(&mut self, cx: &mut Context<Self>) {
        self.open = None;
        cx.notify();
    }

    /// The page's params with the view this side keeps.
    fn call_params(&self, op: &str, cx: &Context<Self>) -> Option<Value> {
        let picker = self.open.as_ref()?;
        let mut params = self.params.clone();
        if !params.is_object() {
            params = json!({});
        }
        params["op"] = json!(op);
        params["tab"] = json!(picker.tab);
        params["query"] = json!(picker.search.read(cx).value().to_string());
        params["legacyOpen"] = json!(picker.legacy_open);
        params["favorites"] = json!(crate::app::gx_chat::model_favorites());
        Some(params)
    }

    /// Takes a projected `menu` (and whether the extra row is the pick) into the open picker.
    fn apply_menu(&mut self, answer: &Value) {
        let Some(picker) = self.open.as_mut() else {
            return;
        };
        let moved = answer["menu"]["tab"] != picker.menu["tab"];
        let own_shown = picker.highlighted().is_none() && answer["menu"]["ownHidden"] != true;
        picker.menu = answer["menu"].clone();
        picker.extra_selected = self
            .config
            .extra
            .as_ref()
            .is_some_and(|extra| answer[extra.selected_key] == true);
        if picker.tab.is_none() {
            picker.tab = picker.menu["tab"].as_str().map(str::to_owned);
        }
        if moved || own_shown {
            picker.active = selected_row(&picker.menu);
            picker.reached = false;
        }
        if moved {
            picker.browsed_effort = None;
        }
        let count = rows(&picker.menu).len();
        picker.active = picker.active.min(count.saturating_sub(1));
    }

    /// Asks the gxserver this control is about.
    fn ask(
        &self,
        path: &'static str,
        params: Value,
        timeout: Duration,
        reply: impl FnOnce(Result<Value, String>, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) {
        match &self.host {
            PickerHost::Settings(store) => store_machine_gxserver_rpc(
                store,
                self.machine.as_deref(),
                path,
                params,
                timeout,
                reply,
                cx,
            ),
            PickerHost::Window(remote) => {
                let remote = remote.clone();
                cx.spawn(async move |_, cx| {
                    let answer = gx_rpc_with_timeout(remote, path, params, timeout).await;
                    cx.update(|cx| reply(answer.map_err(|error| error.message), cx));
                })
                .detach();
            }
        }
    }

    /// Asks gxserver for what the open picker shows.
    pub(crate) fn refresh(&mut self, cx: &mut Context<Self>) {
        let Some(params) = self.call_params(self.config.menu_op, cx) else {
            return;
        };
        let this = cx.weak_entity();
        self.ask(
            self.config.endpoint,
            params,
            CALL_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    if page.open.is_none() {
                        return;
                    }
                    match result {
                        Ok(answer) if answer["menu"].is_object() => {
                            page.apply_menu(&answer);
                            page.tell_opened(cx);
                        }
                        Ok(_) => {
                            page.open = None;
                            cx.emit(ModelPickerEvent::Failed(
                                "Ghostex has no model lineup yet.".to_string(),
                            ));
                        }
                        Err(error) => {
                            page.open = None;
                            cx.emit(ModelPickerEvent::Failed(error));
                        }
                    }
                    cx.notify();
                });
            },
            cx,
        );
    }

    /// Fetch latest models: reads `agent`'s list from its CLI again (`/api/refreshAgentModelLineup`,
    /// the chat picker's `modelMenuRefresh`), then asks for the menu again; the open tab, the search
    /// text and the highlighted row stay as they are. A read that failed says why in the card and
    /// keeps the list it had: asking for the menu again would close the card on a computer that is
    /// not connected.
    fn fetch_latest(&mut self, agent: String, cx: &mut Context<Self>) {
        let Some(picker) = self.open.as_mut() else {
            return;
        };
        if picker.refreshing.is_some() {
            return;
        }
        let request = NEXT_REFRESH.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        picker.refreshing = Some(request);
        picker.fetch_error = None;
        let name = picker.menu["tabs"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|tab| tab["id"] == agent.as_str())
            .and_then(|tab| tab["name"].as_str())
            .unwrap_or(&agent)
            .to_owned();
        cx.notify();
        let this = cx.weak_entity();
        self.ask(
            "/api/refreshAgentModelLineup",
            json!({ "agent": agent }),
            FETCH_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    let Some(picker) = page.open.as_mut() else {
                        return;
                    };
                    if picker.refreshing != Some(request) {
                        return;
                    }
                    picker.refreshing = None;
                    picker.fetch_error = fetch_failure(&result, &name);
                    if picker.fetch_error.is_none() {
                        page.refresh(cx);
                    }
                    cx.notify();
                });
            },
            cx,
        );
    }

    /// The card opened on a tab, or moved to another: that agent's list is read again in the
    /// background (`/api/agentModelPickerOpened`, which keeps a minimum gap; the decision is in
    /// server/src/agent_model_reads.rs), then the menu is asked for again. The card shows the list
    /// it has meanwhile, with no spinner. An older gxserver without the endpoint changes nothing.
    fn tell_opened(&mut self, cx: &mut Context<Self>) {
        let Some(picker) = self.open.as_mut() else {
            return;
        };
        let Some(tab) = picker.menu["tab"].as_str().map(str::to_owned) else {
            return;
        };
        if picker.told_tab.as_ref() == Some(&tab) {
            return;
        }
        picker.told_tab = Some(tab.clone());
        if picker.menu["refresh"]["available"] != true {
            return;
        }
        let card = picker.search.entity_id();
        let this = cx.weak_entity();
        self.ask(
            "/api/agentModelPickerOpened",
            json!({ "agent": tab, "wait": true }),
            FETCH_TIMEOUT,
            move |result, cx| {
                // `reading` says a read ran or was shared; without one the rows are already right.
                if !result.is_ok_and(|answer| answer["reading"] == true) {
                    return;
                }
                let _ = this.update(cx, |page, cx| {
                    let same = page
                        .open
                        .as_ref()
                        .is_some_and(|picker| picker.search.entity_id() == card);
                    if same {
                        page.refresh(cx);
                    }
                });
            },
            cx,
        );
    }

    /// Sends a pick (`key` with its level, a footer button's value, or the extra row's change).
    /// A row pick closes the card as the chat's picker does; a footer pick keeps it open.
    fn pick(&mut self, change: Value, close: bool, cx: &mut Context<Self>) {
        let Some(mut params) = self.call_params(self.config.pick_op, cx) else {
            return;
        };
        if let (Some(params), Some(change)) = (params.as_object_mut(), change.as_object()) {
            params.extend(change.clone());
        }
        if self.params["draft"] == true {
            if self.resolving_draft() {
                return;
            }
            self.draft_pick = Some(self.params["from"].clone());
        }
        if close {
            self.open = None;
        } else if let Some(picker) = self.open.as_mut() {
            picker.flyout = None;
        }
        match self.host.clone() {
            PickerHost::Settings(store) => {
                let shown = self.machine.clone();
                let call = Call {
                    store: &store,
                    machine: self.machine.as_deref(),
                    path: self.config.endpoint,
                    params,
                    timeout: CALL_TIMEOUT,
                    notice: Some(Notice::new(&store, self.machine.as_deref(), cx)),
                };
                send(
                    cx.weak_entity(),
                    call,
                    // Its answer is the other computer's once the page shows another one.
                    move |page| page.machine == shown,
                    Self::picked,
                    cx,
                );
            }
            PickerHost::Window(_) => {
                let this = cx.weak_entity();
                self.ask(
                    self.config.endpoint,
                    params,
                    CALL_TIMEOUT,
                    move |result, cx| {
                        let _ = this.update(cx, |page, cx| {
                            page.picked(result, cx);
                            cx.notify();
                        });
                    },
                    cx,
                );
            }
        }
        cx.notify();
    }

    fn picked(&mut self, result: Result<Value, String>, cx: &mut Context<Self>) {
        let previous = self.draft_pick.take();
        match result {
            Ok(answer) => {
                if self.open.is_some() {
                    if answer["menu"].is_object() {
                        self.apply_menu(&answer);
                    } else {
                        self.refresh(cx);
                    }
                }
                let mut answer = answer;
                if let Some(previous) = previous
                    && let Some(row) = answer.as_object_mut()
                {
                    row.insert("draftFrom".into(), previous);
                }
                cx.emit(ModelPickerEvent::Picked(answer));
            }
            Err(error) => {
                // The knob goes back to the level that is really saved.
                if let Some(picker) = self.open.as_mut() {
                    picker.browsed_effort = None;
                }
                cx.emit(ModelPickerEvent::Failed(error));
            }
        }
    }

    fn pick_row(&mut self, index: usize, keyboard: bool, cx: &mut Context<Self>) {
        let Some(picker) = self.open.as_ref() else {
            return;
        };
        let Some(row) = rows(&picker.menu).get(index) else {
            return;
        };
        let effort = picker
            .browsed_effort
            .clone()
            .filter(|effort| offers_effort(row, effort))
            .or_else(|| {
                keyboard
                    .then(|| row["effort"].as_str().map(str::to_owned))
                    .flatten()
            });
        let mut change = json!({ "key": row["key"] });
        if let Some(effort) = effort.filter(|effort| !effort.is_empty()) {
            change["effort"] = json!(effort);
        }
        self.pick(change, true, cx);
    }

    fn picker_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let Some(picker) = self.open.as_mut() else {
            return;
        };
        let count = rows(&picker.menu).len();
        match event.keystroke.key.as_str() {
            "escape" => {
                cx.stop_propagation();
                if EffortDrag::cancel(&picker.effort_drag, cx) {
                    cx.notify();
                    return;
                }
                if picker.flyout.take().is_none() {
                    self.close_picker(cx);
                }
            }
            "up" | "down" if count > 0 => {
                cx.stop_propagation();
                let forward = event.keystroke.key == "down";
                picker.active = if picker.highlighted().is_none() {
                    0
                } else if forward {
                    (picker.active + 1).min(count - 1)
                } else {
                    picker.active.saturating_sub(1)
                };
                picker.reached = true;
                picker.browsed_effort = None;
                picker.scroll.scroll_to_item(picker.active);
            }
            // The saved model isn't drawn: its own level moves, and no row is reached.
            "left" | "right" if picker.highlighted().is_none() => {
                cx.stop_propagation();
                if let Some(setting) = traits(&picker.menu)
                    .iter()
                    .find(|setting| setting["id"] == "effort")
                {
                    let choices = &setting["choices"];
                    let current = setting_level(choices, picker.browsed_effort.as_deref());
                    let levels = json!({ "efforts": choices });
                    if let Some(next) =
                        step_effort(&levels, &current, event.keystroke.key == "right")
                    {
                        picker.browsed_effort = Some(next);
                    }
                }
            }
            "left" | "right" if count > 0 => {
                cx.stop_propagation();
                picker.reached = true;
                let row = &rows(&picker.menu)[picker.active];
                let current = picker
                    .browsed_effort
                    .clone()
                    .unwrap_or_else(|| row["effort"].as_str().unwrap_or_default().to_owned());
                if let Some(next) = step_effort(row, &current, event.keystroke.key == "right") {
                    picker.browsed_effort = Some(next);
                }
            }
            "enter" if picker.highlighted().is_none() => {
                cx.stop_propagation();
                if let Some(level) = picker.browsed_effort.clone() {
                    self.pick(
                        json!({ "trait": { "id": "effort", "value": level } }),
                        true,
                        cx,
                    );
                }
            }
            "enter" if count > 0 => {
                cx.stop_propagation();
                let index = picker.active;
                self.pick_row(index, true, cx);
            }
            _ => return,
        }
        cx.notify();
    }

    /// Fetch latest models at the right end of the search row, as in the chat's picker
    /// (native_chat/option_menu/model_menu/render.rs `render_model_refresh`): the core's `refresh`
    /// says whether the open tab's agent can be read again and the tooltip.
    ///
    /// CDXC:AgentProviders 2026-12-22 DECISION:
    /// User, about Settings > Agents > Claude > Default model: "i don't see the refresh button here and i dont see opus 5.6 here after it came out pls fix". Every Settings model picker shows the chat picker's Fetch latest models button, in the same place and look, and it really re-reads the list.
    fn render_refresh(
        &self,
        menu: &Value,
        tones: &Tones,
        in_search_row: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let refresh = menu["refresh"].as_object()?;
        let agent = menu["tab"].as_str()?.to_string();
        let available = refresh.get("available") == Some(&Value::Bool(true));
        let busy = self
            .open
            .as_ref()
            .is_some_and(|picker| picker.refreshing.is_some());
        let tooltip: SharedString = if busy {
            ghostex_i18n::tr(ghostex_gx_chat_core::menus::picker::refresh::REFRESH_BUSY_TOOLTIP)
                .into()
        } else {
            let tooltip = refresh.get("tooltip").and_then(Value::as_str);
            ghostex_i18n::tr(tooltip.unwrap_or_default())
                .to_owned()
                .into()
        };
        let icon = svg().size(px(14.0)).text_color(if available {
            tones.muted
        } else {
            tones.muted.opacity(0.4)
        });
        let icon = if busy {
            icon.path("titlebar/loader2.svg")
                .with_throttled_animation(
                    SharedString::from(format!("{}-refresh-spinner", self.config.id)),
                    Duration::from_millis(900),
                    |svg, delta| {
                        svg.with_transformation(gpui::Transformation::rotate(gpui::radians(
                            delta * std::f32::consts::TAU,
                        )))
                    },
                )
                .into_any_element()
        } else {
            icon.path("titlebar/refresh.svg").into_any_element()
        };
        let hover = tones.ink(0.08);
        Some(
            div()
                .id(SharedString::from(format!("{}-refresh", self.config.id)))
                .role(gpui::Role::Button)
                .aria_label(tooltip.clone())
                .flex_shrink_0()
                .size(px(if in_search_row {
                    SEARCH_HEIGHT - 8.0
                } else {
                    32.0
                }))
                .when(in_search_row, |button| button.mr(px(-4.0)))
                .rounded(px(ITEM_RADIUS))
                .flex()
                .items_center()
                .justify_center()
                .when(available && !busy, |button| {
                    button
                        .cursor_pointer()
                        .hover(move |style| style.bg(hover))
                        .on_click(cx.listener(move |page, _, _, cx| {
                            cx.stop_propagation();
                            page.fetch_latest(agent.clone(), cx);
                        }))
                })
                .tooltip(move |window, cx| {
                    crate::app::screenshot_mode::tooltip(tooltip.clone()).build(window, cx)
                })
                .child(icon)
                .into_any_element(),
        )
    }

    fn render_picker(
        &mut self,
        p: &SettingsPalette,
        trigger: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tones = Tones::new(p);
        let light = p.light;
        let Some(picker) = self.open.as_ref() else {
            return div().into_any_element();
        };
        let viewport = window.viewport_size();
        // Under the chevron of a full-width line.
        let card_x = if self.line.is_some() {
            trigger.right() - px(CARD_WIDTH)
        } else {
            trigger.origin.x
        };
        // The card's left edge as `snap_to_window_with_margin` below leaves it.
        let edge = px(WINDOW_MARGIN);
        let card_left = card_x.min(viewport.width - px(CARD_WIDTH) - edge).max(edge);
        let place = side_list_place(
            card_left,
            card_left + px(CARD_WIDTH),
            px(FLYOUT_WIDTH),
            edge,
            viewport.width - edge,
            px(FLYOUT_GAP),
        );
        let menu = picker.menu.clone();
        let mut card = div()
            .id(SharedString::from(format!("{}-picker", self.config.id)))
            .track_focus(&picker.focus)
            .w(px(CARD_WIDTH))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .rounded(px(CARD_RADIUS))
            .border_1()
            .border_color(tones.ink(0.12))
            .bg(tones.surface)
            .shadow_lg()
            .overflow_hidden()
            .text_size(px(13.0))
            .text_color(tones.text)
            .on_key_down(
                cx.listener(|page, event: &KeyDownEvent, _, cx| page.picker_key(event, cx)),
            );
        if let Some(extra) = self.config.extra.as_ref().filter(|_| self.show_extra) {
            card = card.child(self.render_extra(extra, "extra", &tones, picker.extra_selected, cx));
        }
        if menu.is_object() {
            card = card
                .child(self.render_tabs(&menu, &tones, light, cx))
                .when(menu["searchEnabled"] == true, |card| {
                    card.child(
                        div()
                            .flex_shrink_0()
                            .h(px(SEARCH_HEIGHT))
                            .px(px(10.0))
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .border_b_1()
                            .border_color(tones.ink(0.08))
                            .child(
                                svg()
                                    .path("titlebar/search.svg")
                                    .size(px(13.0))
                                    .flex_shrink_0()
                                    .text_color(tones.muted),
                            )
                            .child(
                                div().flex_1().min_w_0().child(
                                    Input::new(&picker.search)
                                        .with_size(ComponentSize::Small)
                                        .appearance(false)
                                        .bordered(false)
                                        .focus_bordered(false)
                                        .w_full()
                                        .px(px(0.0))
                                        .py(px(0.0))
                                        .text_size(px(13.0))
                                        .text_color(tones.text),
                                ),
                            )
                            .children(self.render_refresh(&menu, &tones, true, cx)),
                    )
                })
                .children(picker.fetch_error.clone().map(|error| {
                    div()
                        .id(SharedString::from(format!(
                            "{}-fetch-error",
                            self.config.id
                        )))
                        .role(gpui::Role::Alert)
                        .aria_label(error.clone())
                        .flex_shrink_0()
                        .px(px(12.0))
                        .py(px(8.0))
                        .border_b_1()
                        .border_color(tones.ink(0.08))
                        .text_size(px(12.0))
                        .text_color(hsla(p.destructive))
                        .child(error)
                }))
                .child(self.render_rows(&menu, &tones, light, cx))
                .child(self.render_bottom_line(&menu, &tones, window, cx))
                .children(self.render_actions(&tones, cx));
        } else {
            card = card.child(
                div()
                    .h(px(LIST_HEIGHT))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(tones.muted)
                    .child(ghostex_i18n::tr("Loading models…")),
            );
        }
        let flyout = picker
            .flyout
            .and_then(|index| traits(&menu).get(index).cloned())
            .map(|setting| self.render_flyout(&setting, &tones, cx));
        let flyout_frame = picker.flyout_frame.clone();
        let below = trigger.origin.y + trigger.size.height + px(4.0);
        let opens_above = viewport.height - below < px(420.0) && trigger.origin.y > px(420.0);
        let position = if opens_above {
            point(card_x, trigger.origin.y - px(4.0))
        } else {
            point(card_x, below)
        };
        let trigger_frame = trigger;
        // Issue #1569: without `occlude` a click on a row also reached the next row's button
        // under the card, so each pick opened the next picker.
        // The side list hangs off the card out of the layout: in a row with it, the two were
        // snapped into the window together and the list pushed the card aside.
        let pressed_flyout = flyout_frame.clone();
        let content = div()
            .relative()
            .occlude()
            .on_children_prepainted(capture_child_bounds(flyout_frame, 1))
            .on_mouse_down_out(cx.listener(move |page, event: &MouseDownEvent, _, cx| {
                if trigger_frame.contains(&event.position)
                    || pressed_flyout
                        .get()
                        .is_some_and(|frame| frame.contains(&event.position))
                {
                    return;
                }
                page.close_picker(cx);
            }))
            .child(card)
            .when_some(flyout, |this, flyout| {
                let flyout = div().absolute().occlude().child(flyout);
                this.child(match place {
                    SideListPlace::Left => flyout.top_0().left(px(-FLYOUT_WIDTH - FLYOUT_GAP)),
                    SideListPlace::Right => flyout.top_0().left(px(CARD_WIDTH + FLYOUT_GAP)),
                    // Above the footer buttons, so the one it belongs to stays in view.
                    SideListPlace::Over => flyout
                        .right(px(FLYOUT_GAP))
                        .bottom(px(TRAIT_ROW_HEIGHT + 10.0 + FLYOUT_GAP)),
                })
            });
        deferred(
            anchored()
                .position_mode(AnchoredPositionMode::Window)
                .position(position)
                .anchor(if opens_above {
                    gpui::Anchor::BottomLeft
                } else {
                    gpui::Anchor::TopLeft
                })
                .snap_to_window_with_margin(px(WINDOW_MARGIN))
                .child(content),
        )
        .with_priority(self.priority)
        .into_any_element()
    }

    /// A row at the card's top (Autopilot's "Automatic", the Quick tasks model's "Off" and
    /// "Custom command"); `slot` keeps its element id unique.
    fn render_extra(
        &self,
        extra: &ExtraRow,
        slot: &str,
        tones: &Tones,
        selected: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let hover = tones.ink(0.05);
        let change = extra.change.clone();
        div()
            .flex_shrink_0()
            .p(px(4.0))
            .border_b_1()
            .border_color(tones.ink(0.08))
            .child(
                div()
                    .id(SharedString::from(format!("{}-{slot}", self.config.id)))
                    .role(gpui::Role::MenuItemRadio)
                    .aria_label(extra.label)
                    .px(px(8.0))
                    .py(px(4.0))
                    .rounded(px(ITEM_RADIUS))
                    .border_1()
                    .border_color(if selected {
                        tones.ink(0.09)
                    } else {
                        gpui::transparent_black()
                    })
                    .when(selected, |row| row.bg(tones.ink(0.11)))
                    .when(!selected, |row| row.hover(move |style| style.bg(hover)))
                    .cursor_pointer()
                    .on_click(
                        cx.listener(move |page, _, _, cx| page.pick(change.clone(), true, cx)),
                    )
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .child(ghostex_i18n::tr(extra.label)),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(tones.muted)
                            .child(ghostex_i18n::tr(extra.detail)),
                    ),
            )
            .into_any_element()
    }

    fn render_actions(&self, tones: &Tones, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.actions.is_empty() {
            return None;
        }
        let hover = tones.ink(0.05);
        let mut list = div()
            .flex_shrink_0()
            .p(px(4.0))
            .border_t_1()
            .border_color(tones.ink(0.08));
        for action in self.actions.iter().copied() {
            list = list.child(
                div()
                    .id(SharedString::from(format!(
                        "{}-{}",
                        self.config.id, action.id
                    )))
                    .role(gpui::Role::MenuItem)
                    .aria_label(ghostex_i18n::tr(action.label))
                    .h(px(TRAIT_ROW_HEIGHT))
                    .px(px(8.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .rounded(px(ITEM_RADIUS))
                    .hover(move |style| style.bg(hover))
                    .cursor_pointer()
                    .on_click(cx.listener(move |page, _, _, cx| {
                        cx.stop_propagation();
                        page.close_picker(cx);
                        cx.emit(ModelPickerEvent::Action(action.id));
                    }))
                    .child(
                        svg()
                            .path(action.icon)
                            .size(px(14.0))
                            .flex_shrink_0()
                            .text_color(tones.muted),
                    )
                    .child(ghostex_i18n::tr(action.label)),
            );
        }
        Some(list.into_any_element())
    }

    fn render_tabs(
        &self,
        menu: &Value,
        tones: &Tones,
        light: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut bar = div()
            .flex_shrink_0()
            .h(px(BAR_HEIGHT))
            .px(px(4.0))
            .border_b_1()
            .border_color(tones.ink(0.08))
            .flex()
            .items_center()
            .gap(px(2.0));
        for (index, tab) in menu["tabs"].as_array().into_iter().flatten().enumerate() {
            let active = tab["active"] == true;
            let id = tab["id"].as_str().unwrap_or_default().to_owned();
            let name = tab["name"].as_str().unwrap_or_default();
            // The other tabs carry an agent's name.
            let name = if id == MODEL_MENU_FAVORITES_TAB {
                ghostex_i18n::tr(name).to_owned()
            } else {
                name.to_owned()
            };
            let hover = tones.ink(0.06);
            let icon = match tab["icon"].as_str() {
                Some(icon) => agent_logo(icon, light).size(px(16.0)),
                None => svg()
                    .path("titlebar/star-filled.svg")
                    .size(px(15.0))
                    .text_color(if active { tones.text } else { tones.muted }),
            };
            let underline = tones.text;
            bar = bar.child(
                div()
                    .id(("model-picker-tab", index))
                    .role(gpui::Role::Tab)
                    .aria_label(name.clone())
                    .relative()
                    .size(px(32.0))
                    .rounded(px(ITEM_RADIUS))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .when(!active, |tab| tab.hover(move |style| style.bg(hover)))
                    .tooltip(move |window, cx| {
                        crate::app::screenshot_mode::tooltip(name.clone()).build(window, cx)
                    })
                    .on_click(cx.listener(move |page, _, _, cx| {
                        if let Some(picker) = page.open.as_mut() {
                            picker.tab = Some(id.clone());
                            picker.legacy_open = false;
                            picker.flyout = None;
                            picker.fetch_error = None;
                        }
                        page.refresh(cx);
                    }))
                    .child(icon.opacity(if active { 1.0 } else { 0.72 }))
                    .when(active, |tab| {
                        tab.child(
                            div()
                                .absolute()
                                .bottom(px(-4.0))
                                .left(px(6.0))
                                .right(px(6.0))
                                .h(px(2.0))
                                .rounded(px(1.0))
                                .bg(underline),
                        )
                    }),
            );
        }
        // On a tab too short for the search row, Fetch latest models sits at the tab row's right
        // end, before the "+" (CDXC:AgentProviders 2026-12-22 in native_chat's model_menu/render.rs
        // `refresh_in_tab_row`).
        let refresh = (menu["searchEnabled"] != true)
            .then(|| self.render_refresh(menu, tones, false, cx))
            .flatten();
        // Only the Settings window can open Settings > Agents in its place.
        let adds = match &self.host {
            PickerHost::Settings(store) if menu["addAgent"] == true => Some(store.clone()),
            _ => None,
        };
        if refresh.is_some() || adds.is_some() {
            bar = bar.child(div().flex_1());
        }
        bar = bar.children(refresh);
        if let Some(store) = adds {
            let hover = tones.ink(0.06);
            bar = bar.child(
                div()
                    .id("model-picker-add-agent")
                    .role(gpui::Role::Button)
                    .aria_label(crate::app::window::native_modal_kit::tr_text("Add agents"))
                    .size(px(32.0))
                    .rounded(px(ITEM_RADIUS))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(move |style| style.bg(hover))
                    .tooltip(|window, cx| {
                        crate::app::screenshot_mode::tooltip(ghostex_i18n::tr(
                            "Add agents in Settings > Agents",
                        ))
                        .build(window, cx)
                    })
                    .on_click(cx.listener(move |page, _, _, cx| {
                        page.open = None;
                        cx.notify();
                        store.update(cx, |store, cx| {
                            store.set_active_tab(SettingsTabId::Agents, cx)
                        });
                    }))
                    .child(
                        svg()
                            .path("titlebar/plus.svg")
                            .size(px(15.0))
                            .text_color(tones.muted),
                    ),
            );
        }
        bar.into_any_element()
    }

    fn render_row(
        &self,
        index: usize,
        row: &Value,
        active: bool,
        tones: &Tones,
        light: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let label = row["label"].as_str().unwrap_or_default().to_owned();
        let selected = row["selected"] == true;
        let favorite = row["favorite"] == true;
        let key = row["key"].as_str().unwrap_or_default().to_owned();
        let star_hover = tones.ink(0.08);
        let row_hover = tones.ink(0.05);
        let body = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(8.0))
            .when(row["showAgent"] == true, |body| {
                body.child(
                    agent_logo(row["icon"].as_str().unwrap_or_default(), light).size(px(14.0)),
                )
            })
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.5))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .child(label.clone()),
            );
        let item = div()
            .id(("model-picker-row", index))
            .role(gpui::Role::MenuItemRadio)
            .aria_label(label)
            .px(px(8.0))
            .py(px(4.0))
            .rounded(px(ITEM_RADIUS))
            .flex()
            .items_center()
            .gap(px(10.0))
            .border_1()
            .border_color(if selected {
                tones.ink(0.09)
            } else {
                gpui::transparent_black()
            })
            .when(selected, |item| item.bg(tones.ink(0.11)))
            .when(active && !selected, |item| item.bg(tones.ink(0.05)))
            .cursor_pointer()
            // Pointing only tints a row, as in the chat's picker. It used to move the highlight, and
            // the way down to the slider crosses other rows: the level was then held for the last one
            // crossed, and never saved for the model in use.
            .when(!selected, |item| {
                item.hover(move |style| style.bg(row_hover))
            })
            .on_click(cx.listener(move |page, _, _, cx| page.pick_row(index, false, cx)))
            .child(body)
            .child(
                div()
                    .id(("model-picker-star", index))
                    .role(gpui::Role::Button)
                    .aria_label(crate::app::window::native_modal_kit::tr_text(if favorite {
                        "Remove star"
                    } else {
                        "Star"
                    }))
                    .flex_shrink_0()
                    .size(px(22.0))
                    .rounded(px(ITEM_RADIUS))
                    .flex()
                    .items_center()
                    .justify_center()
                    .hover(move |style| style.bg(star_hover))
                    .on_click(cx.listener(move |page, _, _, cx| {
                        cx.stop_propagation();
                        crate::app::gx_chat::toggle_model_favorite(&key);
                        page.refresh(cx);
                    }))
                    .child(
                        svg()
                            .path(if favorite {
                                "titlebar/star-filled.svg"
                            } else {
                                "titlebar/star.svg"
                            })
                            .size(px(13.0))
                            .text_color(if favorite { tones.star } else { tones.muted }),
                    ),
            );
        div().pb(px(2.0)).child(item).into_any_element()
    }

    fn render_legacy_toggle(
        &self,
        legacy: &Value,
        tones: &Tones,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = legacy["open"] == true;
        let hover = tones.ink(0.05);
        let label = format!(
            "{} ({})",
            ghostex_i18n::tr(legacy["label"].as_str().unwrap_or("Legacy models")),
            legacy["count"].as_u64().unwrap_or(0)
        );
        div()
            .id("model-picker-legacy")
            .role(gpui::Role::Button)
            .aria_expanded(open)
            .h(px(26.0))
            .px(px(8.0))
            .mb(px(2.0))
            .rounded(px(ITEM_RADIUS))
            .flex()
            .items_center()
            .gap(px(6.0))
            .text_size(px(12.0))
            .text_color(tones.muted)
            .cursor_pointer()
            .hover(move |style| style.bg(hover))
            .on_click(cx.listener(move |page, _, _, cx| {
                if let Some(picker) = page.open.as_mut() {
                    picker.legacy_open = !open;
                }
                page.refresh(cx);
            }))
            .child(
                svg()
                    .path(if open {
                        "titlebar/chevron-down.svg"
                    } else {
                        "titlebar/chevron-right.svg"
                    })
                    .size(px(12.0))
                    .text_color(tones.muted),
            )
            .child(label)
            .into_any_element()
    }

    fn render_rows(
        &self,
        menu: &Value,
        tones: &Tones,
        light: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(picker) = self.open.as_ref() else {
            return div().into_any_element();
        };
        let active = picker.highlighted();
        let all = rows(menu);
        let mut list = div()
            .id("model-picker-list")
            .h(px(LIST_HEIGHT))
            .overflow_y_scroll()
            .track_scroll(&picker.scroll)
            .p(px(4.0));
        let legacy = menu["legacy"].is_object().then(|| menu["legacy"].clone());
        let fold_at = legacy
            .as_ref()
            .filter(|legacy| legacy["open"] == true)
            .map(|_| {
                all.iter()
                    .position(|row| row["legacy"] == true)
                    .unwrap_or(all.len())
            });
        for (index, row) in all.iter().enumerate() {
            if Some(index) == fold_at
                && let Some(legacy) = legacy.as_ref()
            {
                list = list.child(self.render_legacy_toggle(legacy, tones, cx));
            }
            list = list.child(self.render_row(index, row, Some(index) == active, tones, light, cx));
        }
        if fold_at == Some(all.len())
            && let Some(legacy) = legacy.as_ref()
        {
            list = list.child(self.render_legacy_toggle(legacy, tones, cx));
        }
        if all.is_empty() {
            let empty_text = if let Some(hint) = self.no_agent_hint
                && menu["query"].as_str().unwrap_or_default().trim().is_empty()
                && menu["tabs"].as_array().is_some_and(|tabs| {
                    tabs.iter().all(|tab| tab["id"] == MODEL_MENU_FAVORITES_TAB)
                }) {
                ghostex_i18n::tr(hint)
            } else {
                ghostex_i18n::tr(menu["emptyText"].as_str().unwrap_or("No models"))
            };
            list = list.child(
                div()
                    .px(px(8.0))
                    .py(px(24.0))
                    .text_center()
                    .text_color(tones.muted)
                    .child(empty_text.to_owned()),
            );
        }
        let pinned = legacy
            .filter(|legacy| legacy["open"] != true)
            .map(|legacy| {
                div()
                    .flex_shrink_0()
                    .px(px(4.0))
                    .child(self.render_legacy_toggle(&legacy, tones, cx))
            });
        div()
            .flex()
            .flex_col()
            .child(list)
            .when_some(pinned, |this, pinned| this.child(pinned))
            .into_any_element()
    }

    /// The highlighted row's level: where Left, Right or the slider put it, else its own.
    fn shown_effort(&self, menu: &Value) -> Option<(Value, String)> {
        let picker = self.open.as_ref()?;
        let row = rows(menu).get(picker.highlighted()?)?;
        let level = picker
            .browsed_effort
            .clone()
            .filter(|level| offers_effort(row, level))
            .or_else(|| row["effort"].as_str().map(str::to_owned))?;
        offers_effort(row, &level).then(|| (row["efforts"].clone(), level))
    }

    /// The slider was let go: the model in use takes the level at once, another highlighted model
    /// takes it along when it is picked.
    fn set_effort(&mut self, value: String, cx: &mut Context<Self>) {
        let Some(picker) = self.open.as_mut() else {
            return;
        };
        let in_use = picker
            .highlighted()
            .and_then(|index| rows(&picker.menu).get(index))
            .is_none_or(|row| row["selected"] == true);
        picker.browsed_effort = Some(value.clone());
        if in_use {
            self.pick(
                json!({ "trait": { "id": "effort", "value": value } }),
                false,
                cx,
            );
        }
        cx.notify();
    }

    /// The effort slider (following the highlighted row) with the other settings, Context Window
    /// mostly, as small buttons and the ⓘ with the keys: the chat picker's bottom line
    /// (CDXC:ModelPicker 2026-12-30 in native_chat/option_menu/model_menu/bottom_line.rs).
    fn render_bottom_line(
        &self,
        menu: &Value,
        tones: &Tones,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(picker) = self.open.as_ref() else {
            return div().into_any_element();
        };
        let list = traits(menu);
        let setting = list.iter().find(|setting| setting["id"] == "effort");
        let (choices, level) = self.shown_effort(menu).unwrap_or_else(|| {
            let on_another = picker
                .highlighted()
                .and_then(|index| rows(menu).get(index))
                .is_some_and(|row| row["selected"] != true);
            let choices = setting
                .filter(|_| !on_another)
                .map_or(Value::Null, |setting| setting["choices"].clone());
            let level = setting_level(&choices, picker.browsed_effort.as_deref());
            (choices, level)
        });
        let steps = EffortStep::from_choices(&choices);
        let current = steps.iter().position(|step| step.value == level);
        let values: Vec<String> = steps.iter().map(|step| step.value.clone()).collect();
        let page = cx.weak_entity();
        let slider = effort_slider(
            SharedString::from(format!("{}-effort", self.config.id)),
            steps,
            current,
            ghostex_i18n::tr("Default"),
            &picker.effort_drag,
            EffortLook {
                text: tones.text,
                muted: tones.muted,
                ink: tones.ink(1.0),
                scale: 1.0,
                disabled: false,
                takes_focus: false,
            },
            Rc::new(move |index, _, _, cx| {
                let Some(value) = values.get(index).cloned() else {
                    return;
                };
                let _ = page.update(cx, |page, cx| page.set_effort(value, cx));
            }),
            window,
            cx,
        );
        let mut line = div()
            .flex_shrink_0()
            .h(px(TRAIT_ROW_HEIGHT + 10.0))
            .border_t_1()
            .border_color(tones.ink(0.08))
            .pl(px(12.0))
            .pr(px(6.0))
            .flex()
            .items_center()
            .gap(px(3.0))
            .text_size(px(12.0))
            .child(slider);
        let hover = tones.ink(0.08);
        for (index, setting) in list.iter().enumerate() {
            if setting["id"] == "effort" {
                continue;
            }
            let label = setting["label"].as_str().unwrap_or_default().to_owned();
            let value = setting["valueLabel"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            let disabled = setting["disabled"] == true;
            let lit = picker.flyout == Some(index);
            line = line.child(
                div()
                    .id(("model-picker-setting", index))
                    .role(gpui::Role::MenuItem)
                    .aria_label(format!("{label}: {value}"))
                    .aria_expanded(lit)
                    .flex_shrink_0()
                    .h(px(26.0))
                    .px(px(6.0))
                    .flex()
                    .items_center()
                    .rounded(px(ITEM_RADIUS))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .opacity(if disabled { 0.42 } else { 1.0 })
                    .when(lit, |button| button.bg(tones.ink(0.11)))
                    .when(!disabled, |button| {
                        button
                            .cursor_pointer()
                            .when(!lit, |button| button.hover(move |style| style.bg(hover)))
                            .on_click(cx.listener(move |page, _, _, cx| {
                                if let Some(picker) = page.open.as_mut() {
                                    picker.flyout = (picker.flyout != Some(index)).then_some(index);
                                }
                                cx.notify();
                            }))
                    })
                    .tooltip(move |window, cx| {
                        crate::app::screenshot_mode::tooltip(ghostex_i18n::tr(&label).to_owned())
                            .build(window, cx)
                    })
                    .child(value),
            );
        }
        line.child(self.render_help(menu, tones)).into_any_element()
    }

    /// The ⓘ at the end of the line: the card's icons, then its keys (`icons_and_keys`).
    fn render_help(&self, menu: &Value, tones: &Tones) -> AnyElement {
        let mut icons = vec![HelpIcon::new(
            "titlebar/star.svg",
            ghostex_i18n::tr("Favorite"),
        )];
        if menu["refresh"].is_object() {
            icons.push(HelpIcon::new(
                "titlebar/refresh.svg",
                ghostex_i18n::tr("Fetch models"),
            ));
        }
        if menu["addAgent"] == true {
            icons.push(HelpIcon::new(
                "titlebar/plus.svg",
                ghostex_i18n::tr("Add agents"),
            ));
        }
        let keys = vec![
            HelpKey::new(&["up", "down"], ghostex_i18n::tr("Model")),
            HelpKey::new(&["left", "right"], ghostex_i18n::tr("Effort")),
            HelpKey::new(&["enter"], ghostex_i18n::tr("Use it")),
        ];
        let look = HelpLook {
            text: tones.text,
            muted: tones.muted,
            ink: tones.ink(1.0),
            scale: 1.0,
            mac: cfg!(target_os = "macos"),
        };
        let hover = tones.ink(0.08);
        div()
            .id(SharedString::from(format!("{}-help", self.config.id)))
            .aria_label(icons_and_keys_spoken(&icons, &keys, look.mac))
            .flex_shrink_0()
            .size(px(26.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(ITEM_RADIUS))
            .hover(move |style| style.bg(hover))
            .tooltip(icons_and_keys(icons, keys, look))
            .child(
                svg()
                    .path("titlebar/info-circle.svg")
                    .size(px(14.0))
                    .flex_shrink_0()
                    .text_color(tones.muted),
            )
            .into_any_element()
    }

    /// A footer button's side list: its values, the current one checked. `side_list_place`
    /// (native_modal_kit/side_list.rs, with the user's words) says which side it opens on.
    fn render_flyout(&self, setting: &Value, tones: &Tones, cx: &mut Context<Self>) -> AnyElement {
        let id = setting["id"].as_str().unwrap_or_default().to_owned();
        let mut list = div()
            .id("model-picker-flyout")
            .w(px(FLYOUT_WIDTH))
            .flex_shrink_0()
            .p(px(4.0))
            .rounded(px(CARD_RADIUS))
            .border_1()
            .border_color(tones.ink(0.12))
            .bg(tones.surface)
            .shadow_lg()
            .text_size(px(12.5))
            .text_color(tones.text)
            .children(side_list_intro(setting, tones.muted, 1.0).map(|intro| intro.pt(px(6.0))));
        for (index, choice) in setting["choices"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            let selected = choice["selected"] == true;
            let value = choice["value"].as_str().unwrap_or_default().to_owned();
            let hover = tones.ink(0.05);
            let id = id.clone();
            list = list
                .children(side_list_divider(choice, tones.ink(0.1), 1.0))
                .child(
                    div()
                        .id(("model-picker-choice", index))
                        .role(gpui::Role::MenuItemRadio)
                        .aria_label(side_list_choice_spoken(choice))
                        .min_h(px(28.0))
                        .when(choice["description"].is_string(), |row| row.py(px(5.0)))
                        .px(px(8.0))
                        .rounded(px(ITEM_RADIUS))
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .cursor_pointer()
                        .when(selected, |row| row.bg(tones.ink(0.11)))
                        .when(!selected, |row| row.hover(move |style| style.bg(hover)))
                        .on_click(cx.listener(move |page, _, _, cx| {
                            page.pick(json!({ "trait": { "id": id, "value": value } }), false, cx)
                        }))
                        .child(side_list_choice_words(
                            index,
                            choice,
                            tones.muted,
                            tones.ink(0.08),
                            1.0,
                        ))
                        .when(selected, |row| {
                            row.child(
                                svg()
                                    .path("titlebar/check.svg")
                                    .flex_shrink_0()
                                    .size(px(13.0))
                                    .text_color(tones.muted),
                            )
                        }),
                );
        }
        list.into_any_element()
    }
}

impl Render for ModelPickerField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(p) = self.palette else {
            return div().into_any_element();
        };
        let open = self.open.is_some();
        let label = self.label.clone();
        let p_copy = p;
        let line = self.line.clone();
        let no_room = line.as_ref().and_then(|line| line.no_room.clone());
        let greyed = no_room.is_some();
        let remove = line.as_ref().map(|line| match line.removes {
            true => self.line_remove(&p, line, cx),
            // Its room, so "No room" stands at one place in every list.
            false => div().flex_shrink_0().w(px(24.0)).into_any_element(),
        });
        let trigger = div()
            .id(SharedString::from(format!("{}-pick", self.config.id)))
            .role(gpui::Role::ComboBox)
            .aria_value(match &no_room {
                Some(no_room) => SharedString::from(format!("{label}, {no_room}")),
                None => label.clone().into(),
            })
            .aria_expanded(open)
            .max_w_full()
            .min_w_0()
            .px(px(12.0))
            .flex()
            .items_center()
            .gap(px(8.0))
            .map(|this| match &line {
                Some(line) => this
                    .w_full()
                    .h(px(PICKER_LINE_HEIGHT))
                    // Inside the list's own hairline.
                    .when(line.first, |this| {
                        this.rounded_t(px(MODAL_RADIUS_CONTROL - 1.0))
                    })
                    .when(line.last, |this| {
                        this.rounded_b(px(MODAL_RADIUS_CONTROL - 1.0))
                    })
                    .bg(hsla(if open { p.raised_hover } else { p.raised })),
                None => this
                    .w(px(self.width))
                    .h(px(CONTROL_HEIGHT))
                    .rounded(px(MODAL_RADIUS_CONTROL))
                    .border_1()
                    .border_color(hsla(if open { p.focus_border } else { p.hairline }))
                    .bg(hsla(p.raised)),
            })
            .text_size(px(14.0))
            .line_height(px(20.0))
            .text_color(hsla(if greyed { p.muted } else { p.foreground }))
            .cursor_pointer()
            .hover(move |this| this.bg(hsla(p_copy.raised_hover)))
            .on_click(cx.listener(move |page, _, window, cx| {
                if page.open.is_some() {
                    page.close_picker(cx);
                } else {
                    page.open_picker(window, cx);
                }
            }))
            .when_some(self.icon.clone(), |this, icon| {
                this.child(
                    agent_logo(&icon, p.light)
                        .size(px(16.0))
                        .when(greyed, |logo| logo.opacity(0.5)),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(match self.label_coming {
                        true => waiting_bar(&p, 124.0, 20.0).into_any_element(),
                        false => label.into_any_element(),
                    }),
            )
            .children(no_room.map(|no_room| {
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .text_size(px(12.0))
                    .text_color(hsla(p.muted))
                    .child(no_room)
            }))
            .children(remove)
            .child(settings_icon(icon::CHEVRON_DOWN, 16.0, p.muted).flex_shrink_0());
        if open && self.trigger.get().is_none() {
            // Opened before it was ever drawn (`open_now`): the card needs the button's place.
            cx.on_next_frame(window, |_, _, cx| cx.notify());
        }
        let popover = open
            .then(|| self.trigger.get())
            .flatten()
            .map(|bounds| self.render_picker(&p, bounds, window, cx));
        div()
            .map(|this| match &line {
                Some(_) => this.w_full(),
                None => this.flex_shrink_0().w(px(self.width)),
            })
            .max_w_full()
            .min_w_0()
            .on_children_prepainted(capture_child_bounds(self.trigger.clone(), 0))
            .child(trigger)
            .when_some(popover, |this, popover| this.child(popover))
            .into_any_element()
    }
}

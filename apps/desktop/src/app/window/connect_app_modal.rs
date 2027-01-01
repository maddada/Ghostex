//! "Use Ghostex in Another App" (Quick Access, Settings > Devices > Apps): pick the app, hand it
//! this computer's address, type the characters its sign-in page shows, then Approve.
//!
//! CDXC:OutsideApps 2026-12-30 DECISION:
//! The user, on the page "Ghostex in other apps": `"address": ["tunnel","own"]`, `"may-do": "start"` and "put everything that t3 has in pls not just the few u showed in the screen". So every app T3 Code offers has a tile here, the address comes from the built-in tunnel or is the user's own, and an app gets at most Start. It starts at the least: Look, and no project ticked.
//!
//! CDXC:OutsideApps 2027-01-01 DECISION:
//! The user, on a card that asked them to switch Tailscale Funnel on by hand: "this has to be part of the wizard we have for enabling grok bot if it's necessary please". So this is the one place for everything it takes: the app, the way in (way_in.rs, with Tailscale Funnel step by step), the code, what it may do, and whether it works. Settings > Devices > Apps draws the same thing in its page (`in_page`).
//! WHY the user types the characters instead of comparing them: a stranger who knows the address can start a sign-in too, and a code shown here could be theirs. gxserver only says who asks after the right characters.
//! SEE-ALSO: apps/desktop/src/app/connect_app_lifecycle.rs (opening it, the calls),
//! server/src/outside_apps/http.rs (what every call does and who may make it).

#[path = "connect_app_modal/way_in.rs"]
mod way_in;

use super::native_modal_kit::*;
use ghostex_gx_core::outside_apps::{Elsewhere, ITS_NOTICES, what_it_may};
use ghostex_i18n::{tr_args, tr_sent};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, Focusable as _, FontWeight,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Task, Window, div, px,
};
use gpui_component::input::InputState;
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::rc::Rc;
use std::time::Duration;

pub(crate) const CONNECT_APP_MODAL_WIDTH: f32 = 520.0;
pub(crate) const CONNECT_APP_MODAL_INITIAL_HEIGHT: f32 = 380.0;

const COPY_ICON: &str = "modals/settings/copy.svg";
const CHECK_ICON: &str = "modals/settings/check.svg";
const CODE_LENGTH: usize = 6;
const COPIED_FOR: Duration = Duration::from_millis(1600);
/// How long the window looks for the app's first call.
const USED_TRIES: usize = 900;
/// How long an approved app has to come for its sign-in before the window says so.
const FINISH_TRIES: usize = 60;
const FINISH_EVERY: Duration = Duration::from_millis(1000);

/// The levels, as gxserver names them and as the window says them.
const LEVELS: [(&str, &str); 3] = [
    ("look", "Only look"),
    ("send", "Send messages"),
    ("start", "Start chats"),
];

/// The first question for a connected app: the least it may do answers it.
const WHAT_TO_ASK: &str = "What is running in Ghostex?";

/// Why a call did nothing: gxserver's code and its sentence for the user.
#[derive(Clone, Debug)]
pub(crate) struct ConnectAppRefusal {
    pub(crate) code: String,
    pub(crate) message: String,
}

pub(crate) type ConnectAppAnswer = Result<Value, ConnectAppRefusal>;

/// `/api/outsideApps` with these params.
pub(crate) type ConnectAppCalls = Rc<dyn Fn(Value, &mut App) -> Task<ConnectAppAnswer>>;

/// The same calls for Settings > Devices > Apps, which draws this window in its page.
pub(crate) struct ConnectAppCallsInSettings(pub(crate) ConnectAppCalls);

impl gpui::Global for ConnectAppCallsInSettings {}

pub(crate) enum ConnectAppCommand {
    Copied,
    OpenUrl(String),
    /// Settings > Devices > Apps.
    OpenSettings,
    Closed,
}

pub(crate) type ConnectAppHost = Rc<dyn Fn(ConnectAppCommand, &mut App)>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Loading,
    Pick,
    /// Which way the app comes in.
    Way,
    /// What Tailscale Funnel still needs.
    Funnel,
    /// The way to this computer is being opened.
    Opening,
    /// The app gets the address; the window waits for the characters.
    Hand,
    /// The characters were right: who it is, and what it may do.
    Ask,
    /// Approved; the app fetches its sign-in.
    Finishing,
    Done,
}

/// The error, the own address' field, the level, "All projects", what is picked on how many other
/// computers, and Funnel's steps with whether the app has come.
type Shape = (
    Option<String>,
    bool,
    usize,
    bool,
    Elsewhere,
    usize,
    (Value, bool),
);

/// A refusal that the user can answer with one more button.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Offer {
    /// Another way cuts the connected apps off.
    MoveApps,
    /// The tunnel lost its address.
    NewAddress,
    /// The window ended (ten minutes, or too many wrong codes).
    StartAgain,
}

pub(crate) struct GpuiConnectAppWindow {
    calls: ConnectAppCalls,
    host: ConnectAppHost,
    /// Settings changes it with the theme.
    pub(crate) palette: ModalPalette,
    stage: Stage,
    /// gxserver's last whole answer (`service.rs` `read`).
    state: Value,
    /// The picked app's id.
    kind: String,
    window_id: Option<String>,
    /// Apps that come in again because the window switched the way on.
    lets_in_again: Vec<String>,
    code: String,
    /// Counts the changes of the code, so an answer to older characters is dropped.
    typed: u64,
    checking: bool,
    asked: Value,
    level: usize,
    all_projects: bool,
    projects: BTreeSet<String>,
    /// The user's other computers with their projects, once they said.
    computers: Vec<Value>,
    elsewhere: Elsewhere,
    connected: Option<String>,
    copied: Option<&'static str>,
    copied_count: u64,
    other_steps: bool,
    own_open: bool,
    own_address: Entity<InputState>,
    /// The way the user chose, as `openWindow` takes it.
    asked_way: Value,
    /// gxserver's last word on Tailscale Funnel, and the steps that were missing at first.
    funnel: Value,
    funnel_missing: Vec<&'static str>,
    /// Drawn in Settings' page, not in a window of its own.
    in_page: bool,
    busy: bool,
    error: Option<String>,
    offer: Option<Offer>,
    polling: Option<Task<()>>,
    fit: ModalScrollFit,
    /// What `fit` measured: see [`Self::shape`].
    fitted: Shape,
    focus_handle: FocusHandle,
}

impl GpuiConnectAppWindow {
    pub(crate) fn new(
        palette: ModalPalette,
        calls: ConnectAppCalls,
        host: ConnectAppHost,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);
        let own_address = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr_text("https://ghostex.example.com"))
        });
        let mut this = Self {
            calls,
            host,
            palette,
            stage: Stage::Loading,
            state: Value::Null,
            kind: String::new(),
            window_id: None,
            lets_in_again: Vec::new(),
            code: String::new(),
            typed: 0,
            checking: false,
            asked: Value::Null,
            level: 0,
            all_projects: false,
            projects: BTreeSet::new(),
            computers: Vec::new(),
            elsewhere: Elsewhere::default(),
            connected: None,
            copied: None,
            copied_count: 0,
            other_steps: false,
            own_open: false,
            own_address,
            asked_way: json!({}),
            funnel: Value::Null,
            funnel_missing: Vec::new(),
            in_page: false,
            busy: false,
            error: None,
            offer: None,
            polling: None,
            fit: ModalScrollFit::new(),
            fitted: Shape::default(),
            focus_handle,
        };
        // Another dialog over it, or the window manager, removes the window without its own close.
        cx.on_release(|this, cx| this.end_window(cx)).detach();
        this.load(window, cx);
        this
    }

    /// As a part of Settings' page.
    pub(crate) fn in_page(mut self) -> Self {
        self.in_page = true;
        self
    }

    // ---- calls -----------------------------------------------------------------------------------

    fn call(
        &mut self,
        params: Value,
        window: &mut Window,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, ConnectAppAnswer, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let answer = (self.calls)(params, cx);
        let calls = self.calls.clone();
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            let opened = answer.as_ref().ok().map(|state| text(&state["windowId"]));
            let told = this.update_in(cx, |this, window, cx| {
                done(this, answer, window, cx);
                cx.notify();
            });
            // Closed before gxserver said which sign-in it opened: nobody else would end that one.
            if let Some(id) = opened.filter(|id| told.is_err() && !id.is_empty()) {
                let cx: &mut gpui::AsyncApp = cx;
                cx.update(|cx| end_sign_in(&calls, id, cx));
            }
        })
        .detach();
        cx.notify();
    }

    fn refused(&mut self, refusal: ConnectAppRefusal) {
        self.offer = match refusal.code.as_str() {
            "movesApps" => Some(Offer::MoveApps),
            "addressLost" => Some(Offer::NewAddress),
            "windowClosed" => Some(Offer::StartAgain),
            _ => None,
        };
        self.error = Some(tr_sent(&refusal.message));
    }

    fn at(&mut self, stage: Stage) {
        self.stage = stage;
        self.fit = ModalScrollFit::new();
    }

    /// What makes the window fit itself to its content again: an error, the field for the own
    /// address and what the app may do have to be seen whole, not below the edge. The steps for
    /// doing it by hand scroll instead, as in Remote Setup (`ModalScrollFit`).
    fn shape(&self) -> Shape {
        (
            self.error.clone(),
            self.own_open,
            self.level,
            self.all_projects,
            self.elsewhere.clone(),
            self.computers.len(),
            (self.funnel.clone(), self.has_come()),
        )
    }

    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.error = None;
        self.call(
            json!({ "op": "read" }),
            window,
            cx,
            |this, answer, _, _| match answer {
                Ok(state) => {
                    this.state = state;
                    this.at(Stage::Pick);
                }
                Err(refusal) => this.refused(refusal),
            },
        );
    }

    fn pick(&mut self, kind: String, cx: &mut Context<Self>) {
        self.kind = kind;
        self.at(Stage::Way);
        cx.notify();
    }

    /// Opens the way (`params`: which one) and the window's ten minutes on gxserver. That ends the
    /// ones before, so the old address and code go at once, also when no new one comes.
    fn open(&mut self, params: Value, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.error = None;
        self.offer = None;
        self.end_window(cx);
        self.at(Stage::Opening);
        let mut params = params;
        params["op"] = json!("openWindow");
        self.call(params, window, cx, |this, answer, window, cx| {
            this.busy = false;
            match answer {
                Ok(state) => {
                    this.window_id = state["windowId"].as_str().map(str::to_string);
                    this.lets_in_again = strings(&state["letsInAgain"]);
                    this.state = state;
                    this.own_open = false;
                    this.set_code(String::new());
                    this.at(Stage::Hand);
                    this.focus_handle.focus(window, cx);
                    this.tell_picked(window, cx);
                    this.ask_computers(window, cx);
                }
                Err(refusal) => {
                    this.refused(refusal);
                    // Again the way it was before.
                    this.offer = this.offer.or(Some(Offer::StartAgain));
                }
            }
        });
    }

    fn end_window(&mut self, cx: &mut App) {
        if let Some(id) = self.window_id.take() {
            end_sign_in(&self.calls, id, cx);
        }
    }

    fn picked_params(&self) -> Value {
        let projects = if self.all_projects {
            json!("all")
        } else {
            json!(self.projects.iter().collect::<Vec<_>>())
        };
        json!({
            "op": "pick",
            "windowId": self.window_id,
            "kind": self.kind,
            "level": LEVELS[self.level].0,
            "projects": projects,
            "computers": self.elsewhere.params(),
        })
    }

    /// While the user is at the app: the answer takes as long as the slowest of them.
    fn ask_computers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ask = json!({ "op": "computers" });
        self.call(ask, window, cx, |this, answer, _, _| {
            // Without an answer there is this computer alone.
            if let Ok(answer) = answer {
                let computers = answer["computers"].as_array().cloned();
                this.computers = computers.unwrap_or_default();
            }
        });
    }

    /// What is picked, so gxserver knows it before the characters come.
    fn tell_picked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.call(self.picked_params(), window, cx, |this, answer, _, _| {
            if let Err(refusal) = answer {
                this.refused(refusal);
            }
        });
    }

    fn set_code(&mut self, code: String) {
        self.typed += 1;
        self.checking = false;
        self.code = code;
    }

    fn type_code(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.stage != Stage::Hand || self.checking || self.window_id.is_none() {
            return;
        }
        let mut code = self.code.clone();
        let typed = text.chars().filter(char::is_ascii_alphanumeric);
        code.extend(typed.map(|character| character.to_ascii_uppercase()));
        code.truncate(CODE_LENGTH);
        if code == self.code {
            return;
        }
        self.error = None;
        self.set_code(code);
        if self.code.len() == CODE_LENGTH {
            self.look(window, cx);
        }
        cx.notify();
    }

    fn look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.checking = true;
        let typed = self.typed;
        let params = json!({ "op": "look", "windowId": self.window_id, "code": self.code });
        self.call(params, window, cx, move |this, answer, _, _| {
            if this.typed != typed {
                return;
            }
            this.checking = false;
            match answer {
                Ok(asked) => {
                    this.asked = asked;
                    this.error = None;
                    this.at(Stage::Ask);
                }
                Err(refusal) => {
                    this.set_code(String::new());
                    this.refused(refusal);
                }
            }
        });
    }

    /// Approve sends what is picked first, then the yes: gxserver grants what it holds itself, so
    /// a yes never says more than the window showed.
    fn decide(&mut self, yes: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || (yes && !self.may_approve()) {
            return;
        }
        self.busy = true;
        self.error = None;
        let picked = self.picked_params();
        let decided = json!({
            "op": "decide", "windowId": self.window_id, "code": self.code, "yes": yes,
        });
        if !yes {
            // Said no: also when this doesn't arrive, closing the window ends the sign-in.
            (self.calls)(decided, cx).detach();
            return self.close(window, cx);
        }
        let before = self.app_ids();
        self.call(picked, window, cx, move |this, answer, window, cx| {
            if let Err(refusal) = answer {
                this.busy = false;
                return this.refused(refusal);
            }
            this.call(decided, window, cx, move |this, answer, window, cx| {
                this.busy = false;
                match answer {
                    Ok(_) => {
                        this.window_id = None;
                        this.at(Stage::Finishing);
                        this.wait_for_app(before, window, cx);
                    }
                    Err(refusal) => this.refused(refusal),
                }
            });
        });
    }

    fn app_ids(&self) -> BTreeSet<(String, i64)> {
        let apps = self.state["apps"].as_array().into_iter().flatten();
        apps.map(|app| (text(&app["id"]), app["connectedAtMs"].as_i64().unwrap_or(0)))
            .collect()
    }

    /// The app is connected once it fetched its sign-in, a moment after the yes.
    fn wait_for_app(
        &mut self,
        before: BTreeSet<(String, i64)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.polling = Some(cx.spawn_in(window, async move |this, cx| {
            for tried in 0..USED_TRIES {
                cx.background_executor().timer(FINISH_EVERY).await;
                let asked =
                    this.update_in(cx, |this, _, cx| (this.calls)(json!({ "op": "read" }), cx));
                let Ok(asked) = asked else { return };
                let answer = asked.await.ok();
                let ends = this.update_in(cx, |this, _, cx| {
                    if let Some(state) = answer {
                        this.state = state;
                    }
                    if this.connected.is_none() {
                        let new = this.app_ids().into_iter().find(|app| !before.contains(app));
                        let Some((id, _)) = new else {
                            return tried >= FINISH_TRIES;
                        };
                        this.connected = Some(id);
                        this.at(Stage::Done);
                    }
                    cx.notify();
                    this.has_come()
                });
                match ends {
                    Ok(false) => {}
                    Ok(true) => break,
                    Err(_) => return,
                }
            }
            let _ = this.update_in(cx, |this, _, cx| {
                if this.connected.is_some() {
                    return;
                }
                this.error = Some(
                    tr_text("The app didn't finish signing in. Start again there.").to_string(),
                );
                this.offer = Some(Offer::StartAgain);
                cx.notify();
            });
        }));
    }

    fn take_offer(&mut self, offer: Offer, window: &mut Window, cx: &mut Context<Self>) {
        match offer {
            Offer::MoveApps => {
                let mut params = self.asked_way.clone();
                params["moveApps"] = json!(true);
                self.open(params, window, cx);
            }
            Offer::StartAgain => {
                self.polling = None;
                // From the least again, as a new window.
                self.level = 0;
                self.all_projects = false;
                self.projects.clear();
                self.connected = None;
                self.open(self.asked_way.clone(), window, cx);
            }
            Offer::NewAddress => {
                if self.busy {
                    return;
                }
                self.busy = true;
                self.error = None;
                self.offer = None;
                self.call(
                    json!({ "op": "newAddress" }),
                    window,
                    cx,
                    |this, answer, window, cx| {
                        this.busy = false;
                        match answer {
                            Ok(_) => this.open(this.asked_way.clone(), window, cx),
                            Err(refusal) => this.refused(refusal),
                        }
                    },
                );
            }
        }
    }

    fn copy(&mut self, id: &'static str, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        (self.host)(ConnectAppCommand::Copied, cx);
        self.copied = Some(id);
        self.copied_count += 1;
        let count = self.copied_count;
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED_FOR).await;
            let _ = this.update(cx, |this, cx| {
                if this.copied_count == count {
                    this.copied = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn close_with(
        &mut self,
        command: ConnectAppCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.polling = None;
        self.end_window(cx);
        if !self.in_page {
            window.remove_window();
        }
        (self.host)(command, cx);
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_with(ConnectAppCommand::Closed, window, cx);
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let own_focused = (self.own_address.read(cx).focus_handle(cx)).is_focused(window);
        match key {
            "escape" => self.close(window, cx),
            "enter" if event.is_held => return,
            "enter" if own_focused => self.use_own_address(window, cx),
            "enter" if self.stage == Stage::Done => self.close(window, cx),
            // Never Approve: it takes a press on the button that says so.
            "enter" => return,
            _ if own_focused || self.stage != Stage::Hand => return,
            "backspace" => {
                let mut code = self.code.clone();
                code.pop();
                self.set_code(code);
                cx.notify();
            }
            "v" if event.keystroke.modifiers.secondary(cx) => {
                let pasted = cx.read_from_clipboard().and_then(|item| item.text());
                self.type_code(&pasted.unwrap_or_default(), window, cx);
            }
            _ => {
                let modifiers = event.keystroke.modifiers;
                if modifiers.control || modifiers.platform || modifiers.alt {
                    return;
                }
                let typed = event.keystroke.key_char.clone();
                self.type_code(&typed.unwrap_or_default(), window, cx);
            }
        }
        cx.stop_propagation();
    }

    // ---- what it says ----------------------------------------------------------------------------

    fn kind_row(&self) -> &Value {
        let kinds = self.state["kinds"].as_array();
        kinds
            .and_then(|kinds| kinds.iter().find(|row| row["id"] == self.kind.as_str()))
            .unwrap_or(&Value::Null)
    }

    /// The picked app's name; "the app" for one Ghostex has no tile for.
    fn app_name(&self) -> String {
        match self.kind.as_str() {
            "other" | "" => tr_text("the app").to_string(),
            _ => text(&self.kind_row()["name"]),
        }
    }

    fn may_approve(&self) -> bool {
        self.all_projects || !self.projects.is_empty() || !self.elsewhere.is_empty()
    }

    fn title(&self) -> String {
        let (kind, app) = (self.app_name(), text(&self.asked["name"]));
        match self.stage {
            Stage::Loading | Stage::Pick => tr_text("Use Ghostex in another app").to_string(),
            Stage::Way if self.kind == "other" => {
                tr_text("How should the app reach this computer?").to_string()
            }
            Stage::Way => tr_args("How should {name} reach this computer?", &[("name", &kind)]),
            Stage::Funnel => tr_text("Set up Tailscale Funnel").to_string(),
            Stage::Opening | Stage::Hand if self.kind == "other" => {
                tr_text("Connect another app").to_string()
            }
            Stage::Opening | Stage::Hand => tr_args("Connect {name}", &[("name", &kind)]),
            Stage::Finishing => tr_args("Connect {name}", &[("name", &app)]),
            Stage::Ask => tr_args(
                "Let {name} use Ghostex on this computer?",
                &[("name", &app)],
            ),
            Stage::Done => tr_args("{name} is connected", &[("name", &app)]),
        }
    }

    // ---- drawing ---------------------------------------------------------------------------------

    fn line(&self, text: impl Into<SharedString>) -> gpui::Div {
        div()
            .text_size(px(13.0))
            .line_height(px(19.0))
            .child(tr_text(text))
    }

    fn pick_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let kinds = self.state["kinds"].as_array().cloned().unwrap_or_default();
        let tile = |row: &Value, cx: &mut Context<Self>| {
            let (id, name) = (text(&row["id"]), text(&row["name"]));
            let logo = SharedString::from(format!("modals/connect-app/{id}.webp"));
            v_flex()
                .id(SharedString::from(format!("connect-app-{id}")))
                .role(gpui::Role::Button)
                .aria_label(SharedString::from(name.clone()))
                .flex_1()
                .flex_basis(px(0.0))
                .min_w_0()
                .h(px(86.0))
                .items_center()
                .justify_center()
                .gap(px(8.0))
                .rounded(px(MODAL_RADIUS_SECTION))
                .border_1()
                .border_color(hsla(p.hairline))
                .bg(hsla(p.panel))
                .cursor_pointer()
                .hover(move |tile| tile.bg(hsla(p.raised_hover)))
                .on_press(cx, move |this: &mut Self, _, cx| this.pick(id.clone(), cx))
                .child(
                    gpui::img(logo)
                        .size(px(34.0))
                        .rounded(px(8.0))
                        .flex_shrink_0(),
                )
                .child(div().text_size(px(13.0)).child(name))
        };
        let (other, known): (Vec<&Value>, Vec<&Value>) =
            kinds.iter().partition(|row| row["id"] == "other");
        let mut body = v_flex().w_full().gap(px(8.0));
        for row in known.chunks(4) {
            let tiles: Vec<_> = row.iter().map(|kind| tile(kind, cx)).collect();
            body = body.child(h_flex().w_full().gap(px(8.0)).children(tiles));
        }
        if !other.is_empty() {
            body = body.child(h_flex().w_full().child(modal_action_button(
                &p,
                "connect-app-other",
                "Another app",
                None,
                ModalButtonTone::Neutral,
                false,
                |this: &mut Self, _, cx| this.pick("other".into(), cx),
                cx,
            )));
        }
        body.into_any_element()
    }

    /// Something to copy in a raised box with a copy button.
    fn copy_row(&self, id: &'static str, shown: String, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let copied = self.copied == Some(id);
        let to_copy = shown.clone();
        modal_raised_box(&p)
            .w_full()
            .flex()
            .items_center()
            .gap(px(8.0))
            .pl(px(12.0))
            .pr(px(4.0))
            .py(px(4.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .font_family(MODAL_MONO_FONT)
                    .text_size(px(12.0))
                    .line_height(px(18.0))
                    .child(crate::app::screenshot_mode::masked_string(shown)),
            )
            .child(modal_icon_button(
                &p,
                id,
                if copied { CHECK_ICON } else { COPY_ICON },
                15.0,
                move |this: &mut Self, _, cx| this.copy(id, to_copy.clone(), cx),
                cx,
            ))
            .into_any_element()
    }

    /// The app's own way of taking the address: its form, a message to send, or commands.
    fn handoff(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let row = self.kind_row().clone();
        let handoff = &row["handoff"];
        let link = handoff["link"].as_str().map(str::to_string);
        let to_copy = handoff["copy"].as_str().map(str::to_string);
        let name = self.app_name();
        let named = [("name", name.as_str())];
        let url = text(&self.state["url"]);
        let installed = row["installed"] == true;
        let mut part = v_flex().w_full().gap(px(10.0));
        let label = match handoff["kind"].as_str() {
            Some("open") => Some(tr_args("Open {name}", &named)),
            Some("copyMessage") => Some(tr_args("Copy message and open {name}", &named)),
            Some("copyAddress") if link.is_some() => {
                Some(tr_args("Copy address and open {name}", &named))
            }
            _ => None,
        };
        if let Some(commands) = handoff["commands"].as_array() {
            part = part.child(self.line("Run this in a terminal where it runs:"));
            let commands: Vec<String> = commands.iter().map(text).collect();
            part = part.child(self.copy_row("connect-app-commands", commands.join("\n"), cx));
        } else if let (Some(label), Some(link)) = (label, link) {
            if handoff["kind"] == "copyMessage" {
                let message = to_copy.clone().unwrap_or_default();
                part = part.child(self.copy_row("connect-app-message", message, cx));
            } else {
                part = part.child(self.copy_row("connect-app-address", url, cx));
            }
            part = part.child(h_flex().w_full().child(modal_action_button(
                &p,
                "connect-app-open",
                label,
                None,
                ModalButtonTone::Primary,
                false,
                move |this: &mut Self, window, cx| {
                    if let Some(text) = to_copy.clone() {
                        this.copy("connect-app-open", text, cx);
                    }
                    if !installed {
                        return (this.host)(ConnectAppCommand::OpenUrl(link.clone()), cx);
                    }
                    let link = link.clone();
                    let ask = json!({ "op": "openApp" });
                    this.call(ask, window, cx, move |this, answer, _, cx| {
                        if answer.is_err() {
                            (this.host)(ConnectAppCommand::OpenUrl(link), cx);
                        }
                    });
                },
                cx,
            )));
        } else {
            part = part.child(self.copy_row("connect-app-address", url, cx));
        }
        let steps = strings(&row["steps"]);
        // An app without a button of its own needs the steps to see what to do.
        let alone = handoff["kind"] == "copyAddress" && handoff["link"].is_null();
        if let Some(then) = row["then"].as_str() {
            part = part.child(self.line(tr_sent(then)));
        }
        if let Some(note) = row["note"].as_str() {
            part = part.child(modal_hint(&p, tr_sent(note)));
        }
        if self.other_steps || alone {
            let numbered = steps.iter().enumerate().map(|(index, step)| {
                h_flex()
                    .w_full()
                    .items_start()
                    .gap(px(8.0))
                    .when(steps.len() > 1, |row| {
                        row.child(modal_hint(&p, format!("{}.", index + 1)))
                    })
                    .child(modal_hint(&p, tr_sent(step)).flex_1().min_w_0())
            });
            part = part.child(v_flex().w_full().gap(px(4.0)).children(numbered));
        } else if !steps.is_empty() && row["then"].is_null() {
            part = part.child(self.link(
                "connect-app-other-steps",
                "Set it up by hand",
                |this, _, cx| {
                    this.other_steps = true;
                    cx.notify();
                },
                cx,
            ));
        }
        part.into_any_element()
    }

    fn link(
        &self,
        id: &'static str,
        label: &'static str,
        on_press: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        h_flex()
            .child(
                div()
                    .id(id)
                    .role(gpui::Role::Link)
                    .aria_label(tr_text(label))
                    .text_size(px(12.0))
                    .line_height(px(17.4))
                    .text_color(hsla(self.palette.foreground))
                    .cursor_pointer()
                    .hover(|style| style.underline())
                    .on_press(cx, on_press)
                    .child(tr_text(label)),
            )
            .into_any_element()
    }

    /// The boxes the characters go into, one each; a click brings the typing back to them.
    fn code_boxes(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let typing = self.focus_handle.is_focused(window) && !self.checking;
        let mut typed = self.code.chars();
        let boxes = (0..CODE_LENGTH).map(|index| {
            let character = typed.next();
            let next = typing && index == self.code.len();
            div()
                .w(px(50.0))
                .h(px(58.0))
                .flex_shrink(1.)
                .min_w_0()
                .when(index == CODE_LENGTH / 2, |tile| tile.ml(px(14.0)))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(MODAL_RADIUS_CONTROL))
                .border_1()
                .border_color(hsla(if next { p.muted } else { p.hairline }))
                .bg(hsla(p.raised))
                .font_family(MODAL_MONO_FONT)
                .text_size(px(27.0))
                .line_height(px(33.0))
                .font_weight(FontWeight::BOLD)
                .children(character.map(String::from))
        });
        h_flex()
            .id("connect-app-code")
            .role(gpui::Role::Group)
            .aria_label(tr_text("Code from the app's sign-in page"))
            .w_full()
            .justify_center()
            .gap(px(7.0))
            .cursor_text()
            .on_press(cx, |this: &mut Self, window, cx| {
                this.focus_handle.focus(window, cx);
                cx.notify();
            })
            .children(boxes)
            .into_any_element()
    }

    fn hand_body(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let mut body = v_flex()
            .w_full()
            .gap(px(14.0))
            .child(self.handoff(cx))
            .child(
                v_flex()
                    .w_full()
                    .gap(px(10.0))
                    .pt(px(14.0))
                    .border_t_1()
                    .border_color(hsla(p.hairline))
                    .child(self.line("Then type the code its sign-in page shows:"))
                    .child(self.code_boxes(window, cx)),
            );
        if !self.lets_in_again.is_empty() {
            body = body.child(modal_hint(
                &p,
                tr_args(
                    "Apps couldn't reach Ghostex until now. With this window open, these can again: {names}.",
                    &[("names", &self.lets_in_again.join(", "))],
                ),
            ));
        }
        let way = if self.state["way"] == "own" {
            "The address is yours. Only apps you approve get in."
        } else {
            "The address comes from OpenTunnel, a service Ghostex doesn't run. Only apps you approve get in."
        };
        let new_name = way_in::is_tailscale(&self.state).then(|| {
            modal_hint(
                &p,
                "The app can't find it yet? A new Tailscale address can take up to 10 minutes.",
            )
        });
        body.child(
            v_flex()
                .w_full()
                .gap(px(6.0))
                .child(
                    modal_hint(
                        &p,
                        "Leave this open until the app is connected. Closing it closes the address, and the sign-in page stops loading.",
                    )
                    .text_color(hsla(p.foreground)),
                )
                .child(modal_hint(&p, way))
                .children(new_name)
                .child(self.other_way_link(cx)),
        )
        .into_any_element()
    }

    /// One line to tick in a list of projects.
    fn tick_row(
        &self,
        id: String,
        name: String,
        ticked: bool,
        first: bool,
        toggle: impl Fn(&mut Self) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.palette;
        h_flex()
            .id(SharedString::from(id))
            .role(gpui::Role::CheckBox)
            .aria_toggled(a11y_toggled(ticked))
            .aria_label(SharedString::from(name.clone()))
            .w_full()
            .items_center()
            .gap(px(10.0))
            .px(px(12.0))
            .py(px(7.0))
            .when(!first, |row| {
                row.border_t_1().border_color(hsla(p.hairline))
            })
            .cursor_pointer()
            .hover(|row| row.bg(hsla(switch_row_wash(p.foreground))))
            .on_press(cx, move |this: &mut Self, _, cx| {
                if !this.busy {
                    toggle(this);
                    cx.notify();
                }
            })
            .child(modal_checkbox(&p, ticked))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(13.0))
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .text_ellipsis()
                    .child(crate::app::screenshot_mode::masked_string(name)),
            )
            .into_any_element()
    }

    fn projects_part(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let rows = self.state["projects"].as_array().cloned();
        let rows = rows.unwrap_or_default();
        if rows.is_empty() {
            return modal_hint(&p, "No projects on this computer yet.").into_any_element();
        }
        let mut panel = modal_panel(&p);
        for (index, project) in rows.iter().enumerate() {
            let (id, name) = (text(&project["id"]), text(&project["name"]));
            let ticked = self.projects.contains(&id);
            let toggle = {
                let id = id.clone();
                move |this: &mut Self| {
                    if !this.projects.remove(&id) {
                        this.projects.insert(id.clone());
                    }
                }
            };
            let row = format!("connect-app-project-{id}");
            panel = panel.child(self.tick_row(row, name, ticked, index == 0, toggle, cx));
        }
        panel.into_any_element()
    }

    /// Another computer of the user: the app reaches it through this one, only where it is ticked.
    fn computer_part(&self, computer: &Value, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let (id, name) = (text(&computer["id"]), text(&computer["name"]));
        let title = tr_args("On {name}", &[("name", &name)]);
        let part = v_flex()
            .w_full()
            .gap(px(8.0))
            .child(modal_section_title(&p, title));
        if let Some(why) = computer["why"].as_str() {
            return part.child(modal_hint(&p, tr_sent(why))).into_any_element();
        }
        let all = self.elsewhere.is_all(&id);
        let key = |what: &str| format!("connect-app-there-{id}-{what}");
        let toggle = {
            let id = id.clone();
            move |this: &mut Self| this.elsewhere.toggle_all(&id)
        };
        let label = tr_text("All projects, also later ones").to_string();
        let mut panel =
            modal_panel(&p).child(self.tick_row(key("all"), label, all, true, toggle, cx));
        let projects = computer["projects"].as_array().into_iter().flatten();
        for project in projects.filter(|_| !all) {
            let own = text(&project["id"]);
            let ticked = self.elsewhere.has(&id, &own);
            let row = key(&format!("project-{own}"));
            let toggle = {
                let id = id.clone();
                move |this: &mut Self| this.elsewhere.toggle(&id, &own)
            };
            let name = text(&project["name"]);
            panel = panel.child(self.tick_row(row, name, ticked, false, toggle, cx));
        }
        part.child(panel).into_any_element()
    }

    fn ask_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let host = text(&self.asked["returnHost"]);
        let segments = |labels: &[&'static str]| {
            let items = labels.iter();
            items
                .map(|&label| ModalSegmentedItem { icon: None, label })
                .collect::<Vec<_>>()
        };
        let mut body = v_flex().w_full().gap(px(14.0));
        body = body.child(modal_hint(
            &p,
            tr_args(
                "That name is what the app calls itself. It signs in from {host}.",
                &[("host", &host)],
            ),
        ));
        if self.asked["unusualHost"] == true {
            body = body.child(
                NoticeCard::new(
                    "connect-app-unusual",
                    "modals/add-project/alert-triangle.svg",
                    "This isn't the app's usual address",
                )
                .body(tr_args(
                    "{name} normally signs in from its own site, not from {host}. Approve only if you know why.",
                    &[("name", &self.app_name()), ("host", &host)],
                ))
                .render(&NoticeColors::modal(&p)),
            );
        }
        body = body.child(
            v_flex()
                .w_full()
                .gap(px(8.0))
                .child(modal_section_title(&p, "It may"))
                .child(modal_segmented_control(
                    &p,
                    "connect-app-level",
                    &segments(&LEVELS.map(|(_, label)| label)),
                    self.level,
                    |this: &mut Self, index, _, cx| {
                        if !this.busy {
                            this.level = index;
                            cx.notify();
                        }
                    },
                    cx,
                ))
                .child(modal_hint(&p, what_it_may(LEVELS[self.level].0))),
        );
        body = body.child(
            v_flex()
                .w_full()
                .gap(px(8.0))
                .child(modal_section_title(&p, "Where"))
                .child(modal_segmented_control(
                    &p,
                    "connect-app-projects",
                    &segments(&["Projects I pick", "All projects"]),
                    usize::from(self.all_projects),
                    |this: &mut Self, index, _, cx| {
                        if !this.busy {
                            this.all_projects = index == 1;
                            this.fit = ModalScrollFit::new();
                            cx.notify();
                        }
                    },
                    cx,
                ))
                .when(!self.all_projects, |part| {
                    part.child(self.projects_part(cx))
                }),
        );
        for computer in &self.computers {
            body = body.child(self.computer_part(computer, cx));
        }
        let body = body.child(modal_hint(&p, ITS_NOTICES));
        body.child(modal_hint(
            &p,
            "It can never say yes for you: merging, permissions, passwords and settings stay with you.",
        ))
        .into_any_element()
    }

    /// The app that was just connected.
    fn connected_app(&self) -> Option<&Value> {
        let id = self.connected.as_deref()?;
        let mut apps = self.state["apps"].as_array()?.iter();
        apps.find(|app| app["id"] == id)
    }

    /// Whether the connected app has asked Ghostex something with its new sign-in.
    fn has_come(&self) -> bool {
        self.connected_app()
            .is_some_and(|app| app["lastUsedAtMs"].as_i64() > app["connectedAtMs"].as_i64())
    }

    fn done_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let name = text(&self.asked["name"]);
        let named = [("name", name.as_str())];
        let check = if self.has_come() {
            h_flex()
                .w_full()
                .gap(px(8.0))
                .items_center()
                .child(modal_icon(CHECK_ICON, 15.0, p.success))
                .child(self.line(tr_args("It works: {name} has reached Ghostex.", &named)))
                .into_any_element()
        } else {
            self.spinner_row(tr_args(
                "Waiting for the first question from {name}…",
                &named,
            ))
        };
        let question = tr_text(WHAT_TO_ASK).to_string();
        let mut remove = v_flex()
            .w_full()
            .gap(px(6.0))
            .pt(px(14.0))
            .border_t_1()
            .border_color(hsla(p.hairline))
            .child(modal_hint(
                &p,
                if self.in_page {
                    "You can change what it may do, or remove it, on this page at any time."
                } else {
                    "Change what it may do, or remove it, in Settings > Devices > Apps."
                },
            ));
        if let Some(command) = self.state["funnelOff"].as_str() {
            remove = remove
                .child(modal_hint(
                    &p,
                    "When no app needs Tailscale Funnel any more, this switches it off:",
                ))
                .child(self.copy_row("connect-app-funnel-off", command.to_string(), cx));
        }
        v_flex()
            .w_full()
            .gap(px(12.0))
            .child(self.line(tr_args("Try it: ask {name} this.", &named)))
            .child(self.copy_row("connect-app-question", question, cx))
            .child(check)
            .child(remove)
            .into_any_element()
    }

    fn spinner_row(&self, text: impl Into<SharedString>) -> AnyElement {
        h_flex()
            .w_full()
            .gap(px(8.0))
            .items_center()
            .child(modal_spinner(self.palette.foreground))
            .child(self.line(text))
            .into_any_element()
    }

    fn offer_button(&self, offer: Offer, cx: &mut Context<Self>) -> AnyElement {
        let label = match offer {
            Offer::MoveApps => "Change it anyway",
            Offer::NewAddress => "Get a new address",
            Offer::StartAgain => "Start again",
        };
        let p = self.palette;
        modal_action_button(
            &p,
            "connect-app-offer",
            label,
            self.busy.then(|| modal_spinner(p.primary_button_text())),
            ModalButtonTone::Primary,
            self.busy,
            move |this: &mut Self, window, cx| this.take_offer(offer, window, cx),
            cx,
        )
    }

    fn done_button(&self, cx: &mut Context<Self>) -> AnyElement {
        modal_action_button(
            &self.palette,
            "connect-app-done",
            "Done",
            None,
            ModalButtonTone::Primary,
            false,
            |this: &mut Self, window, cx| this.close(window, cx),
            cx,
        )
    }

    fn footer(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let button = |id: &'static str, label: &'static str, cx: &mut Context<Self>| {
            modal_action_button(
                &p,
                id,
                label,
                None,
                ModalButtonTone::Neutral,
                false,
                |this: &mut Self, window, cx| this.close(window, cx),
                cx,
            )
        };
        if let Some(offer) = self.offer {
            return modal_footer(vec![
                button("connect-app-cancel", "Cancel", cx),
                self.offer_button(offer, cx),
            ]);
        }
        match self.stage {
            Stage::Ask => modal_footer(vec![
                modal_action_button(
                    &p,
                    "connect-app-deny",
                    "Don't allow",
                    None,
                    ModalButtonTone::Neutral,
                    self.busy,
                    |this: &mut Self, window, cx| this.decide(false, window, cx),
                    cx,
                ),
                modal_action_button(
                    &p,
                    "connect-app-approve",
                    "Approve",
                    self.busy.then(|| modal_spinner(p.primary_button_text())),
                    ModalButtonTone::Primary,
                    self.busy || !self.may_approve(),
                    |this: &mut Self, window, cx| this.decide(true, window, cx),
                    cx,
                ),
            ]),
            Stage::Done if self.in_page => modal_footer(vec![self.done_button(cx)]),
            Stage::Done => modal_footer(vec![
                modal_action_button(
                    &p,
                    "connect-app-settings",
                    "Open Settings",
                    None,
                    ModalButtonTone::Neutral,
                    false,
                    |this: &mut Self, window, cx| {
                        this.close_with(ConnectAppCommand::OpenSettings, window, cx)
                    },
                    cx,
                ),
                self.done_button(cx),
            ]),
            Stage::Finishing => modal_footer(vec![button("connect-app-close", "Close", cx)]),
            Stage::Way => modal_footer(vec![self.back_button(Stage::Pick, cx)]),
            Stage::Funnel => modal_footer(vec![
                self.back_button(Stage::Way, cx),
                self.funnel_button(cx),
            ]),
            _ => modal_footer(vec![button("connect-app-cancel", "Cancel", cx)]),
        }
    }
}

fn end_sign_in(calls: &ConnectAppCalls, id: String, cx: &mut App) {
    calls(json!({ "op": "closeWindow", "windowId": id }), cx).detach();
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_string()
}

fn strings(value: &Value) -> Vec<String> {
    let values = value.as_array().into_iter().flatten();
    values
        .filter_map(|value| value.as_str().map(str::to_string))
        .collect()
}

impl Render for GpuiConnectAppWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let shape = self.shape();
        if shape != self.fitted {
            self.fitted = shape;
            self.fit = ModalScrollFit::new();
        }
        let step = match self.stage {
            Stage::Loading | Stage::Pick => 1,
            Stage::Way | Stage::Funnel | Stage::Opening => 2,
            Stage::Hand => 3,
            Stage::Ask => 4,
            Stage::Finishing | Stage::Done => 5,
        };
        let step = tr_args(
            "Step {n} of {total}",
            &[("n", &step.to_string()), ("total", "5")],
        );
        let header = modal_header(&p, self.title(), Some(step));
        let body = match self.stage {
            Stage::Loading if self.error.is_some() => div().into_any_element(),
            Stage::Loading => self.spinner_row("Loading…"),
            Stage::Pick => self.pick_body(cx),
            Stage::Way => self.way_body(window, cx),
            Stage::Funnel => self.funnel_body(cx),
            Stage::Opening if self.busy => {
                self.spinner_row("Getting an address for this computer…")
            }
            // This way didn't open: another one may still do.
            Stage::Opening => self.other_way_link(cx),
            Stage::Hand => self.hand_body(window, cx),
            Stage::Ask => self.ask_body(cx),
            Stage::Finishing if self.error.is_some() => div().into_any_element(),
            Stage::Finishing => self.spinner_row("Waiting for the app to finish signing in…"),
            Stage::Done => self.done_body(cx),
        };
        let body = v_flex()
            .w_full()
            .gap(px(12.0))
            .child(body)
            .children(self.error.clone().map(|error| modal_error(&p, error)))
            .into_any_element();
        let footer = self.footer(cx);
        if self.in_page {
            return v_flex()
                .id("ghostex-gpui-connect-app-page")
                .w_full()
                .gap(px(MODAL_SECTION_GAP))
                .track_focus(&self.focus_handle)
                .on_key_down(cx.listener(Self::on_key_down))
                .child(header)
                .child(body)
                .child(footer);
        }
        modal_shell_scrolling(
            &p,
            "ghostex-gpui-connect-app-modal",
            "ghostex-gpui-connect-app-modal-body",
            &self.focus_handle,
            &self.fit,
            Self::on_key_down,
            header,
            body,
            Some(footer),
            None,
            cx,
        )
    }
}

impl ModalCornerClose for GpuiConnectAppWindow {
    fn close_from_corner(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close(window, cx);
    }

    /// The code is read somewhere else, perhaps in Ghostex's own browser, and Tailscale's steps are
    /// done there: a click there doesn't end what was begun.
    fn keeps_open_on_click_away(&self, _window: &Window, _cx: &App) -> bool {
        !matches!(self.stage, Stage::Loading | Stage::Pick | Stage::Done)
    }
}

/// What the preview (bin/native_modal_demo/connect_app.rs) does in place of clicks.
#[allow(dead_code)]
impl GpuiConnectAppWindow {
    /// Goes to `state` (bin/native_modal_demo/connect_app.rs) the way a user does, one step after
    /// the other.
    pub(crate) fn preview_walk(state: String, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            for step in preview_steps(&state) {
                cx.background_executor()
                    .timer(Duration::from_millis(150))
                    .await;
                let _ = this.update_in(cx, |this, window, cx| step(this, window, cx));
            }
        })
        .detach();
    }

    pub(crate) fn preview_pick(&mut self, kind: &str, cx: &mut Context<Self>) {
        self.pick(kind.to_string(), cx);
    }

    pub(crate) fn preview_way(&mut self, way: &str, window: &mut Window, cx: &mut Context<Self>) {
        match way {
            "funnel" => self.choose_funnel(window, cx),
            "own" => self.choose_own(window, cx),
            _ => self.choose_tunnel(window, cx),
        }
    }

    pub(crate) fn preview_code(&mut self, code: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.type_code(code, window, cx);
    }

    pub(crate) fn preview_choose(
        &mut self,
        level: usize,
        projects: &[&str],
        cx: &mut Context<Self>,
    ) {
        self.level = level;
        self.projects = projects.iter().map(|id| id.to_string()).collect();
        cx.notify();
    }

    pub(crate) fn preview_elsewhere(&mut self, picked: &[(&str, &str)], cx: &mut Context<Self>) {
        for (computer, project) in picked {
            self.elsewhere.toggle(computer, project);
        }
        cx.notify();
    }

    pub(crate) fn preview_approve(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.decide(true, window, cx);
    }
}

type PreviewStep =
    Box<dyn Fn(&mut GpuiConnectAppWindow, &mut Window, &mut Context<GpuiConnectAppWindow>)>;

#[allow(dead_code)]
fn preview_steps(state: &str) -> Vec<PreviewStep> {
    let mut steps: Vec<PreviewStep> = Vec::new();
    let kind = match state {
        "" | "pick" | "loading" => return steps,
        "claude" | "chatgpt" | "openclaw" | "other" => state.to_string(),
        "ask-unusual" => "claude".to_string(),
        _ => "grok-bot".to_string(),
    };
    steps.push(Box::new(move |modal, _, cx| modal.preview_pick(&kind, cx)));
    if state == "way" {
        return steps;
    }
    let way = match state {
        "own" => "own",
        _ if state.starts_with("funnel") => "funnel",
        _ => "tunnel",
    };
    steps.push(Box::new(move |modal, window, cx| {
        modal.preview_way(way, window, cx)
    }));
    let checks = match state {
        "funnel-allow" => 1,
        "funnel-command" => 2,
        "funnel-ready" => 3,
        "funnel-hand" => 4,
        _ => 0,
    };
    for _ in 0..checks {
        steps.push(Box::new(|modal, window, cx| modal.funnel_next(window, cx)));
    }
    let asks = state.starts_with("ask");
    if !(asks || matches!(state, "wrong" | "finishing" | "done" | "works")) {
        return steps;
    }
    steps.push(Box::new(|modal, window, cx| {
        modal.preview_code("h4w8pc", window, cx)
    }));
    if matches!(state, "ask" | "wrong") {
        return steps;
    }
    steps.push(Box::new(|modal, _, cx| {
        modal.preview_choose(1, &["shop", "website"], cx)
    }));
    if state == "ask-computers" {
        steps.push(Box::new(|modal, _, cx| {
            modal.preview_elsewhere(&[("S2", "api")], cx)
        }));
    }
    if !asks {
        steps.push(Box::new(|modal, window, cx| {
            modal.preview_approve(window, cx)
        }));
    }
    steps
}

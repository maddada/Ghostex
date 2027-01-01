//! A Live page's "Ask for changes" in the app: the app's own chat box, drawn under the page in
//! place of the page's text box (native_chat/page_box.rs), and the sending of what it wrote.
//! Every place that shows a page uses this one: the page window, the Inbox's reader and the Files
//! view on the desktop, and the Inbox's reader in the web app.
//!
//! The page asks for the box with an `askChanges` message (server/src/visual_pages/kit/setup.js)
//! that brings the reader's answers so far, which go along with the request as they always did.
//! Send closes the page on the press; this box then lives on by itself (`Outbox`) until the files
//! on their way are in, and only then is the request posted.
//!
//! CDXC:LivePages 2026-12-26 DECISION:
//! User, on the page "Ask for changes: 8 ways it could look" (Q3014): "B. The chat box, floating", "but with nice animatino please! for fade in and out". Only the box, with an x that closes it, where Submit and Ask for changes floated: no title, no line about picks, no Cancel. The page ends above it instead of running under it, since a page is a native view nothing of the app's may lie over. The hover text and the button's place are in server/src/visual_pages/kit/setup.js.
//!
//! CDXC:LivePages 2026-12-24 WHY:
//! The page's HTML comes from an agent. It never hears what is typed, picked or attached here, and which chat the box belongs to comes from gxserver (`readVisualPageSource`), not from the page's message.

use std::time::Duration;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    Animation, AnimationExt as _, App, AppContext as _, AsyncApp, Context, Entity, EventEmitter,
    Global, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window, div, px,
};
use serde_json::{Value, json};

use crate::app::model::GpuiRemoteGxserverRequestTarget;
use crate::app::native_chat::appearance::ChatAppearance;
use crate::app::native_chat::page_box::PageBoxEvent;
use crate::app::native_chat::state::{NativeChatConfig, NativeChatEvent, NativeChatView};

/// How long a sent request waits for its files before its words go back to the box.
const GIVE_UP_AFTER: Duration = Duration::from_secs(10 * 60);
const LOOK_AGAIN_EVERY: Duration = Duration::from_millis(100);
/// The box's fade, in and out; the page's own buttons step aside at the same pace
/// (`data-gx-asking`, server/src/visual_pages/kit.rs).
const FADE: Duration = Duration::from_millis(180);
/// How far below its place the box starts and ends.
const RISE: f32 = 10.0;
/// After a failed send, long enough for the words to reach the box's stored draft.
const KEEP_WORDS_FOR: Duration = Duration::from_secs(3);

/// The page a change is asked of.
#[derive(Clone)]
pub(crate) struct ChangePage {
    pub(crate) id: String,
    pub(crate) url: String,
    /// The computer that serves it; `None` is this one.
    pub(crate) machine_id: Option<String>,
    pub(crate) remote: Option<GpuiRemoteGxserverRequestTarget>,
    pub(crate) title: String,
    /// Where it is asked, for the request's Undo.
    #[cfg(not(ghostex_web))]
    pub(crate) sent_from: crate::app::pending_actions::PageSentFrom,
}

/// The chat the request goes to, whose files, skills and Boosts the box offers.
struct ChangeChat {
    machine_id: String,
    remote: Option<GpuiRemoteGxserverRequestTarget>,
    project_id: String,
    session_id: String,
    hint: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PageChangeBoxEvent {
    /// Send was pressed: close the page now.
    Sent,
    /// The reader closed the box.
    Cancelled,
}

pub(crate) struct PageChangeBox {
    view: Entity<NativeChatView>,
    page: ChangePage,
    /// What the page says goes along: `draft`, `pickedSoFar` and `images` of a change request.
    answers: Value,
    /// Why the last request was not sent, over the box that has its words back.
    failure: Option<String>,
    /// It was closed and fades out (`ChangeBoxSlot::leaving`).
    leaving: bool,
    /// Bumped by each fade, which starts its animation anew.
    fades: usize,
    _events: Subscription,
}

impl EventEmitter<PageChangeBoxEvent> for PageChangeBox {}

/// The boxes whose page is closed and whose files are still on their way.
#[derive(Default)]
struct Outbox(Vec<Entity<PageChangeBox>>);

impl Global for Outbox {}

/// The words of requests taken back before they went out, by page, for the page's next box when
/// its gxserver, an older one, could not keep them.
#[derive(Default)]
struct Undone(std::collections::HashMap<String, String>);

impl Global for Undone {}

#[cfg(not(ghostex_web))]
pub(crate) fn note_undone(page_id: &str, words: String, cx: &mut App) {
    (cx.default_global::<Undone>().0).insert(page_id.to_string(), words);
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().trim().to_string()
}

/// The page's answers so far in its message, and nothing else of it.
fn answers_of(message: &Value) -> Value {
    let answers = &message["answers"];
    let mut kept = json!({});
    for key in ["draft", "pickedSoFar", "images"] {
        if !answers[key].is_null() {
            kept[key] = answers[key].clone();
        }
    }
    kept
}

/// Whether a page's message is about this box: `askChanges` asks for it (with `toggle` when the
/// page's button was pressed, which also closes it), `askChangesAnswers` brings newer answers.
pub(crate) fn is_change_box_message(message: &Value) -> bool {
    matches!(
        message["type"].as_str(),
        Some("askChanges" | "askChangesAnswers")
    )
}

/// What shows a page and, under it, the box.
pub(crate) trait PageChangeHost: Sized + 'static {
    fn change_box(&mut self) -> &mut ChangeBoxSlot;
    fn tell_page(&mut self, state: ChangeBoxState, cx: &mut Context<Self>);
    /// The request is on its way: take the page off the screen now.
    fn close_asked_page(&mut self, cx: &mut Context<Self>);
}

/// The place for the box in whatever shows a page.
#[derive(Default)]
pub(crate) struct ChangeBoxSlot {
    open: Option<(Entity<PageChangeBox>, Subscription)>,
    /// The box the reader just closed, until it has faded out. It takes nothing any more, but
    /// comes back as it is when it is asked for meanwhile.
    leaving: Option<(Entity<PageChangeBox>, Subscription, Task<()>)>,
    /// The page the box is of, or is being opened for.
    page_id: String,
    page_url: String,
    opening: Option<Task<()>>,
}

impl ChangeBoxSlot {
    /// The box to draw under the page, fading out included.
    pub(crate) fn shown(&self) -> Option<Entity<PageChangeBox>> {
        self.opened()
            .or_else(|| self.leaving.as_ref().map(|(shown, ..)| shown.clone()))
    }

    fn opened(&self) -> Option<Entity<PageChangeBox>> {
        self.open.as_ref().map(|(shown, _)| shown.clone())
    }

    /// The address of the page the box is of.
    pub(crate) fn page_url(&self) -> &str {
        &self.page_url
    }

    /// Whether the box has the keyboard, for a host that reads keys of its own.
    pub(crate) fn has_keyboard(&self, window: &Window, cx: &App) -> bool {
        self.open.as_ref().is_some_and(|(shown, _)| {
            shown
                .read(cx)
                .view
                .read(cx)
                .chat_text_field_focused(window, cx)
        })
    }

    /// Takes the box away at once; what it holds stays in its own draft. Whether it was open.
    pub(crate) fn close(&mut self) -> bool {
        self.opening = None;
        self.leaving = None;
        self.page_id.clear();
        self.open.take().is_some()
    }

    /// The page is put aside with its box open: takes the box away, and gives what the page is
    /// told, so that its own buttons are there when it comes back.
    #[cfg(not(ghostex_web))]
    pub(crate) fn put_away(&mut self) -> Option<ChangeBoxState> {
        let told = if self.open.is_some() {
            Some(ChangeBoxState::Closed)
        } else {
            (self.leaving.is_some()).then_some(ChangeBoxState::Cancelled)
        };
        self.close();
        told
    }

    /// Another page is shown now: its box is its own.
    pub(crate) fn keep_for(&mut self, page_id: Option<&str>) {
        if page_id != Some(self.page_id.as_str()) {
            self.close();
        }
    }
}

/// A page's message about the box (`is_change_box_message`), already known to be from `page`.
pub(crate) fn take_page_message<H: PageChangeHost>(
    host: &mut H,
    page: ChangePage,
    message: &Value,
    cx: &mut Context<H>,
) {
    let asks = message["type"] == "askChanges";
    let toggle = message["toggle"] == true;
    let slot = host.change_box();
    slot.keep_for(Some(&page.id));
    if asks && let Some((shown, events, _)) = slot.leaving.take() {
        slot.open = Some((shown.clone(), events));
        shown.update(cx, |shown, cx| shown.fade(false, cx));
        cx.notify();
    } else if asks && toggle && slot.open.is_some() {
        close_box(host, cx);
        return;
    }
    let slot = host.change_box();
    if let Some(shown) = slot.opened() {
        shown.update(cx, |shown, cx| {
            shown.take_message(message, cx);
            if asks {
                shown.focus(cx);
            }
        });
        // Again after the page was loaded anew under the open box.
        host.tell_page(ChangeBoxState::Open, cx);
        return;
    }
    if !asks || slot.opening.is_some() {
        return;
    }
    slot.page_id = page.id.clone();
    slot.page_url = page.url.clone();
    let message = message.clone();
    let opening = cx.spawn(async move |host, cx| {
        let opened = open(page, message, cx).await;
        let _ = host.update(cx, |host, cx| {
            host.change_box().opening = None;
            let Some(opened) = opened else {
                host.change_box().close();
                host.tell_page(ChangeBoxState::Unavailable, cx);
                return;
            };
            let events = cx.subscribe(&opened, |host: &mut H, _, event, cx| match event {
                PageChangeBoxEvent::Sent => {
                    host.tell_page(ChangeBoxState::Asked, cx);
                    host.close_asked_page(cx);
                    host.change_box().close();
                    cx.notify();
                }
                PageChangeBoxEvent::Cancelled => close_box(host, cx),
            });
            host.change_box().open = Some((opened, events));
            host.tell_page(ChangeBoxState::Open, cx);
            cx.notify();
        });
    });
    host.change_box().opening = Some(opening);
}

/// What the page is told of its box, and all it is told: `__ghostexKit.changeBox` in
/// server/src/visual_pages/kit/setup.js.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChangeBoxState {
    /// While the box is open the page's own Cmd/Ctrl+Enter comes to it instead of sending the
    /// answers.
    Open,
    /// It went away with its page; what it holds stays in its own draft.
    #[cfg(not(ghostex_web))]
    Closed,
    /// The reader closed it: words of an earlier request that was not sent are let go.
    Cancelled,
    /// Send was pressed: "Changes requested", for as long as the page is still on screen.
    Asked,
    /// The app has no box for this page: the page shows its own.
    Unavailable,
    /// The request came back while the page is still (or again) on screen: the page asks for the
    /// box once more. Only a browser waits for that beside the page; the desktop closes it.
    #[cfg_attr(not(ghostex_web), allow(dead_code))]
    NotSent,
}

impl ChangeBoxState {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Open => "open",
            #[cfg(not(ghostex_web))]
            Self::Closed => "closed",
            Self::Cancelled => "cancelled",
            Self::Asked => "asked",
            Self::Unavailable => "unavailable",
            Self::NotSent => "notSent",
        }
    }

    pub(crate) fn script(self) -> String {
        format!(
            "window.__ghostexKit&&window.__ghostexKit.changeBox&&window.__ghostexKit.changeBox('{}');",
            self.name()
        )
    }
}

/// The reader closed the box: it fades out, and then the page has its height and its buttons back.
/// Told any sooner, the page would show them above the box and have them jump down with its edge.
fn close_box<H: PageChangeHost>(host: &mut H, cx: &mut Context<H>) {
    let slot = host.change_box();
    slot.opening = None;
    let Some((closed, events)) = slot.open.take() else {
        return;
    };
    closed.update(cx, |closed, cx| closed.fade(true, cx));
    let still = cx.reduce_motion();
    let gone = cx.spawn(async move |host, cx| {
        if !still {
            cx.background_executor().timer(FADE).await;
        }
        let _ = host.update(cx, |host: &mut H, cx| {
            host.change_box().close();
            host.tell_page(ChangeBoxState::Cancelled, cx);
            cx.notify();
        });
    });
    host.change_box().leaving = Some((closed, events, gone));
    cx.notify();
}

/// The box for `page`, once gxserver has said which chat a change request of it goes to. `None`
/// when none can be asked.
async fn open(
    page: ChangePage,
    message: Value,
    cx: &mut AsyncApp,
) -> Option<Entity<PageChangeBox>> {
    let status = page_status(&page).await?;
    if status["canAskForChanges"] != true {
        return None;
    }
    let chat = change_chat(&status, &page, cx).await?;
    Some(cx.update(|cx| {
        cx.new(|cx| PageChangeBox::new(page, chat, &message, &status["changeUnsent"], cx))
    }))
}

#[cfg(not(ghostex_web))]
async fn page_status(page: &ChangePage) -> Option<Value> {
    crate::app::gx_store::gx_rpc(
        page.remote.clone(),
        "/api/readVisualPageSource",
        json!({ "pageId": page.id }),
    )
    .await
    .ok()
}

#[cfg(ghostex_web)]
async fn page_status(page: &ChangePage) -> Option<Value> {
    crate::app::native_chat::catch_up_page::page_status(page).await
}

async fn change_chat(status: &Value, page: &ChangePage, cx: &mut AsyncApp) -> Option<ChangeChat> {
    let target = &status["changeTarget"];
    let hint = text(&status["target"]["hint"]);
    let local = || crate::app::gx_chat::LOCAL_MACHINE_ID.to_string();
    let on_pages_computer = |ids: &Value| {
        let (project_id, session_id) = (text(&ids["projectId"]), text(&ids["sessionId"]));
        (!project_id.is_empty() && !session_id.is_empty()).then(|| ChangeChat {
            machine_id: page.machine_id.clone().unwrap_or_else(local),
            remote: page.remote.clone(),
            project_id,
            session_id,
            hint: hint.clone(),
        })
    };
    if target["sameComputer"] == true {
        return on_pages_computer(target);
    }
    if target.is_object()
        && let Some((machine_id, remote)) =
            computer_of(&text(&target["serverId"]), page.machine_id.is_some(), cx).await
    {
        return Some(ChangeChat {
            machine_id,
            remote,
            project_id: text(&target["projectId"]),
            session_id: text(&target["sessionId"]),
            hint,
        });
    }
    // The chat is on a computer this app does not know (or an older gxserver did not say which
    // chat it is): the chat that made the page, on the page's computer.
    on_pages_computer(status)
}

/// The computer with gxserver id `server_id` as this app reaches it.
#[cfg(not(ghostex_web))]
async fn computer_of(
    server_id: &str,
    may_be_here: bool,
    cx: &mut AsyncApp,
) -> Option<(String, Option<GpuiRemoteGxserverRequestTarget>)> {
    if server_id.is_empty() {
        return None;
    }
    if let Some(machine_id) =
        crate::app::remote_conn::connected_computers::gpui_remote_machine_for_server_id(server_id)
    {
        let remote = cx.update(|cx| crate::app::pending_actions::remote_target(&machine_id, cx));
        return Some((machine_id, remote));
    }
    if may_be_here {
        let here = cx
            .background_executor()
            .spawn(async { crate::app::helpers::gpui_local_gxserver_server_id() })
            .await;
        if here.as_deref() == Some(server_id) {
            return Some((crate::app::gx_chat::LOCAL_MACHINE_ID.to_string(), None));
        }
    }
    None
}

#[cfg(ghostex_web)]
async fn computer_of(
    _server_id: &str,
    _may_be_here: bool,
    _cx: &mut AsyncApp,
) -> Option<(String, Option<GpuiRemoteGxserverRequestTarget>)> {
    None
}

impl PageChangeBox {
    /// `unsent` is a request of the page that never reached the agent, as gxserver kept it
    /// (`{note, reason}`): its words come back to the box.
    fn new(
        page: ChangePage,
        chat: ChangeChat,
        message: &Value,
        unsent: &Value,
        cx: &mut Context<Self>,
    ) -> Self {
        let config = NativeChatConfig {
            machine_id: chat.machine_id,
            sidebar_session_id: format!("page-change:{}", page.id),
            project_id: chat.project_id,
            session_id: chat.session_id,
            shell_session_id: crate::TerminalSessionId(0),
            client_id: client_id(),
            remote: chat.remote,
            app: None,
            parent_native_view: std::ptr::null_mut(),
            initial_snapshot: None,
            initial_presentation: None,
            in_flow: false,
            page_box: Some(page.id.clone()),
        };
        let view = cx.new(|cx| {
            let mut view = NativeChatView::new(config, cx);
            view.focus_requested = true;
            view.page_box_hint = chat.hint;
            view
        });
        let events = cx.subscribe(&view, |this, _, event: &NativeChatEvent, cx| {
            this.receive(event, cx);
        });
        let undone = (cx.default_global::<Undone>().0).remove(&page.id);
        let words = Some(text(&unsent["note"]))
            .filter(|words| !words.is_empty())
            .or(undone)
            .unwrap_or_default();
        view.update(cx, |view, cx| view.page_box_restore(&words, cx));
        let failure = Some(text(&unsent["reason"])).filter(|reason| !reason.is_empty());
        #[cfg(ghostex_web)]
        let failure =
            failure.or_else(|| crate::app::native_chat::catch_up_page::not_sent_reason(&page.id));
        Self {
            view,
            page,
            answers: answers_of(message),
            failure,
            leaving: false,
            fades: 0,
            _events: events,
        }
    }

    /// The page's newest answers.
    pub(crate) fn take_message(&mut self, message: &Value, cx: &mut Context<Self>) {
        if message["answers"].is_object() {
            self.answers = answers_of(message);
            cx.notify();
        }
    }

    fn fade(&mut self, out: bool, cx: &mut Context<Self>) {
        self.leaving = out;
        self.fades += 1;
        cx.notify();
    }

    /// Gives the box the keyboard.
    pub(crate) fn focus(&mut self, cx: &mut Context<Self>) {
        self.view.update(cx, |view, cx| {
            view.focus_requested = true;
            cx.notify();
        });
    }

    fn receive(&mut self, event: &NativeChatEvent, cx: &mut Context<Self>) {
        match event {
            NativeChatEvent::PageBox(PageBoxEvent::Sent) => {
                page_change_asked(&self.page, true, cx);
                wait_in_outbox(cx.entity(), cx);
                cx.emit(PageChangeBoxEvent::Sent);
            }
            NativeChatEvent::PageBox(PageBoxEvent::Ready { text, change_id }) => {
                let mut body = self.answers.clone();
                body["note"] = json!(text);
                body["changeId"] = json!(change_id);
                self.deliver(change_id, body, cx);
            }
            NativeChatEvent::PageBox(PageBoxEvent::Failed) => {
                page_change_asked(&self.page, false, cx);
                toast(
                    "error",
                    "Change request not sent",
                    "A file could not be attached. Open the page's Ask for changes to try again.",
                    cx,
                );
                self.leave_later(cx);
            }
            NativeChatEvent::PageBox(PageBoxEvent::Cancelled) => {
                cx.emit(PageChangeBoxEvent::Cancelled);
            }
            NativeChatEvent::Host(message) => self.receive_host_action(message, cx),
            _ => {}
        }
    }

    fn receive_host_action(&mut self, message: &Value, cx: &mut Context<Self>) {
        if message["type"] == "toast" {
            let level = match message["level"].as_str() {
                Some("error") => "error",
                Some("warning") => "warning",
                Some("success") => "success",
                _ => "info",
            };
            toast(
                level,
                &text(&message["title"]),
                &text(&message["description"]),
                cx,
            );
        } else if message["action"] == "pickAttachments" {
            self.pick_files(message["selection"].as_str(), cx);
        }
    }

    #[cfg(not(ghostex_web))]
    fn pick_files(&mut self, selection: Option<&str>, cx: &mut Context<Self>) {
        use crate::app::helpers::file_dialog::*;

        let folders = match selection {
            Some("folders") => Some(true),
            Some("files") => Some(false),
            _ => None,
        };
        let kind = if folders == Some(true) {
            FileDialogKind::Folder
        } else {
            FileDialogKind::File
        };
        let picked = cx.prompt_for_paths(crate::GhostexGpuiApp::attachment_path_prompt_options(
            true, folders,
        ));
        let view = self.view.downgrade();
        cx.spawn(async move |_, cx| match await_file_dialog(picked).await {
            FileDialogOutcome::Picked(paths) => {
                let paths = paths
                    .iter()
                    .map(|path| path.to_string_lossy().into_owned())
                    .collect();
                let _ = view.update(cx, |view, cx| {
                    view.attach_picked_paths(paths, cx);
                });
            }
            FileDialogOutcome::Cancelled => {}
            FileDialogOutcome::Unavailable(reason) => {
                log_file_dialog_unavailable("pageChangeBox.pickAttachments", &reason);
                let instead = if folders == Some(true) {
                    "Drag folders onto the box instead."
                } else {
                    "Drag files onto the box, or paste them instead."
                };
                cx.update(|cx| toast("warning", kind.title(), instead, cx));
            }
        })
        .detach();
    }

    #[cfg(ghostex_web)]
    fn pick_files(&mut self, _selection: Option<&str>, cx: &mut Context<Self>) {
        crate::app::web_host::browser_files::pick(self.view.downgrade(), cx);
    }

    fn leave_later(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(KEEP_WORDS_FOR).await;
            if let Some(this) = this.upgrade() {
                cx.update(|cx| leave_outbox(this, cx));
            }
        })
        .detach();
    }
}

impl Render for PageChangeBox {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = ChatAppearance::current_with_glass(
            &self.view.read(cx).snapshot,
            crate::app::helpers::window_glass_active_in(window),
        );
        let s = p.scale;
        // In the box's own centred column, so its edges line up with the box's.
        let failure = self.failure.clone().map(|why| {
            div()
                .id("page-change-failure")
                .role(gpui::Role::Alert)
                .flex()
                .w_full()
                .justify_center()
                .child(
                    self.view.read(cx).composer_column(&p, false).child(
                        div()
                            .px(px(4.0 * s))
                            .pt(px(8.0 * s))
                            .text_size(px(12.0 * s))
                            .line_height(px(16.0 * s))
                            .text_color(gpui::rgb(if p.light { 0xb42318 } else { 0xf0a3a3 }))
                            .child(format!("Not sent: {why}")),
                    ),
                )
        });
        // No fill, line or title of its own: the box stands on the surface that holds the page,
        // where the page's Ask for changes and Submit floated.
        let content = div()
            .relative()
            .w_full()
            .flex()
            .flex_col()
            // The chat box brings its own room below it.
            .pb(px(4.0 * s))
            .children(failure)
            .child(self.view.clone());
        let leaving = self.leaving;
        let content = if cx.reduce_motion() {
            content
                .when(leaving, |content| content.opacity(0.0))
                .into_any_element()
        } else {
            content
                .with_animation(
                    ("page-change-fade", self.fades),
                    Animation::new(FADE).with_easing(gpui::ease_out_quint()),
                    move |content, delta| {
                        let there = if leaving { 1.0 - delta } else { delta };
                        content.opacity(there).top(px(RISE * s * (1.0 - there)))
                    },
                )
                .into_any_element()
        };
        div()
            .id("page-change-box")
            .flex_shrink_0()
            .w_full()
            .overflow_hidden()
            .font_family(p.font.clone())
            .child(content)
    }
}

/// Keeps a sent box alive after its page is gone, and moves it on (`page_box_resume`), until its
/// request is posted.
fn wait_in_outbox(sent: Entity<PageChangeBox>, cx: &mut App) {
    cx.default_global::<Outbox>().0.push(sent.clone());
    let waiting = sent.downgrade();
    drop(sent);
    cx.spawn(async move |cx| {
        let started = web_time::Instant::now();
        loop {
            cx.background_executor().timer(LOOK_AGAIN_EVERY).await;
            let Some(sent) = waiting.upgrade() else {
                return;
            };
            let still_waiting = cx.update(|cx| {
                cx.try_global::<Outbox>()
                    .is_some_and(|outbox| outbox.0.contains(&sent))
            });
            if !still_waiting {
                return;
            }
            if started.elapsed() > GIVE_UP_AFTER {
                cx.update(|cx| {
                    let page = sent.read(cx).page.clone();
                    page_change_asked(&page, false, cx);
                    toast(
                        "error",
                        "Change request not sent",
                        "Its files took too long. Open the page's Ask for changes to try again.",
                        cx,
                    );
                    leave_outbox(sent, cx);
                });
                return;
            }
            // Any window will do: only the text field's own clean-up asks for one.
            let window = cx.update(|cx| cx.windows().into_iter().next());
            if let Some(window) = window {
                let _ = window.update(cx, |_, window, cx| {
                    let view = sent.read(cx).view.clone();
                    view.update(cx, |view, cx| view.page_box_resume(window, cx));
                });
            }
        }
    })
    .detach();
}

fn leave_outbox(sent: Entity<PageChangeBox>, cx: &mut App) {
    cx.default_global::<Outbox>()
        .0
        .retain(|entry| entry != &sent);
}

#[cfg(not(ghostex_web))]
fn client_id() -> String {
    format!("native-desktop-{}", std::process::id())
}

#[cfg(ghostex_web)]
fn client_id() -> String {
    format!(
        "gpui-web-{}",
        crate::app::helpers::gpui_random_uuid_string().unwrap_or_default()
    )
}

impl PageChangeBox {
    /// Posts the request through the app's pending actions, which show it in the sidebar while it
    /// is on its way and after it failed.
    #[cfg(not(ghostex_web))]
    fn deliver(&mut self, change_id: &str, body: Value, cx: &mut Context<Self>) {
        crate::app::pending_actions::enqueue_live_page_hand_off(
            &json!({"type": "change", "changeId": change_id}),
            &self.page.id,
            &self.page.url,
            &body.to_string(),
            self.page.title.clone(),
            self.page.machine_id.clone(),
            self.page.sent_from.clone(),
            cx,
        );
        // The box's draft is marked as sent after the text was handed over.
        self.leave_later(cx);
    }

    /// Posts the request itself, trying again for a while; its words go back to the box when
    /// gxserver never took them.
    #[cfg(ghostex_web)]
    fn deliver(&mut self, _change_id: &str, body: Value, cx: &mut Context<Self>) {
        let page = self.page.clone();
        cx.spawn(async move |this, cx| {
            let sent = crate::app::native_chat::catch_up_page::send_page_change(&page, &body).await;
            let _ = this.update(cx, |this, cx| {
                let words = text(&body["note"]);
                let state = if sent.is_ok() { "settled" } else { "failed" };
                let why = sent.err().unwrap_or_default();
                crate::app::native_chat::catch_up_page::tell_page_change(
                    state,
                    &page.id,
                    &page.title,
                    &words,
                    &why,
                );
                crate::app::native_chat::catch_up_page::note_not_sent(
                    &page.id,
                    (state == "failed").then_some(why.as_str()),
                );
                if state == "failed" {
                    this.view
                        .update(cx, |view, cx| view.page_box_restore(&words, cx));
                }
                this.leave_later(cx);
            });
        })
        .detach();
    }
}

/// Lets the open chats show the page as being changed from the press on, or (`asked` off) take
/// that back.
#[cfg(not(ghostex_web))]
fn page_change_asked(page: &ChangePage, asked: bool, cx: &mut App) {
    crate::app::pending_actions::page_change_asked(
        &page.id,
        page.machine_id.as_deref(),
        &page.title,
        asked,
        cx,
    );
}

#[cfg(ghostex_web)]
fn page_change_asked(page: &ChangePage, asked: bool, _cx: &mut App) {
    crate::app::native_chat::catch_up_page::tell_page_change(
        if asked { "pending" } else { "failed" },
        &page.id,
        &page.title,
        "",
        "",
    );
}

#[cfg(not(ghostex_web))]
fn toast(level: &'static str, title: &str, description: &str, cx: &mut App) {
    let (title, description) = (title.to_string(), description.to_string());
    // The box may be told in the middle of the app's own update.
    cx.defer(move |cx| {
        if let Some(app) = crate::app::pending_actions::first_app(cx) {
            app.update(cx, |app, cx| {
                app.dispatch_gpui_app_modal_toast(level, &title, &description, cx)
            });
        }
    });
}

#[cfg(ghostex_web)]
fn toast(level: &'static str, title: &str, description: &str, cx: &mut App) {
    let (title, description) = (title.to_string(), description.to_string());
    cx.defer(move |cx| {
        if let Some(app) = crate::app::web_host::page_app() {
            let _ = app.update(cx, |app, cx| {
                app.dispatch_gpui_app_modal_toast(level, &title, &description, cx)
            });
        }
    });
}

//! What an island shows: its session's chat or terminal, or a web page, each a view of its own.

use gpui::{AnyElement, AnyView, App, Context, Entity, EntityId, FocusHandle, Subscription};

use super::page_pane::PagePane;
use super::stage::IslandsStage;
use super::terminal_pane::TerminalPane;
use super::view_pane::ViewPane;
use crate::app::element::cef_surface::CefSurface;
use crate::app::native_chat::indicator_overlay::{hosted_chat, hosted_picture};
use crate::app::native_chat::state::NativeChatView;

#[derive(Clone)]
pub(crate) enum Body {
    Chat(Entity<NativeChatView>),
    Terminal(Entity<TerminalPane>),
    Page(Entity<PagePane>),
    View(Entity<ViewPane>),
}

impl Body {
    pub(super) fn id(&self) -> EntityId {
        match self {
            Self::Chat(chat) => chat.entity_id(),
            Self::Terminal(pane) => pane.entity_id(),
            Self::Page(pane) => pane.entity_id(),
            Self::View(pane) => pane.entity_id(),
        }
    }

    pub(super) fn view(&self) -> AnyView {
        match self {
            Self::Chat(chat) => chat.clone().into(),
            Self::Terminal(pane) => pane.clone().into(),
            Self::Page(pane) => pane.clone().into(),
            Self::View(pane) => pane.clone().into(),
        }
    }

    /// A chat's message box. Its text cursor blinks, and its text changes, without the chat hearing
    /// of it.
    pub(super) fn message_box(&self, cx: &App) -> Option<EntityId> {
        match self {
            Self::Chat(chat) => chat.read(cx).input.as_ref().map(Entity::entity_id),
            Self::Terminal(_) | Self::Page(_) | Self::View(_) => None,
        }
    }

    /// Runs `changed` whenever it looks different.
    pub(super) fn watch(
        &self,
        cx: &mut Context<IslandsStage>,
        changed: impl Fn(&mut IslandsStage, &mut Context<IslandsStage>) + Clone + 'static,
    ) -> Subscription {
        match self {
            Self::Chat(chat) => {
                let text = chat.read(cx).input.clone();
                let again = changed.clone();
                let chat = cx.observe(chat, move |stage, _, cx| changed(stage, cx));
                match text {
                    Some(text) => {
                        let text = cx.observe(&text, move |stage, _, cx| again(stage, cx));
                        Subscription::join(chat, text)
                    }
                    None => chat,
                }
            }
            Self::Terminal(pane) => cx.observe(pane, move |stage, _, cx| changed(stage, cx)),
            Self::Page(pane) => cx.observe(pane, move |stage, _, cx| changed(stage, cx)),
            Self::View(pane) => cx.observe(pane, move |stage, _, cx| changed(stage, cx)),
        }
    }

    /// A chat's message box is at its end; a terminal's rows and a page start at the top.
    pub(super) fn stands_on_its_end(&self) -> bool {
        matches!(self, Self::Chat(_))
    }

    pub(super) fn is_page(&self, cx: &App) -> bool {
        match self {
            Self::Page(_) => true,
            Self::View(pane) => pane.read(cx).is_page(),
            Self::Chat(_) | Self::Terminal(_) => false,
        }
    }

    /// The web page it shows, while that runs.
    pub(super) fn page<'a>(&self, cx: &'a App) -> Option<&'a Entity<CefSurface>> {
        match self {
            Self::Page(pane) => pane.read(cx).page(),
            Self::View(pane) => pane.read(cx).page(),
            Self::Chat(_) | Self::Terminal(_) => None,
        }
    }

    /// What in it takes the keys.
    pub(super) fn keyboard(&self, cx: &App) -> Option<FocusHandle> {
        match self {
            Self::Chat(chat) => chat.read(cx).composer_focus_handle(cx),
            Self::Terminal(pane) => pane.read(cx).keyboard(cx),
            Self::Page(pane) => pane.read(cx).keyboard(cx),
            Self::View(pane) => pane.read(cx).keyboard(cx),
        }
    }

    /// It had the keyboard when it was last drawn.
    pub(super) fn painted_focused(&self, cx: &App) -> bool {
        match self {
            Self::Chat(chat) => chat.read(cx).composer_painted_focused(),
            Self::Terminal(pane) => pane.read(cx).painted_focused(),
            Self::Page(pane) => pane.read(cx).painted_focused(),
            Self::View(pane) => pane.read(cx).painted_focused(),
        }
    }

    /// There is nothing to see of what it says yet.
    pub(super) fn waits(&self, cx: &App) -> bool {
        match self {
            Self::Chat(chat) => chat.read(cx).transcript_awaited(),
            Self::Terminal(pane) => pane.read(cx).waits(),
            Self::Page(pane) => pane.read(cx).waits(),
            Self::View(pane) => pane.read(cx).waits(),
        }
    }

    /// It fades in, which it tells nobody of, and a picture would keep the step it was taken in.
    pub(super) fn arrives(&self, cx: &App) -> bool {
        matches!(self, Self::Chat(chat) if chat.read(cx).transcript_arrives())
    }

    /// For who had it painted into a picture, which takes no input.
    pub(super) fn set_painted_focused(&self, focused: bool, cx: &App) {
        match self {
            Self::Chat(chat) => chat.read(cx).set_composer_painted_focused(focused),
            Self::Terminal(pane) => pane.read(cx).set_painted_focused(focused),
            Self::Page(pane) => pane.read(cx).set_painted_focused(focused),
            Self::View(pane) => pane.read(cx).set_painted_focused(focused),
        }
    }

    /// Around the live view: a chat's moving parts are drawn over it.
    pub(super) fn host(&self, view: AnyElement) -> AnyElement {
        match self {
            Self::Chat(chat) => hosted_chat(chat.entity_id(), view),
            Self::Terminal(_) | Self::Page(_) | Self::View(_) => view,
        }
    }

    /// The same around a picture of it, drawn this far from where it was taken.
    pub(super) fn host_picture(
        &self,
        by: gpui::Point<gpui::Pixels>,
        picture: AnyElement,
    ) -> AnyElement {
        match self {
            Self::Chat(chat) => hosted_picture(chat.entity_id(), by, picture),
            Self::Terminal(_) | Self::Page(_) | Self::View(_) => picture,
        }
    }

    /// A chat puts its menus and dialogs up in windows of their own, placed over the chat, so they
    /// go while it slides, and the ones it still owns come back where it stops.
    pub(super) fn hush(&self, sliding: bool, cx: &mut Context<IslandsStage>) {
        let Self::Chat(chat) = self else {
            return;
        };
        chat.update(cx, |chat, cx| {
            if sliding {
                chat.dismiss_windows_for_hidden_pane(cx);
            } else {
                chat.restore_windows_for_shown_pane(cx);
            }
        });
    }
}

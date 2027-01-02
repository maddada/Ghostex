//! What an island shows: its session's chat or terminal, or a web page, each a view of its own.

#[cfg(target_os = "macos")]
use gpui::AnyElement;
use gpui::{AnyView, App, Context, Entity, EntityId, FocusHandle, Subscription};

use super::page_pane::PagePane;
use super::stage::IslandsStage;
use super::terminal_pane::TerminalPane;
use super::view_pane::ViewPane;
use crate::app::element::cef_surface::CefSurface;
#[cfg(target_os = "macos")]
use crate::app::native_chat::indicator_overlay::{hosted_chat, hosted_picture};
use crate::app::native_chat::start_failure_card::StartFailureCard;
use crate::app::native_chat::state::NativeChatView;

#[derive(Clone)]
pub(crate) enum Body {
    Chat(Entity<NativeChatView>),
    Terminal(Entity<TerminalPane>),
    Page(Entity<PagePane>),
    View(Entity<ViewPane>),
    /// The chat or terminal that was to be here did not start.
    Failed(Entity<StartFailureCard>),
}

impl Body {
    pub(super) fn id(&self) -> EntityId {
        match self {
            Self::Chat(chat) => chat.entity_id(),
            Self::Terminal(pane) => pane.entity_id(),
            Self::Page(pane) => pane.entity_id(),
            Self::View(pane) => pane.entity_id(),
            Self::Failed(card) => card.entity_id(),
        }
    }

    pub(super) fn view(&self) -> AnyView {
        match self {
            Self::Chat(chat) => chat.clone().into(),
            Self::Terminal(pane) => pane.clone().into(),
            Self::Page(pane) => pane.clone().into(),
            Self::View(pane) => pane.clone().into(),
            Self::Failed(card) => card.clone().into(),
        }
    }

    /// Runs `changed` whenever it looks different.
    pub(super) fn watch(
        &self,
        cx: &mut Context<IslandsStage>,
        mut changed: impl FnMut(&mut IslandsStage, &mut Context<IslandsStage>) + 'static,
    ) -> Subscription {
        match self {
            Self::Chat(chat) => cx.observe(chat, move |stage, _, cx| changed(stage, cx)),
            Self::Terminal(pane) => cx.observe(pane, move |stage, _, cx| changed(stage, cx)),
            Self::Page(pane) => cx.observe(pane, move |stage, _, cx| changed(stage, cx)),
            Self::View(pane) => cx.observe(pane, move |stage, _, cx| changed(stage, cx)),
            Self::Failed(card) => cx.observe(card, move |stage, _, cx| changed(stage, cx)),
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
            Self::Chat(_) | Self::Terminal(_) | Self::Failed(_) => false,
        }
    }

    /// It is a web page that does not run yet, so there is a stand-in to see.
    #[cfg(not(target_os = "macos"))]
    pub(super) fn lacks_its_page(&self, cx: &App) -> bool {
        matches!(self, Self::View(pane) if pane.read(cx).lacks_its_page())
    }

    /// The web page it shows, while that runs.
    pub(super) fn page<'a>(&self, cx: &'a App) -> Option<&'a Entity<CefSurface>> {
        match self {
            Self::Page(pane) => pane.read(cx).page(),
            Self::View(pane) => pane.read(cx).page(),
            Self::Chat(_) | Self::Terminal(_) | Self::Failed(_) => None,
        }
    }

    /// What in it takes the keys.
    pub(super) fn keyboard(&self, cx: &App) -> Option<FocusHandle> {
        match self {
            Self::Chat(chat) => chat.read(cx).composer_focus_handle(cx),
            Self::Terminal(pane) => pane.read(cx).keyboard(cx),
            Self::Page(pane) => pane.read(cx).keyboard(cx),
            Self::View(pane) => pane.read(cx).keyboard(cx),
            Self::Failed(card) => Some(card.read(cx).focus_handle()),
        }
    }

    /// It had the keyboard when it was last drawn.
    pub(super) fn painted_focused(&self, cx: &App) -> bool {
        match self {
            Self::Chat(chat) => chat.read(cx).composer_painted_focused(),
            Self::Terminal(pane) => pane.read(cx).painted_focused(),
            Self::Page(pane) => pane.read(cx).painted_focused(),
            Self::View(pane) => pane.read(cx).painted_focused(),
            Self::Failed(card) => card.read(cx).painted_focused(),
        }
    }

    /// There is nothing to see of what it says yet.
    pub(super) fn waits(&self, cx: &App) -> bool {
        match self {
            Self::Chat(chat) => chat.read(cx).transcript_awaited(),
            Self::Terminal(pane) => pane.read(cx).waits(),
            Self::Page(pane) => pane.read(cx).waits(),
            Self::View(pane) => pane.read(cx).waits(),
            Self::Failed(_) => false,
        }
    }

    /// It fades in, which it tells nobody of, and a picture would keep the step it was taken in.
    pub(super) fn arrives(&self, cx: &App) -> bool {
        matches!(self, Self::Chat(chat) if chat.read(cx).transcript_arrives())
    }

    /// Its rows are on their way to a new place, which a picture would not show.
    pub(super) fn glides(&self, cx: &App) -> bool {
        matches!(self, Self::Chat(chat) if chat.read(cx).moves_in_parts())
    }

    /// The card this frame draws it in: its left edge in the window, its width, and the width it is
    /// laid out for.
    pub(super) fn lies_in(&self, left: f32, width: f32, laid_out: f32, cx: &App) {
        if let Self::Chat(chat) = self {
            chat.read(cx).glide.lies_in(left, width, laid_out);
        }
    }

    /// A terminal takes its grid from the scene. A browser can lay out at the destination
    /// while the frame around it still follows the spring.
    pub(super) fn may_resize(&self, island: &ghostex_islands_core::IslandFrame, cx: &App) {
        if let Self::Terminal(pane) = self {
            pane.read(cx).may_resize(island.resizes);
        }
        if island.resizes
            && let Some(page) = self.page(cx)
        {
            let widths = (matches!(self, Self::Page(_)) && island.scale == 1.0)
                .then_some((island.content.w, island.target_width));
            page.read(cx).follow_width(widths);
        }
    }

    /// For who had it painted into a picture, which takes no input.
    pub(super) fn set_painted_focused(&self, focused: bool, cx: &App) {
        match self {
            Self::Chat(chat) => chat.read(cx).set_composer_painted_focused(focused),
            Self::Terminal(pane) => pane.read(cx).set_painted_focused(focused),
            Self::Page(pane) => pane.read(cx).set_painted_focused(focused),
            Self::View(pane) => pane.read(cx).set_painted_focused(focused),
            Self::Failed(card) => card.read(cx).set_painted_focused(focused),
        }
    }

    /// Around the live view: a chat's moving parts are drawn over it.
    #[cfg(target_os = "macos")]
    pub(super) fn host(&self, view: AnyElement) -> AnyElement {
        match self {
            Self::Chat(chat) => hosted_chat(chat.entity_id(), view),
            Self::Terminal(_) | Self::Page(_) | Self::View(_) | Self::Failed(_) => view,
        }
    }

    /// The same around a picture of it, drawn this far from where it was taken.
    #[cfg(target_os = "macos")]
    pub(super) fn host_picture(
        &self,
        by: gpui::Point<gpui::Pixels>,
        picture: AnyElement,
    ) -> AnyElement {
        match self {
            Self::Chat(chat) => hosted_picture(chat.entity_id(), by, picture),
            Self::Terminal(_) | Self::Page(_) | Self::View(_) | Self::Failed(_) => picture,
        }
    }

    /// A chat hushed for the overview says nothing of what changes in it, and its picture would
    /// stand still while an agent answers.
    pub(super) fn set_pictured(&self, pictured: bool, cx: &mut Context<IslandsStage>) {
        if let Self::Chat(chat) = self {
            chat.update(cx, |chat, _| chat.pictured = pictured);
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

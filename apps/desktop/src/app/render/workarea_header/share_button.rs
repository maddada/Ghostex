//! The chat header's Share button (Ghostex Collab): "Share" on a chat of this computer, "Shared"
//! with how many are watching once its link is live; it opens the Share popover
//! (window/collab_share.rs).
//!
//! CDXC:Collab 2026-11-07 DECISION:
//! User (Q1615): "Where Share lives: a button in the chat header." It is the one place that says a chat is shared, so the header gets no second "Shared" pill.
//!
//! CDXC:Collab 2026-11-08 DECISION:
//! User (#495, Q1732): Collab is an extension; the Share button shows only once it is installed and running on this computer (the chat's `collab` part is there).

use std::cell::{Cell, RefCell};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Bounds, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _,
    Pixels, StatefulInteractiveElement as _, Styled as _, div, px,
};
use gpui_component::ElementExt as _;

use crate::app::consts::*;
use crate::app::core::*;
use crate::app::helpers::titlebar::chrome_colors::*;
use crate::app::model::agents_terminal_startup::runtime_sessions::*;
use crate::app::window::titlebar_panels::*;
use ghostex_gx_core::SessionKey;

thread_local! {
    /// Where the button was last painted, for its popover to hang from.
    static ANCHOR: Cell<Option<Bounds<Pixels>>> = const { Cell::new(None) };
    /// The chat the open popover is about.
    static TARGET: RefCell<Option<SessionKey>> = const { RefCell::new(None) };
}

/// Where the Share popover hangs from when the button is not drawn (it is in the ⋯ menu).
pub(crate) fn set_share_anchor(anchor: Option<Bounds<Pixels>>) {
    if anchor.is_some() {
        ANCHOR.with(|cell| cell.set(anchor));
    }
}

/// The chat the Share popover was opened for.
pub(crate) fn share_target() -> Option<SessionKey> {
    TARGET.with(|target| target.borrow().clone())
}

/// What the button says of a chat's Collab part.
pub(crate) fn share_label(collab: &serde_json::Value) -> String {
    match (
        collab["shared"] == true,
        collab["viewerCount"].as_u64().unwrap_or(0),
    ) {
        (false, _) => "Share".to_string(),
        (true, 0) => "Shared".to_string(),
        (true, count) => format!("Shared \u{b7} {count}"),
    }
}

impl GhostexGpuiApp {
    /// The focused chat, when it can be shared from here.
    fn share_button_chat(
        &self,
    ) -> Option<(
        SessionKey,
        gpui::Entity<crate::app::native_chat::state::NativeChatView>,
    )> {
        self.share_chat_of(self.session_details_target_session()?)
    }

    /// The chat of `session`, when it can be shared from here (it runs on this computer).
    fn share_chat_of(
        &self,
        session: TerminalSessionId,
    ) -> Option<(
        SessionKey,
        gpui::Entity<crate::app::native_chat::state::NativeChatView>,
    )> {
        let key = self.workspace_terminal_session_key(session)?;
        if key.machine != ghostex_gx_core::MachineId::Local {
            return None;
        }
        Some((key, self.native_chat_view_for_shell_session(session)?))
    }

    /// The Collab part of `session`'s chat, when it can be shared from here. None while Collab isn't
    /// installed (or is stopped) on this computer, so there is no Share.
    pub(crate) fn share_button_collab(
        &self,
        session: TerminalSessionId,
        cx: &gpui::App,
    ) -> Option<serde_json::Value> {
        let (_, chat) = self.share_chat_of(session)?;
        let collab = chat.read(cx).snapshot["collab"].clone();
        (!collab.is_null()).then_some(collab)
    }

    pub(crate) fn render_workarea_header_share_button(
        &self,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        self.render_share_button(self.session_details_target_session()?, 1.0, cx)
    }

    /// The button for the chat of `session`, which is the one in front, `scale` times as big.
    pub(crate) fn render_share_button(
        &self,
        session: TerminalSessionId,
        scale: f32,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        let collab = self.share_button_collab(session, cx)?;
        let shared = collab["shared"] == true;
        let label = share_label(&collab);
        let open = self.titlebar_popup_menu_open(GpuiTitlebarPopupKind::CollabShare);
        let text = titlebar_active_text_color();
        let tooltip = if shared {
            collab["watching"]
                .as_str()
                .map(str::to_string)
                .unwrap_or_else(|| "Shared through Ghostex Collab".to_string())
        } else {
            "Share this chat through a link".to_string()
        };
        Some(
            div()
                .id("ghostex-gpui-workarea-header-share")
                .role(gpui::Role::Button)
                .aria_label(label.clone())
                .flex()
                .flex_shrink_0()
                .items_center()
                .gap(px(5.0 * scale))
                .h(px(TITLEBAR_CONTROL_HEIGHT * scale))
                .px(px(TITLEBAR_BUTTON_HORIZONTAL_PADDING * scale))
                .rounded(px(TITLEBAR_BUTTON_RADIUS * scale))
                .cursor_default()
                .text_size(px(12.0 * scale))
                .text_color(text)
                .when(cfg!(target_os = "windows"), |this| this.occlude())
                .when(open, |this| this.bg(titlebar_button_hover_color()))
                .hover(|this| this.bg(titlebar_button_hover_color()))
                .child(
                    crate::app::helpers::titlebar::header_pins_look::header_icon_at(
                        ghostex_gx_core::protocol::collab_icon::COLLAB_ICON_PATH,
                        text,
                        scale,
                    ),
                )
                .when(shared, |this| {
                    this.child(
                        div()
                            .size(px(6.0 * scale))
                            .rounded_full()
                            .bg(gpui::rgb(0x4ade80)),
                    )
                })
                .child(label)
                .tooltip(move |window, cx| {
                    crate::app::screenshot_mode::tooltip(tooltip.clone()).build(window, cx)
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        this.toggle_collab_share_popover(window, cx);
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    super::header_pins::header_slot_right_click(
                        super::header_pins::HeaderSlot::Share,
                        cx,
                    ),
                )
                .on_prepaint(|bounds, _, _| ANCHOR.with(|anchor| anchor.set(Some(bounds))))
                .into_any_element(),
        )
    }

    /// The Share popover's Review: the keyboard goes to the chat box of the shared chat, right under
    /// the waiting message's card (Decline, Edit, Send).
    pub(crate) fn focus_collab_review(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some((key, chat)) = self.share_button_chat() else {
            return;
        };
        if share_target().as_ref() != Some(&key) {
            return;
        }
        chat.update(cx, |chat, cx| chat.focus_composer_from_hotkey(window, cx));
    }

    /// Opens (or closes) the Share popover under the header button.
    pub(crate) fn toggle_collab_share_popover(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let open = self.titlebar_popup_menu_open(GpuiTitlebarPopupKind::CollabShare);
        let Some((key, _)) = self.share_button_chat() else {
            return;
        };
        let same = share_target().as_ref() == Some(&key);
        if open {
            self.set_gpui_titlebar_popup_open(
                GpuiTitlebarPopupKind::CollabShare,
                false,
                None,
                window,
                cx,
            );
            if same {
                return;
            }
        }
        TARGET.with(|target| *target.borrow_mut() = Some(key));
        let anchor = ANCHOR.with(|anchor| anchor.get());
        self.set_gpui_titlebar_popup_open(
            GpuiTitlebarPopupKind::CollabShare,
            true,
            anchor,
            window,
            cx,
        );
    }
}

//! A coordinator's board beside its chat: the Board pill opens it as its own column docked on the
//! right when the pane has room, else as a floating card over the chat box like the other pill
//! menus. Groups, rows, tags, folds and counts come from the core
//! (packages/gx-chat-core/src/extras/coordinator_board.rs, where the user's decision lives); this
//! decides where the board goes and draws it.
//!
//! The same board also opens as columns over the chat, one per group with its rows as cards: a
//! large chat menu window like the Chat Resources modal (resource_modal.rs). Which of the two the
//! Board pill opens is the `coordinatorBoardView` setting, which the switch at the top of either
//! view changes.
//!
//! CDXC:Coordinators 2026-11-05 DECISION:
//! User, of the day-in-the-life columns on the design page: "I like that board view too btw! Want
//! the ability to see that as pop up please not just the sidebar one", then "i want both the list
//! showing as a side pane and the board view to show as an overlay (user can switch which gets
//! shown and we save that as default for them until they change it)". So the Board pill opens the
//! view last picked: the list beside the chat (docked, or floating where the chat is narrow) or the
//! columns over it. A switch in each view's header picks the other and saves it as the setting
//! (Settings > Coordinators > Coordinator board opens as), shared by every chat and window of this Ghostex.
//! The web page cannot save settings, so there the switch lasts while the page is open. The phone
//! shows the list as a sheet.
//!
//! SEE-ALSO: apps/mobile/app/src/chat/native/cards/CoordinatorBoard.tsx (the phone's sheet),
//! session_details/mod.rs (the other docked column, whose slide this reuses).

use crate::app::helpers::menu_letters::{menu_key_cell, menu_letter_reader, menu_row_key};
use ghostex_gx_core::menu_letters::{MenuLetter, MenuRowLetters};

use super::{
    appearance::{ChatAppearance, ChatFilledButton as _},
    state::NativeChatView,
    transcript::text,
};
use super::{
    byte_offset_to_utf16_clamped, catch_up_page, chat_text_look, inbox_catch_up, inbox_hold,
    option_menu, row_click, work_actions, work_cards, work_topic,
};
use crate::app::native_chat::cursor::ChatCursor as _;
use crate::app::native_sidebar::{SIDEBAR_MENU_ROW_HEIGHT, SIDEBAR_MENU_SEPARATOR_HEIGHT};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    ScrollHandle, StatefulInteractiveElement as _, Styled as _, WeakEntity, Window, div, px, rgb,
    svg,
};
use gpui_component::ElementExt as _;
use serde_json::{Value, json};

mod card;
mod card_menu;
mod columns;
mod dock;
mod focus;
mod look;
mod measures;
mod optimistic;
mod view;

pub(crate) use card::*;
pub(crate) use card_menu::*;
pub(crate) use focus::*;
pub(super) use look::*;
pub(crate) use measures::*;
pub(super) use optimistic::*;
pub(crate) use view::*;

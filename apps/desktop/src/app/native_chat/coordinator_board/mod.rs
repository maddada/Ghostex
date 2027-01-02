//! A coordinator's board beside its chat: the Board pill opens it as its own column docked on the
//! right when the pane has room, else as a card over the chat (over_chat.rs) with the same list. Groups, rows, tags, folds and counts come from the core
//! (packages/gx-chat-core/src/extras/coordinator_board/, where the user's decision lives); this
//! decides where the board goes and draws it.
//!
//! CDXC:Coordinators 2026-12-30 DECISION:
//! User, of the Columns button on the Work panel: "remove columns i dont want it". The list is the
//! only view. Supersedes 2026-11-05's columns over the chat with their switch and settings.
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
    inbox_search, option_menu, row_click, work_actions, work_cards, work_topic,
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
mod dock;
mod focus;
mod look;
mod measures;
mod optimistic;
mod over_chat;
mod remove_badge;
mod view;
mod width;

pub(crate) use card::*;
pub(crate) use card_menu::*;
pub(crate) use focus::*;
pub(super) use look::*;
pub(crate) use measures::*;
pub(super) use optimistic::*;
pub(crate) use view::*;
pub(crate) use width::*;

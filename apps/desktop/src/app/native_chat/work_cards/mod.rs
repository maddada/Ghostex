//! A coordinator's work item cards under its replies (`workCards` in the chat core's document,
//! gx-chat-core extras/work_cards/mod.rs, which holds the user's decision): a card per item the turn
//! changed, with its status, where it stands, who has the ball and how long ago, and a card per
//! ask with its answer buttons; an item's earlier cards and settled asks fold to one quiet line.
//! The phone draws the same cards in apps/mobile/app/src/chat/native/cards/WorkCards.tsx.
//!
//! Titles are the chat's body text (its prose size and Text strength); second lines, folds and the
//! Moving row's names are its muted text at the same size, so the cards read as the chat does and
//! follow Chat zoom and Text strength live.
//!
//! CDXC:Coordinators 2026-11-10 DECISION:
//! User, on the opened Moving list: "the font size must match the font size of the chat here please
//! and same text strength should apply". Chips and the status and age labels stay small: they
//! are labels, not text to read.
//!
//! The buttons are neutral fills, never the dark primary fill, because the card sits on the chat's
//! glass (the user's standing rule: no black fills on glass).

use super::chat_text_look::{PROSE_LINE_HEIGHT, PROSE_SIZE};
use super::pills_strip::STRIP_PAD_X;
use super::{appearance::ChatAppearance, state::NativeChatView, transcript::text};
use super::{
    approval_text, cards, composer, coordinator_board, disclosure_motion, fonts, inbox_blocked,
    inbox_hold, inbox_pings, inbox_search, inbox_statuses, inter_agent_message, link_words,
    new_session_welcome, option_menu, pills_strip, recent_panel, rich_markdown, row_click,
    run_command, state, sticky_section, work_actions, work_cards, working_card,
};
use crate::app::native_chat::cursor::ChatCursor as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px, svg,
};
use serde_json::{Value, json};

mod card_stack;
mod command;
mod computer_row;
mod dock;
mod dock_lists;
mod fold_all;
mod header;
mod look;
mod panel_inbox;
mod recent;
mod row;
mod row_parts;
mod sizes;
mod words;

pub(super) use dock::dock_limit;
pub(super) use dock_lists::{CATCH_UP, DockLists, DockRows, KeptLists, SEARCH, StatusSection};
pub(super) use header::*;
pub(crate) use look::dock_row_mark;
pub(super) use look::*;
pub(super) use recent::*;
pub(super) use row_parts::FOR_AGENTS;
pub(super) use sizes::*;
use words::*;

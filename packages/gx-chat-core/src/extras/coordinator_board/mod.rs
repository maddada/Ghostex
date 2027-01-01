//! A coordinator's board, beside its chat: its lines of work grouped by who has the ball, which the
//! Board pill opens. gxserver decides each thread's and item's group (server/src/coordinators/board.rs)
//! and sends the board inside `coordinatorThreads` (`board`); this adds the chat's own unanswered
//! questions to Needs you, folds and caps the groups, words every row and tag once for every
//! renderer, and counts the pill.
//!
//! CDXC:Coordinators 2026-11-05 DECISION:
//! User, after the design pages (Q1236 side panel, Q1243 "Yes, build it"): one list grouped by
//! status beside the chat, groups in the order Later, Needs you, Blocked, In progress, Done ("shift
//! Later to be most left one"), and after the first build "please move ideas to the top above
//! later", so Ideas comes first, folded; tags say what a row is (its thread, question or
//! item, its PR with a CI dot, its release, its computer, untested); and "keep this board light":
//! a few rows per group with "N more", Done for today only and folded. A row opens its thread, its
//! question card or its link. The user's words on the groups are in server/src/coordinators/board.rs.
//! SEE-ALSO: apps/desktop/src/app/native_chat/coordinator_board/ (the side panel),
//! apps/mobile/app/src/chat/native/cards/CoordinatorBoard.tsx (the phone's sheet).

use ghostex_gx_protocol::{answer_in_words, answer_with_note, note_beside};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::document::ChatPill;
use crate::state::{ChatContext, ChatState, Stamped};

mod answers;
mod build;
mod changes;
mod kept;
mod on_record;
mod pills;
mod questions;
mod row;
mod types;

pub use answers::*;
pub use build::*;
pub use changes::*;
pub use kept::*;
pub(crate) use on_record::{bubbles_on_their_way, of_requests, row, OnRecord};
pub use on_record::{settle_record, AnswersRecord};
pub use pills::*;
use questions::*;
pub use row::*;
pub use types::*;

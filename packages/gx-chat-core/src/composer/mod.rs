//! Family d: the composer. Drafts, the queue, submission, suggestions, references, attachments,
//! the session note and the keys.
//!
//! This directory is family d's alone. It owns `ChatState::composer` and the document keys listed
//! for family d in `docs/2026-09-21/rust-chat/FAMILIES.md`.

pub mod actions;
pub mod arrived;
pub mod attaching;
pub mod attachment_moves;
pub mod auto_list;
pub mod catch_up;
pub mod clear_arm;
pub mod code_blocks;
pub mod compact_prompt;
pub mod delivery;
pub mod delivery_card;
pub mod delivery_words;
pub mod document;
pub mod draft_sync;
pub mod files_links;
pub mod first_message;
pub mod ghostex_skills;
pub mod history;
pub mod host_actions;
pub mod json;
pub(crate) mod kept_pictures;
pub mod keys;
pub mod layout;
pub mod links;
pub mod long_paste;
pub mod model_mentions;
pub mod next_message;
pub mod note;
pub mod page_box;
pub mod policy;
pub mod pull_requests;
pub mod queries;
pub mod queue;
pub mod queue_early;
pub mod queue_edit;
pub mod queue_press;
pub mod queue_take_back;
pub mod quote_pills;
pub mod reference_menu;
pub mod reference_pills;
pub mod references;
pub mod review_comments;
pub mod row;
pub mod secret_like;
pub mod sent_history;
pub mod session_projects;
pub mod side_chat;
pub mod skill_invocation;
pub mod slash_catalogs;
pub mod slash_commands;
pub mod storage;
pub mod submission;
pub mod suggestions;
pub mod terminal_snippets;
pub mod text;
pub mod transcript_menu;
pub mod trigger;
pub mod unsend;
pub mod upload_tokens;
pub mod view;
pub mod view_drafts;

pub mod send;
pub mod settle;

pub use crate::composer::actions::handle;
pub use crate::composer::document::document;
pub use crate::composer::queries::{
    composer_key_intent, composer_references, reference_menu, send_blocked_toast, transcript_menu,
};
pub use crate::composer::settle::settle;

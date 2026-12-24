//! Family f: the extras. The minimap, transcript search, the subagent viewer, the agent fleet and
//! task panels, the working strip, the terminal tail, the empty state and Save to Markdown.
//!
//! This directory is family f's alone. It owns `ChatState::extras` and the document keys listed
//! for family f in `docs/2026-09-21/rust-chat/FAMILIES.md`.

pub mod actions;
pub mod activity;
pub mod agent_fleet;
pub mod agent_message_bubbles;
pub mod agent_tasks;
pub mod agents;
pub mod autopilot;
pub mod autopilot_card;
pub mod background_tasks;
pub mod being_built;
pub mod being_built_reading;
pub mod boosts;
pub mod branch_picker;
pub mod chat_extensions;
pub mod chat_pills;
pub mod chief_welcome;
pub mod collab;
pub mod composer_cards;
pub mod coordinator_board;
pub mod coordinator_quality;
pub mod coordinator_threads;
pub mod dock_approvals;
pub mod dock_stack;
pub mod docs_question;
pub mod document;
pub mod gbot_desk;
pub mod inbox_catch_up;
pub mod inbox_fold;
pub mod inbox_hold;
pub mod inbox_pings;
pub mod inbox_review;
pub mod inbox_statuses;
pub mod minimap;
pub mod minimap_rail;
pub mod native_switch;
pub mod needs_you;
pub mod needs_you_command;
pub mod new_chat_tips;
pub mod panels;
pub mod recent_answers;
pub mod relayed_approvals;
pub mod report;
pub mod row_snooze;
pub mod save_markdown;
pub mod save_markdown_paths;
pub mod saved_copy;
pub mod search;
pub mod secret_requests;
pub mod session_details;
pub mod settle;
pub mod side_chats;
pub mod subagent;
pub mod subagent_rows;
pub mod subagent_target;
pub mod terminal_tail;
pub mod terminal_tail_format;
pub mod time;
pub mod transcript_search;
pub mod welcome;
pub mod where_pill;
pub mod work_cards;
pub mod work_panel;
pub mod work_source;
pub mod working_card;
pub mod working_card_label;
pub mod working_strip;
pub mod working_words;

pub use crate::extras::actions::handle;
pub use crate::extras::document::{document, document_with_board};
pub use crate::extras::minimap::markers;
pub use crate::extras::settle::settle;
pub use crate::extras::subagent_rows::{row_detail as subagent_row_detail, rows as subagent_rows};

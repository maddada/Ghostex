pub(crate) mod appearance;
pub(crate) mod composer;
pub(crate) mod diagnostics;
pub(crate) mod render;
pub(crate) mod session_details;
pub(crate) mod state;
pub(crate) mod transcript;

mod account_bar;
mod account_switch_card;
mod account_switch_card_view;
pub(crate) mod actions;
mod agent_fleet;
mod agent_message_bubble;
mod agent_reply_bubble;
mod agent_tasks;
mod announcements;
mod answer_anchor;
mod answer_attachments;
mod answers_menu;
mod api_error_card;
mod approval;
mod approval_text;
mod approval_why;
mod ask_card;
mod ask_piece;
mod async_questions;
mod attachment_previews;
mod attachments;
mod autopilot_cards;
mod background_tasks;
mod being_built;
mod being_built_panel;
mod binding;
mod boosts;
mod box_notes;
mod box_picker;
mod card_keys;
mod cards;
mod carry_attachments;
mod catch_up;
pub(crate) mod catch_up_page;
pub(crate) mod chat_extension_slots;
mod chat_hotkeys;
mod chat_pills;
mod chief_welcome;
pub(crate) mod child_window;
mod choice_rows;
mod clear_armed;
mod collab;
mod compact_prompt;
mod compaction_row;
mod completed_work_row;
mod composer_animation;
mod composer_attach;
mod composer_cards;
mod composer_code;
mod composer_drop;
mod composer_host;
mod composer_not_ready;
mod composer_references;
mod composer_rows;
mod composer_scroll;
mod coordinator_board;
mod coordinator_threads;
mod coordinator_v2_chip;
pub(crate) mod cursor;
mod deferred_work;
mod delivery_card;
pub(crate) mod dictation;
mod disclosure_body;
mod dock_ask_modal;
mod dock_row_card;
mod draft_project_picker;
pub(crate) mod edit_shortcuts;
mod error_card;
pub(crate) mod file_actions;
mod file_change_card;
mod files_links;
mod first_message_card;
pub(crate) mod floating_card;
mod focus;
pub(crate) mod fonts;
mod fork_branches;
mod form_attachments;
pub(crate) mod frosted_overlay_window;
mod gbot_card;
mod gbot_desk;
pub(crate) mod glide;
pub(crate) mod image_viewer;
mod images;
mod inbox_blocked;
mod inbox_catch_up;
pub(crate) use ask_card::{RECOMMENDED_STAR_ROOM, recommended_corner_star};
pub(crate) use inbox_catch_up::look as card_deck;
pub(crate) use inbox_catch_up::low_room;
pub(crate) use inbox_catch_up::seats;
mod inbox_delivery_card;
mod inbox_hold;
mod inbox_pings;
mod inbox_search;
mod inbox_statuses;
pub(crate) mod item_sender;
pub(crate) mod steady_list;
mod thread_bubble;
pub(crate) use inbox_statuses::{review_blue, review_icon, suggestion_icon, suggestion_word};
pub(crate) use notice_card::{answers_explained, short_label};
pub(crate) use row_rest::{
    AGE_WIDTH, mark_text, pointer_can_hover, rating_mark, rating_of, repeat_mark, rest_mark,
    without_rating,
};
pub(crate) use suggestion_queue::{
    COMMENT_ICON, DISMISS_ICON, PAUSE_ICON, QUEUE_ICON, queue_answer_icon,
};
pub(crate) use tone_card::secret_lock_color;
pub(crate) use work_cards::dock_row_mark;
pub(crate) mod indicator_overlay;
mod inline_answers;
mod inter_agent_message;
mod launch;
mod link_words;
mod long_paste;
mod menu_toggle;
mod minimap;
mod mode_button;
mod mode_section;
mod native_switch_chip;
mod nested_scroll;
pub(crate) mod new_chat_tips;
mod new_session_welcome;
mod note;
mod notice;
mod notice_card;
mod open_questions;
mod pagination;
mod panel_blocks;
mod paste_watch;
pub(crate) mod plain_step;
mod question;
mod question_exchange;
mod question_form;
pub(crate) mod question_steps;
mod questions_list;
pub(crate) mod queue;
mod queue_drag;
mod queued_prompt_panel;
mod quiet_view;
mod quiet_view_hold;
mod quiet_work;
mod quote_pill_drag;
mod read_pictures;
mod recent_panel;
mod reference_menu;
mod relayed_answers;
mod relayed_approval;
mod remote_screen_pill;
mod reply_chip;
mod request_words;
mod resource_modal;
mod rewind;
mod row_click;
mod row_motion;
mod row_rest;
pub(crate) mod rpc;
mod run_command;
mod run_location;
mod runtime_worker;
mod scroll_bottom;
mod scrollbar;
mod search;
mod search_results;
mod secret_keyboard;
mod secret_panel;
mod secret_request;
mod secret_send_warning;
mod sent_history;
mod side_chats;
mod side_question;
pub(crate) mod sounds;
mod staged;
pub(crate) mod start_failure_card;
mod startup_delivery;
mod status_row;
mod status_rows;
mod sticky_section;
mod strip_overflow;
mod subagent_view;
mod suggestion_card;
mod suggestion_queue;
mod suggestion_reports;
mod system_cards;
mod terminal_ready;
mod theme_card;
mod thinking;
mod thinking_card;
mod tool_card;
mod tool_run;
mod tray_hotkeys;
mod tray_layout;
pub(crate) mod unsend;
mod user_message_look;
mod where_pill;
mod work_actions;
mod work_cards;
mod work_topic;
mod worktree_tray;

mod code_block;
pub(crate) mod keyboard;
pub(crate) mod links_pill;
mod markdown_links;
pub(crate) mod minimized_pages;
mod picture_markup;
mod pills_strip;
mod safety_stop;
mod saved_copy_line;
mod saved_draft_pill;
pub(crate) mod session_card;
// Settings' preview uses more of this look than the transcript does.
#[allow(dead_code)]
pub(crate) mod chat_text_look;
pub(crate) mod markdown_style;
// The preview half of the look is used by Settings' own include of this file.
mod chat_extensions;
mod hidden_work;
mod last_picture;
mod low_pane;
#[allow(dead_code)]
mod marked_look;
pub(crate) mod marked_sections;
mod math;
mod math_render;
mod maximized;
mod media_files;
mod mermaid;
mod mermaid_render;
mod message_actions;
mod message_spacing;
mod page_answers;
pub(crate) mod page_box;
mod page_card;
#[cfg(ghostex_web)]
pub(crate) use page_card::exported_page_url;
mod permission_card;
mod plan_card;
mod reply_arrival;
mod reply_attachments;
mod reply_folds;
mod reply_popover;
mod rich_markdown;
mod row_details;
mod row_reply;
mod selection_bar;
mod send_control;
mod send_popup;
mod send_tip;
mod send_watch;
mod sender_line;
mod tone_card;
mod toolbar;
mod transcript_host;
mod transcript_layout;
mod transcript_menu;
mod transcript_reveal;
mod transcript_stage;
mod visual;
mod visual_popup;

mod terminal_dialog;
mod terminal_picker;

mod option_menu;

mod option_pills;

pub(crate) mod context_meter;

mod context_editor;

mod suggestions;

mod clipboard;

mod disclosure_anchor;
mod disclosure_motion;
mod disclosure_reveal;
mod words_arrow;
mod workflow_card;
mod working_card;
mod working_spark;

pub(crate) mod zoom;

mod save_markdown;

mod table_picture;
pub(crate) mod table_preview;

/// UTF-16 code-unit offset for a UTF-8 `byte_offset` in `text`, clamped to a char boundary.
pub(in crate::app::native_chat) fn byte_offset_to_utf16_clamped(
    text: &str,
    byte_offset: usize,
) -> usize {
    let end = text.floor_char_boundary(byte_offset.min(text.len()));
    text[..end].encode_utf16().count()
}

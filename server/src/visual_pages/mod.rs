//! Chat visual pages: self-contained HTML pages an agent publishes with `ghostex show`, kept under
//! the gxserver state directory and served at `/visual/<id>` so a chat card can open them in a
//! browser page. `prepare` readies the page on the CLI side (local images, theme, CSP, the question
//! kit), `publish` is the authenticated route that stores it, `serve` answers the page itself.

mod answer_changes;
mod answer_notices;
mod answers;
mod assets;
mod autofix;
mod broadcast_mask;
mod broadcast_unmask;
mod builtin;
mod card_pages;
mod cards;
mod change_pictures;
mod change_send;
mod claude_copy;
mod claude_folder;
pub(crate) mod computer;
mod cover;
mod delivery;
mod dismissed;
mod doubled;
mod draft_carry;
mod drafts;
mod exported;
mod file_page;
mod fit;
mod forward;
mod gone;
mod guards;
mod guest;
#[cfg(test)]
mod hand_over_tests;
mod held;
mod images;
mod import;
mod kit;
mod linked;
mod markup;
mod media;
mod mentions;
pub(crate) mod moved;
mod names;
mod notice;
mod one_question;
mod outside_carry;
mod over;
pub(crate) mod parts;
mod people;
mod phone_pictures;
mod pick_markdown;
mod picture_maker;
mod prepare;
mod publish;
mod question_numbers;
mod questions;
mod retire;
pub(crate) mod saves;
mod scroll;
mod search_text;
mod section_numbers;
mod serve;
mod serve_lane;
mod shared;
mod size_report;
mod source;
pub(crate) mod space;
mod status_page;
mod store;
mod take_back;
mod taken;
mod theme;
mod thread_answers;
mod thumbnail;
mod user_actions;
mod version;
mod videos;

pub(crate) use answer_notices::{
    bring_back_answers, close as close_answer_notices, local_page_url, note_answers_seen,
    standing as answer_notices,
};
pub(crate) use answers::has_real_answers;
pub(crate) use answers::{
    deliver_message as deliver_chat_message, is_answers_route, mark_flow_page_seen,
    submit_from as submit_answers_from, submit_http as submit_answers_http, submit_outside_answers,
    ANSWERS_BODY_MAX_BYTES as VISUAL_PAGE_ANSWERS_BODY_MAX_BYTES,
};
pub(crate) use assets::{is_asset_route, serve_asset as serve_page_asset};
pub(crate) use autofix::autofix_page;
pub(crate) use builtin::with_app_block;
pub(crate) use card_pages::note_removed_from_queue as note_card_request_removed;
pub use cards::REPORT_VISUAL_PAGE_CARD_ENDPOINT;
pub(crate) use cards::{
    handle_report_http as handle_report_visual_page_card_http, is_card_route,
    submit_http as submit_card_http,
};
pub(crate) use change_send::is_newer_version;
pub(crate) use claude_copy::handle_send_page_to_claude_http;
pub use claude_copy::SEND_PAGE_TO_CLAUDE_ENDPOINT;
pub(crate) use claude_folder::{write_claude_folder, ClaudeFolder, INDEX as CLAUDE_INDEX};
#[cfg(test)]
pub(crate) use delivery::thread_target_session_for_test;
pub(crate) use delivery::{
    is_retried_answer_send, plain_reason as plain_send_reason, resume as resume_answer_deliveries,
    retry as retry_answer_delivery, shared_status as shared_answer_status,
};
pub(crate) use dismissed::{dismiss_elsewhere, dismissal_name, reopen_elsewhere};
pub(crate) use doubled::doubled_page_refusal;
pub(crate) use draft_carry::has_unsent_edits;
pub(crate) use drafts::{is_draft_route, read as read_draft, save as save_draft};
pub use exported::EXPORT_VISUAL_PAGE_ENDPOINT;
pub(crate) use exported::{
    download as download_exported_page, exported_page,
    handle_export_http as handle_export_visual_page_http, is_export_route,
};
pub(crate) use file_page::{linked_page_summary, page_for_file};
pub(crate) use forward::{
    forward_thread_pages, forward_unpasted_thread_pages, forwarded_note,
    forwarded_thread_pages_key, handle_read_http as handle_read_visual_page_http, has_page_blocks,
    is_full_path_on_some_computer, note_forwarded_thread_pages, page_blocks, page_question_tags,
    read_forwarded_thread_pages, stored_page, with_forward_slashes_if_windows_path, ForwardPage,
    READ_VISUAL_PAGE_ENDPOINT,
};
pub(crate) use gone::{
    has_note as has_gone_note, lines as gone_lines, note_earlier as note_earlier_gone_pages,
};
pub(crate) use guards::{
    generic_title_refusal, internal_id_title_refusal, page_look_refusal, question_placement_refusal,
};
pub(crate) use guest::{
    guest_file_page, guest_page, guest_page_answers_message, save_guest_answers,
};
pub(crate) use held::{
    is_hold_route, note_answered as note_held_answered, submit_http as submit_hold_http,
};
pub(crate) use images::{is_image_route, read as read_page_image, save as save_page_image};
pub(crate) use import::{
    handle_import_http as handle_import_visual_page_answers_http,
    IMPORT_VISUAL_PAGE_ANSWERS_BODY_LIMIT_BYTES, IMPORT_VISUAL_PAGE_ANSWERS_ENDPOINT,
};
pub(crate) use linked::{follow as follow_page_link, is_link_route};
pub use markup::has_element;
pub(crate) use mentions::{is_mentions_route, read as read_page_mentions};
pub(crate) use names::page_names;
pub(crate) use notice::{dismiss as dismiss_page_notice, is_notice_route};
pub(crate) use over::{
    forget_over_reason, note_page_over, over_page_waits, page_asks, page_markup, PageAsks,
};
pub use parts::guide::answer as parts_guide;
pub(crate) use people::{is_people_route, note_seen as note_people_seen, read as read_page_people};
pub(crate) use phone_pictures::serve as serve_phone_picture;
pub use prepare::{page_too_large, prepare_app, prepare_page};
pub(crate) use prepare::{picture_source, prepare_written_page, PAGE_CONTENT_SECURITY_POLICY};
pub(crate) use publish::{
    another_sessions_page_waits, handle_publish_visual_page_http, note_pictures_of_unread_pages,
    publish_page, publish_system_page, published_page_metadata, published_page_summary,
    read_published_page_summary, rewrite_stored_page_tags, visual_block_for_published_page,
    PublishedPageSummary, PublishedPageSummaryRead, PUBLISH_VISUAL_PAGE_BODY_LIMIT_BYTES,
    PUBLISH_VISUAL_PAGE_ENDPOINT,
};
pub(crate) use question_numbers::{number_opened_page, number_stored_page};
pub(crate) use questions::{
    page_answered, page_overview, page_question_counts, page_questions, page_title, page_waits,
    stored_page_tags, written_questions, PageQuestion,
};
#[cfg(test)]
pub(crate) use retire::forget_retired;
pub use retire::RETIRE_VISUAL_PAGES_ENDPOINT;
pub(crate) use retire::{
    handle_retire_visual_pages_http, is_page_retired, page_id_of, read_retired_page_ids,
    retire_pages, retired_page_ids, take_back_retired_pages,
};
pub(crate) use saves::save_from_page;
pub(crate) use scroll::{handle as page_scroll, is_scroll_route};
pub(crate) use search_text::{
    page_files, page_record, page_words, PageFiles, PageRecord, PageWords,
};
pub(crate) use section_numbers::{section_numbers, SectionNumber};
pub(crate) use serve::{serve, PAGE_SCRIPT_QUERY, VISUAL_PAGE_ROUTE_PREFIX};
pub(crate) use shared::{
    online_page, shared_page, SHARED_PAGE_CONTENT_SECURITY_POLICY, SHARED_PAGE_SANDBOX,
};
pub(crate) use size_report::size_report;
pub(crate) use source::{
    handle_read_http as handle_read_visual_page_source_http,
    handle_refresh_http as handle_refresh_visual_page_http, READ_VISUAL_PAGE_SOURCE_ENDPOINT,
    REFRESH_VISUAL_PAGE_ENDPOINT,
};
pub(crate) use store::is_page_id;

/// A page for a browser that can't ask this Ghostex for the pictures kept beside it: the page check
/// and the pictures of a page's card.
pub(crate) fn with_pictures_inside(html: &str) -> String {
    // Enough for a check to see them; more than this and it gets smaller ones.
    let mut room = 48 * 1024 * 1024;
    videos::inside::pictures_inside(html.to_string(), &mut room, &videos::inside::local_film)
}

pub(crate) use status_page::block_markdown;
pub use status_page::{inline_markdown, render_status_page, StatusPage};
pub(crate) use store::each_page_record;
pub(crate) use store::{
    discard_page, is_page_gone, note_page_owners_moved, note_page_purpose, page_answered_at_ms,
    page_exists as page_is_stored, page_from_thread, page_purpose, page_records_generation,
    page_session_ref, page_source_path, prune_old_pages, read_import_page_record,
    repoint_page_session, same_page_content, source_key_of, was_scrolled, ImportPageRecord,
    VISUAL_PAGE_MAX_BYTES,
};
pub(crate) use take_back::{
    handle_http as handle_take_back_visual_page_answers_http, taken_back_pages,
    TAKE_BACK_ENDPOINT as TAKE_BACK_VISUAL_PAGE_ANSWERS_ENDPOINT,
};
pub(crate) use thumbnail::stored_picture;
pub(crate) use thumbnail::{
    handle_read_http as handle_read_visual_page_thumbnail_http,
    handle_store_http as handle_store_visual_page_thumbnail_http,
    READ_VISUAL_PAGE_THUMBNAIL_ENDPOINT, STORE_VISUAL_PAGE_THUMBNAIL_ENDPOINT,
};
#[cfg(test)]
pub(crate) use user_actions::resolve_page_target;
pub(crate) use user_actions::{
    active_change_request_titles_for_coordinator, handle_request_changes_http,
    handle_undo_withdraw_http, handle_withdraw_http, hydrate_page_resource_entry,
    is_request_changes_route, resume_pending_withdrawals, return_forgotten_change_requests,
    strip_page_action_envelopes, submit_request_changes_http, REQUEST_VISUAL_PAGE_CHANGES_ENDPOINT,
    UNDO_WITHDRAW_VISUAL_PAGE_ENDPOINT, WITHDRAW_VISUAL_PAGE_ENDPOINT,
};
pub(crate) use version::{is_modern_page, PAGE_VERSION_META_TAG};
pub(crate) use videos::film_picture;
pub use videos::inside::MAX_FILM_BYTES;
pub(crate) use videos::{
    carry_videos, check_page_video, check_shared_video, is_video_check_route, is_video_route,
    serve_video as serve_page_video, shared_copy, MediaReport,
};

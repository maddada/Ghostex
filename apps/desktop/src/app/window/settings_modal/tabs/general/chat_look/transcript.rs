//! Settings > Chat Transcript: a preview of a short chat on the left and every setting that
//! changes how the transcript looks on the right: its width, your messages and the agent's
//! replies, spacing, file edits and Quiet View (CDXC:Settings 2026-12-10 in chat_box.rs).
use super::super::super::super::catalog::SettingOption;
use super::super::super::super::fields::{
    SliderBinding, SliderSaver, reset_key, segmented_field, slider_number_field_with,
};
use super::super::super::super::page::PageBlock;
use super::super::super::super::store::SettingsStore;
use super::super::{GeneralCx, GeneralTab, save};
use super::page::{lit_row, page_sections};
use super::preview::transcript_preview;
use ghostex_settings_catalog::new_chats_open_in;
use gpui::{AnyElement, App, Context, Entity, Window};
use serde_json::{Map, json};
use std::rc::Rc;

const SECTION: &str = "chatTranscript";

/// Transcript width: one slider that reads Auto until it is dragged.
fn width_row(
    page: &mut GeneralTab,
    g: &GeneralCx,
    window: &mut Window,
    cx: &mut Context<GeneralTab>,
) -> Option<AnyElement> {
    // CDXC:Settings 2026-10-29 DECISION (cleanup Q20): Custom transcript width and Transcript
    // width are one slider. It reads Auto (the transcript matches the prompt composer) until it is
    // dragged, which turns the custom width on; its reset goes back to Auto.
    if !g.any_visible(
        SECTION,
        &[
            "sessionChatTranscriptWidthPercent",
            "sessionChatCustomTranscriptWidthEnabled",
        ],
    ) {
        return None;
    }
    let custom = g.values.bool("sessionChatCustomTranscriptWidthEnabled");
    let mut spec = g
        .spec(
            "sessionChatTranscriptWidthPercent",
            "Transcript width (%)",
            "The widest the centered transcript gets. Auto matches the prompt composer; drag to set a percentage of the window instead. Side panels you open take the empty space beside it first, so the text only narrows once none is left. The prompt composer keeps its standard width either way unless Chat box matches transcript width is on.",
        )
        .modified(
            g.values.is_modified("sessionChatTranscriptWidthPercent")
                || g.values.is_modified("sessionChatCustomTranscriptWidthEnabled"),
        );
    if !custom {
        spec = spec.readout("Auto");
    }
    let reset = Rc::new(
        |page: &mut GeneralTab, _window: &mut Window, cx: &mut Context<GeneralTab>| {
            let store = page.store.clone();
            store.update(cx, |store, cx| {
                store.reset_setting("sessionChatTranscriptWidthPercent", cx);
                store.reset_setting("sessionChatCustomTranscriptWidthEnabled", cx);
            });
        },
    );
    let (min, max) = (
        g.number("MIN_SESSION_CHAT_TRANSCRIPT_WIDTH_PERCENT"),
        g.number("MAX_SESSION_CHAT_TRANSCRIPT_WIDTH_PERCENT"),
    );
    let saver: SliderSaver = Rc::new(
        move |store: &Entity<SettingsStore>, value: f64, commit: bool, cx: &mut App| {
            let percent = value.round().clamp(min, max) as i64;
            store.update(cx, |store, cx| {
                if commit {
                    let mut patch = Map::new();
                    patch.insert(
                        "sessionChatTranscriptWidthPercent".to_string(),
                        json!(percent),
                    );
                    patch.insert(
                        "sessionChatCustomTranscriptWidthEnabled".to_string(),
                        json!(true),
                    );
                    store.apply_patch(patch, "settings:control", cx);
                    return;
                }
                if !store
                    .values()
                    .bool("sessionChatCustomTranscriptWidthEnabled")
                {
                    store.update_setting(
                        "sessionChatCustomTranscriptWidthEnabled",
                        json!(true),
                        cx,
                    );
                }
                store.update_setting_debounced(
                    "sessionChatTranscriptWidthPercent",
                    json!(percent),
                    cx,
                );
            });
        },
    );
    Some(slider_number_field_with(
        page,
        &g.p,
        spec,
        Some(reset),
        SliderBinding {
            key: "sessionChatTranscriptWidthPercent",
            min,
            max,
            step: g.number("SESSION_CHAT_TRANSCRIPT_WIDTH_PERCENT_STEP"),
        },
        g.values.f64("sessionChatTranscriptWidthPercent"),
        saver,
        window,
        cx,
    ))
}

/// A segmented row of catalog options.
fn segmented_row(
    page: &mut GeneralTab,
    g: &GeneralCx,
    key: &'static str,
    label: &str,
    description: &str,
    options: &str,
    cx: &mut Context<GeneralTab>,
) -> Option<AnyElement> {
    if !g.visible(SECTION, key) {
        return None;
    }
    let spec = g.spec(key, label, description);
    page.segmented(
        g,
        SECTION,
        key,
        spec,
        Some(reset_key::<GeneralTab>(key)),
        g.options(options),
        cx,
    )
}

/// New chats open in: Summary, Normal or Detailed.
fn new_chats_row(
    g: &GeneralCx,
    label: &str,
    description: &str,
    cx: &mut Context<GeneralTab>,
) -> Option<AnyElement> {
    let key = new_chats_open_in::SETTING_KEY;
    if !g.visible(SECTION, key) {
        return None;
    }
    let options: Vec<SettingOption> = new_chats_open_in::OPTIONS
        .iter()
        .map(|option| SettingOption {
            label: option.label.to_string(),
            value: option.value.to_string(),
        })
        .collect();
    let selected = new_chats_open_in::from_setting(Some(&g.values.value(key)));
    Some(segmented_field(
        &g.p,
        key,
        g.spec(key, label, description),
        Some(reset_key::<GeneralTab>(key)),
        &options,
        Some(selected),
        None,
        move |page: &mut GeneralTab, next: String, _window, cx| {
            save(page, key, new_chats_open_in::saved(&next), cx)
        },
        cx,
    ))
}

fn rows(
    page: &mut GeneralTab,
    g: &GeneralCx,
    window: &mut Window,
    cx: &mut Context<GeneralTab>,
) -> Vec<AnyElement> {
    let s = SECTION;
    let mut rows: Vec<(&'static str, Option<AnyElement>)> = Vec::new();
    rows.push((
        "sessionChatTranscriptWidthPercent",
        width_row(page, g, window, cx),
    ));
    rows.push(("chatMessageLayout", segmented_row(page, g, "chatMessageLayout", "Message layout", "Default puts your messages on the right as bubbles. Left aligned starts every message at the same left edge.", "CHAT_MESSAGE_LAYOUT_OPTIONS", cx)));
    rows.push(("chatUserMessageStyle", segmented_row(page, g, "chatUserMessageStyle", "Your messages", "How your messages stand out from the agent's: Default keeps the bubble, Band puts them on a soft full-width strip. Band also left-aligns them.", "CHAT_USER_MESSAGE_STYLE_OPTIONS", cx)));
    rows.push(("chatAgentReplyBubble", page.toggle(g, s, "chatAgentReplyBubble", "Agent replies in a bubble", "Show each agent reply in a bubble like your own messages, so replies stand apart from the work around them and from each other.", false, cx)));
    rows.push(("chatShowMessageSender", page.toggle(g, s, "chatShowMessageSender", "Show who sent each message", "Put the agent's name and model above each final reply, and \"You\" above your own messages.", false, cx)));
    rows.push(("chatMessageSpacing", segmented_row(page, g, "chatMessageSpacing", "Message spacing", "Compact puts messages closer together and keeps a small row under each message for its buttons, which show on hover.", "CHAT_MESSAGE_SPACING_OPTIONS", cx)));
    rows.push(("sessionChatFileEditPreviews", page.toggle(g, s, "sessionChatFileEditPreviews", "Show file edit previews", "Show the first seven code lines in each file edit. Turn off to show only the path and change counts.", false, cx)));
    // CDXC:SessionChat 2026-12-29 SEE-ALSO: the user's words on New chats open in, and why it saves false, true or a word, are in packages/settings-catalog/src/new_chats_open_in.rs.
    rows.push(("sessionChatDetailedView", new_chats_row(g, "New chats open in", "Summary shuts older replies to one line each. Normal shows every reply. Detailed also shows all the work between replies. More actions > View in a chat picks the view for that chat.", cx)));
    rows.push(("chatQuietViewChats", page.toggle(g, s, "chatQuietViewChats", "Other chats open in Quiet View", "Every other chat opens in Quiet View too: the work between two replies folds into one line you can click open. A chat's own choice in More actions > View comes first.", false, cx)));
    rows.push(("chatQuietViewExpandLast", page.toggle(g, s, "chatQuietViewExpandLast", "Expand the last turn in Quiet View", "While the agent works, show every step of the turn that is running instead of one line with its newest thought and the number of calls so far. It folds as soon as the agent stops.", false, cx)));
    rows.push(("chatQuietViewCalm", page.toggle(g, s, "chatQuietViewCalm", "Calm Quiet View", "Keep the turn that is running as one line that counts its time (Working · 1m 12s), and have each line name only its reports; open a line to see the tool calls and messages sent inside it.", false, cx)));
    rows.push(("chatVariedWorkingWords", page.toggle(g, s, "chatVariedWorkingWords", "Varied thinking words", "While the agent works, show a different playful word each turn (Pondering, Brewing and the like) instead of Thinking.", false, cx)));
    rows.push(("chatCopyOnSelect", page.toggle(g, s, "chatCopyOnSelect", "Copy on select", "Selecting text in a chat message copies it to the clipboard, as Copy on select does in the terminal. The chat box is not affected.", false, cx)));
    rows.push(("chatTypeToReply", page.toggle(g, s, "chatTypeToReply", "Type to reply", "With text selected in a chat message, start typing to open the Reply box with what you type in it, without clicking Reply first.", false, cx)));
    rows.into_iter()
        .filter_map(|(key, row)| row.map(|row| lit_row(key, row, cx)))
        .collect()
}

pub(in super::super) fn sections(
    page: &mut GeneralTab,
    g: &GeneralCx,
    window: &mut Window,
    cx: &mut Context<GeneralTab>,
) -> Vec<PageBlock> {
    if !g.search.subsection_visible(SECTION) {
        return Vec::new();
    }
    let rows = rows(page, g, window, cx);
    let width = g.values.f64("sessionChatTranscriptWidthPercent");
    page_sections(
        page,
        g,
        window,
        cx,
        SECTION,
        "Chat Transcript",
        rows,
        |p, state| transcript_preview(p, state, width),
    )
}

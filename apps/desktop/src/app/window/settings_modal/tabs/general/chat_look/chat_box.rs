//! Settings > Chat Box: a preview of the chat box on the left and every setting that changes it
//! on the right: its buttons, how it sends, queues and interrupts, and the cards above it.
//!
//! CDXC:Settings 2026-12-10 DECISION:
//! User (Q1151, on the Power User Flags picker): "please lets add a new page called Chat Box and do the same thing we did for sidebar and experience where we show an interactive preview of the app and the settings to affect that preview below / and we need a separate page also for the chat transcript itself please / this would make modifying these 2 way nicer". The chat box's rows left Chat for this page and the transcript's for Chat Transcript (transcript.rs), each with a preview (on top since 2026-12-10, the rows under it: CDXC:Settings 2026-12-10 in page.rs); keys, defaults and tiers are unchanged. The phone's Settings has no Chat page with these rows, so there is no phone part.
use super::super::super::super::page::PageBlock;
use super::super::{GeneralCx, GeneralTab};
use super::page::{lit_row, page_sections};
use super::preview::box_preview;
use gpui::{AnyElement, Context, Window};

const SECTION: &str = "chatBox";

fn rows(
    page: &mut GeneralTab,
    g: &GeneralCx,
    window: &mut Window,
    cx: &mut Context<GeneralTab>,
    mod_key: &'static str,
) -> Vec<AnyElement> {
    let s = SECTION;
    let mut rows: Vec<(&'static str, Option<AnyElement>)> = Vec::new();
    rows.push(("chatComposerTerminalButton", page.toggle(g, s, "chatComposerTerminalButton", "Terminal button in the chat box", "Show the Terminal View button in the chat box. Off, Terminal View is in the ••• menu, and the ••• button turns red with the reason when the terminal has a problem.", false, cx)));
    // CDXC:SessionDetails 2026-11-27 DECISION: User: "remove the circle from the chat box for desktop". The computer's chat box draws no context ring, so its switch (`chatComposerContextRing`, which the phone keeps for its own chat box) has no row here; the header's Session Details button shows the context use.
    rows.push((
        "chatComposerMaximize",
        page.toggle(
            g,
            s,
            "chatComposerMaximize",
            "Maximize button in the chat box",
            "Show the button that makes the chat box fill the chat, beside a message of four lines or more. Off, it is in the ••• menu.",
            false,
            cx,
        ),
    ));
    rows.push((
        "chatComposerMinLines",
        page.slider(
            g,
            s,
            "chatComposerMinLines",
            "Lines in the chat box",
            "How many lines of text the chat box shows while it is empty. It still grows with a longer message, up to a third of the chat. The phone has its own in its Settings > Chat.",
            (
                ghostex_settings_catalog::DEFAULT_CHAT_COMPOSER_MIN_LINES,
                ghostex_settings_catalog::MAX_CHAT_COMPOSER_MIN_LINES,
                1.0,
            ),
            false,
            window,
            cx,
        ),
    ));
    // CDXC:Settings 2026-11-14 DECISION (AGENTS.md, Q3107): only while Transcript width is a
    // percentage, the only time it does anything. Transcript width is on Chat Transcript, so no ↳.
    if g.values.bool("sessionChatCustomTranscriptWidthEnabled") {
        rows.push(("chatComposerMatchesTranscriptWidth", page.toggle(g, s, "chatComposerMatchesTranscriptWidth", "Chat box matches transcript width", "When Transcript width is set to a percentage, the chat box takes the same width instead of its standard width.", false, cx)));
    }
    rows.push((
        "chatEnterSends",
        page.bool_choice(
            g,
            s,
            "chatEnterSends",
            "Send with",
            "Enter: Enter sends your message and Shift+Enter adds a new line. Cmd+Enter (Ctrl+Enter on Linux and Windows): Cmd+Enter sends and Enter adds a new line.",
            [("Enter", true), (mod_key, false)],
            false,
            cx,
        ),
    ));
    rows.push(("sessionChatConfirmEscapeInterrupt", page.bool_choice(g, s, "sessionChatConfirmEscapeInterrupt", "Interrupt with", "While the agent is working, One Escape interrupts it at once. Two Escapes: the first Escape asks you to press Escape again within 2 seconds before it interrupts.", [("One Escape", false), ("Two Escapes", true)], false, cx)));
    rows.push(("chatTabIndents", page.toggle(g, s, "chatTabIndents", "Tab indents", "Tab in the chat box indents the line you write, and Shift+Tab takes the indent away again. Tab then no longer queues a message; holding Send still does.\n\nTo leave the chat box with the keyboard, press Shift+Tab on a line without an indent.", false, cx)));
    if g.values.bool("chatTabIndents") {
        rows.push((
            "chatTabIndentsTwoSpaces",
            page.bool_choice(
                g,
                s,
                "chatTabIndentsTwoSpaces",
                "Tab indents by",
                "How far one Tab moves the line in: 4 spaces or 2. Shift+Tab takes the same away.",
                [("4 spaces", false), ("2 spaces", true)],
                false,
                cx,
            ),
        ));
    }
    // Tab has one job: while it indents, the switch for queueing would change nothing.
    if !g.values.bool("chatTabIndents") {
        rows.push(("chatTabQueues", page.toggle(g, s, "chatTabQueues", "Tab to queue", "Tab with text in the chat box queues it to send after the agent's turn. Off, Tab never queues: it picks a suggestion or moves on, as in an empty chat box. Holding Send still queues.", false, cx)));
    }
    rows.push(("chatAutoList", page.toggle(g, s, "chatAutoList", "Auto List", "On a numbered (1. or 1)) or bulleted (-, *, •) line in the chat box, the key that adds a new line (Shift+Enter, or Enter when Cmd+Enter sends) starts the next item. On an empty item it ends the list. The phone's return key does the same.", false, cx)));
    rows.push(("chatBranchChangedCard", page.toggle(g, s, "chatBranchChangedCard", "Branch changed card", "When the folder a chat works in moves off the branch the chat last ran on, show a card above the chat box saying so, with Switch back to check that branch out again. The branch chip in the chat box shows the folder's branch either way.", false, cx)));
    // Hidden while the Chat Status Line extension is off (its `settingKeys`).
    rows.push((
        "chatStatusLineFontSize",
        page.slider(
            g,
            s,
            "chatStatusLineFontSize",
            "Chat Status Line text size (px)",
            "The size of the text in the Chat Status Line under the chat box, in pixels before Chat zoom. The line grows or shrinks with it. Shown while the Chat Status Line is on.",
            (
                ghostex_settings_catalog::MIN_CHAT_STATUS_LINE_FONT_SIZE_PX,
                ghostex_settings_catalog::MAX_CHAT_STATUS_LINE_FONT_SIZE_PX,
                1.0,
            ),
            false,
            window,
            cx,
        ),
    ));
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
    #[cfg(ghostex_web)]
    let mac_keys = crate::terminal_element::uses_macos_text_editing();
    #[cfg(not(ghostex_web))]
    let mac_keys = cfg!(target_os = "macos");
    let mod_key = if mac_keys { "Cmd+Enter" } else { "Ctrl+Enter" };
    let rows = rows(page, g, window, cx, mod_key);
    let min_lines = g.values.f64("chatComposerMinLines") as usize;
    page_sections(
        page,
        g,
        window,
        cx,
        SECTION,
        "Chat Box",
        rows,
        |p, state| box_preview(p, state, mod_key, min_lines),
    )
}

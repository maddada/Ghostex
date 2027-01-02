use crate::data::*;
use crate::json::{num_opt, opt};
use crate::rows::{row, section, RuntimeOptions, Section};

pub(crate) fn chat() -> Section {
    section(
        "chat",
        "Chat",
        vec![
            // CDXC:SessionChat 2026-12-12 SEE-ALSO: the user's words on this row are on `model_pick_scope` in packages/gx-chat-core/src/menus/picker/model_picker.rs.
            row("chatModelPickScope", "Picking a model", "What picking a model or reasoning effort in a chat's model picker does: make it the default for new chats too, or change it for this chat only. Right-click a pick (on the phone, the other button) to do the opposite. Agents that can't keep a pick to one chat always save it as their default. The phone follows this too.").options(CHAT_MODEL_PICK_SCOPE_OPTIONS),
            row("workItemTopics", "Work item topics", "Shows the Topic line at the top of the Work items panel, where you write what the chat is about. Your phone follows this switch."),
            // CDXC:CatchMeUp 2026-11-27 SEE-ALSO: Catch Me Up moved to Settings > Extensions (the catchMeUp entry in data/official_extensions.rs has the user's words).
            row("newChatTips", "Tips on new chats", "Show a card of short tips about Ghostex under a new chat's headline. Got it on a tip hides that tip for good; Hide tips on the card turns this off."),
            row("newChatTipsReset", "Show tips again", "Bring back every tip you marked Got it, so the new chat card shows them again."),
            row("chatSendOnPick", "Send when you pick an answer", "When a question card asks one question, picking an answer sends it right away, without Send answers. Cards with several questions, multiple-choice questions, Other and text answers still wait for Send."),
            // CDXC:SessionChat 2026-12-23 SEE-ALSO: the user's words on Unsend are in packages/gx-chat-core/src/composer/unsend.rs.
            row("chatUnsend", "Unsend", "Every message you send waits a few seconds before the agent gets it, so you can unsend it. Press Esc or Ctrl+Z (Cmd+Z on a Mac), or the arrow beside the message, to get it back in the chat box. Answers from your Inbox, Catch up and Live pages wait too, with an Undo button, and 5 seconds also when this is off. A question you answer in its own chat goes right away. Your phone follows this switch."),
            row("chatUnsendSeconds", "Unsend for", "How many seconds a message or an answer waits before the agent gets it, from 1 to 60."),
            // CDXC:SessionChat 2027-01-01 SEE-ALSO: the user's words are on `skips_unsend` in apps/desktop/src/app/native_chat/keyboard.rs.
            row("chatSkipUnsendKey", "Send right away with a shortcut", "On, Cmd+Enter (Ctrl+Shift+Enter on Windows and Linux) in the chat box sends your message at once, without the Unsend wait. Messages that still wait go first. Enter still waits. Off by default, and shown while Unsend is on and Send with is Enter."),
            row("chatQueueWhileWorking", "Queue while working", "While the agent works, Send and your usual send shortcut save your message for its next turn. Choose Send now from the Send menu to send it right away."),
            row("chatAnswersWaitForIdle", "Send form answers", "Right away: answers from Ghostex forms and Live pages go like a normal chat message, which the agent can read after its current tool call finishes. After the turn: they wait until the agent finishes its turn."),
            row("chatPageOpenTarget", "Open Live pages in", "Where a Live page an agent shows in chat, such as a mockup or a comparison, opens when you click its card: a popup over the chat, the Files view, or your default web browser. Answers you send from the page reach the agent the same way in all three. The phone always opens pages in its own viewer.").options(CHAT_PAGE_OPEN_TARGET_OPTIONS),
            // CDXC:SessionChat 2026-11-26 SEE-ALSO: the user's decision on the Inbox reply arrow is on `open_row_reply` in apps/desktop/src/app/native_chat/row_reply.rs.
            row("chatInboxReplyArrow", "Inbox reply arrow", "What the reply arrow on an Inbox row does: open the small reply form, or put what it asks in the chat box as a pill, as Reply in chat box does. The phone follows this too.").options(CHAT_INBOX_REPLY_ARROW_OPTIONS),
            // CDXC:SessionChat 2026-12-29 SEE-ALSO: the user's decision on this row is in packages/gx-chat-core/src/questions/box_answers.rs.
            row("chatAnswerTap", "Tapping an answer", "What tapping an answer in a chat or its Inbox does: send it right away, or put it in the chat box, where you can add words and send several answers together. What you were writing waits in the queue, paused, and comes back once the answers are sent. A tapped answer goes straight to the worker who asked. From the chat box it goes to the coordinator first, which uses more tokens. Approvals, and answers in Catch up and the sidebar's Inbox, are always sent right away. The phone follows this too.").options(CHAT_ANSWER_TAP_OPTIONS),
            /*
            CDXC:VoiceMode 2026-10-21 DECISION:
            User (Q26): Read aloud's Voice and Speed are two rows on the existing Chat page, not a page of their own. (Q25) Hidden on Linux, which has no system voice: there the page shows `readAloudUnavailable` instead, pointing to the phone and the browser (`availability.rs`). Speed stays on Linux because Ghostex in a browser uses this computer's Speed.
            CDXC:VoiceMode 2026-10-21 WHY: the rows show only while Read aloud is on (they are the feature's `settingKeys` in official_extensions.rs), like every other built-in feature's rows; with it off they would set something nothing uses. This is the orchestrator's call, not the user's.
            */
            row("readAloudVoice", "Read aloud voice", "The voice Read aloud speaks the agent's replies with: System voice, or one of the voices installed on this computer. Add voices in your computer's speech or accessibility settings. The phone has its own Voice in its Settings > Chat.").runtime_options(RuntimeOptions::SystemVoices),
            row("readAloudRate", "Read aloud speed", "How fast Read aloud speaks, from 0.75× to twice as fast. Ghostex in a browser uses it too; the phone has its own Speed.").num_options(&[
                num_opt("0.75×", 0.75), num_opt("1×", 1.0), num_opt("1.25×", 1.25), num_opt("1.5×", 1.5), num_opt("2×", 2.0),
            ]),
            row("readAloudUnavailable", "Read aloud", "Read aloud can't speak on this computer, so it has no controls here. It works in the Ghostex phone app and in Ghostex in a browser connected to this computer."),
        ],
    )
}

/// CDXC:Settings 2026-12-10 DECISION:
/// User (Q1151, on the Power User Flags picker): "please lets add a new page called Chat Box and do the same thing we did for sidebar and experience where we show an interactive preview of the app and the settings to affect that preview below / and we need a separate page also for the chat transcript itself please / this would make modifying these 2 way nicer". The chat box rows and the transcript rows left the Chat page for these two pages (each beside a preview, tabs/general/chat_look/); the Chat page keeps what chats do (the default view, tips, question cards, Live pages, the Inbox, Read aloud) and Marked handovers. The chat's colours, fonts, text strength and zoom stay on the Interface pages with their own previews.
pub(crate) fn chat_box() -> Section {
    section(
        "chatBox",
        "Chat Box",
        vec![
            row("chatComposerTerminalButton", "Terminal button in the chat box", "Show the Terminal View button in the chat box. Off, Terminal View is in the ••• menu, and the ••• button turns red with the reason when the terminal has a problem."),
            row("chatComposerContextRing", "Context ring in the phone's chat box", "Show how full the agent's context is as a ring in the phone's chat box. Off, it stays in ••• › More. On the computer the Session Details button at the top of the window shows it."),
            row("chatComposerMaximize", "Maximize chat box button", "Show the Maximize chat box button beside a message of four lines or more. It makes the chat box fill the chat. Off, Maximize chat box is in the ••• menu."),
            // CDXC:SessionChat 2026-12-29 SEE-ALSO: the user's decision on this and on Tab indents is on `composer_min_lines` in packages/gx-chat-core/src/composer/layout.rs.
            row("chatComposerMinLines", "Lines in the chat box", "How many lines of text the chat box shows while it is empty. It still grows with a longer message, up to a third of the chat. The phone has its own in its Settings > Chat."),
            row("chatComposerMatchesTranscriptWidth", "Chat box matches transcript width", "When Transcript width is set to a percentage, the chat box takes the same width instead of its standard width."),
            // CDXC:SessionChat 2026-12-03 DECISION: User picked Build now for "Return sends on a hardware keyboard, on the
            // phone" (ghostex-mobile#74): the phone's chat box follows this same Send with setting when a hardware
            // keyboard is attached, so the row says so.
            row("chatEnterSends", "Send with", "Enter: Enter sends your message and Shift+Enter adds a new line. Cmd+Enter (Ctrl+Enter on Linux and Windows): Cmd+Enter sends and Enter adds a new line. Also applies to a hardware keyboard on the phone."),
            row("sessionChatConfirmEscapeInterrupt", "Interrupt with", "While the agent is working, One Escape interrupts it at once. Two Escapes: the first Escape asks you to press Escape again within 2 seconds before it interrupts."),
            row("chatTabIndents", "Tab indents", "Tab in the chat box indents the line you write, and Shift+Tab takes the indent away again. Tab then no longer queues a message; holding Send still does.\n\nTo leave the chat box with the keyboard, press Shift+Tab on a line without an indent."),
            row("chatTabIndentsTwoSpaces", "Tab indents by", "How far one Tab moves the line in: 4 spaces or 2. Shift+Tab takes the same away."),
            // CDXC:SessionChat 2026-11-28 SEE-ALSO: the user's words on Tab to queue are on `tab_queues` in apps/desktop/src/app/native_chat/keyboard.rs.
            row("chatTabQueues", "Tab to queue", "Tab with text in the chat box queues it to send after the agent's turn. Off, Tab never queues: it picks a suggestion or moves on, as in an empty chat box. Holding Send still queues."),
            // CDXC:SessionChat 2026-12-09 SEE-ALSO: the user's words on Auto List are in packages/gx-chat-core/src/composer/auto_list.rs.
            row("chatAutoList", "Auto List", "On a numbered (1. or 1)) or bulleted (-, *, •) line in the chat box, the key that adds a new line (Shift+Enter, or Enter when Cmd+Enter sends) starts the next item. On an empty item it ends the list. The phone's return key does the same."),
            // CDXC:SessionChat 2026-12-03 SEE-ALSO: the user's words are on `branch_changed_card` in packages/gx-chat-core/src/extras/composer_cards.rs.
            row("chatBranchChangedCard", "Branch changed card", "When the folder a chat works in moves off the branch the chat last ran on, show a card above the chat box saying so, with Switch back to check that branch out again. The branch chip in the chat box shows the folder's branch either way."),
            row("chatStatusLineFontSize", "Chat Status Line text size", "The size of the text in the Chat Status Line under the chat box, in pixels before Chat zoom. The line grows or shrinks with it. Shown while the Chat Status Line is on."),
        ],
    )
}

/// The Chat Transcript page (CDXC:Settings 2026-12-10 on `chat_box`).
pub(crate) fn chat_transcript() -> Section {
    section(
        "chatTranscript",
        "Chat Transcript",
        vec![
            row("sessionChatCustomTranscriptWidthEnabled", "Custom transcript width (set with Transcript width)", "On once Transcript width is dragged to a percentage; off keeps Auto, where the transcript matches the prompt composer's width."),
            row("sessionChatTranscriptWidthPercent", "Transcript width", "The widest the centered transcript gets. Auto matches the prompt composer; drag to set a percentage of the window instead. Side panels you open take the empty space beside it first, so the text only narrows once none is left. The prompt composer keeps its standard width either way unless Chat box matches transcript width is on."),
            row("chatMessageLayout", "Message layout", "Default puts your messages on the right as bubbles. Left aligned starts every message at the same left edge.").options(CHAT_MESSAGE_LAYOUT_OPTIONS),
            row("chatUserMessageStyle", "Your messages", "How your messages stand out from the agent's: Default keeps the bubble, Band puts them on a soft full-width strip. Band also left-aligns them.").options(CHAT_USER_MESSAGE_STYLE_OPTIONS),
            // CDXC:SessionChat 2026-12-09 SEE-ALSO: the user's words are in packages/gx-chat-core/src/transcript/chat_look.rs.
            row("chatAgentReplyBubble", "Agent replies in a bubble", "Show each agent reply in a bubble like your own messages, so replies stand apart from the work around them and from each other."),
            // CDXC:SessionChat 2026-12-11 SEE-ALSO: the user's words are in packages/gx-chat-core/src/transcript/chat_look.rs.
            row("chatShowMessageSender", "Show who sent each message", "Put the agent's name and model above each final reply, and \"You\" above your own messages."),
            row("chatMessageSpacing", "Message spacing", "Compact puts messages closer together and keeps a small row under each message for its buttons, which show on hover.").options(CHAT_MESSAGE_SPACING_OPTIONS),
            row("sessionChatFileEditPreviews", "Show file edit previews", "Show the first seven code lines in each file edit. Turn off to show only the path and change counts."),
            row("sessionChatDetailedView", "New chats open in", "Summary shuts older replies to one line each. Normal shows every reply. Detailed also shows all the work between replies. More actions > View in a chat picks the view for that chat.").options(crate::new_chats_open_in::OPTIONS),
            row("chatQuietViewExpandLast", "Expand the last turn", "While the agent works, show every step of the turn that is running instead of one line with its newest thought and the number of calls so far. It folds as soon as the agent stops."),
            // CDXC:SessionChat 2026-11-15 SEE-ALSO: the user's words on Thinking are in packages/gx-chat-core/src/extras/working_strip.rs.
            row("chatVariedWorkingWords", "Varied thinking words", "While the agent works, show a different playful word each turn (Pondering, Brewing and the like) instead of Thinking."),
            row("chatCopyOnSelect", "Copy on select", "Selecting text in a chat message copies it to the clipboard, as Copy on select does in the terminal. The chat box is not affected."),
            // CDXC:SessionChat 2026-12-06 SEE-ALSO: the user's words on Type to reply are on `type_to_reply` in apps/desktop/src/app/native_chat/selection_bar.rs.
            row("chatTypeToReply", "Type to reply", "With text selected in a chat message, start typing to open the Reply box with what you type in it, without clicking Reply first."),
        ],
    )
}

/// CDXC:Settings 2026-11-02 DECISION: User: "in settings i think we have setting for verbose, make that about defaulting to detailed view but make sure it's in advanced". The chat's More actions > View menu picks Summary, Normal or Detailed per chat, and the one Advanced row Default to Detailed view (`sessionChatDetailedView`) decides how new chats open; the retired Simple and Verbose default keys migrate into it (`migrate_chat_view_default`). Since 2026-12-29 that row is a choice of the three (new_chats_open_in.rs has the user's words). Supersedes 2026-10-29's cleanup Q11 that left no row.
/// Q18: Show notification on terminal bell moved here from the Terminal section.
/// CDXC:Settings 2026-10-29 DECISION (wording Q25): the five marked-handover rows are their own
/// section of the Chat page instead of sitting loose in the Chat list.
pub(crate) fn marked_handovers() -> Section {
    section(
        "markedHandovers",
        "Marked handovers",
        vec![
            row("markedHandovers", "Marked handovers", "Which agents start each part of the reply they hand back with a marker such as ✅ Done or 🧪 Untested, and end it with what needs you (⚠️ Read this, 🛑 Blocked, 💡 Suggestions, ❓ Needs you), so you never miss it. Coordinators only: your coordinators do. Every session: every other agent session too. Off: coordinators answer in plain prose. A coordinator's threads mark the reports they send it under all three. A coordinator follows a change from the next message it gets, other sessions once they are started or resumed.").options(MARKED_HANDOVERS_OPTIONS),
            row("markedHandoversEmoji", "Show marker emojis", "Not recommended. Show the marker emoji (❓ ✅ ⚠️ and the rest) at the start of each coloured section, in every style. Off: the colour and the label show the kind. Shown while Marked handovers is not Off."),
            row("markedHandoversStyle", "Marked sections style", "How the chat colours the sections an agent marks: coloured labels, a thin left rule, or a coloured badge in place of the emoji. Shown while Marked handovers is not Off.").options(MARKED_HANDOVERS_STYLE_OPTIONS),
            row("markedHandoversHeadingStrength", "Heading colour strength", "How strongly the coloured section headings in agents' handovers (Done, Needs you, Untested and the rest) stand out. 100% is full colour; lower values blend the headings toward the normal text colour, and 0% leaves them in plain bold text."),
        ],
    )
}

pub(crate) fn sounds() -> Section {
    section(
        "sounds",
        "Sounds",
        vec![
            row("showNotificationOnTerminalBell", "Show notification on terminal bell", "Treat terminal bell events as session attention."),
            row("completionSound", "Agent finished sound", "The sound when an agent finishes a task, or Off.").options(&[opt("Off", "off")]).options_of(COMPLETION_SOUND_OPTIONS, "label", "value"),
            row("needsYouSound", "Agent needs you sound", "The sound when an agent asks a question, waits for approval, or needs you, or Off. Same as finished plays Agent finished sound.").options(&[opt("Same as finished", "same"), opt("Off", "off")]).options_of(COMPLETION_SOUND_OPTIONS, "label", "value"),
            row("notificationSoundVolume", "Sound volume", "How loud Ghostex plays its sounds, in percent: 0 is silent, 100 is full volume. It covers the agent finished, agent needs you, command finished, not-moving and copy sounds."),
            row("showMacOSAttentionNotifications", "System notification when a session needs you", "Show a system notification when a session needs attention."),
            row("showAppIconUnreadBadge", "Unread count on app icon", "Show the number of notifications that need you on the app icon in the Dock or taskbar. Needs the Notifications bell, off by default (Settings > Extensions)."),
            row("attentionAlertsFor", "Alert me for", "A red dot (an approval, a stuck or blocked session) always alerts. All plays the sound and shows the system notification whenever an agent finishes, and for a coordinator only once none of its workers is still working; Needs you only does that only when it asks you something, waits for approval, or ends with Blocked or Needs you. Workers follow the Workers setting instead. The bell keeps a row either way.").options(ATTENTION_ALERTS_FOR_OPTIONS),
            row("workerNotifications", "Workers", "How a coordinator's workers reach you. A worker shows only a yellow dot while it works, and its built-in questions go to the coordinator that started it first; one still waiting after a minute moves into that coordinator's Inbox. Off: when workers finish, can't take a message, stop moving or hit an error, only their coordinator is told, with no bell alerts. Silent: those also show in the bell, without the sound or system notification. Sound: they alert like any other agent. Any worker question sent to your coordinator's Inbox (Blocked, Pings, Live pages, or a built-in question still waiting after a minute), plus approvals, every account out of usage and a sign-in that stopped working, always reach you via the coordinator.").options(WORKER_NOTIFICATIONS_OPTIONS),
            // CDXC:Notifications 2026-12-06 SEE-ALSO: the user's Q713-Q716 decisions in server/src/client_presence.rs.
            row("quietPhoneWhileActive", "Quiet the phone while I'm at a computer", "Pause phone push notifications while you are typing, clicking or focusing Ghostex on this or any connected computer. Phone pushes resume after 2 minutes away. Approval requests, alerts to check an action was you, and the Lock Screen Live Activity still go through."),
            row("showFinishedWorkBorder", "Finished-work border", "Outline a session's pane in a colour when its agent finishes work or needs you, until you look at it. The sidebar dot, sounds and notifications stay either way."),
            row("finishedWorkBorderColor", "Finished-work border colour", "The colour of the border a session's pane gets when its agent finishes work or needs you. Shown while Finished-work border is on."),
            row("resetExpirySystemNotifications", "Warn before a banked usage reset expires", "Get a notification when a banked Claude or Codex usage reset expires within 3 days and again within 24 hours. When off, Ghostex AI's question about it still waits in the Inbox. If you never opened Ghostex AI, the red notification in the bell stays."),
            row("attentionNotificationActions", "Test alerts", "Play the agent finished sound and show the notification as they are set now, or open the system's notification settings for Ghostex."),
            row("actionCompletionSound", "Command finished sound", "The sound when a command run from the Commands pane finishes.").options_of(COMPLETION_SOUND_OPTIONS, "label", "value"),
            row("copySound", "Copy sound", "Play a short sound when copying to the clipboard, including text from the chat composer."),
        ],
    )
}

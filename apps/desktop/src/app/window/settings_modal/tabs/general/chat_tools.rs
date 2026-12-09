//! Chat and the Tools group of General (Files & Links): File opening, Grok Bot, Editor and Dev
//! Servers. The Browser's rows are on their own page (browser.rs).
use super::super::super::catalog::SettingOption;
use super::super::super::catalog::settings_catalog;
use super::super::super::fields::{
    PageAction, RowSpec, SELECT_WIDTH, SliderBinding, SliderSaver, action_buttons_field,
    grok_logins_field, ignored_ports_field, reset_key, segmented_field, setting_row,
    settings_section, settings_select_with_unavailable, slider_number_field_with, text_field,
};
use super::super::super::page::PageBlock;
use super::super::super::store::SettingsStore;
use super::{GeneralCx, GeneralTab, save};
use gpui::{AnyElement, App, Context, Entity, IntoElement as _, SharedString, Window};
use serde_json::{Map, json};
use std::rc::Rc;

fn chat_section(
    page: &mut GeneralTab,
    g: &GeneralCx,
    window: &mut Window,
    cx: &mut Context<GeneralTab>,
) -> Option<PageBlock> {
    if !g.search.section_visible("chat") {
        return None;
    }
    let s = "chat";
    let mut rows: Vec<AnyElement> = Vec::new();
    if g.visible(s, "preferredAgentInterface") {
        let spec = RowSpec::new("Default view for compatible agents")
            .description("Chat switches on automatically as soon as Ghostex detects a compatible agent. The terminal stays live in the background, and you can switch back at any time. Settings > Agents can override this for one agent at a time.")
            .modified(g.values.is_modified("preferredAgentInterface"));
        rows.extend(page.segmented(
            g,
            s,
            "preferredAgentInterface",
            spec,
            Some(reset_key::<GeneralTab>("preferredAgentInterface")),
            g.options("PREFERRED_AGENT_INTERFACE_OPTIONS"),
            cx,
        ));
    }
    // CDXC:Settings 2026-10-29 DECISION (cleanup Q20): Custom transcript width and Transcript
    // width are one slider. It reads Auto (the transcript matches the prompt composer) until it is
    // dragged, which turns the custom width on; its reset goes back to Auto.
    if g.any_visible(
        s,
        &[
            "sessionChatTranscriptWidthPercent",
            "sessionChatCustomTranscriptWidthEnabled",
        ],
    ) {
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
        rows.push(slider_number_field_with(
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
        ));
    }
    rows.extend(page.toggle(g, s, "sessionChatFileEditPreviews", "Show file edit previews", "Show the first seven code lines in each file edit. Turn off to show only the path and change counts.", false, cx));
    if g.visible(s, "chatMessageLayout") {
        let spec = g.spec(
            "chatMessageLayout",
            "Message layout",
            "Default puts your messages on the right as bubbles. Left aligned starts every message at the same left edge.",
        );
        rows.extend(page.segmented(
            g,
            s,
            "chatMessageLayout",
            spec,
            Some(reset_key::<GeneralTab>("chatMessageLayout")),
            g.options("CHAT_MESSAGE_LAYOUT_OPTIONS"),
            cx,
        ));
    }
    if g.visible(s, "chatUserMessageStyle") {
        let spec = g.spec(
            "chatUserMessageStyle",
            "Your messages",
            "How your messages stand out from the agent's: Default keeps the bubble, Band puts them on a soft full-width strip. Band also left-aligns them.",
        );
        rows.extend(page.segmented(
            g,
            s,
            "chatUserMessageStyle",
            spec,
            Some(reset_key::<GeneralTab>("chatUserMessageStyle")),
            g.options("CHAT_USER_MESSAGE_STYLE_OPTIONS"),
            cx,
        ));
    }
    rows.extend(page.toggle(g, s, "chatAgentReplyBubble", "Agent replies in a bubble", "Show each agent reply in a grey bubble, like your own messages, so replies stand apart from the work around them and from each other.", false, cx));
    rows.extend(page.toggle(
        g,
        s,
        "chatStatusInTranscript",
        "Status line in the chat",
        "Show what the agent is doing as the last line of the chat instead of above the chat box.",
        false,
        cx,
    ));
    // CDXC:Settings 2026-11-14 DECISION (AGENTS.md, Q3107): only while Transcript width is a
    // percentage, the only time it does anything.
    if g.values.bool("sessionChatCustomTranscriptWidthEnabled") {
        rows.extend(page.toggle(g, s, "chatComposerMatchesTranscriptWidth", "Chat box matches transcript width", "When Transcript width is set to a percentage, the chat box takes the same width instead of its standard width.", false, cx));
    }
    // Hidden while the Chat Status Line extension is off (its `settingKeys`).
    rows.extend(page.slider(
        g,
        s,
        "chatStatusLineFontSize",
        "Status line text size (px)",
        "The size of the text in the Chat Status Line under the chat box, in pixels before Chat zoom. The line grows or shrinks with it. Shown while the Chat Status Line is on.",
        (
            ghostex_settings_catalog::MIN_CHAT_STATUS_LINE_FONT_SIZE_PX,
            ghostex_settings_catalog::MAX_CHAT_STATUS_LINE_FONT_SIZE_PX,
            1.0,
        ),
        false,
        window,
        cx,
    ));
    if g.visible(s, "chatMessageSpacing") {
        let spec = g.spec(
            "chatMessageSpacing",
            "Message spacing",
            "Compact puts messages closer together and keeps a small row under each message for its buttons, which show on hover.",
        );
        rows.extend(page.segmented(
            g,
            s,
            "chatMessageSpacing",
            spec,
            Some(reset_key::<GeneralTab>("chatMessageSpacing")),
            g.options("CHAT_MESSAGE_SPACING_OPTIONS"),
            cx,
        ));
    }
    rows.extend(page.toggle(g, s, "chatQuietViewChats", "Other chats open in Quiet View", "Every other chat opens in Quiet View too: the work between two replies folds into one line you can click open. A chat's own choice in More actions > View comes first.", false, cx));
    rows.extend(page.toggle(g, s, "chatQuietViewExpandLast", "Expand the last turn in Quiet View", "Show the work after the newest reply, or the turn that is running, open instead of as one line. It folds once a newer reply comes.", false, cx));
    // CDXC:Experience 2026-11-15 SEE-ALSO: Calm Quiet View and the chat box switches Settings > Experience sets (packages/settings-catalog/src/experience.rs has the user's decisions).
    rows.extend(page.toggle(g, s, "chatQuietViewCalm", "Calm Quiet View", "Keep the turn that is running as one line that counts its time (Working · 1m 12s), and have each line name only its reports; open a line to see the tool calls and messages sent inside it. Experience's Chill turns it on.", false, cx));
    rows.extend(page.toggle(g, s, "chatVariedWorkingWords", "Varied thinking words", "While the agent works, show a different playful word each turn (Pondering, Brewing and the like) instead of Thinking.", false, cx));
    rows.extend(page.toggle(g, s, "chatComposerModePicker", "Mode in the chat box", "Show the mode picker (Auto, Plan, Full permissions and the like) in the chat box. Off, sessions run in Auto, or in Full permissions while Agent approvals is set to Full permissions. The phone has its own switch.", false, cx));
    rows.extend(page.toggle(g, s, "chatComposerTerminalButton", "Terminal button in the chat box", "Show the Terminal View button in the chat box. Off, Terminal View is in the ••• menu, and the ••• button turns red with the reason when the terminal has a problem.", false, cx));
    // CDXC:SessionDetails 2026-11-27 DECISION: User: "remove the circle from the chat box for desktop". The computer's chat box draws no context ring, so its switch (`chatComposerContextRing`, which the phone keeps for its own chat box) has no row here; the header's Session Details button shows the context use.
    rows.extend(page.toggle(
        g,
        s,
        "chatComposerMaximize",
        "Maximize button in the chat box",
        "Show the button that makes the chat box fill the chat.",
        false,
        cx,
    ));
    rows.extend(page.bool_choice(g, s, "sessionChatKeepComposerExpanded", "While scrolling, the chat box", "Shrinks: the desktop chat box gets smaller as you scroll up the chat and grows back at the end. Stays full size: it keeps its full size while you scroll.", [("Shrinks", false), ("Stays full size", true)], false, cx));
    rows.extend(page.bool_choice(g, s, "sessionChatConfirmEscapeInterrupt", "Interrupt with", "While the agent is working, One Escape interrupts it at once. Two Escapes: the first Escape asks you to press Escape again within 2 seconds before it interrupts.", [("One Escape", false), ("Two Escapes", true)], false, cx));
    rows.extend(page.toggle(g, s, "chatTabQueues", "Tab to queue", "Tab with text in the chat box queues it to send after the agent's turn. Off, Tab never queues: it picks a suggestion or moves on, as in an empty chat box. Holding Send still queues.", false, cx));
    rows.extend(page.toggle(g, s, "chatAutoList", "Auto List", "On a numbered (1. or 1)) or bulleted (-, *, •) line in the chat box, the key that adds a new line (Shift+Enter, or Enter when Cmd+Enter sends) starts the next item. On an empty item it ends the list. The phone's return key does the same.", false, cx));
    rows.extend(page.toggle(g, s, "workItemTopics", "Work item topics", "Shows the Topic line at the top of the Work items panel, where you write what the chat is about. Your phone follows this switch.", false, cx));
    #[cfg(ghostex_web)]
    let mac_keys = crate::terminal_element::uses_macos_text_editing();
    #[cfg(not(ghostex_web))]
    let mac_keys = cfg!(target_os = "macos");
    let mod_enter_label = if mac_keys { "Cmd+Enter" } else { "Ctrl+Enter" };
    rows.extend(page.bool_choice(
        g,
        s,
        "chatEnterSends",
        "Send with",
        "Enter: Enter sends your message and Shift+Enter adds a new line. Cmd+Enter (Ctrl+Enter on Linux and Windows): Cmd+Enter sends and Enter adds a new line.",
        [("Enter", true), (mod_enter_label, false)],
        false,
        cx,
    ));
    // CDXC:Settings 2026-11-02 SEE-ALSO: the user's words on Default to Detailed view (an Advanced row) are in packages/settings-catalog/src/general/chat.rs.
    rows.extend(page.bool_choice(g, s, "sessionChatDetailedView", "New chats open in", "Normal view, or Detailed view: Quiet View with every line open, so all the work between replies shows. More actions > View in a chat picks Summary, Normal or Detailed for that chat.", [("Normal view", false), ("Detailed view", true)], false, cx));
    // CDXC:CatchMeUp 2026-11-27 SEE-ALSO: Catch Me Up's switch moved to Settings > Extensions (packages/settings-catalog/src/data/official_extensions.rs has the user's words).
    // CDXC:Onboarding 2026-11-11 SEE-ALSO: the new chat tips card and the user's words on it are in packages/gx-chat-core/src/extras/new_chat_tips.rs.
    rows.extend(page.toggle(g, s, "newChatTips", "Tips on new chats", "Show a card of short tips about Ghostex under a new chat's headline. Got it on a tip hides that tip for good; Hide tips on the card turns this off.", false, cx));
    if g.visible(s, "newChatTipsReset") {
        let spec = RowSpec::new("Show tips again").description(
            "Bring back every tip you marked Got it, so the new chat card shows them again.",
        );
        // The app writes the read tips straight to the settings file (`resetNewChatTips`), since
        // a Settings save keeps the file's own copy of that key.
        let reset: PageAction<GeneralTab> = Rc::new(|page: &mut GeneralTab, _window, cx| {
            let store = page.store.clone();
            super::super::super::store::post_store_message(
                &store,
                json!({ "type": "resetNewChatTips" }),
                cx,
            );
            save(page, "newChatTips", json!(true), cx);
        });
        rows.push(action_buttons_field(
            &g.p,
            "newChatTipsReset",
            spec,
            vec![("Show tips again", reset)],
            cx,
        ));
    }
    rows.extend(page.toggle(g, s, "chatSendOnPick", "Send when you pick an answer", "When a question card asks one question, picking an answer sends it right away, without Send answers. Cards with several questions, multiple-choice questions, Other and text answers still wait for Send.", false, cx));
    rows.extend(page.bool_choice(g, s, "chatAnswersWaitForIdle", "Send form answers", "Right away: answers from Ghostex forms and Live pages go like a normal chat message, which the agent can read after its current tool call finishes. After the turn: they wait until the agent finishes its turn.", [("Right away", false), ("After the turn", true)], false, cx));
    rows.extend(page.toggle(g, s, "chatCopyOnSelect", "Copy on select", "Selecting text in a chat message copies it to the clipboard, as Copy on select does in the terminal. The chat box is not affected.", false, cx));
    rows.extend(page.toggle(g, s, "chatTypeToReply", "Type to reply", "With text selected in a chat message, start typing to open the Reply box with what you type in it, without clicking Reply first.", false, cx));
    rows.extend(page.toggle(g, s, "chatBranchChangedCard", "Branch changed card", "When the folder a chat works in moves off the branch the chat last ran on, show a card above the chat box saying so, with Switch back to check that branch out again. The branch chip in the chat box shows the folder's branch either way.", false, cx));
    if g.visible(s, "chatPageOpenTarget") {
        let spec = g.spec(
            "chatPageOpenTarget",
            "Open Live pages in",
            "Where a Live page an agent shows in chat, such as a mockup or a comparison, opens when you click its card: a popup over the chat, the Files view, or your default web browser. Answers you send from the page reach the agent the same way in all three. The phone always opens pages in its own viewer.",
        );
        rows.extend(page.segmented(
            g,
            s,
            "chatPageOpenTarget",
            spec,
            Some(reset_key::<GeneralTab>("chatPageOpenTarget")),
            g.options("CHAT_PAGE_OPEN_TARGET_OPTIONS"),
            cx,
        ));
    }
    // CDXC:SessionChat 2026-11-26 SEE-ALSO: the user's decision on this row and the arrow is on
    // `open_row_reply` in native_chat/row_reply.rs.
    if g.visible(s, "chatInboxReplyArrow") {
        let spec = g.spec(
            "chatInboxReplyArrow",
            "Inbox reply arrow",
            "What the reply arrow on an Inbox row does: open the small reply form, or put what it asks in the chat box as a pill, as Reply in chat box does. The phone follows this too.",
        );
        rows.extend(page.segmented(
            g,
            s,
            "chatInboxReplyArrow",
            spec,
            Some(reset_key::<GeneralTab>("chatInboxReplyArrow")),
            g.options("CHAT_INBOX_REPLY_ARROW_OPTIONS"),
            cx,
        ));
    }
    rows.extend(read_aloud_rows(page, g, s, window, cx));
    // No heading, here or in the Advanced fold: it would repeat the page title (CDXC:Settings
    // 2026-11-11 at fields/row.rs `settings_section`).
    settings_section(&g.p, "", None, None, rows).map(|section| PageBlock::section("chat", section))
}

/// Read aloud's Voice and Speed, or on Linux the note that this computer has no voice. The catalog
/// shows them only while Read aloud is on (its `settingKeys`) and leaves Voice out on Linux
/// (`availability.rs`); titles and subtitles are the catalog's rows.
fn read_aloud_rows(
    page: &mut GeneralTab,
    g: &GeneralCx,
    section: &str,
    window: &mut Window,
    cx: &mut Context<GeneralTab>,
) -> Vec<AnyElement> {
    let catalog_row = |key: &str| {
        settings_catalog()
            .general_section("chat")
            .and_then(|chat| chat.settings.iter().find(|row| row.key == key))
            .map(|row| (row.title.clone(), row.subtitle.clone(), row.options.clone()))
            .unwrap_or_default()
    };
    let mut rows = Vec::new();
    // `RuntimeOptions::SystemVoices`: System voice, then this computer's voices (the host lists
    // them when Settings opens).
    let (title, subtitle, _) = catalog_row("readAloudVoice");
    let listed = page.store.read(cx).request().read_aloud_voices.clone();
    let voices: Vec<SettingOption> = if listed.is_empty() {
        vec![SettingOption {
            label: "System voice".to_string(),
            value: String::new(),
        }]
    } else {
        listed
            .into_iter()
            .map(|(value, label)| SettingOption { label, value })
            .collect()
    };
    rows.extend(page.select(
        g,
        section,
        "readAloudVoice",
        &title,
        &subtitle,
        voices,
        Some(READ_ALOUD_VOICE_WIDTH),
        false,
        window,
        cx,
    ));
    let (title, subtitle, speeds) = catalog_row("readAloudRate");
    rows.extend(page.number_select(
        g,
        section,
        "readAloudRate",
        &title,
        &subtitle,
        speeds,
        false,
        window,
        cx,
    ));
    if g.visible(section, "readAloudUnavailable") {
        let (title, subtitle, _) = catalog_row("readAloudUnavailable");
        rows.push(setting_row(
            &g.p,
            "readAloudUnavailable",
            RowSpec::new(title).description(subtitle),
            None,
            gpui::Empty.into_any_element(),
            cx,
        ));
    }
    rows
}

/// Voice names carry their language ("Samantha · English (United States)"), so the field is wider
/// than the usual select.
const READ_ALOUD_VOICE_WIDTH: f32 = 280.0;

/// The Grok Bot view's rows (claude_web/grok.rs), shown while the Grok Bot extension is on: the
/// catalog hides a feature's `settingKeys` while the feature is off. They stayed here when the
/// Browser's rows moved to Settings > Browser (CDXC:Settings 2026-11-26 in browser.rs).
fn grok_web_section(
    page: &mut GeneralTab,
    g: &GeneralCx,
    window: &mut Window,
    cx: &mut Context<GeneralTab>,
) -> Option<PageBlock> {
    let s = "grokWeb";
    if !g.search.subsection_visible(s, g.power_visible) {
        return None;
    }
    let mut rows: Vec<AnyElement> = Vec::new();
    if g.visible(s, "grokWebStartPage") {
        let spec = g.spec(
            "grokWebStartPage",
            "Grok Bot start page",
            "The page the Grok Bot view opens on, for every Grok Bot login: grok.com, or a page of your own such as one of your Grok bots. Left empty, or not a web address, it opens grok.com.",
        );
        let value = g.values.string("grokWebStartPage");
        rows.push(text_field(
            page,
            &g.p,
            "grokWebStartPage",
            spec,
            Some(reset_key::<GeneralTab>("grokWebStartPage")),
            &value,
            Some("https://grok.com/"),
            None,
            None,
            window,
            cx,
        ));
    }
    if g.visible(s, "grokWebLogins") {
        let spec = g.spec(
            "grokWebLogins",
            "Grok Bot logins",
            "The logins the bar above the Grok Bot page switches between, each signed in on its own. Removing one signs it out.",
        );
        let value = g.values.value("grokWebLogins");
        rows.push(grok_logins_field(
            page, &g.p, spec, None, &value, window, cx,
        ));
    }
    settings_section(&g.p, g.section_title(s, "Grok Bot"), None, None, rows)
        .map(|section| PageBlock::section(s, section))
}

fn dev_servers_section(
    page: &mut GeneralTab,
    g: &GeneralCx,
    window: &mut Window,
    cx: &mut Context<GeneralTab>,
) -> Option<PageBlock> {
    if !g
        .search
        .subsection_visible("terminalDevServers", g.power_visible)
    {
        return None;
    }
    let s = "terminalDevServers";
    let mut rows: Vec<AnyElement> = Vec::new();
    rows.extend(page.toggle(
        g,
        s,
        "terminalDevServerDetectionEnabled",
        "Detect running servers in terminals",
        "Detect localhost dev server URLs from terminal output.",
        false,
        cx,
    ));
    // CDXC:Settings 2026-11-14 DECISION (AGENTS.md, Q3107): only while detection is on.
    if g.values.bool("terminalDevServerDetectionEnabled")
        && g.visible(s, "terminalDevServerIgnoredPortRules")
    {
        let spec = g.spec(
            "terminalDevServerIgnoredPortRules",
            "Ignored ports",
            "Servers on these ports are hidden from the server menu. Enter a port or an inclusive range.",
        );
        let value = g.values.value("terminalDevServerIgnoredPortRules");
        rows.push(ignored_ports_field(
            page,
            &g.p,
            spec,
            Some(reset_key::<GeneralTab>("terminalDevServerIgnoredPortRules")),
            &value,
            window,
            cx,
        ));
    }
    settings_section(
        &g.p,
        g.section_title("terminalDevServers", "Dev Servers"),
        Some(SharedString::from(
            "Detected URLs follow Browser \u{2192} Open links in.",
        )),
        None,
        rows,
    )
    .map(|section| PageBlock::section("terminalDevServers", section))
}

/// The line under Use VS Code settings: what the code view links from this computer's VS Code,
/// or that VS Code isn't here, and whether that is a problem (the row's yellow issue icon). None
/// in a browser, which can't look at this computer's files.
///
/// CDXC:CodeEditor 2026-12-08 DECISION: the user picked "Show what was linked under the switch":
/// one line under Use VS Code settings says what came over from VS Code, or "VS Code not found on
/// this computer". The linked line ends with "No sign-in needed.": the switch reads this
/// computer's own VS Code files, and the code view has VS Code Settings Sync turned off, so
/// signing in inside it changes nothing.
#[cfg(not(ghostex_web))]
fn vscode_link_hint(insiders: bool) -> Option<(String, bool)> {
    use ghostex_paths::vscode_user_config::{
        linked_vscode_user_config_entries, vscode_user_config_dir,
    };
    let app = if insiders {
        "VS Code Insiders"
    } else {
        "VS Code"
    };
    // A copy with its own Ghostex home links nothing (`linked_vscode_user_config_dir`).
    if std::env::var_os("GHOSTEX_HOME")
        .is_some_and(|home| !home.is_empty() && std::path::Path::new(&home).is_absolute())
    {
        return Some((
            "Not linked: this copy of Ghostex keeps its own editor settings.".to_string(),
            false,
        ));
    }
    let words = linked_vscode_user_config_entries(&vscode_user_config_dir(insiders));
    let list = match words.as_slice() {
        [] => return Some((format!("{app} not found on this computer."), true)),
        [only] => (*only).to_string(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    };
    Some((
        format!("Linked: {list} from {app}. No sign-in needed."),
        false,
    ))
}

fn editor_section(
    page: &mut GeneralTab,
    g: &GeneralCx,
    cx: &mut Context<GeneralTab>,
) -> Option<PageBlock> {
    if !g.search.subsection_visible("editor", g.power_visible) {
        return None;
    }
    let s = "editor";
    let mut rows: Vec<AnyElement> = Vec::new();
    // CDXC:CodeEditor 2026-06-08-20:12: these two rows have no reset.
    if g.visible(s, "codeServerLinkVscodeUserConfig") {
        let mut spec = RowSpec::new("Use VS Code settings")
            .description("Use local VS Code settings instead of the bundled editor defaults.");
        if g.values.bool("codeServerLinkVscodeUserConfig") {
            #[cfg(not(ghostex_web))]
            let hint = vscode_link_hint(g.values.bool("codeServerUseVscodeInsidersUserConfig"));
            #[cfg(ghostex_web)]
            let hint: Option<(String, bool)> = None;
            // CDXC:Settings 2026-12-08 DECISION: User: "why same message shown in the tooltip and
            // shown below the title of the setting". A problem shows only in the yellow i's
            // tooltip; the line under the title is for what was linked.
            match hint {
                Some((text, true)) => spec = spec.issue(text),
                Some((text, false)) => spec = spec.hint(text),
                None => {}
            }
        }
        rows.push(super::super::super::fields::toggle_field_with(
            &g.p,
            "codeServerLinkVscodeUserConfig",
            spec,
            g.values.bool("codeServerLinkVscodeUserConfig"),
            None,
            |page: &mut GeneralTab, checked, _window, cx| {
                save(page, "codeServerLinkVscodeUserConfig", json!(checked), cx)
            },
            cx,
        ));
    }
    if g.values.bool("codeServerLinkVscodeUserConfig")
        && g.visible(s, "codeServerUseVscodeInsidersUserConfig")
    {
        let spec = RowSpec::new("Use VS Code Insiders settings")
            .description("Use the VS Code Insiders user settings directory.")
            .dependent();
        rows.push(super::super::super::fields::toggle_field_with(
            &g.p,
            "codeServerUseVscodeInsidersUserConfig",
            spec,
            g.values.bool("codeServerUseVscodeInsidersUserConfig"),
            None,
            |page: &mut GeneralTab, checked, _window, cx| {
                save(
                    page,
                    "codeServerUseVscodeInsidersUserConfig",
                    json!(checked),
                    cx,
                )
            },
            cx,
        ));
    }
    rows.extend(page.toggle(
        g,
        s,
        "codeServerNewWindowsAsTabs",
        "Open VS Code windows as tabs",
        "Show a window VS Code opens (File > New Window, a folder or workspace opened in a new window) as another window tab above the VS Code page instead of blocking it.",
        false,
        cx,
    ));
    settings_section(&g.p, g.section_title("editor", "Editor"), None, None, rows)
        .map(|section| PageBlock::section("editor", section))
}

/// The "As before" choice of Markdown and images: shown only while an older per-kind choice
/// still decides (`documentFileOpenTarget` unsaved and one of the old keys not at its default).
const DOCUMENT_FILE_OPEN_AS_BEFORE: &str = "asBefore";

/// What the old Markdown and Images settings still choose, in words, or `None` when they
/// are all at their defaults (everything in Files).
fn document_file_open_as_before(g: &GeneralCx) -> Option<String> {
    use ghostex_settings_catalog::file_opening::{
        DocumentFileKind, legacy_document_file_open_target,
    };
    if g.values.map().contains_key("documentFileOpenTarget") {
        return None;
    }
    let place = |kind| match legacy_document_file_open_target(g.values.map(), kind) {
        "code" => "VS Code",
        "system-app" => "the system app",
        _ => "Files",
    };
    // HTML has its own row since 2026-12-05 (`browserFileOpenTarget`), so only these two remain.
    let (markdown, images) = (
        place(DocumentFileKind::Markdown),
        place(DocumentFileKind::Image),
    );
    if [markdown, images].iter().all(|place| *place == "Files") {
        return None;
    }
    Some(format!(
        "As before: Markdown in {markdown}, images in {images}"
    ))
}

fn file_opening_section(
    page: &mut GeneralTab,
    g: &GeneralCx,
    window: &mut Window,
    cx: &mut Context<GeneralTab>,
) -> Option<PageBlock> {
    if !g.search.subsection_visible("fileOpening", g.power_visible) {
        return None;
    }
    let s = "fileOpening";
    // The editors this computer found (`workspaceOpenTargetAvailability`, the Open In page reads
    // the same list).
    let installed: Vec<String> = g
        .values
        .value("workspaceOpenTargetAvailability")
        .get("availableTargetIds")
        .and_then(serde_json::Value::as_array)
        .map(|ids| {
            ids.iter()
                .filter_map(serde_json::Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let mut targets: Vec<SettingOption> =
        ghostex_settings_catalog::file_opening::file_open_target_options()
            .into_iter()
            .map(|option| SettingOption {
                label: option.label,
                value: option.value,
            })
            .collect();
    let unavailable: Vec<String> = targets
        .iter()
        .map(|option| option.value.clone())
        .filter(|value| {
            !matches!(value.as_str(), "files" | "code" | "system-app") && !installed.contains(value)
        })
        .collect();
    for option in &mut targets {
        if unavailable.contains(&option.value) {
            option.label = format!("{} (not installed)", option.label);
        }
    }
    // HTML, SVG and PDF also offer Browser, first (CDXC:SessionChat 2026-12-05 in
    // server/src/project_docs/browser_link.rs).
    let mut browser_targets = targets.clone();
    browser_targets.insert(
        0,
        SettingOption {
            label: "Browser".to_string(),
            value: "browser".to_string(),
        },
    );
    let mut rows: Vec<AnyElement> = Vec::new();
    for (key, label, subtitle) in [
        (
            "browserFileOpenTarget",
            "HTML, SVG and PDF",
            ".html, .svg and .pdf files, opened from Quick Access, agent chat, the terminal or `ghostex open`. Browser opens them where Settings > Browser > Open links in says.",
        ),
        (
            "documentFileOpenTarget",
            "Markdown and images",
            ".md and pictures such as .png and .jpg, opened from Quick Access, agent chat, the terminal or `ghostex open`. System App opens each in your computer's default app for its type.",
        ),
        (
            "otherFileOpenTarget",
            "Other files",
            "Code and text files, opened from Quick Access, agent chat, the terminal or `ghostex open`. System App opens each in your computer's default app for its type.",
        ),
    ] {
        if !g.visible(s, key) {
            continue;
        }
        let mut options = if key == "browserFileOpenTarget" {
            browser_targets.clone()
        } else {
            targets.clone()
        };
        let as_before = (key == "documentFileOpenTarget")
            .then(|| document_file_open_as_before(g))
            .flatten();
        let value = match &as_before {
            Some(label) => {
                options.insert(
                    0,
                    SettingOption {
                        label: label.clone(),
                        value: DOCUMENT_FILE_OPEN_AS_BEFORE.to_string(),
                    },
                );
                DOCUMENT_FILE_OPEN_AS_BEFORE.to_string()
            }
            None => {
                let allowed: Vec<String> =
                    options.iter().map(|option| option.value.clone()).collect();
                g.values.choice(key, &allowed)
            }
        };
        let control = settings_select_with_unavailable(
            page,
            &g.p,
            key,
            &options,
            &unavailable,
            &value,
            Some(SELECT_WIDTH),
            false,
            None,
            move |page: &mut GeneralTab, next, _window, cx| {
                if next != DOCUMENT_FILE_OPEN_AS_BEFORE {
                    save(page, key, json!(next), cx);
                }
            },
            window,
            cx,
        );
        rows.push(setting_row(
            &g.p,
            key,
            RowSpec::new(label).subtitle(subtitle),
            None,
            control,
            cx,
        ));
    }
    let media_options = g.options("MEDIA_FILE_OPEN_TARGET_OPTIONS");
    rows.extend(
        [
            ("videoFileOpenTarget", "Videos", ".webm and .ogv play in Files. Formats Files cannot play, such as .mp4 and .mov, always open in the system app."),
            ("audioFileOpenTarget", "Audio", ".mp3, .wav, .ogg, .flac and .opus play in Files. Formats Files cannot play, such as .m4a, always open in the system app."),
        ]
        .into_iter()
        .filter(|(key, _, _)| g.visible(s, key))
        .map(|(key, label, subtitle)| {
            let allowed: Vec<String> = media_options
                .iter()
                .map(|option| option.value.clone())
                .collect();
            let value = g.values.choice(key, &allowed);
            // `MediaFileOpenTargetSetting`: a subtitle, no reset.
            segmented_field(
                &g.p,
                key,
                RowSpec::new(label).subtitle(subtitle),
                None,
                &media_options,
                Some(&value),
                None,
                move |page: &mut GeneralTab, next, _window, cx| save(page, key, json!(next), cx),
                cx,
            )
        }),
    );
    let changes_options = g.options("FILE_CHANGES_OPEN_TARGET_OPTIONS");
    let key = "fileChangesOpenTarget";
    if g.visible(s, key) {
        let allowed: Vec<String> = changes_options
            .iter()
            .map(|option| option.value.clone())
            .collect();
        let value = g.values.choice(key, &allowed);
        rows.push(segmented_field(
            &g.p,
            key,
            RowSpec::new("Open file changes in").subtitle(
                "Review all on an agent's file changes and Session details' Changes card open here. If this view is turned off, the other one opens.",
            ),
            None,
            &changes_options,
            Some(&value),
            None,
            move |page: &mut GeneralTab, next, _window, cx| save(page, key, json!(next), cx),
            cx,
        ));
    }
    rows.extend(page.toggle(
        g,
        s,
        "changesHideTestFiles",
        "Hide test files in Changes",
        "Leave test files out of the Changes view to review an agent's change without its tests. The flask button in the Changes toolbar switches this too.",
        false,
        cx,
    ));
    rows.extend(page.bool_choice(
        g,
        s,
        "docsOpenFilesAsTabs",
        "Open files show as",
        "A list: the Open Files list in the files sidebar. Tabs: a row of tabs above the document in Files.",
        [("A list", false), ("Tabs", true)],
        true,
        cx,
    ));
    settings_section(&g.p, g.section_title("fileOpening", "File opening"),
        Some(SharedString::from(
            "An editor app shows here once it is installed. If a view is unavailable, Ghostex uses the other one.",
        )),
        None,
        rows,
    )
    .map(|section| PageBlock::section("fileOpening", section))
}

/// The Chat page.
pub(super) fn chat_sections(
    page: &mut GeneralTab,
    g: &GeneralCx,
    window: &mut Window,
    cx: &mut Context<GeneralTab>,
) -> Vec<PageBlock> {
    [
        chat_section(page, g, window, cx),
        marked_handovers_section(page, g, window, cx),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// CDXC:Settings 2026-10-29 DECISION (wording Q25): the five marked-handover rows sat loose in the
/// Chat list; they are their own Marked handovers section (packages/settings-catalog
/// general/chat.rs `marked_handovers`). Marked handovers is an everyday row, the other three advanced.
fn marked_handovers_section(
    page: &mut GeneralTab,
    g: &GeneralCx,
    window: &mut Window,
    cx: &mut Context<GeneralTab>,
) -> Option<PageBlock> {
    if !g
        .search
        .subsection_visible("markedHandovers", g.power_visible)
    {
        return None;
    }
    let s = "markedHandovers";
    let mut rows: Vec<AnyElement> = Vec::new();
    // CDXC:MarkedHandovers 2026-11-13 DECISION: User (Q2963 "A"): Off / Coordinators only / Every
    // session in one control, Coordinators only by default; it replaces the switch and Coordinators
    // answer without markers (packages/settings-catalog lib.rs `migrate_marked_handovers`).
    if g.visible(s, "markedHandovers") {
        let spec = g.spec("markedHandovers", "Marked handovers", "Which agents start each part of the reply they hand back with a marker such as ✅ Done or 🧪 Untested, and end it with what needs you (⚠️ Read this, 🛑 Blocked, 💡 Suggestions, ❓ Needs you), so you never miss it. Coordinators only: your coordinators do. Every session: every other agent session too. Off: coordinators answer in plain prose. A coordinator's threads mark the reports they send it under all three. A coordinator follows a change from the next message it gets, other sessions once they are started or resumed.");
        rows.extend(page.segmented(
            g,
            s,
            "markedHandovers",
            spec,
            Some(reset_key::<GeneralTab>("markedHandovers")),
            g.options("MARKED_HANDOVERS_OPTIONS"),
            cx,
        ));
    }
    rows.extend(page.marked_sections_style_row(g, s, window, cx));
    settings_section(
        &g.p,
        g.section_title("markedHandovers", "Marked handovers"),
        None,
        None,
        rows,
    )
    .map(|section| PageBlock::section("markedHandovers", section))
}

/// The Files & Links page (the old Tools group: CDXC:Settings 2026-10-29 in model.rs): where
/// files open, the Grok Bot view's rows, the editor rows, then dev servers.
pub(super) fn files_links_sections(
    page: &mut GeneralTab,
    g: &GeneralCx,
    window: &mut Window,
    cx: &mut Context<GeneralTab>,
) -> Vec<PageBlock> {
    [
        file_opening_section(page, g, window, cx),
        grok_web_section(page, g, window, cx),
        editor_section(page, g, cx),
        dev_servers_section(page, g, window, cx),
    ]
    .into_iter()
    .flatten()
    .collect()
}

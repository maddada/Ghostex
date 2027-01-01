//! Chat, the Tools group of General (Files & Links: File opening, Editor and Dev Servers) and the
//! Grok Bot Embed page. The Browser's rows are on their own page (browser.rs).
use super::super::super::catalog::SettingOption;
use super::super::super::catalog::settings_catalog;
use super::super::super::fields::{
    PageAction, RowSpec, SELECT_WIDTH, SliderBinding, action_buttons_field, ignored_ports_field,
    number_box_field, reset_key, segmented_field, setting_row, settings_section,
    settings_select_with_unavailable, text_field,
};
use super::super::super::page::PageBlock;
use super::{GeneralCx, GeneralTab, save};
use gpui::{AnyElement, Context, IntoElement as _, SharedString, Window};
use serde_json::json;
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
    // CDXC:SessionChat 2026-12-12 SEE-ALSO: the user's words on this row are on `model_pick_scope`
    // in packages/gx-chat-core/src/menus/picker/model_picker.rs.
    if g.visible(s, "chatModelPickScope") {
        let spec = g.spec(
            "chatModelPickScope",
            "Picking a model",
            "What picking a model or reasoning effort in a chat's model picker does: make it the default for new chats too, or change it for this chat only. Right-click a pick (on the phone, the other button) to do the opposite. Agents that can't keep a pick to one chat always save it as their default. The phone follows this too.",
        );
        rows.extend(page.segmented(
            g,
            s,
            "chatModelPickScope",
            spec,
            Some(reset_key::<GeneralTab>("chatModelPickScope")),
            g.options("CHAT_MODEL_PICK_SCOPE_OPTIONS"),
            cx,
        ));
    }
    rows.extend(page.toggle(g, s, "workItemTopics", "Work item topics", "Shows the Topic line at the top of the Work items panel, where you write what the chat is about. Your phone follows this switch.", false, cx));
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
    rows.extend(page.toggle(g, s, "chatUnsend", "Unsend", "Every message you send waits a few seconds before the agent gets it, so you can unsend it. Press Esc or Ctrl+Z (Cmd+Z on a Mac), or the arrow beside the message, to get it back in the chat box. Answers to an agent's question go right away. Your phone follows this switch.", false, cx));
    if g.values.bool("chatUnsend") && g.visible(s, "chatUnsendSeconds") {
        let spec = g
            .spec(
                "chatUnsendSeconds",
                "Unsend for",
                "How many seconds a message waits before the agent gets it, from 1 to 60.",
            )
            .dependent();
        rows.push(number_box_field(
            page,
            &g.p,
            spec,
            Some(reset_key::<GeneralTab>("chatUnsendSeconds")),
            SliderBinding {
                key: "chatUnsendSeconds",
                min: 1.0,
                max: 60.0,
                step: 1.0,
            },
            g.values.f64("chatUnsendSeconds"),
            "seconds",
            window,
            cx,
        ));
    }
    // CDXC:SessionChat 2027-01-01 SEE-ALSO: the user's words are on `skips_unsend` in
    // native_chat/keyboard.rs. While Cmd+Enter is the only key that sends, skipping would end
    // Unsend, so the row goes.
    if g.values.bool("chatUnsend") && g.values.bool("chatEnterSends") {
        #[cfg(ghostex_web)]
        let mac_keys = crate::terminal_element::uses_macos_text_editing();
        #[cfg(not(ghostex_web))]
        let mac_keys = cfg!(target_os = "macos");
        let (label, description) = if mac_keys {
            (
                "Send right away with Cmd+Enter",
                "On, Cmd+Enter in the chat box sends your message at once, without the Unsend wait. Messages that still wait go first. Enter still waits.",
            )
        } else {
            (
                "Send right away with Ctrl+Shift+Enter",
                "On, Ctrl+Shift+Enter in the chat box sends your message at once, without the Unsend wait. Messages that still wait go first. Enter still waits.",
            )
        };
        rows.extend(page.toggle(g, s, "chatSkipUnsendKey", label, description, true, cx));
    }
    rows.extend(page.toggle(g, s, "chatQueueWhileWorking", "Queue while working", "While the agent works, Send and your usual send shortcut save your message for its next turn. Choose Send now from the Send menu to send it right away.", false, cx));
    rows.extend(page.bool_choice(g, s, "chatAnswersWaitForIdle", "Send form answers", "Right away: answers from Ghostex forms and Live pages go like a normal chat message, which the agent can read after its current tool call finishes. After the turn: they wait until the agent finishes its turn.", [("Right away", false), ("After the turn", true)], false, cx));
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
    // CDXC:SessionChat 2026-12-29 SEE-ALSO: the user's decision on this row is in
    // packages/gx-chat-core/src/questions/box_answers.rs.
    if g.visible(s, "chatAnswerTap") {
        let spec = g.spec(
            "chatAnswerTap",
            "Tapping an answer",
            "What tapping an answer in a chat or its Inbox does: send it right away, or put it in the chat box, where you can add words and send several answers together. What you were writing waits in the queue, paused, and comes back once the answers are sent. A tapped answer goes straight to the worker who asked. From the chat box it goes to the coordinator first, which uses more tokens. Approvals, and answers in Catch up and the sidebar's Inbox, are always sent right away. The phone follows this too.",
        );
        rows.extend(page.segmented(
            g,
            s,
            "chatAnswerTap",
            spec,
            Some(reset_key::<GeneralTab>("chatAnswerTap")),
            g.options("CHAT_ANSWER_TAP_OPTIONS"),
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

/// Settings > Grok Bot Embed: the Grok Bot view's start page (its logins are in Settings > Accounts,
/// tabs/accounts/grok_page.rs), the extension's own
/// page, listed while it is on (CDXC:Settings 2026-12-10 in the settings catalog's general/tools.rs
/// `grok_web`, which moved them here from Files & Links).
pub(super) fn grok_web_sections(
    page: &mut GeneralTab,
    g: &GeneralCx,
    window: &mut Window,
    cx: &mut Context<GeneralTab>,
) -> Vec<PageBlock> {
    let s = "grokWeb";
    if !g.search.subsection_visible(s) {
        return Vec::new();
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
    // No heading: it would repeat the page title (CDXC:Settings 2026-11-11 at fields/row.rs
    // `settings_section`).
    settings_section(&g.p, "", None, None, rows)
        .map(|section| PageBlock::section(s, section))
        .into_iter()
        .collect()
}

fn dev_servers_section(
    page: &mut GeneralTab,
    g: &GeneralCx,
    window: &mut Window,
    cx: &mut Context<GeneralTab>,
) -> Option<PageBlock> {
    if !g.search.subsection_visible("terminalDevServers") {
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
        )
        .dependent();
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
        [] => {
            return Some((
                ghostex_i18n::tr_args("{app} not found on this computer.", &[("app", &app)]),
                true,
            ));
        }
        [only] => (*only).to_string(),
        [rest @ .., last] => ghostex_i18n::tr_args(
            "{names} and {last}",
            &[("names", &rest.join(", ")), ("last", last)],
        ),
    };
    Some((
        ghostex_i18n::tr_args(
            "Linked: {list} from {app}. No sign-in needed.",
            &[("list", &list), ("app", &app)],
        ),
        false,
    ))
}

fn editor_section(
    page: &mut GeneralTab,
    g: &GeneralCx,
    cx: &mut Context<GeneralTab>,
) -> Option<PageBlock> {
    if !g.search.subsection_visible("editor") {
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
        "system-app" => ghostex_i18n::tr("the system app"),
        _ => ghostex_i18n::tr("Files"),
    };
    // HTML has its own row since 2026-12-05 (`browserFileOpenTarget`), so only these two remain.
    let (markdown, images) = (
        place(DocumentFileKind::Markdown),
        place(DocumentFileKind::Image),
    );
    if [markdown, images]
        .iter()
        .all(|place| *place == ghostex_i18n::tr("Files"))
    {
        return None;
    }
    Some(ghostex_i18n::tr_args(
        "As before: Markdown in {markdown}, images in {images}",
        &[("markdown", &markdown), ("images", &images)],
    ))
}

fn file_opening_section(
    page: &mut GeneralTab,
    g: &GeneralCx,
    window: &mut Window,
    cx: &mut Context<GeneralTab>,
) -> Option<PageBlock> {
    if !g.search.subsection_visible("fileOpening") {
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
            option.label =
                ghostex_i18n::tr_args("{label} (not installed)", &[("label", &option.label)]);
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
            ("videoFileOpenTarget", "Videos", ".mp4, .mov and .webm play in Files. Formats Files cannot play, such as .avi and .mkv, always open in the system app."),
            ("audioFileOpenTarget", "Audio", ".mp3, .m4a, .wav, .ogg, .flac and .opus play in Files. Formats Files cannot play, such as .aiff, always open in the system app."),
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
        false,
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
    if !g.search.subsection_visible("markedHandovers") {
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
/// files open, the editor rows, then dev servers.
pub(super) fn files_links_sections(
    page: &mut GeneralTab,
    g: &GeneralCx,
    window: &mut Window,
    cx: &mut Context<GeneralTab>,
) -> Vec<PageBlock> {
    [
        file_opening_section(page, g, window, cx),
        editor_section(page, g, cx),
        dev_servers_section(page, g, window, cx),
    ]
    .into_iter()
    .flatten()
    .collect()
}

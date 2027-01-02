use super::*;

/// The id of the card's Sign in action. It rides the `restartAgent` answer every client already
/// sends, with this id as `actionId` (session_chat_agent_restart.rs), so a client built before the
/// action existed still restarts the agent instead of doing nothing.
pub const SESSION_CHAT_NOTICE_ACTION_SIGN_IN: &str = "signInAccount";
/// The id of Reconnect on the card of an agent that reported a sign-in error while it kept running
/// (session_chat_account_sign_in.rs). It rides the `restartAgent` answer too.
pub const SESSION_CHAT_NOTICE_ACTION_RECONNECT: &str = "reconnectAccount";
/// The id of the card's Try again action, the same restart the Restart action of an exited agent is.
pub const SESSION_CHAT_NOTICE_ACTION_RETRY_START: &str = "retryStart";

/// What claude-swap prints when `cswap run <slot>` finds no saved login for that slot.
const CSWAP_NO_CREDENTIALS: &str = "has no stored credentials";
/// What claude-swap 1.9.0+ prints when `cswap run <slot>` finds no saved API key for an API-key slot.
const CSWAP_NO_API_KEY: &str = "has no stored API key";
/// What it prints when that login is signed out: "Session profile for Account-1 (<email>) failed validation. Log in with that account and re-add it: …".
const CSWAP_SIGNED_OUT: &str = "failed validation. Log in with that account";
/// What claude-swap 1.8.0+ prints when the token endpoint rejects the stored login before seeding:
/// "Account-1 (<email>): the token endpoint refused the stored login (invalid_grant), …".
const CSWAP_REFUSED_LOGIN: &str = "refused the stored login";
/// What claude-swap 1.9.0+ prints when a slot's stored login belongs to another account (#405):
/// "Account-1 (<email>): the stored login is another account's, so no session can start from it. …".
const CSWAP_FOREIGN_LOGIN: &str = "the stored login is another account's";

/// CDXC:AgentProviders 2026-10-14 WHY:
/// Waking a session on a cswap account with no saved login printed "Error: Account-5 has no stored credentials", the restore script's fallback failed the same way, and the terminal dropped to the shell; nothing classified that screen, so gxserver kept the session running and idle, the chat showed nothing, and the message the user had sent waited as a startup send for good. The screen now becomes a sign-in card that names the account and offers Switch account (every `loginExpired` card has it), Sign in to that account and Try again. Waiting cannot bring a login back, so the queue holds the message behind this card instead of retrying it, and sends it once the agent is up (session_chat_agent_restart.rs heals the start when a working account or the login appears).
/// SEE-ALSO: accounts/wake_account.rs (a wake avoids such an account when it may switch), session_chat_queue_runtime/scheduler.rs (holds rows behind the card).
pub(super) fn detect_claude_missing_login(
    screen: &NoticeScreen,
) -> Option<SessionChatTerminalNotice> {
    if !screen.ends_with_shell_prompt() {
        return None;
    }
    let slot = cswap_missing_login_slot(&flatten_tail(&screen.folded, NOTICE_EXIT_SCAN_LINES))?;
    let account = claude_slot_card_name(&slot);
    Some(
        SessionChatTerminalNotice::new(
            SESSION_CHAT_NOTICE_LOGIN_EXPIRED,
            SessionChatTerminalNoticeSeverity::Error,
            SessionChatTerminalNoticeSource::Screen,
            format!("{account} isn't signed in here"),
        )
        .with_input_blocking(true)
        .with_detail(format!(
            "Sign in to {account} on this computer, or switch this chat to another account. Messages you send wait until Claude starts."
        ))
        .with_screen_tail(screen.screen_tail())
        .with_actions(vec![
            SessionChatTerminalNoticeAction {
                id: SESSION_CHAT_NOTICE_ACTION_SIGN_IN.to_string(),
                label: "Sign in".to_string(),
                kind: SessionChatTerminalNoticeActionKind::RestartAgent,
                send: None,
            },
            SessionChatTerminalNoticeAction {
                id: SESSION_CHAT_NOTICE_ACTION_RETRY_START.to_string(),
                label: "Try again".to_string(),
                kind: SessionChatTerminalNoticeActionKind::RestartAgent,
                send: None,
            },
            SessionChatTerminalNoticeAction::switch_to_terminal(OPEN_TERMINAL.label),
        ]),
    )
}

/// The card for an agent whose start command ended before the agent came up, when `screen_text`
/// is back at a shell prompt. Only the screen half: the session's process tree and its missing
/// conversation, which make it a start failure, are checked by session_chat_start_failure.rs.
/// `message_waits` is asked only once the screen shows a failed start.
pub fn agent_start_failure_notice(
    screen_text: &str,
    message_waits: impl FnOnce() -> bool,
) -> Option<SessionChatTerminalNotice> {
    let screen = NoticeScreen::new(screen_text);
    if !screen.ends_with_any_shell_prompt() {
        return None;
    }
    let screen_tail = screen.screen_tail();
    let error_lines = start_failure_error_lines(screen_text);
    let private = crate::accounts::apart::private_launch_refused(&flatten_tail(
        &screen.folded,
        NOTICE_EXIT_SCAN_LINES,
    ));
    let message_waits = message_waits();
    Some(
        SessionChatTerminalNotice::new(
            SESSION_CHAT_NOTICE_AGENT_EXITED,
            SessionChatTerminalNoticeSeverity::Error,
            SessionChatTerminalNoticeSource::Screen,
            stopped_title("The agent"),
        )
        .with_input_blocking(true)
        .with_detail(if private {
            format!(
                "This account can't be used because {}.{}",
                crate::accounts::apart::MAIN_LOGIN,
                waiting_words(message_waits)
            )
        } else {
            stopped_detail(error_lines.is_some(), message_waits)
        })
        .with_error_lines(error_lines)
        .with_other_agent()
        .with_screen_tail(screen_tail)
        .with_actions(vec![
            SessionChatTerminalNoticeAction {
                id: SESSION_CHAT_NOTICE_ACTION_RETRY_START.to_string(),
                label: "Try again".to_string(),
                kind: SessionChatTerminalNoticeActionKind::RestartAgent,
                send: None,
            },
            SessionChatTerminalNoticeAction::switch_to_terminal(OPEN_TERMINAL.label),
        ]),
    )
}

/// The id of Restart on the card of an agent that exited again while Ghostex may not restart it
/// on its own (`agent_exited_again_notice`). The restart is the one `restartAgent` runs.
pub const SESSION_CHAT_NOTICE_ACTION_RESTART_EXITED: &str = "restartExitedAgent";

/// The card for an agent that left its terminal again within ten minutes of an automatic restart.
/// Only the words: that the agent is gone and the restart is spent is the caller's to prove
/// (session_chat_start_failure.rs).
pub fn agent_exited_again_notice(
    agent_name: &str,
    screen_text: Option<&str>,
) -> SessionChatTerminalNotice {
    SessionChatTerminalNotice::new(
        SESSION_CHAT_NOTICE_AGENT_EXITED,
        SessionChatTerminalNoticeSeverity::Error,
        SessionChatTerminalNoticeSource::Screen,
        format!("{agent_name} exited"),
    )
    .with_input_blocking(true)
    .with_detail("It closed again soon after a restart. Restart it to keep chatting; messages you send wait until then.")
    .with_screen_tail(screen_text.and_then(|text| NoticeScreen::new(text).screen_tail()))
    .with_actions(vec![
        SessionChatTerminalNoticeAction {
            id: SESSION_CHAT_NOTICE_ACTION_RESTART_EXITED.to_string(),
            label: "Restart".to_string(),
            kind: SessionChatTerminalNoticeActionKind::RestartAgent,
            send: None,
        },
        SessionChatTerminalNoticeAction::switch_to_terminal(OPEN_TERMINAL.label),
    ])
}

/// The title of the card of an agent that closed while it was starting.
pub(crate) fn stopped_title(agent_name: &str) -> String {
    format!("{agent_name} stopped right away")
}

/// What that card says. `details`: the card has the agent's own words behind Details.
/// `message_waits`: a message the user sent is held for this agent.
///
/// CDXC:SessionChat 2026-12-28 DECISION:
/// User, on the page "When a chat can't start" (Q3256 B, "Plain words, error behind Details"): "Claude stopped right away" / "It closed with an error before it could answer. Details shows what it said. Your message goes out when it starts." The error itself stays off the card (the rule of 2026-11-03), and the words are only for an agent that did stop: one that never answered has "Claude didn't answer" (acp/startup_error.rs).
pub(crate) fn stopped_detail(details: bool, message_waits: bool) -> String {
    let mut words = "It closed with an error before it could answer.".to_string();
    if details {
        words.push_str(" Details shows what it said.");
    }
    words.push_str(waiting_words(message_waits));
    words
}

/// What happens to the user's messages while the agent of a failed start's card is not there.
pub(crate) fn waiting_words(message_waits: bool) -> &'static str {
    if message_waits {
        " Your message goes out when it starts."
    } else {
        " Messages you send wait until it starts."
    }
}

/// How a card names a saved account, the way Settings > Accounts lists it: the name the user gave
/// it, else its email, else "Account N". With Hide account emails on, an email (alone or inside
/// the name) is masked the way Settings masks it (`m•••3@•••••.•••`).
/// CDXC:AgentProviders 2026-11-03 DECISION: User (Q1135): a card names the account by its email ("maddada123spam@gmail.com is signed out"); "watch out we need to hide email if it's hidden in settings". gxserver picks the name, so the desktop, the web build and the phone all get the same words.
/// CDXC:AgentProviders 2026-11-06 DECISION: User, about "Account 5 is signed out": "how would i know wtf is Account 5. why not put the email or the nickname i gave the account anywhere??" The name comes first (the nickname, or the email Settings shows when there is none), then the email, and the number only when neither is known. Hidden emails are masked as Settings masks them instead of turning the card into "Account 5", so the card and the Accounts list read the same.
/// SEE-ALSO: server/src/session_chat_account_sign_in.rs, accounts/store.rs (`saved_name`), packages/gx-core/src/sidebar_accounts/usage.rs (`mask_account_text`), packages/settings-catalog/src/data/defaults.rs (`hideAccountEmails`).
pub(crate) fn card_account_name(selector: &str, name: Option<&str>, email: Option<&str>) -> String {
    card_account_name_with(
        selector,
        name,
        email,
        account_emails_hidden(),
        screenshot_mode_on(),
    )
}

/// [`card_account_name`] with what is hidden given: Hide account emails, and Broadcast mode.
pub(crate) fn card_account_name_with(
    selector: &str,
    name: Option<&str>,
    email: Option<&str>,
    hide_emails: bool,
    broadcast: bool,
) -> String {
    fn known(value: Option<&str>) -> Option<&str> {
        value.map(str::trim).filter(|value| !value.is_empty())
    }
    // Screenshot mode names no account (CDXC:ScreenshotMode 2026-12-16 in
    // apps/desktop/src/app/screenshot_mode.rs).
    let label = known(name).or_else(|| known(email)).filter(|_| !broadcast);
    let Some(label) = label else {
        return format!("Account {selector}");
    };
    if hide_emails {
        ghostex_gx_core::mask_account_text(label)
    } else {
        label.to_string()
    }
}

/// `card_account_name` for Claude cswap `slot`, from the saved account list and the slot's email.
pub(crate) fn claude_slot_card_name(slot: &str) -> String {
    let name = crate::accounts::store::saved_name(crate::accounts::model::Provider::Claude, slot);
    card_account_name(slot, name.as_deref(), claude_slot_email(slot).as_deref())
}

/// Broadcast mode's settings key (it kept Screenshot mode's name) and its auto-on marker
/// (apps/desktop/src/app/screenshot_mode.rs).
pub(crate) const BROADCAST_MODE_SETTING: &str = "screenshotMode";
pub(crate) const BROADCAST_MODE_AUTO_SETTING: &str = "screenshotModeAuto";

/// Settings > Accounts > Hide account emails, or Broadcast mode (which hides them too), read
/// fresh from the shared settings file.
pub(crate) fn account_emails_hidden() -> bool {
    shared_setting_on("hideAccountEmails") || screenshot_mode_on()
}

/// Broadcast mode, read fresh: the settings file with what gxserver holds over it, so a switch
/// synced in while the app is closed counts (held_settings.rs).
pub(crate) fn screenshot_mode_on() -> bool {
    screenshot_mode_on_at(&crate::paths::get_gxserver_paths(None))
}

/// [`screenshot_mode_on`] for the gxserver whose folders are `paths`.
pub(crate) fn screenshot_mode_on_at(paths: &crate::paths::GxserverPaths) -> bool {
    let settings = match crate::held_settings::read_with_held(paths) {
        Ok(settings) => settings,
        // Another process holds the held values' lock too long: the file alone.
        Err(_) => crate::shared_settings_file::read_shared_settings(paths),
    };
    settings
        .and_then(|settings| {
            settings
                .get(BROADCAST_MODE_SETTING)
                .and_then(Value::as_bool)
        })
        .unwrap_or(false)
}

fn shared_setting_on(key: &str) -> bool {
    crate::shared_settings_file::read_shared_settings(&crate::paths::get_gxserver_paths(None))
        .and_then(|settings| settings.get(key).and_then(Value::as_bool))
        .unwrap_or(false)
}

/// The id of Install on the card of an agent whose command is not on this computer. It rides the
/// `restartAgent` answer every client already sends (session_chat_agent_restart.rs).
pub const SESSION_CHAT_NOTICE_ACTION_INSTALL_AGENT: &str = "installAgentCli";

/// The program a shell said it could not find, from the lines a failed start printed: `env`'s
/// "No such file or directory", zsh's and bash's "command not found", fish's "Unknown command" and
/// PowerShell's "is not recognized". A path keeps only its last part.
pub fn missing_start_command(error_lines: &str) -> Option<String> {
    let name = |text: &str| -> Option<String> {
        let text = text.trim().trim_matches(['\'', '"', '`']);
        let basename = text.rsplit(['/', '\\']).next().unwrap_or(text);
        let stripped = [".exe", ".cmd", ".bat", ".ps1"]
            .iter()
            .find_map(|ext| {
                basename
                    .len()
                    .checked_sub(ext.len())
                    .filter(|&cut| {
                        basename
                            .get(cut..)
                            .is_some_and(|ending| ending.eq_ignore_ascii_case(ext))
                    })
                    .map(|cut| &basename[..cut])
            })
            .unwrap_or(basename);
        (!stripped.is_empty() && !stripped.contains(char::is_whitespace))
            .then(|| stripped.to_string())
    };
    error_lines.lines().rev().find_map(|line| {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("env: ") {
            return name(rest.strip_suffix(": No such file or directory")?);
        }
        if let Some(rest) = line.strip_prefix("zsh: command not found: ") {
            return name(rest);
        }
        if let Some(rest) = line.strip_prefix("zsh: no such file or directory: ") {
            return name(rest);
        }
        if let Some(rest) = line.strip_prefix("fish: Unknown command: ") {
            return name(rest);
        }
        if let Some(rest) = line.strip_suffix(": command not found") {
            // `bash: dsh-tui: command not found`, `sh: 1: dsh-tui: command not found`
            return name(rest.rsplit(": ").next()?);
        }
        if let Some(start) = line.find("The term '") {
            let start = start + "The term '".len();
            if let Some(rel_end) = line[start..].find('\'') {
                let end = start + rel_end;
                if line[end..].contains("is not recognized") {
                    return name(&line[start..end]);
                }
            }
        }
        // cmd.exe: `'claude' is not recognized as an internal or external command,`
        if let Some(rest) = line.strip_prefix('\'') {
            if let Some(end) = rest.find('\'') {
                if rest[end + 1..].contains("is not recognized") {
                    return name(&rest[..end]);
                }
            }
        }
        // PowerShell locale-independent CategoryInfo:
        // `+ CategoryInfo : ObjectNotFound: (claude:String) [], CommandNotFoundException`
        if line.contains("CommandNotFoundException") {
            if let Some(start) = line.find("ObjectNotFound: (") {
                let rest = &line[start + "ObjectNotFound: (".len()..];
                if let Some(end) = rest.find(":String)") {
                    return name(&rest[..end]);
                }
            }
        }
        None
    })
}

/// CDXC:SessionChat 2026-10-28 WHY:
/// A DeepSeek Harness session's card read only `env: dsh-tui: No such file or directory`, and the person who hit it had to ask another agent what it meant. When a failed start says the agent's own command is missing, the card says so in words and offers Install (the method Settings > Agents would use, then a restart), or, when Ghostex does find the command somewhere this terminal does not look, says where it is.
/// `installed_at` is where gxserver finds the command, if anywhere.
pub fn agent_command_missing_notice(
    mut notice: SessionChatTerminalNotice,
    agent_name: &str,
    command: &str,
    installed_at: Option<&str>,
) -> SessionChatTerminalNotice {
    match installed_at {
        None => {
            notice.title = format!("{agent_name} isn't installed");
            notice.detail = Some(
                "Install it to start chatting. Messages you send wait until it's running."
                    .to_string(),
            );
            notice.actions = vec![
                SessionChatTerminalNoticeAction {
                    id: SESSION_CHAT_NOTICE_ACTION_INSTALL_AGENT.to_string(),
                    label: format!("Install {agent_name}"),
                    kind: SessionChatTerminalNoticeActionKind::RestartAgent,
                    send: None,
                },
                SessionChatTerminalNoticeAction::switch_to_terminal(OPEN_TERMINAL.label),
            ];
        }
        Some(path) => {
            notice.title = format!("Your shell can't find {command}");
            notice.detail = Some(format!(
                "{agent_name} is installed at {path}, but your shell doesn't look there. Use Add to PATH in Settings > Agents, then try again."
            ));
        }
    }
    notice
}

/// Lines the card shows for a failed start.
const START_FAILURE_ERROR_LINES: usize = 4;
/// Longest piece of one of those lines the card shows, from its start.
const START_FAILURE_LINE_CHARS: usize = 300;
/// Narrowest screen whose full rows are read as wrapped lines.
const WRAPPED_ROW_MIN_WIDTH: usize = 60;

/// CDXC:SessionChat 2026-10-16 WHY:
/// The failed-start card has to say why without the user opening the terminal: a customer's card would have read "--share-history is not supported on Windows yet" had it shown cswap's own words. These are the last block of output above the shell prompt the failed start left (the prompt line dropped, at most four lines, stopping at a blank line so older output stays out), shown behind the card's Details toggle since 2026-11-03 (Q1136).
/// CDXC:SessionChat 2026-11-05 WHY:
/// GitHub #422: Cursor refused its launch model with one line, "Cannot use this model: Auto Balance. Available models: auto, …", six thousand characters that fill the screen as wrapped rows, so the last four rows were the middle of the model list and the reason was never on the card. Rows as wide as the screen's widest row (or one cell short, where the wrap fell after a space the capture trims) are joined to the row under them, each line is cut at 300 characters from its start, and the lines come from the whole capture, not the notice's tail, which keeps only its last 6000 characters.
/// SEE-ALSO: apps/desktop/src/app/native_chat/notice.rs and apps/mobile/app/src/chat/native/cards/NoticeCard.tsx draw `errorLines`.
fn start_failure_error_lines(screen_text: &str) -> Option<String> {
    let mut rows: Vec<String> = screen_text
        .lines()
        .map(|row| {
            normalize_spaces(&strip_ansi_sgr(row))
                .trim_end()
                .to_string()
        })
        .collect();
    while rows.last().is_some_and(|row| row.trim().is_empty()) {
        rows.pop();
    }
    rows.pop();
    let width = rows.iter().map(|row| row.chars().count()).max()?;
    let block_start = rows
        .iter()
        .rposition(|row| row.trim().is_empty())
        .map_or(0, |blank| blank + 1);
    let mut lines: Vec<String> = Vec::new();
    // Set while the row above filled the screen: `Some(true)` when it ended on a space, which the
    // capture trims, so it is one cell short.
    let mut continues: Option<bool> = None;
    for row in &rows[block_start..] {
        match (lines.last_mut(), continues) {
            (Some(line), Some(trimmed_space)) => {
                if trimmed_space {
                    line.push(' ');
                }
                line.push_str(row);
            }
            _ => lines.push(row.clone()),
        }
        let cells = row.chars().count();
        continues = (width >= WRAPPED_ROW_MIN_WIDTH && cells + 1 >= width).then_some(cells < width);
    }
    // Windows PowerShell 5.1 prints a 5-line footer (`At line:1 char:1`, `+ <cmd>`, `+ ~~~`,
    // `+ CategoryInfo ...`, `+ FullyQualifiedErrorId ...`) below every error message. Keeping only
    // the last 4 lines dropped the actual error message above it; strip the location, source-echo,
    // and FullyQualifiedErrorId boilerplate while keeping the real message and `+ CategoryInfo`
    // (whose `ObjectNotFound: (<cmd>:String) [], CommandNotFoundException` stays English on
    // localized Windows installs).
    if lines
        .last()
        .is_some_and(|line| line.trim_start().starts_with("+ FullyQualifiedErrorId"))
    {
        let mut end = lines.len() - 1;
        let category_info = end
            .checked_sub(1)
            .filter(|&index| lines[index].trim_start().starts_with("+ CategoryInfo"))
            .map(|index| {
                end = index;
                lines[index].clone()
            });
        let mut dropped_source = false;
        while end > 1 && lines[end - 1].trim_start().starts_with("+ ") {
            end -= 1;
            dropped_source = true;
        }
        if dropped_source
            && end > 1
            && lines[end - 1].contains(':')
            && lines[end - 1].chars().any(|ch| ch.is_ascii_digit())
        {
            end -= 1;
        }
        if end > 0 {
            lines.truncate(end);
            if let Some(info) = category_info {
                lines.push(info);
            }
        }
    }
    let shown: Vec<String> = lines[lines.len().saturating_sub(START_FAILURE_ERROR_LINES)..]
        .iter()
        .map(
            |line| match line.char_indices().nth(START_FAILURE_LINE_CHARS) {
                Some((cut, _)) => format!("{}\u{2026}", &line[..cut]),
                None => line.clone(),
            },
        )
        .collect();
    (!shown.is_empty()).then(|| shown.join("\n"))
}

/// The last email seen for each Claude cswap slot.
static CLAUDE_SLOT_EMAILS: std::sync::LazyLock<Mutex<HashMap<String, String>>> =
    std::sync::LazyLock::new(Default::default);

/// The email of Claude cswap `slot`, from the shared account snapshot or, while that has no row
/// for it, the last one seen.
/// WHY: a cswap read that fails leaves the snapshot without its Claude rows for a couple of
/// minutes, and a title without the email made the card a new instance, which brought back a
/// card the user had dismissed.
pub(crate) fn claude_slot_email(slot: &str) -> Option<String> {
    let current = crate::accounts::runtime::current_snapshot()
        .accounts
        .into_iter()
        .find(|account| {
            account.provider == crate::accounts::model::Provider::Claude && account.selector == slot
        })
        .map(|account| account.email)
        .filter(|email| !email.is_empty());
    let mut emails = CLAUDE_SLOT_EMAILS.lock().ok()?;
    match current {
        Some(email) => {
            emails.insert(slot.to_string(), email.clone());
            Some(email)
        }
        None => emails.get(slot).cloned(),
    }
}

/// The cswap slot named by the last "Account-<slot> has no stored credentials" (or API key), or by
/// the message about a signed-out, refused or foreign stored login, in `text`.
pub fn cswap_missing_login_slot(text: &str) -> Option<String> {
    if let Some(at) = [CSWAP_SIGNED_OUT, CSWAP_REFUSED_LOGIN, CSWAP_FOREIGN_LOGIN]
        .into_iter()
        .filter_map(|marker| text.rfind(marker))
        .max()
    {
        let before = &text[..at];
        let label = &before[before.rfind("Account-")? + "Account-".len()..];
        let slot = label.split_once('(')?.0.trim();
        return (!slot.is_empty() && slot.chars().all(|ch| ch.is_ascii_digit()))
            .then(|| slot.to_string());
    }
    let at = [CSWAP_NO_CREDENTIALS, CSWAP_NO_API_KEY]
        .into_iter()
        .filter_map(|marker| text.rfind(marker))
        .max()?;
    let before = &text[..at];
    let after_label = &before[before.rfind("Account-")? + "Account-".len()..];
    // A narrow terminal can wrap the line right after the hyphen.
    let slot = after_label.trim();
    (!slot.is_empty() && slot.chars().all(|ch| ch.is_ascii_digit())).then(|| slot.to_string())
}

impl SessionChatTerminalNotice {
    /// The agent could not start because its account has no saved login on this computer
    /// (`detect_claude_missing_login`): only the user, or a switch to another account, fixes it.
    pub fn missing_login(&self) -> bool {
        self.kind == SESSION_CHAT_NOTICE_LOGIN_EXPIRED
            && self
                .actions
                .iter()
                .any(|action| action.id == SESSION_CHAT_NOTICE_ACTION_SIGN_IN)
    }

    /// The chat's saved account was removed from Ghostex (`accounts/removed_account.rs`).
    pub fn account_removed(&self) -> bool {
        self.kind == SESSION_CHAT_NOTICE_LOGIN_EXPIRED
            && (self.removed_account_stays != crate::accounts::apart::Stays::No
                || self.actions.iter().any(|action| {
                    use crate::accounts::removed_account::{
                        ACTION_KEPT_APART, ACTION_USE_OWN_LOGIN,
                    };
                    [ACTION_USE_OWN_LOGIN, ACTION_KEPT_APART].contains(&action.id.as_str())
                }))
    }

    /// True when the removed-account card came from an actual login or start failure (so sends and
    /// queued messages must hold until the user switches logins), false for the passive card shown
    /// while a running agent is still working on its existing login.
    pub fn account_removed_blocking(&self) -> bool {
        self.account_removed() && !self.passive_account_removed
    }

    /// Claude or Codex reported that a request could not sign in ("Login expired · Please run
    /// /login") while the agent kept running: not a disabled organization, a missing saved login,
    /// a removed saved account, or a sign-in screen waiting in the terminal, which all block input
    /// or have their own card.
    pub fn sign_in_error(&self) -> bool {
        self.kind == SESSION_CHAT_NOTICE_LOGIN_EXPIRED
            && !self.blocks_input()
            && !self.account_disabled()
            && !self.missing_login()
            && !self.account_removed()
    }

    /// The agent's start command ended before the agent came up (`agent_start_failure_notice`):
    /// restarting it on its own would fail the same way, so the card waits for the user.
    pub fn start_failed(&self) -> bool {
        self.kind == SESSION_CHAT_NOTICE_AGENT_EXITED
            && self
                .actions
                .iter()
                .any(|action| action.id == SESSION_CHAT_NOTICE_ACTION_RETRY_START)
    }

    /// The agent exited again while its automatic restart is spent (`agent_exited_again_notice`).
    pub fn exited_again(&self) -> bool {
        self.kind == SESSION_CHAT_NOTICE_AGENT_EXITED
            && self
                .actions
                .iter()
                .any(|action| action.id == SESSION_CHAT_NOTICE_ACTION_RESTART_EXITED)
    }

    /// An exit notice that offers nothing but the ordinary restart and the terminal, unlike a
    /// failed start, a missing login or a conversation that cannot be found.
    pub fn plain_exit(&self) -> bool {
        self.kind == SESSION_CHAT_NOTICE_AGENT_EXITED
            && self
                .actions
                .iter()
                .all(|action| matches!(action.id.as_str(), "restartAgent" | "switchToTerminal"))
    }

    /// The cswap slot a `missing_login` card is about, read back from its screen tail.
    pub fn missing_login_slot(&self) -> Option<String> {
        self.missing_login()
            .then(|| cswap_missing_login_slot(&self.screen_tail.as_deref()?.replace('\n', " ")))
            .flatten()
    }
}

/// Whether the newest non-blank line of `screen_text` is a bare shell prompt, so nothing (no agent,
/// no login) runs in front of the shell.
pub fn session_chat_screen_ends_with_shell_prompt(screen_text: &str) -> bool {
    NoticeScreen::new(screen_text).ends_with_shell_prompt()
}

/// Whether the screen is back at a shell, with or without text typed at its prompt. Only for a
/// reader that also asks the process tree (`NoticeScreen::ends_at_shell`).
pub fn session_chat_screen_ends_at_shell(screen_text: &str) -> bool {
    NoticeScreen::new(screen_text).ends_at_shell()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A Claude screen whose last turn failed with `line`, back at its input box.
    fn claude_screen(line: &str) -> String {
        format!(
            "> fix the login check\n\n  ⎿  {line}\n\n╭────────────────────────────────────────╮\n│ >                                      │\n╰────────────────────────────────────────╯\n  ? for shortcuts\n"
        )
    }

    #[test]
    fn a_login_error_while_claude_runs_is_a_sign_in_error() {
        let notice = classify_session_chat_terminal_notice(
            Some("claude"),
            &claude_screen("Login expired · Please run /login"),
        )
        .expect("the login error is classified");
        assert_eq!(notice.kind, SESSION_CHAT_NOTICE_LOGIN_EXPIRED);
        assert!(notice.sign_in_error());
    }

    #[test]
    fn a_disabled_organization_or_a_missing_saved_login_is_not() {
        let disabled = classify_session_chat_terminal_notice(
            Some("claude"),
            &claude_screen(
                "API Error: 403 Your organization has disabled Claude subscription access for Claude Code",
            ),
        )
        .expect("the refusal is classified");
        assert!(disabled.account_disabled());
        assert!(!disabled.sign_in_error());
        let missing = classify_session_chat_terminal_notice(
            Some("claude"),
            "Error: Account-5 has no stored credentials. Re-add with: cswap --add-account --slot 5\nuser@mac ~ % ",
        )
        .expect("the failed start is classified");
        assert!(missing.missing_login());
        assert!(!missing.sign_in_error());
        let refused = classify_session_chat_terminal_notice(
            Some("claude"),
            "Error: Account-3 (alice@example.com): the token endpoint refused the stored login (invalid_grant), so no session can start from it. The session profile was left as it is. Sign in again with: cswap login 3\nuser@mac ~ % ",
        )
        .expect("the refused stored login is classified");
        assert!(refused.missing_login());
        assert_eq!(refused.missing_login_slot().as_deref(), Some("3"));
        assert!(!refused.sign_in_error());
        let foreign = classify_session_chat_terminal_notice(
            Some("claude"),
            "Error: Account-4 (alice@example.com): the stored login is another account's, so no session can start from it. Log in as alice@example.com and run: cswap add --slot 4\nuser@mac ~ % ",
        )
        .expect("the foreign stored login is classified");
        assert!(foreign.missing_login());
        assert_eq!(foreign.missing_login_slot().as_deref(), Some("4"));
        assert!(!foreign.sign_in_error());
        let missing_key = classify_session_chat_terminal_notice(
            Some("claude"),
            "Error: Account-6 has no stored API key. Re-add with: cswap add-token --slot 6\nuser@mac ~ % ",
        )
        .expect("the missing API key is classified");
        assert!(missing_key.missing_login());
        assert_eq!(missing_key.missing_login_slot().as_deref(), Some("6"));
        assert!(!missing_key.sign_in_error());
    }

    /// GitHub #422: Cursor 2026.11.05 refusing the "Auto Balance" name Ghostex had pinned as its
    /// model. Captured live on 2026-11-05 and wrapped at the reporter's 200 columns: one line that
    /// fills the screen above the shell prompt.
    #[test]
    fn cursor_refusing_its_launch_model_is_a_failed_start_that_says_why() {
        let screen = include_str!("../../tests/fixtures/cursor-unknown-model-start-failure.txt");
        assert!(classify_session_chat_terminal_notice(Some("cursor"), screen).is_none());
        let notice = agent_start_failure_notice(screen, || false).expect("a failed start");
        assert!(notice.start_failed());
        let lines = notice.error_lines.expect("the agent's words");
        assert!(
            lines.starts_with(
                "Cannot use this model: Auto Balance. Available models: auto, gpt-5.3-codex-low,"
            ),
            "{lines}"
        );
        assert!(lines.ends_with('\u{2026}'), "{lines}");
        assert_eq!(lines.lines().count(), 1, "{lines}");
    }

    /// The same failed start under prompts the bare-prompt test missed: oh-my-zsh's default theme
    /// and a prompt with a right-hand part.
    #[test]
    fn a_failed_start_is_seen_under_any_common_prompt() {
        let screen = include_str!("../../tests/fixtures/cursor-unknown-model-start-failure.txt");
        let error = &screen[..screen.rfind("madda@").expect("the fixture's prompt")];
        for prompt in [
            "\u{279c}  scratch git:(main) \u{2717}",
            "~/dev/scratch \u{276f}                                         \u{2714}  10:42:07",
            "madda@mac scratch % ",
        ] {
            let notice = agent_start_failure_notice(&format!("{error}{prompt}\n"), || false)
                .unwrap_or_else(|| panic!("no failed start under {prompt:?}"));
            assert!(notice
                .error_lines
                .is_some_and(|lines| lines.starts_with("Cannot use this model: Auto Balance.")));
        }
        // A running agent's own rows are not prompts.
        for row in [
            "  \u{2192} Plan, search, build anything",
            "  New Agent \u{b7} Auto Balance \u{b7} 0 used",
        ] {
            assert!(
                agent_start_failure_notice(&format!("{error}{row}\n"), || false).is_none(),
                "{row}"
            );
        }
    }

    #[test]
    fn short_error_lines_are_shown_as_they_are() {
        let notice = agent_start_failure_notice(
            "PS C:\\Users\\me> cswap run 3 --share-history -- claude\n--share-history is not supported on Windows yet\nPS C:\\Users\\me>",
            || false,
        )
        .expect("a failed start");
        assert_eq!(
            notice.error_lines.as_deref(),
            Some(
                "PS C:\\Users\\me> cswap run 3 --share-history -- claude\n--share-history is not supported on Windows yet"
            )
        );
    }
}

#[cfg(test)]
mod missing_command_tests {
    use super::*;

    #[test]
    fn every_shell_names_the_command_it_could_not_find() {
        for (lines, expected) in [
            ("env: dsh-tui: No such file or directory", "dsh-tui"),
            ("zsh: command not found: dsh-tui", "dsh-tui"),
            ("bash: dsh-tui: command not found", "dsh-tui"),
            ("sh: 1: gemini: command not found", "gemini"),
            ("fish: Unknown command: grok", "grok"),
            (
                "zsh: no such file or directory: /Users/u/.local/share/mise/shims/dsh-tui",
                "dsh-tui",
            ),
            (
                "dsh-tui : The term 'dsh-tui' is not recognized as a name of a cmdlet, function, script file, or executable program.",
                "dsh-tui",
            ),
        ] {
            assert_eq!(
                missing_start_command(lines).as_deref(),
                Some(expected),
                "{lines}"
            );
        }
        assert_eq!(missing_start_command("Error: invalid flag --yolo"), None);
    }

    #[test]
    fn a_missing_agent_card_offers_install_or_says_where_it_is() {
        let base = agent_start_failure_notice(
            "$ env DSH_TUI_NO_LAUNCHPAD=1 dsh-tui\nenv: dsh-tui: No such file or directory\nuser@mac ~ % ",
            || false,
        )
        .expect("a failed start");
        let missing =
            agent_command_missing_notice(base.clone(), "DeepSeek Harness", "dsh-tui", None);
        assert_eq!(missing.title, "DeepSeek Harness isn't installed");
        assert_eq!(
            missing.actions[0].id,
            SESSION_CHAT_NOTICE_ACTION_INSTALL_AGENT
        );
        assert_eq!(
            missing.actions[0].kind,
            SessionChatTerminalNoticeActionKind::RestartAgent
        );
        let elsewhere = agent_command_missing_notice(
            base,
            "DeepSeek Harness",
            "dsh-tui",
            Some("/opt/tools/dsh-tui"),
        );
        assert_eq!(elsewhere.title, "Your shell can't find dsh-tui");
        assert!(elsewhere
            .detail
            .unwrap()
            .contains("installed at /opt/tools/dsh-tui"));
        assert!(elsewhere
            .actions
            .iter()
            .any(|action| action.id == SESSION_CHAT_NOTICE_ACTION_RETRY_START));
    }
}

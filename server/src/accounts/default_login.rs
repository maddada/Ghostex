//! CDXC:AgentProviders 2026-10-22 WHY:
//! `cswap run <N>` (claude-swap 0.27.2) starts plain `claude` on the default login, skipping the slot's session profile, whenever `~/.claude.json` names slot N's account. It never checks that the default login still holds a credential. On 2026-10-22 `~/.claude.json` named yahia@shortpoint.com while the default login was signed out, so every session on account 2 (S90:P5vkl:G2zg8 among them) started with "Not logged in · Please run /login". Reconnecting, reloading and re-seeding the slot's profile changed nothing, because cswap never used that profile. Claude Swap's own escape from that shortcut is a `CLAUDE_CONFIG_DIR` already set when it starts: it then validates the slot's profile, re-seeds it from its stored login when needed and runs Claude there. So a start whose slot names a signed-out default login gets that variable. A default login that still holds a credential keeps cswap's shortcut, which exists so the default login and a session profile never hold two copies of one token family.
//! CDXC:AgentProviders 2026-10-26 WHY:
//! A signed-out default login does not always lose its Keychain item: on 2026-10-26 Claude rewrote it at 12:24:38Z, the second account 4's sessions on the default login failed with "Login expired", and `claude auth status` has said `loggedIn: false` since, while `~/.claude.json` still names account 4 (MS). The missing-item check alone kept cswap's shortcut, so every start on MS, a Claude cloud session among them ("Cloud sessions need a claude.ai sign-in"), ran on the dead default login. When the item is there, Claude's own `claude auth status` decides; anything it cannot answer keeps cswap's choice.
//! SEE-ALSO: server/src/zmx/provider.rs (session starts and wakes), server/src/accounts/restart.rs (in-place account switch), server/src/agents/drafts.rs (draft agent switch), server/src/accounts/launch.rs (one-shot jobs, and `claude_account_argv` for Claude cloud sessions).
//! CDXC:AgentProviders 2026-11-07 WHY:
//! claude-swap 0.30.0 (realiti4/claude-swap#516, the fix for #515) reads the default login's identity from `~/.claude.json` even with `CLAUDE_CONFIG_DIR` already set, takes its shortcut onto that login and drops the variable, so the route below no longer gets past it: on 1.0.0 a signed-out default login that `~/.claude.json` still names put every new session on that account back at "Login expired". Ghostex's build of Claude Swap (claude_swap_build.rs) carries realiti4/claude-swap#563 and #711, where cswap itself skips the shortcut when the default login holds no usable token, or has expired while the slot holds a newer one. The route stays for the cases only Ghostex can tell (Claude reports the login signed out while its tokens are still there, or the slot's saved copy is newer) and for a cswap older than 0.30.0.
use super::{claude_resets::ClaudeSlot, restore::SignIn};
use std::{
    collections::HashMap,
    path::Path,
    sync::Mutex,
    time::{Duration, Instant},
};

/// `text` with `CLAUDE_CONFIG_DIR=<slot profile>` in front of each `cswap run <slot>` command for a slot whose account is the signed-out default login, so cswap starts that slot's own profile instead. Commands are found wherever the shell runs one: at a line start, after `;`, `&&`, `||`, `|`, `(`, `$(`, `{`, `then`, `else` or `do` (a wake runs `"$(cswap run 2 -- agents --json)"; if …; then cswap run 2 -- attach …; else cswap run 2 -- --resume …; fi`, accounts/claude_background.rs). The quoted copy a restore banner prints is never in such a position.
pub(crate) fn route_around_signed_out_default(text: &str) -> String {
    if !text.contains("cswap") {
        return text.to_string();
    }
    if cfg!(windows) {
        return route_around_signed_out_default_powershell(text);
    }
    let Ok(home) = super::launch::home() else {
        return text.to_string();
    };
    route_posix_with(text, |slot| signed_out_default_profile(&home, slot))
}

/// `route_around_signed_out_default` off Windows, with the profile each slot routes to (`None`: none).
fn route_posix_with(text: &str, mut profile_of: impl FnMut(&str) -> Option<String>) -> String {
    let mut profiles: HashMap<String, Option<String>> = HashMap::new();
    let mut inserts = Vec::new();
    for (found, _) in text.match_indices("cswap") {
        let start = text[..found]
            .rfind(|ch: char| ch.is_whitespace() || "(;|&{`".contains(ch))
            .map_or(0, |at| {
                at + text[at..].chars().next().map_or(1, char::len_utf8)
            });
        if !in_command_position(&text[..start]) {
            continue;
        }
        let Some(slot) = cswap_run_slot(text, start) else {
            continue;
        };
        if let Some(profile) = profiles
            .entry(slot.clone())
            .or_insert_with(|| profile_of(&slot))
        {
            let prefix = format!(
                "CLAUDE_CONFIG_DIR={} ",
                crate::agents::quote_shell_arg(profile)
            );
            // Already routed: a wake routes the account command it was handed again.
            if !text[..start].ends_with(&prefix) {
                inserts.push((start, prefix));
            }
        }
    }
    inserts.dedup_by(|a, b| a.0 == b.0);
    let mut routed = text.to_string();
    for (at, prefix) in inserts.into_iter().rev() {
        routed.insert_str(at, &prefix);
    }
    routed
}

/// CDXC:AgentProviders 2026-11-04 WHY:
/// The route around a signed-out default login used to stop at Windows, where every Claude account start is the PowerShell line `& '<…>\cswap.exe' run '<N>' --share-history -- …` and a `NAME=value cmd` prefix does not parse. On 2026-11-02 the default login's `.credentials.json` went dead (no refresh token, `claude auth status` reads `loggedIn: false`) while `~/.claude.json` still named account 2, so every thread started on account 2, Ghostex's default for new sessions, ran on that dead login and stopped at "Login expired · Please run /login" on its first turn (G5tnt, G2ds5, G0bum, G155q, G6ozy, G7vmp, G1bu8 on 2026-11-03 and 2026-11-04), while `ghostex accounts` rightly said account 2 was ready: its own saved login was fine. On Windows the start now runs inside a block that sets `CLAUDE_CONFIG_DIR` to the slot's profile and removes it again in `finally`, because a PowerShell `$env:` assignment outlives the command: left behind, it would make a later `cswap run` of the active default account in the same pane start a second copy of that login, which cswap's shortcut exists to prevent. The restore script's fallback check (`wrap_restored_terminal_resume_command` in agents/helpers.rs) reads `$LASTEXITCODE` as well as `$?`, because `$?` stays true after this block, so a Claude in it that exits with 1 to 127 runs the saved fallback resume command.
fn route_around_signed_out_default_powershell(text: &str) -> String {
    let Ok(home) = super::launch::home() else {
        return text.to_string();
    };
    route_powershell_with(text, |slot| signed_out_default_profile(&home, slot))
}

/// `route_around_signed_out_default_powershell` with the profile each slot routes to (`None`: none).
fn route_powershell_with(text: &str, mut profile_of: impl FnMut(&str) -> Option<String>) -> String {
    let mut profiles: HashMap<String, Option<String>> = HashMap::new();
    let mut wraps = Vec::new();
    for (found, _) in text.match_indices("cswap.exe'") {
        let Some(start) = text[..found].rfind("& '") else {
            continue;
        };
        // The copy a restore banner prints sits inside a quoted string, where every quote is doubled.
        if text[start + 3..found].contains('\'') || !powershell_command_position(&text[..start]) {
            continue;
        }
        let after = found + "cswap.exe'".len();
        let Some(slot) = powershell_run_slot(&text[after..]) else {
            continue;
        };
        if let Some(profile) = profiles
            .entry(slot.clone())
            .or_insert_with(|| profile_of(&slot))
        {
            if !text[..start].ends_with(&powershell_profile_block_start(profile)) {
                wraps.push((start, powershell_command_end(text, after), profile.clone()));
            }
        }
    }
    let mut routed = text.to_string();
    for (start, end, profile) in wraps.into_iter().rev() {
        let wrapped = format!(
            "& {{ {}{} }} finally {{ Remove-Item Env:CLAUDE_CONFIG_DIR -ErrorAction Ignore }} }}",
            powershell_profile_block_start(&profile),
            &text[start..end]
        );
        routed.replace_range(start..end, &wrapped);
    }
    routed
}

/// CDXC:AgentProviders 2026-11-09 WHY:
/// GitHub #521: a Windows restore ran its `cswap run` inside two copies of this block, because the account command a wake is handed was routed once already and the wake's startup text is routed again (zmx/provider.rs). A command already inside the block for its own profile is left as it is, so routing twice is routing once; the same holds for the `CLAUDE_CONFIG_DIR=… ` prefix off Windows.
/// The opening of the block that runs a command with `CLAUDE_CONFIG_DIR` set to `profile`, up to the command.
fn powershell_profile_block_start(profile: &str) -> String {
    format!(
        "$env:CLAUDE_CONFIG_DIR = {}; try {{ ",
        crate::agents::quote_shell_arg(profile)
    )
}

/// Whether PowerShell expects a command right after `before`.
fn powershell_command_position(before: &str) -> bool {
    let before = before.trim_end();
    before.is_empty() || before.ends_with([';', '{', '(', '|', '\n'])
}

/// The slot of `run '<N>'` (or `run <N>`) at the start of `rest`.
fn powershell_run_slot(rest: &str) -> Option<String> {
    let rest = rest.strip_prefix(char::is_whitespace)?.trim_start();
    let rest = rest.strip_prefix("run")?;
    let rest = rest.strip_prefix(char::is_whitespace)?.trim_start();
    let slot: String = rest
        .trim_start_matches('\'')
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    (!slot.is_empty()).then_some(slot)
}

/// Where the PowerShell command whose arguments start at `from` ends: the first `;`, `|`, line
/// break or unmatched `}` outside quotes, with trailing spaces left outside.
fn powershell_command_end(text: &str, from: usize) -> usize {
    let (mut single, mut double, mut escaped, mut depth) = (false, false, false, 0usize);
    let mut end = text.len();
    for (offset, ch) in text[from..].char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\'' if !double => single = !single,
            '"' if !single => double = !double,
            '`' if !single => escaped = true,
            _ if single || double => {}
            '{' => depth += 1,
            '}' if depth > 0 => depth -= 1,
            ';' | '|' | '\n' | '\r' | '}' => {
                end = from + offset;
                break;
            }
            _ => {}
        }
    }
    from + text[from..end].trim_end().len()
}

/// Whether a word that follows `before` is where the shell expects a command name.
fn in_command_position(before: &str) -> bool {
    let before = before.trim_end_matches([' ', '\t']);
    if before.is_empty() || before.ends_with(['\n', ';', '|', '&', '(', '{', '`']) {
        return true;
    }
    let word_start = before
        .rfind(|ch: char| ch.is_whitespace() || ";|&({`".contains(ch))
        .map_or(0, |at| at + 1);
    let word = &before[word_start..];
    // A custom agent's own variables (`FOO=1 claude …`) stay in front of the cswap wrapper (launch.rs `with_account_command`).
    let assignment = word.split_once('=').is_some_and(|(name, _)| {
        !name.is_empty() && name.bytes().all(|b| b == b'_' || b.is_ascii_alphanumeric())
    });
    (assignment || matches!(word, "then" | "else" | "do"))
        && in_command_position(&before[..word_start])
}

/// The slot of a command that starts at `from` and runs cswap as `cswap run <slot>`.
fn cswap_run_slot(text: &str, from: usize) -> Option<String> {
    let (_, end, word) = crate::agents::command_word(text, from)?;
    if Path::new(&word).file_name()?.to_str()? != "cswap" {
        return None;
    }
    let (_, end, run) = crate::agents::command_word(text, end)?;
    if run != "run" {
        return None;
    }
    let (_, _, slot) = crate::agents::command_word(text, end)?;
    (!slot.is_empty() && slot.bytes().all(|byte| byte.is_ascii_digit())).then_some(slot)
}

/// The `CLAUDE_CONFIG_DIR` an argv-launched `cswap run <slot>` needs (a Claude cloud session's
/// runner), for the same reason `route_around_signed_out_default` adds it to a shell command.
pub(crate) fn signed_out_default_config_dir(slot: &str) -> Option<String> {
    if cfg!(windows) {
        return None;
    }
    signed_out_default_profile(&super::launch::home().ok()?, slot)
}

/// The slot's session profile when `cswap run <slot>` would start Claude on a default login that names the slot's account but holds no credential, or one cswap reads signed out while the slot's saved copy is newer (restore.rs). Every start, wake, resume and account switch on a slot passes here first, so a slot that reads Needs sign-in gets its login restored from this computer's newer copy before cswap runs (`restore::before_start`).
fn signed_out_default_profile(home: &Path, slot: &str) -> Option<String> {
    // Don't allow on Settings › Accounts: no look at the default login (its file, Keychain item or
    // `claude auth status`); `cswap run` starts as typed (agent_data_access.rs).
    if !crate::agent_data_access::sign_ins_allowed() {
        return None;
    }
    super::restore::before_start(home, slot);
    let slot = ClaudeSlot::read(home, slot).ok()?;
    (slot.names_default_login(home)
        && (default_login_signed_out(home)
            || super::restore::default_login_behind_saved_copy(home, &slot)))
    .then(|| slot.session_dir())
}

/// The sign-ins of the account that its slot holds: the saved one and the one before it.
pub(crate) fn saved_sign_ins(home: &Path, selector: &str, email: &str) -> Vec<SignIn> {
    let saved = super::restore::saved_login(home, selector, email).ok();
    let previous = super::restore::previous_login(home, selector, email);
    [saved.flatten(), previous]
        .into_iter()
        .flatten()
        .filter_map(|login| SignIn::read(&login))
        .collect()
}

/// The account a sign-in was just made for, and what is known of it.
pub(crate) struct SignedIn<'a> {
    /// The folder the sign-in was made in.
    pub(crate) profile: &'a Path,
    pub(crate) selector: &'a str,
    pub(crate) email: &'a str,
    pub(crate) organization: &'a str,
    /// What its slot held before ([`saved_sign_ins`]).
    pub(crate) earlier: Vec<SignIn>,
}

/// Puts the sign-in just made, and saved in its slot, into the default login of the same account
/// too. `save_again` saves it in the slot once more. False when an older sign-in can still take its
/// place.
///
/// CDXC:AgentProviders 2026-12-30 WHY:
/// A sign-in through Ghostex reached the account's Claude Swap slot only. When the account is also the computer's default login, Claude Swap took the older sign-in there for a renewed copy at its next usage read and saved it over the new one (`_resync_rotated_backup`, the same in 1.0.0 and 1.9.0); and when the default login had been emptied on 401 while `~/.claude.json` still named the account, `cswap list` read the active slot as `no_credentials` until `~/.claude` got the new sign-in too. Wait before retrying a read (never after reading `own_login`), skip `cswap switch` when `~/.claude` already holds the new sign-in, and leave one-year tokens, API keys and other accounts untouched. Supersedes 2026-12-29 by also refreshing an empty default login of the same account.
pub(crate) fn follow_new_sign_in(
    home: &Path,
    cswap: &Path,
    signed_in: &SignedIn,
    save_again: impl Fn() -> bool,
) -> bool {
    use super::{claude_resets, replaced_login, restore};
    if !crate::agent_data_access::sign_ins_allowed() {
        return true;
    }
    replaced_login::clear_left(home);
    // The browser sign-in behind it is done: one slow answer of the Keychain must not waste it.
    let new = (0..3).find_map(|_| restore::login_in(signed_in.profile));
    let Some(new) = new.and_then(|login| SignIn::read(&login)) else {
        return false;
    };
    follow_new_sign_in_with(
        &new,
        &signed_in.earlier,
        || std::thread::sleep(Duration::from_secs(2)),
        || {
            claude_resets::forget_keychain_reads();
            restore::saved_login(home, signed_in.selector, signed_in.email)
                .ok()
                .flatten()
                .and_then(|login| SignIn::read(&login))
        },
        || restore::default_login(home),
        || default_login_empty_for_account(home, signed_in.email, signed_in.organization),
        |login| claude_resets::whose(login, signed_in.email, signed_in.organization),
        save_again,
        |replaced| {
            let Some(note) = replaced_login::Note::write(replaced) else {
                return false;
            };
            let mut switch = crate::platform::process::background_command(cswap);
            switch
                .args(["switch", signed_in.selector, "--force", "--json"])
                .current_dir(home)
                .env_remove("CLAUDE_CONFIG_DIR")
                .env_remove("CLAUDE_SECURESTORAGE_CONFIG_DIR");
            let switched = note.run(switch);
            note.clear(home, cswap);
            switched
        },
    )
}

#[allow(clippy::too_many_arguments)]
fn follow_new_sign_in_with(
    new: &SignIn,
    earlier: &[SignIn],
    mut sleep_retry: impl FnMut(),
    mut read_saved: impl FnMut() -> Option<SignIn>,
    mut read_own: impl FnMut() -> Result<Option<String>, ()>,
    mut matches_default: impl FnMut() -> bool,
    mut whose: impl FnMut(&str) -> super::claude_resets::Whose,
    mut save_again: impl FnMut() -> bool,
    mut switch_own: impl FnMut(Option<SignIn>) -> bool,
) -> bool {
    use super::{claude_resets::Whose, restore};
    enum Own<'a> {
        SignIn(SignIn, &'a str),
        Empty,
        Protected,
        Unreadable,
    }
    let mut wait = false;
    let mut fast_recheck_used = false;
    for attempt in 0..4 {
        if wait {
            sleep_retry();
        }
        wait = true;
        let is_saved = read_saved().is_some_and(|saved| saved.is(new));
        let own_login = read_own();
        let own = match &own_login {
            Ok(Some(login)) => match SignIn::read(login) {
                Some(own) => Own::SignIn(own, login),
                None if restore::is_empty_login(login) => Own::Empty,
                // One-year token, API key or unknown non-empty credential: never overwrite it.
                None => Own::Protected,
            },
            Ok(None) => Own::Empty,
            Err(()) => Own::Unreadable,
        };
        let is_own = matches!(&own, Own::SignIn(own, _) if own.is(new));
        if is_saved && is_own {
            return true;
        }
        let empty_of_this_account = matches!(own, Own::Empty) && matches_default();
        match &own {
            Own::Protected => return is_saved || save_again(),
            Own::Empty if !empty_of_this_account => return is_saved || save_again(),
            _ => {}
        }
        if attempt == 3 {
            // An empty default login holds no older sign-in that could clobber the slot, so a
            // transient switch failure must not reject the completed sign-in.
            return empty_of_this_account && (is_saved || save_again());
        }
        if is_own {
            // The default login already holds the new sign-in: only re-save the slot.
            if save_again() && !fast_recheck_used {
                wait = false;
                fast_recheck_used = true;
            }
            continue;
        }
        let replaced = match own {
            Own::SignIn(own, login) => {
                // A forced switch replaces whatever is there, so it has to be this account's.
                if !earlier.iter().any(|prior| own.has_key_of(prior)) {
                    match whose(login) {
                        Whose::This => {}
                        // Claude Swap saves neither over a sign-in.
                        Whose::Another | Whose::Refused => return is_saved || save_again(),
                        Whose::NoAnswer => continue,
                    }
                }
                Some(own)
            }
            Own::Empty => None,
            Own::Unreadable => continue,
            Own::Protected => unreachable!(),
        };
        // An account list read meanwhile can have put the older sign-in back already.
        if !is_saved && !save_again() {
            continue;
        }
        if switch_own(replaced) && !fast_recheck_used {
            wait = false;
            fast_recheck_used = true;
        }
    }
    false
}

/// Whether `~/.claude.json` names `(email, organization)` and does not configure an API key
/// (`primaryApiKey` or approved key in `without_subscription`).
fn default_claude_json_allows_empty_switch(home: &Path, email: &str, organization: &str) -> bool {
    let Some(summary) = super::claude_json_cache::read_claude_json_summary(
        &ghostex_paths::agent_homes::claude_json_path(home),
    ) else {
        return false;
    };
    !summary.without_subscription
        && summary
            .email_address
            .as_deref()
            .is_some_and(|e| e.eq_ignore_ascii_case(email))
        && summary.organization_uuid.as_deref() == Some(organization)
}

/// Whether an empty default OAuth store belongs to `(email, organization)` and holds no managed
/// API key (`primaryApiKey` / approved key in `~/.claude.json`, or macOS's `"Claude Code"`
/// Keychain item), so `cswap switch --force` will not clear a user-chosen API key.
fn default_login_empty_for_account(home: &Path, email: &str, organization: &str) -> bool {
    if !default_claude_json_allows_empty_switch(home, email, organization) {
        return false;
    }
    #[cfg(target_os = "macos")]
    if !keychain_item_missing("Claude Code") {
        return false;
    }
    true
}

/// Whether the default login certainly holds no working credential: no credential material at all, read the way Claude Swap reads a profile's (no non-empty `~/.claude/.credentials.json` and, on macOS, a Keychain miss), or material Claude itself reports signed out. A Keychain or a Claude that cannot answer counts as signed in, which leaves cswap's own choice alone.
pub(super) fn default_login_signed_out(home: &Path) -> bool {
    let file = std::fs::read_to_string(
        ghostex_paths::agent_homes::claude_default_home(home).join(".credentials.json"),
    )
    .is_ok_and(|text| !text.trim().is_empty());
    #[cfg(target_os = "macos")]
    if !file && keychain_item_missing("Claude Code-credentials") {
        return true;
    }
    #[cfg(not(target_os = "macos"))]
    if !file {
        return true;
    }
    claude_reports_signed_out(home)
}

/// How long one `claude auth status` answer stands, so the slots of one start and a burst of wakes ask once.
const AUTH_STATUS_TTL: Duration = Duration::from_secs(30);

static AUTH_STATUS: Mutex<Option<(Instant, bool)>> = Mutex::new(None);

/// Drops any cached `claude auth status` answer (for example after a Claude sign-in may have
/// updated `~/.claude`).
pub(super) fn forget_auth_status() {
    *AUTH_STATUS.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// `claude auth status --json` on the default login says it is not logged in. It reads the stored
/// login without refreshing or rewriting it.
fn claude_reports_signed_out(home: &Path) -> bool {
    if let Some((at, signed_out)) = *AUTH_STATUS.lock().unwrap_or_else(|e| e.into_inner()) {
        if at.elapsed() < AUTH_STATUS_TTL {
            return signed_out;
        }
    }
    let Some(claude) = super::helpers::probe_executable(home, "claude") else {
        return false;
    };
    let mut command = crate::platform::process::background_command(claude);
    // The default login as cswap's shortcut starts it: the same environment, no profile directory.
    command
        .args(["auth", "status", "--json"])
        .current_dir(home)
        .env_remove("CLAUDE_CONFIG_DIR")
        .env_remove("CLAUDE_SECURESTORAGE_CONFIG_DIR");
    let signed_out = output_within(command, Duration::from_secs(10))
        .is_some_and(|out| auth_status_signed_out(&out));
    *AUTH_STATUS.lock().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), signed_out));
    signed_out
}

/// Has Claude try the default login with one short message, and says whether it still works.
///
/// CDXC:AgentProviders 2026-12-28 WHY:
/// A sign-in whose 30 days are over stays on disk looking whole until Claude tries to renew it, and
/// `cswap run` goes on starting Claude there. When the renewal is refused, Claude signs the default
/// login out itself (Claude Code 2.1.358, tried against a stand-in: no message is sent then), so
/// Ghostex never has to touch it, and a one-year token can take over before a chat has failed.
/// Without hooks, MCP servers or a saved session: nothing of the user's runs for this. BLOCKING.
pub(super) fn claude_renews(home: &Path) -> bool {
    let Some(claude) = super::helpers::probe_executable(home, "claude") else {
        return false;
    };
    let Ok(folder) = tempfile::tempdir() else {
        return false;
    };
    let mut command = crate::platform::process::background_command(claude);
    // Nothing but the default login may answer.
    for name in crate::cloud_boxes::pasted_token::OTHER_LOGINS {
        command.env_remove(name);
    }
    command
        .args(["-p", "Reply with the single word OK.", "--model", "haiku"])
        .args(["--output-format", "json", "--max-turns", "1"])
        .args(["--no-session-persistence", "--strict-mcp-config"])
        .args(["--settings", r#"{"disableAllHooks":true}"#])
        .current_dir(folder.path())
        .env_remove("CLAUDE_CONFIG_DIR")
        .env("CLAUDE_CODE_MAX_RETRIES", "0")
        .env("DISABLE_AUTOUPDATER", "1");
    let answer = output_within(command, Duration::from_secs(45));
    forget_auth_status();
    answer
        .and_then(|said| serde_json::from_str::<serde_json::Value>(said.trim()).ok())
        .is_some_and(|said| said["is_error"] == false)
}

/// Whether `command` exited cleanly within `limit`, discarding its output so a large reply cannot
/// stall it.
pub(super) fn status_within(mut command: std::process::Command, limit: Duration) -> bool {
    use std::process::Stdio;
    let Ok(mut child) = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) if started.elapsed() < limit => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

/// What `command` printed, if it finished within `limit`.
pub(super) fn output_within(mut command: std::process::Command, limit: Duration) -> Option<String> {
    use std::{io::Read, process::Stdio};
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if started.elapsed() < limit => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let mut out = String::new();
    child.stdout.take()?.read_to_string(&mut out).ok()?;
    Some(out)
}

/// Whether `claude auth status --json` output says the login is signed out (`"loggedIn": false`).
/// Output it cannot read says nothing.
fn auth_status_signed_out(stdout: &str) -> bool {
    stdout
        .find('{')
        .and_then(|start| serde_json::from_str::<serde_json::Value>(stdout[start..].trim()).ok())
        .is_some_and(|status| status["loggedIn"] == false)
}

/// `security find-generic-password` without `-w` reads only the item's attributes; exit status 44 is "no such item".
#[cfg(target_os = "macos")]
fn keychain_item_missing(service: &str) -> bool {
    use std::{
        process::{Command, Stdio},
        time::{Duration, Instant},
    };
    let Some(user) = std::env::var("USER").ok().filter(|user| !user.is_empty()) else {
        return false;
    };
    let Ok(mut child) = Command::new("/usr/bin/security")
        .args(["find-generic-password", "-a", &user, "-s", service])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.code() == Some(44),
            Ok(None) if started.elapsed() < Duration::from_secs(5) => {
                std::thread::sleep(Duration::from_millis(10));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_claude_auth_status() {
        // What `claude auth status --json` (Claude Code 2.1.309) printed for this Mac's default
        // login on 2026-10-26, its Keychain item still present.
        let signed_out = r#"{
  "loggedIn": false,
  "authMethod": "none",
  "apiProvider": "firstParty",
  "analyticsDisabled": false,
  "projectsDirectory": "/Users/madda/.claude/projects",
  "configDirectory": "/Users/madda/.claude"
}"#;
        assert!(auth_status_signed_out(signed_out));
        assert!(!auth_status_signed_out(
            r#"{"loggedIn": true, "authMethod": "claude.ai"}"#
        ));
        // A warning line before the JSON is skipped; output without an answer says nothing.
        assert!(auth_status_signed_out(
            "Update available\n{\"loggedIn\":false}"
        ));
        assert!(!auth_status_signed_out("error: unknown command 'auth'"));
        assert!(!auth_status_signed_out(r#"{"authMethod": "none"}"#));
        assert!(!auth_status_signed_out(""));
    }

    fn fake_login(refresh: &str, expires_at: i64) -> String {
        serde_json::json!({
            "claudeAiOauth": {
                "accessToken": format!("sk-ant-oat01-{refresh}"),
                "refreshToken": format!("sk-ant-ort01-{refresh}"),
                "expiresAt": expires_at,
                "refreshTokenExpiresAt": 2_000_000_000_000i64,
            }
        })
        .to_string()
    }

    #[test]
    fn follow_waits_before_reading_own_login_not_after() {
        use super::super::claude_resets::Whose;
        use std::cell::RefCell;
        let new_json = fake_login("new", 200);
        let old_json = fake_login("old", 100);
        let new = SignIn::read(&new_json).unwrap();
        let old = SignIn::read(&old_json).unwrap();

        let events: RefCell<Vec<&'static str>> = RefCell::new(Vec::new());
        let mut own_reads = 0usize;
        let ok = follow_new_sign_in_with(
            &new,
            &[old],
            || events.borrow_mut().push("sleep"),
            || Some(new.clone()),
            || {
                events.borrow_mut().push("read_own");
                own_reads += 1;
                match own_reads {
                    1 => Err(()),
                    2 => Ok(Some(old_json.clone())),
                    _ => Ok(Some(new_json.clone())),
                }
            },
            || true,
            |_| Whose::This,
            || true,
            |_| {
                events.borrow_mut().push("switch");
                true
            },
        );
        assert!(ok);
        // Retry 1 sleeps BEFORE reading own_login; switch acts on the fresh read right after;
        // immediate verification read sees new_json without sleeping again.
        assert_eq!(
            *events.borrow(),
            vec!["read_own", "sleep", "read_own", "switch", "read_own"]
        );
    }

    #[test]
    fn follow_only_saves_slot_when_own_login_is_already_new() {
        use super::super::claude_resets::Whose;
        use std::cell::Cell;
        let new_json = fake_login("new", 200);
        let new = SignIn::read(&new_json).unwrap();

        let saved = Cell::new(false);
        let mut saves = 0usize;
        let mut switches = 0usize;
        let mut sleeps = 0usize;
        let ok = follow_new_sign_in_with(
            &new,
            &[],
            || sleeps += 1,
            || saved.get().then(|| new.clone()),
            || Ok(Some(new_json.clone())),
            || true,
            |_| Whose::This,
            || {
                saves += 1;
                saved.set(true);
                true
            },
            |_| {
                switches += 1;
                true
            },
        );
        assert!(ok);
        assert_eq!(saves, 1);
        assert_eq!(
            switches, 0,
            "must not switch when own login is already the new one"
        );
        assert_eq!(sleeps, 0);
    }

    #[test]
    fn follow_switches_empty_own_login_of_same_account_and_protects_others() {
        use super::super::claude_resets::Whose;
        use std::cell::RefCell;
        let new_json = fake_login("new", 200);
        let new = SignIn::read(&new_json).unwrap();
        let empty_json = r#"{"claudeAiOauth":{"accessToken":"","refreshToken":""}}"#.to_string();
        let one_year =
            r#"{"claudeAiOauth":{"accessToken":"sk-ant-oat01-1yr","scopes":["user:inference"]}}"#
                .to_string();

        // 1. Empty own login matching this account -> switches with None note and succeeds.
        let own_now = RefCell::new(empty_json.clone());
        let mut switched_with: Vec<Option<SignIn>> = Vec::new();
        let ok = follow_new_sign_in_with(
            &new,
            &[],
            || {},
            || Some(new.clone()),
            || Ok(Some(own_now.borrow().clone())),
            || true,
            |_| Whose::Another,
            || true,
            |replaced| {
                switched_with.push(replaced);
                *own_now.borrow_mut() = new_json.clone();
                true
            },
        );
        assert!(ok);
        assert_eq!(switched_with, vec![None]);

        // 2. Empty own login of another account -> never switches, keeps slot.
        let mut switches = 0usize;
        let ok = follow_new_sign_in_with(
            &new,
            &[],
            || {},
            || Some(new.clone()),
            || Ok(Some(empty_json.clone())),
            || false,
            |_| Whose::Another,
            || true,
            |_| {
                switches += 1;
                true
            },
        );
        assert!(ok);
        assert_eq!(switches, 0);

        // 3. One-year token in own login -> never switches, keeps slot.
        let mut switches = 0usize;
        let ok = follow_new_sign_in_with(
            &new,
            &[],
            || {},
            || Some(new.clone()),
            || Ok(Some(one_year.clone())),
            || true,
            |_| Whose::This,
            || true,
            |_| {
                switches += 1;
                true
            },
        );
        assert!(ok);
        assert_eq!(switches, 0);

        // 4. Empty own login matching this account when switch stays locked -> still keeps slot.
        let mut switches = 0usize;
        let ok = follow_new_sign_in_with(
            &new,
            &[],
            || {},
            || Some(new.clone()),
            || Ok(Some(empty_json.clone())),
            || true,
            |_| Whose::Another,
            || true,
            |_| {
                switches += 1;
                false
            },
        );
        assert!(ok);
        assert_eq!(switches, 3);

        // 5. Missing/empty .credentials.json with primaryApiKey or approved API key in
        // ~/.claude.json -> treated as protected, never switches (would clear the API key).
        let dir = tempfile::tempdir().unwrap();
        let write_cfg = |name: &str, body: serde_json::Value| {
            let home = dir.path().join(name);
            std::fs::create_dir_all(&home).unwrap();
            std::fs::write(home.join(".claude.json"), body.to_string()).unwrap();
            home
        };
        let primary_home = write_cfg(
            "primary",
            serde_json::json!({
                "oauthAccount": {
                    "emailAddress": "alice@madeup.example",
                    "organizationUuid": "org-a"
                },
                "primaryApiKey": "sk-ant-api03-madeup-key"
            }),
        );
        let mut switches = 0usize;
        let ok = follow_new_sign_in_with(
            &new,
            &[],
            || {},
            || Some(new.clone()),
            || Ok(None),
            || {
                default_claude_json_allows_empty_switch(
                    &primary_home,
                    "alice@madeup.example",
                    "org-a",
                )
            },
            |_| Whose::This,
            || true,
            |_| {
                switches += 1;
                true
            },
        );
        assert!(ok);
        assert_eq!(
            switches, 0,
            "primaryApiKey in ~/.claude.json must be protected"
        );

        let approved_home = write_cfg(
            "approved",
            serde_json::json!({
                "oauthAccount": {
                    "emailAddress": "alice@madeup.example",
                    "organizationUuid": "org-a"
                },
                "customApiKeyResponses": { "approved": ["sk-ant-api03-approved"] }
            }),
        );
        assert!(!default_claude_json_allows_empty_switch(
            &approved_home,
            "alice@madeup.example",
            "org-a"
        ));

        // Same ~/.claude.json without any API key -> allowed to switch.
        let clean_home = write_cfg(
            "clean",
            serde_json::json!({
                "oauthAccount": {
                    "emailAddress": "alice@madeup.example",
                    "organizationUuid": "org-a"
                }
            }),
        );
        assert!(default_claude_json_allows_empty_switch(
            &clean_home,
            "alice@madeup.example",
            "org-a"
        ));
    }
}

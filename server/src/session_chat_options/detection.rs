use super::*;

// ---------------------------------------------------------------------------
// Detection
// ---------------------------------------------------------------------------

/// Scans the tail window bottom-up; the bottom-most match wins. Returns `None`
/// when the window carries no statusline this parser understands. A detection
/// carries the agent's whole footer (statusline down to the bottom of the
/// screen, stopping above Claude's subagent block) as `terminal_status_line`.
pub fn detect_session_chat_selection(
    agent: SessionChatOptionAgent,
    text: &str,
) -> Option<SessionChatDetectedSelection> {
    let scanned_lines = scan_window(text);
    let empryo_head = if agent == SessionChatOptionAgent::Empryo {
        crate::session_chat_composer::empryo_input_head(&scanned_lines)
    } else {
        None
    };
    let claude_footer_rule = (agent == SessionChatOptionAgent::Claude)
        .then(|| claude_footer_rule(&scanned_lines))
        .flatten();
    let codex_footer_prompt = (agent == SessionChatOptionAgent::Codex)
        .then(|| codex_footer_prompt(&scanned_lines))
        .flatten();
    let mut found = SessionChatDetectedSelection::default();
    // Index of the topmost line that supplied any value; the footer capture
    // starts there.
    let mut topmost_match: Option<usize> = None;
    for (index, scanned) in scanned_lines.iter().enumerate().rev() {
        if claude_footer_rule.is_some_and(|rule| index <= rule)
            || codex_footer_prompt.is_some_and(|prompt| index <= prompt)
        {
            break;
        }
        match agent {
            SessionChatOptionAgent::Antigravity => {
                if let Some(selection) = match_antigravity_statusline(scanned) {
                    found = selection;
                    topmost_match = Some(index);
                    break;
                }
                continue;
            }
            SessionChatOptionAgent::Cursor => {
                if let Some(selection) = match_cursor_statusline(scanned) {
                    found = selection;
                    topmost_match = Some(index);
                    if let Some(above) = index.checked_sub(1) {
                        if let Some((mode, own_line)) =
                            match_cursor_mode_line(&scanned_lines[above])
                        {
                            found.mode = Some(mode);
                            if own_line {
                                topmost_match = Some(above);
                            }
                        }
                    }
                    break;
                }
                continue;
            }
            SessionChatOptionAgent::Pi => {
                if let Some(selection) = match_pi_statusline(scanned) {
                    found = selection;
                    topmost_match = Some(index);
                    break;
                }
                continue;
            }
            SessionChatOptionAgent::Omp => {
                if let Some(selection) = match_omp_statusline(scanned) {
                    found = selection;
                    topmost_match = Some(index);
                    break;
                }
                continue;
            }
            SessionChatOptionAgent::Empryo => {
                if let Some(selection) = match_empryo_statusline(scanned) {
                    found = selection;
                    topmost_match = Some(index);
                    break;
                }
                // The border line is the whole reading; the rows below it are the input box.
                if empryo_head == Some(index) {
                    if let Some(selection) = match_empryo_input_head(scanned) {
                        found = selection;
                        break;
                    }
                }
                continue;
            }
            SessionChatOptionAgent::Dsh => {
                if let Some(selection) = match_dsh_statusline(scanned) {
                    found = selection;
                    topmost_match = Some(index);
                    break;
                }
                continue;
            }
            SessionChatOptionAgent::CommandCode => {
                if let Some(mode) = match_commandcode_mode_line(scanned) {
                    found.mode = Some(mode);
                    topmost_match = Some(index);
                    break;
                }
                // `? for shortcuts` with no mode line above it is the default mode.
                if is_commandcode_shortcuts_line(scanned) {
                    let above = index
                        .checked_sub(1)
                        .and_then(|above| match_commandcode_mode_line(&scanned_lines[above]));
                    topmost_match = Some(index.saturating_sub(usize::from(above.is_some())));
                    found.mode = Some(above.unwrap_or_else(commandcode_default_mode));
                    break;
                }
                continue;
            }
            SessionChatOptionAgent::Hermes => {
                if let Some(selection) = match_hermes_statusline(scanned) {
                    found = selection;
                    topmost_match = Some(index);
                    break;
                }
                continue;
            }
            SessionChatOptionAgent::Copilot => {
                if let Some(selection) =
                    crate::session_chat_copilot_status::match_copilot_statusline(scanned)
                {
                    found = selection;
                    topmost_match = Some(index);
                    break;
                }
                continue;
            }
            _ => {}
        }
        // Grok draws its statusline on the composer box's bottom border.
        let unboxed;
        let line = if agent == SessionChatOptionAgent::Grok {
            unboxed = strip_box_drawing(scanned);
            &unboxed
        } else {
            scanned
        };
        if is_divider_line(line) {
            continue;
        }
        let (line, codex_plan_mode) = if agent == SessionChatOptionAgent::Codex {
            strip_codex_plan_mode_marker(line)
        } else {
            (line.as_str(), false)
        };
        let segments = line_segments(line);
        let matched_before = (
            found.model.is_some(),
            found.effort.is_some(),
            found.mode.is_some(),
        );
        for segment in segments.iter() {
            match agent {
                SessionChatOptionAgent::Claude => {
                    if found.model.is_none() {
                        found.model = match_claude_model(segment);
                    }
                    if found.effort.is_none() {
                        found.effort = match_claude_effort(segment);
                    }
                    if found.mode.is_none() {
                        found.mode = match_claude_mode(segment);
                    }
                }
                SessionChatOptionAgent::Codex => {
                    if found.model.is_none() && found.effort.is_none() {
                        if let Some(mut selection) = match_codex_segment(segment) {
                            if codex_plan_mode
                                || codex_plan_in_shortcuts(&scanned_lines[index + 1..])
                            {
                                selection.mode = Some(codex_plan_mode_choice());
                            }
                            found = selection;
                        }
                    }
                }
                SessionChatOptionAgent::Antigravity => {
                    unreachable!("Antigravity is parsed as a complete statusline")
                }
                SessionChatOptionAgent::Cursor => {
                    unreachable!("Cursor is parsed as a complete statusline")
                }
                SessionChatOptionAgent::Grok => {
                    if found.model.is_none() && found.effort.is_none() {
                        if let Some(mut selection) = match_grok_segment(segment) {
                            selection.mode = Some(grok_mode_choice(&segments));
                            found = selection;
                        }
                    }
                }
                SessionChatOptionAgent::Hermes => {
                    unreachable!("Hermes is parsed as a complete statusline")
                }
                SessionChatOptionAgent::Omp => {
                    unreachable!("Omp is parsed as a complete statusline")
                }
                SessionChatOptionAgent::Empryo => {
                    unreachable!("Empryo is parsed as a complete statusline")
                }
                SessionChatOptionAgent::Pi => unreachable!("Pi is parsed as a complete statusline"),
                SessionChatOptionAgent::Dsh => {
                    unreachable!("DeepSeek Harness is parsed as a complete statusline")
                }
                SessionChatOptionAgent::CommandCode => {
                    unreachable!("Command Code is parsed as a complete statusline")
                }
                // ZCode has no segment grammar: it is an option agent only so
                // the notice classifier accepts it (see the enum's CDXC).
                SessionChatOptionAgent::Zcode => {}
                SessionChatOptionAgent::Copilot => {
                    unreachable!("Copilot is parsed as a complete statusline")
                }
            }
        }
        if (
            found.model.is_some(),
            found.effort.is_some(),
            found.mode.is_some(),
        ) != matched_before
        {
            topmost_match = Some(index);
        }
        if found.model.is_some() && found.effort.is_some() {
            break;
        }
    }
    if agent == SessionChatOptionAgent::Claude {
        found.claude_ultracode = claude_ultracode_on_lines(&scanned_lines);
        if found.claude_ultracode == Some(true) {
            found.effort = Some(SessionChatDetectedChoice {
                value: "ultracode".to_string(),
                label: "ultracode".to_string(),
                source: SessionChatOptionEvidence::Terminal,
            });
        }
    }
    if agent == SessionChatOptionAgent::Codex {
        found.permissions = codex_permissions_on_screen(text);
    }
    if found.model.is_none()
        && found.effort.is_none()
        && found.mode.is_none()
        && found.permissions.is_none()
        && found.claude_ultracode.is_none()
    {
        return None;
    }
    if let Some(top) = topmost_match {
        let end = claude_subagent_block_start(agent, &scanned_lines)
            .filter(|start| *start > top)
            .unwrap_or(scanned_lines.len());
        let footer = scanned_lines[top..end]
            .iter()
            .map(|line| {
                // Claude Code's updater notices are not the session's status (the user's words are
                // in session_chat_update_hint.rs).
                let line = crate::session_chat_update_hint::without_claude_update_notice(line);
                // Grok draws its statusline on the composer's border chrome.
                if agent == SessionChatOptionAgent::Grok {
                    strip_box_drawing(line).trim().to_string()
                } else {
                    line.trim().to_string()
                }
            })
            .filter(|line| !line.is_empty() && !is_divider_line(line))
            .collect::<Vec<_>>()
            .join("\n");
        if !footer.is_empty() {
            found.terminal_status_line = Some(footer);
        }
    }
    Some(found)
}

/// Build a chat notice for an ACP (Non-CLI) session when a fatal approval-profile reload error
/// occurred or when Non-CLI mode skipped owner-configured extra flags/env from the agent's command.
pub(crate) fn acp_terminal_notice(
    acp_state: Option<&Value>,
    session: Option<&Value>,
) -> Option<crate::session_chat_notice::SessionChatTerminalNotice> {
    use crate::session_chat_notice::{
        SessionChatTerminalNotice, SessionChatTerminalNoticeAction,
        SessionChatTerminalNoticeSeverity, SessionChatTerminalNoticeSource,
    };

    if let Some(err) = acp_state
        .and_then(|s| s.get("fatalError"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some(
            SessionChatTerminalNotice::new(
                crate::session_chat_notice::SESSION_CHAT_NOTICE_AGENT_ERROR,
                SessionChatTerminalNoticeSeverity::Error,
                SessionChatTerminalNoticeSource::Watchdog,
                "Approval change failed",
            )
            .with_detail(
                "The agent couldn't restart with the new approval level. Try again, or start a new chat.",
            )
            .with_details(Some(err.to_string()))
            .with_actions(vec![SessionChatTerminalNoticeAction::try_again()])
            .with_input_blocking(false),
        );
    }

    if let Some(err) = acp_state
        .and_then(|s| s.get("authError"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let family = acp_state
            .and_then(|s| s.get("family"))
            .and_then(Value::as_str)
            .unwrap_or("claude");
        let agent_label = crate::acp::startup_error::agent_label(family);
        return Some(
            SessionChatTerminalNotice::new(
                crate::session_chat_notice::SESSION_CHAT_NOTICE_LOGIN_EXPIRED,
                SessionChatTerminalNoticeSeverity::Error,
                SessionChatTerminalNoticeSource::Watchdog,
                crate::acp::startup_error::signed_out_title(agent_label),
            )
            .with_detail(crate::acp::startup_error::signed_out_detail(agent_label))
            .with_details(Some(err.to_string()))
            .with_actions(vec![SessionChatTerminalNoticeAction::try_again()])
            .with_input_blocking(false),
        );
    }

    if let Some(last_err) = acp_state
        .and_then(|s| s.get("lastError"))
        .and_then(Value::as_object)
    {
        let message = last_err
            .get("message")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let code = last_err
            .get("code")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if let Some(message) = message {
            let family = acp_state
                .and_then(|s| s.get("family"))
                .and_then(Value::as_str)
                .unwrap_or("agent");
            let agent_label = crate::acp::startup_error::agent_label(family);
            let lower_code = code.unwrap_or_default().to_ascii_lowercase();
            let lower_msg = message.to_ascii_lowercase();
            // CDXC:AgentProviders 2026-11-26 WHY: GitHub #770: a Native Claude chat that ended on
            // "You've hit your weekly limit · resets Nov 30 at 7am" landed here as a generic agent
            // error, since none of the words below were in it and the stream row's `rate_limit`
            // code never reached `code`. Recovery then retried it on the full account for hours
            // instead of switching. The words are now the ones the transcript scan calls a limit.
            // CDXC:SessionChat 2026-12-24 WHY:
            // A reply a safety check stopped is no temporary error. As an `agentError` it was drawn twice, and account recovery sent "Continue the unfinished task" a few minutes later, past a stop only the user may answer (Q2705).
            // Only these agents' errors are retried by account recovery, which acts on it.
            let refused = matches!(family, "claude" | "openclaude" | "codex")
                .then(|| crate::session_chat_notice::classify_refused_request(code, message))
                .flatten();
            let (kind, title, detail) = if lower_code
                == ghostex_gx_chat_core::transcript::api_errors::REFUSAL_API_ERROR_CODE
            {
                (
                    crate::session_chat_notice::SESSION_CHAT_NOTICE_API_REFUSAL,
                    ghostex_gx_chat_core::transcript::api_errors::REFUSAL_TITLE.to_string(),
                    ghostex_gx_chat_core::transcript::api_errors::REFUSAL_BODY.to_string(),
                )
            } else if lower_code.contains("usagelimit")
                || lower_code.contains("rate_limit")
                || lower_msg.contains("rate limit")
                || crate::session_chat_notice_progress::usage_limit_error_message(message)
            {
                (
                    crate::session_chat_notice::SESSION_CHAT_NOTICE_USAGE_LIMIT,
                    format!("{agent_label} hit a usage limit"),
                    match crate::session_chat_notice::limit_reset(message) {
                        Some(reset) => format!(
                            "Switch this chat to another account, or wait for the limit to reset ({reset})."
                        ),
                        None => "Switch this chat to another account, or wait for the limit to reset."
                            .to_string(),
                    },
                )
            } else if lower_code.contains("unauthorized")
                || lower_code.contains("authentication_failed")
                // Pi's "No API key found for the selected model. Use /login…" carries no code.
                || crate::acp::startup_error::looks_like_auth_error(message)
            {
                (
                    crate::session_chat_notice::SESSION_CHAT_NOTICE_LOGIN_EXPIRED,
                    crate::acp::startup_error::signed_out_title(agent_label),
                    crate::acp::startup_error::signed_out_detail(agent_label),
                )
            } else if crate::accounts::api_errors::is_network_outage_error(message)
                || crate::accounts::api_errors::is_network_outage_error(&lower_code)
            {
                (
                    crate::session_chat_notice::SESSION_CHAT_NOTICE_STREAM_ERROR,
                    format!("{agent_label} could not reach the API"),
                    "Temporary network or DNS error. Ghostex will back off retries automatically."
                        .to_string(),
                )
            } else if let Some(rejected) = crate::session_chat_notice::classify_input_rejected_error(
                code,
                message,
                family,
                agent_label,
            ) {
                (
                    crate::session_chat_notice::SESSION_CHAT_NOTICE_INPUT_REJECTED,
                    rejected.title,
                    rejected.detail,
                )
            } else if refused.is_some_and(crate::session_chat_notice::RefusedRequest::chat_full) {
                (
                    crate::session_chat_notice::SESSION_CHAT_NOTICE_AGENT_ERROR,
                    crate::session_chat_notice::CHAT_FULL_TITLE.to_string(),
                    "Compact it to go on, or start a new chat.".to_string(),
                )
            } else {
                (
                    crate::session_chat_notice::SESSION_CHAT_NOTICE_AGENT_ERROR,
                    format!("{agent_label} could not finish"),
                    "The last request failed. Try sending again, or pick a different model."
                        .to_string(),
                )
            };
            let actions = if kind == crate::session_chat_notice::SESSION_CHAT_NOTICE_INPUT_REJECTED
                && crate::session_chat_notice::family_supports_input_rejected_rewind(family)
            {
                vec![SessionChatTerminalNoticeAction::rewind_last_message()]
            } else {
                Vec::new()
            };
            return Some(
                SessionChatTerminalNotice::new(
                    kind,
                    SessionChatTerminalNoticeSeverity::Error,
                    SessionChatTerminalNoticeSource::Watchdog,
                    title,
                )
                .with_detail(detail)
                .with_details(Some(message.to_string()))
                .with_refused(refused.filter(|_| {
                    kind == crate::session_chat_notice::SESSION_CHAT_NOTICE_AGENT_ERROR
                }))
                .with_actions(actions)
                .with_input_blocking(false),
            );
        }
    }

    if session.is_some_and(crate::accounts::long_token::night_cover::still_signed_out) {
        let agent_label = crate::acp::startup_error::agent_label("claude");
        return Some(
            SessionChatTerminalNotice::new(
                crate::session_chat_notice::SESSION_CHAT_NOTICE_LOGIN_EXPIRED,
                SessionChatTerminalNoticeSeverity::Error,
                SessionChatTerminalNoticeSource::Watchdog,
                crate::acp::startup_error::signed_out_title(agent_label),
            )
            .with_detail(crate::acp::startup_error::signed_out_detail(agent_label))
            .with_actions(vec![SessionChatTerminalNoticeAction::try_again()])
            .with_input_blocking(false),
        );
    }

    // What the Native host kept from the agent's own notifications (driver_codex_notices.rs),
    // the first one it lists.
    if let Some(note) = acp_state
        .and_then(|s| s.get("notices"))
        .and_then(Value::as_array)
        // Hosts started before the Settings change can still send the old card.
        .and_then(|notices| {
            notices.iter().find(|note| {
                let title = note["title"].as_str().unwrap_or_default();
                title != "MCP server did not start"
                    && !title.ends_with(" MCP servers did not start")
            })
        })
    {
        let text = |key: &str| {
            note.get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
        };
        if let Some(title) = text("title") {
            let severity = match text("severity") {
                Some("warning") => SessionChatTerminalNoticeSeverity::Warning,
                _ => SessionChatTerminalNoticeSeverity::Info,
            };
            let mut notice = SessionChatTerminalNotice::new(
                crate::session_chat_notice::SESSION_CHAT_NOTICE_AGENT_NOTE,
                severity,
                SessionChatTerminalNoticeSource::Watchdog,
                title,
            )
            .with_details(text("details").map(str::to_string))
            .with_input_blocking(false);
            if let Some(detail) = text("detail") {
                notice = notice.with_detail(detail);
            }
            if let Some(at) = text("detectedAt") {
                notice.detected_at = at.to_string();
            }
            return Some(notice);
        }
    }

    let family = acp_state
        .and_then(|s| s.get("family"))
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| acp_family_for_session(None, session));
    // Antigravity ends a turn that hit a usage limit, or that Google refused with "verify this
    // account", like any other; its session database says so (session_chat_antigravity_turn_error.rs).
    if crate::acp::canonical_native_family(&family) == Some("antigravity") {
        if let Some(notice) =
            session.and_then(crate::session_chat_antigravity_turn_error::failed_turn_notice)
        {
            return Some(notice);
        }
    }
    let ignored = session
        .and_then(|s| s.get("runtimeSettings"))
        .and_then(Value::as_object)
        .and_then(|rt| rt.get(crate::acp::SESSION_NON_CLI_IGNORED_COMMAND_KEY))
        .and_then(Value::as_str)
        .and_then(|saved| crate::acp::ignored_flags::still_ignored(&family, saved))?;
    // CDXC:AgentProviders 2026-11-28 DECISION:
    // Antigravity bills a conversation run by a custom agent (`--agent <name>`) at about 4 times
    // the usual quota (google-antigravity/antigravity-cli#1890, closed as intended). When Native
    // skipped `--agent` from an Antigravity command, the card does not offer Terminal, which would
    // run it at that cost, and points to AGENTS.md, GEMINI.md or a skill instead. SEE-ALSO: the
    // Command field's warning dot in
    // apps/desktop/src/app/window/settings_modal/tabs/agents/panel.rs.
    // CDXC:AgentProviders 2026-12-27 WHY: the card for other flags and agents offered Switch to
    // Terminal, which no Native chat's card does any more (agents in the terminal are hidden for
    // most people). It says where the flags are instead.
    let antigravity_agent_flag = crate::acp::canonical_native_family(&family)
        == Some("antigravity")
        && ignored
            .split_whitespace()
            .any(|token| token == "--agent" || token.starts_with("--agent="));
    let detail = if antigravity_agent_flag {
        "Antigravity bills custom agents (--agent) at about 4x the usual quota, so Native mode left it out. Put your instructions in AGENTS.md, GEMINI.md or a skill instead."
    } else {
        "This chat runs without the extra flags or environment settings in this agent's command. You can change the command in Settings > Agents."
    };
    let mut notice = SessionChatTerminalNotice::new(
        "nonCliIgnoredCommand",
        SessionChatTerminalNoticeSeverity::Info,
        SessionChatTerminalNoticeSource::Watchdog,
        "Custom flags ignored",
    )
    .with_detail(detail)
    .with_details(Some(ignored))
    .with_actions(vec![crate::acp::ignored_flags::never_show_action()])
    .with_input_blocking(false);
    if let Some(created_at) = session
        .and_then(|s| s.get("createdAt"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        notice.detected_at = created_at.to_string();
    }
    Some(notice)
}

/// CDXC:AgentScreenDetection 2026-12-13 WHY:
/// Codex 0.177.3 can put Plan on the shortcuts row below the model, with a warning to its
/// right. Otherwise the map switches mode but Ghostex retries /plan and reports Off. Accept
/// only the final row immediately after a recognized model and the exact shortcuts prefix.
fn codex_plan_in_shortcuts(after_model: &[String]) -> bool {
    let [line] = after_model else {
        return false;
    };
    let line = line.trim_start();
    let shortcuts = line.strip_prefix("← for agents · ").unwrap_or(line);
    let Some(status) = shortcuts.strip_prefix("? for shortcuts  ") else {
        return false;
    };
    let marker = status.split('·').next().unwrap_or_default().trim();
    matches!(
        marker,
        "Plan mode (shift+tab to cycle)" | "Plan mode (⇧tab to cycle)"
    )
}

/// Bottom-most Codex composer prompt row (`›` or `»`), so footer detection never climbs into chat
/// prose above the input box when the real status line is unrecognized.
fn codex_footer_prompt(lines: &[String]) -> Option<usize> {
    lines.iter().rposition(|line| {
        let trimmed = line.trim_start();
        trimmed.starts_with('›') || trimmed.starts_with('»')
    })
}

/// Where Claude's subagent block starts in the scanned footer, when one is on screen.
///
/// CDXC:AgentScreenDetection 2026-10-23 DECISION:
/// User chose to leave Claude's subagent rows out of `terminal_status_line` (the context meter's tooltip): their ticking timers changed the detected options every second, so every working chat's options were republished about every 2 seconds, and the subagent strip already shows those rows. The footer now ends where the block starts; other agents and a Claude footer without the block are unchanged.
/// SEE-ALSO: `agent_fleet_block_start` in session_chat_agent_fleet.rs, the tooltip in packages/gx-chat-core/src/menus/context/meter.rs.
fn claude_subagent_block_start(agent: SessionChatOptionAgent, lines: &[String]) -> Option<usize> {
    if agent != SessionChatOptionAgent::Claude {
        return None;
    }
    crate::session_chat_agent_fleet::agent_fleet_block_start(lines)
}

/// CDXC:AgentProviders 2026-09-29 WHY:
/// Claude Code 2.1.284 made Ultracode a switch beside the effort level ("high · ultracode"), and
/// neither its statusline JSON nor a custom status line names it: the only live sign is the
/// "ultracode" label on the top border of Claude's input box. Chat keeps Ultracode as the level
/// after Max, so a session with the switch on reads as effort `ultracode`, and the model picker
/// uses the same reading to decide whether a pick is already applied.
/// SEE-ALSO: server/src/session_chat_claude_effort_slider.rs `drive_claude_effort_slider`.
pub(crate) fn claude_ultracode_on(screen: &str) -> Option<bool> {
    claude_ultracode_on_lines(&scan_window(screen))
}

/// `lines` oldest first, as `scan_window` returns them. `None` when no input box is on screen.
fn claude_ultracode_on_lines(lines: &[String]) -> Option<bool> {
    let bottom = lines.iter().rposition(|line| is_divider_line(line))?;
    let top = lines[..bottom]
        .iter()
        .rposition(|line| is_divider_line(line))?;
    if !lines[top + 1].trim_start().starts_with('\u{276f}') {
        return None;
    }
    Some(
        lines[top]
            .split(|ch: char| ch == '\u{2500}' || ch.is_whitespace())
            .any(|word| word == "ultracode"),
    )
}

/// CDXC:AgentScreenDetection 2026-10-17 WHY:
/// Claude draws its own status line under the bottom rule of its input box, so only the lines under that rule describe this session. Everything above it is the conversation, and an agent that quotes another session's footer there ("Haiku 5.5 | low", read back with `ghostex read-text`) made gxserver report that model as this session's terminal reading whenever its own footer had no model segment the grammar knows (a custom status line), which is GitHub issue #248: an Opus session's chip read "Haiku 5.5 xHigh". `None` when no rule is in the window, which keeps the whole window as before.
fn claude_footer_rule(lines: &[String]) -> Option<usize> {
    lines.iter().rposition(|line| is_divider_line(line))
}

/// Agents whose questions exist only on their screen: no hook announces them, so the prompt
/// detectors in `detect_session_chat_terminal_state` are the only reading of them.
pub(crate) fn session_chat_questions_only_on_screen(agent: Option<&str>) -> bool {
    matches!(
        agent.map(str::trim),
        Some("cursor" | "cursor-agent" | "freebuff" | "empryo")
    )
}

/// Full detection for one session: resolve structured transcript metadata,
/// then let any current terminal statusline value win per option. `None` means
/// neither agent-owned source proved a value.
///
/// CDXC:AgentScreenDetection 2026-08-19: the same capture is classified
/// for terminal-state notices, so both readings ride one process spawn.
/// Resolves the canonical ACP agent family (`"claude"`, `"codex"`, `"antigravity"`, ...) for a
/// session row even when its `agentId` is a custom account wrapper such as `custom-claude-70-...`.
pub(super) fn acp_family_for_session(agent_id: Option<&str>, session: Option<&Value>) -> String {
    if let Some(explicit) = session
        .and_then(|s| s.pointer("/runtimeSettings/acpFamily"))
        .and_then(Value::as_str)
        .and_then(crate::acp::canonical_native_family)
    {
        return explicit.to_string();
    }
    let raw = session
        .and_then(|s| s.get("agentId"))
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .or_else(|| agent_id.filter(|s| !s.trim().is_empty()))
        .unwrap_or("antigravity");
    if let Some(family) = ghostex_gx_protocol::agent_presets::preset_agent_family(raw) {
        return family.to_string();
    }
    let lower = raw.trim().to_ascii_lowercase();
    if lower.contains("claude") {
        return "claude".to_string();
    }
    if lower.contains("codex") {
        return "codex".to_string();
    }
    if lower.contains("antigravity") || lower == "agy" {
        return "antigravity".to_string();
    }
    if lower.contains("opencode") {
        return "opencode".to_string();
    }
    if lower.contains("grok") {
        return "grok".to_string();
    }
    if lower.contains("hermes") {
        return "hermes".to_string();
    }
    if lower.contains("cursor") {
        return "cursor".to_string();
    }
    if lower == "omp" || lower == "oh-my-pi" || lower.contains("omp") {
        return "omp".to_string();
    }
    if lower == "pi" || lower == "pi-agent" {
        return "pi".to_string();
    }
    ghostex_gx_chat_core::menus::catalog::canonical_model_family(raw).to_string()
}

/// Reads the launched or pinned `(model, effort)` for an ACP session so a missing live effort (or
/// a booting/disconnected ACP channel) falls back to what the session was launched with.
pub(super) fn acp_session_launch_model_and_effort(
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
    session: Option<&Value>,
    family: &str,
) -> (Option<String>, Option<String>) {
    let option_agent = session_chat_option_agent(Some(family));
    let launch =
        read_session_chat_launch_selection(repository, project_id, session_id, option_agent);
    let mut model = launch
        .as_ref()
        .and_then(|sel| sel.model.as_ref())
        .map(|c| c.value.clone());
    let mut effort = launch
        .as_ref()
        .and_then(|sel| sel.effort.as_ref())
        .map(|c| c.value.clone());
    if let Some(pin) = session.and_then(|s| {
        s.pointer(&format!(
            "/runtimeSettings/{}",
            crate::agent_model_pins::SESSION_PIN_KEY
        ))
    }) {
        if model.is_none() {
            model = pin
                .get("model")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !ghostex_gx_chat_core::menus::catalog::is_placeholder_model_value(s))
                .map(str::to_string);
        }
        if effort.is_none() {
            effort = pin
                .get("effort")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| s.to_ascii_lowercase());
        }
    }
    (model, effort)
}

pub fn detect_session_chat_terminal_state(
    repository: &DomainRepository<'_>,
    hook_state_directory: &Path,
    project_id: &str,
    session_id: &str,
    agent_id: Option<&str>,
) -> SessionChatTerminalDetection {
    // An ACP-mode session reports its live model, effort, approval level, context usage, and
    // streaming activity directly through `ghostex acp-host` without terminal screen scraping
    // (CDXC:AgentProviders 2026-11-22 in acp/mod.rs).
    if let Some(acp_state) = crate::acp::channel::channel_state(project_id, session_id) {
        let session_row = repository
            .get_session(project_id, session_id)
            .ok()
            .flatten();
        let family_owned = acp_state
            .get("family")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| acp_family_for_session(agent_id, session_row.as_ref()));
        let family = family_owned.as_str();
        let (launch_model, launch_effort) = acp_session_launch_model_and_effort(
            repository,
            project_id,
            session_id,
            session_row.as_ref(),
            family,
        );
        let raw_model = acp_state
            .get("model")
            .and_then(Value::as_str)
            .filter(|s| !ghostex_gx_chat_core::menus::catalog::is_placeholder_model_value(s))
            .or(launch_model.as_deref());
        let raw_effort = acp_state
            .get("effort")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !ghostex_gx_chat_core::menus::catalog::is_placeholder_effort_value(s))
            .or_else(|| {
                launch_effort.as_deref().filter(|s| {
                    !ghostex_gx_chat_core::menus::catalog::is_placeholder_effort_value(s)
                })
            });
        let resolved_acp = crate::agent_model_catalog::resolve_acp_model(
            family,
            raw_model,
            raw_effort,
            acp_state
                .get("availableModels")
                .and_then(Value::as_array)
                .map(Vec::as_slice),
        );
        let model = resolved_acp
            .as_ref()
            .map(|(value, label, _)| SessionChatDetectedChoice {
                value: value.clone(),
                label: label.clone(),
                source: SessionChatOptionEvidence::Terminal,
            });
        let effort = resolved_acp
            .as_ref()
            .and_then(|(_, _, effort)| effort.as_deref())
            .or(raw_effort)
            .map(|value| SessionChatDetectedChoice {
                value: value.to_string(),
                label: crate::agent_model_catalog::effort_display_label(value),
                source: SessionChatOptionEvidence::Terminal,
            });
        let mode = acp_state
            .get("approvalLevel")
            .or_else(|| acp_state.get("mode"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(|value| match crate::acp::AcpApprovalLevel::parse(value) {
                Some(level) => SessionChatDetectedChoice {
                    value: level.as_str().to_string(),
                    label: level.label().to_string(),
                    source: SessionChatOptionEvidence::Terminal,
                },
                None => SessionChatDetectedChoice {
                    value: value.to_string(),
                    label: acp_state
                        .get("modeLabel")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .unwrap_or(value)
                        .to_string(),
                    source: SessionChatOptionEvidence::Terminal,
                },
            });
        let context_usage = acp_state.get("contextUsage").and_then(|u| {
            let obj = u.as_object()?;
            let usage = SessionChatContextUsage {
                used_percentage: obj
                    .get("usedPercentage")
                    .and_then(Value::as_u64)
                    .map(|v| v.min(100) as u32),
                used_tokens: obj.get("usedTokens").and_then(Value::as_u64),
                window_size: obj.get("windowSize").and_then(Value::as_u64),
            };
            (!usage.is_empty()).then_some(usage)
        });
        let mut activity = acp_state.get("liveActivity").and_then(|live| {
            let obj = live.as_object()?;
            let kind = obj.get("kind").and_then(Value::as_str)?;
            let detected_at = obj
                .get("detectedAt")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| {
                    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
                });
            match kind {
                "stream" => {
                    let text = obj.get("text").and_then(Value::as_str)?.trim();
                    if text.is_empty() {
                        return None;
                    }
                    let first_para = text
                        .split("\n\n")
                        .next()
                        .unwrap_or(text)
                        .trim()
                        .chars()
                        .take(240)
                        .collect::<String>();
                    Some(crate::session_chat_terminal_activity::SessionChatTerminalActivity {
                        kind: crate::session_chat_terminal_activity::SESSION_CHAT_ACTIVITY_AGENT_STREAM,
                        label: first_para,
                        percent: None,
                        elapsed_seconds: None,
                        detected_at,
                        tokens: None,
                        detail: None,
                        text: Some(text.to_string()),
                        stream: None,
                        background: None,
                    })
                }
                "tool" => {
                    let label = obj.get("label").and_then(Value::as_str)?.trim();
                    if label.is_empty() {
                        return None;
                    }
                    let detail = obj
                        .get("detail")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string);
                    Some(crate::session_chat_terminal_activity::SessionChatTerminalActivity {
                        kind: crate::session_chat_terminal_activity::SESSION_CHAT_ACTIVITY_CLAUDE_TOOL,
                        label: label.to_string(),
                        percent: None,
                        elapsed_seconds: None,
                        detected_at,
                        tokens: None,
                        detail,
                        text: None,
                        stream: None,
                        background: None,
                    })
                }
                "thinking" => {
                    let text = obj.get("text").and_then(Value::as_str)?.trim();
                    if text.is_empty() {
                        return None;
                    }
                    let last_line = text
                        .lines()
                        .rev()
                        .map(str::trim)
                        .find(|l| !l.is_empty())
                        .unwrap_or(text)
                        .chars()
                        .take(200)
                        .collect::<String>();
                    Some(crate::session_chat_terminal_activity::SessionChatTerminalActivity {
                        kind: crate::session_chat_terminal_activity::SESSION_CHAT_ACTIVITY_CURSOR_THINKING,
                        label: last_line,
                        percent: None,
                        elapsed_seconds: None,
                        detected_at,
                        tokens: None,
                        detail: None,
                        text: None,
                        stream: None,
                        background: None,
                    })
                }
                "compacting" => {
                    let label = obj
                        .get("label")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("Compacting conversation");
                    Some(crate::session_chat_terminal_activity::SessionChatTerminalActivity {
                        kind: crate::session_chat_terminal_activity::SESSION_CHAT_ACTIVITY_COMPACTING,
                        label: label.to_string(),
                        percent: None,
                        elapsed_seconds: None,
                        detected_at,
                        tokens: None,
                        detail: None,
                        text: None,
                        stream: None,
                        background: None,
                    })
                }
                _ => None,
            }
        });
        let hermes_sel = (family == "hermes")
            .then(|| {
                crate::session_chat_hermes_status::read_hermes_status_selection(
                    repository, project_id, session_id,
                )
            })
            .flatten();
        let (model_catalog, pi_status, transcript_context_usage) = if family == "hermes" {
            (
                crate::acp::hermes::build_native_model_catalog(
                    Some(&acp_state),
                    hermes_sel.as_ref(),
                ),
                None,
                None,
            )
        } else if matches!(family, "pi" | "omp") {
            let pi_agent = if family == "omp" {
                crate::session_chat_pi_models::PiFamilyAgent::Omp
            } else {
                crate::session_chat_pi_models::PiFamilyAgent::Pi
            };
            let opt_agent = if family == "omp" {
                SessionChatOptionAgent::Omp
            } else {
                SessionChatOptionAgent::Pi
            };
            let pi_sel = crate::session_chat_pi_models::read_pi_family_selection(
                repository, project_id, session_id, opt_agent,
            );
            let catalog = pi_sel
                .as_ref()
                .and_then(|s| s.model_catalog.clone())
                .or_else(|| crate::session_chat_pi_models::pi_family_model_catalog(pi_agent));
            let status = pi_sel.as_ref().and_then(|s| s.pi_status.clone());
            let ctx = pi_sel.and_then(|s| s.context_usage);
            (catalog, status, ctx)
        } else if family == "grok" {
            (
                acp_state
                    .get("availableModels")
                    .and_then(Value::as_array)
                    .and_then(|models| {
                        crate::acp::driver_grok::grok_catalog_with_context_windows(models)
                    }),
                None,
                None,
            )
        } else {
            (
                acp_state
                    .get("modelCatalog")
                    .filter(|v| v.is_object())
                    .cloned(),
                None,
                None,
            )
        };
        // The limits the agent reported during its turns (accounts/live_usage.rs), where a
        // Terminal chat's statusline puts them.
        let (claude_status, codex_status) =
            match crate::accounts::live_usage::session_status(project_id, session_id) {
                Some((reported, status)) if reported == "claude" && family == "claude" => {
                    (Some(status), None)
                }
                Some((reported, status)) if reported == "codex" && family == "codex" => {
                    (None, Some(status))
                }
                _ => (None, None),
            };
        // Fast mode and Plan mode as the Native Codex host holds them (it sends both with every
        // turn); a host from before it reported them leaves both unknown.
        let codex_flag = |key: &str| {
            (family == "codex")
                .then(|| acp_state.get(key).and_then(Value::as_bool))
                .flatten()
        };
        let selection = SessionChatDetectedSelection {
            model,
            effort,
            mode,
            fast: codex_flag("fastMode"),
            plan: codex_flag("planMode"),
            context_usage: context_usage.or(transcript_context_usage),
            claude_status,
            codex_status,
            hermes_status: hermes_sel.and_then(|sel| sel.hermes_status),
            pi_status,
            model_catalog,
            prompt_suggestion: (family == "claude")
                .then(|| acp_state.get("promptSuggestion").and_then(Value::as_str))
                .flatten()
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(str::to_string)
                // A Claude started while Suggested prompts was on still sends guesses: none show
                // once it is off (claude_prompt_suggestions.rs).
                .filter(|_| {
                    crate::agents::claude_prompt_suggestions::enabled()
                        && !session_row.as_ref().is_some_and(|session| {
                            crate::coordinators::is_worker_session(repository.db, session)
                        })
                }),
            ..SessionChatDetectedSelection::default()
        };
        let options = Some(SessionChatDetectedOptions::new(selection));
        let options = with_checkout_status(repository, project_id, session_id, agent_id, options);
        let mut notice = acp_terminal_notice(Some(&acp_state), session_row.as_ref());
        if let Some(notice) = notice.as_mut() {
            crate::session_chat_account_sign_in::enrich_notice(
                repository, project_id, session_id, notice,
            );
            crate::accounts::refused_request::enrich_notice(
                repository, project_id, session_id, notice,
            );
        }
        /*
        CDXC:SessionStatus 2026-11-28 WHY:
        GitHub #791: Native Claude and Codex chats never read their sub-agent roster here. This
        branch answered "observed, no fleet" for them, which also kept the daemon's fleet pass from
        filling the gap while a chat was open (it skips a session observed within the cache TTL),
        so a running Claude background agent left `agentFleet` null on every read and Codex's
        roster came and went. Their roster lives in the agent's own transcripts and spawn graph,
        the same as in a terminal, so they read it the way OMP does; with no screen, Claude keeps
        only working children (no footer row to keep an idle one). Hermes keeps its delegate_task
        children in its own `state.db` under the Native session's id, read the same way, so a Native
        Hermes chat shows the Subagents pill a Terminal one does. Antigravity links each child it
        starts to the lead in plain files beside the lead's step log
        (session_chat_antigravity_fleet.rs), read the same way.
        */
        let reads_transcript_fleet = matches!(
            family,
            "omp" | "claude" | "codex" | "hermes" | "antigravity"
        );
        let (fleet, fleet_observed) = if reads_transcript_fleet {
            match session_row.as_ref().and_then(|session| {
                crate::session_chat_fleet_status::read_fleet(session, None).ok()
            }) {
                Some(fleet) => (fleet, true),
                None => (None, false),
            }
        } else {
            (None, true)
        };
        let child_exited = acp_state.get("childExited").and_then(Value::as_bool) == Some(true);
        let has_fatal_error = acp_state
            .get("fatalError")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.trim().is_empty());
        let is_working = acp_state.get("working").and_then(Value::as_bool) == Some(true);
        let has_pending_permission = acp_state
            .get("pendingPermission")
            .is_some_and(|v| !v.is_null());
        if activity.is_none() && !child_exited && !is_working {
            if let Some(session) = session_row
                .as_ref()
                .filter(|s| s.get("lifecycleState").and_then(Value::as_str) == Some("running"))
            {
                let mut tasks = match family {
                    "claude" | "openclaude" => {
                        let mut tasks =
                            crate::session_chat_claude_fleet::read_claude_background_tasks(
                                session,
                                u64::MAX,
                            )
                            .unwrap_or_default();
                        if let Some(home) = std::env::var_os("HOME")
                            .or_else(|| std::env::var_os("USERPROFILE"))
                            .map(std::path::PathBuf::from)
                        {
                            crate::session_details::enrich_claude_tasks_latest_activity(
                                &mut tasks, &home, project_id, session_id, session,
                            );
                        }
                        tasks
                    }
                    "codex" => crate::session_details::read_codex_running_background_tasks(session),
                    _ => Vec::new(),
                };
                if !tasks.is_empty() && !crate::session_details::agent_job_runs(session) {
                    tasks.clear();
                }
                if !tasks.is_empty() {
                    let count = tasks.len() as u64;
                    let (stoppable, stop_unsupported_reason) =
                        crate::session_details::stop_support_for_tasks(Some(family), &tasks, count);
                    let unit = if count == 1 { "shell" } else { "shells" };
                    activity = Some(
                        crate::session_chat_terminal_activity::SessionChatTerminalActivity {
                            kind: crate::session_chat_terminal_activity::SESSION_CHAT_ACTIVITY_SHELLS_RUNNING,
                            label: format!("Background · {count} {unit} still running"),
                            percent: None,
                            elapsed_seconds: None,
                            detected_at: chrono::Utc::now()
                                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
                            tokens: None,
                            detail: None,
                            text: None,
                            stream: None,
                            background: Some(
                                crate::session_chat_terminal_activity::SessionChatBackgroundWork {
                                    count,
                                    tasks: std::mem::take(&mut tasks),
                                    stoppable: Some(stoppable),
                                    stop_unsupported_reason,
                                },
                            ),
                        },
                    );
                }
            }
        }
        let mut detection = SessionChatTerminalDetection::default();
        detection.options = options;
        detection.activity = activity;
        detection.notice = notice;
        if let Some(tasks_arr) = acp_state.pointer("/tasks/tasks").and_then(Value::as_array) {
            let tasks: Vec<crate::session_chat_agent_tasks::SessionChatAgentTask> = tasks_arr
                .iter()
                .filter_map(|t| {
                    Some(crate::session_chat_agent_tasks::SessionChatAgentTask {
                        id: t.get("id").and_then(Value::as_str)?.to_string(),
                        subject: t.get("subject").and_then(Value::as_str)?.to_string(),
                        active_form: t
                            .get("activeForm")
                            .and_then(Value::as_str)
                            .map(str::to_string),
                        status: t
                            .get("status")
                            .and_then(Value::as_str)
                            .unwrap_or("pending")
                            .to_string(),
                        blocked_by: t
                            .get("blockedBy")
                            .and_then(Value::as_array)
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(Value::as_str)
                                    .map(str::to_string)
                                    .collect()
                            })
                            .unwrap_or_default(),
                    })
                })
                .collect();
            if !tasks.is_empty() {
                detection.tasks =
                    Some(crate::session_chat_agent_tasks::SessionChatAgentTasks { tasks });
            }
        }
        if family == "opencode" {
            detection.fleet_observed = true;
            if let Some(agents_arr) = acp_state.pointer("/fleet/agents").and_then(Value::as_array) {
                let agents: Vec<crate::session_chat_agent_fleet::SessionChatSubAgent> = agents_arr
                    .iter()
                    .filter_map(|a| {
                        let status = a.get("status").and_then(Value::as_str).unwrap_or("idle");
                        let working = status == "working";
                        Some(crate::session_chat_agent_fleet::SessionChatSubAgent {
                            id: a.get("id").and_then(Value::as_str).map(str::to_string),
                            started_at: a.get("startedAt").and_then(Value::as_i64).unwrap_or(0),
                            working,
                            done: !working && a.get("done").and_then(Value::as_bool) == Some(true),
                            name: a
                                .get("name")
                                .and_then(Value::as_str)
                                .unwrap_or("OpenCode agent")
                                .to_string(),
                            model: a.get("model").and_then(Value::as_str).map(str::to_string),
                            effort: a.get("effort").and_then(Value::as_str).map(str::to_string),
                            task: a.get("task").and_then(Value::as_str).map(str::to_string),
                            elapsed_seconds: a.get("elapsedSeconds").and_then(Value::as_u64),
                            tokens: a.get("tokens").and_then(Value::as_str).map(str::to_string),
                            nested: a.get("nested").and_then(Value::as_u64).map(|n| n as u32),
                        })
                    })
                    .collect();
                if !agents.is_empty() {
                    detection.fleet = Some(
                        crate::session_chat_agent_fleet::SessionChatAgentFleet::new(agents),
                    );
                }
            }
        } else if let Some(fleet_val) = acp_state.get("agentFleet").filter(|v| v.is_object()) {
            let agents: Vec<crate::session_chat_agent_fleet::SessionChatSubAgent> = fleet_val
                .get("agents")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|item| {
                            let name = item.get("name").and_then(Value::as_str)?.to_string();
                            let working =
                                item.get("status").and_then(Value::as_str) == Some("working");
                            Some(crate::session_chat_agent_fleet::SessionChatSubAgent {
                                id: item.get("id").and_then(Value::as_str).map(str::to_string),
                                started_at: item
                                    .get("startedAt")
                                    .and_then(Value::as_i64)
                                    .unwrap_or(0),
                                working,
                                done: item
                                    .get("done")
                                    .and_then(Value::as_bool)
                                    .unwrap_or(!working),
                                name,
                                model: item
                                    .get("model")
                                    .and_then(Value::as_str)
                                    .map(str::to_string),
                                effort: item
                                    .get("effort")
                                    .and_then(Value::as_str)
                                    .map(str::to_string),
                                task: item.get("task").and_then(Value::as_str).map(str::to_string),
                                elapsed_seconds: item.get("elapsedSeconds").and_then(Value::as_u64),
                                tokens: item
                                    .get("tokens")
                                    .and_then(Value::as_str)
                                    .map(str::to_string),
                                nested: item
                                    .get("nested")
                                    .and_then(Value::as_u64)
                                    .map(|n| n as u32),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            if !agents.is_empty() {
                let mut fleet = crate::session_chat_agent_fleet::SessionChatAgentFleet::new(agents);
                if let Some(detected_at) = fleet_val
                    .get("detectedAt")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                {
                    fleet.detected_at = detected_at.to_string();
                }
                detection.fleet = Some(fleet);
                detection.fleet_observed = true;
            }
        } else if reads_transcript_fleet {
            detection.fleet = fleet;
            detection.fleet_observed = fleet_observed;
        }
        // Antigravity's helpers are drawn as cards in the chat, which ride the workflow cards'
        // side state (session_chat_antigravity_fleet.rs `read_antigravity_helper_cards`).
        if family == "antigravity" {
            detection.workflows = session_row
                .as_ref()
                .and_then(crate::session_chat_antigravity_fleet::read_antigravity_helper_cards);
        }
        detection.composer.state =
            if child_exited || has_fatal_error || is_working || has_pending_permission {
                crate::session_chat_composer::SessionChatComposerState::NotReady
            } else {
                crate::session_chat_composer::SessionChatComposerState::Ready
            };
        detection.captured = true;
        detection.attempted = true;
        return detection;
    }
    // While an ACP session is booting or reconnecting its channel, never fall through to CLI TUI
    // screen scraping; report its persisted approval level, launched/pinned model, and effort.
    if let Some(session) = repository
        .get_session(project_id, session_id)
        .ok()
        .flatten()
    {
        if crate::acp::session_is_acp(&session) {
            let stored_level = crate::acp::approval::stored_session_approval_level(&session);
            let family = acp_family_for_session(agent_id, Some(&session));
            let (launch_model, launch_effort) = acp_session_launch_model_and_effort(
                repository,
                project_id,
                session_id,
                Some(&session),
                &family,
            );
            let resolved_acp = crate::agent_model_catalog::resolve_acp_model(
                &family,
                launch_model.as_deref(),
                launch_effort.as_deref(),
                None,
            );
            let model = resolved_acp
                .as_ref()
                .map(|(value, label, _)| SessionChatDetectedChoice {
                    value: value.clone(),
                    label: label.clone(),
                    source: SessionChatOptionEvidence::Launch,
                });
            let effort = resolved_acp
                .as_ref()
                .and_then(|(_, _, effort)| effort.as_deref())
                .or(launch_effort.as_deref())
                .filter(|s| !ghostex_gx_chat_core::menus::catalog::is_placeholder_effort_value(s))
                .map(|value| SessionChatDetectedChoice {
                    value: value.to_string(),
                    label: crate::agent_model_catalog::effort_display_label(value),
                    source: SessionChatOptionEvidence::Launch,
                });
            let hermes_sel = (family == "hermes")
                .then(|| {
                    crate::session_chat_hermes_status::read_hermes_status_selection(
                        repository, project_id, session_id,
                    )
                })
                .flatten();
            let model_catalog = match family.as_str() {
                "hermes" => {
                    crate::acp::hermes::build_native_model_catalog(None, hermes_sel.as_ref())
                }
                "pi" => crate::session_chat_pi_models::pi_family_model_catalog(
                    crate::session_chat_pi_models::PiFamilyAgent::Pi,
                ),
                "omp" => crate::session_chat_pi_models::pi_family_model_catalog(
                    crate::session_chat_pi_models::PiFamilyAgent::Omp,
                ),
                _ => None,
            };
            // The host reports the chat's size itself once its channel is up (acp/driver_claude/).
            let context_usage = (family == "claude")
                .then(|| {
                    let runtime = |key: &str| session["runtimeSettings"][key].as_str();
                    super::selection_sources::claude_last_context_usage(
                        runtime("agentSessionId"),
                        runtime("agentSessionPath"),
                        launch_model.as_deref(),
                        None,
                    )
                })
                .flatten();
            let selection = SessionChatDetectedSelection {
                context_usage,
                model,
                effort,
                mode: stored_level.map(|level| SessionChatDetectedChoice {
                    value: level.as_str().to_string(),
                    label: level.label().to_string(),
                    source: SessionChatOptionEvidence::Launch,
                }),
                hermes_status: hermes_sel.and_then(|sel| sel.hermes_status),
                model_catalog,
                ..SessionChatDetectedSelection::default()
            };
            let options = Some(SessionChatDetectedOptions::new(selection));
            let options =
                with_checkout_status(repository, project_id, session_id, agent_id, options);
            let mut detection = SessionChatTerminalDetection::default();
            detection.options = options;
            let mut startup_failed = false;
            let message_waits = || {
                crate::session_chat_start_failure::message_waits(repository, project_id, session_id)
            };
            let mut notice =
                if let Some(err) = crate::acp::startup_error::get(project_id, session_id) {
                    startup_failed = true;
                    Some(crate::acp::startup_error::startup_error_notice(
                        &err,
                        message_waits(),
                    ))
                } else {
                    acp_terminal_notice(None, Some(&session)).or_else(|| {
                        // CDXC:AgentProviders 2026-12-04 WHY: GitHub #1145: this read
                        // `zmxSessionName`, which no session row has (the field is `zmxName`), so
                        // a Native host that never ran left the chat at "starting" for good.
                        let zmx_name = crate::zmx::provider_zmx_session_name(&session).ok()?;
                        if crate::acp::host_process_running(&zmx_name) {
                            return None;
                        }
                        let on_screen = crate::zmx::read_zmx_session_history_capture(
                            repository, project_id, session_id,
                        )
                        .ok()
                        .and_then(|capture| {
                            crate::session_chat_start_failure::detect_agent_start_failure(
                                repository,
                                project_id,
                                session_id,
                                &capture.text,
                            )
                        });
                        let found = on_screen.or_else(|| {
                            crate::acp::startup_error::never_started(project_id, session_id).map(
                                |err| {
                                    crate::acp::startup_error::startup_error_notice(
                                        &err,
                                        message_waits(),
                                    )
                                },
                            )
                        })?;
                        startup_failed = true;
                        Some(found)
                    })
                };
            crate::accounts::removed_account::sync_session_if_bound(repository, None, &session);
            if let Some(notice) = notice.as_mut() {
                crate::session_chat_account_sign_in::enrich_notice(
                    repository, project_id, session_id, notice,
                );
                crate::accounts::refused_request::enrich_notice(
                    repository, project_id, session_id, notice,
                );
            }
            detection.notice = notice;
            if family == "antigravity" {
                detection.workflows =
                    crate::session_chat_antigravity_fleet::read_antigravity_helper_cards(&session);
            }
            if startup_failed {
                detection.captured = true;
                detection.composer.state =
                    crate::session_chat_composer::SessionChatComposerState::NotReady;
            }
            detection.attempted = true;
            return detection;
        }
    }
    // DeepSeek Harness reports its model and effort through Ghostex's dsh-tui plugin, in the Pi
    // channel's state shape (CDXC:DshChatChannel 2026-11-05 in dsh_chat_plugin.rs).
    if agent_id == Some("dsh") {
        if let Some(state) = crate::dsh_chat_channel::channel_state(project_id, session_id) {
            return detect_from_pi_channel(
                repository,
                hook_state_directory,
                project_id,
                session_id,
                agent_id,
                &state,
            );
        }
    }
    if agent_id == Some("opencode") {
        return repository
            .get_session(project_id, session_id)
            .ok()
            .flatten()
            .as_ref()
            .map(crate::session_chat_opencode::detect)
            .unwrap_or_default();
    }
    // Pi and OMP report their model and thinking level through the chat channel, so their pills
    // need no footer reading (CDXC:PiChatChannel 2026-11-05 in pi_chat_channel.rs). A dialog they
    // have open still takes the screen path below for its notice.
    if matches!(agent_id, Some("pi" | "omp")) {
        if let Some(state) = crate::pi_chat_actions::channel_state(project_id, session_id) {
            return detect_from_pi_channel(
                repository,
                hook_state_directory,
                project_id,
                session_id,
                agent_id,
                &state,
            );
        }
    }
    /*
    CDXC:SessionChat 2026-08-26:
    Two independent reasons to spend a capture on this session now. The
    statusline grammar covers three agents; the composer signature table covers
    more, so an agent with only the latter (cursor, copilot, opencode, omp)
    reaches the funnel through this second door and gets every reading the
    capture can support — which for it is composer readiness alone, since the
    notice, activity and fleet classifiers are all keyed on the option agent.
    */
    let agent = session_chat_option_agent(agent_id);
    if agent.is_none()
        && !crate::session_chat_composer::has_session_chat_composer_signature(agent_id)
    {
        return SessionChatTerminalDetection::default();
    }
    let (transcript, statusline, claude_session_id, claude_session_path) =
        read_session_chat_stored_selections(
            repository,
            hook_state_directory,
            project_id,
            session_id,
            agent,
        );
    // CDXC:SessionChat 2026-09-03: disk, not screen, so it is read
    // whether or not the capture below succeeds.
    let tasks = crate::session_chat_agent_tasks::read_session_chat_agent_tasks(
        claude_session_id.as_deref(),
        claude_session_path.as_deref(),
    );
    let workflows = crate::session_chat_claude_workflow_cards::read_session_chat_workflows(
        claude_session_path.as_deref(),
    );
    // A Terminal-based Antigravity chat's helpers get the same cards as a Native one's
    // (session_chat_antigravity_fleet.rs `read_antigravity_helper_cards`).
    let workflows = workflows.or_else(|| {
        (agent == Some(SessionChatOptionAgent::Antigravity))
            .then(|| {
                repository
                    .get_session(project_id, session_id)
                    .ok()
                    .flatten()
            })
            .flatten()
            .as_ref()
            .and_then(crate::session_chat_antigravity_fleet::read_antigravity_helper_cards)
    });
    let mut diff_panel_screen = None;
    // CDXC:AgentScreenDetection 2026-09-26 WHY:
    // Claude paints headings and bold-only title lines in bold and drops their Markdown, so only the VT capture can tell a title from a one-line paragraph. Claude is read as VT once and every detector below gets the plain text it always had; the streamed message alone also reads the styling.
    let mut styled_screen = None;
    let capture = if agent == Some(SessionChatOptionAgent::Claude) {
        crate::zmx::read_zmx_session_history_capture_vt(repository, project_id, session_id).map(
            |mut capture| {
                let plain = crate::session_chat_screen_styles::plain_screen_text(&capture.text);
                styled_screen = Some(std::mem::replace(&mut capture.text, plain));
                capture
            },
        )
    } else {
        crate::zmx::read_zmx_session_history_capture(repository, project_id, session_id)
    }
    .ok()
    .map(|mut capture| {
        if !capture.truncated {
            crate::session_chat_app_command::refresh_local_command_output(
                project_id,
                session_id,
                &capture.text,
            );
        }
        // CDXC:SessionChatTerminalActivity 2026-09-06 WHY:
        // The close helper rechecks the diff header, so passing the stripped conversation made auto-close reject the pane we had just detected.
        if agent == Some(SessionChatOptionAgent::Claude)
            && !capture.truncated
            && crate::session_chat_diff_panel::claude_diff_panel_on_screen(&capture.text)
        {
            diff_panel_screen = Some(capture.text.clone());
        }
        // One cut for every detector below (see session_chat_screen_pane.rs).
        // CDXC:AgentScreenDetection 2026-09-05 WHY:
        // Agent dialogs align descriptions and setting values in columns; the diff-pane heuristic mistook those columns for a side pane and deleted them.
        if agent == Some(SessionChatOptionAgent::Claude)
            && crate::session_chat_claude_dialog::detect_claude_dialog(&capture.text).is_none()
        {
            capture.text = crate::session_chat_screen_pane::strip_side_pane(&capture.text);
        }
        capture
    });
    // A capped capture lost its tail, so the live screen is not in it.
    let screen = capture.as_ref().filter(|capture| !capture.truncated);
    let terminal = agent
        .zip(screen)
        .and_then(|(agent, capture)| detect_session_chat_selection(agent, &capture.text));
    if let Some(capture) = screen {
        if agent == Some(SessionChatOptionAgent::Codex) {
            crate::session_chat_codex_pager::close_codex_transcript_pager_if_unwatched(
                repository,
                project_id,
                session_id,
                &capture.text,
            );
        }
    }
    let mut notice = screen.and_then(|capture| {
        crate::session_chat_notice::classify_session_chat_terminal_notice(agent_id, &capture.text)
    });
    if notice.is_none() {
        notice = screen.and_then(|capture| {
            crate::session_chat_start_failure::detect_agent_start_failure(
                repository,
                project_id,
                session_id,
                &capture.text,
            )
        });
    }
    // A Pi or OMP that runs but never reported its conversation (CDXC:SessionChat 2026-11-07 FIX).
    if notice.is_none()
        && matches!(
            agent,
            Some(SessionChatOptionAgent::Pi) | Some(SessionChatOptionAgent::Omp)
        )
    {
        notice =
            crate::session_chat_conversation_unreported::detect(repository, project_id, session_id);
    }
    // A Codex too old to show its approvals without hooks asks to be updated
    // (CDXC:AgentHooks 2026-11-12 in hookless_activity/hook_free_fallback.rs).
    if notice.is_none() && agent == Some(SessionChatOptionAgent::Codex) {
        notice = crate::hookless_activity::codex_update_notice(project_id, session_id);
    }
    // A session its watcher can't follow asks before its agent's hook goes back, and one that went
    // back to it says so once (hook_free_fallback.rs).
    if notice.is_none() {
        notice = crate::hookless_activity::fallback_notice(project_id, session_id);
    }
    if notice.is_none() && agent == Some(SessionChatOptionAgent::Empryo) {
        notice = screen
            .zip(
                repository
                    .get_session(project_id, session_id)
                    .ok()
                    .flatten(),
            )
            .and_then(|(capture, session)| {
                crate::session_chat_empryo_blocking::empryo_rate_limit_notice_for_session(
                    repository,
                    &session,
                    &capture.text,
                )
            });
    }
    // A Hermes approval the gateway waits on gets its choices as buttons (hermes_gateway.rs).
    if agent == Some(SessionChatOptionAgent::Hermes) {
        crate::hermes_gateway::enrich_notice(repository, project_id, session_id, &mut notice);
    }
    if matches!(
        agent,
        Some(SessionChatOptionAgent::Claude | SessionChatOptionAgent::Codex)
    ) {
        crate::accounts::removed_account::sync_session_from_db(repository, project_id, session_id);
    }
    if let Some(notice) = notice.as_mut() {
        crate::session_chat_codex_lock::enrich_notice(repository, project_id, session_id, notice);
        crate::session_chat_account_sign_in::enrich_notice(
            repository, project_id, session_id, notice,
        );
        crate::accounts::refused_request::enrich_notice(repository, project_id, session_id, notice);
    }
    if let (Some(notice), Some(styled)) = (notice.as_mut(), styled_screen.as_deref()) {
        crate::session_chat_claude_panel::enrich_claude_panel_notice(
            repository, project_id, session_id, notice, styled,
        );
    }
    if let (Some(notice), Some(capture)) = (notice.as_mut(), screen) {
        crate::session_chat_claude_plan::enrich_claude_plan_notice(
            notice,
            &capture.text,
            claude_session_path.as_deref(),
        );
    }
    if let Some(notice) = notice.as_mut().filter(|notice| {
        notice.kind == crate::session_chat_notice::SESSION_CHAT_NOTICE_TRUST_PROMPT
    }) {
        let remembered = crate::session_chat_trust_memory::session_folders_remembered(
            repository, project_id, session_id,
        );
        let answerable = remembered
            && screen.is_some_and(|capture| {
                crate::session_chat_trust_memory::workspace_trust_accept_steps(
                    agent_id,
                    &capture.text,
                )
                .is_some()
            });
        if let Some((agent_name, folder)) = crate::session_chat_trust_memory::trust_card_place(
            repository, project_id, session_id, agent_id,
        ) {
            crate::session_chat_trust_memory::word_trust_notice(notice, &agent_name, &folder);
        }
        crate::session_chat_trust_memory::decorate_trust_notice(
            notice, remembered, answerable, project_id, session_id,
        );
    }
    let launch = read_session_chat_launch_selection(repository, project_id, session_id, agent);
    // Only a whole capture says the screen shows no permission line.
    let terminal = if agent == Some(SessionChatOptionAgent::Codex) && screen.is_some() {
        with_remembered_codex_permissions(project_id, session_id, terminal, transcript.as_ref())
    } else {
        terminal
    };
    let options = merge_session_chat_option_selections(launch, transcript, statusline, terminal)
        .map(|mut selection| {
            crate::session_chat_hermes_status::restore_hermes_model_id(&mut selection);
            if screen.is_some_and(|capture| codex_title_rules_out_full_access(&capture.text))
                && selection
                    .permissions
                    .as_ref()
                    .is_some_and(|choice| choice.value == "full-access")
            {
                selection.permissions = None;
            }
            selection
        })
        .map(SessionChatDetectedOptions::new);
    // A usage limit an account switch is hiding must not veto the composer either: after the switch the resumed CLI repaints the previous login's limit, and the continuation dot and the user's sends have to reach the new login.
    let composer = match screen {
        Some(capture) => crate::session_chat_composer::detect_session_chat_composer_readiness(
            agent_id,
            &capture.text,
            notice.as_ref().filter(|notice| {
                !crate::session_chat_notice::account_usage_notice_suppressed(
                    project_id, session_id, notice,
                )
            }),
        ),
        None => crate::session_chat_composer::SessionChatComposerReadiness::default(),
    };
    if let Some(screen_text) = diff_panel_screen.as_deref() {
        crate::session_chat_diff_panel::hide_claude_diff_panel_if_unwatched(
            repository,
            project_id,
            session_id,
            screen_text,
            composer.state == crate::session_chat_composer::SessionChatComposerState::Ready,
        );
    }
    let activity = screen
        .and_then(|capture| {
            crate::session_chat_terminal_activity::detect_session_chat_terminal_activity_styled(
                agent_id,
                &capture.text,
                styled_screen.as_deref(),
            )
        })
        .filter(|activity| {
            // Cursor leaves old working rows in scrollback, but its composer
            // also stays available during summarizing. The compaction detector
            // requires the live stop hint before bypassing this idle gate.
            agent != Some(SessionChatOptionAgent::Cursor)
                || composer.state != crate::session_chat_composer::SessionChatComposerState::Ready
                || crate::session_chat_terminal_activity::is_session_chat_compacting_activity(Some(
                    activity,
                ))
        });
    let mut activity = activity;
    // Claude Code counts background shells only in its mode line now (CDXC:SessionStatus
    // 2026-11-06 on `claude_footer_background_activity`).
    if agent == Some(SessionChatOptionAgent::Claude) {
        if let Some(capture) = screen {
            let working = repository
                .get_session(project_id, session_id)
                .ok()
                .flatten()
                .is_some_and(|session| {
                    crate::presentation::presentation_activity(
                        &session,
                        &crate::presentation::now_iso(),
                    ) == "working"
                });
            activity = crate::session_chat_terminal_activity::with_claude_footer_background_work(
                activity,
                &capture.text,
                working,
            );
        }
    }
    // Disk, not screen: the footer says how many background tasks run, the transcript says which.
    if let Some(work) = activity
        .as_mut()
        .and_then(|activity| activity.background.as_mut())
        .filter(|_| agent == Some(SessionChatOptionAgent::Claude))
    {
        if let Some(session) = repository
            .get_session(project_id, session_id)
            .ok()
            .flatten()
        {
            work.tasks = crate::session_chat_claude_fleet::read_claude_background_tasks(
                &session, work.count,
            )
            .unwrap_or_default();
            if let Some(home) = std::env::var_os("HOME")
                .or_else(|| std::env::var_os("USERPROFILE"))
                .map(std::path::PathBuf::from)
            {
                crate::session_details::enrich_claude_tasks_latest_activity(
                    &mut work.tasks,
                    &home,
                    project_id,
                    session_id,
                    &session,
                );
            }
        }
        let (stoppable, stop_unsupported_reason) =
            crate::session_details::stop_support_for_tasks(Some("claude"), &work.tasks, work.count);
        work.stoppable = Some(stoppable);
        work.stop_unsupported_reason = stop_unsupported_reason;
    }
    if activity.is_none() && agent == Some(SessionChatOptionAgent::Codex) {
        if let Some(session) = repository
            .get_session(project_id, session_id)
            .ok()
            .flatten()
            .filter(|s| {
                s.get("lifecycleState").and_then(Value::as_str) == Some("running")
                    && crate::presentation::presentation_activity(
                        s,
                        &crate::presentation::now_iso(),
                    ) != "working"
            })
        {
            let mut tasks = crate::session_details::read_codex_running_background_tasks(&session);
            if !tasks.is_empty() && !crate::session_details::agent_job_runs(&session) {
                tasks.clear();
            }
            if !tasks.is_empty() {
                let count = tasks.len() as u64;
                let (stoppable, stop_unsupported_reason) =
                    crate::session_details::stop_support_for_tasks(Some("codex"), &tasks, count);
                let unit = if count == 1 { "shell" } else { "shells" };
                activity = Some(
                    crate::session_chat_terminal_activity::SessionChatTerminalActivity {
                        kind: crate::session_chat_terminal_activity::SESSION_CHAT_ACTIVITY_SHELLS_RUNNING,
                        label: format!("Background · {count} {unit} still running"),
                        percent: None,
                        elapsed_seconds: None,
                        detected_at: chrono::Utc::now()
                            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
                        tokens: None,
                        detail: None,
                        text: None,
                        stream: None,
                        background: Some(
                            crate::session_chat_terminal_activity::SessionChatBackgroundWork {
                                count,
                                tasks,
                                stoppable: Some(stoppable),
                                stop_unsupported_reason,
                            },
                        ),
                    },
                );
            }
        }
    }
    let (fleet, fleet_observed) = if crate::session_chat_fleet_status::has_fleet_reader(agent) {
        match repository
            .get_session(project_id, session_id)
            .ok()
            .flatten()
            .and_then(|session| {
                crate::session_chat_fleet_status::read_fleet(
                    &session,
                    screen.map(|capture| capture.text.as_str()),
                )
                .ok()
            }) {
            Some(fleet) => (fleet, true),
            None => (None, false),
        }
    } else {
        (None, true)
    };
    let prompt = screen.and_then(|capture| {
        crate::session_chat::detect_cursor_question_prompt(agent_id, &capture.text)
            .or_else(|| {
                crate::session_chat_freebuff_question::detect_freebuff_question_prompt(
                    agent_id,
                    &capture.text,
                )
            })
            .or_else(|| {
                crate::session_chat_empryo_question::detect_empryo_question_prompt(
                    agent_id,
                    &capture.text,
                )
            })
    });
    /*
    CDXC:AgentScreenDetection (settled 2026-08-30): probed only counts once
    the answer is settled. A capture that failed IS settled — a sleeping or
    stopped session has nothing to read, and that stays true until it runs. A
    capture that succeeded settles only when some classifier recognized the
    agent on it; a blank screen behind a CLI that is still booting is "not read
    yet", so the model pill keeps its loading skeleton instead of flashing a
    bare "Model" label until the statusline draws.
    */
    // An agent that left without a notice saying so: the chat stops waiting on it, silently.
    // A capture that failed or was cut reads nothing new: a confirmed absence stands through it.
    let agent_gone = match screen {
        Some(capture) => crate::session_chat_start_failure::agent_left_conversation(
            repository,
            project_id,
            session_id,
            &capture.text,
        ),
        None => crate::session_chat_start_failure::agent_gone_confirmed(project_id, session_id),
    };
    // A crash that printed its words reads as an exit notice of its own, which is hidden once the
    // same words were answered before: the card of a spent restart takes its place.
    if agent_gone && notice.as_ref().is_none_or(|notice| notice.plain_exit()) {
        if let Some(again) = crate::session_chat_start_failure::agent_exited_again(
            repository,
            project_id,
            session_id,
            screen.map(|capture| capture.text.as_str()),
        ) {
            notice = Some(again);
        }
    }
    let attempted = capture.is_none()
        || options.is_some()
        || notice.is_some()
        || activity.is_some()
        || fleet.is_some()
        || prompt.is_some()
        || composer.state == crate::session_chat_composer::SessionChatComposerState::Ready;
    // Added after `attempted`: the checkout is known before the agent draws anything.
    let options = with_checkout_status(repository, project_id, session_id, agent_id, options);
    SessionChatTerminalDetection {
        options,
        prompt,
        composer,
        notice,
        activity,
        fleet,
        fleet_observed,
        tasks,
        workflows,
        captured: screen.is_some(),
        attempted,
        agent_gone,
    }
}

/// The detection for a Pi or OMP whose chat channel answered: the transcript and launch readings
/// as usual, with the model and thinking level Pi reports in place of its footer, and an input box
/// that is open whenever the channel is (it takes messages while Pi works, too).
fn detect_from_pi_channel(
    repository: &DomainRepository<'_>,
    hook_state_directory: &Path,
    project_id: &str,
    session_id: &str,
    agent_id: Option<&str>,
    state: &Value,
) -> SessionChatTerminalDetection {
    let agent = session_chat_option_agent(agent_id);
    let (transcript, statusline, _, _) = read_session_chat_stored_selections(
        repository,
        hook_state_directory,
        project_id,
        session_id,
        agent,
    );
    let model = &state["model"];
    let reported = model["id"].as_str().filter(|id| !id.is_empty()).map(|id| {
        let value = match model["provider"].as_str().filter(|p| !p.is_empty()) {
            Some(provider) => format!("{provider}/{id}"),
            None => id.to_string(),
        };
        let label = model["name"]
            .as_str()
            .filter(|name| !name.is_empty())
            .unwrap_or(id);
        SessionChatDetectedSelection {
            model: Some(SessionChatDetectedChoice {
                value,
                label: label.to_string(),
                source: SessionChatOptionEvidence::Terminal,
            }),
            effort: state["thinkingLevel"]
                .as_str()
                .filter(|level| !level.is_empty())
                .map(|level| SessionChatDetectedChoice {
                    value: level.to_string(),
                    label: level.to_string(),
                    source: SessionChatOptionEvidence::Terminal,
                }),
            ..SessionChatDetectedSelection::default()
        }
    });
    let launch = read_session_chat_launch_selection(repository, project_id, session_id, agent);
    let options = merge_session_chat_option_selections(launch, transcript, statusline, reported)
        .map(SessionChatDetectedOptions::new);
    let options = with_checkout_status(repository, project_id, session_id, agent_id, options);
    // OMP's subagents come from their own transcripts, not the channel (session_chat_omp_fleet.rs).
    let (fleet, fleet_observed) = if crate::session_chat_fleet_status::has_fleet_reader(agent) {
        match repository
            .get_session(project_id, session_id)
            .ok()
            .flatten()
            .and_then(|session| crate::session_chat_fleet_status::read_fleet(&session, None).ok())
        {
            Some(fleet) => (fleet, true),
            None => (None, false),
        }
    } else {
        (None, true)
    };
    SessionChatTerminalDetection {
        options,
        composer: crate::session_chat_composer::SessionChatComposerReadiness::ready_by_agent(),
        fleet,
        fleet_observed,
        captured: true,
        attempted: true,
        ..Default::default()
    }
}

/// Adds the checkout's repository and branch for the chat agents whose status line has nothing
/// of their own to show (see CDXC:AgentProviders in session_chat_cursor_status.rs).
fn with_checkout_status(
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
    agent_id: Option<&str>,
    options: Option<SessionChatDetectedOptions>,
) -> Option<SessionChatDetectedOptions> {
    if matches!(
        agent_id.map(str::trim),
        Some("claude" | "codex" | "cursor" | "cursor-agent" | "hermes" | "hermes-agent") | None
    ) {
        return options;
    }
    let Some(status) =
        crate::session_chat_cursor_status::read_checkout_status(repository, project_id, session_id)
    else {
        return options;
    };
    let mut options = options.unwrap_or_else(|| {
        SessionChatDetectedOptions::new(SessionChatDetectedSelection::default())
    });
    options.selection.checkout_status = Some(status);
    Some(options)
}

#[cfg(test)]
mod neon_hub_tests {
    use super::*;

    #[test]
    fn a_native_neon_hub_that_is_still_starting_reads_as_opencode() {
        // Its host has not written `acpFamily` yet.
        let session = json!({ "agentId": "neon-hub" });
        assert_eq!(acp_family_for_session(None, Some(&session)), "opencode");
    }

    #[test]
    fn native_codex_rejected_input_emits_non_retryable_input_rejected_notice() {
        let raw = r#"{"error":{"message":"User subscription sharing supports text, image, and file input. Remove unsupported content or use an API key instead.","type":"invalid_request_error","param":"input","code":"subscription_sharing_unsupported_capability"}}"#;
        let state = json!({
            "family": "codex",
            "lastError": {
                "code": "badRequest",
                "message": raw,
            }
        });
        let notice = acp_terminal_notice(Some(&state), None).expect("notice should be emitted");
        assert_eq!(
            notice.kind,
            crate::session_chat_notice::SESSION_CHAT_NOTICE_INPUT_REJECTED
        );
        assert_eq!(notice.title, "Codex rejected an input");
        assert!(notice
            .detail
            .as_deref()
            .unwrap_or_default()
            .contains("User subscription sharing supports text, image, and file input."));
        assert_eq!(notice.details.as_deref(), Some(raw));
        assert!(!notice.blocks_input());
        assert!(notice.blocks_queued_delivery());
        assert!(!crate::accounts::recovery::retryable(&notice));
        assert_eq!(
            notice
                .actions
                .first()
                .map(|a| (a.id.as_str(), a.label.as_str())),
            Some((
                crate::session_chat_notice::SESSION_CHAT_NOTICE_ACTION_REWIND_LAST_MESSAGE,
                "Rewind last message",
            ))
        );

        let antigravity = json!({
            "family": "antigravity",
            "lastError": {
                "code": "badRequest",
                "message": "The audio input is too long.",
            }
        });
        let ag_notice = acp_terminal_notice(Some(&antigravity), None).expect("antigravity notice");
        assert_eq!(
            ag_notice.kind,
            crate::session_chat_notice::SESSION_CHAT_NOTICE_INPUT_REJECTED
        );
        assert!(
            ag_notice.actions.is_empty(),
            "non-rewindable agents must not offer Rewind last message"
        );
    }

    #[test]
    fn native_passing_errors_stay_retryable_even_when_text_mentions_audio_or_input() {
        let cases = [
            json!({
                "family": "claude",
                "lastError": {
                    "code": "server_error",
                    "message": "API Error: 503 Service Unavailable: audio input is not available right now, please retry",
                }
            }),
            json!({
                "family": "codex",
                "lastError": {
                    "code": "serverOverloaded",
                    "message": "502 Bad Gateway: upstream returned invalid frame while streaming input_audio",
                }
            }),
            json!({
                "family": "codex",
                "lastError": {
                    "code": "other",
                    "message": "HTTP 429 Too Many Requests: audio input is not available on your current quota tier",
                }
            }),
            json!({
                "family": "codex",
                "lastError": {
                    "code": "contextWindowExceeded",
                    "message": "{\"error\":{\"message\":\"Your input exceeds the context window of this model.\",\"type\":\"invalid_request_error\",\"param\":\"input\",\"code\":\"context_length_exceeded\"}}",
                }
            }),
        ];
        for state in cases {
            let notice = acp_terminal_notice(Some(&state), None).expect("notice should be emitted");
            assert_ne!(
                notice.kind,
                crate::session_chat_notice::SESSION_CHAT_NOTICE_INPUT_REJECTED,
                "passing error must never classify as inputRejected: {state}"
            );
            assert!(
                crate::accounts::recovery::retryable(&notice),
                "passing error must stay retryable: {state} -> kind={}",
                notice.kind
            );
        }
    }
}

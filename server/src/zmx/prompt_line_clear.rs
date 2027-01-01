//! Clearing a plain shell's prompt line before text is typed at it.

use crate::session_chat_send::SessionChatSendStep;

/// Ctrl-U: how bash and zsh (macOS, Linux, WSL) clear the line typed at their prompt, and how a
/// client asks gxserver to clear it before the text that follows.
const CTRL_U: char = '\u{15}';

/// Ctrl+End then Ctrl+Home, as the terminal encodes them: PSReadLine deletes the input after the
/// cursor, then the input before it.
const POWERSHELL_CLEAR_INPUT: &str = "\u{1b}[1;5F\u{1b}[1;5H";

/// The keys that clear the line typed at a plain shell's prompt (a session with no agent in it):
/// PowerShell's own clear on native Windows, `None` elsewhere, where Ctrl+U already does it.
///
/// CDXC:SessionChat 2026-12-03 WHY: Ctrl+End then Ctrl+Home are PSReadLine's ForwardDeleteInput and BackwardDeleteInput in its Windows (the default) and Vi edit modes, in PowerShell 7 and Windows PowerShell 5.1, cmd.exe's line editor deletes to the end and to the start of the line on them, and Emacs mode leaves them inert. Ctrl+U is unbound in Windows mode (typed as a literal `^U`), and Escape is ViCommandMode in Vi mode (the text typed next runs as Vi commands) and an Alt prefix in Emacs mode, so neither may clear a native Windows prompt.
pub(crate) fn plain_shell_clear_input() -> Option<&'static str> {
    cfg!(windows).then_some(POWERSHELL_CLEAR_INPUT)
}

/// The bytes that clear the line typed at `session`'s prompt: PowerShell's own clear for a plain
/// shell on native Windows, Ctrl+U for an agent's input box and every shell elsewhere.
pub(crate) fn session_line_clear_input(session: &serde_json::Value) -> String {
    match plain_shell_clear_input() {
        Some(clear)
            if crate::session_chat_composer::session_chat_composer_agent_id(session).is_none() =>
        {
            clear.to_string()
        }
        _ => CTRL_U.to_string(),
    }
}

/// The write of a `/api/sendSessionText` call to a plain shell (no agent in it).
///
/// CDXC:SessionChat 2026-12-03 WHY: Paste in terminal (the desktop's Commands panel, `ghostex run-in-terminal --paste` and the phone, 11.2.1 and later) cleared the prompt line with a leading Ctrl+U before the command, which bash and zsh read as "clear the line" but native Windows PowerShell inserts as a literal `^U` (seen 2026-12-03: `PS C:\dev\Ghostex> ^UWrite-Output "paste-in-terminal test"`). gxserver knows the shell, so a leading Ctrl+U sent to a native Windows session is written as PowerShell's own clear (`plain_shell_clear_input`) instead, for every client including phones already installed.
/// Since 2026-12-28 these ask for a free prompt instead (`atPromptOnly`, shell_prompt.rs), and only phones that have not updated still send the Ctrl+U.
pub(crate) fn plain_shell_text_step(text: &str) -> SessionChatSendStep {
    if let (Some(clear), Some(rest)) = (plain_shell_clear_input(), text.strip_prefix(CTRL_U)) {
        return SessionChatSendStep::Write(format!("{clear}{rest}"));
    }
    SessionChatSendStep::Write(text.to_string())
}

/// The text for a prompt the shell was interrupted at (`atPromptOnly`, shell_prompt.rs), with its
/// line cleared once more.
///
/// CDXC:Terminal 2026-12-25 WHY: a shell can keep its line through the interrupt (bash with `trap '' INT`, zsh with a `TRAPINT` that returns 0) while something else changes the screen, and the command then joined the old text. Ctrl+U clears that line, except for what is right of the cursor in bash and in zsh's vi mode. The space is there because bash rings the bell for Ctrl+U on an empty line.
pub(crate) fn interrupted_prompt_text(text: &str) -> String {
    let text = text.strip_prefix(CTRL_U).unwrap_or(text);
    if let Some(clear) = plain_shell_clear_input() {
        return format!("{clear}{text}");
    }
    format!(" {CTRL_U}{text}")
}

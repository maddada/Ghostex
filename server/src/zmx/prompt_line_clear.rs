//! Clearing a plain shell's prompt line before text is typed at it.

use crate::session_chat_send::SessionChatSendStep;

/// Ctrl-U: how bash and zsh (macOS, Linux, WSL) clear the line typed at their prompt, and how a
/// client asks gxserver to clear it before the text that follows.
#[cfg(windows)]
const CTRL_U: char = '\u{15}';

/// Ctrl+End then Ctrl+Home, as the terminal encodes them: PSReadLine deletes the input after the
/// cursor, then the input before it.
#[cfg(windows)]
const POWERSHELL_CLEAR_INPUT: &str = "\u{1b}[1;5F\u{1b}[1;5H";

/// The write of a `/api/sendSessionText` call to a plain shell (no agent in it).
///
/// CDXC:SessionChat 2026-12-03 WHY: Paste in terminal (the desktop's Commands panel, `ghostex run-in-terminal --paste` and the phone, 11.2.1 and later) clears the prompt line with a leading Ctrl+U before the command, which bash and zsh read as "clear the line" but native Windows PowerShell inserts as a literal `^U` (seen 2026-12-03: `PS C:\dev\Ghostex> ^UWrite-Output "paste-in-terminal test"`). gxserver knows the shell, so a leading Ctrl+U sent to a native Windows session is written as PowerShell's own clear instead, for every client including phones already installed. The clear is Ctrl+End then Ctrl+Home (PSReadLine's ForwardDeleteInput and BackwardDeleteInput) rather than the Escape `sendSessionMessage` uses: they clear the line in PSReadLine's Windows (the default) and Vi edit modes in PowerShell 7 and Windows PowerShell 5.1 and are inert in Emacs mode, where Escape would read the first typed letter as an Alt chord, and in Vi mode Escape would switch to command mode and run the typed text as Vi commands.
/// SEE-ALSO: apps/desktop/src/app/session_chat/run_in_terminal.rs, server/src/ghostex_cli/run_in_terminal.rs and apps/mobile/app/src/chat/native/sessionShell.ts send the leading Ctrl+U.
pub(crate) fn plain_shell_text_step(text: &str) -> SessionChatSendStep {
    #[cfg(windows)]
    if let Some(rest) = text.strip_prefix(CTRL_U) {
        return SessionChatSendStep::Write(format!("{POWERSHELL_CLEAR_INPUT}{rest}"));
    }
    SessionChatSendStep::Write(text.to_string())
}

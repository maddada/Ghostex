//! The commands of `ghostex` a shared `agy` runs as: the link of one chat, and the sharing program.

use super::{ANTIGRAVITY, LINK_COMMAND};

/// The command a chat's host starts in place of `prog`. `None` leaves it at `prog` itself.
pub(in crate::acp) fn link_command(prog: &str, argv: &[String]) -> Option<std::process::Command> {
    use crate::ghostex_cli::launchers::{cli_command, running_program};
    let mut command = cli_command(&running_program().ok()?);
    command.arg(LINK_COMMAND).arg(prog).args(argv);
    Some(command)
}

/// Entry point of `ghostex acp-agy-share` and `ghostex acp-agy-link`; `None` for any other command.
pub fn run_command(argv: &[String]) -> Option<i32> {
    let (command, args) = argv.split_first()?;
    #[cfg(unix)]
    {
        if command == ANTIGRAVITY.command {
            return Some(crate::acp::codex_share::serve::run(
                &ANTIGRAVITY,
                args,
                super::start::start,
            ));
        }
        if command == LINK_COMMAND {
            return Some(super::link::run(args));
        }
    }
    #[cfg(not(unix))]
    let _ = args;
    (command == ANTIGRAVITY.command || command == LINK_COMMAND).then_some(1)
}

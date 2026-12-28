//! The small program every Native chat on Linux runs in: gxserver's own `acp-host` code, linked
//! without the rest of gxserver (server/src/bin/ghostex-chat-host.rs).
//!
//! CDXC:Memory 2026-12-28 DECISION:
//! User (Q3444 `t3-small-carrier`: "build", "do it for 15.1 please not 15.0"): each Native chat is carried by a small program instead of a copy of the whole server.
//!
//! CDXC:Memory 2026-12-28 WHY:
//! A program's address tables are filled in when it starts, so every chat had its own copy of all of gxserver's (9 MB of a chat's 19 MB on the user's computer), whatever the chat used of them. Only what a chat's host reaches is linked here.
//! `ghostex acp-host` stays the command a chat is started with, and turns into this program ([`become_small`]): a chat's start command outlives updates, and a version the user goes back to has no such file.
//! The file is named `ghostex` in a folder of its own, and is started under that name, because a chat's host is recognised by it (accounts/exit.rs, agent_hooks/ancestor_session.rs, resources/, and the same code in older versions).
//! Linux only so far: macOS ties the folders and screens a chat may use to the signed program it runs in, which has to be tried on a Mac first, and Windows can't replace a running program.

use std::path::{Path, PathBuf};

/// The folder beside gxserver that holds the program.
pub(crate) const FOLDER: &str = "chat-host";

/// Turns this process, started as `ghostex acp-host <args>`, into the small program. Comes back
/// when this install has none (or this already is it), and the caller carries the chat itself.
pub fn become_small(args: &[String]) {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::process::CommandExt;
        let Some(program) = small_program() else {
            return;
        };
        let error = std::process::Command::new(&program)
            .arg0("ghostex")
            .arg("acp-host")
            .args(args)
            .exec();
        // The chat works without it, only with more memory, so this is all that tells.
        eprintln!(
            "Ghostex carries this chat itself, because {} didn't start: {error}",
            program.display()
        );
    }
    #[cfg(not(target_os = "linux"))]
    let _ = args;
}

#[cfg(target_os = "linux")]
fn small_program() -> Option<PathBuf> {
    let program = crate::ghostex_cli::launchers::running_program().ok()?;
    let program = std::fs::canonicalize(&program).unwrap_or(program);
    if out_of_folder(&program).is_some() {
        return None;
    }
    // A missing file fails to start and is told there; every Linux package brings it.
    Some(program.parent()?.join(FOLDER).join("ghostex"))
}

/// For the small program's own path, the folder gxserver and the `ghostex` CLI are in.
pub(crate) fn out_of_folder(program: &Path) -> Option<PathBuf> {
    let folder = program.parent()?;
    (folder.file_name()? == FOLDER)
        .then(|| folder.parent().map(Path::to_path_buf))
        .flatten()
}

/// The program's whole run. A chat's host starts its own program again for a few small jobs
/// (macOS's watcher, Claude's session hook, a worker's `codex`); everything else is the CLI's.
pub fn run() -> i32 {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: set before any thread starts. Two heaps are plenty for a chat's few threads.
    unsafe {
        libc::mallopt(libc::M_ARENA_MAX, 2);
    }
    if let Some(code) = crate::codex_workers::run_if_requested() {
        return code;
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("acp-host") => super::host::run(&args[1..]),
        Some("acp-child-watch") => super::run_watcher_command(&args[1..]),
        Some(super::claude_session_start_hook::NATIVE_CLAUDE_SESSION_START_COMMAND) => {
            let _ = super::claude_session_start_hook::run();
            0
        }
        _ => run_as_cli(&args),
    }
}

fn run_as_cli(args: &[String]) -> i32 {
    let cli = crate::ghostex_cli::launchers::sibling_cli_executable();
    match std::process::Command::new(&cli).args(args).status() {
        Ok(status) => status.code().unwrap_or(1),
        Err(error) => {
            eprintln!("Could not start {cli}: {error}");
            127
        }
    }
}

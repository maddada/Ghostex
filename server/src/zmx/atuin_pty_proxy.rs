//! Keeps Atuin's pty-proxy from restarting the shells an agent session starts in until the agent
//! is running.
//!
//! CDXC:Terminal 2026-12-04 WHY:
//! GitHub #1145: with Atuin's pty-proxy on, `atuin init` in a shell's startup files runs `exec atuin pty-proxy --shell <shell>`, a fresh shell that drops whatever Ghostex was about to run in it: zsh's first-prompt hook from the temporary `.zshenv` (zsh_startup.rs), fish's `-C` (fish_startup.rs), and with Atuin releases before 18.24.8, which restart `-c` shells too, the whole `-lic` start script (its .bash_profile or .zshrc ran `atuin init`). The agent never ran and a Native chat sat at "starting" forever. The session's start script therefore sets the flag Atuin's own init reads after a failed proxy start, before the first shell starts (only when the environment has none, so a user's own value is never touched), and the agent's startup lifts it right before the agent runs, so the agent and the shells started from it see the user's own setting. The shell left after the agent keeps no proxy for its own life; shells started from it get it again.
//! SEE-ALSO: `build_zmx_run_command` in scripts.rs (sets and lifts it), fish_startup.rs (lifts fish's own copy after the script shell returns).

/// POSIX: holds Atuin's pty-proxy back, unless the environment already says something about it.
pub(super) const HOLD: &str = r#"if [ -z "${ATUIN_PTY_PROXY_FAILED+x}" ]; then export ATUIN_PTY_PROXY_FAILED=1 GHOSTEX_ATUIN_PTY_PROXY_HELD=1; fi"#;

/// POSIX (zsh, bash, sh): lifts [`HOLD`] in the shell that runs the agent, right before it.
pub(super) const LIFT: &str = r#"if [ -n "${GHOSTEX_ATUIN_PTY_PROXY_HELD:-}" ]; then unset ATUIN_PTY_PROXY_FAILED GHOSTEX_ATUIN_PTY_PROXY_HELD; fi"#;

/// fish: lifts [`HOLD`] in a fish whose agent ran in a child script shell.
pub(super) const LIFT_FISH: &str = "if set -q GHOSTEX_ATUIN_PTY_PROXY_HELD; set -e ATUIN_PTY_PROXY_FAILED; set -e GHOSTEX_ATUIN_PTY_PROXY_HELD; end";

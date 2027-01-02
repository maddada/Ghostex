//! The programs agents run as, by the name of their executable: how gxserver tells which agent a
//! terminal runs (server/src/zmx/process_identity.rs), and what Stop in Dev servers never ends
//! (apps/desktop/src/app/helpers/dev_server_stop.rs).

/// The agent that runs as `name`: a program's file name in lower case, without `.exe`, `.js` and
/// the like.
pub fn agent_of_program(name: &str) -> Option<&'static str> {
    Some(match name {
        "agy" => "antigravity",
        "amp" => "amp",
        "claude" => "claude",
        "codebuddy" => "codebuddy",
        "codex" => "codex",
        // Command Code 1.88 renames its node process to `command-code` (process.title).
        "commandcode" | "command-code" => "command-code",
        "copilot" => "copilot",
        "cursor-agent" => "cursor",
        "mastracode" => "mastra",
        "devin" => "devin",
        "droid" => "droid",
        "empryo" | "em" => "empryo",
        "freebuff" => "freebuff",
        "dsh-tui" | "dst" => "dsh",
        "grok" => "grok",
        "hermes" => "hermes-agent",
        "kimi" => "kimi",
        "kiro-cli" => "kiro",
        "omp" => "omp",
        "openclaude" => "openclaude",
        "opencode" => "opencode",
        "pi" => "pi",
        "qodercli" => "qoder",
        "zcode" | "zcode-cli" => "zcode",
        // `rovo run` ends up as the Rovo binary itself: its launchers exec `atlassian_cli_rovodev`.
        "atlassian_cli_rovodev" | "rovo" | "rovodev" => "rovodev",
        _ => return None,
    })
}

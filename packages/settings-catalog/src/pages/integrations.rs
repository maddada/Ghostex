use crate::data::*;
use crate::json::opt;
use crate::rows::{row, section, Page, Section};

pub(crate) fn page() -> Page {
    Page {
        id: "integrations",
        title: "Integrations",
        sections: vec![integrations()],
    }
}

pub(crate) fn integrations() -> Section {
    section(
        "integrations",
        "Integrations",
        vec![
            row("ghostexCapture", "Floating Capture", "A small button that floats over every app and shows how many agents are working, waiting for you, or asking a question. Screenshot an area, an app or the whole screen, mark it up, and send a prompt to any project or session without switching to Ghostex. Cmd+Ctrl+Shift+S (Alt+Ctrl+Shift+S on Windows and Linux) opens it; A, Space, F or T instead of S capture an area, the current app or the full screen, or write a prompt, right away."),
            row("ghostexCli", "Ghostex CLI", "Ghostex keeps the app-bundled ghostex command linked automatically for mobile apps and CLI-backed integration setup."),
            row("bundledAgentSkills", "Bundled Agent Skills", "Install the Ghostex skill: type /ghostex ($ghostex in Codex) and any agent reads what Ghostex can do, and the guide for each job, from the ghostex CLI, which always matches this Ghostex. It is copied to ~/.agents/skills and can be updated or uninstalled. For computer use, agents read the cua-driver skill that Fast Computer & Browser Use on Settings > Computer Use installs.").options_of(BUNDLED_GHOSTEX_AGENT_SKILLS, "name", "skillName"),
            row("managedTools", "Tools", "Install, update, reinstall or uninstall the tools Ghostex sets up for you: Node.js and npm, uv, Homebrew, Linux system tools, the GitHub and GitLab CLIs, and Google's Gemini API CLI. Each Install button says how it installs; your own copies are used when you have them.").options(&[opt("Node.js and npm", "node"), opt("uv (Python)", "uv"), opt("Homebrew", "homebrew"), opt("System tools (curl, unzip, git)", "systemTools"), opt("GitHub CLI (gh)", "gh"), opt("GitLab CLI (glab)", "glab"), opt("Gemini API CLI (gemini-api)", "geminiApi")]),
            // Computer use (Fast Computer & Browser Use, SpaceO, their permissions) and Browser use
            // (OpenCode Browse, the embedded browser) have their own pages since 2026-12-09
            // (CDXC:Settings in computer_use.rs).
        ],
    )
}

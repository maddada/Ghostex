use crate::agents::{agent_preview_browser, PreviewBrowser};
use crate::ghostex_cli::rpc::{CliError, CliResult};

/// CDXC:AgentGuide 2026-11-02 DECISION:
/// User (Q1065): the note every agent session gets stays "very short and point[s] to `ghostex agent-guide`", which holds the how-tos: other agents split by size (Q1071: built-in subagents for quick help, offer a coordinator for bigger jobs), the browser choice and how to save it (Q1069), pages, questions and charts in the chat, secrets, installing Ghostex skills for the user, and `ghostex help ask` (Q1070). Keep it compact: an agent reads it whole, and the full CLI help is about 8,000 tokens.
///
/// CDXC:AgentGuide 2026-11-06 DECISION:
/// User: "i hate saying 'inline html' and 'inline q' and inline graphs", then "ghostex page / gx page, ghostex form / gx form, ghostex visuals / gx visuals", everywhere: agents understand the new words, the old ones keep working quietly, and agents use the new names when they talk to the user.
/// CDXC:AgentGuide 2026-11-19 DECISION:
/// User picked "Live page" (Q4207, Q4208) for what the decision above named Ghostex page / gx page, superseding that part; the guide names Live pages and lists the old words beside them.
/// CDXC:AgentSkills 2026-11-20 DECISION:
/// User (Q4262 "B"): Ghostex's own skills are retired for CLI help, superseding the "installing Ghostex skills for the user" part of Q1065 above: the guide's Guides section names the `ghostex … guide` to read for each job instead, and the one remaining skill, `ghostex`, only sends an agent here.
/// CDXC:AgentGuide 2026-12-22 DECISION:
/// User (Q2283, GitHub #2080): "Chat for everyone unless they ask for a page"; whoever says "live page" still gets one "for that request", and short status cards come "Only when asked" (Q2301). Same rule as `CHAT_REPORTS_NOTE` in agents/ghostex_note.rs; coordinators and threads keep theirs.
/// CDXC:Connectors 2026-12-11 DECISION:
/// User: "add a guide about these features so any agent the user uses can help him connect stuff correctly or tell him to go to settings to connect slack/google etc and what's best way for each one based on different criteria". Every agent reads this guide, so it names `ghostex connectors guide` (guide/connectors.md) and the two verbs that act on it.
/// SEE-ALSO: server/src/agents/ghostex_note.rs (the note and the browser setting), skills/ghostex/SKILL.md.
const GUIDE: &str = "Ghostex agent guide

You run inside Ghostex (coding agents in chat/terminal sessions). Use this only when asked.

Change Ghostex settings & features (do it yourself when asked)
- Editable keys: `ghostex settings list --writable` (`--json`), `settings get <key>`, `settings set|reset <key> [value]`.
- Built-in features & extensions (Cloud Boxes, Session notes, Actions): `ghostex features [on|off <name>]` instead of guessing `…Enabled`/`…Hidden` keys (`on` asks first; `off` is immediate).
- Looks & colours: `ghostex theme`. Shortcuts: `ghostex settings hotkeys`. Audit/undo agent changes: `ghostex changes` / `changes undo <n>`.
- Owner-only rows (accounts, pairing, secrets, voice read-out): `ghostex settings open <key>`; never edit config files.

Show things in the chat (use these names with the user; older words mean the same)
- Ghostex visuals (gx visuals; \"inline graphs\"): charts, stat tiles, tables, in a ```visual block.
- A Ghostex form (gx form; \"inline questions\"): questions with choices, a ```questions block; link what each is about (full-URL Markdown or file path link).
- A Live page (\"gx page\", \"inline HTML\"): mockups, small tools, picture questions; publish self-contained HTML with `ghostex show page.html`, paste the block it prints. Ghostex numbers its headings (1, 1.1): never type numbers yourself, on headings or bullets; look up \"2.4\": `ghostex page numbers <page> 2.4`.
- Answer in chat by default (reports/findings included): outcome first, scannable. Make a Live page only when the user, their instructions or a Boost asks (naming Live page/gx page/inline HTML always gets one, that once); same for short status cards (`ghostex needs-you status --help`). Coordinators follow their guide, threads their brief.
- Page report: `ghostex visual build --example`. Status page: `--example status` (outcome title, 1-line summary, chips, 2-4 bullets with PR links, what's left, no Details; product words, no hashes/paths/ids; waits in Inbox Statuses; end with a question if deciding).
- Check first: `ghostex visual check <file>`. Read `ghostex visual guide visuals|forms|pages` before your first. Follow any Boost note.

Open a page you built (a site or app preview)
{browser}
- Ghostex browser: `ghostex browser open <url>` opens/reuses the project's tab in the background (toast only, never switches focus); drive it (`snapshot`, `console`, `click`, `fill`, `screenshot` with width & height) via `ghostex browser --help`.
- Default browser: system opener (`open`, `xdg-open`, `start`). If Ghostex browser fails, say why; don't switch unasked.

Other agents
- Quick private help: built-in subagents.
- Peer agents the user sees (e.g. Codex): `ghostex agents --help` (create, send, close; read: `ghostex read-session-chat <ref> --json`).
- Bigger multi-agent work: offer `ghostex coordinator promote` (notified when threads finish, no polling). Skip if already a coordinator or thread.
- Connected computers (`ghostex computers`): add `--computer <name>` (or `auto`) to `sessions`, `agents create`, `coordinator start-thread`; refs work unchanged.

Secrets & steps only the user can do
- Passwords, API keys, tokens: `ghostex secret request --label <what> --reason <why>`, never in chat. Saved ones: `ghostex secret list`.
- List processes without their environment (never `ps e`, `/proc/*/environ`): it can hold keys.
- Never bounce a `ghostex` command you can run (setup, connect, sign-in, `settings open`): run it, ask only for their hands (Touch ID, Approve, browser sign-in, QR). Never approve prompts, Keychain, pairing or sign-ins, or type passwords/2FA.
- User-only steps (owner-only command, phone tap, eye check): unasked, run `ghostex needs-you add \"<what>\" --detail \"<why>\" [--command \"…\"]` (over 2,000 characters: put it in a script) and list under Needs you. Decisions: `--answer \"<label>\"` per choice, `--recommended <label>`, no choices in `--detail`. Close: `needs-you done|drop Q<n>`. On macOS, add `--window <app|id>` for another window. Link local files in `--detail` as `[Report](</abs/path/report.html>)` (bare absolute paths link too).

Guides, docs & reminders
- Focused guides: `ghostex agents guide`, `coordinator guide`, `help guide` (full settings/theme/hotkeys workflow), `board guide`, `secret guide`, `media guide`, `connectors guide`, `cloud guide` (cloud boxes, when asked). Desktop apps/Chrome/Edge/Electron: `cua-driver` skill.
- Docs vs installed chapters: `ghostex docs search|read` searches `ghostex.dev/docs` (including For Agents); `ghostex guide <chapter>` (`list|features|settings|hotkeys|connectors`) prints version-locked chapters built into this binary.
- Reminders: `ghostex reminder add \"<what>\" --in 2h` (or `--at \"<time>\"`). All commands: `ghostex --help` (`<cmd> --help` for flags). Still unsure: `ghostex help ask \"<question>\"`.
";

/// The browser lines, which follow the user's Agents open pages in choice.
fn browser_lines(browser: PreviewBrowser) -> &'static str {
    match browser {
        PreviewBrowser::Ask => {
            "- No browser picked yet: ask once (Ghostex browser or their default?) and offer to remember it with `ghostex settings set agentPreviewBrowser internal-browser` (or `system-default-browser`)."
        }
        PreviewBrowser::Ghostex => {
            "- The user picked the Ghostex browser (Settings > Browser > Agents open pages in). Use it, no asking."
        }
        PreviewBrowser::System => {
            "- The user picked their default browser (Settings > Browser > Agents open pages in). Use it, no asking."
        }
    }
}

pub(crate) fn agent_guide_text(browser: PreviewBrowser) -> String {
    GUIDE.replace("{browser}", browser_lines(browser))
}

pub fn agent_guide_command(args: &[String]) -> CliResult<()> {
    match args.first().map(String::as_str) {
        Some("install-skill") => {
            crate::ghostex_cli::skills::install_agent_guide_skill_command(&args[1..])
        }
        None => {
            let paths = crate::paths::get_gxserver_paths(None);
            print!("{}", agent_guide_text(agent_preview_browser(&paths)));
            Ok(())
        }
        Some("help" | "-h" | "--help") => {
            println!(
                "Usage: ghostex agent-guide\n       ghostex agent-guide install-skill [--json]\n\nPrint what an agent running in Ghostex can do with the ghostex CLI: Live pages, Ghostex forms and visuals in the chat, the browser, other agents, secrets, the guide for each job and Ghostex Help. install-skill installs the ghostex skill (/ghostex, $ghostex in Codex), which sends any agent here."
            );
            Ok(())
        }
        Some(other) => Err(CliError::Other(format!(
            "ghostex agent-guide takes no arguments (got \"{other}\")."
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_guide_states_the_browser_choice() {
        assert!(agent_guide_text(PreviewBrowser::Ask).contains("ask once"));
        assert!(agent_guide_text(PreviewBrowser::Ghostex).contains("picked the Ghostex browser"));
        assert!(agent_guide_text(PreviewBrowser::System).contains("picked their default browser"));
        assert!(!agent_guide_text(PreviewBrowser::Ask).contains("{browser}"));
    }

    #[test]
    fn the_guide_stays_compact() {
        // About 1,100 tokens (characters / 4) against about 8,000 for `ghostex --help`; raised from 3,750 once reminders, short statuses and screenshot sizes joined the guide, from 4,500 for `--window`, from 4,700 for the cloud box guide and the list of saved secrets, from 4,800 for the numbers of Live page headings, and from 4,900 for listing processes.
        let length = agent_guide_text(PreviewBrowser::Ask).len();
        assert!(length < 5_000, "{length}");
    }
}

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

You run inside Ghostex, where the user runs coding agents as chat or terminal sessions. Use this only as the user asks.

Show things in the chat (use these names with the user; older words mean the same)
- Ghostex visuals (gx visuals; \"inline graphs\"): charts, stat tiles, tables, in a ```visual block.
- A Ghostex form (gx form; \"inline questions\"): questions with choices, a ```questions block; link what each is about (full-URL Markdown or file path link).
- A Live page (\"gx page\", \"inline HTML\"): mockups, small tools, picture questions; publish a self-contained HTML file with `ghostex show page.html`, paste the block it prints.
- Answer in the chat, reports and findings included, however long: outcome first, easy to scan. Make a Live page only when the user, their instructions or a Boost asks; a request that says Live page, gx page or inline HTML always gets one, that once. Same for a short status card (`ghostex needs-you status --help`): only when asked. A coordinator follows its guide, a thread its brief.
- A report or findings asked for on a page go there in full (`ghostex visual build --example`). A status page only says how work ended: `ghostex visual build` from a status spec (`--example status`): outcome title, one-line summary, chips, two to four short bullets with PRs as links, what's left if any, no Details; product words, no hashes, paths or ids. It waits under Statuses in their Inbox until read. Something to decide: end with a question.
- Check first with `ghostex visual check <file>`.
- Read `ghostex visual guide visuals|forms|pages` before your first. A Boost note: do what it asks.

Open a page you built (a site or app preview)
{browser}
- Ghostex browser: `ghostex browser open <url>` opens or reuses your project's tab in the background (the user gets a toast, never switched to it); to drive it (snapshot, console, click, fill, screenshot, which takes a width and height) read `ghostex browser --help`.
- Their default browser: the system opener (open, xdg-open or start).
- If the Ghostex browser fails, say why; don't switch browsers unasked.

Other agents
- Quick help in your turn: built-in subagents.
- Agents the user sees and talks to (e.g. Codex): `ghostex agents --help` (create, send, close; read: `ghostex read-session-chat <ref> --json`).
- A bigger job across several agents: offer `ghostex coordinator promote` (this session becomes a coordinator, told when each thread finishes, no polling). Skip if already a coordinator or thread.
- On a connected computer (`ghostex computers`): add `--computer <name>` to `ghostex sessions`, `agents create` and `coordinator start-thread`; session refs work unchanged. `auto` starts on a free one.

A project the user wants in Ghostex
- Look before you clone: `ghostex projects --all` and their code folders here, then `ghostex projects --computer <name>` for each of `ghostex computers`. Several fit: ask which. On another computer only: say so and ask whether to clone it here too.
- A folder that is here: `ghostex add-project <path>`. A repository: `ghostex lookup-repository github <owner/repo> --json`, then `ghostex clone-repository <url> <folder> --json`, beside their other projects unless they say where. Then name it and where it is.

Secrets
- A password, API key or token: `ghostex secret request --label <what> --reason <why>`, never in chat. Saved ones: `ghostex secret list`.

Steps only the user can do
- Never ask the user to run or paste a `ghostex` command you can run (setup, connect, sign-in, `settings open`): run it, ask only for their hands (Touch ID, Approve, browser sign-in, QR). Never approve prompts, Keychain, pairing or sign-ins, or type passwords/2FA.
- For a step only they can do (owner-only command, phone tap, eye check): unasked, run `ghostex needs-you add \"<what>\" --detail \"<why>\" [--command \"…\"]` and list it under Needs you. Decision: `--answer \"<label>\"` per choice, `--recommended <label>`, no choices in --detail. Close: `needs-you done|drop Q<n>`.
- On a Mac, add `--window <app or window id>` when the step is in another window there: the notification on their phone then opens just that window.
- Link a local file in `--detail` as `[Report](</abs/path with spaces/report.html>)`; a bare absolute path also links.

Guides (read the one for the job)
- `ghostex agents guide` (threads, renaming), `ghostex coordinator guide`, `ghostex help guide` (Ghostex & settings), `ghostex board guide` (Project Board), `ghostex secret guide`, `ghostex media guide` (images/video), `ghostex connectors guide` (connected apps), `ghostex cloud guide` (heavy work on a cloud box, when asked).
- Chrome, Edge, Electron or desktop apps: read the `cua-driver` skill.

Anything else
- To do something later: `ghostex reminder add \"<what to do>\" --in 2h` (or `--at \"<time>\"`); it arrives in your chat then.
- About Ghostex, or changing it for the user: `ghostex docs search <words>`, `ghostex settings list|get|set <key> [value]`; features, models, projects, Spaces: `ghostex help guide`.
- `ghostex --help` lists every command.
- Still unsure: `ghostex help ask \"<question>\"` asks a Ghostex Help session.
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
        // About 1,100 tokens (characters / 4) against about 8,000 for `ghostex --help`; raised from 3,750 once reminders, short statuses and screenshot sizes joined the guide, from 4,500 for `--window`, and from 4,700 for the cloud box guide and the list of saved secrets.
        let length = agent_guide_text(PreviewBrowser::Ask).len();
        assert!(length < 4_800, "{length}");
    }
}

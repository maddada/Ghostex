//! Boosts: one click in the chat box adds a short instruction to the next message, so the agent
//! answers with a Live page, a chart, a form, does it in a browser or an app, plans it with workers,
//! and so on, instead of only words.
//!
//! The Boost pill in the chat box's strip opens a menu of the Boosts in four tabs (Show, Actions, Work
//! and Custom); picking one puts a Boost pill in the message (`[Live page](boost:live-page)`, a
//! reference pill of kind `boost`), and picking it again takes it out. `*` at the start of a word
//! opens the same Boosts as a picker above the chat box. gxserver adds each Boost's prompt under
//! the message on its way to the agent, inside a `<ghostex-system>` block every chat already hides
//! (server/src/boosts.rs `with_boosts`), so the bubble shows the user's words and the pill. A
//! Boost lasts that one message. Hovering a pill in the chat box shows its prompt; a double click
//! turns the pill into its prompt as ordinary text for this message (Cmd+Z turns it back), and a
//! right click offers Expand, Edit Boost and Remove (`expand_pill`, `pill_menu_rows`). Edit Boost
//! opens Settings > Boosts, where every Boost's prompt is edited or reset and the user's own
//! Boosts are made, edited, ordered and deleted. gxserver keeps all of it per computer.
//!
//! CDXC:Boosts 2026-11-20 DECISION:
//! The user answered the Boosts design page (Q4213 to Q4218): the name is Boosts; the first ones
//! are Live page, Chart it, Side by side, Map it (on a Live page) and a new one, Triage requests
//! ("asks the agent to look at GitHub issues/PRs, Linear or Jira tickets etc. and use a Live page
//! to explain each of them well (what each one asks for as bullet points, visuals where possible,
//! a decision per item), like the coordinator's triage pages"); one Boost menu pill in the chat
//! box; a Boost lasts one message; agents learn how from the complete CLI help (`ghostex visual
//! guide`), not skills, so a Boost's prompt only points at it. Also: "when a Boost is in the chat
//! box, hovering it shows its prompt in the tooltip with 'Double click to edit prompt'".
//! CDXC:Boosts 2026-11-20 DECISION:
//! Then, on the menu and hint page (Q4257 to Q4261): the menu is a 280px list with every
//! description in full and a preview card beside it (A); the first-time hint is a one-time callout
//! bubble pointing at the Boost pill, nothing inside the chat box (C); the gallery holds Show, Actions,
//! Work and Custom tabs over that list (A), Computer & Browser use telling the agent to read
//! the `cua-driver` skill; `*` at the start of any word opens the Boost picker and a space right
//! after it closes it (A); the user's own Boosts come from "Save as Boost" on selected text and
//! the Custom tab (A; since 2026-12-03 only words the user wrote, not the agent's, see
//! CDXC:Boosts 2026-12-03 in `composer/transcript_menu.rs`). Plus "a new Settings page for Boosts, where editing happens (every Boost's
//! prompt, reset, custom Boosts: add/edit/delete/reorder, maybe turn Boosts on/off); the menu's
//! edit actions open it". Supersedes the prompt editor that opened inside the chat box and the
//! two-line hint inside it.
//! CDXC:Boosts 2026-11-27 DECISION:
//! The user answered the OpenCode Browse page ("A. Point agents at it", "Let Browse's installer
//! add itself", "Your everyday profile", leave Ghostex's own browser tools as they are). This
//! supersedes the 2026-11-20 "Computer & Browser use" name: Browser use (`web-browser-use`) sends
//! websites to OpenCode Browse's `browse` MCP tools in the user's own signed-in browser, Computer
//! use stays on Cua Driver for desktop apps, and Embedded Browser use (`browser-use`) keeps
//! Ghostex's own browser with its prompt pointing at `ghostex browser --help`. The user installs
//! and pairs Browse themselves (Ghostex installs nothing and adds no MCP entry), so the Boost tells
//! the agent to say so and point at Ghostex Help when Browse is missing or unpaired.
//! CDXC:Boosts 2026-11-20 DECISION:
//! The user answered the catalog review page (Q4305 to Q4311), for 11.12.0: every Boost stays
//! ("steps should stay; it's distinct: multiple steps. Inbox it is for ANY ask"), except that Show
//! screenshots folds into a new Fix and prove (its `screenshots` pills keep working, see
//! [`RENAMED`]) and Second opinion's prompt also covers reviewing the diff. New: Ship it, Inbox it!
//! and Schedule it (one Boost for "check back later" and "make it a routine"). Inbox it! means the
//! agent does not answer in the chat: the ask and its result go together on one Needs you card
//! (`ghostex needs-you add`, which works in every session), for any ask, a question too.
//! CDXC:Boosts 2026-12-25 DECISION:
//! User: "Please remove the new boosts notice that appears for new users, or whatever. Just remove it. It's causing bugs also. Just take it out, please." The one-time "New: Boosts" hint is gone on every client: no chip in the chat box, no callout, nothing that announces Boosts to a new user. Do not add one back. Supersedes the 2026-11-20 callout and the 2026-11-24 chip.
//! CDXC:Boosts 2026-11-24 DECISION:
//! User: "please remove suggested boosts also, i dont like this feature." Do not surface inline
//! contextual Boost suggestions above the chat box while typing; keep the Boost menu, `*` picker
//! and pills.
//! CDXC:Boosts 2026-11-27 DECISION:
//! Q24 "Merge into one" supersedes the two separate Triage Boosts: one Triage for requests and messages. Messages keep the time window, urgency and suggested replies.
//! Q25 "Ask first time, then remember" saves the source choices on the computer. The user's message takes precedence: "tell the user they can say *Triage github or *Triage all except slack etc if they want to customize the triage sources later".
//! Q26: "give the user pings for each missing triage source". Triage the sources that are reachable.
//! CDXC:Boosts 2026-12-26 DECISION:
//! User: "let's please modify the triage boost to do things per topic by default to make it easier to go thro those triages". One Live page per topic, about 4 to 10 cards each, most urgent first; one page when there are about 8 items or fewer or the user asks for one. Supersedes Q24's one page with Requests and Messages sections (the two Boosts stay merged).
//! CDXC:Boosts 2026-12-30 DECISION:
//! User: "I don't even need them to be workers. I think they can just be regular subagents from Claude Code, for example, or from Codex ... we should tell it to use medium effort. On a good model, something like Opus Medium ... we need to run a bunch of them to save on context for each one." Triage spreads its reading over the agent's built-in subagents, many small ones at medium effort; the main agent keeps the topics, recommendations and pages. The prompt says the user asks for that model and effort, because agents' own tools allow choosing them only on the user's word. The main agent looks up the people: in a try with four subagents doing it, GitHub's search limit ran out and one reported a contributor's 11 merged pull requests as not merged; in the next, one missed our reply because it was on the linked pull request.
//! CDXC:Boosts 2026-12-12 DECISION:
//! User: "in the Triage boost we must show more details about the poster of the issue. right now we often dont even show who sent it!" Every Triage card opens with its poster: avatar, linked name and @login, relation to the project, prior issue count, opened and last-activity times, and the reported Ghostex version and OS.
//! Q1441-Q1444: also a plain "what they hit" line, then under a Details fold: attachments inline, code area, effort and risk, PRs that may already fix it, duplicates, version gap, reactions, the last comment and who owes a reply, and the poster's past reports. Not reproduction status or labels.
//! CDXC:Boosts 2026-12-25 DECISION:
//! User, after seeing four cloud box Boosts: "I don't like that we have four, and two of them are very similar, the first two. ... I think we need just two, okay? - About running the agents on the machine and then running the heavy work on the cloud box. - About running the agent, like telling the coordinator to run the agent itself and the work on the cloud box, because maybe the PC, the machine itself that I'm working on, might not be running. You don't want the work to stop." The second one is parked: "let's keep this fully for later. i dont want agents on remote machine for now ... let's just do the boost for method #1".
//! On their long prompts: "you are being VERY perspective on what to do and that will affect the way the user's agent does the work on the remote boxes.. please give me another live page with this toned down". So a cloud box Boost says what the user wants and what the agent can't know (the box, the commands, where their help is), never how to test, build, compare or report; what protects the user is in the command.
//! Where the coordinator lives: "coordinator on local always on machine (warn user about this when using the boost maybe and tell him to make sure he moves the coordinator to an always on machine, this can be text inside the boost and ends up as item in the inbox of the coordinator" and "tell the user to make sure to use coordinator running on local machine". So the prompt asks a coordinator for that one reminder.
//! CDXC:Boosts 2026-12-30 DECISION:
//! User, on how Claude cloud subworkers are turned on: "thing should be configured by talking to the main coordinator tho. not by going in ui at all!!! i want a boost that does this basically for claude cloud for now, later for codex". So `claude-cloud` is a Boost, the lasting switch is one the coordinator sets itself, and no settings page or panel row offers it. Codex's cloud comes later (codex-cli 0.180.0 has no command that starts a cloud task).
//! SEE-ALSO: server/src/boosts.rs (the prompts, the user's Boosts, `/api/boosts`, the block under
//! the message), apps/desktop/src/app/native_chat/boosts.rs (pill, menu, preview), apps/desktop/src/app/window/settings_modal/tabs/boosts.rs (Settings > Boosts),
//! composer/trigger.rs and composer/suggestions.rs (`*`), composer/reference_pills.rs
//! (`ReferenceKind::Boost`), transcript/markdown_links.rs (the pill in a sent message), the
//! phone's apps/mobile/app/src/chat/native/cards/Boosts.tsx.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::action::UserAction;
use crate::effect::Effect;
use crate::state::ChatState;
use crate::wire::{ChatRpcMethod, RpcOutcome};

/// The scheme of a Boost pill's link: `[Live page](boost:live-page)`.
pub const BOOST_LINK_SCHEME: &str = "boost:";

/// One of Ghostex's Boosts: what the menu shows and the prompt the agent gets unless the user
/// edited it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Boost {
    pub id: &'static str,
    pub label: &'static str,
    /// The icon, a path under the desktop's assets (`titlebar/<name>.svg`).
    pub icon: &'static str,
    /// Its tab: `show`, `do` or `work`.
    pub category: &'static str,
    /// One line on what the agent does, for the menu and the picker.
    pub description: &'static str,
    /// What the little preview beside the menu draws (`page`, `chart`, `compare`, `map`,
    /// `triage`, `image-gen`, `video-gen`, `form`, `app`, `web`, `browser`, `shots`, `second`,
    /// `lead`, `workers`, `swarm`, `balance`, `worktree`, `cloud`, `claude-cloud`, `ship`, `docs`,
    /// `steps`, `needs-you`, `inbox`, `schedule`, `notify`).
    pub preview: &'static str,
    /// What the agent is told, unless the user edited it.
    pub prompt: &'static str,
}

/// The menu's tabs, in order, with what each one is called.
pub const TABS: [(&str, &str); 4] = [
    ("show", "Show"),
    // CDXC:Boosts 2026-11-20 DECISION: the second tab is named Actions (it was Do); its id stays
    // `do`, which the open tab and each Boost's category are saved under.
    ("do", "Actions"),
    ("work", "Work"),
    ("custom", "Custom"),
];

/// Ghostex's Boosts, in the menu's order.
pub const BOOSTS: [Boost; 27] = [
    Boost {
        id: "live-page",
        label: "Live page",
        icon: "titlebar/browser.svg",
        category: "show",
        // CDXC:Boosts 2026-11-27 DECISION: "comparisons" left Live page's line once Options became
        // the Live page of options to pick from, so the two don't read as the same Boost.
        description: "The answer comes back as a page you open: mockups, explainers, small tools.",
        preview: "page",
        prompt: "Answer with a Live page: a short list of ready-made parts you publish with `ghostex show page.json`, then paste the block it prints into your reply. If you haven't in this conversation, run `ghostex visual parts` first; for what no part covers, `ghostex visual guide pages`.",
    },
    Boost {
        id: "chart",
        label: "Chart it",
        icon: "titlebar/chart-bar.svg",
        category: "show",
        description: "Numbers come back as a Live page with charts and tables.",
        preview: "chart",
        // CDXC:Boosts 2026-11-20 DECISION: User: Chart it asks for "a Live page with charts (built
        // with ghostex show / the visual guide's chart section), NOT charts drawn inline in the chat
        // message".
        prompt: "Show the numbers in your answer on a Live page: the `graph`, `numbers` and `table` parts (`ghostex visual parts`), published with `ghostex show page.json`, each chart with one plain sentence on what it shows, then paste the block it prints into your reply. Don't draw the charts in a ```visual block in the chat. If you haven't in this conversation, run `ghostex visual parts graph numbers table` first; a chart no part draws goes in a `canvas`, in the --chart-1 to --chart-6 colours of `ghostex visual guide pages`.",
    },
    // CDXC:Boosts 2026-11-27 DECISION:
    // User, on the page comparing Live page and Side by side ("Merge"): "i want side by side to be
    // called "Options" and i want it to be exactly the same boost as live page in the end, just
    // tuned a bit and it should be able to give more than 1 question just like live page does now,
    // not just 1 question". The id stays `compare`, so saved prompts and `boost:compare` pills
    // keep working; the prompt is Live page's, tuned for laying out options, with a question per
    // kind of choice instead of the one question under them all.
    Boost {
        id: "compare",
        label: "Options",
        icon: "titlebar/layout-columns.svg",
        category: "show",
        description: "A Live page of real options drawn side by side, picked with clicks.",
        preview: "compare",
        prompt: "Answer with a Live page: a short list of ready-made parts you publish with `ghostex show page.json`, then paste the block it prints into your reply. On it, lay out the real options side by side, each drawn as it would really look or work, with its trade-offs and your recommended pick. Ask as many questions as the decision needs, one per kind of choice, each right under its options, so I can choose with clicks. If you haven't in this conversation, run `ghostex visual parts options try canvas` first.",
    },
    Boost {
        id: "map",
        label: "Map it",
        icon: "titlebar/sitemap.svg",
        category: "show",
        description: "How the parts connect, drawn as a diagram on a Live page.",
        preview: "map",
        prompt: "Explain it as a map on a Live page: a diagram of what there is and how it connects (the `flow` part, or your own drawing in a `canvas`), with a short plain note on each part and on what flows between them. If you haven't in this conversation, run `ghostex visual parts` first.",
    },
    Boost {
        id: "form",
        label: "Ask me in a form",
        icon: "titlebar/list-check.svg",
        category: "show",
        description: "Questions come back as a Ghostex form, so you answer with clicks.",
        preview: "form",
        prompt: "Before you start, ask me what you need to know as a Ghostex form (a ```questions block) with your recommended pick marked on each question, instead of questions in your text. If you haven't in this conversation, run `ghostex visual guide forms` first and follow it.",
    },
    Boost {
        id: "web-browser-use",
        label: "Browser use",
        icon: "titlebar/world.svg",
        category: "do",
        description: "The agent works on websites in your own Chrome with OpenCode Browse, signed in as you.",
        preview: "web",
        prompt: "Do this on the websites in my own browser with OpenCode Browse: its `browse` MCP tools open background tabs of their own in my signed-in Chrome (or another Chromium browser), with my logins. Call its `status` tool first. Then work through `execute`, which runs a script with a Playwright-style `page`, `snapshot()` (the page with refs to click, fill and wait for) and `browse.<tool>()`: `navigate` without a tab opens a new background tab and returns its id, and every later call passes that `tab`. Use `tabs` to list or close your tabs, and keep to the tabs you opened or I lent you. When a step needs me (a login, 2FA, a captcha you can't clear, a payment, or anything I should confirm before it happens), hand the tab back to me with `handoff()` and wait for my Continue; never type my passwords or 2FA codes. If you have no `browse` tools, or `status` says no browser is paired, don't switch to another tool: tell me OpenCode Browse isn't set up, that Ghostex Help explains how (`ghostex guide features`, OpenCode Browse), and stop. When you're done, show me what you did with a screenshot.",
    },
    Boost {
        id: "computer-use",
        label: "Computer use",
        icon: "titlebar/device-desktop.svg",
        category: "do",
        description: "The agent drives your desktop apps with Cua Driver and shows what it did. It uses many tokens.",
        preview: "app",
        prompt: "Do this by driving the desktop apps on my computer yourself with Cua Driver. Read the cua-driver skill first and follow it (if it isn't installed, `ghostex computer-use install-skill` adds it), then show me what you did with a screenshot.",
    },
    Boost {
        id: "browser-use",
        label: "Embedded Browser use",
        icon: "titlebar/browser.svg",
        category: "do",
        description: "The agent opens and drives pages in Ghostex's embedded browser: clicks, forms, screenshots.",
        preview: "browser",
        prompt: "Do this yourself in Ghostex's embedded browser. Run `ghostex browser --help` first and follow it: open pages with `ghostex browser open <url>` and drive them with the tools it describes, then show me what you did with a screenshot.",
    },
    Boost {
        id: "fix-and-prove",
        label: "Fix and prove",
        icon: "titlebar/bug.svg",
        category: "do",
        description: "The problem is reproduced, fixed, then proven with the same screenshot or test.",
        preview: "shots",
        prompt: "Prove it, before and after. First reproduce the problem and show it to me: a screenshot for anything on screen, else a log line or a failing test. Then fix the cause, not the symptom, and prove the fix the same way: the same screenshot or the same test, now passing. Take screenshots of the real app (the cua-driver skill drives desktop apps and Chrome; `ghostex browser --help` drives Ghostex's own browser) and link the before and after in your reply as image file paths.",
    },
    Boost {
        id: "second-opinion",
        label: "Second opinion",
        icon: "titlebar/users.svg",
        category: "do",
        description: "Another agent, on another model, checks the answer or reviews the diff before it reaches you.",
        preview: "second",
        prompt: "Before you answer, get a second opinion: start another agent on another model with `ghostex agents create` (see `ghostex agents --help`; Opus or Fable, or Codex when you are Claude). If you changed code, have it review your diff and list its findings by severity; check each finding yourself and fix the real ones. Tell me what it found and what you changed because of it.",
    },
    Boost {
        id: "triage",
        label: "Triage",
        icon: "titlebar/checklist.svg",
        category: "work",
        description: "Issues, PRs, tickets and messages, one card each with a decision.",
        preview: "triage",
        prompt: r#"Triage my requests and messages. Read `ghostex visual boosts triage-sources get --json` for this computer's saved picks and last-read times. Check `ghostex connectors status` and `ghostex connectors gh status` for the workspace (pass `--workspace` with `GHOSTEX_WORKSPACE_ID` when it is set). When you ask for my picks, offer GitHub issues and PRs, Linear, Jira, Gmail, Slack, Discord and other relevant connectors, with connection status.

If this message names sources or exclusions, use those for this run, including "all except slack". Otherwise use the saved picks, and replace them only if I ask for a lasting change, such as "from now on only GitHub". With neither, ask what to read, wait for my answer, and save my picks with `ghostex visual boosts triage-sources set <app> [<app> ...]` using connector slugs (github for GitHub, discordbot for Discord). The first time, tell me I can say `*Triage github` or `*Triage all except slack` to choose other sources. If a saved source stops working, ask whether to replace it and carry on.

For each source that needs a connection, add one Ping with `ghostex needs-you add "Connect <App> for triage" --detail "<why, and what it unlocks>" --command "ghostex connectors connect <app>"`. GitHub's command is `ghostex connectors gh sign-in`. Include the workspace when needed, and reuse that source's open Ping. Continue with the rest.

Check open requests. Read messages since that source's last-read time; without one, start with recent open items and state the window. Save the upper bound of each message search (Unix seconds) with `ghostex visual boosts triage-sources mark-read <app> <unix-seconds>` only after all pages are out, and not after a narrowed, partial, or failed read.

With more than about 5 items, spread the reading over the subagents built into you (such as Claude Code's or Codex's own), not Ghostex workers or other sessions. Give each about 3 or 4 related items so its context stays small, run up to 8 at once, on a good model at medium effort (Opus at medium for Claude): I ask for that model and effort here. Each one reads its items in full, with their attachments and the comments on linked pull requests, and checks the code, possible fixes and duplicates. It returns short facts and links for each card, and never posts, changes, asks me or marks anything as read. GitHub allows only 30 searches a minute for all of you together: give them the titles of the open and recently closed issues and pull requests to look for duplicates in, and look up who posted yourself, everyone in one `gh api graphql` request with a `search(...) { issueCount }` per person and count. You pick the topics, check the facts a recommendation rests on (who owes a reply, whether a fix is out, anything called a guess), and write and publish the pages yourself. Without built-in subagents, read everything yourself.

Make one Live page per topic, titled "Triage: <topic>", with about 4 to 10 cards, one per item. Pick topics from what you find (new in the latest release, an app area, outside pull requests, replies owed); requests and messages about the same thing go together. One or two items join the nearest topic, and no item is on two pages. Make one page for about 8 items or fewer, or when I ask for one. Each page stands alone with its own Send; publish each when ready, most urgent first. End the last page with one compact list of items that are settled or wait on someone else.

Open every card with who posted it: avatar, name and @login linked, relation to the project (owner, member, contributor, first-time, bot), their past issues here and how those went, when it was opened and last active, and the Ghostex version and OS they report ("not given" when missing). For GitHub, `gh api repos/<owner>/<repo>/issues/<n>` has these, and a search for `repo:<owner>/<repo> type:issue author:<login>` their past issues. For a message: the sender's avatar, name, handle and send time. Then a link, one plain sentence on what they hit, short bullets on what it asks for and a visual where it helps. Keep that, your recommendation and choices I can click in view; fold the rest under Details: screenshots and attachments inline, the code area it touches, an effort and risk guess, commits or PRs that may already fix it, duplicates, their version against the latest release, 👍 and comment counts, and the last comment with who owes the next reply. For messages, show open mentions, DMs, promises and unanswered asks, most urgent first, with a suggested reply and a note box. If you haven't yet, run `ghostex visual parts item person reply details closing question` first and make the pages of these parts."#,
    },
    Boost {
        id: "image-gen",
        label: "Image Gen",
        icon: "titlebar/photo.svg",
        category: "work",
        description: "Generate or edit images using your Media Gen models and spend limits.",
        preview: "image-gen",
        prompt: "Generate or edit the requested image using Ghostex's Media Gen CLI (`ghostex media`). Run `ghostex media status` first to see which image providers, Main and Secondary fallback defaults, and spend limits are set on my Media Gen page (Settings > Media Gen). For new images, run `ghostex media image \"<prompt>\" [--size <WxH>] [--aspect <ratio>] [--out <path>] --json` (uses my Main image model and automatically falls back to Secondary if Main fails; if unset, Ghostex asks me in chat with options + custom input and saves my defaults). For editing an existing image, run `ghostex media edit \"<prompt>\" --image <input-path> [--out <path>] --json`. Always respect my spending guardrails (per-call confirmation and daily cap on the main computer): never bypass approval with `--yes` unless I explicitly asked you to in this message, and never read or print API keys. When finished, share the saved file path (or show the image on a Live page if asked), which model ran (including any fallback), and note that it is saved in the Media Gen gallery. Run `ghostex media guide` if you need full flags.",
    },
    Boost {
        id: "video-gen",
        label: "Video Gen",
        icon: "titlebar/movie.svg",
        category: "work",
        description: "Generate video clips with priced OpenRouter, fal.ai, and Google AI Studio models.",
        preview: "video-gen",
        prompt: "Generate the requested video using Ghostex's Media Gen CLI (`ghostex media`). Run `ghostex media status` first to see which video providers (OpenRouter, fal.ai, Google AI Studio) and spend limits are set on my Media Gen page (Settings > Media Gen). Because video models vary widely in cost and quality, never guess a model or pass `--yes`: run `ghostex media video \"<prompt>\" [--duration 5|8] [--resolution 480p|720p|1080p] [--image <start-frame>] [--out <path>] --json` so Ghostex shows priced OpenRouter, fal.ai, and Google AI Studio options in chat for me to pick (unless I explicitly named `--model` in this message). Always respect my spending guardrails (per-call confirmation and daily cap on the main computer): never bypass approval with `--yes` unless I explicitly asked you to in this message, and never read or print API keys. When finished, share the saved video path, duration and resolution, which model ran and its cost, and note that it is saved in the Media Gen gallery. Run `ghostex media guide` if you need full flags.",
    },
    Boost {
        id: "lead",
        label: "Lead",
        icon: "titlebar/users.svg",
        category: "work",
        description: "Stay hands-on here, discuss freely, and spin up cross-harness worker agents.",
        preview: "lead",
        prompt: "Act as a hands-on Lead in this regular chat (do not promote to a Coordinator; keep discussing tradeoffs, designing, and editing directly with me here). Run `ghostex lead guide` first, then spin up linked worker agents for parallel or specialized pieces with `ghostex lead start <agent> [--worktree] [--computer <name>] --task \"...\"` (check status with `ghostex lead status`, unlink with `ghostex lead unlink`, stop leading with `ghostex lead stop`). Keep track of your open workers and synthesize their results for me here.",
    },
    Boost {
        id: "workers",
        label: "Plan with workers",
        icon: "titlebar/users-group.svg",
        category: "work",
        description: "Hands-off Coordinator with Inbox, work board and structured reports.",
        preview: "workers",
        prompt: "Treat this as a bigger job for workers: unless this session already is a coordinator, make it one with `ghostex coordinator promote`, split the work into threads with `ghostex coordinator start-thread`, and send me one report when they finish. Read `ghostex coordinator --help` first.",
    },
    Boost {
        id: "swarm",
        label: "Swarm",
        icon: "titlebar/rocket.svg",
        category: "work",
        description: "Splits a big job into tracked worktree PRs across chosen computers and models.",
        preview: "swarm",
        prompt: r#"Run this as a coordinator swarm: if this session is not already a coordinator, promote it with `ghostex coordinator promote` and follow `ghostex coordinator guide`.

1. Run `ghostex computers` to see reachable computers, then ask the user in one Ghostex question form (a ```questions block, checked with `ghostex visual check`; run `ghostex visual guide forms` if needed): which computer or computers to run on, which model to use for UI work and which for non-UI work (recommended defaults: Claude Opus high for UI, Neon high through the Antigravity agent for non-UI), and the max parallel threads per computer (recommended default: 3). Wait for the answers before starting workers.

2. Split the request into one Markdown requirement file per item in `~/.local/share/agent-work/<project>/<task>/reqs/` (the user's decision, design picks, verbatim note, research and a Status block), plus `tracker.md` in that task folder: one row per item with state (todo, in progress, PR open, merged, blocked, dropped), thread ref, machine, model, branch, PR link and note. Group tightly related items into one PR. Add one coordinator Work item for the whole job (`ghostex coordinator item add "<job>"`) and keep it open until no item is left to do: attach each worker thread to it, and keep its `item now` line saying how many are left ("12 of 34 left: 3 in progress, 9 to start"), so the end-of-turn check keeps naming it.

3. Message each chosen computer's main coordinator first (`ghostex agents send --main-coordinator --computer <name> --path <checkout> ...`) about branch rules and what not to disturb; if it cannot answer (such as a usage limit), carry on with safe defaults.

4. Test each chosen worker model with one tiny read-only thread on the target machine before the first wave; have that same thread read the machine's resources (`nproc; uptime; free -g; df -h ~; ps -eo pid,pcpu,pmem,comm --sort=-pcpu | head`).

5. Run each item (or tightly related group) as its own worktree thread on the chosen machine (`ghostex coordinator start-thread --computer <name> --worktree ...`), one branch and one PR against main each. Start at most the chosen number of threads at once and only raise it while load stays under the core count, memory is plentiful and at least 30 GB disk is free; allow no more than 2 full Rust builds at once on one machine. Recheck resources before each wave.

6. Workers on another computer cannot read the coordinator's files: paste the worker rules and the requirement text into each brief. Mock pages for new UI get committed on the worker's branch so you can fetch and publish them.

7. New visible UI gets the user's OK on a Live page (`ghostex show`) before it is built; combine several items' questions into one page. Make those pages in the next round, never park an item because it needs one. Ask every question through Ghostex forms, item asks or Live pages, never plain text.

8. Security-sensitive work (auth, tokens, permissions, merge actions) gets a review thread before it is marked ready.

9. Keep `tracker.md` current, remove each worktree once its PR is open, and send the parent coordinator a short note at milestones."#,
    },
    Boost {
        id: "auto-balance",
        label: "Auto balance",
        icon: "titlebar/switch-horizontal.svg",
        category: "work",
        description: "Spreads coordinator threads across reachable computers, picking the least busy one.",
        preview: "balance",
        prompt: "Spread threads across every computer you can reach: run `ghostex computers` to find every reachable computer with agent access enabled (including this computer). Before each `ghostex coordinator start-thread`, compare each machine's load, free memory and free disk (via a short read-only thread or that machine's main coordinator), start the next thread with `--computer <name>` on the least busy machine that has the project checked out, and never overload one.",
    },
    Boost {
        id: "worktree",
        label: "Try it in a worktree",
        icon: "titlebar/git-branch.svg",
        category: "work",
        description: "The agent works in its own worktree, so your folder stays as it is.",
        preview: "worktree",
        prompt: "Do this work in a new git worktree of this project on its own branch, not in the current folder, so my checkout stays as it is; tell me the worktree's path and branch when you're done.",
    },
    Boost {
        id: "cloud-box",
        label: "Heavy work on a box",
        icon: "titlebar/cloud.svg",
        category: "work",
        description: "The agent stays here; builds and tests run on your cloud box.",
        preview: "cloud",
        prompt: "Work on this computer and do the heavy part, yours and your threads', on my cloud box. `ghostex cloud run -- <command>` runs a command there on this project's files as they are now, `ghostex cloud look` uses an app there and brings back pictures, and `ghostex cloud guide` has the rest. If you are a coordinator, remind me once in my Inbox to run you on a computer of my own that stays on.",
    },
    Boost {
        id: "claude-cloud",
        label: "Claude cloud subworkers",
        icon: "titlebar/cloud.svg",
        category: "work",
        description: "A local agent gives parts of the work to Claude's cloud and checks them here.",
        preview: "claude-cloud",
        prompt: "Use Claude cloud subworkers for this: a local agent gives the parts that need only the code on GitHub to Claude sessions in Claude's cloud, then checks them and does the rest here. If you are a coordinator, start the thread with `ghostex coordinator start-thread ... --cloud-subworkers`; if I ask for it from now on, also run `ghostex coordinator panel set cloud-subworkers on`. Otherwise do it yourself: read `ghostex claude-cloud guide` first. This Boost is my go-ahead to push the subworkers' branches and open their pull requests; don't merge them.",
    },
    Boost {
        id: "ship-it",
        label: "Ship it",
        icon: "titlebar/git-pull-request.svg",
        category: "work",
        description: "The work is committed on a branch, pushed and opened as a pull request.",
        preview: "ship",
        prompt: "When the work is done, ship it: commit it on a new branch (never the default branch) with a message that says what changed and why, push the branch, open a pull request with `gh pr create`, link it to this session with `ghostex link add <url>`, and give me the pull request as a link. This Boost is my go-ahead to push and open the pull request; don't merge it.",
    },
    Boost {
        id: "docs",
        label: "Save to Docs",
        icon: "titlebar/file-text.svg",
        category: "work",
        description: "The answer is saved as a Markdown doc in the project's Docs.",
        preview: "docs",
        prompt: "Save your answer as a Markdown file in this project (Ghostex's Docs view lists the project's Markdown files) and link it in your reply.",
    },
    Boost {
        id: "steps-for-me",
        label: "Steps for me",
        icon: "titlebar/list-details.svg",
        category: "work",
        description: "Anything only you can do goes on your Needs you list, with a Done button.",
        preview: "steps",
        prompt: "Put every step only I can do (a sudo command, a sign-in, a tap on my phone, a check by eye) on my Needs you list with `ghostex needs-you add`, so each one gets a Done button, and list them under Needs you in your reply.",
    },
    Boost {
        id: "needs-you",
        label: "Add to Pings",
        icon: "titlebar/circle-dot.svg",
        category: "work",
        description: "Puts this in your Pings list with context, a Done button, or choices.",
        preview: "needs-you",
        prompt: "Add a Ping about this with `ghostex needs-you add \"<short title naming what it is about>\" --detail \"<brief context on what it is about and why>\"`. Never use vague titles like \"it\" or \"this\" alone so it makes sense from any chat. Add `--command \"<command>\"` if there is a command for me to run, and `--answer \"<choice>\"` if there are clear choices to pick; otherwise leave it with a Done button. Confirm the Q tag in your reply.",
    },
    Boost {
        id: "inbox-it",
        label: "Inbox it!",
        icon: "titlebar/inbox.svg",
        category: "work",
        description: "No reply in the chat: your ask and its answer land on your Needs you list.",
        preview: "inbox",
        prompt: "Don't answer in the chat: answer on my Needs you list. Do what this message asks (answer the question, look into it, or do the work), then file the ask and your result together as one card: `ghostex needs-you add \"<the ask, as a short title that names the thing>\" --detail \"<your answer or result, in Markdown>\"`. Keep the detail under 2,000 characters (it is cut there); put anything longer in a file or a Live page and link it in the detail. Add `--command \"<command>\"` when the next step is a command I run, and `--answer \"<choice>\"` (up to six) when I'm to pick; otherwise the card gets a Done button. Several separate asks get one card each. Your reply in the chat is one line naming the card's tag (\"On your Needs you list as Q61.\") and nothing else.",
    },
    Boost {
        id: "schedule-it",
        label: "Schedule it",
        icon: "titlebar/clock.svg",
        category: "work",
        description: "It runs later, or on repeat, as an automation that reports back.",
        preview: "schedule",
        prompt: "Don't only do this now: schedule it, once later (\"check the deploy in 30 minutes\", \"tomorrow at 9\") or on repeat (\"every weekday at 9\"). Read `ghostex automations --help` first, then save it with `ghostex automation-save --path <this project> --definition-json '<json>'`: a prompt that does the job and reports what it found, a `timer` or `once` schedule for one time or `daily`, `weekly` or `cron` to repeat, enabled. If I named no time, pick a sensible one and say so. Read it back with `ghostex automation-state` and tell me its name, when it runs next, and that you can change or stop it for me, or I can in the project's Automate view.",
    },
    Boost {
        id: "notify",
        label: "Tell me when done",
        icon: "titlebar/bell.svg",
        category: "work",
        description: "A notification on your computer and phone when the work is finished.",
        preview: "notify",
        prompt: "When the work is finished, or if you get stuck and need me, send me a notification with `ghostex notify --title \"<what happened>\"`.",
    },
];

/// One of the user's own Boosts, as gxserver keeps it (`custom` in `/api/boosts`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomBoost {
    pub id: String,
    pub label: String,
    /// A desktop icon path (`titlebar/<name>.svg`), one of [`CUSTOM_ICONS`].
    #[serde(default)]
    pub icon: String,
    pub prompt: String,
}

/// The icons a user's Boost can take.
pub const CUSTOM_ICONS: [&str; 10] = [
    "titlebar/sparkles.svg",
    "titlebar/browser.svg",
    "titlebar/layout-columns.svg",
    "titlebar/chart-bar.svg",
    "titlebar/sitemap.svg",
    "titlebar/checklist.svg",
    "titlebar/file-text.svg",
    "titlebar/bulb.svg",
    "titlebar/wand.svg",
    "titlebar/rocket.svg",
];

/// Boosts that left the menu for another, as `(old id, the Boost it is now)`: a pill with the old
/// id (in a draft, a queued message, or sent by a phone with an older chat core) gets the new
/// Boost's name and prompt.
pub const RENAMED: [(&str, &str); 2] = [
    ("screenshots", "fix-and-prove"),
    ("triage-messages", "triage"),
];

pub fn canonical_id(id: &str) -> &str {
    RENAMED
        .iter()
        .find(|(old, _)| *old == id)
        .map_or(id, |(_, new)| *new)
}

/// Ghostex's Boost `id` names (or named before it was renamed), if any.
pub fn boost(id: &str) -> Option<&'static Boost> {
    let id = canonical_id(id);
    BOOSTS.iter().find(|boost| boost.id == id)
}

/// Whether `id` can name a Boost: lower-case letters, digits and dashes.
fn is_boost_id(id: &str) -> bool {
    !id.is_empty()
        && id.chars().all(|character| {
            character.is_ascii_lowercase() || character.is_ascii_digit() || character == '-'
        })
}

/// The Boost id a link's destination names (`boost:live-page`, `boost:custom-3`), if any.
pub fn boost_id_of_href(href: &str) -> Option<&str> {
    href.trim()
        .strip_prefix(BOOST_LINK_SCHEME)
        .filter(|id| is_boost_id(id))
        .map(canonical_id)
}

/// Ghostex's Boost a link's destination names, if any (a user's Boost is `None`).
pub fn boost_of_href(href: &str) -> Option<&'static Boost> {
    boost(boost_id_of_href(href)?)
}

/// The pill a Boost puts in the message: `[label](boost:id)`, with the label's brackets escaped.
pub fn boost_link(id: &str, label: &str) -> String {
    let label = label
        .replace('\\', "\\\\")
        .replace('[', "\\[")
        .replace(']', "\\]");
    format!("[{label}]({BOOST_LINK_SCHEME}{id})")
}

/// Every `[label](boost:id)` link in `text`: its byte range, its id and its label.
fn boost_links(text: &str) -> Vec<(std::ops::Range<usize>, String, String)> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(at) = text[from..].find("](boost:") {
        let close = from + at;
        // The link's own `[`: the last one before `](` that is not escaped (`\[` in a name).
        let mut search = close;
        let open = loop {
            match text[..search].rfind('[') {
                Some(at) if at > 0 && text.as_bytes()[at - 1] == b'\\' => search = at,
                found => break found,
            }
        };
        let Some(open) = open else {
            from = close + 2;
            continue;
        };
        let href_start = close + 2;
        let Some(end) = text[href_start..].find(')').map(|end| href_start + end) else {
            break;
        };
        if let Some(id) = boost_id_of_href(&text[href_start..end]) {
            let label = text[open + 1..close]
                .replace("\\[", "[")
                .replace("\\]", "]");
            found.push((open..end + 1, id.to_string(), label));
        }
        from = end + 1;
    }
    found
}

/// The Boosts a message carries, each once (its id and the label its pill shows), in order.
pub fn boosts_in(text: &str) -> Vec<(String, String)> {
    let mut boosts: Vec<(String, String)> = Vec::new();
    for (_, id, label) in boost_links(text) {
        if !boosts.iter().any(|(seen, _)| *seen == id) {
            boosts.push((id, label));
        }
    }
    boosts
}

/// The opening line of the block gxserver adds under a Boosted message.
const NOTE_OPENING: &str =
    "The user added Boosts to this message. Do what each one asks as part of your answer:";

/// The note under a message for `boosts` (each its name and its prompt), `None` for none.
pub fn boost_note(boosts: &[(String, String)]) -> Option<String> {
    let lines: Vec<String> = boosts
        .iter()
        .filter(|(_, prompt)| !prompt.trim().is_empty())
        .map(|(label, prompt)| format!("- {label}: {}", prompt.trim().replace('\n', " ")))
        .collect();
    (!lines.is_empty()).then(|| format!("{NOTE_OPENING}\n{}", lines.join("\n")))
}

/// `text` as the agent gets it: the message, then a `<ghostex-system>` block with each Boost's
/// prompt (`prompt_of` gives a Boost's prompt by id: the edited one, the shipped one or the
/// user's; `None` for a Boost that is gone). Every chat hides that block
/// (`session::appended_notes::without_notes`), so even a phone with an older chat core draws only
/// the user's words. A message with no Boost, or a slash or shell command, is left as it is.
pub fn with_boosts(text: &str, prompt_of: impl Fn(&str) -> Option<String>) -> String {
    if text.trim_start().starts_with(['/', '!']) {
        return text.to_string();
    }
    let named: Vec<(String, String)> = boosts_in(text)
        .into_iter()
        .filter_map(|(id, label)| {
            let label = boost(&id).map_or(label, |boost| boost.label.to_string());
            Some((label, prompt_of(&id)?))
        })
        .collect();
    match boost_note(&named) {
        Some(note) => {
            use crate::session::appended_notes::{SYSTEM_CLOSE, SYSTEM_OPEN};
            format!(
                "{}\n\n{SYSTEM_OPEN}\n{note}\n{SYSTEM_CLOSE}",
                text.trim_end()
            )
        }
        None => text.to_string(),
    }
}

/// `text` without its Boost pills: what the message says, for a draft's title in the sidebar.
pub fn without_boost_links(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    for (range, _, _) in boost_links(text) {
        out.push_str(&text[cursor..range.start]);
        cursor = range.end;
    }
    out.push_str(&text[cursor..]);
    out
}

/// The draft with Boost `id` taken out when it is in it, or put at its end (as `label`) when it is
/// not.
pub fn toggle_boost(text: &str, id: &str, label: &str) -> String {
    let present: Vec<_> = boost_links(text)
        .into_iter()
        .filter(|(_, found, _)| found == canonical_id(id))
        .map(|(range, _, _)| range)
        .collect();
    if present.is_empty() {
        let id = canonical_id(id);
        let body = text.trim_end();
        return if body.is_empty() {
            format!("{} ", boost_link(id, label))
        } else {
            format!("{body} {} ", boost_link(id, label))
        };
    }
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    for range in present {
        let mut start = range.start;
        // The space that stood before the pill goes with it.
        if start > cursor && text[..start].ends_with(' ') {
            start -= 1;
        }
        out.push_str(&text[cursor..start]);
        cursor = range.end;
    }
    out.push_str(&text[cursor..]);
    if out.trim().is_empty() {
        String::new()
    } else {
        out
    }
}

/// What the chat remembers of the Boosts between frames.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BoostsState {
    /// The prompts the user edited, by Boost id, as gxserver last said.
    pub edited: HashMap<String, String>,
    /// Boosts that can't do anything on this computer now (the cloud box ones while no box service
    /// is connected), or that its older gxserver doesn't have: out of the menu and the picker.
    pub hidden: Vec<String>,
    /// The user's own Boosts, in their order.
    pub custom: Vec<CustomBoost>,
    /// Boosts are switched off in Settings > Boosts: no pill, no picker.
    pub off: bool,
    /// gxserver has answered, so the pill and the picker know what they offer.
    pub loaded: bool,
    /// The call in flight; an answer to another id is dropped.
    pub request: Option<u64>,
    /// The first read went out.
    pub started: bool,
    /// gxserver is older than Boosts: no pill, no reads.
    pub unsupported: bool,
    /// The menu's open tab, the one used last in this chat.
    pub tab: Option<String>,
    /// The name of a Boost Save as Boost is saving, for the toast once gxserver has it.
    pub saving: Option<String>,
}

impl BoostsState {
    /// The prompt the agent gets for Ghostex's `boost` now.
    pub fn prompt(&self, boost: &Boost) -> String {
        self.edited
            .get(boost.id)
            .filter(|prompt| !prompt.trim().is_empty())
            .cloned()
            .unwrap_or_else(|| boost.prompt.to_string())
    }

    /// Every Boost the menu, the picker and the hovers can show: Ghostex's, then the user's, each
    /// as `(id, label, icon, category, description, preview, prompt, edited)`.
    fn rows(&self) -> Vec<BoostView> {
        BOOSTS
            .iter()
            .filter(|boost| !self.hidden.iter().any(|id| id == boost.id))
            .map(|boost| BoostView {
                id: boost.id.to_string(),
                label: boost.label.to_string(),
                icon: boost.icon.to_string(),
                category: boost.category.to_string(),
                description: boost.description.to_string(),
                preview: boost.preview.to_string(),
                prompt: self.prompt(boost),
                edited: self.edited.contains_key(boost.id),
                custom: false,
            })
            .chain(self.custom.iter().map(|boost| BoostView {
                id: boost.id.clone(),
                label: boost.label.clone(),
                icon: if boost.icon.is_empty() {
                    CUSTOM_ICONS[0].to_string()
                } else {
                    boost.icon.clone()
                },
                category: "custom".to_string(),
                description: custom_description(&boost.prompt),
                preview: "custom".to_string(),
                prompt: boost.prompt.clone(),
                edited: false,
                custom: true,
            }))
            .collect()
    }
}

/// One Boost as the chat shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct BoostView {
    pub id: String,
    pub label: String,
    pub icon: String,
    pub category: String,
    pub description: String,
    pub preview: String,
    pub prompt: String,
    pub edited: bool,
    pub custom: bool,
}

/// A user's Boost's line in the menu: its prompt's start, cut at a word.
fn custom_description(prompt: &str) -> String {
    const MAX: usize = 110;
    let flat = prompt.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= MAX {
        return flat;
    }
    let cut: String = flat.chars().take(MAX).collect();
    let cut = cut.rsplit_once(' ').map_or(cut.as_str(), |(head, _)| head);
    format!("{}\u{2026}", cut.trim_end_matches([',', '.', ';', ':']))
}

/// The Boosts the `*` picker filters, from the chat's state: each `(id, label, description)`.
/// Empty while Boosts are off or gxserver has not answered.
pub fn picker_choices(state: &BoostsState) -> Vec<(String, String, String)> {
    if state.off || state.unsupported || !state.loaded {
        return Vec::new();
    }
    state
        .rows()
        .into_iter()
        .map(|row| (row.id, row.label, row.description))
        .collect()
}

/// The name of the menu tab a Boost sits in (`Show`, `Do`, `Work`), `Custom` for the user's own:
/// the `*` list's section labels.
pub fn tab_label_of(id: &str) -> &'static str {
    let category = boost(id).map_or("custom", |boost| boost.category);
    TABS.iter()
        .find(|(tab, _)| *tab == category)
        .map_or("Custom", |(_, label)| *label)
}

/// The Boosts whose name has a word starting with `query` (any case), in the menu's order; every
/// one for an empty query.
pub fn filter_choices<'a>(
    choices: &'a [(String, String, String)],
    query: &str,
) -> Vec<&'a (String, String, String)> {
    let query = query.to_lowercase();
    choices
        .iter()
        .filter(|(_, label, _)| {
            query.is_empty()
                || label
                    .to_lowercase()
                    .split(|character: char| !character.is_alphanumeric())
                    .any(|word| word.starts_with(&query))
        })
        .collect()
}

/// Whether a Boost menu row stays under the menu's filter field: every word of `query` (any case)
/// appears in the Boost's name or description. An empty query keeps every row.
///
/// CDXC:Boosts 2026-11-27 DECISION:
/// User: "when i open the boosts menu please show a text box up top that lets me type to filter to
/// reach a specific one". The menu's field filters every section at once (Show, Actions, Work,
/// Custom) on the name and the description, unlike the `*` picker's name-word prefix
/// ([`filter_choices`]), since the menu's rows show their descriptions.
pub fn menu_filter_matches(query: &str, label: &str, description: &str) -> bool {
    let label = label.to_lowercase();
    let description = description.to_lowercase();
    query
        .to_lowercase()
        .split_whitespace()
        .all(|word| label.contains(word) || description.contains(word))
}

fn read(state: &mut ChatState, request_id: u64, params: Value) -> Effect {
    state.extras.boosts.request = Some(request_id);
    state.extras.boosts.started = true;
    Effect::SendRpc {
        request_id,
        method: ChatRpcMethod::Boosts,
        params: Box::new(params),
    }
}

/// The first read, once the chat has started.
pub fn read_if_due(state: &mut ChatState, next_request_id: impl FnOnce() -> u64) -> Option<Effect> {
    let boosts = &state.extras.boosts;
    if boosts.started || boosts.unsupported || !state.core.controller_started {
        return None;
    }
    Some(read(state, next_request_id(), json!({ "op": "list" })))
}

/// The `*` picker opened: read the Boosts again, so it offers the user's Boosts made or renamed in
/// Settings > Boosts (or Save as Boost in another chat) since this chat started. The list shows the
/// Boosts this chat has now and fills in when the answer lands.
///
/// CDXC:Boosts 2026-11-21 WHY: gxserver sends no word when the Boosts change, and the chat read
/// them once at its start; only the Boost menu read them again, so a custom Boost made while a
/// chat was open never reached its `*` picker (user: "please also allow me to mention my custom
/// boosts using * right now that doesn't work").
pub fn read_for_picker(state: &mut ChatState) -> Option<Effect> {
    let boosts = &state.extras.boosts;
    if !boosts.started || boosts.unsupported || boosts.request.is_some() {
        return None;
    }
    let request_id = state.core.allocate_request_id();
    Some(read(state, request_id, json!({ "op": "list" })))
}

/// What the Boost pill is for: its hover text on the desktop and the line at the top of the
/// phone's Boosts sheet.
pub const MENU_PILL_HINT: &str = "Boosts add a one-click extra to your next message: a Live page, a chart, a browser run and more. Type * to pick one.";

/// Takes gxserver's `{boosts: [{id, prompt, edited, hidden?}], custom: [...], on}`.
fn apply_answer(state: &mut ChatState, result: &Value) {
    let boosts = &mut state.extras.boosts;
    boosts.edited = result
        .get("boosts")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|row| row.get("edited") == Some(&Value::Bool(true)))
        .filter_map(|row| {
            Some((
                row.get("id")?.as_str()?.to_string(),
                row.get("prompt")?.as_str()?.to_string(),
            ))
        })
        .collect();
    // A phone or another computer can be newer than this gxserver: a Boost its list doesn't name
    // has no prompt there, so it would be offered and then do nothing.
    let listed: Vec<(&str, bool)> = result
        .get("boosts")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|row| {
            let hidden = row.get("hidden") == Some(&Value::Bool(true));
            Some((row.get("id")?.as_str()?, hidden))
        })
        .collect();
    boosts.hidden = BOOSTS
        .iter()
        .filter(|boost| {
            listed
                .iter()
                .find(|(id, _)| *id == boost.id)
                .map_or(!listed.is_empty(), |(_, hidden)| *hidden)
        })
        .map(|boost| boost.id.to_string())
        .collect();
    boosts.custom = result
        .get("custom")
        .cloned()
        .and_then(|custom| serde_json::from_value(custom).ok())
        .unwrap_or_default();
    boosts.off = result.get("on") == Some(&Value::Bool(false));
    boosts.loaded = true;
}

/// Whether a refused Boosts read means the gxserver has no Boosts at all: it does not know
/// `/api/boosts` (`notFound`) or does not offer it to another computer (`forbidden`). Anything
/// else (the link not up yet, a timeout, a restart, an expired sign-in) is worth asking again.
///
/// CDXC:Boosts 2026-12-15 WHY:
/// User: "I'm trying to do * then write live page ... but nothing happens" in a chat whose session runs on another computer. Every failed first read used to mark the chat as talking to a gxserver without Boosts, for as long as the chat stayed open; a chat on a connected computer often starts before its link answers, so its Boost pill and `*` picker never came. Only a refusal that names the endpoint as missing ends the reads now; after any other failure typing `*` (or opening the Boost menu) asks again.
fn gxserver_has_no_boosts(code: Option<&str>) -> bool {
    matches!(code, Some("notFound" | "forbidden"))
}

/// An answer to a Boosts call, or `None` when it was not one.
pub fn settle_rpc(
    state: &mut ChatState,
    request_id: u64,
    outcome: &RpcOutcome,
) -> Option<Vec<Effect>> {
    if state.extras.boosts.request != Some(request_id) {
        return None;
    }
    state.core.claim_refusal();
    state.extras.boosts.request = None;
    match outcome {
        RpcOutcome::Ok { result } => {
            apply_answer(state, result);
            if let Some(label) = state.extras.boosts.saving.take() {
                state.core.request_publish();
                return Some(vec![Effect::Toast {
                    level: "info".to_string(),
                    message: format!(
                        "Boost saved. Find \"{label}\" under Custom in the Boost menu."
                    ),
                }]);
            }
        }
        // Save as Boost says why it could not; a read the gxserver refuses as unknown (an older
        // one has no `/api/boosts`) leaves the chat without Boosts, quietly.
        RpcOutcome::Err { code, message, .. } => {
            if state.extras.boosts.saving.take().is_some() {
                return Some(vec![Effect::Toast {
                    level: "error".to_string(),
                    message: crate::session::error_card::failure_toast_message(
                        "Boost not saved",
                        message,
                    ),
                }]);
            }
            if !state.extras.boosts.loaded && gxserver_has_no_boosts(code.as_deref()) {
                state.extras.boosts.unsupported = true;
            }
        }
    }
    state.core.request_publish();
    Some(Vec::new())
}

fn param<'a>(action: &'a UserAction, name: &str) -> Option<&'a str> {
    action.param(name).and_then(Value::as_str)
}

/// The Boost actions: `toggleBoost {id, text?}` (in or out of the draft; `text` is the chat box's
/// text when the renderer has it, else the core's copy), `setBoostTab {tab}`, `refreshBoosts`
/// (the menu opened: read the prompts and the user's Boosts again, which Settings may have changed).
pub fn handle(
    state: &mut ChatState,
    action: &UserAction,
    next_request_id: impl FnOnce() -> u64,
) -> Vec<Effect> {
    use crate::action::ActionKind;
    match action.kind {
        ActionKind::ToggleBoost => {
            let id = param(action, "id").unwrap_or_default();
            let Some(row) = state
                .extras
                .boosts
                .rows()
                .into_iter()
                .find(|row| row.id == id)
            else {
                return Vec::new();
            };
            let text = param(action, "text")
                .map(str::to_string)
                .unwrap_or_else(|| state.composer.text.clone());
            let content = toggle_boost(&text, &row.id, &row.label);
            let caret = content.encode_utf16().count();
            vec![Effect::SetComposerText {
                content,
                caret: Some(caret),
                from_history: false,
            }]
        }
        ActionKind::SetBoostTab => {
            let tab = param(action, "tab").unwrap_or_default();
            if TABS.iter().any(|(id, _)| *id == tab) {
                state.extras.boosts.tab = Some(tab.to_string());
                state.core.request_publish();
            }
            Vec::new()
        }
        ActionKind::RefreshBoosts => {
            if state.extras.boosts.request.is_some() || state.extras.boosts.unsupported {
                return Vec::new();
            }
            vec![read(state, next_request_id(), json!({ "op": "list" }))]
        }
        // The computer's renderers name it in Settings > Boosts instead; a phone saves it at once,
        // named by its first words.
        ActionKind::SaveAsBoost => {
            let text = param(action, "text").unwrap_or_default().trim().to_string();
            if text.is_empty() || state.extras.boosts.request.is_some() {
                return Vec::new();
            }
            let label: String = text
                .split_whitespace()
                .take(4)
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(40)
                .collect();
            state.extras.boosts.saving = Some(label.clone());
            vec![read(
                state,
                next_request_id(),
                json!({ "op": "addCustom", "label": label, "prompt": text }),
            )]
        }
        _ => Vec::new(),
    }
}

/// The words a Boost pill's hover shows: its prompt, then what a double click and a right click do.
pub fn pill_tooltip(prompt: &str) -> String {
    format!("{}\n\n{PILL_HINT}", prompt.trim())
}

/// The last line of a chat box Boost pill's hover.
pub const PILL_HINT: &str = "Double-click to expand \u{b7} Right-click for more";

/// The command type of a chat box Boost pill's right-click menu rows; the host adds the pill's
/// byte range in the draft (`start`, `end`) before it shows them.
pub const PILL_COMMAND: &str = "boostPill";

/// The Boost pill at `range` in `draft`, if `range` is exactly one `[label](boost:id)` link: its id.
fn pill_at(draft: &str, range: &std::ops::Range<usize>) -> Option<String> {
    boost_links(draft)
        .into_iter()
        .find(|(found, _, _)| found == range)
        .map(|(_, id, _)| id)
}

/// A Boost pill's double click (or Expand in its right-click menu) in the chat box: the pill at
/// `range` becomes `prompt` as ordinary text, so the user edits it for this message and the agent
/// gets it as typed, not as a Boost. Returns the new draft and the caret (UTF-16) after the text;
/// `None` when `range` is no longer a Boost pill or the prompt is empty.
///
/// CDXC:Boosts 2026-11-25 DECISION:
/// The user answered the expand page (Q4957 "inline"): "i want double click to expand it in place
/// please / also i want undo cmd + z to revert that / also i want right click on it to show other
/// options like edit for ex". Double click expands the pill in place into its prompt (this
/// message only; the saved Boost is untouched), Cmd+Z right after turns it back into the pill as
/// one undo step, and a right click offers Expand, Edit Boost (Settings > Boosts, what a double
/// click did before) and Remove. Chat box only: sent messages and the phone are unchanged.
/// Supersedes the 2026-11-20 "Double click to edit prompt".
pub fn expand_pill(
    draft: &str,
    range: std::ops::Range<usize>,
    prompt: &str,
) -> Option<(String, usize)> {
    pill_at(draft, &range)?;
    let prompt = prompt.trim();
    if prompt.is_empty() {
        return None;
    }
    let mut next = String::with_capacity(draft.len() + prompt.len());
    next.push_str(&draft[..range.start]);
    next.push_str(prompt);
    let caret = next.encode_utf16().count();
    next.push_str(&draft[range.end..]);
    Some((next, caret))
}

/// Remove in a Boost pill's right-click menu: the pill at `range` leaves the draft, with the one
/// space that followed it when nothing but a space or the start came before it. Returns the new
/// draft and the caret (UTF-16) where the pill was.
pub fn remove_pill(draft: &str, range: std::ops::Range<usize>) -> Option<(String, usize)> {
    pill_at(draft, &range)?;
    let before = &draft[..range.start];
    let mut end = range.end;
    if draft[end..].starts_with(' ') && (before.is_empty() || before.ends_with(char::is_whitespace))
    {
        end += 1;
    }
    let next = format!("{before}{}", &draft[end..]);
    Some((next, before.encode_utf16().count()))
}

/// A chat box Boost pill's right-click menu: Expand (off when the Boost has no prompt here, a
/// deleted Boost), Edit Boost and Remove, in the chat menus' row shape.
pub fn pill_menu_rows(id: &str, can_expand: bool) -> Vec<Value> {
    let row = |action: &str, icon: &str, label: &str| {
        json!({
            "command": { "action": action, "id": id, "type": PILL_COMMAND },
            "iconPath": icon,
            "label": label,
        })
    };
    let mut expand = row("expand", "titlebar/arrows-diagonal.svg", "Expand");
    if !can_expand {
        expand["disabled"] = json!(true);
    }
    vec![
        expand,
        row("edit", "titlebar/pencil.svg", "Edit Boost"),
        row("remove", "titlebar/trash.svg", "Remove"),
    ]
}

/// The Boost pill's id in the strip.
pub const BOOST_PILL: &str = "boost";

/// The `boosts` document key: `null` while there are no Boosts here (an older gxserver, no answer
/// yet, or Boosts switched off), else `{pill, tabs, tab, list}`:
/// - `pill`: the strip's Boost pill (`label`, `ariaLabel`, `hint`, `active` while the draft has a
///   Boost).
/// - `tabs`: `[{id, label, count}]`, Custom only once the user has a Boost of their own; `tab`
///   the open one.
/// - `list`: every Boost with `id`, `label`, `iconPath`, `category`, `description`, `preview`,
///   `prompt`, `edited`, `custom`, `tooltip` and `inDraft`.
pub fn document(state: &ChatState) -> Value {
    let boosts = &state.extras.boosts;
    if boosts.unsupported || boosts.off || !boosts.loaded {
        return Value::Null;
    }
    let in_draft: Vec<String> = boosts_in(&state.composer.text)
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    let rows = boosts.rows();
    let list: Vec<Value> = rows
        .iter()
        .map(|row| {
            json!({
                "id": row.id,
                "label": row.label,
                "iconPath": row.icon,
                "category": row.category,
                "description": row.description,
                "preview": row.preview,
                "edited": row.edited,
                "custom": row.custom,
                "tooltip": pill_tooltip(&row.prompt),
                "prompt": row.prompt,
                "inDraft": in_draft.contains(&row.id),
            })
        })
        .collect();
    let tabs: Vec<Value> = TABS
        .iter()
        .filter(|(id, _)| *id != "custom" || !boosts.custom.is_empty())
        .map(|(id, label)| {
            json!({
                "id": id,
                "label": label,
                "count": rows.iter().filter(|row| row.category == *id).count(),
            })
        })
        .collect();
    let tab = boosts
        .tab
        .clone()
        .filter(|tab| tabs.iter().any(|shown| shown["id"] == tab.as_str()))
        .unwrap_or_else(|| TABS[0].0.to_string());
    json!({
        "pill": {
            "id": BOOST_PILL,
            "label": "Boost",
            "ariaLabel": "Boosts: add one to your message",
            // The hover text and the line atop the phone's Boosts sheet (CDXC:ExplainGhostex
            // 2026-12-09 in document/panels.rs).
            "hint": MENU_PILL_HINT,
            "active": !in_draft.is_empty(),
        },
        "tabs": tabs,
        "tab": tab,
        "list": list,
    })
}

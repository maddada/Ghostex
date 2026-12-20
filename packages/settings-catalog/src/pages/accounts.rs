use crate::rows::{row, section, Page, Section};

pub(crate) fn page() -> Page {
    Page {
        id: "accounts",
        title: "Accounts",
        sections: vec![accounts(), agent_reads(), screen_sharing()],
    }
}

/// "What Ghostex reads", under Accounts > Privacy (CDXC:AgentDataAccess 2026-11-29
/// in server/src/agent_data_access.rs).
pub(crate) fn agent_reads() -> Section {
    section(
        "agentReads",
        "What Ghostex reads",
        vec![
            row("agentSignIns", "Claude and Codex sign-ins", "Allow Ghostex to read your Claude and Codex sign-ins to show your usage and limits, switch accounts at a limit, claim free limit resets, open Claude cloud sessions and use ChatGPT for voice. Don't allow turns those off; the rest of Ghostex keeps working."),
            row("readChatsOutsideGhostex", "Read chats from outside Ghostex", "Search by Prompt, Import Chats, session search and the Last 30 days chart also use the chats you had outside Ghostex. Off: only chats started in Ghostex."),
        ],
    )
}

fn screen_sharing() -> Section {
    section(
        "accounts-screen-sharing",
        "Broadcast privacy",
        vec![
            row("hideAccountEmails", "Hide emails", "Hide account email addresses in Accounts and account switchers. Find this in Accounts > Privacy."),
            row("screenshotMode", "Broadcast mode", "Hide emails, keys, IPs, hosts, pairing codes, account names and your home folder on screen while you stream, record or take screenshots, and cover web pages and the Code tab until you allow them. Agents still get the real text and Copy copies it. A Broadcasting pill shows while it is on. It syncs to your other computers and your phone. It can't catch everything: pictures, other apps and passwords that look like words still show. Find it in Accounts > Privacy."),
            row("broadcastAutoOn", "Turn on Broadcast mode automatically", "Broadcast mode turns on by itself while Ghostex shares this computer's screen or your phone records its screen, and off again when that stops. Off: only you turn it on. It syncs to your other computers and your phone. Find it in Accounts > Privacy."),
        ],
    )
}

pub(crate) fn accounts() -> Section {
    section(
        "accounts",
        "Configuration",
        vec![
            row("accounts", "Accounts, usage stats and automatic continuation", "Current CLI login, Claude cswap, Codex xswap, add account, Grok Build, Antigravity, Cursor and Copilot usage, reconnect, sign in again, use this account automatically, only when I pick it, or paused, update, reinstall or uninstall Claude Swap and Codex Swap, show usage in the sidebar, status lines, usage limits and resets (5h, 7d, Mo), session badges, account numbers, auto-switch, new sessions start on, when an account hits its limit, CLIProxyAPI hubs, tools, rules, error recovery and retry settings."),
            row("accountTitlebarUsage", "Account usage in the sidebar", "Show or hide usage stats for saved Claude, Codex, Grok Build, Cursor and Copilot accounts at the bottom of the desktop sidebar. Adding an account pins the usage there."),
            row("claudeFableFallbackToOpus", "Continue on Opus when Fable runs out", "When a Claude session on Fable hits its limit and no account with Auto-switch on has Fable usage left, Ghostex continues it on Opus, at the same effort, on an account that has room. It never picks an account set to manual only, and it stays on Opus until you pick Fable again."),
            row("claudeAutoRedeemExpiringResets", "Auto-redeem expiring Claude resets", "Ghostex automatically uses a banked Claude reset 5 minutes before it expires, so it isn't lost."),
            row("claudeAutoRedeemResetsAtLimit", "Also use expiring Claude resets at a limit", "When you hit a Claude usage limit and a banked reset expires within 24 hours, Ghostex automatically uses it right away instead of waiting for its last 5 minutes. Needs Auto-redeem expiring Claude resets."),
            row("codexAutoRedeemExpiringResets", "Auto-redeem expiring Codex resets", "Ghostex automatically uses a banked Codex reset 5 minutes before it expires, so it isn't lost."),
            row("codexAutoRedeemResetsAtLimit", "Also use expiring Codex resets at a limit", "When you hit a Codex usage limit and a banked reset expires within 24 hours, Ghostex automatically uses it right away instead of waiting for its last 5 minutes. Needs Auto-redeem expiring Codex resets."),
        ],
    )
}

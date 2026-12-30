use crate::rows::{row, section, Page, Section};

pub(crate) fn page() -> Page {
    Page {
        id: "accounts",
        title: "Accounts",
        sections: vec![accounts(), agent_reads()],
    }
}

/// "What Ghostex reads", a page behind Accounts' More rows (CDXC:AgentDataAccess 2026-11-29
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

pub(crate) fn accounts() -> Section {
    section(
        "accounts",
        "Configuration",
        vec![
            row("accounts", "Accounts, usage stats and automatic continuation", "Current CLI login, Claude cswap, Codex xswap, add account, Grok Build, Antigravity, Cursor and Copilot usage, reconnect, sign in again, use this account automatically, only when I pick it, or paused, update, reinstall or uninstall Claude Swap and Codex Swap, show usage in the sidebar, status lines, usage limits and resets (5h, 7d, Mo), session badges, account numbers, auto-switch, pause or resume an account, what needs you, new chats start on, new sessions start on, when an account hits its limit, CLIProxyAPI hubs, tools, rules, error recovery and retry settings."),
            row("accountTitlebarUsage", "Account usage in the sidebar", "Show or hide usage stats for saved Claude, Codex, Grok Build, Cursor and Copilot accounts at the bottom of the desktop sidebar. Adding an account pins the usage there."),
            row("grokWebLogins", "Grok Bot logins", "The Grok Bot logins the bar above the Grok Bot page switches between, each with its own sign-in. Add, rename and remove them here; removing one signs it out. Shown on this computer while the Grok Bot Embed extension is on."),
            row("claudeFableFallbackToOpus", "Continue on Opus when Fable runs out", "When a Claude session on Fable hits its limit and no account set to Automatically has Fable usage left, Ghostex continues it on Opus, at the same effort, on an account that has room. It never picks an account set to manual only, and it stays on Opus until you pick Fable again."),
            row("claudeAutoRedeemExpiringResets", "Auto-redeem expiring Claude resets", "Ghostex automatically uses a banked Claude reset 5 minutes before it expires, so it isn't lost."),
            row("claudeAutoRedeemResetsAtLimit", "Also use expiring Claude resets at a limit", "When you hit a Claude usage limit and a banked reset expires within 24 hours, Ghostex automatically uses it right away instead of waiting for its last 5 minutes. Needs Auto-redeem expiring Claude resets."),
            row("codexAutoRedeemExpiringResets", "Auto-redeem expiring Codex resets", "Ghostex automatically uses a banked Codex reset 5 minutes before it expires, so it isn't lost."),
            row("codexAutoRedeemResetsAtLimit", "Also use expiring Codex resets at a limit", "When you hit a Codex usage limit and a banked reset expires within 24 hours, Ghostex automatically uses it right away instead of waiting for its last 5 minutes. Needs Auto-redeem expiring Codex resets."),
        ],
    )
}

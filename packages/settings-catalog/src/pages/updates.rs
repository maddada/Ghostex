use crate::download_proxy::DOWNLOAD_PROXY_OPTIONS;
use crate::rows::{row, section, Page};
use crate::update_checks::UPDATE_CHECK_OPTIONS;

/// CDXC:Updates 2026-11-05 SEE-ALSO:
/// Settings > Updates (apps/desktop/src/app/window/settings_modal/tabs/updates/, the user's picks on
/// server/src/updates/mod.rs). The Updates and Up to date rows are keyed by UI ids so the search
/// and Ghostex Help can find them; Checking for updates holds the page's settings
/// (update_checks.rs).
pub(crate) fn page() -> Page {
    Page {
        id: "updates",
        title: "Updates",
        sections: vec![
            section(
                "updates",
                "Updates",
                vec![
                    row("updatesUpdateAll", "Update all", "Updates everything the shown machine lists that has an update (Update all computers, at the top, updates every connected computer): the agents you use, Claude Swap and Codex Swap, Fast Computer Use, SpaceO, the tools Ghostex installed, extensions, remote machines, the VS Code view and the Chromium runtime. Ghostex itself updates last and restarts once; your agents keep running, and each agent whose CLI changed restarts into the same chat once it finishes its turn."),
                    row("updatesAutoUpdate", "Auto-update", "A switch on each card, off by default: Ghostex installs that item's updates by itself, only while it isn't in use (an agent while none of its sessions is working, the other tools while no agent is working, Ghostex itself while you're away and no agent is working), once a check finds them. On Ghostex's own card it is Keep this machine up to date."),
                    row("updatesCheckNow", "Check now", "Checks everything for a newer version now (Ghostex, agents, tools and extensions), whatever Checking for updates says."),
                ],
            ),
            section(
                "upToDate",
                "Up to date",
                vec![row("updatesUpToDate", "Up to date", "Everything already current, and the agents Ghostex can't read the version of, with a button that runs their own updater.")],
            ),
            section(
                "thisVersion",
                "This version",
                vec![
                    row("updatesWhatsNew", "What's New", "Opens what this version of Ghostex brought, on this computer: pictures, a short summary and the full changelog, with arrows to the versions before it. After an update the same window opens by itself once in Flow; Classic and Bots mode show a blue What's New button instead."),
                    row("updatesDowngrade", "Downgrade", "Goes back to one of the five versions before this one when something isn't working right. You say what is broken first, which becomes a public issue on GitHub, then pick the version; Ghostex copies your data, installs it and restarts by itself. Chats and projects stay."),
                ],
            ),
            section(
                "releaseNotes",
                "Release notes",
                vec![row("updatesReleaseNotes", "Release notes on GitHub", "Opens the GitHub page where every version of Ghostex lists what changed (Open GitHub).")],
            ),
            section(
                "checking",
                "Checking for updates",
                vec![
                    row("updatesCheckGhostex", "Ghostex", "How often Ghostex looks for a new version of itself on its own: every 15 minutes, 30 minutes, hour or day, or Only on Check now.").options(UPDATE_CHECK_OPTIONS),
                    row("updatesCheckAgents", "Agents", "How often Ghostex checks the agents turned on in Settings > Agents for updates. Agents you turned off are never checked, not even for their version.").options(UPDATE_CHECK_OPTIONS),
                    row("updatesCheckTools", "Tools", "How often Ghostex checks what it installed for you (account switchers, tools such as uv, the Easy Connect helper) for updates.").options(UPDATE_CHECK_OPTIONS),
                    row("updatesCheckExtensions", "Extensions", "How often Ghostex checks your extensions for updates.").options(UPDATE_CHECK_OPTIONS),
                ],
            ),
            section(
                "downloads",
                "Downloads",
                vec![
                    row("downloadProxy", "Download proxy", "The proxy Ghostex uses to download language files, Collab, the Easy Connect helper and extensions from GitHub. Computer's proxy variables uses HTTPS_PROXY and skips the hosts in NO_PROXY. This address sends every download through the address you type, even when NO_PROXY lists GitHub. Off connects directly. Default: Computer's proxy variables.").options(DOWNLOAD_PROXY_OPTIONS),
                    row("downloadProxyUrl", "Proxy address", "The proxy downloads go through when Download proxy is This address, such as http://127.0.0.1:3067."),
                ],
            ),
        ],
    }
}

use crate::rows::{row, section, Page, Section};

/// Settings › Connectors (the Connectors Hub: By app, By account, Sign-ins and Rules), shown only
/// while its switch in Settings > Extensions > Experimental is on.
pub(crate) fn page() -> Page {
    Page {
        id: "connectors",
        title: "Connectors",
        sections: vec![
            map(),
            services(),
            composio(),
            executor(),
            cli_sign_ins(),
            rules(),
        ],
    }
}

pub(crate) fn map() -> Section {
    section(
        "map",
        "By app",
        vec![
            row(
                "connectorsMap",
                "By app and By account",
                "Open an app to see who can use it. Switch to By account for one agent or Compare all for the full connectors map. A Claude login with its own claude.ai connection skips the shared copy.",
            ),
            row(
                "connectorsFoundInAgents",
                "Agent settings",
                "The MCP servers in Claude's, Codex's, OpenCode's, Antigravity's and Grok Build's own settings, with Move to hub to connect the service once for every agent.",
            ),
        ],
    )
}

pub(crate) fn services() -> Section {
    section(
        "services",
        "Manage connections",
        vec![
            row(
                "connectorsConnectService",
                "Add app",
                "Connect a service like Linear, Notion, Slack or GitHub. Each app shows the recommended setup. Manage connections lists shared services, including custom MCP servers.",
            ),
            row(
                "composioApps",
                "Composio apps",
                "Connect Discord, Gmail, Google Calendar, Slack, Notion, GitHub, Linear and more apps for a workspace's agents.",
            ),
            row(
                "executorApps",
                "Executor apps",
                "The apps the Executor CLI reaches; add apps and their accounts in Executor itself.",
            ),
        ],
    )
}

pub(crate) fn composio() -> Section {
    section(
        "composio",
        "Composio",
        vec![
            row(
                "composioSignIn",
                "Composio sign-in",
                "Lets agents use apps like Discord, Gmail and Slack for you. Sign in once in your browser, then choose Add app under By app.",
            ),
        ],
    )
}

pub(crate) fn executor() -> Section {
    section(
        "executor",
        "Executor",
        vec![
            row(
                "executorCli",
                "Executor CLI",
                "Set up your tools once and every agent can use them, so switching between Claude, Codex and others keeps your tools. Install the CLI, sign in to executor.sh or a self-hosted Executor, pick This computer for a Local Executor without a sign-in, or sign out.",
            ),
            row(
                "executorOldApps",
                "Apps on the old Executor",
                "The apps Ghostex's own Executor had, listed until you remove their data or 30 days pass; add them again in Executor.",
            ),
        ],
    )
}

pub(crate) fn rules() -> Section {
    section(
        "rules",
        "When agents change something",
        vec![
            row(
                "connectorRulesDefault",
                "Ask, Allow or Never",
                "What a workspace does before an agent sends, posts, creates, changes or deletes something through a connector: ask on a card, allow it, or never run it.",
            ),
            row(
                "connectorRulesTools",
                "Rules for one tool",
                "The tools set to always allow or never run, for example after Always allow on a card.",
            ),
        ],
    )
}

pub(crate) fn cli_sign_ins() -> Section {
    section(
        "cli",
        "Command-line sign-ins",
        vec![row(
            "connectorCliSignIns",
            "GitHub CLI and Google Workspace CLI",
            "Each workspace's own gh and gws sign-in, which agents started there use.",
        )],
    )
}

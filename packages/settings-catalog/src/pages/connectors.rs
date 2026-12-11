use crate::rows::{row, section, Page, Section};

/// Settings › Connectors (the Connectors Hub: Map, Services, Sources and Rules tabs), shown only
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
        "Map",
        vec![
            row(
                "connectorsMap",
                "Connectors map",
                "Which services each agent account reaches in each workspace, and how: through the hub, as a Claude login's own claude.ai connector, or from the agent's own MCP settings. Services that reach an agent two ways are marked 2 ways.",
            ),
            row(
                "connectorsFoundInAgents",
                "Found in your agents",
                "The MCP servers in Claude's, Codex's, OpenCode's, Antigravity's and Grok Build's own settings, with Move to hub to connect the service once for every agent.",
            ),
        ],
    )
}

pub(crate) fn services() -> Section {
    section(
        "services",
        "Services",
        vec![
            row(
                "connectorsConnectService",
                "Connect a service",
                "Connect Linear, Notion, Atlassian, Sentry or any MCP server once for every agent in a workspace, each by its own sign-in and a name of your choosing, so two connections to one service stay apart. Slack, GitHub and apps without a server of their own show the way that works for them.",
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
                "Lets agents use apps like Discord, Gmail and Slack for you. Sign in once in your browser, then pick the apps on Services.",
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

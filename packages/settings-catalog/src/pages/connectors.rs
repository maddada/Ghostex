use crate::rows::{row, section, Page, Section};

/// Settings › Connectors (the Connectors Hub: a home list of the apps agents can use, with an app's,
/// an agent's, the sign-ins' and the rules' own views), shown only while its switch in Settings >
/// Extensions > Experimental is on.
pub(crate) fn page() -> Page {
    Page {
        id: "connectors",
        title: "Connectors",
        sections: vec![
            map(),
            services(),
            start(),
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
        "Apps your agents use",
        vec![
            row(
                "connectorsMap",
                "Shared with all agents and Built into your agents",
                "The apps every agent gets, then each agent with the connectors and servers it has in its own settings. Open an app or an agent to see who can use what. An agent's own copy of an app loads next to the shared one.",
            ),
            row(
                "connectorsFoundInAgents",
                "Agents' own settings",
                "The MCP servers in Claude's, Codex's, OpenCode's, Antigravity's and Grok Build's own settings, with Share with all agents to connect the service once for every agent.",
            ),
        ],
    )
}

pub(crate) fn services() -> Section {
    section(
        "services",
        "Connect app",
        vec![
            row(
                "connectorsConnectService",
                "Connect app",
                "Connect a service like Linear, Notion, Slack or GitHub. Each app shows the recommended setup, and apps already shared say Added. Any MCP server can be added by its address.",
            ),
            row(
                "composioApps",
                "Composio apps",
                "Connect Discord, Gmail, Google Calendar, Slack, Notion, GitHub, Linear and more apps for a workspace's agents. Disconnect one from its page under Shared with all agents.",
            ),
            row(
                "executorApps",
                "Executor apps",
                "The apps the Executor CLI reaches, under Sign-ins; add apps and their accounts in Executor itself.",
            ),
        ],
    )
}

pub(crate) fn start() -> Section {
    section(
        "start",
        "When connectors start",
        vec![
            row(
                "connectorsStartWhenUsed",
                "Start connectors only when used",
                "Many connectors are programs that start with every chat and stay in memory until it closes. With this on, each one starts the first time an agent uses it and stops after 10 minutes without use, so many open chats take much less memory. Agents see all their tools from the start.\n\nFor Claude and Codex chats on this computer, from the next time each one starts. Connectors on the web don't take memory here and stay as they are.",
            ),
            row(
                "connectorsStartWithEveryChat",
                "Start this one when used or with every chat",
                "With every chat suits a connector that has to be ready before it is used, or that should keep something open while nobody uses it, like a browser window.",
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
                "Lets agents use apps like Discord, Gmail and Slack for you. Sign in once in your browser, then choose Connect app.",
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
                "Allowed apps and tools",
                "What agents may do without asking, app by app: everything in an app, or single tools, for example after Always allow on a card. Take any of it back here.",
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

//! The services the Connect dialog offers, each with the way Ghostex recommends connecting it:
//! the service's own remote MCP server with a browser sign-in on the hub, the gh sign-in, Composio,
//! or (Slack) the agents' own connectors or Composio.

use serde_json::{json, Value};

/// How the Connect dialog connects a service.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Path {
    /// The service's own remote MCP server, signed in once on the hub.
    Server,
    /// The workspace's gh sign-in (Sources), which every agent's terminal uses.
    Gh,
    /// An app in the workspace's Composio.
    Composio,
    /// Slack: each agent's own Slack connector, or Composio (decision 4).
    Slack,
    /// Any other remote MCP server, by its address.
    Custom,
}

impl Path {
    fn id(self) -> &'static str {
        match self {
            Path::Server => "server",
            Path::Gh => "gh",
            Path::Composio => "composio",
            Path::Slack => "slack",
            Path::Custom => "custom",
        }
    }
}

pub(crate) struct KnownService {
    pub(crate) id: &'static str,
    pub(crate) name: &'static str,
    pub(crate) path: Path,
    /// The official remote MCP server (Streamable HTTP), for `Path::Server`.
    pub(crate) url: Option<&'static str>,
    /// The Composio toolkit, for `Path::Composio` and Slack's second way.
    pub(crate) composio_app: Option<&'static str>,
    /// One line: why this way.
    pub(crate) why: &'static str,
}

/// The Connect dialog's list, in the order it shows them; "Custom MCP server" is last.
///
/// CDXC:Connectors 2026-12-11 DECISION:
/// User (Connectors Hub, Q1099), on Slack: "we just tell the user to connect their codex/antigravity/claude to their company using the slack connector from there. composio could also be a good option that's shared among many tools in case the user is able to install it on that slack workspace (if they are admin or can ask admin to accept for example and if they dont want to configure the slack connector multiple times)". So Slack has no Ghostex Slack app and no server sign-in here: the dialog explains the agents' own Slack connectors and offers Composio. (Slack's own MCP server only lets Marketplace or company-made apps sign in, and has no open registration.)
///
/// CDXC:Connectors 2026-12-11 WHY:
/// GitHub's remote server needs an app each host registers with GitHub (no open sign-in), and Ghostex already signs the workspace's gh in for every agent, so GitHub goes there. Figma lets only the apps in its catalog sign in, so it goes to Composio, as do services with no official server (Gmail, Google Calendar, Google Drive, Discord, Telegram). Checked on 2026-12-11 against each service's MCP docs.
pub(crate) const KNOWN_SERVICES: &[KnownService] = &[
    KnownService {
        id: "linear",
        name: "Linear",
        path: Path::Server,
        url: Some("https://mcp.linear.app/mcp"),
        composio_app: Some("linear"),
        why: "Sign in directly with Linear once to share it with this workspace.",
    },
    KnownService {
        id: "notion",
        name: "Notion",
        path: Path::Server,
        url: Some("https://mcp.notion.com/mcp"),
        composio_app: Some("notion"),
        why: "Sign in directly with Notion. Your Notion admin may need to allow the connection.",
    },
    KnownService {
        id: "atlassian",
        name: "Atlassian",
        path: Path::Server,
        url: Some("https://mcp.atlassian.com/v1/mcp"),
        composio_app: Some("jira"),
        why: "Sign in directly with Atlassian to connect Jira and Confluence together.",
    },
    KnownService {
        id: "sentry",
        name: "Sentry",
        path: Path::Server,
        url: Some("https://mcp.sentry.dev/mcp"),
        composio_app: Some("sentry"),
        why: "Sign in directly with Sentry once to share it with this workspace.",
    },
    KnownService {
        id: "supabase",
        name: "Supabase",
        path: Path::Server,
        url: Some("https://mcp.supabase.com/mcp"),
        composio_app: Some("supabase"),
        why: "Sign in directly with Supabase once to share it with this workspace.",
    },
    KnownService {
        id: "vercel",
        name: "Vercel",
        // Vercel's server takes only reviewed apps or apps with a published client metadata
        // document (signin.rs CLIENT_METADATA_URL); move it to `Path::Server` once that is live.
        path: Path::Composio,
        url: Some("https://mcp.vercel.com"),
        composio_app: Some("vercel"),
        why: "Use Composio because Vercel limits direct connections to approved apps.",
    },
    KnownService {
        id: "stripe",
        name: "Stripe",
        path: Path::Server,
        url: Some("https://mcp.stripe.com"),
        composio_app: Some("stripe"),
        why: "Sign in directly with Stripe once to share it with this workspace.",
    },
    KnownService {
        id: "github",
        name: "GitHub",
        path: Path::Gh,
        url: None,
        composio_app: Some("github"),
        why: "Sign in to the GitHub CLI once and every agent in this workspace uses it.",
    },
    KnownService {
        id: "slack",
        name: "Slack",
        path: Path::Slack,
        url: None,
        composio_app: Some("slack"),
        why: "Connect Slack in each agent's own settings, or once through Composio if your Slack admin approves it.",
    },
    KnownService {
        id: "figma",
        name: "Figma",
        path: Path::Composio,
        url: None,
        composio_app: Some("figma"),
        why: "Use Composio because Figma limits direct connections to approved apps.",
    },
    KnownService {
        id: "gmail",
        name: "Gmail",
        path: Path::Composio,
        url: None,
        composio_app: Some("gmail"),
        why: "Connect Gmail through Composio to share it with this workspace.",
    },
    KnownService {
        id: "googlecalendar",
        name: "Google Calendar",
        path: Path::Composio,
        url: None,
        composio_app: Some("googlecalendar"),
        why: "Connect Google Calendar through Composio to share it with this workspace.",
    },
    KnownService {
        id: "googledrive",
        name: "Google Drive",
        path: Path::Composio,
        url: None,
        composio_app: Some("googledrive"),
        why: "Connect Google Drive through Composio to share it with this workspace.",
    },
    KnownService {
        id: "outlook",
        name: "Outlook",
        path: Path::Composio,
        url: None,
        composio_app: Some("outlook"),
        why: "Connect Outlook through Composio to share it with this workspace.",
    },
    KnownService {
        id: "discord",
        name: "Discord",
        path: Path::Composio,
        url: None,
        composio_app: Some("discord"),
        why: "Connect Discord through Composio to share it with this workspace.",
    },
    KnownService {
        id: "telegram",
        name: "Telegram",
        path: Path::Composio,
        url: None,
        composio_app: Some("telegram"),
        why: "Connect Telegram through Composio to share it with this workspace.",
    },
    KnownService {
        id: "custom",
        name: "Custom MCP server",
        path: Path::Custom,
        url: None,
        composio_app: None,
        why: "Any remote MCP server, by its address. Ghostex signs in in your browser when it asks.",
    },
];

/// A known service by its id or name, any case.
pub(crate) fn find(service: &str) -> Option<&'static KnownService> {
    let key = super::super::map::service_key(service);
    KNOWN_SERVICES
        .iter()
        .find(|known| known.id == key || super::super::map::service_key(known.name) == key)
}

/// The known service whose server lives at `url`.
pub(crate) fn find_by_url(url: &str) -> Option<&'static KnownService> {
    let host = url::Url::parse(url).ok()?.host_str()?.to_ascii_lowercase();
    KNOWN_SERVICES.iter().find(|known| {
        known
            .url
            .and_then(|url| url::Url::parse(url).ok())
            .and_then(|url| url.host_str().map(str::to_ascii_lowercase))
            .is_some_and(|known_host| known_host == host)
    })
}

/// The list as `/api/readConnectors` gives it (`serverCatalog`).
pub(crate) fn catalog_json() -> Vec<Value> {
    KNOWN_SERVICES
        .iter()
        .map(|known| {
            json!({
                "id": known.id,
                "name": known.name,
                "path": known.path.id(),
                "url": known.url,
                "composioApp": known.composio_app,
                "why": known.why,
            })
        })
        .collect()
}

/// The Connect dialog's id for a service the hub signs in to on its own server.
pub(crate) fn own_server_service(service: &str) -> Option<&'static str> {
    find(service)
        .filter(|known| known.path == Path::Server)
        .map(|known| known.id)
}

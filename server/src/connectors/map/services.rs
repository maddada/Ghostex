//! One name per service, whichever way it is reached: a Composio toolkit slug (`googlecalendar`), a
//! claude.ai connector's name (`Google Calendar`), an Executor app slug, or an MCP server an agent's
//! own settings hold (its name, its address or the package it runs), so the map can line them up
//! and say when one service reaches an agent two ways.

/// The service key for a name or slug: lowercase letters and digits only, with the few names that
/// differ between Composio and claude.ai brought together.
pub(crate) fn service_key(name: &str) -> String {
    let key: String = name
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect();
    match key.as_str() {
        "googlemail" => "gmail".to_string(),
        "gcal" | "calendar" => "googlecalendar".to_string(),
        "gdrive" | "drive" => "googledrive".to_string(),
        "jira" | "confluence" | "atlassianrovo" => "atlassian".to_string(),
        "githubcopilot" => "github".to_string(),
        other => other.to_string(),
    }
}

/// Hosts of the services' official remote MCP servers.
const KNOWN_HOSTS: &[(&str, &str)] = &[
    ("mcp.linear.app", "linear"),
    ("mcp.notion.com", "notion"),
    ("mcp.slack.com", "slack"),
    ("api.githubcopilot.com", "github"),
    ("mcp.atlassian.com", "atlassian"),
    ("mcp.sentry.dev", "sentry"),
    ("mcp.figma.com", "figma"),
    ("mcp.stripe.com", "stripe"),
    ("mcp.asana.com", "asana"),
    ("mcp.supabase.com", "supabase"),
    ("mcp.vercel.com", "vercel"),
    ("mcp.posthog.com", "posthog"),
    ("mcp.hubspot.com", "hubspot"),
    ("mcp.intercom.com", "intercom"),
    ("mcp.paypal.com", "paypal"),
    ("mcp.cloudflare.com", "cloudflare"),
    ("mcp.canva.com", "canva"),
    ("mcp.zapier.com", "zapier"),
];

/// Words in a local server's command or package that name its service.
const KNOWN_PACKAGES: &[(&str, &str)] = &[
    ("notion", "notion"),
    ("linear", "linear"),
    ("slack", "slack"),
    ("github", "github"),
    ("gmail", "gmail"),
    ("google-calendar", "googlecalendar"),
    ("gdrive", "googledrive"),
    ("atlassian", "atlassian"),
    ("jira", "atlassian"),
    ("sentry", "sentry"),
    ("figma", "figma"),
    ("stripe", "stripe"),
    ("asana", "asana"),
    ("supabase", "supabase"),
    ("posthog", "posthog"),
];

/// Services a hub source can hold for every agent: the official remote servers above and
/// Composio's common apps. An agent's own server for one of these can move to the hub; a local
/// tool (a file browser, a test runner) has nowhere to go.
pub(crate) fn hub_can_hold(service: &str) -> bool {
    KNOWN_HOSTS.iter().any(|(_, known)| *known == service)
        || super::super::composio::SUGGESTED_APPS.contains(&service)
        || matches!(
            service,
            "gmail" | "googlecalendar" | "googledrive" | "googlesheets" | "googledocs" | "outlook"
        )
}

/// The service an MCP server is for: its address's host when known, else a known word in what it
/// runs, else its own name in the agent's settings.
pub(crate) fn server_service(name: &str, url: Option<&str>, command: &[String]) -> String {
    if let Some(host) = url
        .and_then(|url| url::Url::parse(url).ok())
        .and_then(|url| url.host_str().map(str::to_ascii_lowercase))
    {
        if let Some((_, service)) = KNOWN_HOSTS
            .iter()
            .find(|(known, _)| host == *known || host.ends_with(&format!(".{known}")))
        {
            return service.to_string();
        }
    }
    let ran = command.join(" ").to_ascii_lowercase();
    if let Some((_, service)) = KNOWN_PACKAGES.iter().find(|(word, _)| ran.contains(word)) {
        return service.to_string();
    }
    let lower = name.to_ascii_lowercase();
    let trimmed = ["-mcp-server", "_mcp_server", "-mcp", "_mcp", "mcp-", "mcp_"]
        .iter()
        .fold(lower, |name, part| name.replace(part, ""));
    service_key(&trimmed)
}

/// A service's name as people say it.
pub(crate) fn service_name(service: &str, fallback: &str) -> String {
    match service {
        "atlassian" => "Atlassian (Jira, Confluence)".to_string(),
        "googleworkspace" => "Google Workspace".to_string(),
        // A name that already says it with capitals ("Google Calendar", "PostHog").
        _ if service_key(fallback) == service && fallback.chars().any(char::is_uppercase) => {
            fallback.trim().to_string()
        }
        _ => super::super::composio::pretty_name(service),
    }
}

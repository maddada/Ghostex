//! The few words a permission card goes by in the Inbox and in its head ("Doop: create components").
//! The card itself still says the whole of it.

use super::whole_app::ToolFacts;

/// What asks: a tool's own name, without the app its label names too.
fn tool_name(label: &str) -> &str {
    let end = [" in ", " ("]
        .iter()
        .filter_map(|part| label.find(part))
        .min()
        .unwrap_or(label.len());
    &label[..end]
}

/// The app an Executor label names (`<tool> in <app> (app <id>)`).
fn app_in(label: &str) -> Option<&str> {
    let (_, app) = label.split_once(" in ")?;
    Some(app.split_once(" (app ").map_or(app, |(name, _)| name))
}

/// The user's own name for a server they added by its address ("127.0.0.1 · Doop"); a service's
/// name stays ("Slack · Work").
fn short_app(name: &str) -> &str {
    match name.split_once(" · ") {
        Some((address, own)) if address.contains(['.', ':']) || address == "localhost" => own,
        _ => name,
    }
}

/// The title of a card for calls of `tools`, whose `labels` name them.
pub(super) fn of_tools(provider: &str, tools: &[ToolFacts], labels: &[String]) -> String {
    let Some(first) = labels.first() else {
        return provider.to_string();
    };
    let app = (tools.first())
        .and_then(|tool| tool.app.as_ref())
        .map(|app| app.name.as_str())
        .or_else(|| app_in(first))
        .unwrap_or(provider);
    let (app, tool) = (short_app(app), tool_name(first).replace('_', " "));
    match labels.len() - 1 {
        0 => format!("{app}: {tool}"),
        more => format!("{app}: {tool} and {more} more"),
    }
}

/// The title of a card for a program, naming its app when all it uses is one: `any_tool_of` names
/// the apps it may use any tool of, which have no tools listed.
pub(super) fn of_program(tools: &[ToolFacts], any_tool_of: &[String]) -> String {
    let mut apps = tools.iter().map(|tool| tool.app.as_ref());
    let one = apps
        .next()
        .flatten()
        .filter(|_| any_tool_of.is_empty())
        .filter(|app| apps.all(|other| other.is_some_and(|other| other.key == app.key)));
    let name = one.map_or("Executor", |app| short_app(&app.name));
    format!("{name}: run a program")
}

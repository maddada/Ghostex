//! Models in the `@` list: every model of the agents turned on in Settings > Agents, under a
//! heading per agent after the project files, and the pill a pick puts in the chat box.
//!
//! CDXC:SessionChat 2026-12-03 DECISION:
//! User (note: "List all the available models to the user in that list grouped by the agent (claude, pi, opencode etc)"; build page Q5824 "headers": "A heading per agent. Each agent's logo and name as a small heading, its models under it."). The `@` list shows the files first, then each agent's models under a heading with the agent's logo and name, in Settings > Agents order, from the same lists the model menu shows (`pickers.catalogs`, which keeps only the agents that are on). Typing after `@` narrows both. A pick puts a model pill in the chat box (`[Sonnet 5.5](model:claude/claude-sonnet-5-5)`), and the agent receives it as plain words, "Sonnet 5.5 (Claude)" ([`as_text`], run by `expand_held_pills` on every send).
//! CDXC:SessionChat 2026-12-03 DECISION:
//! User (Q5937): "Claude Code so it's clear cuz we can sometimes have same claude model as part of grok build for example". Claude's models are named after Claude Code, both in their `@` heading and in what the agent receives: "Sonnet 5.5 (Claude Code)". Supersedes "(Claude)" above. The model menu's own heading is unchanged.
//! SEE-ALSO: composer/suggestions.rs (the rows and their headings), composer/reference_pills.rs (`ReferenceKind::Model`), apps/desktop/src/app/native_chat/ (the heading's logo and the pill).

use serde::{Deserialize, Serialize};

use ghostex_gx_protocol::agent_presets::{NEON_HUB_AGENT_ID, NEON_HUB_ICON, NEON_HUB_NAME};

use crate::menus::picker::agent_tabs;
use crate::menus::picker::model_menu::{model_menu_entries, ModelMenuEntries};
use crate::menus::picker::model_picker::ModelPickerProvider;
use crate::state::ChatState;

/// A model pill's link destination starts with this.
pub const MODEL_LINK_SCHEME: &str = "model:";

/// One model the `@` list can offer.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelMention {
    /// The model family's wire id (`claude`, `opencode`), or `neon-hub`.
    pub provider: String,
    /// The agent's logo id, drawn in its heading.
    pub icon: String,
    /// The agent's name, its heading.
    pub agent_name: String,
    pub value: String,
    pub label: String,
}

/// Every model the `@` list offers, agent by agent in Settings > Agents order. Neon Hub's own
/// heading, with the gateway's models, follows OpenCode's, and stands alone while OpenCode is off.
pub fn model_mentions(state: &ChatState) -> Vec<ModelMention> {
    let entries = model_menu_entries(&state.pickers.catalogs);
    let opencode = agent_tabs::opencode_agents(state);
    let mut mentions = Vec::new();
    for provider in agent_tabs::provider_order(state) {
        let runs_opencode = provider == ModelPickerProvider::OpenCode;
        if !(runs_opencode && opencode.only_neon_hub()) {
            mentions.extend(mentions_of(&entries, provider, provider.as_str()));
        }
        if runs_opencode && opencode.neon_hub {
            let offered = agent_tabs::offered_entries(&entries, Some(NEON_HUB_AGENT_ID));
            mentions.extend(mentions_of(&offered, provider, NEON_HUB_AGENT_ID));
        }
    }
    mentions
}

fn mentions_of(
    entries: &ModelMenuEntries,
    provider: ModelPickerProvider,
    wire: &str,
) -> Vec<ModelMention> {
    entries
        .get(provider.as_str())
        .into_iter()
        .flatten()
        .map(|entry| ModelMention {
            provider: wire.to_string(),
            icon: entry.icon.clone(),
            agent_name: mention_agent_name(provider, &entry.agent_name),
            value: entry.value.clone(),
            label: entry.label.clone(),
        })
        .collect()
}

/// The agent's name in the `@` list and in what the agent receives: Claude Code for Claude's
/// models (Q5937), the model menu's name for the rest.
fn mention_agent_name(provider: ModelPickerProvider, menu_name: &str) -> String {
    if provider == ModelPickerProvider::Claude {
        CLAUDE_MENTION_NAME.to_string()
    } else {
        menu_name.to_string()
    }
}

/// Claude's models' agent, named so they read apart from the same models under another agent.
const CLAUDE_MENTION_NAME: &str = "Claude Code";

/// The models whose name, id or agent holds the query, case aside; every one for an empty query.
pub fn filter_model_mentions(models: &[ModelMention], query: &str) -> Vec<ModelMention> {
    let query = query.trim().to_lowercase();
    models
        .iter()
        .filter(|model| {
            query.is_empty()
                || model.label.to_lowercase().contains(&query)
                || model.value.to_lowercase().contains(&query)
                || model.agent_name.to_lowercase().contains(&query)
        })
        .cloned()
        .collect()
}

/// The pill a pick writes: `[label](model:provider/value)`.
pub fn model_link(model: &ModelMention) -> String {
    let label = model
        .label
        .replace('\\', "\\\\")
        .replace('[', "\\[")
        .replace(']', "\\]");
    let value = model.value.replace(' ', "%20").replace(')', "%29");
    format!("[{label}]({MODEL_LINK_SCHEME}{}/{value})", model.provider)
}

/// Whether a link destination is a model pill's.
pub fn is_model_href(href: &str) -> bool {
    href.trim()
        .strip_prefix(MODEL_LINK_SCHEME)
        .is_some_and(|rest| {
            rest.split_once('/')
                .is_some_and(|(provider, _)| !provider.is_empty())
        })
}

/// The agent's name a model pill's link names, by its model family.
fn agent_name_of_href(href: &str) -> Option<String> {
    let (provider, _) = href
        .trim()
        .strip_prefix(MODEL_LINK_SCHEME)?
        .split_once('/')?;
    if provider == NEON_HUB_AGENT_ID {
        return Some(NEON_HUB_NAME.to_string());
    }
    let provider = ModelPickerProvider::from_wire(provider)?;
    Some(mention_agent_name(
        provider,
        crate::menus::picker::agents::picker_agent(provider).name,
    ))
}

/// The logo of the agent a model pill's link names, for the pill's icon.
pub fn icon_of_href(href: &str) -> Option<&'static str> {
    let (provider, _) = href
        .trim()
        .strip_prefix(MODEL_LINK_SCHEME)?
        .split_once('/')?;
    if provider == NEON_HUB_AGENT_ID {
        return Some(NEON_HUB_ICON);
    }
    let provider = ModelPickerProvider::from_wire(provider)?;
    Some(crate::menus::picker::agents::picker_agent(provider).icon)
}

/// What the agent receives for a model pill: its name and its agent, "Sonnet 5.5 (Claude Code)".
pub fn sent_text(label: &str, href: &str) -> String {
    match agent_name_of_href(href) {
        Some(agent) => format!("{label} ({agent})"),
        None => label.to_string(),
    }
}

/// `text` with every model pill written out as [`sent_text`].
pub fn as_text(text: &str) -> String {
    if !text.contains(&format!("]({MODEL_LINK_SCHEME}")) {
        return text.to_string();
    }
    let references: Vec<_> = crate::composer::reference_pills::composer_references(text)
        .into_iter()
        .filter(|reference| {
            reference.kind == crate::composer::reference_pills::ReferenceKind::Model
        })
        .collect();
    if references.is_empty() {
        return text.to_string();
    }
    let indexed = crate::composer::text::Utf16Text::new(text);
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    for reference in references {
        let start = indexed.index_of_offset(reference.start);
        out.push_str(&indexed.slice(cursor, start));
        out.push_str(&sent_text(&reference.label, &reference.path));
        cursor = indexed.index_of_offset(reference.end);
    }
    out.push_str(&indexed.slice(cursor, indexed.len()));
    out
}

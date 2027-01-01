//! The merged model pill's picker: tabs, rows, search ranking, favorites and the footer buttons.
//!
//! Port of `packages/shared/session-chat-presentation/model-menu.ts`.
//!
//! CDXC:SessionChat 2026-09-21 DECISION:
//! User: the composer's model and effort pills become one pill that opens one picker: agent tabs
//! with a favorites tab first, a model search, rows with an Option+number badge and a star, and a
//! footer for reasoning, context window and fast mode. Every renderer (the GPUI pop-up and the
//! phone's sheet) draws what this module decides, so tabs, row order, search ranking, favorites
//! and the footer can never differ between them.
//! SEE-ALSO: apps/desktop/src/app/native_chat/option_menu/model_menu/.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use crate::menus::effort_guide::EffortGuide;
use crate::menus::picker::agents::picker_agent;
use crate::menus::picker::model_picker::ModelPickerProvider;

/// The tab order, and the only providers a model menu can show. ZCode is last so the other
/// providers keep their `inputs::shown_providers` bits, and only Thread models draws its tab.
pub const MODEL_MENU_PROVIDERS: [ModelPickerProvider; 16] = [
    ModelPickerProvider::Claude,
    ModelPickerProvider::Codex,
    ModelPickerProvider::Grok,
    ModelPickerProvider::Antigravity,
    ModelPickerProvider::OpenCode,
    ModelPickerProvider::Hermes,
    ModelPickerProvider::Pi,
    ModelPickerProvider::Omp,
    ModelPickerProvider::Empryo,
    ModelPickerProvider::Dsh,
    ModelPickerProvider::Kiro,
    ModelPickerProvider::Fx,
    ModelPickerProvider::Acp,
    ModelPickerProvider::Muse,
    ModelPickerProvider::CommandCode,
    ModelPickerProvider::Zcode,
];
pub const MODEL_MENU_FAVORITES_TAB: &str = "favorites";
/// `AUTO_MODEL_VALUE`: the row the agent picks for you, pinned first on its own tab.
const AUTO_MODEL_VALUE: &str = "auto";
pub const MODEL_MENU_SEARCH_PLACEHOLDER: &str = "Search models…";
/// CDXC:SessionChat 2026-11-02 DECISION:
/// User: "for opencode and others that have lots of models please add a filter bar at the top of the model picker so i can search for a model ... let's say if there's more than 6 models then enable these 2 things". A tab listing more than this many models gets the search field (see [`model_menu_search_enabled`]); a shorter one keeps the plain list. This supersedes the 2026-09-24/25 removal of the picker's search ("just remove the search it's useless") for long lists only.
pub const MODEL_MENU_SEARCH_THRESHOLD: usize = 6;
pub const MODEL_MENU_SHORTCUT_ROWS: usize = 9;

/// The long-context twin of a model is the same row with another Context Window choice.
const LONG_CONTEXT_SUFFIX: &str = "[1m]";
const CONTEXT_LABEL_STANDARD: &str = "200K";
const CONTEXT_LABEL_LONG: &str = "1M";

/// The wire id of a new chat's agent tab is this prefix and the agent's id (`agent:claude`).
pub const MODEL_MENU_AGENT_TAB_PREFIX: &str = "agent:";

/// Which tab is open: the favorites tab, one model family's, or (in a new chat) one agent's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModelMenuTabId {
    Favorites,
    Provider(ModelPickerProvider),
    /// One row of a new chat's agent list, by its wire id ([`MODEL_MENU_AGENT_TAB_PREFIX`] and the
    /// agent id); see `picker::agent_tabs`.
    Agent(String),
}

impl ModelMenuTabId {
    pub fn as_str(&self) -> &str {
        match self {
            Self::Favorites => MODEL_MENU_FAVORITES_TAB,
            Self::Provider(provider) => provider.as_str(),
            Self::Agent(id) => id,
        }
    }

    /// The agent tab of this agent id.
    pub fn agent(agent_id: &str) -> Self {
        Self::Agent(format!("{MODEL_MENU_AGENT_TAB_PREFIX}{agent_id}"))
    }

    /// The agent id an agent tab names.
    pub fn agent_id(&self) -> Option<&str> {
        match self {
            Self::Agent(id) => id.strip_prefix(MODEL_MENU_AGENT_TAB_PREFIX),
            _ => None,
        }
    }

    /// The tab with this id. An unknown id is the favorites tab, which is what the TypeScript's
    /// `entries[params.tab] ?? []` degrades to.
    pub fn from_wire(value: &str) -> Self {
        if value.starts_with(MODEL_MENU_AGENT_TAB_PREFIX) {
            return Self::Agent(value.to_string());
        }
        ModelPickerProvider::from_wire(value)
            .map(Self::Provider)
            .unwrap_or(Self::Favorites)
    }
}

/// What the picker remembers between frames: the open tab and the search text.
///
/// `tab` of `None` is "not opened yet", which is what makes [`model_menu_opening_tab`] pick the
/// session's own agent.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModelMenuView {
    pub tab: Option<ModelMenuTabId>,
    pub query: String,
    /// Whether the open tab lists its Legacy models below the current ones.
    pub legacy_open: bool,
    /// The agent whose list Fetch latest models is reading again (`picker/refresh.rs`).
    pub refreshing: Option<ModelPickerProvider>,
    /// The backend whose models are listed under its row ([`ModelMenuSideList`]), for a client
    /// that lists them in place instead of beside the card.
    pub side_list_open: Option<String>,
}

/// The backend (side list) a model is listed under on its agent's tab: fx's backends, each one row
/// that opens its models beside the card.
///
/// CDXC:AgentProviders 2026-11-29 DECISION:
/// User (mockup Q5532): fx's backends are side lists: "Each backend is a row that opens its models in a side list". Only fx groups its tab this way; other agents' catalog groups are unchanged. A search still lists every matching model, and a client that cannot draw a side list opens the backend's models under its row (`side_list_open`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelMenuSideList {
    pub id: String,
    pub label: String,
}

/// The prefix of a backend row's key and of the side list's id in a `modelMenuTrait`.
pub const MODEL_MENU_SIDE_LIST_PREFIX: &str = "modelGroup:";

/// The backend side list a catalog choice belongs to: fx's non-legacy groups only.
pub fn side_list_of(
    provider: ModelPickerProvider,
    choice: &crate::menus::option_catalog::OptionChoice,
    groups: Option<&[crate::menus::option_catalog::OptionChoiceGroup]>,
) -> Option<ModelMenuSideList> {
    if provider != ModelPickerProvider::Fx {
        return None;
    }
    let id = choice
        .group
        .as_deref()
        .filter(|group| *group != crate::menus::catalog::LEGACY_GROUP_ID)?;
    let label = groups
        .and_then(|groups| groups.iter().find(|group| group.id == id))
        .map_or_else(|| id.to_string(), |group| group.label.clone());
    Some(ModelMenuSideList {
        id: id.to_string(),
        label,
    })
}

/// One model of a backend's side list.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelMenuSideListChoice {
    pub value: String,
    pub label: String,
    pub selected: bool,
}

/// What a backend row carries: its side list's id (`modelGroup:<backend>`) and heading, whether it
/// holds the session's model, whether its models are listed under it, and the models.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelMenuSideListRow {
    pub id: String,
    pub label: String,
    pub current: bool,
    pub open: bool,
    pub choices: Vec<ModelMenuSideListChoice>,
}

/// One model choice as family e1's session option catalog lists it.
///
/// This is the slice of `SessionChatOptionChoice` the model menu reads. Family e1 owns the
/// catalog that produces it (`crate::menus::option_catalog`, ported from
/// `packages/core-ui/chat/session-chat-session-options.ts`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelChoice {
    pub value: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// How many tokens the model can hold, where its agent reports it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u64>,
    /// The catalog put the model in its Legacy models group.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub legacy: bool,
    /// The backend whose side list holds the model (fx only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side_list: Option<ModelMenuSideList>,
}

/// One agent's model lineup, as the menu needs it.
///
/// `sessionChatSessionOptionCatalog(provider)` answers this for each provider; e1 fills it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModelMenuCatalog {
    /// `catalog.modelIcon`: the agent logo every row of this tab draws.
    pub model_icon: String,
    /// `catalog.model.choices ?? []`, in catalog order.
    pub choices: Vec<ModelChoice>,
    /// The tab's name when it is not the agent's own: a Hermes profile's bot, such as Harry, or an
    /// Any ACP agent's own name.
    pub agent_name: Option<String>,
}

/// The catalogs, keyed by provider id, in the order [`MODEL_MENU_PROVIDERS`] lists them.
pub type ModelMenuCatalogs = BTreeMap<String, ModelMenuCatalog>;

/// `ModelMenuVariant`: the model value one context window is picked with.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelMenuVariant {
    pub value: String,
    pub label: String,
}

/// One model the menu can list.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelMenuEntry {
    pub provider: ModelPickerProvider,
    pub icon: String,
    pub agent_name: String,
    /// Row identity and favorites key; the standard-context value where the model has two.
    pub value: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// How many tokens the model can hold, where its agent reports it. Renderers read it in the
    /// row's description ([`about_model`]).
    #[serde(skip)]
    pub context_window: Option<u64>,
    pub variants: Vec<ModelMenuVariant>,
    /// Listed under the tab's Legacy models, below the current models.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub legacy: bool,
    /// The backend whose side list holds the model (fx only).
    #[serde(default, rename = "group", skip_serializing_if = "Option::is_none")]
    pub side_list: Option<ModelMenuSideList>,
}

/// One row of the open tab.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelMenuRow {
    #[serde(flatten)]
    pub entry: ModelMenuEntry,
    pub key: String,
    pub favorite: bool,
    pub selected: bool,
    /// 1 to 9 for the rows Option+number reaches.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shortcut: Option<usize>,
    /// Favorites mix agents, so those rows name theirs on a second line.
    pub show_agent: bool,
    /// The reasoning levels this row's model offers, which Left and Right step through; empty for
    /// a model without levels. Filled by [`crate::menus::picker::projection::model_menu_projection`].
    pub efforts: Vec<ModelMenuEffort>,
    /// The level a keyboard pick of this row starts on; empty when `efforts` is, and on the
    /// session's own row when its catalog's `agent_keeps_effort` permits omission and the reported
    /// level is missing or unoffered (no level is marked as current). Other rows use the session
    /// level, else the model's default, else the middle of its list.
    pub effort: String,
    /// The line above this row's levels (`effort_guide.rs`). Filled with `efforts`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort_intro: Option<String>,
    /// In a coordinator's chat, `effort` is Low or below, which may give a degraded experience
    /// (gx-protocol `coordinator_effort_may_degrade`); a renderer stepping to another level reads
    /// that level's own flag in `efforts`. Filled by the projection.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub degraded: bool,
    /// Set on a backend's row, which opens its side list instead of picking a model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side_list: Option<ModelMenuSideListRow>,
}

/// `ModelMenuEffort`: one reasoning level a row offers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelMenuEffort {
    pub value: String,
    pub label: String,
    /// What the slider's tooltip says about the level.
    #[serde(flatten)]
    pub guide: EffortGuide,
    /// In a coordinator's chat, the row's model at this level may give a degraded experience.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub degraded: bool,
}

/// One tab of the picker.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelMenuTab {
    pub id: String,
    /// Agent logo file name; absent on the favorites tab, which draws a star.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    pub name: String,
    pub active: bool,
    /// Another agent's tab in a chat whose computer can't switch it in place: its models open the
    /// Handoff sheet. Set by [`crate::menus::picker::projection::model_menu_projection`].
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub handoff: bool,
}

/// `modelMenuFavoriteKey`.
pub fn model_menu_favorite_key(provider: &str, value: &str) -> String {
    format!("{provider}:{value}")
}

/// `entriesFor`: one agent's rows, with the long-context twin folded into its standard row.
fn entries_for(provider: ModelPickerProvider, catalog: &ModelMenuCatalog) -> Vec<ModelMenuEntry> {
    let agent_name = catalog
        .agent_name
        .clone()
        .unwrap_or_else(|| picker_agent(provider).name.to_string());
    let values: Vec<&str> = catalog
        .choices
        .iter()
        .map(|choice| choice.value.as_str())
        .collect();
    let mut entries = Vec::new();
    for choice in &catalog.choices {
        let long = choice.value.ends_with(LONG_CONTEXT_SUFFIX);
        let base = if long {
            &choice.value[..choice.value.len() - LONG_CONTEXT_SUFFIX.len()]
        } else {
            choice.value.as_str()
        };
        if long && values.contains(&base) {
            continue;
        }
        let twin = format!("{}{LONG_CONTEXT_SUFFIX}", choice.value);
        let variants = if !long && values.contains(&twin.as_str()) {
            vec![
                ModelMenuVariant {
                    value: choice.value.clone(),
                    label: CONTEXT_LABEL_STANDARD.to_string(),
                },
                ModelMenuVariant {
                    value: twin,
                    label: CONTEXT_LABEL_LONG.to_string(),
                },
            ]
        } else {
            Vec::new()
        };
        entries.push(ModelMenuEntry {
            provider,
            icon: catalog.model_icon.clone(),
            agent_name: agent_name.clone(),
            value: choice.value.clone(),
            label: choice.label.clone(),
            description: choice.description.clone(),
            context_window: choice.context_window,
            variants,
            legacy: choice.legacy,
            side_list: choice.side_list.clone(),
        });
    }
    entries
}

/// Every agent the catalog knows, in tab order.
pub type ModelMenuEntries = BTreeMap<String, Vec<ModelMenuEntry>>;

/// `modelMenuEntries()`.
pub fn model_menu_entries(catalogs: &ModelMenuCatalogs) -> ModelMenuEntries {
    let mut entries = ModelMenuEntries::new();
    for provider in MODEL_MENU_PROVIDERS {
        if let Some(catalog) = catalogs.get(provider.as_str()) {
            entries.insert(
                provider.as_str().to_string(),
                entries_for(provider, catalog),
            );
        }
    }
    entries
}

fn entries_of<'a>(entries: &'a ModelMenuEntries, provider: &str) -> &'a [ModelMenuEntry] {
    entries
        .get(provider)
        .map(Vec::as_slice)
        .unwrap_or(&[] as &[ModelMenuEntry])
}

/// `modelMenuEntryFor`.
pub fn model_menu_entry_for<'a>(
    entries: &'a ModelMenuEntries,
    provider: Option<&str>,
    model: Option<&str>,
) -> Option<&'a ModelMenuEntry> {
    let (provider, model) = (provider?, model?);
    let rows = entries_of(entries, provider);
    rows.iter()
        .find(|entry| {
            entry.value == model || entry.variants.iter().any(|variant| variant.value == model)
        })
        .or_else(|| {
            crate::menus::catalog::resolve_model_in_list(
                rows,
                model,
                |entry| entry.value.as_str(),
                |entry| entry.label.as_str(),
                |_| None,
                |_| &[],
            )
            .map(|(entry, _)| entry)
        })
}

/// `modelMenuTabs`.
pub fn model_menu_tabs(entries: &ModelMenuEntries, tab: ModelMenuTabId) -> Vec<ModelMenuTab> {
    model_menu_tabs_in(entries, tab, &MODEL_MENU_PROVIDERS)
}

/// The favorites tab, then a tab per provider with models, in `order`.
pub fn model_menu_tabs_in(
    entries: &ModelMenuEntries,
    tab: ModelMenuTabId,
    order: &[ModelPickerProvider],
) -> Vec<ModelMenuTab> {
    let mut tabs = vec![model_menu_favorites_tab(tab == ModelMenuTabId::Favorites)];
    for &provider in order {
        let rows = entries_of(entries, provider.as_str());
        let Some(first) = rows.first() else {
            continue;
        };
        tabs.push(ModelMenuTab {
            id: provider.as_str().to_string(),
            icon: Some(first.icon.clone()),
            name: first.agent_name.clone(),
            active: tab == ModelMenuTabId::Provider(provider),
            handoff: false,
        });
    }
    tabs
}

/// The favorites tab, which every picker starts with.
pub fn model_menu_favorites_tab(active: bool) -> ModelMenuTab {
    ModelMenuTab {
        id: MODEL_MENU_FAVORITES_TAB.to_string(),
        icon: None,
        name: "Favorites".to_string(),
        active,
        handoff: false,
    }
}

/// Whether this provider's tab lists any model.
pub fn model_menu_has_models(entries: &ModelMenuEntries, provider: ModelPickerProvider) -> bool {
    !entries_of(entries, provider.as_str()).is_empty()
}

/// `modelMenuOpeningTab`: the session's own agent, where a pick applies in place; favorites
/// already float to the top of every tab.
pub fn model_menu_opening_tab(
    entries: &ModelMenuEntries,
    provider: Option<ModelPickerProvider>,
) -> ModelMenuTabId {
    model_menu_opening_tab_in(entries, provider, &MODEL_MENU_PROVIDERS)
}

/// [`model_menu_opening_tab`] with the tabs in `order`.
pub fn model_menu_opening_tab_in(
    entries: &ModelMenuEntries,
    provider: Option<ModelPickerProvider>,
    order: &[ModelPickerProvider],
) -> ModelMenuTabId {
    if let Some(provider) = provider {
        if !entries_of(entries, provider.as_str()).is_empty() {
            return ModelMenuTabId::Provider(provider);
        }
    }
    order
        .iter()
        .copied()
        .find(|provider| !entries_of(entries, provider.as_str()).is_empty())
        .map(ModelMenuTabId::Provider)
        .unwrap_or(ModelMenuTabId::Favorites)
}

/// Whether the open tab lists enough models to get the search field: the agent's whole lineup
/// (legacy models included), or every starred model on the favorites tab.
pub fn model_menu_search_enabled(
    entries: &ModelMenuEntries,
    tab: ModelMenuTabId,
    favorites: &[String],
) -> bool {
    let count = match tab {
        ModelMenuTabId::Favorites => MODEL_MENU_PROVIDERS
            .into_iter()
            .flat_map(|provider| entries_of(entries, provider.as_str()).iter())
            .filter(|entry| is_favorite_entry(entry, favorites))
            .count(),
        ModelMenuTabId::Provider(provider) => entries_of(entries, provider.as_str()).len(),
        ModelMenuTabId::Agent(_) => 0,
    };
    count > MODEL_MENU_SEARCH_THRESHOLD
}

/// A row's star is saved under its own value, or under its 1M twin's, which is where a model
/// starred while it came in 1M only (Opus 5.5 before 2026-09-27) keeps it.
fn is_favorite_entry(entry: &ModelMenuEntry, favorites: &[String]) -> bool {
    std::iter::once(&entry.value)
        .chain(entry.variants.iter().map(|variant| &variant.value))
        .any(|value| favorites.contains(&model_menu_favorite_key(entry.provider.as_str(), value)))
}

/// `matchRank`: every word of the query must appear in `text`, case-insensitively, so "gpt 6"
/// finds "GPT-6 Luna"; 0 when `text` starts with the first word, else 1.
fn match_rank(words: &[&str], text: &str) -> Option<usize> {
    let text = text.to_lowercase();
    if words.is_empty() || !words.iter().all(|word| text.contains(word)) {
        return None;
    }
    Some(if text.starts_with(words[0]) { 0 } else { 1 })
}

/// What the current session is running, for the `selected` flag.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModelMenuCurrent {
    pub provider: Option<String>,
    pub model: Option<String>,
}

/// `modelMenuRows`.
pub fn model_menu_rows(
    entries: &ModelMenuEntries,
    tab: ModelMenuTabId,
    query: &str,
    favorites: &[String],
    current: &ModelMenuCurrent,
    legacy_open: bool,
) -> Vec<ModelMenuRow> {
    model_menu_rows_with_side_list(entries, tab, query, favorites, current, legacy_open, None)
}

/// CDXC:AgentProviders 2026-12-21 WHY: An ACP agent can offer a free and a paid
/// model with the same name. Make the difference visible before a click or tap,
/// even in search and favorites. Keep the catalog label and selection key intact.
fn acp_row_labels(entries: &ModelMenuEntries) -> impl Fn(&ModelMenuEntry) -> String + '_ {
    use crate::menus::catalog::chat_model_label;
    use std::collections::HashMap;

    let mut names = HashMap::new();
    let mut details = HashMap::new();
    for provider in [
        ModelPickerProvider::Acp,
        ModelPickerProvider::Kiro,
        ModelPickerProvider::Fx,
    ] {
        for entry in entries_of(entries, provider.as_str()) {
            let name = (provider, chat_model_label(&entry.label));
            *names.entry(name).or_insert(0) += 1;
            if let Some(text) = entry.description.as_deref() {
                *details.entry((name, text)).or_insert(0) += 1;
            }
        }
    }
    move |entry| {
        let name = (entry.provider, chat_model_label(&entry.label));
        if names.get(&name).copied().unwrap_or(0) < 2 {
            return entry.label.clone();
        }
        let detail = entry
            .description
            .as_deref()
            .filter(|text| details.get(&(name, *text)) == Some(&1))
            .unwrap_or(&entry.value);
        // The picker row is one line. Its info button still has the complete original text.
        let detail = detail.replace(['\r', '\n'], " ");
        format!("{} · {detail}", entry.label)
    }
}

/// What a row's info says: the model's description, then how much it can hold.
///
/// CDXC:SessionChat 2026-12-27 DECISION: User (Q3075): "Show it in the info on hover". Only where the agent reports it or the model has the 200K or 1M choice: no label beside the name, no "Unknown". Codex lists no size before a chat runs, so its models say nothing.
fn about_model(entry: &ModelMenuEntry) -> Option<String> {
    let holds = if entry.variants.is_empty() {
        entry
            .context_window
            .filter(|tokens| *tokens >= 1_000)
            .map(|tokens| {
                format!(
                    "Holds {} tokens",
                    crate::composer::compact_prompt::format_tokens(tokens)
                )
            })
    } else {
        Some(format!(
            "Holds {CONTEXT_LABEL_STANDARD} or {CONTEXT_LABEL_LONG} tokens"
        ))
    };
    match (&entry.description, holds) {
        (Some(description), Some(holds)) => Some(format!("{description}\n{holds}")),
        (description, holds) => holds.or_else(|| description.clone()),
    }
}

/// [`model_menu_rows`] with the backend whose models are listed under its row.
pub fn model_menu_rows_with_side_list(
    entries: &ModelMenuEntries,
    tab: ModelMenuTabId,
    query: &str,
    favorites: &[String],
    current: &ModelMenuCurrent,
    legacy_open: bool,
    side_list_open: Option<&str>,
) -> Vec<ModelMenuRow> {
    let favorites_tab = tab == ModelMenuTabId::Favorites;
    let is_favorite = |entry: &ModelMenuEntry| is_favorite_entry(entry, favorites);
    let pool: Vec<&ModelMenuEntry> = if favorites_tab {
        MODEL_MENU_PROVIDERS
            .into_iter()
            .flat_map(|provider| entries_of(entries, provider.as_str()).iter())
            .filter(|entry| is_favorite(entry))
            .collect()
    } else {
        entries_of(entries, tab.as_str()).iter().collect()
    };
    let selected_entry = model_menu_entry_for(
        entries,
        current.provider.as_deref(),
        current.model.as_deref(),
    );
    let query = query.trim().to_lowercase();
    let words: Vec<&str> = query.split_whitespace().collect();
    // The last field marks a row drawn inside the Legacy models list.
    let mut ranked: Vec<(&ModelMenuEntry, bool, usize, usize, bool)> = Vec::new();
    // Backends in catalog order, each with its models (fx only).
    let mut side_lists: Vec<(&ModelMenuSideList, Vec<&ModelMenuEntry>)> = Vec::new();
    for (index, entry) in pool.iter().enumerate() {
        let favorite = is_favorite(entry);
        if let (true, false, Some(side_list)) = (query.is_empty(), favorites_tab, &entry.side_list)
        {
            match side_lists
                .iter_mut()
                .find(|(known, _)| known.id == side_list.id)
            {
                Some((_, models)) => models.push(entry),
                None => side_lists.push((side_list, vec![entry])),
            }
            continue;
        }
        if query.is_empty() {
            // CDXC:AgentModelCatalog 2026-11-12 DECISION:
            // User: "i said to make Fable 5.2 top and hide 5.1 under legacy like twice already PLEASE FIX". An agent's tab lists its legacy models only in its Legacy models list, after the current ones, once that list is open; a star or the session running one never lifts it out (its star still lights there and on the favorites tab). This supersedes a starred or in-use legacy model also standing with the favorites at the top, which put a starred Fable 5.1 first.
            if !favorites_tab && entry.legacy {
                if legacy_open {
                    ranked.push((entry, favorite, index, 1, true));
                }
                continue;
            }
            ranked.push((entry, favorite, index, 0, false));
            continue;
        }
        // The label ranks first, then the model id ("gpt-6-luna"), then words split between them.
        let rank = match_rank(&words, &entry.label)
            .or_else(|| match_rank(&words, &entry.value).map(|rank| rank + 2))
            .or_else(|| match_rank(&words, &format!("{} {}", entry.label, entry.value)).map(|_| 4));
        let Some(rank) = rank else {
            continue;
        };
        ranked.push((entry, favorite, index, rank, false));
    }
    // CDXC:SessionChat 2026-11-02 DECISION:
    // User: "we need the ability to add models to favorite to show them at the top of the list (shown in order alphabetical order at the top of the models list)". Starred rows come first, sorted by label case-insensitively (the favorites tab too), then the rest in their usual order (search rank, Auto, catalog order); a search keeps matching stars first. This supersedes Auto sorting above the stars (2026-09-22) and stars keeping catalog order. Since 2026-11-12 only current models rise this way on an agent's tab; a starred legacy model stays in the Legacy models list.
    let pinned = |entry: &ModelMenuEntry| !favorites_tab && entry.value == AUTO_MODEL_VALUE;
    ranked.sort_by(|left, right| {
        // The Legacy models list follows every other row, in catalog order.
        if left.4 || right.4 {
            return left.4.cmp(&right.4).then_with(|| left.2.cmp(&right.2));
        }
        right
            .1
            .cmp(&left.1)
            .then_with(|| {
                if left.1 {
                    left.0
                        .label
                        .to_lowercase()
                        .cmp(&right.0.label.to_lowercase())
                } else {
                    left.3
                        .cmp(&right.3)
                        .then_with(|| pinned(right.0).cmp(&pinned(left.0)))
                }
            })
            .then_with(|| left.2.cmp(&right.2))
    });
    let is_selected = |entry: &ModelMenuEntry| {
        selected_entry.is_some_and(|current| {
            current.provider == entry.provider && current.value == entry.value
        })
    };
    let row_label = acp_row_labels(entries);
    let model_row = |entry: &ModelMenuEntry, favorite: bool, folded: bool| ModelMenuRow {
        key: model_menu_favorite_key(entry.provider.as_str(), &entry.value),
        favorite,
        selected: is_selected(entry),
        shortcut: None,
        show_agent: favorites_tab,
        efforts: Vec::new(),
        effort: String::new(),
        effort_intro: None,
        degraded: false,
        side_list: None,
        entry: ModelMenuEntry {
            label: row_label(entry),
            description: about_model(entry),
            // Only the rows inside the Legacy models list say so, so a client can find where
            // that list starts (the phone puts its toggle before the first of them).
            legacy: folded,
            ..entry.clone()
        },
    };
    let mut rows: Vec<ModelMenuRow> = ranked
        .into_iter()
        .map(|(entry, favorite, _, _, folded)| model_row(entry, favorite, folded))
        .collect();
    for (side_list, models) in side_lists {
        let open = side_list_open == Some(side_list.id.as_str());
        let current = models.iter().any(|entry| is_selected(entry));
        let Some(first) = models.first() else {
            continue;
        };
        rows.push(ModelMenuRow {
            key: format!("{MODEL_MENU_SIDE_LIST_PREFIX}{}", side_list.id),
            favorite: false,
            selected: current,
            shortcut: None,
            show_agent: false,
            efforts: Vec::new(),
            effort: String::new(),
            effort_intro: None,
            degraded: false,
            side_list: Some(ModelMenuSideListRow {
                id: format!("{MODEL_MENU_SIDE_LIST_PREFIX}{}", side_list.id),
                label: side_list.label.clone(),
                current,
                open,
                choices: models
                    .iter()
                    .map(|entry| ModelMenuSideListChoice {
                        value: entry.value.clone(),
                        label: row_label(entry),
                        selected: is_selected(entry),
                    })
                    .collect(),
            }),
            entry: ModelMenuEntry {
                value: String::new(),
                label: side_list.label.clone(),
                description: None,
                variants: Vec::new(),
                legacy: false,
                ..(*first).clone()
            },
        });
        if open {
            rows.extend(
                models
                    .into_iter()
                    .map(|entry| model_row(entry, is_favorite(entry), false)),
            );
        }
    }
    // Option+number reaches the first nine model rows; a backend's row is not a model.
    let mut shortcut = 0;
    for row in &mut rows {
        if row.side_list.is_none() && shortcut < MODEL_MENU_SHORTCUT_ROWS {
            shortcut += 1;
            row.shortcut = Some(shortcut);
        }
    }
    rows
}

/// How many legacy models the open tab folds into its Legacy models list: none on the favorites
/// tab or during a search, which list every match. A starred or in-use legacy model counts too.
pub fn model_menu_legacy_count(
    entries: &ModelMenuEntries,
    tab: ModelMenuTabId,
    query: &str,
) -> usize {
    if tab == ModelMenuTabId::Favorites || !query.trim().is_empty() {
        return 0;
    }
    entries_of(entries, tab.as_str())
        .iter()
        .filter(|entry| entry.legacy)
        .count()
}

/// `modelMenuEmptyText`.
pub fn model_menu_empty_text(tab: ModelMenuTabId, query: &str) -> String {
    if !query.trim().is_empty() {
        return "No models match".to_string();
    }
    if tab == ModelMenuTabId::Favorites {
        "No starred models yet. Star a model from an agent's tab.".to_string()
    } else {
        "No models".to_string()
    }
}

/// Whether a model value is the long-context twin of another (`opus[1m]`).
pub(crate) fn is_long_context_value(value: &str) -> bool {
    value.ends_with(LONG_CONTEXT_SUFFIX)
}

/// The long-context twin of a value (`opus` is `opus[1m]`), whether or not the catalog has it.
pub(crate) fn long_context_value(value: &str) -> String {
    format!("{value}{LONG_CONTEXT_SUFFIX}")
}

/// `modelMenuPickValue`: the value a row is picked with.
///
/// CDXC:SessionChat 2026-09-27 DECISION:
/// User: "when user switches to opus we need to always default to 1M since it's just plain
/// better". Moving to a model that comes in 200K and 1M from any other model, or from another
/// agent, starts it on 1M; picking it again while the session already runs it at 200K keeps
/// 200K, so a deliberate 200K choice is only undone through the Context Window button. This
/// supersedes carrying the previous model's window over and falling back to the catalog default.
pub fn model_menu_pick_value(entry: &ModelMenuEntry, current_model: Option<&str>) -> String {
    if let Some(current) = current_model {
        if entry
            .variants
            .iter()
            .any(|variant| variant.value == current)
        {
            return current.to_string();
        }
    }
    entry
        .variants
        .iter()
        .find(|variant| is_long_context_value(&variant.value))
        .map_or_else(|| entry.value.clone(), |variant| variant.value.clone())
}

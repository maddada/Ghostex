use crate::app::consts::*;
use crate::app::model::runtime_state::*;
use crate::app::model::titlebar_mode::*;
use crate::shared_settings;

pub(crate) fn titlebar_mode_switcher_items(
    availability: ProjectScopedWorkareaAvailability,
) -> Vec<TitlebarModeSwitcherItem> {
    /*
    CDXC:Titlebar 2026-07-04-01:00:
    The GPUI titlebar mode list mirrors macOS Quick/projectless presentation: Agents and Source are always visible and selectable; Browser, Kanban, Automate, and Docs stay visible but disabled in Quick context. Activation, hotkeys, restored active mode, and persisted active mode delegate to the same context availability helper.

    CDXC:Workarea 2026-06-22-18:00:
    Kanban, Automate, and Docs must be unavailable without a project, and GPUI currently shares Browser's Quick/projectless disablement through the same titlebar contract. Until a real GPUI project/sidebar snapshot exists, keep GHOSTEX_GPUI_PROJECT_IS_QUICK isolated behind GpuiProjectContext and pass a typed ProjectScopedWorkareaAvailability into mode lists and action guards instead of adding git/path heuristics or fallback project detection.

    CDXC:Workarea 2026-06-22-19:44:
    Runtime App titlebar mode lists, activation guards, and active-mode coercion prefer the latest valid in-memory sidebar project snapshot when available. The fallback availability is supplied by the caller so app runtime code can choose its current strict source without persisting or logging raw snapshot details.

    CDXC:CefRuntime 2026-07-04-01:00:
    App-owned titlebar mode lists and active-mode fallback receive fallback availability from the current project context, but Docs/Manage titlebar visibility is unconditional and only project context can disable it.
    */
    availability.titlebar_mode_switcher_items()
}

#[derive(Clone)]
pub(crate) struct GpuiExtensionViewPresentation {
    pub(crate) title: String,
    pub(crate) server_is_static: bool,
}

#[derive(Clone)]
pub(crate) struct GpuiCustomView {
    pub(crate) enabled: bool,
    pub(crate) id: ExtensionId,
    pub(crate) title: String,
    pub(crate) url: String,
    pub(crate) definition: serde_json::Value,
}

/// CDXC:Workarea 2026-11-26 WHY:
/// The rail asks for one view per web-place button on every frame, and building the list takes
/// the settings lock several times, builds each built-in view's JSON and parses every custom view
/// and saved link (most of the rail's render cost in a profile). The list depends only on the
/// settings and on the link the link page shows, so it is built once per settings revision and
/// picked link on each thread (the picked link is per thread too: custom_links/store.rs).
pub(crate) fn gpui_custom_views_from_settings() -> std::rc::Rc<[GpuiCustomView]> {
    type Key = (u64, u64, Option<String>, bool);
    thread_local! {
        static CACHE: std::cell::RefCell<Option<(Key, std::rc::Rc<[GpuiCustomView]>)>> =
            const { std::cell::RefCell::new(None) };
    }
    let settings = shared_settings::shared_sidebar_settings_snapshot();
    let key: Key = (
        settings.revision(),
        settings.content_hash(),
        crate::app::custom_links::custom_link_page_link_id(),
        crate::app::canvas::canvas_extension_installed(),
    );
    if let Some(views) = CACHE.with_borrow(|cache| {
        cache
            .as_ref()
            .filter(|(cached, _)| *cached == key)
            .map(|(_, views)| views.clone())
    }) {
        return views;
    }
    let views: std::rc::Rc<[GpuiCustomView]> = build_gpui_custom_views().into();
    CACHE.set(Some((key, views.clone())));
    views
}

fn build_gpui_custom_views() -> Vec<GpuiCustomView> {
    std::iter::once(crate::app::storybook::storybook_view())
        .chain(crate::app::canvas::canvas_view())
        .chain(crate::app::project_websites::website_views())
        .chain(std::iter::once(crate::app::claude_web::claude_web_view()))
        .chain(std::iter::once(crate::app::claude_web::grok_web_view()))
        .chain(std::iter::once(crate::app::claude_web::codex_web_view()))
        .chain(std::iter::once(crate::app::claude_web::hermes_web_view()))
        .chain(std::iter::once(
            crate::app::custom_links::custom_link_web_view(),
        ))
        .chain(
            shared_settings::shared_sidebar_settings_snapshot()
                .object()
                .get("customViews")
                .and_then(serde_json::Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|value| {
                    let object = value.as_object()?;
                    let id = object.get("id")?.as_str()?.trim();
                    if !id.starts_with("custom-view-") {
                        return None;
                    }
                    let id = ExtensionId::new(id)?;
                    let title = object.get("name")?.as_str()?.trim();
                    let url = object
                        .get("url")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("")
                        .trim();
                    if title.is_empty() {
                        return None;
                    }
                    if object.get("source").is_none() {
                        let (scheme, rest) = url.split_once("://")?;
                        let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
                        if !matches!(scheme, "http" | "https")
                            || authority.is_empty()
                            || url.chars().any(char::is_whitespace)
                        {
                            return None;
                        }
                    }
                    Some(GpuiCustomView {
                        enabled: object
                            .get("enabled")
                            .and_then(serde_json::Value::as_bool)
                            .unwrap_or(true),
                        id,
                        title: title.to_string(),
                        url: url.to_string(),
                        definition: value.clone(),
                    })
                }),
        )
        .collect()
}

pub(crate) fn gpui_custom_view(id: ExtensionId) -> Option<GpuiCustomView> {
    gpui_custom_views_from_settings()
        .iter()
        .find(|view| view.id == id)
        .cloned()
}

pub(crate) fn gpui_enabled_custom_view(id: ExtensionId) -> Option<GpuiCustomView> {
    gpui_custom_view(id).filter(|view| view.enabled)
}

pub(crate) fn gpui_extension_view_presentation(
    id: ExtensionId,
) -> Option<GpuiExtensionViewPresentation> {
    if let Some(view) = gpui_custom_view(id) {
        return Some(GpuiExtensionViewPresentation {
            title: view.title,
            server_is_static: false,
        });
    }
    // The pinned views of Ghostex Flow ask at every redraw of the strip, so the manifest is read
    // again only once it is another file.
    type Stamp = (
        u64,
        Option<std::time::SystemTime>,
        Option<std::time::SystemTime>,
    );
    type Read = (Stamp, Option<GpuiExtensionViewPresentation>);
    thread_local! {
        static READ: std::cell::RefCell<std::collections::HashMap<ExtensionId, Read>> =
            std::cell::RefCell::default();
    }
    let manifest = shared_settings::ghostex_storage_paths()
        .extensions_dir()
        .join("installed")
        .join(id.as_str())
        .join("ghostex-extension.json");
    let file = std::fs::metadata(&manifest).ok()?;
    let stamp: Stamp = (file.len(), file.modified().ok(), file.created().ok());
    let known = READ.with_borrow(|read| read.get(&id).filter(|(of, _)| *of == stamp).cloned());
    if let Some((_, presentation)) = known {
        return presentation;
    }
    let presentation = read_extension_view_presentation(id, &manifest);
    READ.with_borrow_mut(|read| read.insert(id, (stamp, presentation.clone())));
    presentation
}

fn read_extension_view_presentation(
    id: ExtensionId,
    manifest: &std::path::Path,
) -> Option<GpuiExtensionViewPresentation> {
    let manifest_text = std::fs::read_to_string(manifest).ok()?;
    let manifest = serde_json::from_str::<serde_json::Value>(&manifest_text)
        .ok()?
        .as_object()?
        .clone();
    if manifest.get("name")?.as_str()? != id.as_str() {
        return None;
    }
    // A sidebar extension's view is its side panel, named by it.
    let side_panel_title = (manifest.get("kind").and_then(serde_json::Value::as_str)
        == Some("sidebar"))
    .then(|| manifest.get("sidePanel")?.get("title")?.as_str())
    .flatten();
    let title = side_panel_title
        .or_else(|| manifest.get("title")?.as_str())?
        .trim()
        .to_string();
    if title.is_empty() {
        return None;
    }
    Some(GpuiExtensionViewPresentation {
        title,
        server_is_static: manifest
            .get("server")
            .and_then(serde_json::Value::as_object)
            .is_some_and(|server| server.get("static").is_some()),
    })
}

pub(crate) fn titlebar_mode_view_tab_hidden_settings_key(
    mode: TitlebarMode,
) -> Option<&'static str> {
    match mode {
        mode if mode.website_provider().is_some() => mode
            .website_provider()
            .map(|provider| provider.hidden_settings_key.as_str()),
        mode if mode.is_storybook() => Some("storybookViewTabHidden"),
        mode if mode.is_canvas() => Some(crate::app::canvas::CANVAS_VIEW_TAB_HIDDEN_SETTINGS_KEY),
        TitlebarMode::Source => Some(SOURCE_CODE_VIEW_TAB_HIDDEN_SETTINGS_KEY),
        TitlebarMode::Browser => Some(BROWSER_VIEW_TAB_HIDDEN_SETTINGS_KEY),
        TitlebarMode::Kanban => Some(KANBAN_VIEW_TAB_HIDDEN_SETTINGS_KEY),
        TitlebarMode::Automate => Some(AUTOMATE_VIEW_TAB_HIDDEN_SETTINGS_KEY),
        TitlebarMode::Manage => Some(DOCS_VIEW_TAB_HIDDEN_SETTINGS_KEY),
        TitlebarMode::Changes => Some(CHANGES_VIEW_TAB_HIDDEN_SETTINGS_KEY),
        TitlebarMode::Terminal => Some(TERMINAL_VIEW_TAB_HIDDEN_SETTINGS_KEY),
        TitlebarMode::BotFeed => Some(BOT_AUTOMATIONS_HIDDEN_SETTINGS_KEY),
        TitlebarMode::Work => Some(ISSUES_VIEW_TAB_HIDDEN_SETTINGS_KEY),
        TitlebarMode::Agents | TitlebarMode::SideChat | TitlebarMode::Extension(_) => None,
    }
}

/// The Official switch a view needs on as well as its own, the Rust side of a descriptor's
/// `requiresExtension` (packages/shared/ghostex-official-extensions.ts (deleted 2026-10-01)).
fn titlebar_mode_required_hidden_settings_key(mode: TitlebarMode) -> Option<&'static str> {
    (mode == TitlebarMode::BotFeed).then_some(BOTS_HIDDEN_SETTINGS_KEY)
}

/// A view whose switch is off until the user turns it on, so a settings file without the key hides it.
///
/// CDXC:Workarea 2026-12-27 DECISION:
/// User, on "Four views at first": "disable vs code by default in views i dont think ppl would use it much show automations instead and let's make it 6 views by default add linear and github in the views too as links". The six are Files, Changes, Browser, Automate, Linear and GitHub (on a GitHub project). Terminal, and Issues where there are tickets, are on too.
fn titlebar_mode_hidden_by_default(mode: TitlebarMode) -> bool {
    matches!(
        mode,
        TitlebarMode::Source
            | TitlebarMode::Kanban
            | TitlebarMode::Automate
            | TitlebarMode::BotFeed
    ) || mode
        .website_provider()
        .is_some_and(|provider| provider.hidden_by_default)
}

pub(crate) fn gpui_titlebar_mode_hidden_from_settings(mode: TitlebarMode) -> bool {
    let Some(settings_key) = titlebar_mode_view_tab_hidden_settings_key(mode) else {
        return false;
    };
    let settings = shared_settings::shared_sidebar_settings_snapshot();
    let hidden = |key: &str| {
        settings
            .object()
            .get(key)
            .and_then(serde_json::Value::as_bool)
    };
    // The one required switch (Bots) is hidden by default too, so only an explicit `false` counts.
    let required_off = titlebar_mode_required_hidden_settings_key(mode)
        .is_some_and(|key| hidden(key) != Some(false));
    required_off || hidden(settings_key).unwrap_or_else(|| titlebar_mode_hidden_by_default(mode))
}

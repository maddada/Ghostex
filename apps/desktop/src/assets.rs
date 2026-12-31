use anyhow::anyhow;
use gpui::{AssetSource, Result, SharedString};
use rust_embed::RustEmbed;
use std::borrow::Cow;

#[path = "assets/chat_message_actions.rs"]
mod chat_message_actions;
#[path = "assets/chat_references.rs"]
pub(crate) mod chat_references;
#[path = "assets/chat_working.rs"]
pub(crate) mod chat_working;

#[derive(RustEmbed)]
#[folder = "assets"]
#[include = "titlebar/**/*.svg"]
#[include = "modals/**/*.svg"]
// CDXC:Docs 2026-09-28 WHY: the Files view's icons live in files-view/ (they were in docs/), because the root .gitignore ignores every folder named docs/ and the old assets/docs/ icons never reached git (a fresh checkout drew Files without icons).
#[include = "files-view/**/*.svg"]
#[include = "capture/**/*.svg"]
#[include = "gbots/**/*.svg"]
#[include = "achievements/*.svg"]
#[include = "onboarding/*.webp"]
#[include = "modals/hex-setup/*.webp"]
#[include = "modals/connect-app/*.webp"]
struct GhostexEmbeddedAssets;

/// The 256px app icon, embedded once for every reader: Settings > About, the Linux window icon and
/// the Ghostex Capture button (which used the byte-identical `icon_128x128@2x.png`).
pub(crate) static APP_ICON_PNG: &[u8] =
    include_bytes!("../resources/AppIcon.appiconset/icon_256x256.png");

/// DM Sans's static 400, 500, 600 and 700 faces, embedded once for the chat (`native_chat/fonts.rs`)
/// and the Theme page's chat preview (`settings_modal/tabs/theme/chat_preview.rs`), which both
/// register them. They live here because every build that compiles either file (the app,
/// apps/gpui-web and the modal demo) has this module.
pub(crate) static DM_SANS_UPRIGHT_FACES: [&[u8]; 4] = [
    include_bytes!("../../../.dependencies/app-fonts/dm-sans/static/400.ttf"),
    include_bytes!("../../../.dependencies/app-fonts/dm-sans/static/500.ttf"),
    include_bytes!("../../../.dependencies/app-fonts/dm-sans/static/600.ttf"),
    include_bytes!("../../../.dependencies/app-fonts/dm-sans/static/700.ttf"),
];

/// Byte-identical SVG duplicates removed from `apps/desktop/assets/`, mapped to their canonical
/// kept path so every caller keeps its historical path while embedding each icon once.
const EMBEDDED_ASSET_ALIASES: &[(&str, &str)] = &[
    (
        "modals/agents-hub/alert-triangle.svg",
        "modals/add-project/alert-triangle.svg",
    ),
    (
        "modals/agents-hub/check.svg",
        "modals/add-project/check.svg",
    ),
    (
        "modals/agents-hub/folder.svg",
        "modals/add-project/folder.svg",
    ),
    ("modals/agents-hub/link.svg", "modals/add-project/link.svg"),
    (
        "modals/find/chevron-down.svg",
        "modals/agents-hub/chevron-down.svg",
    ),
    ("modals/find/copy.svg", "modals/agents-hub/copy.svg"),
    (
        "modals/kit/loader-2.svg",
        "modals/export-transcript/loader-2.svg",
    ),
    ("modals/kit/search.svg", "modals/create-worktree/search.svg"),
    (
        "modals/kit/selector.svg",
        "modals/export-transcript/selector.svg",
    ),
    ("modals/kit/x.svg", "modals/create-worktree/x.svg"),
    (
        "modals/new-thread-picker/search.svg",
        "modals/create-worktree/search.svg",
    ),
    (
        "modals/new-thread-picker/terminal-2.svg",
        "modals/space-editor/terminal-2.svg",
    ),
    (
        "modals/new-thread-picker/world.svg",
        "modals/space-editor/world.svg",
    ),
    (
        "modals/new-thread-picker/x.svg",
        "modals/create-worktree/x.svg",
    ),
    (
        "modals/settings/arrow-left.svg",
        "modals/add-project/arrow-left.svg",
    ),
    ("modals/settings/check.svg", "modals/add-project/check.svg"),
    ("modals/settings/copy.svg", "modals/agents-hub/copy.svg"),
    (
        "modals/settings/device-floppy.svg",
        "modals/agents-hub/device-floppy.svg",
    ),
    (
        "modals/settings/file-text.svg",
        "modals/agents-hub/file-text.svg",
    ),
    (
        "modals/settings/folder.svg",
        "modals/add-project/folder.svg",
    ),
    (
        "modals/settings/refresh.svg",
        "modals/agents-hub/refresh.svg",
    ),
    (
        "modals/space-editor/chevron-down.svg",
        "modals/create-worktree/chevron-down.svg",
    ),
    (
        "modals/space-editor/search.svg",
        "modals/create-worktree/search.svg",
    ),
    ("modals/space-editor/x.svg", "modals/create-worktree/x.svg"),
    (
        "titlebar/antigravity.svg",
        "modals/settings/open-in/antigravity.svg",
    ),
    (
        "titlebar/arrow-back-up.svg",
        "modals/settings/arrow-back-up.svg",
    ),
    ("titlebar/arrow-up.svg", "modals/settings/arrow-up.svg"),
    (
        "titlebar/brand-apple.svg",
        "modals/settings/brand-apple.svg",
    ),
    (
        "titlebar/brand-ubuntu.svg",
        "modals/settings/brand-ubuntu.svg",
    ),
    (
        "titlebar/brand-windows.svg",
        "modals/settings/brand-windows.svg",
    ),
    ("titlebar/briefcase.svg", "modals/settings/briefcase.svg"),
    (
        "titlebar/chevron-right.svg",
        "modals/agents-hub/chevron-right.svg",
    ),
    (
        "titlebar/color-tile.svg",
        "modals/space-editor/color-tile.svg",
    ),
    ("titlebar/cursor.svg", "modals/settings/open-in/cursor.svg"),
    (
        "titlebar/grip-vertical.svg",
        "modals/settings/grip-vertical.svg",
    ),
    (
        "titlebar/intellijidea.svg",
        "modals/settings/open-in/intellijidea.svg",
    ),
    (
        "titlebar/jetbrains.svg",
        "modals/settings/open-in/jetbrains.svg",
    ),
    ("titlebar/microphone.svg", "modals/settings/microphone.svg"),
    ("titlebar/plane.svg", "modals/settings/plane.svg"),
    ("titlebar/rider.svg", "modals/settings/open-in/rider.svg"),
    ("titlebar/search.svg", "modals/add-project/search.svg"),
    (
        "titlebar/shield-check.svg",
        "modals/settings/shield-check.svg",
    ),
    ("titlebar/sitemap.svg", "modals/settings/sitemap.svg"),
    (
        "titlebar/users-group.svg",
        "modals/settings/users-group.svg",
    ),
    ("titlebar/world.svg", "modals/settings/world.svg"),
];

fn canonical_embedded_asset_path(path: &str) -> &str {
    EMBEDDED_ASSET_ALIASES
        .iter()
        .find_map(|&(alias, canonical)| (alias == path).then_some(canonical))
        .unwrap_or(path)
}

pub(crate) struct GhostexAssets;

impl AssetSource for GhostexAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if path.is_empty() {
            return Ok(None);
        }
        if let Some(key) = path.strip_prefix("chat-references/") {
            return chat_references::asset(key)
                .map(|svg| Some(Cow::Borrowed(svg)))
                .ok_or_else(|| anyhow!("unknown chat reference asset {key:?}"));
        }
        if let Some(key) = path.strip_prefix("chat-actions/") {
            return chat_message_actions::asset(key)
                .map(|svg| Some(Cow::Owned(svg.into_bytes())))
                .ok_or_else(|| anyhow!("unknown message action asset {key:?}"));
        }
        if let Some(key) = path.strip_prefix("chat-working/") {
            return chat_working::asset(key)
                .map(|svg| Some(Cow::Owned(svg.into_bytes())))
                .ok_or_else(|| anyhow!("unknown working strip asset {key:?}"));
        }
        // CDXC:Settings 2026-10-07 DECISION: The user said "yes show real icon": Settings > About draws the real Ghostex app icon (the same PNG the window and Dock use), not a "G" placeholder tile.
        if path == "app-icon.png" {
            return Ok(Some(Cow::Borrowed(APP_ICON_PNG)));
        }
        // A badge on its own card: the same drawing with twice the pixels.
        if let Some(name) = path
            .strip_prefix("achievements/")
            .and_then(|name| name.strip_suffix("@large.svg"))
        {
            let badge = GhostexEmbeddedAssets::get(&format!("achievements/{name}.svg"))
                .ok_or_else(|| anyhow!("unknown badge {name:?}"))?;
            let svg = String::from_utf8_lossy(&badge.data).replacen(
                r#"width="96" height="96""#,
                r#"width="192" height="192""#,
                1,
            );
            return Ok(Some(Cow::Owned(svg.into_bytes())));
        }
        if path.starts_with("titlebar/")
            || path.starts_with("achievements/")
            || path.starts_with("modals/")
            || path.starts_with("files-view/")
            || path.starts_with("capture/")
            || path.starts_with("gbots/")
            || path.starts_with("onboarding/")
        {
            return GhostexEmbeddedAssets::get(canonical_embedded_asset_path(path))
                .map(|asset| Some(asset.data))
                .ok_or_else(|| anyhow!("could not find embedded Ghostex asset at path {path:?}"));
        }
        // The MCP app logos a tool-call card draws (gx-chat-core `transcript/tool_apps.rs`).
        if let Some(key) = path.strip_prefix("chat-tool-apps/") {
            return key
                .strip_suffix(".svg")
                .and_then(ghostex_gx_chat_core::transcript::tool_apps::tool_app_svg)
                .map(|svg| Some(Cow::Borrowed(svg.as_bytes())))
                .ok_or_else(|| anyhow!("unknown tool app logo {key:?}"));
        }
        // CDXC:Icons 2026-10-22 WHY: `agent-icons/<key>.svg` is served from gx-core's agent logo table, which already embeds every `packages/core-ui/assets/*.svg` for the sidebar's coloured logos; a second RustEmbed of the same folder put the artwork in the binary twice. A new agent logo goes into that table (`packages/gx-core/src/sidebar_menu/agent_logos.rs`).
        if let Some(agent_icon_path) = path.strip_prefix("agent-icons/") {
            return agent_icon_path
                .strip_suffix(".svg")
                .and_then(ghostex_gx_core::agent_logo_svg)
                .map(|svg| Some(Cow::Borrowed(svg.as_bytes())))
                .ok_or_else(|| anyhow!("could not find embedded agent icon at path {path:?}"));
        }
        gpui_component_assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut assets = GhostexEmbeddedAssets::iter()
            .filter_map(|asset| asset.starts_with(path).then(|| asset.into()))
            .collect::<Vec<_>>();
        assets.extend(
            EMBEDDED_ASSET_ALIASES.iter().filter_map(|&(alias, _)| {
                alias.starts_with(path).then(|| SharedString::from(alias))
            }),
        );
        assets.extend(
            ghostex_gx_core::agent_logo_icons()
                .into_iter()
                .filter_map(|icon| {
                    let asset = format!("agent-icons/{icon}.svg");
                    asset.starts_with(path).then(|| asset.into())
                }),
        );
        assets.extend(gpui_component_assets::Assets.list(path)?);
        assets.sort_unstable();
        assets.dedup();
        Ok(assets)
    }
}

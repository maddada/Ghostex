//! Stand-ins for the few `crate::app` items the top bar's Updates rows use
//! (app/titlebar/updates_menu_rows.rs) and the Start menu's rows use
//! (app/titlebar/actions_menu_rows.rs), so the demo draws those rows from the app's own files.
//! Colours are the app's dark-theme values.
#[path = "../../app/app_zoom.rs"]
pub(crate) mod app_zoom;
pub(crate) mod element {
    pub(crate) use super::count_badge::*;
    pub(crate) use super::on_screen::*;
}
#[path = "../../app/element/count_badge.rs"]
mod count_badge;
#[path = "../../app/element/on_screen.rs"]
mod on_screen;
#[allow(dead_code)]
#[path = "../../app/native_storage/format.rs"]
pub(crate) mod storage_format;

/// Settings › Storage writes sizes with the page's own format.rs; the preview reaches no gxserver,
/// so installing never changes the rail.
pub(crate) mod native_storage {
    pub(crate) use super::storage_format as format;

    pub(crate) fn note_storage_installed(_installed: bool, _cx: &gpui::App) {}
}

/// The Settings preview never opens from a live chat or hosts Codex Web.
/// Its Accounts rows must not start a session or open a real sign-in page.
pub(crate) mod claude_web {
    pub(crate) enum WebPlace {
        Codex,
    }

    impl WebPlace {
        pub(crate) fn enabled(self) -> bool {
            false
        }
    }
}

pub(crate) mod native_chat {
    pub(crate) mod state {
        pub(crate) struct NativeChatConfig {
            pub(crate) machine_id: String,
            pub(crate) session_id: String,
        }

        pub(crate) struct NativeChatView {
            pub(crate) config: NativeChatConfig,
            pub(crate) snapshot: std::sync::Arc<serde_json::Value>,
        }

        impl NativeChatView {
            pub(crate) fn invoke(&mut self, _: serde_json::Value, _: &mut gpui::Context<Self>) {}
        }
    }
}

/// The chat host's computer icons (`app/gx_chat/session_directory.rs`): the preview has no
/// computers, so every one wears the plain computer.
pub(crate) mod gx_chat {
    /// The lineup Ghostex ships, so Settings > Agents' Default model rows draw.
    pub(crate) fn current_model_catalog()
    -> Option<ghostex_gx_chat_core::menus::catalog::AgentModelCatalog> {
        ghostex_gx_chat_core::menus::catalog::bundled_agent_model_catalog()
    }

    /// Settings > Autopilot's supervisor pickers star models; the preview keeps none.
    pub(crate) fn model_favorites() -> Vec<String> {
        Vec::new()
    }

    pub(crate) fn toggle_model_favorite(_key: &str) -> Vec<String> {
        Vec::new()
    }

    pub(crate) mod session_directory {
        pub(crate) fn machine_icon(_machine_id: &str) -> crate::native_modal_kit::ComputerGlyph {
            crate::native_modal_kit::ComputerGlyph::PLAIN
        }

        pub(crate) fn place_icon(_machine_id: &str) -> crate::native_modal_kit::ComputerGlyph {
            crate::native_modal_kit::ComputerGlyph::PLAIN
        }

        pub(crate) fn computer_icon(_server_id: &str) -> crate::native_modal_kit::ComputerGlyph {
            crate::native_modal_kit::ComputerGlyph::PLAIN
        }

        pub(crate) fn this_computer_icon() -> Option<crate::native_modal_kit::ComputerGlyph> {
            None
        }
    }
}

pub(crate) mod actions {
    #[derive(Clone, Copy, Debug, PartialEq, Eq, gpui::Action)]
    #[action(namespace = ghostex_gpui, no_json)]
    pub(crate) struct RunGpuiTitlebarUpdates {
        pub(crate) update_all: bool,
    }

    #[derive(Clone, Debug, PartialEq, Eq, gpui::Action)]
    #[action(namespace = ghostex_gpui, no_json)]
    pub(crate) struct RunGpuiTitlebarUpdateItem {
        pub(crate) id: String,
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq, gpui::Action)]
    #[action(namespace = ghostex_gpui, no_json)]
    pub(crate) struct RunGpuiTitlebarAction {
        pub(crate) action_index: u64,
    }

    #[derive(Clone, Debug, PartialEq, Eq, gpui::Action)]
    #[action(namespace = ghostex_gpui, no_json)]
    pub(crate) struct RunGpuiTitlebarGlobalAction {
        pub(crate) command_id: String,
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq, gpui::Action)]
    #[action(namespace = ghostex_gpui, no_json)]
    pub(crate) struct ConfigureGpuiTitlebarActions;

    #[derive(Clone, Copy, Debug, PartialEq, Eq, gpui::Action)]
    #[action(namespace = ghostex_gpui, no_json)]
    pub(crate) struct CopyGpuiTitlebarGitBranch;

    #[derive(Clone, Debug, PartialEq, Eq, gpui::Action)]
    #[action(namespace = ghostex_gpui, no_json)]
    pub(crate) struct DismissGpuiTitlebarUpdateFailure {
        pub(crate) id: String,
        pub(crate) error: String,
    }
}

pub(crate) mod consts {
    pub(crate) const TITLEBAR_ICON_DOWNLOAD: &str = "titlebar/download.svg";
    pub(crate) const TITLEBAR_ICON_UPDATE_BUTTON: &str = "titlebar/arrow-down.svg";
    pub(crate) const TITLEBAR_ICON_SETTINGS: &str = "titlebar/settings.svg";
    pub(crate) const TITLEBAR_POPUP_ACTION_ROW_HEIGHT: f32 = 44.0;
    pub(crate) const TITLEBAR_POPUP_ACTION_PREVIEW_TEXT_SIZE: f32 = 11.0;
    pub(crate) const TITLEBAR_POPUP_GIT_SECTION_LABEL_HEIGHT: f32 = 22.0;
    pub(crate) const TITLEBAR_POPUP_MENU_ITEM_PADDING_X: f32 = 10.0;
    pub(crate) const TITLEBAR_POPUP_MENU_ROW_HEIGHT: f32 = 34.0;
    pub(crate) const TITLEBAR_POPUP_MENU_ROW_ICON_SIZE: f32 = 14.0;
    pub(crate) const TITLEBAR_POPUP_MENU_ROW_TEXT_SIZE: f32 = 13.0;
    pub(crate) const TITLEBAR_UPDATE_ICON_SIZE: f32 = 14.0;
}

/// The app's own spinner clock and rate.
#[path = "../../app/helpers/indicator_animation.rs"]
mod indicator_animation;

/// A menu's key column, as the app draws it.
#[allow(dead_code)]
#[path = "../../app/helpers/menu_letters.rs"]
pub(crate) mod menu_letters;
// How the app writes a time of day; the preview opens no settings, so it is `1:30 PM`.
#[allow(dead_code)]
#[path = "../../app/helpers/clock.rs"]
pub(crate) mod clock;

pub(crate) mod helpers {
    pub(crate) use super::{clock, menu_letters};

    /// The preview's Mac (os_cli/spaceo_status.rs reads the real one's).
    pub(crate) fn gpui_macos_version() -> Option<ghostex_gx_protocol::remote_screen::MacosVersion> {
        ghostex_gx_protocol::remote_screen::MacosVersion::parse("27.3")
    }

    /// The app's read also logs a slow one (helpers/clipboard_read.rs).
    pub(crate) fn gpui_read_clipboard(
        cx: &gpui::App,
        _source: &'static str,
    ) -> impl Future<Output = Option<gpui::ClipboardItem>> + 'static {
        let read = cx.read_from_clipboard_async();
        async move { read.await.ok().flatten() }
    }

    use gpui::{FontWeight, Hsla, IntoElement, ParentElement as _, Styled as _, div, px, rgb, svg};
    use gpui_component::h_flex;

    /// app/helpers/sidebar/env_and_bridge.rs's agent icons, for the Automate dialog's agent list.
    #[allow(dead_code)]
    pub(crate) fn gpui_sidebar_agent_icon(value: Option<&str>) -> Option<&'static str> {
        match value?.trim().to_ascii_lowercase().as_str() {
            "claude" => Some("claude"),
            "codex" => Some("codex"),
            _ => None,
        }
    }

    /// app/helpers/web_runtime_removed.rs: the preview's `browser-runtime-removed` and
    /// `extensions-browser-removed` states show the built-in browser uninstalled
    /// (settings_web_runtime.rs).
    pub(crate) mod web_runtime_removed {
        use std::sync::atomic::{AtomicBool, Ordering};

        static REMOVED: AtomicBool = AtomicBool::new(false);

        pub(crate) fn web_runtime_removed() -> bool {
            REMOVED.load(Ordering::Relaxed)
        }

        pub(crate) fn set_preview_web_runtime_removed(removed: bool) {
            REMOVED.store(removed, Ordering::Relaxed);
        }
    }

    /// The preview sends no analytics (app/helpers/telemetry.rs).
    pub(crate) mod telemetry {
        pub(crate) fn record_gpui_built_in_extension_toggled_telemetry(_id: &str, _enabled: bool) {}
    }

    /// An agent logo's brand tone (app/helpers): the preview draws every logo white.
    pub(crate) fn workspace_tab_agent_icon_accent_color(_icon: &str) -> u32 {
        0xffffff
    }

    use super::consts::*;

    pub(crate) use super::indicator_animation::{INDICATOR_MAX_FPS, ThrottledAnimationExt};

    /// The demo paints no theme artwork, so Settings never draws its frosted glass over one
    /// (app/helpers/window_art.rs `art_window_glass_ready` and `art_window_glass_backdrop`), unless
    /// `GHOSTEX_NATIVE_MODAL_DEMO_ARTWORK` names an artwork file (a `.webp` from
    /// components/theme-art): then Settings, GBot Settings and the theme editor take their
    /// over-artwork palette, and the backdrop is that picture blurred under the app's three fills.
    /// app/helpers/space_tint.rs `sidebar_preview_chrome`: the demo has no theme artwork, Space or
    /// chrome gradient, so Settings > Sidebar's preview takes the default dark or light sidebar.
    pub(crate) fn sidebar_preview_chrome(
        _amount: f32,
        _cx: &mut gpui::App,
    ) -> (Option<gpui::AnyElement>, Hsla, Hsla) {
        let light = crate::app::helpers::chrome_uses_light_appearance();
        let fill = Hsla::from(rgb(if light { 0xf3f3f3 } else { 0x141414 }));
        (None, fill, fill)
    }

    pub(crate) fn art_window_glass_ready() -> bool {
        demo_frosted_art().is_some()
    }

    /// app/helpers/settings_backdrop.rs: the preview's Agents Hub opens as a window, so nothing
    /// resolves one; the type and its panel exist for the shared Hub files.
    #[allow(dead_code)]
    #[derive(Clone, Copy)]
    pub(crate) struct SettingsBackdrop {
        pub(crate) surface: Hsla,
        pub(crate) card: Hsla,
        pub(crate) line: Hsla,
        pub(crate) light: bool,
    }

    impl SettingsBackdrop {
        #[allow(dead_code)]
        pub(crate) fn panel(&self, radius: f32) -> gpui::Div {
            use gpui::prelude::*;
            div()
                .relative()
                .overflow_hidden()
                .rounded(px(radius))
                .border_1()
                .border_color(self.line)
                .bg(self.surface)
                .children(art_window_glass_backdrop(
                    gpui::Corners::all(px(radius)),
                    self.light,
                ))
        }
    }

    fn demo_frosted_art() -> Option<std::sync::Arc<gpui::RenderImage>> {
        static ART: std::sync::OnceLock<Option<std::sync::Arc<gpui::RenderImage>>> =
            std::sync::OnceLock::new();
        ART.get_or_init(|| {
            let path = std::env::var_os("GHOSTEX_NATIVE_MODAL_DEMO_ARTWORK")?;
            let decoded = image::open(path).ok()?.to_rgba8();
            let small = image::imageops::resize(
                &decoded,
                (decoded.width() / 2).max(1),
                (decoded.height() / 2).max(1),
                image::imageops::FilterType::Triangle,
            );
            let mut soft = image::imageops::blur(&small, 24.0);
            for pixel in soft.pixels_mut() {
                pixel.0.swap(0, 2);
            }
            Some(std::sync::Arc::new(gpui::RenderImage::new(vec![
                image::Frame::new(soft),
            ])))
        })
        .clone()
    }

    /// app/helpers/titlebar/chrome_colors.rs: the computer's own light or dark mode, which Auto
    /// follows. The demo is in dark mode unless `GHOSTEX_DEMO_SYSTEM_LIGHT` is set.
    pub(crate) fn real_system_uses_light_appearance() -> bool {
        std::env::var_os("GHOSTEX_DEMO_SYSTEM_LIGHT").is_some()
    }

    /// app/helpers/remote/ssh_connection_share.rs: whether a saved computer's last connect asked
    /// for an SSH sign-in in a terminal. The demo says so when `GHOSTEX_DEMO_SSH_SIGN_IN` is set.
    pub(crate) fn gpui_remote_ssh_sign_in_needed(_remote_machine_id: &str) -> bool {
        std::env::var_os("GHOSTEX_DEMO_SSH_SIGN_IN").is_some()
    }

    /// app/helpers/window_art.rs `art_window_glass_backdrop` over the demo artwork: the picture
    /// covering the window, its dimming (30%), black smoke in dark mode and the theme tint.
    pub(crate) fn art_window_glass_backdrop(
        radii: gpui::Corners<gpui::Pixels>,
        light: bool,
    ) -> Option<gpui::AnyElement> {
        use gpui::Styled as _;
        let art = demo_frosted_art()?;
        let base = gpui::Hsla::from(rgb(if light { 0xf7f7f7 } else { 0x0d0d0d }));
        let smoke = gpui::black().opacity(if light { 0.0 } else { 0.6 });
        let tint = base.opacity(0.6);
        Some(
            gpui::canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    let whole = gpui::Bounds {
                        origin: gpui::point(px(0.0), px(0.0)),
                        size: window.viewport_size(),
                    };
                    let placed = gpui::ObjectFit::Cover.get_bounds(whole, art.size(0));
                    let _ = window.paint_image(bounds, placed, radii, art.clone(), 0, false);
                    for fill in [base.opacity(0.3), smoke, tint] {
                        window.paint_quad(gpui::fill(bounds, fill).corner_radii(radii));
                    }
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .into_any_element(),
        )
    }

    /// The app's theme roles (app/helpers/theme_roles.rs): backed by real catalog resolution so
    /// `native-modal-demo` can preview any built-in theme with its exact tokens.
    struct DemoRoles {
        dark: Vec<(
            &'static str,
            ghostex_settings_catalog::theme_roles::RoleValue,
        )>,
        light: Vec<(
            &'static str,
            ghostex_settings_catalog::theme_roles::RoleValue,
        )>,
        dark_base: u32,
        light_base: u32,
        dark_accent: u32,
        light_accent: u32,
        dark_modal_surface: u32,
        light_modal_surface: u32,
    }

    static DEMO_ROLES: std::sync::RwLock<DemoRoles> = std::sync::RwLock::new(DemoRoles {
        dark: Vec::new(),
        light: Vec::new(),
        dark_base: 0x0d0d0d,
        light_base: 0xf7f7f7,
        dark_accent: 0x95d7f6,
        light_accent: 0x0c74a6,
        dark_modal_surface: 0x13161b,
        light_modal_surface: 0xfefdf9,
    });

    pub(crate) fn apply_demo_theme_roles(settings: &serde_json::Map<String, serde_json::Value>) {
        use ghostex_settings_catalog::theme_colours::{
            resolved_custom_sidebar_titlebar_background_for_variant,
            sidebar_titlebar_menu_background_for_chrome, theme_accent_for_variant,
            work_area_background_for_variant,
        };
        use ghostex_settings_catalog::theme_roles::roles_for;
        let dark_chrome = resolved_custom_sidebar_titlebar_background_for_variant(settings, false);
        let light_chrome = resolved_custom_sidebar_titlebar_background_for_variant(settings, true);
        let roles = DemoRoles {
            dark: roles_for(settings, false),
            light: roles_for(settings, true),
            dark_base: work_area_background_for_variant(settings, false),
            light_base: work_area_background_for_variant(settings, true),
            dark_accent: theme_accent_for_variant(settings, false),
            light_accent: theme_accent_for_variant(settings, true),
            dark_modal_surface: sidebar_titlebar_menu_background_for_chrome(dark_chrome),
            light_modal_surface: sidebar_titlebar_menu_background_for_chrome(light_chrome),
        };
        if let Ok(mut saved) = DEMO_ROLES.write() {
            *saved = roles;
        }
    }

    pub(crate) fn theme_role_rgba(id: &str, light: bool) -> Option<gpui::Rgba> {
        let roles = DEMO_ROLES.read().ok()?;
        let (list, base) = if light {
            (&roles.light, roles.light_base)
        } else {
            (&roles.dark, roles.dark_base)
        };
        let [r, g, b, a] = list
            .iter()
            .find(|(role, _)| *role == id)?
            .1
            .rgba_on_base(light, base);
        Some(gpui::Rgba { r, g, b, a })
    }

    pub(crate) fn theme_role_or(id: &str, light: bool, fallback: Hsla) -> Hsla {
        theme_role_rgba(id, light).map_or(fallback, Hsla::from)
    }

    pub(crate) fn theme_role_or_rgba(id: &str, light: bool, fallback: gpui::Rgba) -> gpui::Rgba {
        theme_role_rgba(id, light).unwrap_or(fallback)
    }

    pub(crate) fn theme_accent_rgba(light: bool) -> gpui::Rgba {
        if let Some(accent) = theme_role_rgba("accent", light) {
            return gpui::Rgba { a: 1.0, ..accent };
        }
        let fallback =
            DEMO_ROLES
                .read()
                .ok()
                .map_or(if light { 0x0c74a6 } else { 0x95d7f6 }, |roles| {
                    if light {
                        roles.light_accent
                    } else {
                        roles.dark_accent
                    }
                });
        rgb(fallback)
    }

    pub(crate) fn demo_modal_surface_rgba(light: bool) -> gpui::Rgba {
        let base_rgb =
            DEMO_ROLES
                .read()
                .ok()
                .map_or(if light { 0xfefdf9 } else { 0x13161b }, |roles| {
                    if light {
                        roles.light_modal_surface
                    } else {
                        roles.dark_modal_surface
                    }
                });
        let derived: Hsla = rgb(base_rgb).into();
        let blended =
            theme_role_rgba("menu", light).map_or(derived, |menu| derived.blend(Hsla::from(menu)));
        blended.alpha(1.0).into()
    }

    /// The app's `apply_gpui_component_theme` (helpers/titlebar/chrome_colors.rs) for the
    /// preview: gpui-component in the preview's light or dark mode, its tooltips and popovers on
    /// the app's menu colour (`demo_modal_surface_rgba`), darkened in dark mode as the app's
    /// `tooltip_background` (helpers/window_glass.rs) does, with the menus' ink and outline.
    ///
    /// CDXC:Tooltips 2026-12-01 DECISION:
    /// User, of a Settings info-mark tooltip in a preview picture, a white box with black text over the dark Settings page: "i dont lke the tooltip being white here". The app already draws it in the dark tooltip colour; the preview never applied the app's tooltip theme, so gpui-component kept its stock light theme (`Theme::change(ThemeMode::Light)` in its init) and every tooltip in a preview picture came out white. The preview now applies the app's tooltip colours, so its pictures show what the app draws.
    /// CDXC:Tooltips 2026-12-01: the app's tooltip is this same solid colour with window glass on
    /// too (it was the frosted menus' see-through fill there), so the preview matches the app in
    /// both; the fill is kept at full alpha here as well.
    /// SEE-ALSO: app/helpers/titlebar/chrome_colors.rs (`apply_gpui_component_theme`), app/helpers/window_glass.rs (`tooltip_background`, `TOOLTIP_DARKEN_DARK`).
    pub(crate) fn apply_gpui_component_theme(light: bool, cx: &mut gpui::App) {
        use gpui_component::{Theme, ThemeMode};
        let mode = if light {
            ThemeMode::Light
        } else {
            ThemeMode::Dark
        };
        if Theme::global(cx).mode != mode {
            Theme::change(mode, None, cx);
        }
        crate::native_modal_kit::set_app_scrollbar_light(light);
        let menu: Hsla = demo_modal_surface_rgba(light).into();
        let ink: Hsla = rgb(if light { 0x000000 } else { 0xffffff }).into();
        let theme = Theme::global_mut(cx);
        theme.popover = menu;
        theme.tokens.popover = if light {
            menu
        } else {
            menu.blend(gpui::black().opacity(0.35))
        }
        .alpha(1.0)
        .into();
        theme.popover_foreground = rgb(if light { 0x292929 } else { 0xfcfcfc }).into();
        theme.border = theme_role_or("border", light, ink.opacity(0.12));
    }

    /// app/helpers/chrome_palette.rs, in the preview's light or dark mode.
    pub(crate) fn chrome_color(dark: u32, light: u32) -> gpui::Rgba {
        rgb(if real_system_uses_light_appearance() {
            light
        } else {
            dark
        })
    }

    pub(crate) fn chrome_ink() -> gpui::Rgba {
        chrome_color(0xffffff, 0x000000)
    }

    pub(crate) fn chrome_uses_light_appearance() -> bool {
        real_system_uses_light_appearance()
    }

    /// app/helpers/agents_hub/workspace_tab_visuals.rs: the preview's Usage figures only carry
    /// Claude, Codex and Antigravity, which Usage draws by their own logos.
    pub(crate) fn workspace_tab_agent_icon_path(_agent_icon: &str) -> Option<&'static str> {
        None
    }

    pub(crate) fn chrome_agent_icon_color(_agent_icon: &str) -> gpui::Rgba {
        chrome_ink()
    }

    /// app/helpers/drag_ghost.rs: the see-through row that follows the pointer (Limits' cards).
    pub(crate) fn drag_ghost(
        title: impl Into<gpui::SharedString>,
        _leading: Option<gpui::AnyElement>,
        width: Option<gpui::Pixels>,
        _scale: f32,
    ) -> gpui::Div {
        gpui::div()
            .flex()
            .items_center()
            .h(px(34.0))
            .px(px(10.0))
            .w(width.unwrap_or(px(240.0)))
            .rounded(px(5.0))
            .bg(Hsla::from(chrome_ink()).opacity(0.12))
            .opacity(0.78)
            .text_color(chrome_ink())
            .child(title.into())
    }

    /// app/helpers/titlebar/tooltips_and_popup_geometry.rs.
    pub(crate) fn titlebar_svg_icon(
        path: &'static str,
        icon_size: f32,
        color: Hsla,
    ) -> impl IntoElement {
        gpui::svg().size(px(icon_size)).path(path).text_color(color)
    }

    /// app/helpers/floating_glass.rs: the preview paints no theme artwork, so floating pieces
    /// (Usage's list of computers) take their solid colour.
    pub(crate) fn floating_glass_active(_window: &gpui::Window) -> bool {
        false
    }

    pub(crate) fn floating_glass_backdrop(
        _radii: gpui::Corners<gpui::Pixels>,
        _fill: Hsla,
        _light: bool,
    ) -> Option<gpui::AnyElement> {
        None
    }

    /// app/helpers/window_glass.rs without window glass: the work area's dark colour.
    pub(crate) fn workspace_column_background() -> Hsla {
        chrome_color(0x0d0d0d, 0xffffff).into()
    }

    pub(crate) fn titlebar_active_text_color() -> Hsla {
        rgb(0xffffff).into()
    }
    pub(crate) fn titlebar_inactive_text_color() -> Hsla {
        rgb(0xffffff).opacity(0.68).into()
    }
    pub(crate) fn titlebar_update_available_color() -> Hsla {
        titlebar_active_text_color()
    }
    pub(crate) fn titlebar_update_quiet_color() -> Hsla {
        rgb(0xffffff).opacity(0.55).into()
    }
    pub(crate) fn titlebar_button_hover_color() -> Hsla {
        rgb(0xffffff).opacity(0.08).into()
    }
    pub(crate) fn titlebar_popup_menu_foreground() -> Hsla {
        rgb(0xfcfcfc).into()
    }
    pub(crate) fn titlebar_popup_menu_destructive() -> Hsla {
        rgb(0xf87171).into()
    }
    pub(crate) fn titlebar_popup_menu_hover_color() -> Hsla {
        rgb(0xffffff).opacity(0.08).into()
    }
    pub(crate) fn titlebar_popup_menu_border_color() -> Hsla {
        rgb(0xffffff).opacity(0.12).into()
    }
    pub(crate) fn titlebar_popup_menu_background() -> Hsla {
        rgb(0x2b2c30).into()
    }
    pub(crate) fn titlebar_tooltip(
        text: impl Into<gpui_component::text::Text>,
        window: &mut gpui::Window,
        cx: &mut gpui::App,
    ) -> gpui::AnyView {
        gpui_component::tooltip::Tooltip::new(text).build(window, cx)
    }
    /// The app's `titlebar_popup_standard_menu_row` (helpers/titlebar/popup_rows.rs).
    pub(crate) fn titlebar_popup_standard_menu_row(
        icon_path: &'static str,
        icon_size: f32,
        label: String,
        _disabled: bool,
    ) -> impl IntoElement {
        h_flex()
            .min_w_0()
            .flex_1()
            .min_h(px(TITLEBAR_POPUP_MENU_ROW_HEIGHT))
            .items_center()
            .gap(px(8.0))
            .text_size(px(TITLEBAR_POPUP_MENU_ROW_TEXT_SIZE))
            .font_weight(FontWeight::NORMAL)
            .text_color(titlebar_popup_menu_foreground())
            .child(
                div()
                    .flex()
                    .w(px(icon_size.max(TITLEBAR_POPUP_MENU_ROW_ICON_SIZE)))
                    .items_center()
                    .justify_center()
                    .child(
                        svg()
                            .size(px(icon_size))
                            .path(icon_path)
                            .text_color(titlebar_popup_menu_foreground()),
                    ),
            )
            .child(div().child(label))
    }

    /// The app's `GpuiTitlebarAction`, cut to what the Start menu's rows read.
    #[derive(Clone, Debug)]
    pub(crate) struct GpuiTitlebarAction {
        pub(crate) command_id: String,
        pub(crate) name: String,
        pub(crate) icon_path: &'static str,
        /// The command or URL; empty for an Action with neither yet.
        pub(crate) preview: String,
    }

    /// The app's `titlebar_popup_empty_menu_row`.
    pub(crate) fn titlebar_popup_empty_menu_row(label: String) -> impl IntoElement {
        h_flex()
            .flex_1()
            .min_h(px(TITLEBAR_POPUP_MENU_ROW_HEIGHT))
            .items_center()
            .text_size(px(TITLEBAR_POPUP_MENU_ROW_TEXT_SIZE))
            .text_color(rgb(0xffffff).opacity(0.42))
            .child(label)
    }

    /// The app's `titlebar_popup_git_section` (a disabled heading row).
    pub(crate) fn titlebar_popup_git_section(
        menu: gpui_component::menu::PopupMenu,
        label: impl Into<gpui::SharedString>,
    ) -> gpui_component::menu::PopupMenu {
        let label = label.into();
        menu.menu_element_with_disabled(
            Box::new(super::actions::CopyGpuiTitlebarGitBranch),
            true,
            move |_, _| {
                h_flex()
                    .w_full()
                    .min_h(px(TITLEBAR_POPUP_GIT_SECTION_LABEL_HEIGHT))
                    .items_center()
                    .text_size(px(11.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(0xffffff).opacity(0.55))
                    .child(label.clone())
            },
        )
    }

    /// The app's `titlebar_popup_action_menu_row`: icon, name, and the command or URL below it.
    pub(crate) fn titlebar_popup_action_menu_row(action: GpuiTitlebarAction) -> impl IntoElement {
        use gpui::prelude::FluentBuilder as _;
        let unconfigured = action.preview.is_empty();
        let preview = if unconfigured {
            "Set the command".to_string()
        } else {
            action.preview.clone()
        };
        h_flex()
            .min_w_0()
            .flex_1()
            .overflow_hidden()
            .min_h(px(TITLEBAR_POPUP_ACTION_ROW_HEIGHT))
            .items_start()
            .gap(px(10.0))
            .py(px(6.0))
            .text_color(titlebar_popup_menu_foreground())
            .child(
                div()
                    .flex()
                    .w(px(TITLEBAR_POPUP_MENU_ROW_ICON_SIZE))
                    .pt(px(1.0))
                    .justify_center()
                    .child(
                        svg()
                            .size(px(TITLEBAR_POPUP_MENU_ROW_ICON_SIZE))
                            .path(action.icon_path)
                            .text_color(rgb(0xffffff).opacity(0.84)),
                    ),
            )
            .child(
                gpui_component::v_flex()
                    .min_w(px(0.0))
                    .flex_1()
                    .overflow_hidden()
                    .gap(px(1.0))
                    .child(
                        div()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(TITLEBAR_POPUP_MENU_ROW_TEXT_SIZE))
                            .line_height(px(16.0))
                            .child(action.name.clone()),
                    )
                    .child(
                        div()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(TITLEBAR_POPUP_ACTION_PREVIEW_TEXT_SIZE))
                            .line_height(px(14.0))
                            .text_color(rgb(0xffffff).opacity(0.48))
                            .when(unconfigured, |this| this.italic())
                            .child(preview),
                    ),
            )
    }
}

/// app/window_activation.rs: a popup coming back without a click (popup_dismissal.rs) makes
/// itself key only while Ghostex is frontmost. The preview never takes focus back on its own.
/// Usage's Limits view reads the sidebar's account helpers; the preview's accounts are one copy
/// each, on this computer, named by their own `name`.
pub(crate) mod titlebar {
    #[allow(dead_code)]
    pub(crate) mod account_readings {
        include!("../../app/titlebar/account_readings.rs");
    }
    pub(crate) mod account_usage {
        use serde_json::Value;

        pub(crate) fn distinct_account_copies(accounts: &[Value]) -> Vec<Vec<&Value>> {
            accounts.iter().map(|account| vec![account]).collect()
        }

        pub(crate) fn same_login(_login: &Value, _hub: &Value) -> bool {
            false
        }

        pub(crate) fn machine_label(_machine: &str) -> String {
            "Desk".to_string()
        }

        pub(crate) fn provider_label(provider: &str) -> &'static str {
            match provider {
                "codex" => "Codex",
                "cursor" => "Cursor",
                "antigravity" => "Antigravity",
                "copilot" => "Copilot",
                "grok" => "Grok Build",
                _ => "Claude",
            }
        }

        pub(crate) fn account_display_name(account: &Value) -> String {
            account["name"].as_str().unwrap_or("").to_string()
        }

        /// The usage pop-up's account: the preview shows names as they are.
        pub(crate) fn popup_account(account: &Value) -> Value {
            account.clone()
        }

        pub(crate) fn account_display_text(value: &str) -> String {
            value.to_string()
        }

        /// app/titlebar/account_usage.rs's logos, from the same artwork.
        pub(crate) fn account_logo_svg(codex: bool) -> &'static str {
            if codex {
                include_str!("../../../assets/account-usage/codex.svg")
            } else {
                ghostex_gx_core::agent_logo_svg("claude").expect("the Claude agent logo")
            }
        }

        /// The preview's accounts are Claude and Codex only.
        pub(crate) fn usage_only_icon(_provider: &str) -> std::sync::Arc<gpui::Image> {
            std::sync::Arc::new(gpui::Image::from_bytes(
                gpui::ImageFormat::Svg,
                account_logo_svg(false).as_bytes().to_vec(),
            ))
        }
    }

    /// app/titlebar/in_window_popup.rs: the preview's usage pop-up is always its own window.
    pub(crate) mod in_window_popup {
        pub(crate) const IN_WINDOW_POPUP_PRIORITY: usize = 25;
        pub(crate) const IN_WINDOW_POPUP_MENU_PRIORITY: usize = IN_WINDOW_POPUP_PRIORITY + 1;

        pub(crate) fn titlebar_popup_viewport_height(window: &gpui::Window) -> gpui::Pixels {
            window.viewport_size().height
        }
    }
}

/// The link menu (app/link_menu.rs), which the previews leave out.
pub(crate) mod link_menu {
    pub(crate) fn open_link(url: &str, _computer: Option<String>, cx: &mut gpui::App) {
        cx.open_url(url);
    }

    pub(crate) fn text_view_link_menu(
        _computer: Option<String>,
    ) -> impl Fn(&str, gpui::Modifiers, &mut gpui::Window, &mut gpui::App) + Send + Sync + 'static
    {
        |_, _, _, _| {}
    }
}

pub(crate) mod window_activation {
    pub(crate) fn activate_window_if_frontmost(
        _window: &mut gpui::Window,
        _cx: &gpui::App,
        _reason: &'static str,
    ) -> bool {
        false
    }
}

pub(crate) mod render {
    pub(crate) mod window_drag_region {
        pub(crate) fn child_window_move_region<E: gpui::InteractiveElement>(element: E) -> E {
            element
        }
    }
}

pub(crate) mod window {
    pub(crate) use crate::{
        menu_press, native_modal_kit, popup_dismissal, settings_modal, space_editor_modal,
    };

    /// app/window/window_name.rs: a preview's window keeps the title it opened with.
    pub(crate) mod window_name {
        pub(crate) fn name_window(_: &mut gpui::Window, _: &str, _: &mut gpui::App) {}
    }

    /// app/window/popup_frame.rs without its open animation: a preview shows the settled pop-up.
    pub(crate) mod popup_frame {
        use gpui::{AnyElement, IntoElement, ParentElement, Styled};

        pub(crate) fn popup_open_frame_held<F>(
            frame: F,
            content: impl IntoElement,
            held: bool,
            _at_once: bool,
            _reduce_motion: bool,
        ) -> AnyElement
        where
            F: Styled + ParentElement + IntoElement + 'static,
        {
            let frame = frame.child(content);
            if held {
                frame.opacity(0.0).into_any_element()
            } else {
                frame.into_any_element()
            }
        }
    }
    /// The kit's controls where the app's own window module re-exports them, for the Automate
    /// dialog's files (native_modal_demo/automation_dialog.rs).
    #[allow(unused_imports)]
    pub(crate) use crate::native_modal_kit::*;
    pub(crate) use crate::round_close_button;

    /// Settings previews leave the window position out of saved app state.
    pub(crate) mod visual_page_modal {
        pub(crate) mod frame {
            pub(crate) struct FrameMemory;

            pub(crate) static SETTINGS_WINDOW: FrameMemory = FrameMemory;

            impl FrameMemory {
                pub(crate) fn save(&self) {}
            }

            pub(crate) fn keep_moved_frame<T: 'static>(
                _memory: &'static FrameMemory,
                _window: &mut gpui::Window,
                _cx: &mut gpui::Context<T>,
                _shown: fn(&T) -> bool,
            ) -> Option<gpui::Task<()>> {
                None
            }
        }
    }

    /// app/window/resources_style.rs's card colours without window glass or a Borders role.
    pub(crate) mod resources_style {
        use crate::app::helpers::{chrome_ink, chrome_uses_light_appearance};

        pub(crate) fn resource_card_border() -> gpui::Rgba {
            let mut border = chrome_ink();
            border.a = 0.10;
            border
        }

        pub(crate) fn resource_card_fill() -> gpui::Hsla {
            gpui::Hsla::from(chrome_ink()).opacity(if chrome_uses_light_appearance() {
                0.05
            } else {
                0.025
            })
        }
    }

    /// The Agents Hub's key interceptor asks the app's text-field menu (app/window/text_field_menu.rs)
    /// whether a key is the menu's. The demo draws no such menu, so no key is.
    pub(crate) mod text_field_menu {
        pub(crate) fn takes_keystroke(_keystroke: &gpui::Keystroke) -> bool {
            false
        }
    }
}

/// The line a phone's pairing card gets from the app that signs for this computer (app/owner_security).
pub(crate) mod owner_security {
    pub(crate) fn pairing_also_lets(_approval_id: &str) -> Option<String> {
        Some("It can also use studio and laptop, and computers you add later.".to_owned())
    }
}

/// gxserver's calls (app/gx_store): the demo has no gxserver. Only the onboarding's Import step
pub(crate) mod model {
    #[derive(Clone, Debug)]
    pub(crate) struct GpuiRemoteGxserverRequestTarget;
}

/// The import dialog (app/window/import_chats_modal.rs) and Control Panel
/// (app/window/coordinator_control.rs) reach gxserver through `gx_rpc`.
pub(crate) mod gx_store {
    pub(crate) struct GxRpcError {
        pub(crate) message: String,
    }

    /// The Control panel's picker can use the same test server as the Settings preview.
    pub(crate) async fn gx_rpc_with_timeout(
        remote: Option<crate::app::model::GpuiRemoteGxserverRequestTarget>,
        path: &str,
        params: serde_json::Value,
        _timeout: std::time::Duration,
    ) -> Result<serde_json::Value, GxRpcError> {
        use crate::settings_demo::settings_coordinators;
        if path == "/api/coordinatorWorkMenu" && settings_coordinators::forwards(path) {
            let (send, receive) = futures::channel::oneshot::channel();
            std::thread::spawn(move || {
                let _ = send.send(settings_coordinators::forward(
                    "/api/coordinatorWorkMenu",
                    &params,
                ));
            });
            return receive
                .await
                .unwrap_or_else(|_| Err("Preview request stopped".into()))
                .map_err(|message| GxRpcError { message });
        }
        gx_rpc(remote, path, params).await
    }

    pub(crate) async fn gx_rpc(
        _remote: Option<crate::app::model::GpuiRemoteGxserverRequestTarget>,
        path: &str,
        params: serde_json::Value,
    ) -> Result<serde_json::Value, GxRpcError> {
        if path == "/api/coordinatorControlPanel" {
            let op = params["op"].as_str().unwrap_or_default();
            if op == "save" {
                return Ok(serde_json::json!({ "saved": true }));
            }
            if let Ok(file_path) = std::env::var("GHOSTEX_DEMO_CONTROL_PANEL_JSON") {
                if let Ok(raw) = std::fs::read_to_string(file_path.trim()) {
                    if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(&raw) {
                        return Ok(parsed);
                    }
                }
            }
            return Ok(crate::coordinator_control_demo::demo_read_payload());
        }
        if path != "/api/scanImportableChats" {
            return Err(GxRpcError {
                message: format!("{path}: the demo has no gxserver"),
            });
        }
        let asked = |id: &str| {
            params["sources"]
                .as_array()
                .is_some_and(|sources| sources.iter().any(|source| source == id))
        };
        let (claude, t3) = (asked("claudeCode"), asked("t3Code"));
        let chats = if claude { 24 } else { 0 } + if t3 { 8 } else { 0 };
        let projects = if claude && t3 {
            10
        } else if claude {
            8
        } else if t3 {
            5
        } else {
            0
        };
        Ok(serde_json::json!({
            "allowed": true,
            "detected": true,
            "chats": chats,
            "projects": (0..projects).map(|index| serde_json::json!({ "key": index })).collect::<Vec<_>>(),
            "sources": [
                { "id": "claudeCode", "detected": claude },
                { "id": "t3Code", "detected": t3 },
            ],
        }))
    }

    /// app/gx_store/language_files.rs, which Settings > General reads for the Language row's
    /// status line. The preview asks no gxserver for a language file, so nothing is ever
    /// downloading or failed and the row shows no status line.
    pub(crate) mod language_files {
        use ghostex_i18n::Language;

        #[allow(dead_code)]
        #[derive(Clone, Debug, PartialEq, Eq)]
        pub(crate) enum LanguageFileStatus {
            Downloading {
                language: Language,
                total_bytes: u64,
            },
            Failed {
                language: Language,
                error: String,
            },
        }

        pub(crate) fn status() -> Option<LanguageFileStatus> {
            None
        }

        pub(crate) fn status_text(_status: &LanguageFileStatus) -> String {
            String::new()
        }

        pub(crate) fn try_again() {}
    }
}

/// The ⋯ menu's Commit numbers, as the app draws them.
#[allow(dead_code)]
#[path = "../../app/native_sidebar/commit_lines.rs"]
pub(crate) mod commit_lines;

/// The sidebar items Settings reads (app/native_sidebar): the Ask Ghostex AI flower icon
/// (Settings > Extensions) and the 4pt corner dot an account with an issue wears (Settings >
/// Accounts). The demo already compiles the chief row's and the project icons' own files, so those
/// are the app's.
pub(crate) mod native_sidebar {
    pub(crate) use super::commit_lines;
    pub(crate) use crate::{chief_row_view, project_tile};

    /// The import card's note that an import ran (app/native_sidebar/import_card.rs), which the
    /// onboarding's Import step sends; the demo has no sidebar card to hide.
    pub(crate) mod import_card {
        pub(crate) fn note_imported() {}
    }

    /// The Connect dialog notes here who added a computer; the preview connects none.
    pub(crate) mod device_checks {
        pub(crate) mod mesh_saved {
            pub(crate) fn connected_here(_machine: &str, _cx: &gpui::App) {}
        }
    }

    pub(crate) mod status {
        use gpui::{Hsla, ParentElement as _, SharedString, Styled as _, div, px};

        /// app/native_sidebar/status.rs `WORKING_COLOR`: the theme's Warning while it is unset.
        pub(crate) const WORKING_COLOR: u32 = 0xc68a06;

        /// Stand-in for app/native_sidebar/status.rs `corner_dot`: the same 4pt dot, 3pt in from
        /// the top-right corner, with a 1pt ring of what it sits on; the preview has no hover.
        pub(crate) fn corner_dot(
            color: Hsla,
            scale: f32,
            ring: Hsla,
            _hover: Option<(Hsla, SharedString)>,
        ) -> gpui::Div {
            let offset = 2.0 * scale;
            div()
                .absolute()
                .top(px(offset))
                .right(px(offset))
                .size(px(6.0 * scale))
                .rounded_full()
                .bg(ring)
                .p(px(scale))
                .child(div().size(px(4.0 * scale)).rounded_full().bg(color))
        }
    }
}

/// The notice cards' update button for an older computer (app/remote_conn/app_update.rs): the
/// preview has no computers, so the button only checks for updates.
pub(crate) mod remote_conn {
    /// Settings > Media Gen's "Sign In…" on another computer (app/remote_conn/connected_computers.rs).
    pub(crate) mod connected_computers {
        pub(crate) fn gpui_remote_machine_for_server_id(_server_id: &str) -> Option<String> {
            None
        }
    }

    pub(crate) mod app_update {
        use crate::app::window::native_modal_kit::{BoundPress, NoticeAction, NoticeCard};

        pub(crate) fn with_remote_update_action(
            card: NoticeCard,
            _machine_id: &str,
            name: &str,
            press: impl Fn(&'static str) -> BoundPress,
        ) -> NoticeCard {
            card.action(NoticeAction::primary(
                format!("Check {name} for updates"),
                press("check"),
            ))
        }
    }
}

/// Low-memory/disk notice refresh (app/computer_load_warning.rs): no-op in the standalone preview.
#[allow(dead_code)]
pub(crate) mod computer_load_warning {
    pub(crate) fn refresh_soon() {}
}

/// Broadcast mode (app/screenshot_mode.rs): the preview reads no settings, so it is always off.
#[allow(dead_code)]
pub(crate) mod screenshot_mode {
    pub(crate) fn screenshot_mode_on() -> bool {
        false
    }

    pub(crate) fn mask_for_screen(text: &str) -> std::borrow::Cow<'_, str> {
        std::borrow::Cow::Borrowed(text)
    }

    pub(crate) fn masked_string(text: impl Into<String>) -> String {
        text.into()
    }

    pub(crate) fn masked_markdown(text: &str) -> (String, Option<String>) {
        (text.to_string(), None)
    }

    pub(crate) fn real_href(_shown: &str, _real: Option<&str>, href: &str) -> String {
        href.to_string()
    }

    pub(crate) fn tooltip(
        text: impl Into<gpui_component::text::Text>,
    ) -> gpui_component::tooltip::Tooltip {
        gpui_component::tooltip::Tooltip::new(text)
    }
}

/// Broadcast mode's private values (app/broadcast_known_values.rs): the preview registers none.
#[allow(dead_code)]
pub(crate) mod broadcast_known_values {
    pub(crate) fn contribute(
        _source: &'static str,
        _values: impl IntoIterator<Item = ghostex_gx_chat_core::screen_mask::KnownValue>,
    ) {
    }

    pub(crate) fn values<'a>(
        _texts: impl IntoIterator<Item = &'a str>,
    ) -> Vec<ghostex_gx_chat_core::screen_mask::KnownValue> {
        Vec::new()
    }
}

/// Broadcast mode's covers (app/broadcast_cover.rs): the preview is never broadcasting, so the
/// Agents Hub's file cover never shows.
#[allow(dead_code)]
pub(crate) mod broadcast_cover {
    #[derive(Clone)]
    pub(crate) enum CoverKey {
        File(String),
    }

    pub(crate) fn broadcast_covers(_key: &CoverKey) -> bool {
        false
    }

    pub(crate) fn allow_broadcast_cover_key(_key: CoverKey) {}

    pub(crate) fn secret_file_name(_path: &str) -> bool {
        false
    }

    pub(crate) fn broadcast_file_cover_card(
        _element_id: String,
        _on_show: impl Fn(&mut gpui::Window, &mut gpui::App) + 'static,
    ) -> gpui::AnyElement {
        gpui::IntoElement::into_any_element(gpui::div())
    }
}

/// Settings › Remote's Open screen row asks what the computer still has to allow
/// (app/remote_screen_state.rs); the preview reaches no gxserver, so only its
/// `remote-screen-machine-permission` state has something missing.
pub(crate) mod remote_screen_state {
    pub(crate) fn remote_screen_permission_hint(_machine_id: &str, name: &str) -> Option<String> {
        let state = std::env::var("GHOSTEX_NATIVE_MODAL_DEMO_STATE").unwrap_or_default();
        let permissions = ghostex_gx_protocol::remote_screen::RemoteScreenPermissions {
            screen_recording: true,
            accessibility: state != "remote-screen-machine-permission",
        };
        crate::app::window::settings_modal::tabs::remote::still_needs(
            permissions,
            crate::app::helpers::gpui_macos_version(),
            name,
        )
    }
}

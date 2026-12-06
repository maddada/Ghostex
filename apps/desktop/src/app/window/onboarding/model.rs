//! What the onboarding reads and writes: the detected agents, the settings it shows, the choices
//! that live only for the length of the flow, and the helpers the panels share
//! (packages/core-ui/onboarding/onboarding-state.ts (deleted 2026-10-01), contract.ts, apps/desktop/views/onboarding-host-adapter.ts (deleted 2026-10-01)).
use ghostex_settings_catalog::J;
use serde_json::{Map, Value};

/// README section listing every supported agent CLI; the Install guide popup and the finished screen open it.
pub(crate) const INSTALL_GUIDE_URL: &str =
    "https://github.com/maddada/Ghostex#supports-all-of-the-popular-agent-clis";

/// CDXC:Onboarding 2026-11-24 DECISION:
/// Primary auto-detected CLIs on Step 1 of the streamlined 3-step Day-0 onboarding: top 4 active
/// agents (Claude Code, Codex CLI, Antigravity CLI, OpenCode) plus Grok Build. Cursor Agent left the
/// list on 2026-12-03: Cursor CLI is no longer offered for new chats (server/src/agents/retired.rs).
pub(crate) const PRIMARY_AGENTS: [(&str, &str); 5] = [
    ("claude", "Claude Code"),
    ("codex", "Codex"),
    ("antigravity", "Antigravity"),
    ("opencode", "OpenCode"),
    ("grok", "Grok Build"),
];

/// Cursor CLI, which onboarding no longer lists or offers as the default agent: it is no longer
/// offered for new chats (server/src/agents/retired.rs).
const RETIRED_AGENT_ID: &str = "cursor";

/// The workspace views the Workspace panel toggles, each `<view>ViewTabHidden` in settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum ViewKey {
    Browser,
    Docs,
    Code,
    Kanban,
    Automate,
}

pub(crate) const VIEW_KEYS: [ViewKey; 5] = [
    ViewKey::Browser,
    ViewKey::Docs,
    ViewKey::Code,
    ViewKey::Kanban,
    ViewKey::Automate,
];

impl ViewKey {
    pub(crate) fn hidden_key(self) -> &'static str {
        match self {
            ViewKey::Browser => "browserViewTabHidden",
            ViewKey::Docs => "docsViewTabHidden",
            ViewKey::Code => "codeViewTabHidden",
            ViewKey::Kanban => "kanbanViewTabHidden",
            ViewKey::Automate => "automateViewTabHidden",
        }
    }

    pub(crate) fn index(self) -> usize {
        match self {
            ViewKey::Browser => 0,
            ViewKey::Docs => 1,
            ViewKey::Code => 2,
            ViewKey::Kanban => 3,
            ViewKey::Automate => 4,
        }
    }
}

/// One agent the host's detection reported (`OnboardingDetectedAgent`).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DetectedAgent {
    pub(crate) agent_id: String,
    pub(crate) name: String,
    pub(crate) account_label: Option<String>,
    pub(crate) installed: bool,
    pub(crate) hooks_installed: bool,
    pub(crate) detail: Option<String>,
    /// The hook status row said `updateRequired`.
    pub(crate) update_required: bool,
    /// Only an install-on-first-run launcher is on PATH (gxserver's `cliInstallsOnDemand`, e.g.
    /// Omarchy's `mise use -g …` wrappers): not installed yet.
    pub(crate) installs_on_demand: bool,
    /// Ghostex follows this agent from its own transcript, with no helper in its settings
    /// (`notRequired`: Claude Code, Codex and OpenCode while Use agent hooks is off).
    pub(crate) built_in: bool,
    /// Its Session mode is Native, so it needs no helper (gxserver's `nativeMode`).
    pub(crate) native_mode: bool,
    /// The settings file a helper goes into, home folder written as `~` (the row's first `paths`).
    pub(crate) helper_file: Option<String>,
}

/// A sidebar catalog agent: id, display name and logo (`DEFAULT_SIDEBAR_AGENTS`).
#[derive(Clone, Debug)]
pub(crate) struct CatalogAgent {
    pub(crate) agent_id: String,
    pub(crate) name: String,
    pub(crate) icon: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ComputerUseState {
    Off,
    Installing,
    /// Cua Driver is installed but the Accessibility / Screen Recording grants are still missing.
    Permissions,
    On,
}

fn display_name_override(agent_id: &str) -> Option<&'static str> {
    match agent_id {
        "claude" => Some("Claude Code"),
        "codex" => Some("Codex"),
        "antigravity" => Some("Antigravity"),
        _ => None,
    }
}

fn account_label(agent_id: &str) -> Option<&'static str> {
    match agent_id {
        "claude" => Some("uses your Claude account"),
        "codex" => Some("uses your ChatGPT account"),
        "cursor" => Some("uses your Cursor account"),
        "antigravity" => Some("uses your Google account"),
        _ => None,
    }
}

/// `buildOnboardingDetectedAgents`: the host's `agentHookStatus` rows in the onboarding's shape.
pub(crate) fn detected_agents_from_hook_status(
    payload: &Value,
    catalog: &[CatalogAgent],
) -> Vec<DetectedAgent> {
    let Some(rows) = payload.get("agents").and_then(Value::as_array) else {
        return Vec::new();
    };
    rows.iter()
        .filter_map(|row| {
            let agent_id = row.get("agentId").and_then(Value::as_str)?.to_string();
            if agent_id == RETIRED_AGENT_ID {
                return None;
            }
            let detail = row
                .get("detail")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|detail| !detail.is_empty())
                .map(str::to_string);
            let name = display_name_override(&agent_id)
                .map(str::to_string)
                .or_else(|| {
                    catalog
                        .iter()
                        .find(|agent| agent.agent_id == agent_id)
                        .map(|agent| agent.name.clone())
                })
                .unwrap_or_else(|| agent_id.clone());
            Some(DetectedAgent {
                account_label: account_label(&agent_id).map(str::to_string),
                installed: row.get("cliInstalled").and_then(Value::as_bool) == Some(true),
                // An agent Ghostex follows without its hook (`notRequired`) needs nothing more.
                hooks_installed: row.get("hookInstalled").and_then(Value::as_bool) == Some(true)
                    || row.get("status").and_then(Value::as_str) == Some("notRequired"),
                update_required: row.get("status").and_then(Value::as_str)
                    == Some("updateRequired"),
                installs_on_demand: row.get("cliInstallsOnDemand").and_then(Value::as_bool)
                    == Some(true),
                built_in: row.get("status").and_then(Value::as_str) == Some("notRequired"),
                native_mode: row.get("nativeMode").and_then(Value::as_bool) == Some(true),
                helper_file: row
                    .get("paths")
                    .and_then(Value::as_array)
                    .and_then(|paths| paths.first())
                    .and_then(Value::as_str)
                    .map(home_relative),
                agent_id,
                name,
                detail,
            })
        })
        .collect()
}

/// A path with the home folder written as `~`, the way the page names settings files.
pub(crate) fn home_relative(path: &str) -> String {
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .unwrap_or_default();
    match path.strip_prefix(home.as_str()) {
        Some(rest) if !home.is_empty() && (rest.starts_with('/') || rest.starts_with('\\')) => {
            format!("~{rest}")
        }
        _ => path.to_string(),
    }
}

/// CDXC:Onboarding 2026-11-13 DECISION:
/// User, on the first-run showcase page (Q3045, the Welcome page), took every change shown there,
/// including "One number everywhere": Welcome and the Workspace preview name the same agent count,
/// read from the sidebar catalog and rounded down to a five ("20+" for 23 agents), so it stays true
/// as agents come and go.
pub(crate) fn agent_count_label(catalog: &[CatalogAgent]) -> String {
    let count = catalog.len().max(5);
    format!("{}+", count / 5 * 5)
}

/// `deriveOnboardingComputerUseState`: installed and granted, installed and waiting for a grant,
/// installing because the user asked, or off.
pub(crate) fn computer_use_state(
    cli_status: Option<&Value>,
    install_requested: bool,
) -> ComputerUseState {
    let flag = |key: &str| {
        cli_status
            .and_then(|status| status.get(key))
            .and_then(Value::as_bool)
    };
    let installed =
        flag("cuaDriverInstalled") == Some(true) && flag("computerUseSkillInstalled") == Some(true);
    if installed {
        let missing = flag("cuaDriverAccessibilityPermissionGranted") == Some(false)
            || flag("cuaDriverScreenRecordingPermissionGranted") == Some(false);
        return if missing {
            ComputerUseState::Permissions
        } else {
            ComputerUseState::On
        };
    }
    if install_requested {
        ComputerUseState::Installing
    } else {
        ComputerUseState::Off
    }
}

/// The settings the onboarding shows, normalized the way `normalizeghostexSettings` reads them.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct OnboardingSettings {
    pub(crate) view_hidden: [bool; 5],
    /// Spaces (`sidebarSpacesEnabled`, off by default): Settings > Sidebar & Sessions > Spaces writes the same key.
    pub(crate) spaces_on: bool,
    /// The Unified sidebar (`sidebarView` = `unified`); Settings > Sidebar writes the same key.
    pub(crate) unified_sidebar: bool,
    /// The settings Settings > Experience's presets set, each its value or its default, so the
    /// Workspace step shows which preset they match (`ghostex_settings_catalog::experience`).
    pub(crate) experience_values: Map<String, Value>,
    pub(crate) notify: bool,
    pub(crate) preferred_interface: String,
    pub(crate) agent_session_mode: Map<String, Value>,
    /// True when `preferredAgentInterface` was explicitly saved in the user's settings file.
    pub(crate) preferred_interface_explicit: bool,
    pub(crate) default_prompt_agent_id: String,
    /// The computer's permission level (`agentPermissionLevel`, read the way gxserver counts it).
    pub(crate) permission_level: ghostex_settings_catalog::permission_level::PermissionLevel,
    /// Anonymous usage analytics (`analyticsEnabled`): default true.
    pub(crate) analytics_enabled: bool,
    pub(crate) sidebar_theme: String,
    pub(crate) dark_theme_preset: String,
    pub(crate) light_theme_preset: String,
    pub(crate) custom_dark_tint: String,
    pub(crate) custom_light_tint: String,
    pub(crate) sidebar_contrast: f64,
    pub(crate) work_area_contrast: f64,
    pub(crate) window_art: String,
    pub(crate) window_art_light: String,
    pub(crate) window_art_dim: f64,
    pub(crate) window_art_blur: f64,
    /// How the artwork is drawn (`windowArtStyle`): `picture` (the default), `ascii` or `dither`.
    pub(crate) window_art_style: String,
    /// Black and white (`windowArtMonochrome`, off by default): the artwork itself in greys (a
    /// Picture) or the theme's text colour (ASCII and Dither); the tints over it keep their colour.
    pub(crate) window_art_monochrome: bool,
    pub(crate) window_art_image: String,
    pub(crate) window_art_image_light: String,
    pub(crate) window_glass: String,
    pub(crate) window_glass_source: String,
    pub(crate) window_glass_blur_radius: f64,
    pub(crate) window_glass_live_dark: String,
    pub(crate) window_glass_live_light: String,
    pub(crate) window_glass_live_speed: f64,
    pub(crate) window_glass_live_brightness: f64,
    pub(crate) window_glass_video_only_on_power: bool,
    pub(crate) glass_sidebar_dark: f64,
    pub(crate) glass_work_area_dark: f64,
    pub(crate) glass_sidebar_light: f64,
    pub(crate) glass_work_area_light: f64,
    pub(crate) theme_roles: Value,
}

pub(crate) const DARK_PRESETS: [(&str, &str); 16] = [
    ("gray", "Graphite"),
    ("black", "Black"),
    ("slate", "Slate"),
    ("midnight", "Midnight"),
    ("blue", "Blue"),
    ("indigo", "Indigo"),
    ("teal", "Teal"),
    ("green", "Green"),
    ("forest", "Forest"),
    ("olive", "Olive"),
    ("amber", "Amber"),
    ("orange", "Orange"),
    ("red", "Red"),
    ("rose", "Rose"),
    ("pink", "Pink"),
    ("purple", "Purple"),
];
pub(crate) const LIGHT_PRESETS: [(&str, &str); 16] = [
    ("gray", "Graphite"),
    ("white", "White"),
    ("slate", "Slate"),
    ("midnight", "Midnight"),
    ("blue", "Blue"),
    ("indigo", "Indigo"),
    ("teal", "Teal"),
    ("green", "Green"),
    ("forest", "Forest"),
    ("olive", "Olive"),
    ("amber", "Amber"),
    ("orange", "Orange"),
    ("red", "Red"),
    ("rose", "Rose"),
    ("pink", "Pink"),
    ("purple", "Purple"),
];

/// `themePresetLabel`.
pub(crate) fn theme_preset_label(dark: bool, preset: &str) -> String {
    let presets = if dark { &DARK_PRESETS } else { &LIGHT_PRESETS };
    if preset == "custom" {
        return "Custom".to_string();
    }
    presets
        .iter()
        .find(|(value, _)| *value == preset)
        .map(|(_, label)| label.to_string())
        .unwrap_or_else(|| preset.to_string())
}

/// `LIGHT_PRESET_FOR_DARK` / `DARK_PRESET_FOR_LIGHT`: the same colour in the other appearance.
pub(crate) fn matching_preset(from_dark: bool, preset: &str) -> Option<&'static str> {
    let (from, to) = if from_dark {
        (&DARK_PRESETS, &LIGHT_PRESETS)
    } else {
        (&LIGHT_PRESETS, &DARK_PRESETS)
    };
    let index = from.iter().position(|(value, _)| *value == preset)?;
    Some(to[index].0)
}

fn read_bool(object: &Map<String, Value>, key: &str, fallback: bool) -> bool {
    object.get(key).and_then(Value::as_bool).unwrap_or(fallback)
}

fn read_number(object: &Map<String, Value>, key: &str) -> Option<f64> {
    object
        .get(key)
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite())
}

/// `readThemeContrastPoints`.
pub(crate) fn theme_contrast_points(object: &Map<String, Value>, key: &str) -> f64 {
    if let Some(points) = read_number(object, key) {
        return ((points * 2.0).round() / 2.0).clamp(-12.0, 4.0);
    }
    match read_number(object, "themeContrast")
        .map_or(0, |value| (value.round() as i64).clamp(-2, 2))
    {
        -2 => -8.0,
        -1 => -4.0,
        1 => 2.0,
        2 => 4.0,
        _ => 0.0,
    }
}

impl OnboardingSettings {
    /// Reads a settings object with the TypeScript defaults. The theme presets fall back to Graphite
    /// here; the app passes presets already migrated by its own theme reader.
    pub(crate) fn from_object(object: &Map<String, Value>) -> Self {
        let text = |key: &str| object.get(key).and_then(Value::as_str).map(str::trim);
        // A key the file does not hold reads as the settings catalog's default.
        let catalog_default = |key: &str| ghostex_settings_catalog::default_value(key);
        let catalog_str = |key: &str, fallback: &'static str| {
            catalog_default(key).and_then(J::as_str).unwrap_or(fallback)
        };
        let sidebar_theme =
            match text("sidebarTheme").unwrap_or_else(|| catalog_str("sidebarTheme", "system")) {
                value @ ("plain-light" | "system") => value.to_string(),
                _ => "dark-2".to_string(),
            };
        let catalog_number =
            |key: &str| catalog_default(key).and_then(J::as_f64).unwrap_or_default();
        let preset = |key: &str, presets: &[(&str, &str); 16]| {
            text(key)
                .filter(|value| *value == "custom" || presets.iter().any(|(id, _)| id == value))
                .or_else(|| catalog_default(key).and_then(J::as_str))
                .unwrap_or_default()
                .to_string()
        };
        let sidebar = |key: &str| {
            read_number(object, key)
                .map(|value| value.clamp(0.0, 100.0).round())
                .unwrap_or_else(|| catalog_number(key))
        };
        let glass_sidebar_dark = sidebar("windowGlassSidebarOpacityDark");
        let glass_sidebar_light = sidebar("windowGlassSidebarOpacityLight");
        let work_area = |key: &str, legacy: &str, sidebar_percent: f64| {
            read_number(object, key)
                .or_else(|| {
                    read_number(object, legacy).map(|extra| {
                        let sidebar = sidebar_percent / 100.0;
                        let extra = extra.clamp(0.0, 100.0) / 100.0;
                        (1.0 - (1.0 - sidebar) * (1.0 - extra)) * 100.0
                    })
                })
                .map(|value| value.clamp(0.0, 100.0).round())
                .unwrap_or_else(|| catalog_number(key))
        };
        Self {
            view_hidden: VIEW_KEYS.map(|key| {
                let default_hidden = catalog_default(key.hidden_key()) == Some(&J::Bool(true));
                read_bool(object, key.hidden_key(), default_hidden)
            }),
            spaces_on: read_bool(object, "sidebarSpacesEnabled", true),
            unified_sidebar: text("sidebarView") == Some("unified"),
            experience_values: ghostex_settings_catalog::experience::AREAS
                .iter()
                .flat_map(|area| area.keys())
                .map(|key| {
                    let value = object.get(key).cloned().unwrap_or_else(|| {
                        ghostex_settings_catalog::default_value(key)
                            .map(|value| {
                                ghostex_settings_catalog::json::ToJson::to_json(value).to_value()
                            })
                            .unwrap_or(Value::Null)
                    });
                    (key.to_string(), value)
                })
                .collect(),
            notify: read_bool(object, "showMacOSAttentionNotifications", true),
            preferred_interface: match text("preferredAgentInterface") {
                Some("terminal") => "terminal".to_string(),
                _ => "chat".to_string(),
            },
            agent_session_mode: object
                .get("agentSessionMode")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default(),
            preferred_interface_explicit: matches!(
                text("preferredAgentInterface"),
                Some("chat" | "terminal")
            ),
            default_prompt_agent_id: text("defaultPromptAgentId")
                .filter(|value| !value.is_empty())
                .unwrap_or("claude")
                .chars()
                .take(120)
                .collect(),
            permission_level: ghostex_settings_catalog::permission_level::computer_level(object),
            analytics_enabled: read_bool(object, "analyticsEnabled", true),
            sidebar_theme,
            dark_theme_preset: preset("darkThemePreset", &DARK_PRESETS),
            light_theme_preset: preset("lightThemePreset", &LIGHT_PRESETS),
            custom_dark_tint: text("customSidebarTitlebarBackgroundTintColor")
                .map(str::to_string)
                .unwrap_or_else(|| {
                    ghostex_settings_catalog::default_value(
                        "customSidebarTitlebarBackgroundTintColor",
                    )
                    .and_then(J::as_str)
                    .unwrap_or("#1b212a")
                    .to_string()
                }),
            custom_light_tint: text("customSidebarTitlebarLightBackgroundTintColor")
                .map(str::to_string)
                .unwrap_or_else(|| {
                    ghostex_settings_catalog::default_value(
                        "customSidebarTitlebarLightBackgroundTintColor",
                    )
                    .and_then(J::as_str)
                    .unwrap_or("#e8eaef")
                    .to_string()
                }),
            sidebar_contrast: theme_contrast_points(object, "themeSidebarContrast"),
            work_area_contrast: theme_contrast_points(object, "themeWorkAreaContrast"),
            window_art: text("windowArt")
                .unwrap_or_else(|| catalog_str("windowArt", "none"))
                .to_string(),
            window_art_light: text("windowArtLight")
                .unwrap_or_else(|| catalog_str("windowArtLight", "none"))
                .to_string(),
            window_art_dim: read_number(object, "windowArtDim")
                .unwrap_or_else(|| catalog_number("windowArtDim")),
            window_art_blur: read_number(object, "windowArtBlur")
                .unwrap_or_else(|| catalog_number("windowArtBlur")),
            window_art_style: match text("windowArtStyle")
                .unwrap_or_else(|| catalog_str("windowArtStyle", "picture"))
            {
                value @ ("ascii" | "dither") => value.to_string(),
                _ => "picture".to_string(),
            },
            window_art_monochrome: object
                .get("windowArtMonochrome")
                .and_then(Value::as_bool)
                .unwrap_or_else(|| {
                    matches!(catalog_default("windowArtMonochrome"), Some(J::Bool(true)))
                }),
            window_art_image: text("windowArtImage").unwrap_or_default().to_string(),
            window_art_image_light: text("windowArtImageLight").unwrap_or_default().to_string(),
            window_glass: match text("windowGlass").or_else(|| {
                ghostex_settings_catalog::availability::default_value_on(
                    ghostex_settings_catalog::Platform::current(),
                    "windowGlass",
                )
                .and_then(ghostex_settings_catalog::J::as_str)
            }) {
                Some(value @ ("frosted" | "opaque")) => value.to_string(),
                _ => "auto".to_string(),
            },
            window_glass_source: text("windowGlassSource")
                .unwrap_or_else(|| catalog_str("windowGlassSource", "live"))
                .to_string(),
            window_glass_blur_radius: read_number(object, "windowGlassBlurRadius")
                .unwrap_or_else(|| catalog_number("windowGlassBlurRadius")),
            window_glass_live_dark: text("windowGlassLiveStyleDark")
                .unwrap_or_else(|| catalog_str("windowGlassLiveStyleDark", "aurora"))
                .to_string(),
            window_glass_live_light: text("windowGlassLiveStyleLight")
                .unwrap_or_else(|| catalog_str("windowGlassLiveStyleLight", "ink"))
                .to_string(),
            window_glass_live_speed: read_number(object, "windowGlassLiveSpeed")
                .unwrap_or_else(|| catalog_number("windowGlassLiveSpeed")),
            window_glass_live_brightness: read_number(object, "windowGlassLiveBrightness")
                .unwrap_or_else(|| catalog_number("windowGlassLiveBrightness")),
            window_glass_video_only_on_power: read_bool(
                object,
                "windowGlassVideoOnlyOnPower",
                catalog_default("windowGlassVideoOnlyOnPower")
                    .and_then(|value| match value {
                        J::Bool(flag) => Some(*flag),
                        _ => None,
                    })
                    .unwrap_or(false),
            ),
            glass_sidebar_dark,
            glass_work_area_dark: work_area(
                "windowGlassWorkAreaTintDark",
                "windowGlassMainOpacityDark",
                glass_sidebar_dark,
            ),
            glass_sidebar_light,
            glass_work_area_light: work_area(
                "windowGlassWorkAreaTintLight",
                "windowGlassMainOpacityLight",
                glass_sidebar_light,
            ),
            theme_roles: object.get("themeRoles").cloned().unwrap_or_else(|| {
                ghostex_settings_catalog::default_value("themeRoles")
                    .map(|value| ghostex_settings_catalog::json::ToJson::to_json(value).to_value())
                    .unwrap_or(Value::Null)
            }),
        }
    }

    /// Applies a patch the onboarding just saved, so the page shows it before the host echoes it back.
    pub(crate) fn apply_patch(&mut self, patch: &Map<String, Value>) {
        for (index, key) in VIEW_KEYS.iter().enumerate() {
            if let Some(value) = patch.get(key.hidden_key()).and_then(Value::as_bool) {
                self.view_hidden[index] = value;
            }
        }
        if let Some(value) = patch.get("sidebarSpacesEnabled").and_then(Value::as_bool) {
            self.spaces_on = value;
        }
        if let Some(value) = patch.get("sidebarView").and_then(Value::as_str) {
            self.unified_sidebar = value == "unified";
        }
        for (key, value) in patch {
            if let Some(kept) = self.experience_values.get_mut(key) {
                *kept = value.clone();
            }
        }
        let text = |key: &str| patch.get(key).and_then(Value::as_str).map(str::to_string);
        let number = |key: &str| patch.get(key).and_then(Value::as_f64);
        if let Some(value) = patch
            .get("showMacOSAttentionNotifications")
            .and_then(Value::as_bool)
        {
            self.notify = value;
        }
        if let Some(value) = text("preferredAgentInterface") {
            self.preferred_interface = value;
            self.preferred_interface_explicit = true;
        }
        if let Some(modes) = patch.get("agentSessionMode").and_then(Value::as_object) {
            self.agent_session_mode = modes.clone();
        }
        if let Some(value) = text("defaultPromptAgentId") {
            self.default_prompt_agent_id = value;
        }
        if let Some(level) = patch
            .get(ghostex_settings_catalog::permission_level::PERMISSION_LEVEL_SETTING)
            .and_then(Value::as_str)
            .and_then(ghostex_settings_catalog::permission_level::PermissionLevel::parse)
        {
            self.permission_level = level;
        }
        if let Some(value) = patch.get("analyticsEnabled").and_then(Value::as_bool) {
            self.analytics_enabled = value;
        }
        if let Some(value) = text("sidebarTheme") {
            self.sidebar_theme = value;
        }
        if let Some(value) = text("darkThemePreset") {
            self.dark_theme_preset = value;
        }
        if let Some(value) = text("lightThemePreset") {
            self.light_theme_preset = value;
        }
        if let Some(value) = text("customSidebarTitlebarBackgroundTintColor") {
            self.custom_dark_tint = value;
        }
        if let Some(value) = text("customSidebarTitlebarLightBackgroundTintColor") {
            self.custom_light_tint = value;
        }
        if let Some(value) = number("themeSidebarContrast") {
            self.sidebar_contrast = value;
        }
        if let Some(value) = number("themeWorkAreaContrast") {
            self.work_area_contrast = value;
        }
        if let Some(value) = text("windowArt") {
            self.window_art = value;
        }
        if let Some(value) = text("windowArtLight") {
            self.window_art_light = value;
        }
        if let Some(value) = number("windowArtDim") {
            self.window_art_dim = value;
        }
        if let Some(value) = number("windowArtBlur") {
            self.window_art_blur = value;
        }
        if let Some(value) = text("windowArtStyle") {
            self.window_art_style = value;
        }
        if let Some(value) = patch.get("windowArtMonochrome").and_then(Value::as_bool) {
            self.window_art_monochrome = value;
        }
        if let Some(value) = text("windowArtImage") {
            self.window_art_image = value;
        }
        if let Some(value) = text("windowArtImageLight") {
            self.window_art_image_light = value;
        }
        if let Some(value) = text("windowGlass") {
            self.window_glass = value;
        }
        if let Some(value) = text("windowGlassSource") {
            self.window_glass_source = value;
        }
        if let Some(value) = number("windowGlassBlurRadius") {
            self.window_glass_blur_radius = value;
        }
        if let Some(value) = text("windowGlassLiveStyleDark") {
            self.window_glass_live_dark = value;
        }
        if let Some(value) = text("windowGlassLiveStyleLight") {
            self.window_glass_live_light = value;
        }
        if let Some(value) = number("windowGlassLiveSpeed") {
            self.window_glass_live_speed = value;
        }
        if let Some(value) = number("windowGlassLiveBrightness") {
            self.window_glass_live_brightness = value;
        }
        if let Some(value) = patch
            .get("windowGlassVideoOnlyOnPower")
            .and_then(Value::as_bool)
        {
            self.window_glass_video_only_on_power = value;
        }
        if let Some(value) = number("windowGlassSidebarOpacityDark") {
            self.glass_sidebar_dark = value;
        }
        if let Some(value) = number("windowGlassWorkAreaTintDark") {
            self.glass_work_area_dark = value;
        }
        if let Some(value) = number("windowGlassSidebarOpacityLight") {
            self.glass_sidebar_light = value;
        }
        if let Some(value) = number("windowGlassWorkAreaTintLight") {
            self.glass_work_area_light = value;
        }
        if let Some(value) = patch.get("themeRoles") {
            self.theme_roles = value.clone();
        }
    }

    /// Packs the look settings into Settings' `SettingsValues`, so Panel 2 reuses the Settings >
    /// Themes helpers (`artwork::backdrop`, `colours::preview_colours`, `colours::strength_*`,
    /// `prompt_gallery::applied_theme`) directly.
    pub(crate) fn to_settings_values(&self) -> super::super::settings_modal::store::SettingsValues {
        let mut map = Map::new();
        map.insert(
            "sidebarTheme".into(),
            Value::String(self.sidebar_theme.clone()),
        );
        map.insert(
            "darkThemePreset".into(),
            Value::String(self.dark_theme_preset.clone()),
        );
        map.insert(
            "lightThemePreset".into(),
            Value::String(self.light_theme_preset.clone()),
        );
        map.insert(
            "customSidebarTitlebarBackgroundTintColor".into(),
            Value::String(self.custom_dark_tint.clone()),
        );
        map.insert(
            "customSidebarTitlebarLightBackgroundTintColor".into(),
            Value::String(self.custom_light_tint.clone()),
        );
        map.insert(
            "themeSidebarContrast".into(),
            js_number(self.sidebar_contrast),
        );
        map.insert(
            "themeWorkAreaContrast".into(),
            js_number(self.work_area_contrast),
        );
        map.insert("windowArt".into(), Value::String(self.window_art.clone()));
        map.insert(
            "windowArtLight".into(),
            Value::String(self.window_art_light.clone()),
        );
        map.insert("windowArtDim".into(), js_number(self.window_art_dim));
        map.insert("windowArtBlur".into(), js_number(self.window_art_blur));
        map.insert(
            "windowArtStyle".into(),
            Value::String(self.window_art_style.clone()),
        );
        map.insert(
            "windowArtMonochrome".into(),
            Value::Bool(self.window_art_monochrome),
        );
        map.insert(
            "windowArtImage".into(),
            Value::String(self.window_art_image.clone()),
        );
        map.insert(
            "windowArtImageLight".into(),
            Value::String(self.window_art_image_light.clone()),
        );
        map.insert(
            "windowGlass".into(),
            Value::String(self.window_glass.clone()),
        );
        map.insert(
            "windowGlassSource".into(),
            Value::String(self.window_glass_source.clone()),
        );
        map.insert(
            "windowGlassBlurRadius".into(),
            js_number(self.window_glass_blur_radius),
        );
        map.insert(
            "windowGlassLiveStyleDark".into(),
            Value::String(self.window_glass_live_dark.clone()),
        );
        map.insert(
            "windowGlassLiveStyleLight".into(),
            Value::String(self.window_glass_live_light.clone()),
        );
        map.insert(
            "windowGlassLiveSpeed".into(),
            js_number(self.window_glass_live_speed),
        );
        map.insert(
            "windowGlassLiveBrightness".into(),
            js_number(self.window_glass_live_brightness),
        );
        map.insert(
            "windowGlassVideoOnlyOnPower".into(),
            Value::Bool(self.window_glass_video_only_on_power),
        );
        map.insert(
            "windowGlassSidebarOpacityDark".into(),
            js_number(self.glass_sidebar_dark),
        );
        map.insert(
            "windowGlassWorkAreaTintDark".into(),
            js_number(self.glass_work_area_dark),
        );
        map.insert(
            "windowGlassSidebarOpacityLight".into(),
            js_number(self.glass_sidebar_light),
        );
        map.insert(
            "windowGlassWorkAreaTintLight".into(),
            js_number(self.glass_work_area_light),
        );
        map.insert("themeRoles".into(), self.theme_roles.clone());
        super::super::settings_modal::store::SettingsValues::from_map(map)
    }

    pub(crate) fn is_view_on(&self, key: ViewKey) -> bool {
        !self.view_hidden[key.index()]
    }
}

/// `withViewsOn`: the settings patch that turns the given views on or off.
pub(crate) fn views_patch(changes: &[(ViewKey, bool)]) -> Map<String, Value> {
    let mut patch = Map::new();
    for (key, on) in changes {
        patch.insert(key.hidden_key().to_string(), Value::Bool(!on));
    }
    patch
}

/// Choices that live only for the length of the flow (everything else is read from and written to settings).
#[derive(Clone, Debug)]
pub(crate) struct FlowState {
    /// Set once "Connect & continue" asked the host to install the agent helper.
    pub(crate) hooks_requested: bool,
    /// CDXC:Onboarding 2026-09-11 WHY:
    /// "Pair this computer" used to open Settings -> Remote at once, which replaces the onboarding window and ends the flow before the Get started panel. The click now only queues the phone step and `finish` opens the Connect a Device window right before closing.
    pub(crate) phone_queued: bool,
    /// "Add another computer after setup": Settings > Remote opens on its Add a computer dialog.
    pub(crate) computer_queued: bool,
    /// "All options" on the Make it yours step: open the floating Theme Editor after setup.
    pub(crate) theme_editor_queued: bool,
}

impl Default for FlowState {
    /// CDXC:Onboarding 2026-12-06 DECISION:
    /// User (approved phone push, Q5 `phone_pairing_push`): "Pair my phone after my first reply"
    /// is on by default. Almost every pairing happens on the first day, and the switch stayed off
    /// for most new users; it still opens only after the first reply and can be turned off here.
    fn default() -> Self {
        Self {
            hooks_requested: false,
            phone_queued: true,
            computer_queued: false,
            theme_editor_queued: false,
        }
    }
}

pub(crate) fn installed_agents(agents: &[DetectedAgent]) -> Vec<&DetectedAgent> {
    agents.iter().filter(|agent| agent.installed).collect()
}

/// The default prompt agent when it is installed, otherwise the first installed agent.
pub(crate) fn default_agent_id(
    settings: &OnboardingSettings,
    agents: &[DetectedAgent],
) -> Option<String> {
    let installed = installed_agents(agents);
    let configured = &settings.default_prompt_agent_id;
    if installed.iter().any(|agent| &agent.agent_id == configured) {
        return Some(configured.clone());
    }
    installed.first().map(|agent| agent.agent_id.clone())
}

pub(crate) fn all_installed_have_hooks(agents: &[DetectedAgent]) -> bool {
    let installed = installed_agents(agents);
    !installed.is_empty() && installed.iter().all(|agent| agent.hooks_installed)
}

/// The installed agents still without Ghostex's helper, in list order: after a connect attempt,
/// the ones setup goes on without.
pub(crate) fn agents_without_helper(agents: &[DetectedAgent]) -> Vec<&DetectedAgent> {
    installed_agents(agents)
        .into_iter()
        .filter(|agent| !agent.hooks_installed)
        .collect()
}

/// Display name for any catalog agent: the host's detection name when it reported one, else the catalog.
pub(crate) fn catalog_agent_name(
    agents: &[DetectedAgent],
    catalog: &[CatalogAgent],
    agent_id: &str,
) -> String {
    agents
        .iter()
        .find(|agent| agent.agent_id == agent_id)
        .map(|agent| agent.name.clone())
        .or_else(|| {
            PRIMARY_AGENTS
                .iter()
                .find(|(id, _)| *id == agent_id)
                .map(|(_, name)| name.to_string())
        })
        .or_else(|| {
            catalog
                .iter()
                .find(|agent| agent.agent_id == agent_id)
                .map(|agent| agent.name.clone())
        })
        .unwrap_or_else(|| agent_id.to_string())
}

/// One row of packages/shared/agent-cli-catalog.json, the fields the Install guide reads.
#[derive(Clone, Debug)]
pub(crate) struct CliCatalogEntry {
    pub(crate) agent_id: String,
    pub(crate) docs_url: String,
    /// `agentCliCatalogInstallCommand`: the command shown when gxserver cannot list the real methods.
    pub(crate) install_command: Option<String>,
}

/// The catalog gxserver installs from (`AGENT_CLI_CATALOG`), in file order.
pub(crate) fn cli_catalog() -> Vec<CliCatalogEntry> {
    let entries: Vec<Value> = serde_json::from_str(include_str!(
        "../../../../../../packages/shared/agent-cli-catalog.json"
    ))
    .unwrap_or_default();
    entries
        .iter()
        .filter_map(|entry| {
            let text = |key: &str| entry.get(key).and_then(Value::as_str).map(str::to_string);
            let list = |key: &str| {
                entry
                    .get(key)
                    .and_then(Value::as_array)
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default()
            };
            // The agent's official installer comes before npm and Homebrew, as gxserver orders them.
            let official_installer = entry.get("native").and_then(|native| {
                native
                    .get(if cfg!(windows) {
                        "windowsInstall"
                    } else {
                        "install"
                    })
                    .and_then(Value::as_str)
            });
            let install_command = if let Some(native) = official_installer {
                Some(native.to_string())
            } else if let Some(package) = text("npmPackage") {
                let manager = list("packageManagers")
                    .first()
                    .cloned()
                    .unwrap_or_else(|| "npm".to_string());
                let verb = if manager == "pnpm" { "add" } else { "install" };
                let flags = list("npmFlags");
                let flags = if manager == "npm" && !flags.is_empty() {
                    format!("{} ", flags.join(" "))
                } else {
                    String::new()
                };
                // The packages it runs on come first (DeepSeek Harness's `dsh`); one this computer
                // may already have (pnpm) only when gxserver answers.
                let companions: String = entry
                    .get("npmCompanions")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter(|companion| companion.get("unlessCommand").is_none())
                    .filter_map(|companion| companion.get("package").and_then(Value::as_str))
                    .map(|companion| format!("{companion}@latest "))
                    .collect();
                Some(format!(
                    "{manager} {verb} -g {flags}{companions}{package}@latest"
                ))
            } else {
                text("brewFormula").map(|formula| {
                    let cask = entry.get("brewCask").and_then(Value::as_bool) == Some(true);
                    format!(
                        "brew install {}{formula}",
                        if cask { "--cask " } else { "" }
                    )
                })
            };
            Some(CliCatalogEntry {
                agent_id: text("agentId")?,
                docs_url: text("docsUrl").unwrap_or_default(),
                install_command,
            })
        })
        .collect()
}

/// One theme colour square's inputs: the preset's chrome at each Colourfulness step (Subtle ...
/// Vivid) and its accent.
#[derive(Clone, Debug)]
pub(crate) struct ThemeSwatchPreset {
    pub(crate) value: String,
    /// The chrome at each Colourfulness position (`COLOURFULNESS_LAST_POSITION + 1` entries).
    pub(crate) chrome: Vec<u32>,
    pub(crate) accent: u32,
}

/// The chrome colours the look card draws its squares from, and the settings patch each
/// Colourfulness position writes. Built by the host from the same theme math the window paints with.
#[derive(Clone, Debug, Default)]
pub(crate) struct ThemeTable {
    pub(crate) dark: Vec<ThemeSwatchPreset>,
    pub(crate) light: Vec<ThemeSwatchPreset>,
    pub(crate) colourfulness_patches: Vec<Map<String, Value>>,
}

/// `COLOURFULNESS_CHOICES`: the named points; the slider moves in half points between them
/// (CDXC:Theming in apps/desktop/src/app/window/settings_modal/tabs/theme/colours.rs).
pub(crate) const COLOURFULNESS: [(&str, f64); 5] = [
    ("Subtle", 4.0),
    ("Soft", 0.0),
    ("Balanced", -4.0),
    ("Rich", -8.0),
    ("Vivid", -12.0),
];

/// The last Colourfulness position: 0 is Subtle (+4), 32 is Vivid (-12), half a point apart.
pub(crate) const COLOURFULNESS_LAST_POSITION: usize = 32;

/// The contrast points one Colourfulness position sets.
pub(crate) fn colourfulness_points(position: usize) -> f64 {
    4.0 - position.min(COLOURFULNESS_LAST_POSITION) as f64 * 0.5
}

/// The name of the named point nearest to `points`.
pub(crate) fn colourfulness_name(points: f64) -> &'static str {
    let mut best = 0;
    for (index, (_, value)) in COLOURFULNESS.iter().enumerate() {
        if (value - points).abs() < (COLOURFULNESS[best].1 - points).abs() {
            best = index;
        }
    }
    COLOURFULNESS[best].0
}

/// `colourfulnessStepIndex`: the one position both areas share, or `None` once they are set apart or between positions.
pub(crate) fn colourfulness_step(settings: &OnboardingSettings) -> Option<usize> {
    if settings.sidebar_contrast != settings.work_area_contrast {
        return None;
    }
    let position = (4.0 - settings.sidebar_contrast) / 0.5;
    (position.fract() == 0.0 && (0.0..=COLOURFULNESS_LAST_POSITION as f64).contains(&position))
        .then_some(position as usize)
}

/// `colourfulnessDisplayStep`: the Colourfulness position nearest to `points`.
pub(crate) fn colourfulness_display_step(points: f64) -> usize {
    if !points.is_finite() {
        return colourfulness_display_step(0.0);
    }
    ((4.0 - points) / 0.5)
        .round()
        .clamp(0.0, COLOURFULNESS_LAST_POSITION as f64) as usize
}

const TRANSPARENCY_STRENGTH_DEFAULT: f64 = 20.0;
pub(crate) const TRANSPARENCY_STRENGTH_STEP: f64 = 5.0;

fn transparency_sidebar_tint(strength: f64, at_default: f64) -> f64 {
    if strength <= TRANSPARENCY_STRENGTH_DEFAULT {
        return 100.0 - ((100.0 - at_default) * strength) / TRANSPARENCY_STRENGTH_DEFAULT;
    }
    (at_default * (100.0 - strength)) / (100.0 - TRANSPARENCY_STRENGTH_DEFAULT)
}

/// `transparencyStrengthPatch`: the four glass tints one strength (0-100) sets, keeping the
/// difference the user set between the sidebar and the work area in each appearance, each tint
/// clamped to 0-100 (CDXC:Theming DECISION on `strength_patch` in settings_modal/tabs/theme/colours.rs).
pub(crate) fn transparency_strength_patch(
    strength: f64,
    settings: &OnboardingSettings,
) -> Map<String, Value> {
    let value = strength.clamp(0.0, 100.0);
    let tints = |at_default: f64, gap: f64| {
        let sidebar = transparency_sidebar_tint(value, at_default).round();
        (sidebar, (sidebar + gap).round().clamp(0.0, 100.0))
    };
    let (dark_sidebar, dark_work) = tints(
        88.0,
        settings.glass_work_area_dark - settings.glass_sidebar_dark,
    );
    let (light_sidebar, light_work) = tints(
        93.0,
        settings.glass_work_area_light - settings.glass_sidebar_light,
    );
    let mut patch = Map::new();
    patch.insert(
        "windowGlassSidebarOpacityDark".into(),
        js_number(dark_sidebar),
    );
    patch.insert("windowGlassWorkAreaTintDark".into(), js_number(dark_work));
    patch.insert(
        "windowGlassSidebarOpacityLight".into(),
        js_number(light_sidebar),
    );
    patch.insert("windowGlassWorkAreaTintLight".into(), js_number(light_work));
    patch
}

/// A whole number is written as a JSON integer, the way `JSON.stringify` writes it.
pub(crate) fn js_number(value: f64) -> Value {
    if value.fract() == 0.0 && value.abs() < 1e15 {
        Value::from(value as i64)
    } else {
        serde_json::Number::from_f64(value)
            .map(Value::Number)
            .unwrap_or(Value::Null)
    }
}

/// `transparencyStrengthFromSettings`: where the slider sits, and whether the tints are exactly one of its stops.
pub(crate) fn transparency_strength(settings: &OnboardingSettings) -> (Option<f64>, f64) {
    let sidebar = settings.glass_sidebar_dark;
    let at_default = 88.0;
    let raw = if sidebar >= at_default {
        ((100.0 - sidebar) * TRANSPARENCY_STRENGTH_DEFAULT) / (100.0 - at_default)
    } else {
        100.0 - (sidebar * (100.0 - TRANSPARENCY_STRENGTH_DEFAULT)) / at_default
    };
    let nearest =
        ((raw / TRANSPARENCY_STRENGTH_STEP).round() * TRANSPARENCY_STRENGTH_STEP).clamp(0.0, 100.0);
    let patch = transparency_strength_patch(nearest, settings);
    let matches = |key: &str, value: f64| patch.get(key).and_then(Value::as_f64) == Some(value);
    let exact = (matches("windowGlassSidebarOpacityDark", settings.glass_sidebar_dark)
        && matches("windowGlassWorkAreaTintDark", settings.glass_work_area_dark)
        && matches(
            "windowGlassSidebarOpacityLight",
            settings.glass_sidebar_light,
        )
        && matches(
            "windowGlassWorkAreaTintLight",
            settings.glass_work_area_light,
        ))
    .then_some(nearest);
    (exact, nearest)
}

/// The desktop Computer Use runs on, for the copy that says what it asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ComputerUseDesktop {
    MacOs,
    Windows,
    LinuxX11,
    LinuxWayland,
}

impl ComputerUseDesktop {
    pub(crate) fn current() -> Self {
        if cfg!(target_os = "macos") {
            Self::MacOs
        } else if cfg!(target_os = "windows") {
            Self::Windows
        } else {
            Self::linux(
                std::env::var("XDG_SESSION_TYPE").ok().as_deref(),
                std::env::var_os("WAYLAND_DISPLAY").is_some(),
            )
        }
    }

    pub(crate) fn linux(session_type: Option<&str>, wayland_display: bool) -> Self {
        match session_type.map(str::trim) {
            Some(kind) if kind.eq_ignore_ascii_case("wayland") => Self::LinuxWayland,
            Some(kind) if kind.eq_ignore_ascii_case("x11") => Self::LinuxX11,
            _ if wayland_display => Self::LinuxWayland,
            _ => Self::LinuxX11,
        }
    }
}

/// One line under "what your computer asks": an icon, a name, why, and whether it opens the
/// system setting that grants it (macOS only).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ComputerUseGrant {
    pub(crate) icon: &'static str,
    pub(crate) name: &'static str,
    pub(crate) why: &'static str,
    pub(crate) opens: Option<ComputerUseGrantSetting>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ComputerUseGrantSetting {
    Accessibility,
    ScreenRecording,
}

/// What each desktop asks before agents can see and drive it.
///
/// CDXC:Onboarding 2026-10-28 WHY:
/// The Computer Use copy promised Accessibility and Screen Recording prompts on every computer, but
/// those are macOS's grants: on Windows and on Linux under X11 nothing asks, and on Wayland it
/// depends on the compositor (see the Wayland arm below). Each desktop now says what it really does.
pub(crate) struct ComputerUseCopy {
    /// The label above the grants while nothing is pending, and while macOS is asking.
    pub(crate) label: &'static str,
    pub(crate) asking_label: &'static str,
    pub(crate) grants: [ComputerUseGrant; 2],
    /// The toast after the switch is turned on.
    pub(crate) turned_on: &'static str,
}

pub(crate) fn computer_use_copy(desktop: ComputerUseDesktop) -> ComputerUseCopy {
    match desktop {
        ComputerUseDesktop::MacOs => ComputerUseCopy {
            label: "Your computer asks once for",
            asking_label: "Your computer is asking for",
            grants: [
                ComputerUseGrant {
                    icon: "shield",
                    name: "Accessibility",
                    why: "so agents can click and type",
                    opens: Some(ComputerUseGrantSetting::Accessibility),
                },
                ComputerUseGrant {
                    icon: "monitor",
                    name: "Screen Recording",
                    why: "so agents can see the screen",
                    opens: Some(ComputerUseGrantSetting::ScreenRecording),
                },
            ],
            turned_on: "Fast Computer & Browser use is installing. macOS will ask for Accessibility and Screen Recording.",
        },
        ComputerUseDesktop::Windows => ComputerUseCopy {
            label: "Windows asks for nothing",
            asking_label: "Windows asks for nothing",
            grants: [
                ComputerUseGrant {
                    icon: "monitor",
                    name: "No prompt",
                    why: "agents see and drive apps on this desktop",
                    opens: None,
                },
                ComputerUseGrant {
                    icon: "shield",
                    name: "Your session",
                    why: "only apps on your Windows desktop",
                    opens: None,
                },
            ],
            turned_on: "Fast Computer & Browser use is installing. Windows asks for no permission.",
        },
        ComputerUseDesktop::LinuxX11 => ComputerUseCopy {
            label: "X11 asks for nothing",
            asking_label: "X11 asks for nothing",
            grants: [
                ComputerUseGrant {
                    icon: "monitor",
                    name: "No prompt",
                    why: "agents see and drive apps on this display",
                    opens: None,
                },
                ComputerUseGrant {
                    icon: "shield",
                    name: "Your session",
                    why: "only windows on your X11 desktop",
                    opens: None,
                },
            ],
            turned_on: "Fast Computer & Browser use is installing. X11 asks for no permission.",
        },
        // CDXC:ComputerUse 2026-10-28 WHY: Hyprland and Sway hand the screen to cua-driver's native
        // Wayland backend without a prompt (screencopy, checked on Omarchy's Hyprland); GNOME and
        // KDE go through the screen-sharing portal (cua-driver LINUX.md), so only they ask.
        ComputerUseDesktop::LinuxWayland => ComputerUseCopy {
            label: "Wayland desktops differ",
            asking_label: "Wayland desktops differ",
            grants: [
                ComputerUseGrant {
                    icon: "monitor",
                    name: "Screen sharing",
                    why: "Hyprland and Sway allow it; GNOME and KDE ask once a session",
                    opens: None,
                },
                ComputerUseGrant {
                    icon: "shield",
                    name: "Clicks and typing",
                    why: "go to the window in front; some desktops limit them",
                    opens: None,
                },
            ],
            turned_on: "Fast Computer & Browser use is installing. GNOME and KDE ask to share the screen the first time an agent looks; Hyprland and Sway don't ask.",
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_launcher_only_agent_reads_as_not_installed() {
        let payload = serde_json::json!({ "agents": [
            { "agentId": "qoder", "cliInstalled": false, "cliInstallsOnDemand": true, "status": "cliMissing" },
            { "agentId": "claude", "cliInstalled": true, "hookInstalled": true, "status": "installed" },
        ]});
        let agents = detected_agents_from_hook_status(&payload, &[]);
        let qoder = agents
            .iter()
            .find(|agent| agent.agent_id == "qoder")
            .unwrap();
        assert!(!qoder.installed && qoder.installs_on_demand);
        let claude = agents
            .iter()
            .find(|agent| agent.agent_id == "claude")
            .unwrap();
        assert!(claude.installed && !claude.installs_on_demand);
        assert_eq!(
            installed_agents(&agents)
                .iter()
                .map(|agent| agent.agent_id.as_str())
                .collect::<Vec<_>>(),
            vec!["claude"]
        );
    }

    #[test]
    fn built_in_agents_and_helper_files_read_from_the_hook_status() {
        let home = std::env::var("HOME").unwrap_or_else(|_| "/Users/you".to_string());
        let payload = serde_json::json!({ "agents": [
            { "agentId": "claude", "cliInstalled": true, "hookInstalled": false, "status": "notRequired",
              "paths": [format!("{home}/.claude/settings.json")] },
            { "agentId": "grok", "cliInstalled": true, "hookInstalled": false, "status": "missing",
              "paths": [format!("{home}/.grok/hooks/ghostex-session.json")] },
        ]});
        let agents = detected_agents_from_hook_status(&payload, &[]);
        let claude = &agents[0];
        assert!(claude.built_in && claude.hooks_installed);
        let grok = &agents[1];
        assert!(!grok.built_in && !grok.hooks_installed);
        assert_eq!(
            grok.helper_file.as_deref(),
            Some("~/.grok/hooks/ghostex-session.json")
        );
        assert_eq!(home_relative("/etc/hooks.json"), "/etc/hooks.json");
    }

    #[test]
    fn the_agent_count_rounds_down_to_a_five() {
        let agent = |id: usize| CatalogAgent {
            agent_id: id.to_string(),
            name: id.to_string(),
            icon: String::new(),
        };
        assert_eq!(
            agent_count_label(&(0..23).map(agent).collect::<Vec<_>>()),
            "20+"
        );
        assert_eq!(
            agent_count_label(&(0..25).map(agent).collect::<Vec<_>>()),
            "25+"
        );
        assert_eq!(agent_count_label(&[]), "5+");
    }

    #[test]
    fn linux_session_picks_the_computer_use_copy() {
        assert_eq!(
            ComputerUseDesktop::linux(Some("wayland"), false),
            ComputerUseDesktop::LinuxWayland
        );
        assert_eq!(
            ComputerUseDesktop::linux(Some("x11"), true),
            ComputerUseDesktop::LinuxX11
        );
        assert_eq!(
            ComputerUseDesktop::linux(None, true),
            ComputerUseDesktop::LinuxWayland
        );
        assert_eq!(
            ComputerUseDesktop::linux(Some("tty"), false),
            ComputerUseDesktop::LinuxX11
        );
    }

    #[test]
    fn only_macos_promises_accessibility_and_screen_recording() {
        for desktop in [
            ComputerUseDesktop::Windows,
            ComputerUseDesktop::LinuxX11,
            ComputerUseDesktop::LinuxWayland,
        ] {
            let copy = computer_use_copy(desktop);
            assert!(copy.grants.iter().all(|grant| grant.opens.is_none()));
            for text in [copy.label, copy.turned_on] {
                assert!(
                    !text.contains("Accessibility") && !text.contains("Screen Recording"),
                    "{text}"
                );
            }
        }
        let mac = computer_use_copy(ComputerUseDesktop::MacOs);
        assert!(mac.grants.iter().all(|grant| grant.opens.is_some()));
    }

    fn settings_with(tints: [f64; 4]) -> OnboardingSettings {
        let mut settings = OnboardingSettings::from_object(&Map::new());
        [
            settings.glass_sidebar_dark,
            settings.glass_work_area_dark,
            settings.glass_sidebar_light,
            settings.glass_work_area_light,
        ] = tints;
        settings
    }

    fn tints(patch: &Map<String, Value>) -> [f64; 4] {
        [
            "windowGlassSidebarOpacityDark",
            "windowGlassWorkAreaTintDark",
            "windowGlassSidebarOpacityLight",
            "windowGlassWorkAreaTintLight",
        ]
        .map(|key| patch[key].as_f64().unwrap())
    }

    #[test]
    fn unsaved_tints_read_as_strength_twenty_and_stay_equal() {
        let settings = OnboardingSettings::from_object(&Map::new());
        assert_eq!(settings.glass_sidebar_dark, 61.0);
        assert_eq!(settings.glass_work_area_dark, 67.0);
        assert_eq!(settings.glass_sidebar_light, settings.glass_work_area_light);
        assert_eq!(transparency_strength(&settings), (Some(45.0), 45.0));
        let [dark_sidebar, dark_work, light_sidebar, light_work] =
            tints(&transparency_strength_patch(35.0, &settings));
        assert_eq!(dark_work - dark_sidebar, 6.0);
        assert_eq!(light_sidebar, light_work);
    }

    #[test]
    fn a_hand_set_gap_is_kept_and_clamped_at_the_ends() {
        let settings = settings_with([94.0, 89.0, 97.0, 99.0]);
        assert_eq!(transparency_strength(&settings), (Some(10.0), 10.0));
        assert_eq!(
            tints(&transparency_strength_patch(40.0, &settings)),
            [66.0, 61.0, 70.0, 72.0]
        );
        assert_eq!(
            tints(&transparency_strength_patch(0.0, &settings)),
            [100.0, 95.0, 100.0, 100.0]
        );
        assert_eq!(
            tints(&transparency_strength_patch(100.0, &settings)),
            [0.0, 0.0, 0.0, 2.0]
        );
    }
}

impl OnboardingSettings {
    /// The Experience preset every area's settings match, or `None` (Custom).
    pub(crate) fn experience(&self) -> Option<ghostex_settings_catalog::experience::Preset> {
        ghostex_settings_catalog::experience::overall(&|key: &str| {
            self.experience_values
                .get(key)
                .cloned()
                .unwrap_or(Value::Null)
        })
    }
}

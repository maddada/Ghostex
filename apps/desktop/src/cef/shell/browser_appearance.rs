use super::*;

/// CDXC:Browser 2026-12-08 DECISION:
/// The user picked "Add Match Ghostex and make it the default": the Browser overflow menu's Appearance offers Match Ghostex, System, Light and Dark, and Match Ghostex (pages asked for the look of Ghostex's own light or dark theme) is the default. Someone who already picked System, Light or Dark keeps it, since only a saved choice writes `gpui-browser-appearance.json`. Supersedes the 2026-09-08 System default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum BrowserPageAppearance {
    #[default]
    MatchGhostex,
    System,
    Light,
    Dark,
}

impl BrowserPageAppearance {
    pub(crate) const ALL: [Self; 4] = [Self::MatchGhostex, Self::System, Self::Light, Self::Dark];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::MatchGhostex => "Match Ghostex",
            Self::System => "System",
            Self::Light => "Light",
            Self::Dark => "Dark",
        }
    }

    /// The value saved in `gpui-browser-appearance.json`.
    fn stored_value(self) -> &'static str {
        match self {
            Self::MatchGhostex => "ghostex",
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    pub(crate) fn media_value(self) -> Option<&'static str> {
        match self {
            Self::MatchGhostex => Some(
                if crate::app::helpers::CHROME_LIGHT_APPEARANCE
                    .load(std::sync::atomic::Ordering::Relaxed)
                {
                    "light"
                } else {
                    "dark"
                },
            ),
            Self::Light => Some("light"),
            Self::Dark => Some("dark"),
            #[cfg(target_os = "macos")]
            Self::System => Some(if platform::system_uses_dark_page_appearance() {
                "dark"
            } else {
                "light"
            }),
            #[cfg(not(target_os = "macos"))]
            Self::System => None,
        }
    }
}

/// Whether Browser pages are in dark mode: the menu's Light or Dark, or what Match Ghostex or
/// System resolves to.
/// Outside macOS Chromium reads the desktop's setting itself on System (see `apply_page_color_scheme`),
/// so this takes the desktop appearance the app reads for its own System theme.
pub(crate) fn browser_pages_use_dark_mode() -> bool {
    match browser_page_appearance().media_value() {
        Some(value) => value == "dark",
        None => !crate::app::helpers::gpui_system_uses_light_appearance(),
    }
}

thread_local! {
    static BROWSER_PAGE_APPEARANCE: Cell<BrowserPageAppearance> = Cell::new(load_browser_page_appearance());
}

fn preference_path() -> PathBuf {
    crate::shared_settings::ghostex_storage_paths()
        .state_dir
        .join("gpui-browser-appearance.json")
}

fn load_browser_page_appearance() -> BrowserPageAppearance {
    let value = std::fs::read(preference_path())
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok());
    match value
        .as_ref()
        .and_then(|value| value["appearance"].as_str())
    {
        Some("system") => BrowserPageAppearance::System,
        Some("light") => BrowserPageAppearance::Light,
        Some("dark") => BrowserPageAppearance::Dark,
        _ => BrowserPageAppearance::MatchGhostex,
    }
}

pub(crate) fn browser_page_appearance() -> BrowserPageAppearance {
    BROWSER_PAGE_APPEARANCE.with(Cell::get)
}

pub(crate) fn set_browser_page_appearance(
    appearance: BrowserPageAppearance,
) -> std::io::Result<()> {
    let path = preference_path();
    std::fs::create_dir_all(path.parent().expect("browser appearance state directory"))?;
    let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
    let value = serde_json::json!({ "appearance": appearance.stored_value() });
    std::fs::write(&temporary, value.to_string())?;
    std::fs::rename(&temporary, &path)?;
    BROWSER_PAGE_APPEARANCE.with(|current| current.set(appearance));
    refresh_browser_page_appearances();
    Ok(())
}

pub(crate) fn refresh_browser_page_appearances() {
    refresh_chat_page_appearances();
    let browsers = SYSTEM_PAGE_APPEARANCE_CEF_NATIVE_VIEWS.with(|views| {
        CEF_BROWSERS_BY_NATIVE_VIEW.with(|browsers| {
            let browsers = browsers.borrow();
            views
                .borrow()
                .iter()
                .filter_map(|view| browsers.get(view).cloned())
                .collect::<Vec<_>>()
        })
    });
    for browser in browsers {
        apply_browser_page_appearance(&browser);
    }
}

thread_local! {
    /// CDXC:Theming 2026-09-12 WHY:
    /// The native app pins its own dark appearance, so app pages must read the OS preference independently and keep following it even when Browser appearance is overridden.
    pub(crate) static SYSTEM_APP_PAGE_APPEARANCE_CEF_NATIVE_VIEWS: RefCell<HashSet<usize>> = RefCell::new(HashSet::new());
}

pub(crate) fn system_page_color_scheme() -> Option<&'static str> {
    BrowserPageAppearance::System.media_value()
}

pub(crate) fn apply_page_color_scheme(browser: &cef::Browser, appearance: BrowserPageAppearance) {
    let Some(host) = browser.host() else {
        return;
    };
    /*
    CDXC:Browser 2026-09-08 WHY:
    macOS system detection must read the OS preference independently of NSApp's appearance, which can be pinned by the host.
    Apply the preference per Browser renderer because the Default profile shares its request context with app UI.
    On other platforms, an empty feature list restores Chromium's live system detection instead of overriding it with the old hardcoded light value.
    */
    let mut media_params = match cef::dictionary_value_create() {
        Some(params) => params,
        None => return,
    };
    media_params.set_string(Some(&CefString::from("media")), Some(&CefString::from("")));
    let mut features = match cef::list_value_create() {
        Some(features) => features,
        None => return,
    };
    if let Some(value) = appearance.media_value() {
        let Some(mut feature) = cef::dictionary_value_create() else {
            return;
        };
        feature.set_string(
            Some(&CefString::from("name")),
            Some(&CefString::from("prefers-color-scheme")),
        );
        feature.set_string(
            Some(&CefString::from("value")),
            Some(&CefString::from(value)),
        );
        features.set_dictionary(0, Some(&mut feature));
    }
    media_params.set_list(Some(&CefString::from("features")), Some(&mut features));
    host.execute_dev_tools_method(
        next_page_appearance_devtools_message_id(),
        Some(&CefString::from("Emulation.setEmulatedMedia")),
        Some(&mut media_params),
    );
}

pub(crate) fn refresh_chat_page_appearances() {
    let browsers = SYSTEM_APP_PAGE_APPEARANCE_CEF_NATIVE_VIEWS.with(|views| {
        CEF_BROWSERS_BY_NATIVE_VIEW.with(|browsers| {
            let browsers = browsers.borrow();
            views
                .borrow()
                .iter()
                .filter_map(|view| browsers.get(view).cloned())
                .collect::<Vec<_>>()
        })
    });
    for browser in browsers {
        apply_page_color_scheme(&browser, BrowserPageAppearance::System);
    }
}

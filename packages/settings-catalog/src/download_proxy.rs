//! Settings > Updates > Downloads: the proxy gxserver's component downloads go through (the
//! Language files, Collab, the Easy Connect helper and extensions, all from GitHub).
//!
//! CDXC:Updates 2026-12-10 WHY: GitHub issue #1538: behind a proxy, with `github.com` in `NO_PROXY`
//! (or no proxy variables reaching gxserver, a daemon that keeps the environment it started with),
//! every component download went straight to GitHub and failed, and nothing in the app could
//! change that. "Use the computer's proxy variables" reads `HTTPS_PROXY`/`ALL_PROXY` and honours
//! `NO_PROXY`, like the desktop's own downloads; "This address" sends the downloads through the
//! address typed here whatever `NO_PROXY` says; "Off" connects directly.
//! SEE-ALSO: server/src/components/proxy.rs (where gxserver applies it),
//! apps/desktop/src/app/window/settings_modal/tabs/updates/downloads.rs (the rows).
use serde_json::Value;

use crate::json::{opt, Opt};

/// Which proxy the downloads use.
pub const DOWNLOAD_PROXY: &str = "downloadProxy";
/// The address "This address" uses, such as `http://127.0.0.1:3067`.
pub const DOWNLOAD_PROXY_URL: &str = "downloadProxyUrl";

pub const DOWNLOAD_PROXY_ENVIRONMENT: &str = "environment";
pub const DOWNLOAD_PROXY_OFF: &str = "off";
pub const DOWNLOAD_PROXY_CUSTOM: &str = "custom";
pub const DOWNLOAD_PROXY_DEFAULT: &str = DOWNLOAD_PROXY_ENVIRONMENT;

pub const DOWNLOAD_PROXY_OPTIONS: &[Opt] = &[
    opt("Computer's proxy variables", DOWNLOAD_PROXY_ENVIRONMENT),
    opt("This address", DOWNLOAD_PROXY_CUSTOM),
    opt("Off", DOWNLOAD_PROXY_OFF),
];

/// The proxy a settings object picks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DownloadProxy {
    /// `HTTPS_PROXY`/`ALL_PROXY` from gxserver's environment, honouring `NO_PROXY`.
    Environment,
    /// Straight to the server.
    Off,
    /// This address, for every download. An empty address reads as `Environment`.
    Custom(String),
}

impl DownloadProxy {
    /// What `settings` pick (`None`: the default). A value this version doesn't know reads as the
    /// default.
    pub fn from_settings(settings: Option<&Value>) -> Self {
        let text = |key: &str| {
            settings
                .and_then(|settings| settings.get(key))
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or_default()
        };
        match text(DOWNLOAD_PROXY) {
            DOWNLOAD_PROXY_OFF => Self::Off,
            DOWNLOAD_PROXY_CUSTOM if !text(DOWNLOAD_PROXY_URL).is_empty() => {
                Self::Custom(text(DOWNLOAD_PROXY_URL).to_string())
            }
            _ => Self::Environment,
        }
    }
}

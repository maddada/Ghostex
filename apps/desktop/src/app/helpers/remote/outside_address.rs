//! Where a page on another computer's own localhost can be reached from this computer's browser:
//! at a port here that leads there over the computer's connection
//! (`browser_tunnel/passed_on_port.rs`).
//!
//! It replaced asking at the computer's saved address (its Tailscale name), which answered for
//! about half of the usual dev servers: the others listen only to their own computer.

use std::time::Duration;

use gpui::{AsyncApp, Context, WeakEntity, http_client::Url};

use crate::GhostexGpuiApp;

/// How long the computer's tunnel may take to start, the first time.
const TUNNEL_STARTS_WITHIN: Duration = Duration::from_secs(12);
const LOOKS_EVERY: Duration = Duration::from_millis(100);
/// How long a server may take to say anything.
const PATIENCE: Duration = Duration::from_secs(3);

impl GhostexGpuiApp {
    /// Hands `then` the address `url` has from here, `None` when nothing answers. Asked for the
    /// same page again meanwhile, the first look goes on.
    pub(crate) fn look_for_address_from_here(
        &mut self,
        url: String,
        machine_id: String,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Option<String>, &mut Context<Self>) + 'static,
    ) {
        let page = (machine_id, url);
        if self.outside_looks.contains(&page) {
            return;
        }
        self.outside_looks.push(page.clone());
        cx.spawn(async move |this, cx| {
            let (machine_id, url) = page.clone();
            let found = address_from_here(this.clone(), url, machine_id, cx).await;
            let _ = this.update(cx, |this, cx| {
                this.outside_looks.retain(|look| *look != page);
                then(this, found, cx);
            });
        })
        .detach();
    }
}

/// `url` as this computer's browser reaches it, when something answers there.
async fn address_from_here(
    app: WeakEntity<GhostexGpuiApp>,
    url: String,
    machine_id: String,
    cx: &mut AsyncApp,
) -> Option<String> {
    let mut url = Url::parse(url.trim()).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let there = url.port_or_known_default()?;
    // A server may tell a `*.localhost` name from others. The rest are one and the same.
    if !url.host_str()?.to_ascii_lowercase().ends_with(".localhost") {
        url.set_host(Some("localhost")).ok()?;
    }
    let mut waited = Duration::ZERO;
    let tunnel = loop {
        let found = app.update(cx, |app, cx| {
            let tunnel = app.ensure_remote_browser_tunnel(&machine_id, waited.is_zero(), cx);
            (tunnel, app.remote_browser_tunnel_starts(&machine_id))
        });
        match found.ok()? {
            (Some(tunnel), _) => break tunnel,
            (None, true) if waited < TUNNEL_STARTS_WITHIN => {
                cx.background_executor().timer(LOOKS_EVERY).await;
                waited += LOOKS_EVERY;
            }
            _ => return None,
        }
    };
    let passed_on = cx.background_executor().spawn(async move {
        let port = tunnel
            .pass_on(there, there)
            .or_else(|| tunnel.pass_on(there, 0))?;
        url.set_port(Some(port.here)).ok()?;
        if something_answers(url.as_str()) {
            return Some((url.to_string(), port));
        }
        if port.new {
            tunnel.end_passed_on(there);
        }
        None
    });
    let (url, port) = passed_on.await?;
    crate::app::remote_browser::remember_passed_on_port(&machine_id, port);
    Some(url)
}

/// CDXC:Browser 2026-12-28 WHY:
/// Asked with HEAD: the browser asks for the page right after, and an address that works once (a sign-in link) would be used up by a second GET. Whatever the server says counts, also an error page or a certificate made for its own computer: the browser shows that better than a notice. One that takes long is there too (a dev server builds a page when it is first asked for). Where no server listens, the connection closes at once.
fn something_answers(url: &str) -> bool {
    let tls = ureq::tls::TlsConfig::builder()
        // Nothing it says is used. The browser checks the certificate itself.
        .disable_verification(true)
        .build();
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(PATIENCE))
        .tls_config(tls)
        .proxy(None)
        .max_redirects(0)
        .http_status_as_error(false)
        .build();
    let answer = ureq::Agent::new_with_config(config).head(url).call();
    matches!(answer, Ok(_) | Err(ureq::Error::Timeout(_)))
}

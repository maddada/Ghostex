//! Where a page on another computer's own localhost can be reached from this computer's browser:
//! at a port here that leads there over the computer's connection
//! (`browser_tunnel/passed_on_port.rs`).
//!
//! The computer's Tailscale address comes first, where the page answers there
//! (`tailnet_address.rs`). This way is for the rest. It replaced asking only at the computer's saved address (its Tailscale name), which answered for
//! about half of the usual dev servers: the others listen only to their own computer.

use std::{net::Ipv4Addr, time::Duration};

use gpui::{AsyncApp, Context, WeakEntity, http_client::Url};

use ureq::unversioned::{
    resolver::{ResolvedSocketAddrs, Resolver},
    transport::{DefaultConnector, NextTimeout},
};

use crate::GhostexGpuiApp;
use crate::app::helpers::os_cli::notifications::gpui_copy_to_clipboard;
use crate::app::helpers::remote::config::gpui_remote_machine_is_off;
use crate::app::open_outside_notice::OutsideAddress;
use crate::app::remote_browser::{another_computer_had_port, remember_passed_on_port};
use crate::app::window::share_link_popover::ports_with_share_links;
use crate::shared_settings::shared_sidebar_settings_snapshot;

/// How long the computer's tunnel may take to start, the first time.
const TUNNEL_STARTS_WITHIN: Duration = Duration::from_secs(12);
const LOOKS_EVERY: Duration = Duration::from_millis(100);
/// How long a server may take to say anything.
const PATIENCE: Duration = Duration::from_secs(3);
/// A look that takes longer says so.
const SILENT_FOR: Duration = Duration::from_millis(800);

impl GhostexGpuiApp {
    /// Hands `then` the address `url` has from here, `None` when nothing answers. Asked for the
    /// same page again meanwhile, the first look goes on. `computer` is the machine's name.
    pub(crate) fn look_for_address_from_here(
        &mut self,
        url: String,
        machine_id: String,
        computer: String,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Option<String>, &mut Context<Self>) + 'static,
    ) {
        let page = (machine_id, url);
        if self.outside_looks.contains(&page) {
            return;
        }
        self.outside_looks.push(page.clone());
        let looked_for = page.clone();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SILENT_FOR).await;
            let _ = this.update(cx, |this, cx| {
                if this.outside_looks.contains(&looked_for) {
                    let words =
                        ghostex_i18n::tr_args("Reaching {computer}…", &[("computer", &computer)]);
                    this.dispatch_gpui_app_modal_toast("info", &words, "", cx);
                }
            });
        })
        .detach();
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

impl GhostexGpuiApp {
    /// Copies the address of a page so that it opens in this computer's browser too. `machine_id` is
    /// the computer the page is on, `None` for this one.
    pub(crate) fn copy_page_address(
        &mut self,
        url: String,
        machine_id: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let copy = |url: String, cx: &mut Context<Self>| {
            gpui_copy_to_clipboard(gpui::ClipboardItem::new_string(url), cx);
        };
        let (machine_id, computer) = match self.browser_tab_outside_address(&url, machine_id) {
            OutsideAddress::Opens(url) => return copy(url, cx),
            OutsideAddress::OnComputer { machine_id, name } => (machine_id, name),
        };
        let written = url.clone();
        let name = computer.clone();
        self.look_for_address_from_here(url, machine_id, computer, cx, move |app, found, cx| {
            if let Some(found) = found {
                return copy(found, cx);
            }
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(written));
            let title = ghostex_i18n::tr("Address copied");
            let words =
                ghostex_i18n::tr_args("It only works on {computer}.", &[("computer", &name)]);
            app.dispatch_gpui_app_modal_toast("warning", title, &words, cx);
        });
    }
}

/// `url` as this computer's browser reaches it, when something answers there.
async fn address_from_here(
    app: WeakEntity<GhostexGpuiApp>,
    url: String,
    machine_id: String,
    cx: &mut AsyncApp,
) -> Option<String> {
    let look = app.update(cx, |app, _| app.tailnet_look(&url, Some(&machine_id)));
    if let Some(look) = look.ok().flatten() {
        let found = cx
            .background_executor()
            .spawn(async move { look.address() });
        if let Some(found) = found.await {
            return Some(found);
        }
    }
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
            // Another window may still hold the tunnel of a computer that is off here.
            let settings = shared_sidebar_settings_snapshot();
            if !app.remote_gxserver_connections.contains_key(&machine_id)
                || gpui_remote_machine_is_off(settings.object(), &machine_id)
            {
                return (None, false);
            }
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
    // A tab of the other computer's page would show this one's, with its cookies.
    let another_had_it = another_computer_had_port(&machine_id, there);
    let passed_on = cx.background_executor().spawn(async move {
        if !tunnel.takes_connection(there) {
            return None;
        }
        // CDXC:Sharing 2026-12-28 WHY:
        // A Share Link of this computer's port would show the other computer's page to strangers. gxserver closes such a link too, but its look at the port may be some seconds old.
        let shared = ports_with_share_links().await;
        let same_number = !another_had_it
            && shared
                .as_ref()
                .is_some_and(|shared| !shared.contains(&there));
        let port = same_number
            .then(|| tunnel.pass_on(there, there))
            .flatten()
            .or_else(|| tunnel.pass_on(there, 0))?;
        if port.new && shared.is_some_and(|shared| shared.contains(&port.here)) {
            tunnel.end_passed_on(there);
            return None;
        }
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
    remember_passed_on_port(&machine_id, port);
    Some(url)
}

/// CDXC:Browser 2026-12-28 WHY:
/// Asked with HEAD: the browser asks for the page right after, and an address that works once (a sign-in link) would be used up by a second GET. Whatever the server says counts, also an error page or a certificate made for its own computer: the browser shows that better than a notice. One that takes long is there too (a dev server builds a page when it is first asked for). Where no server listens, `takes_connection` said so, or SSH closes the connection at once.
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
    let answer = ureq::Agent::with_parts(config, DefaultConnector::default(), ThisComputer)
        .head(url)
        .call();
    matches!(answer, Ok(_) | Err(ureq::Error::Timeout(_)))
}

/// Browsers take every `*.localhost` name as this computer. The system's look-up may not know it.
#[derive(Debug)]
struct ThisComputer;

impl Resolver for ThisComputer {
    fn resolve(
        &self,
        uri: &ureq::http::Uri,
        _: &ureq::config::Config,
        _: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let port = uri.port_u16().ok_or(ureq::Error::HostNotFound)?;
        let mut found = self.empty();
        found.push((Ipv4Addr::LOCALHOST, port).into());
        Ok(found)
    }
}

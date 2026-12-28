//! Where a page on another computer's own localhost can be reached from this computer's browser.

/// `url` at the computer's saved address, when that is a private-network one and the page answers
/// there. Asks the network, so never
/// on the main thread. It opens no port or forward: a server that listens only to its own computer
/// does not answer.
#[cfg(not(ghostex_web))]
pub(crate) fn answering_address(url: &str, machine_id: &str) -> Option<String> {
    let host = computer_host(machine_id)?;
    let there = url_at_host(url, &host)?;
    (is_on_private_network(&host) && page_answers(&there)).then_some(there)
}

#[cfg(ghostex_web)]
pub(crate) fn answering_address(_url: &str, _machine_id: &str) -> Option<String> {
    None
}

#[cfg(not(ghostex_web))]
mod native {
    use std::time::Duration;

    use gpui::http_client::Url;

    use crate::app::helpers::remote::browser_route::ip_is_private;
    use crate::app::helpers::remote::config::gpui_remote_machine_config_from_settings;
    use crate::app::helpers::remote::ssh_connection_share::gpui_remote_ssh_host_name;
    use crate::app::helpers::remote::types::GpuiRemoteMachineTransport;
    use crate::shared_settings;

    /// The first click waits for this.
    const PATIENCE: Duration = Duration::from_millis(1200);

    /// The host its SSH connection goes to. One reached by Easy Connect has only a forward on this
    /// computer, which leads to its SSH server and to no page.
    pub(super) fn computer_host(machine_id: &str) -> Option<String> {
        let settings = shared_settings::shared_sidebar_settings_snapshot();
        let config = gpui_remote_machine_config_from_settings(settings.object(), machine_id)?;
        if config.transport != GpuiRemoteMachineTransport::Ssh {
            return None;
        }
        gpui_remote_ssh_host_name(&config)
    }

    /// CDXC:Browser 2026-12-28 WHY:
    /// Outside SSH the page and its address, with any token in it, go over the network as they are. On the internet everyone on the way could read them, so there the notice comes first.
    pub(super) fn is_on_private_network(host: &str) -> bool {
        use std::net::ToSocketAddrs as _;

        let host = host.trim_matches(['[', ']']).to_string();
        let (found, addresses) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = found.send((host.as_str(), 0).to_socket_addrs().map(Vec::from_iter));
        });
        matches!(addresses.recv_timeout(PATIENCE), Ok(Ok(all))
            if !all.is_empty() && all.iter().all(|address| ip_is_private(address.ip())))
    }

    fn is_loopback(host: &str) -> bool {
        let host = host.trim_matches(['[', ']']).trim_end_matches('.');
        host.eq_ignore_ascii_case("localhost")
            || host.to_ascii_lowercase().ends_with(".localhost")
            || host
                .parse::<std::net::IpAddr>()
                .is_ok_and(|ip| ip.is_loopback() || ip.is_unspecified())
    }

    /// `None` for a `*.localhost` name, which its server tells apart from others by that name, and
    /// for a computer whose address is this one's own.
    pub(super) fn url_at_host(url: &str, host: &str) -> Option<String> {
        let mut url = Url::parse(url.trim()).ok()?;
        let named = url.host_str()?.to_ascii_lowercase().ends_with(".localhost");
        if named || is_loopback(host) || !matches!(url.scheme(), "http" | "https") {
            return None;
        }
        let host = match host.contains(':') && !host.starts_with('[') {
            true => format!("[{host}]"),
            false => host.to_string(),
        };
        url.set_host(Some(&host)).ok()?;
        Some(url.to_string())
    }

    /// CDXC:Browser 2026-12-28 WHY:
    /// Asked with HEAD: the browser asks for the page right after, and an address that works once (a sign-in link) would be used up by a second GET. A dev server that refuses unknown host names answers 403, and one that sends every visitor on to its own localhost leads nowhere from here, so neither counts as an answer.
    pub(super) fn page_answers(url: &str) -> bool {
        let tls = ureq::tls::TlsConfig::builder()
            .root_certs(ureq::tls::RootCerts::PlatformVerifier)
            .build();
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(PATIENCE))
            .tls_config(tls)
            .proxy(None)
            .max_redirects(0)
            .http_status_as_error(false)
            .build();
        let Ok(answer) = ureq::Agent::new_with_config(config).head(url).call() else {
            return false;
        };
        let status = answer.status().as_u16();
        let sent_to = answer
            .headers()
            .get("location")
            .and_then(|to| Url::parse(url).ok()?.join(to.to_str().ok()?).ok());
        let leads_back = sent_to.is_some_and(|to| to.host_str().is_some_and(is_loopback));
        // 405 and 501: it knows no HEAD.
        (status < 400 && !leads_back) || matches!(status, 405 | 501)
    }
}
#[cfg(not(ghostex_web))]
use native::*;

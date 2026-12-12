//! A browser sign-in that ends on a local address of the computer running the login (Codex's
//! `http://127.0.0.1:1455/auth/callback?code=…&state=…`), finished from another device: the
//! browser there can't load that last page, so the person pastes its address and Ghostex on the
//! computer running the login delivers it to the login's local listener.
//!
//! CDXC:AgentProviders 2026-12-12 DECISION:
//! User picked "Paste the last page's address" (Q1438) for when Codex's code sign-in is turned off in their ChatGPT workspace, and "Yes, the same" (Q1439) for Settings › Accounts. Codex's code sign-in (`--device-auth`) is used from another device (Q1436), but ChatGPT refuses it on its own page when a workspace has it off, and the login can't tell; so the card offers "Sign in another way", which runs the usual `codex login`, and the device shows its page and a box for the address the last page tried to load.
//! CDXC:Security 2026-12-12 WHY: the pasted address is delivered only to the listener the running login's own sign-in page names (its `redirect_uri`, on this computer's loopback), only with that page's `state`, and only once. Nothing else a paste holds is fetched, so a pasted address can't make gxserver call anything but the login it was shown for. Like a pasted code, it is never logged or kept.
//! SEE-ALSO: agent_sign_in.rs (`send_code`), accounts/setup.rs (`setupInput`), packages/gx-chat-core/src/questions/sign_in.rs.

use std::time::Duration;

/// Where the sign-in page sends the browser back to, as long as it is this computer's loopback.
fn local_return(sign_in_page: &str) -> Option<url::Url> {
    let page = url::Url::parse(sign_in_page).ok()?;
    let redirect = page
        .query_pairs()
        .find(|(key, _)| key == "redirect_uri")
        .map(|(_, value)| value.into_owned())?;
    let redirect = url::Url::parse(&redirect).ok()?;
    (redirect.scheme() == "http" && is_loopback(redirect.host_str()?) && redirect.port().is_some())
        .then_some(redirect)
}

fn is_loopback(host: &str) -> bool {
    matches!(host, "127.0.0.1" | "localhost" | "[::1]" | "::1")
}

fn state_of(url: &url::Url) -> Option<String> {
    url.query_pairs()
        .find(|(key, _)| key == "state")
        .map(|(_, value)| value.into_owned())
        .filter(|state| !state.is_empty())
}

/// Whether the sign-in page ends on a local address of this computer, so its last page's address
/// can be pasted from another device.
pub(crate) fn takes_address(sign_in_page: &str) -> bool {
    local_return(sign_in_page).is_some()
}

/// The address to deliver for what was pasted, checked against the running login's own sign-in
/// page: the page's local return address with the pasted `code` and `state`.
pub(crate) fn address_to_deliver(pasted: &str, sign_in_page: &str) -> Result<String, &'static str> {
    const NOT_IT: &str = "Paste the whole address of the page the sign-in ended on. It starts with http://localhost or http://127.0.0.1.";
    let mut target = local_return(sign_in_page)
        .ok_or("This sign-in doesn't take an address. Start it again.")?;
    let pasted = url::Url::parse(pasted.trim()).map_err(|_| NOT_IT)?;
    if pasted.scheme() != "http"
        || !pasted.host_str().is_some_and(is_loopback)
        || pasted.port() != target.port()
        || pasted.path() != target.path()
    {
        return Err(NOT_IT);
    }
    let page = url::Url::parse(sign_in_page).map_err(|_| NOT_IT)?;
    let code = pasted
        .query_pairs()
        .find(|(key, _)| key == "code")
        .map(|(_, value)| value.into_owned())
        .filter(|code| !code.is_empty())
        .ok_or(NOT_IT)?;
    if state_of(&pasted).is_none() || state_of(&pasted) != state_of(&page) {
        return Err("That address is from an earlier sign-in. Paste the address from the newest sign-in page.");
    }
    target
        .query_pairs_mut()
        .clear()
        .append_pair("code", &code)
        .append_pair("state", &state_of(&pasted).unwrap_or_default());
    // Always the IPv4 loopback the login listens on, whatever name the paste used.
    let _ = target.set_host(Some("127.0.0.1"));
    Ok(target.into())
}

/// Hands the address to the login's local listener. `Err` with a sentence for the card when the
/// login refused it or wasn't listening.
pub(crate) fn deliver(address: &str) -> Result<(), String> {
    let agent: ureq::Agent = crate::http_agent::config()
        .timeout_connect(Some(Duration::from_secs(5)))
        .timeout_global(Some(Duration::from_secs(30)))
        .http_status_as_error(false)
        .build()
        .into();
    match agent.get(address).call() {
        Ok(response) if response.status().as_u16() < 400 => Ok(()),
        Ok(_) => Err(
            "That address wasn't accepted. Try again, and paste the address from the new page."
                .to_string(),
        ),
        Err(_) => Err("The sign-in stopped waiting for its address. Start it again.".to_string()),
    }
}

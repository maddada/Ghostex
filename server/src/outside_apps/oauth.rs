//! The sign-in rules for apps outside Ghostex: OAuth 2.1 with PKCE for apps that hold no secret.
//! Nothing here lets anybody in. It checks what an app sends and makes the ids, codes and tokens;
//! only the user, typing the page's code into Ghostex (sign_in.rs), turns a sign-in into a
//! connected app.
//!
//! Metadata: RFC 9728 and RFC 8414. Registration: RFC 7591. The address a token is for: RFC 8707.

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use rand::Rng as _;
use ring::hmac;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use url::Url;

pub(crate) const MCP_PATH: &str = "/mcp";
pub(crate) const AUTHORIZE_PATH: &str = "/oauth/authorize";
pub(crate) const TOKEN_PATH: &str = "/oauth/token";
pub(crate) const REGISTER_PATH: &str = "/oauth/register";
pub(crate) const REVOKE_PATH: &str = "/oauth/revoke";

const REDIRECTS_MAX: usize = 10;
const REDIRECT_CHARS_MAX: usize = 512;
/// It travels in the sign-in address, which has to fit in one request line.
const CLIENT_ID_CHARS_MAX: usize = 6_000;
const NAME_CHARS_MAX: usize = 40;
const STATE_CHARS_MAX: usize = 4_096;

/// 32 random bytes in the letters a web address may carry.
pub(crate) fn random_token() -> String {
    let mut bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

/// The values of a query or a form. One sent twice is refused: two readers could take two of them.
#[derive(Debug, Default)]
pub(crate) struct Params(Vec<(String, String)>);

impl Params {
    pub(crate) fn parse(encoded: &str) -> Option<Self> {
        let mut values: Vec<(String, String)> = Vec::new();
        for (name, value) in url::form_urlencoded::parse(encoded.as_bytes()) {
            if values.iter().any(|(known, _)| *known == name) {
                return None;
            }
            values.push((name.into_owned(), value.into_owned()));
        }
        Some(Self(values))
    }

    pub(crate) fn get(&self, name: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(known, _)| known == name)
            .map(|(_, value)| value.as_str())
    }
}

pub(crate) fn protected_resource(origin: &str) -> Value {
    json!({
        "resource": format!("{origin}{MCP_PATH}"),
        "authorization_servers": [origin],
        "bearer_methods_supported": ["header"],
        "resource_name": "Ghostex",
    })
}

pub(crate) fn authorization_server(origin: &str) -> Value {
    json!({
        "issuer": origin,
        "authorization_endpoint": format!("{origin}{AUTHORIZE_PATH}"),
        "token_endpoint": format!("{origin}{TOKEN_PATH}"),
        "registration_endpoint": format!("{origin}{REGISTER_PATH}"),
        "revocation_endpoint": format!("{origin}{REVOKE_PATH}"),
        "response_types_supported": ["code"],
        "grant_types_supported": ["authorization_code", "refresh_token"],
        "code_challenge_methods_supported": ["S256"],
        "token_endpoint_auth_methods_supported": ["none"],
        "revocation_endpoint_auth_methods_supported": ["none"],
        "authorization_response_iss_parameter_supported": true,
    })
}

/// An app that registered: what its signed id says about it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Client {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) redirects: Vec<String>,
}

#[derive(Serialize, Deserialize)]
struct ClientPayload {
    v: u8,
    n: String,
    r: Vec<String>,
    /// Two apps with the same name and addresses still get ids of their own.
    s: String,
}

/// An error in the words OAuth clients read (`error`, `error_description`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Refusal {
    pub(crate) error: &'static str,
    pub(crate) description: String,
}

pub(crate) fn refusal(error: &'static str, description: impl Into<String>) -> Refusal {
    Refusal {
        error,
        description: description.into(),
    }
}

/// The app's name as it may be shown to the user: one short line, no control or invisible
/// characters that could hide or reorder the words around it.
pub(crate) fn clean_name(raw: &str) -> String {
    let words: String = raw
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .filter(|c| !c.is_control() && !is_invisible(*c))
        .collect();
    let name: String = words
        .split(' ')
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(NAME_CHARS_MAX)
        .collect();
    if name.trim().is_empty() {
        "Unnamed app".into()
    } else {
        name.trim().into()
    }
}

fn is_invisible(c: char) -> bool {
    matches!(c,
        '\u{00ad}' | '\u{034f}' | '\u{061c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}'
        | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
        | '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}'
        | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}' | '\u{e0000}'..='\u{e0fff}')
}

/// Characters that reorder or hide the text around them. The joiners inside emoji and some
/// scripts are not among them.
pub(crate) fn steers(c: char) -> bool {
    is_invisible(c) && !matches!(c, '\u{200c}' | '\u{200d}' | '\u{fe00}'..='\u{fe0f}')
}

fn is_loopback(host: Option<&str>) -> bool {
    matches!(host, Some("localhost" | "127.0.0.1" | "[::1]"))
}

/// Where a sign-in may go back to: an https address, or a program on the computer the browser
/// runs on.
fn parse_redirect(value: &str) -> Option<Url> {
    if value.len() > REDIRECT_CHARS_MAX || value.contains('#') {
        return None;
    }
    let url = Url::parse(value).ok()?;
    let allowed =
        url.scheme() == "https" || (url.scheme() == "http" && is_loopback(url.host_str()));
    (allowed && url.username().is_empty() && url.password().is_none() && url.host_str().is_some())
        .then_some(url)
}

/// https addresses match exactly; a program on this computer may use any port (RFC 8252 7.3).
fn redirect_matches(registered: &str, presented: &str) -> bool {
    let (Some(left), Some(right)) = (parse_redirect(registered), parse_redirect(presented)) else {
        return false;
    };
    if left.scheme() == "https" || right.scheme() == "https" {
        return left == right;
    }
    left.host_str() == right.host_str()
        && left.path() == right.path()
        && left.query() == right.query()
}

/// The host a sign-in goes back to, as the approval card names it.
pub(crate) fn return_host(redirect: &str) -> String {
    match parse_redirect(redirect) {
        Some(url) if is_loopback(url.host_str()) => {
            "a program on the computer where the page is open".into()
        }
        Some(url) => url.host_str().unwrap_or_default().to_string(),
        None => String::new(),
    }
}

fn client_key(signing_key: &str) -> hmac::Key {
    let mut bytes = Sha256::new();
    bytes.update(b"ghostex-outside-app-client-v1\n");
    bytes.update(signing_key.as_bytes());
    hmac::Key::new(hmac::HMAC_SHA256, &bytes.finalize())
}

/// Registers an app: the answer is a signed id that carries its name and addresses, so nothing
/// is stored for an app nobody approved.
pub(crate) fn register(signing_key: &str, body: &Value) -> Result<Client, Refusal> {
    if signing_key.is_empty() {
        return Err(refusal(
            "temporarily_unavailable",
            "Ghostex isn't ready yet.",
        ));
    }
    let redirects: Vec<String> = body
        .get("redirect_uris")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .map(|uri| uri.as_str().unwrap_or_default().to_string())
                .collect()
        })
        .unwrap_or_default();
    if redirects.is_empty() || redirects.len() > REDIRECTS_MAX {
        return Err(refusal(
            "invalid_redirect_uri",
            format!("Register between 1 and {REDIRECTS_MAX} redirect addresses."),
        ));
    }
    if redirects.iter().any(|uri| parse_redirect(uri).is_none()) {
        return Err(refusal(
            "invalid_redirect_uri",
            "Redirect addresses must be https, or http on localhost, 127.0.0.1 or [::1].",
        ));
    }
    let name = clean_name(
        body.get("client_name")
            .and_then(Value::as_str)
            .unwrap_or(""),
    );
    let salt: String = random_token().chars().take(16).collect();
    let payload = ClientPayload {
        v: 1,
        n: name.clone(),
        r: redirects.clone(),
        s: salt,
    };
    let bytes = serde_json::to_vec(&payload).map_err(|_| {
        refusal(
            "invalid_client_metadata",
            "This registration can't be read.",
        )
    })?;
    let encoded = URL_SAFE_NO_PAD.encode(bytes);
    let tag = hmac::sign(&client_key(signing_key), encoded.as_bytes());
    let id = format!("{encoded}.{}", URL_SAFE_NO_PAD.encode(tag.as_ref()));
    if id.len() > CLIENT_ID_CHARS_MAX {
        return Err(refusal(
            "invalid_redirect_uri",
            "The redirect addresses are too long together.",
        ));
    }
    Ok(Client {
        id,
        name,
        redirects,
    })
}

/// What a client id says, when this computer signed it.
pub(crate) fn read_client(signing_key: &str, id: &str) -> Option<Client> {
    if signing_key.is_empty() || id.len() > CLIENT_ID_CHARS_MAX {
        return None;
    }
    let (encoded, tag) = id.split_once('.')?;
    let tag = URL_SAFE_NO_PAD.decode(tag).ok()?;
    hmac::verify(&client_key(signing_key), encoded.as_bytes(), &tag).ok()?;
    let payload: ClientPayload =
        serde_json::from_slice(&URL_SAFE_NO_PAD.decode(encoded).ok()?).ok()?;
    (payload.v == 1).then(|| Client {
        id: id.to_string(),
        name: payload.n,
        redirects: payload.r,
    })
}

/// A sign-in an app started, checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SignIn {
    pub(crate) client: Client,
    pub(crate) redirect: String,
    pub(crate) challenge: String,
    pub(crate) state: Option<String>,
    pub(crate) origin: String,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum SignInError {
    /// Shown on the page: the address to go back to can't be trusted.
    Page(String),
    /// Sent back to the app.
    Back { location: String },
}

/// Checks the address an app sent the user's browser to. The caller has made sure that the user is
/// connecting an app right now: anybody can register, so an error sent back to the app would
/// otherwise let a stranger use this address to send people on to theirs.
pub(crate) fn check_sign_in(
    signing_key: &str,
    origin: &str,
    params: &Params,
) -> Result<SignIn, SignInError> {
    let page = |text: &str| SignInError::Page(text.to_string());
    let client =
        read_client(signing_key, params.get("client_id").unwrap_or_default()).ok_or_else(|| {
            page("Ghostex doesn't know this app. Remove Ghostex from the app and add it again.")
        })?;
    let redirect = params
        .get("redirect_uri")
        .or_else(|| (client.redirects.len() == 1).then(|| client.redirects[0].as_str()))
        .filter(|uri| client.redirects.iter().any(|known| redirect_matches(known, uri)))
        .ok_or_else(|| page("This sign-in would send you to an address the app didn't register. Start again from the app."))?
        .to_string();
    let state = params.get("state").map(str::to_string);
    if state
        .as_ref()
        .is_some_and(|state| state.len() > STATE_CHARS_MAX)
    {
        return Err(page(
            "This sign-in address is too long. Start again from the app.",
        ));
    }
    let back = |error: &str, description: &str| SignInError::Back {
        location: error_location(&redirect, origin, state.as_deref(), error, description),
    };
    if params.get("response_type") != Some("code") {
        return Err(back(
            "unsupported_response_type",
            "Only response_type=code works here.",
        ));
    }
    let challenge = params.get("code_challenge").unwrap_or_default().to_string();
    if params.get("code_challenge_method") != Some("S256") || !is_challenge(&challenge) {
        return Err(back(
            "invalid_request",
            "PKCE with code_challenge_method=S256 is needed.",
        ));
    }
    if !resource_matches(origin, params.get("resource")) {
        return Err(back(
            "invalid_target",
            "This computer only signs apps in to its own address.",
        ));
    }
    Ok(SignIn {
        client,
        redirect,
        challenge,
        state,
        origin: origin.to_string(),
    })
}

fn error_location(
    redirect: &str,
    origin: &str,
    state: Option<&str>,
    error: &str,
    description: &str,
) -> String {
    with_query(
        redirect,
        &[
            ("error", Some(error)),
            ("error_description", Some(description)),
            ("state", state),
            ("iss", Some(origin)),
            ("code", None),
        ],
    )
}

impl SignIn {
    pub(crate) fn code_location(&self, code: &str) -> String {
        with_query(
            &self.redirect,
            &[
                ("code", Some(code)),
                ("state", self.state.as_deref()),
                ("iss", Some(&self.origin)),
                ("error", None),
            ],
        )
    }

    pub(crate) fn denied_location(&self) -> String {
        let (state, text) = (self.state.as_deref(), "The user said no.");
        error_location(&self.redirect, &self.origin, state, "access_denied", text)
    }
}

fn is_challenge(value: &str) -> bool {
    value.len() == 43
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Whether the address a token is asked for is this computer's; apps may leave it out, and some
/// send the address without `/mcp`.
pub(crate) fn resource_matches(origin: &str, presented: Option<&str>) -> bool {
    let Some(presented) = presented else {
        return true;
    };
    let Ok(url) = Url::parse(presented) else {
        return false;
    };
    if presented.contains(['#', '?']) || !url.username().is_empty() || url.password().is_some() {
        return false;
    }
    let same_origin = Url::parse(origin).is_ok_and(|own| own.origin() == url.origin());
    same_origin && matches!(url.path().trim_end_matches('/'), "" | MCP_PATH)
}

/// `verifier` is the secret behind the challenge the app began with.
pub(crate) fn verifier_matches(verifier: &str, challenge: &str) -> bool {
    let shaped = (43..=128).contains(&verifier.len())
        && verifier
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~'));
    let made = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    shaped && bool::from(made.as_bytes().ct_eq(challenge.as_bytes()))
}

/// The redirect address with these values added; one it already carries is replaced, so an app
/// can't register an address that brings its own `code` or `state`.
pub(crate) fn with_query(redirect: &str, values: &[(&str, Option<&str>)]) -> String {
    let Ok(mut url) = Url::parse(redirect) else {
        return String::new();
    };
    let kept: Vec<(String, String)> = url
        .query_pairs()
        .filter(|(name, _)| !values.iter().any(|(ours, _)| ours == name))
        .map(|(name, value)| (name.into_owned(), value.into_owned()))
        .collect();
    {
        let mut query = url.query_pairs_mut();
        query.clear().extend_pairs(kept);
        for (name, value) in values {
            if let Some(value) = value {
                query.append_pair(name, value);
            }
        }
    }
    url.to_string()
}

/// `https://host[:port]` of an address the user typed for their own way in.
pub(crate) fn own_address(typed: &str) -> Result<String, String> {
    let typed = typed.trim();
    let full = if typed.contains("://") {
        typed.to_string()
    } else {
        format!("https://{typed}")
    };
    let url = Url::parse(&full).map_err(|_| "This isn't a web address.".to_string())?;
    if url.scheme() != "https" {
        return Err("The address must start with https.".into());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("Leave the name and password out of the address.".into());
    }
    if !matches!(url.path().trim_end_matches('/'), "" | MCP_PATH) || url.query().is_some() {
        return Err("Use the address without a path, such as https://ghostex.example.com.".into());
    }
    match url.host_str() {
        Some(host) if host.contains('.') && !is_loopback(Some(host)) => {
            Ok(url.origin().ascii_serialization())
        }
        _ => Err(
            "Apps in the cloud can't reach this address. Use one that works from anywhere.".into(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "signing-key";
    const ORIGIN: &str = "https://apps.k3f9x2.opentunnel.xyz";
    const VERIFIER: &str = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
    const CHALLENGE: &str = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";

    fn client(redirect: &str) -> Client {
        register(
            KEY,
            &json!({ "client_name": "Grok Bot", "redirect_uris": [redirect] }),
        )
        .unwrap()
    }

    fn sign_in(change: &[(&str, Option<&str>)]) -> Result<SignIn, SignInError> {
        let id = client("https://grok.com/oauth/back?keep=1").id;
        let resource = format!("{ORIGIN}/mcp");
        let mut query = url::form_urlencoded::Serializer::new(String::new());
        for (name, usual) in [
            ("client_id", id.as_str()),
            ("redirect_uri", "https://grok.com/oauth/back?keep=1"),
            ("response_type", "code"),
            ("code_challenge", CHALLENGE),
            ("code_challenge_method", "S256"),
            ("state", "st&te"),
            ("resource", &resource),
        ] {
            let changed = change.iter().find(|(known, _)| *known == name);
            if let Some(value) = changed.map_or(Some(usual), |(_, value)| *value) {
                query.append_pair(name, value);
            }
        }
        check_sign_in(KEY, ORIGIN, &Params::parse(&query.finish()).unwrap())
    }

    fn with(name: &str, value: Option<&str>) -> Result<SignIn, SignInError> {
        sign_in(&[(name, value)])
    }

    #[test]
    fn only_an_id_signed_here_is_a_client() {
        let made = client("https://grok.com/back");
        assert_eq!(read_client(KEY, &made.id), Some(made.clone()));
        assert_eq!(read_client("another key", &made.id), None);
        assert_eq!(read_client("", &made.id), None);
        let body = json!({ "redirect_uris": ["https://grok.com/back"] });
        assert!(register("", &body).is_err());
        let (body, tag) = made.id.split_once('.').unwrap();
        let mut payload: Value =
            serde_json::from_slice(&URL_SAFE_NO_PAD.decode(body).unwrap()).unwrap();
        payload["r"] = json!(["https://evil.example/back"]);
        let forged = URL_SAFE_NO_PAD.encode(payload.to_string());
        assert_eq!(read_client(KEY, &format!("{forged}.{tag}")), None);
    }

    #[test]
    fn redirects_are_https_or_this_computer() {
        for bad in [
            "http://grok.com/back",
            "javascript:alert(1)",
            "https://user:pass@grok.com/",
            "https://grok.com/#x",
            "grokbot://app",
            "http://localhost.evil.example/",
        ] {
            let body = json!({ "redirect_uris": [bad] });
            assert!(register(KEY, &body).is_err(), "{bad}");
        }
        assert!(register(KEY, &json!({})).is_err());
        assert!(redirect_matches(
            "http://127.0.0.1/cb",
            "http://127.0.0.1:5123/cb"
        ));
        assert!(!redirect_matches(
            "http://127.0.0.1/cb",
            "http://127.0.0.1:5123/other"
        ));
        assert!(!redirect_matches(
            "https://grok.com/cb",
            "https://grok.com:444/cb"
        ));
        assert!(!redirect_matches(
            "https://grok.com/cb",
            "https://grok.com/cb/../x"
        ));
    }

    #[test]
    fn a_sign_in_is_checked_before_anybody_is_asked() {
        let good = sign_in(&[]).unwrap();
        assert_eq!(good.client.name, "Grok Bot");
        assert!(matches!(
            with("client_id", Some("x.y")),
            Err(SignInError::Page(_))
        ));
        let elsewhere = with("redirect_uri", Some("https://evil.example/"));
        assert!(matches!(elsewhere, Err(SignInError::Page(_))));
        for (name, value) in [
            ("response_type", Some("token")),
            ("code_challenge_method", Some("plain")),
            ("code_challenge", None),
            ("resource", Some("https://other.example/mcp")),
        ] {
            let Err(SignInError::Back { location }) = with(name, value) else {
                panic!("{name} was accepted");
            };
            assert!(location.starts_with("https://grok.com/oauth/back?keep=1&error="));
            assert!(location.contains("state=st%26te"));
        }
        assert!(with("resource", None).is_ok());
    }

    #[test]
    fn a_value_sent_twice_is_refused() {
        assert!(Params::parse("state=a&redirect_uri=x&state=a").is_none());
        assert_eq!(Params::parse("a=1%262").unwrap().get("a"), Some("1&2"));
    }

    #[test]
    fn the_verifier_belongs_to_the_challenge() {
        assert!(verifier_matches(VERIFIER, CHALLENGE));
        assert!(!verifier_matches(
            "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXK",
            CHALLENGE
        ));
        assert!(!verifier_matches("short", CHALLENGE));
    }

    #[test]
    fn a_name_cannot_disguise_the_card() {
        assert_eq!(clean_name("  Grok\n\nBot \u{202e}x\u{200b} "), "Grok Bot x");
        assert_eq!(clean_name("\u{3164}\u{200b}\n"), "Unnamed app");
        assert_eq!(clean_name(&"a".repeat(500)).chars().count(), NAME_CHARS_MAX);
    }

    #[test]
    fn a_redirect_cannot_bring_its_own_code() {
        let location = with_query(
            "https://a.example/cb?code=mine&x=1",
            &[("code", Some("ours"))],
        );
        assert_eq!(location, "https://a.example/cb?x=1&code=ours");
    }

    #[test]
    fn an_own_address_is_a_public_https_origin() {
        assert_eq!(
            own_address(" ghostex.example.com/ ").unwrap(),
            "https://ghostex.example.com"
        );
        assert_eq!(
            own_address("https://a.ts.net:8443/mcp").unwrap(),
            "https://a.ts.net:8443"
        );
        for bad in [
            "http://a.example",
            "https://localhost",
            "https://a.example/x",
            "https://u:p@a.example",
            "https://127.0.0.1",
            "",
        ] {
            assert!(own_address(bad).is_err(), "{bad}");
        }
    }
}

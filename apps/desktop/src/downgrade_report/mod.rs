//! The bug report that comes before a downgrade: what is in it, sending it, and keeping one that
//! could not be sent until it can.
//!
//! CDXC:Feedback 2026-12-30 WHY:
//! Every other report goes through gxserver, which holds the relay's address and key (server/src/feedback/relay.rs). This one goes to the relay straight from the app, as the phone's do: a release somebody wants to leave may be one whose Ghostex server doesn't start, and the report must not depend on it, nor on an agent. The agent comes after (`startFeedbackAgent` with the filed `issue`) and only adds to it.
//!
//! CDXC:Feedback 2026-12-30 DECISION:
//! User: they must describe the issue; "They can just literally directly send it to our server"; "first try to send it. If it really fails, then okay, they can downgrade without." One that could not be sent is kept on this computer and sent when Ghostex starts again (kept.rs); one that may have arrived is not, so that no report becomes two issues.
//!
//! SEE-ALSO: app/downgrade_lifecycle.rs (who calls it), app/window/downgrade_modal/ (where it is written).

pub(crate) mod kept;

use serde_json::{Value, json};
use std::time::Duration;

use crate::app::window::{FeedbackScrubContext, scrub_personal_data};
use crate::crash_report::read_system_facts;
use crate::go_back::THIS_VERSION;

const RELAY_URL: &str = "https://feedback.ghostex.dev";
const RELAY_URL_ENV: &str = "GHOSTEX_FEEDBACK_RELAY_URL";
/// The relay's `X-Ghostex-App-Key`, which ships in every build and is no secret (`FEEDBACK_RELAY_APP_KEY` in server/src/feedback/relay.rs).
const RELAY_APP_KEY: &str = "gxfb_300d19442e7005ed9fdda519";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Five pictures of 5 MB take a while on a slow line.
const SEND_TIMEOUT: Duration = Duration::from_secs(120);
const ANSWER_TIMEOUT: Duration = Duration::from_secs(60);
const REST_OF_ANSWER_TIMEOUT: Duration = Duration::from_secs(20);
/// The relay's limits, in UTF-16 units.
const TITLE_MAX_UNITS: usize = 120;
const BODY_MAX_UNITS: usize = 20_000;

/// What Ghostex adds to a report, and all it adds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Facts {
    /// `Ubuntu 24.04.1 LTS (6.8.0-45-generic), x86_64`
    system: String,
    /// `AppImage`, `Mac app`, …
    installed_as: String,
    version: String,
    before: Option<String>,
}

impl Facts {
    /// Blocking: asks the system for its version.
    pub(crate) fn read() -> Self {
        let system = read_system_facts();
        Self {
            system: format!("{}, {}", system.os, system.arch),
            installed_as: system.installed_as.to_string(),
            version: THIS_VERSION.to_string(),
            before: crate::whats_new::seen::updated_from(),
        }
    }

    /// As they are in the issue.
    pub(crate) fn lines(&self) -> Vec<String> {
        let before = self
            .before
            .as_ref()
            .map_or(String::new(), |before| format!(" Before: {before}."));
        vec![
            format!(
                "Ghostex {}, wants to go back to an older version.{before}",
                self.version
            ),
            format!("{}, {}", self.system, self.installed_as),
        ]
    }
}

/// The words of a report as they become public.
pub(crate) fn cleaned(text: &str, private: &FeedbackScrubContext) -> String {
    scrub_personal_data(text.trim(), private)
}

/// The relay's request for a report. `images` is a `[{ name, dataBase64 }]` list.
pub(crate) fn payload(
    text: &str,
    github: Option<&str>,
    images: Vec<Value>,
    facts: &Facts,
    private: &FeedbackScrubContext,
) -> Value {
    let words = cleaned(text, private);
    let reporter = github.map_or(String::new(), |name| format!("Reported by @{name}\n\n"));
    let added = facts
        .lines()
        .iter()
        .map(|line| format!("- {line}\n"))
        .collect::<String>();
    let added = format!("\n\n---\n\n{added}");
    let room = BODY_MAX_UNITS - units(&reporter) - units(&added);
    let images: Vec<Value> = images
        .into_iter()
        .map(|mut image| {
            let kind = match image["name"]
                .as_str()
                .and_then(|name| name.rsplit_once('.'))
            {
                Some((_, "jpg" | "jpeg")) => "image/jpeg",
                Some((_, "webp")) => "image/webp",
                _ => "image/png",
            };
            image["contentType"] = kind.into();
            image
        })
        .collect();
    let mut payload = json!({
        "title": title(&words),
        "body": format!("{reporter}{}{added}", cut(&words, room)),
        "images": images,
        "client": {
            "app": "desktop",
            "version": only(&facts.version, ".+_-", 64),
            "os": only(&facts.system, " .,()/+_-", 100),
        },
        "collectedByAgent": false,
    });
    if let Some(name) = github {
        payload["reporter"] = name.into();
    }
    payload
}

/// A report's title: its first line, or as much of it as fits.
fn title(words: &str) -> String {
    let line = words.lines().map(str::trim).find(|line| !line.is_empty());
    let line = line.unwrap_or("Bug report");
    let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
    cut(&line, TITLE_MAX_UNITS)
}

fn units(text: &str) -> usize {
    text.encode_utf16().count()
}

/// `text`, or its start with an ellipsis when it is longer than `most` units.
fn cut(text: &str, most: usize) -> String {
    if units(text) <= most {
        return text.to_string();
    }
    let mut left = most.saturating_sub(1);
    let mut kept = String::new();
    for character in text.chars() {
        let Some(rest) = left.checked_sub(character.len_utf16()) else {
            break;
        };
        left = rest;
        kept.push(character);
    }
    format!("{}…", kept.trim_end())
}

/// The relay turns away a `client` with any other character.
fn only(text: &str, more: &str, most: usize) -> String {
    text.chars()
        .filter(|c| c.is_ascii_alphanumeric() || more.contains(*c))
        .take(most)
        .collect::<String>()
        .trim()
        .to_string()
}

/// The issue a report became.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Filed {
    pub(crate) number: u64,
    pub(crate) url: String,
    /// What lets an agent on this computer add to the issue.
    pub(crate) follow_up_token: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum NotSent {
    /// The relay was not reached, or not with the whole report.
    NoConnection(String),
    /// The report left, but no answer came: it may be an issue by now.
    Unsure(String),
    /// The relay can't take it now, but later it may.
    NotNow(String),
    /// The relay won't take this report, now or later.
    Refused(String),
    /// A test copy reports nothing in public (CDXC:CrashReports 2026-12-27 in crash_report/mod.rs).
    TestCopy,
}

impl NotSent {
    /// Whether the same report can still get through on another day.
    pub(crate) fn goes_later(&self) -> bool {
        matches!(self, Self::NoConnection(_) | Self::NotNow(_))
    }
}

/// How often a report is tried before the user hears that it didn't go out, and for how long.
const TRIES: usize = 3;
const BETWEEN_TRIES: Duration = Duration::from_secs(2);
const TRIES_FOR: Duration = Duration::from_secs(30);

/// Posts a report, and tries again while the relay can't be reached. Blocking.
pub(crate) fn send(payload: &Value) -> Result<Filed, NotSent> {
    let started = std::time::Instant::now();
    for _ in 1..TRIES {
        match post(payload) {
            Err(NotSent::NoConnection(_)) if started.elapsed() < TRIES_FOR => {
                std::thread::sleep(BETWEEN_TRIES)
            }
            answered => return answered,
        }
    }
    post(payload)
}

/// Whether the relay can't have the whole report, so that sending it again makes no second issue.
fn never_arrived(error: &ureq::Error) -> bool {
    use std::io::ErrorKind::{ConnectionRefused, HostUnreachable, InvalidData, NetworkUnreachable};
    use ureq::{Error, Timeout};
    match error {
        Error::HostNotFound
        | Error::ConnectionFailed
        | Error::Tls(_)
        | Error::Rustls(_)
        | Error::ConnectProxyFailed(_)
        | Error::Timeout(
            Timeout::Resolve | Timeout::Connect | Timeout::SendRequest | Timeout::SendBody,
        ) => true,
        Error::Io(error) => match error.kind() {
            ConnectionRefused | HostUnreachable | NetworkUnreachable => true,
            // Rustls: the certificate isn't the relay's.
            InvalidData => error.to_string().contains("certificate"),
            _ => false,
        },
        _ => false,
    }
}

/// One try.
fn post(payload: &Value) -> Result<Filed, NotSent> {
    if crate::crash_report::test_copy_blocks_send() {
        return Err(NotSent::TestCopy);
    }
    let base = std::env::var(RELAY_URL_ENV)
        .ok()
        .filter(|url| !url.trim().is_empty())
        .unwrap_or_else(|| RELAY_URL.to_string());
    let url = format!("{}/v1/feedback", base.trim().trim_end_matches('/'));
    let tls = ureq::tls::TlsConfig::builder()
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .build();
    let agent = ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            // One limit per part, not one for all: only so it is known whether the report had left.
            .timeout_connect(Some(CONNECT_TIMEOUT))
            .timeout_send_request(Some(CONNECT_TIMEOUT))
            .timeout_send_body(Some(SEND_TIMEOUT))
            .timeout_recv_response(Some(ANSWER_TIMEOUT))
            .timeout_recv_body(Some(REST_OF_ANSWER_TIMEOUT))
            .http_status_as_error(false)
            .tls_config(tls)
            .build(),
    );
    let mut response = agent
        .post(&url)
        .header("Content-Type", "application/json")
        .header("X-Ghostex-App-Key", RELAY_APP_KEY)
        .send(payload.to_string().as_bytes())
        .map_err(|error| match never_arrived(&error) {
            true => NotSent::NoConnection(error.to_string()),
            false => NotSent::Unsure(error.to_string()),
        })?;
    let status = response.status().as_u16();
    match response.body_mut().read_to_string() {
        // It says yes, and the rest got lost.
        Err(error) if status < 300 => Err(NotSent::Unsure(error.to_string())),
        answer => filed(status, &answer.unwrap_or_default()),
    }
}

/// What the relay's answer says.
fn filed(status: u16, answer: &str) -> Result<Filed, NotSent> {
    let answer: Value = serde_json::from_str(answer).unwrap_or(Value::Null);
    let said = || {
        let message = answer["error"]["message"].as_str().unwrap_or_default();
        format!("HTTP {status} {message}").trim_end().to_string()
    };
    match status {
        400 | 401 | 403 | 404 | 413 | 415 | 422 => return Err(NotSent::Refused(said())),
        // From in front of the relay, which may have gone on and made the issue.
        504 | 520 | 524 => return Err(NotSent::Unsure(said())),
        status if status >= 300 => return Err(NotSent::NotNow(said())),
        _ => {}
    }
    let url = answer["issueUrl"]
        .as_str()
        .filter(|url| url.starts_with("https://github.com/"));
    match (answer["issueNumber"].as_u64(), url) {
        (Some(number), Some(url)) => Ok(Filed {
            number,
            url: url.to_string(),
            follow_up_token: answer["followUpToken"].as_str().map(str::to_string),
        }),
        // A captive portal's page, not the relay.
        _ => Err(NotSent::NoConnection("unreadable answer".to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_report_that_never_arrived_counts_as_not_connected() {
        use std::io::{Error, ErrorKind};
        let io = |kind, words: &str| ureq::Error::Io(Error::new(kind, words.to_string()));
        for never in [
            ureq::Error::HostNotFound,
            ureq::Error::Timeout(ureq::Timeout::Connect),
            ureq::Error::Timeout(ureq::Timeout::SendBody),
            io(ErrorKind::ConnectionRefused, ""),
            io(ErrorKind::InvalidData, "invalid peer certificate: Expired"),
        ] {
            assert!(never_arrived(&never), "{never:?}");
        }
        for unsure in [
            ureq::Error::Timeout(ureq::Timeout::RecvResponse),
            io(ErrorKind::ConnectionReset, ""),
            io(ErrorKind::UnexpectedEof, ""),
        ] {
            assert!(!never_arrived(&unsure), "{unsure:?}");
        }
    }

    fn facts() -> Facts {
        Facts {
            system: "Ubuntu 24.04 (6.8.0), x86_64".to_string(),
            installed_as: "AppImage".to_string(),
            version: "15.2.0".to_string(),
            before: Some("15.1.0".to_string()),
        }
    }

    #[test]
    fn a_report_has_their_words_and_only_the_facts_it_names() {
        let private = FeedbackScrubContext {
            home_dirs: vec!["/home/ada".to_string()],
            private_words: vec!["ada-laptop".to_string()],
        };
        let words = "Chats stop at once\n\nSince the update, in /home/ada/shop on ada-laptop.";
        let sent = payload(words, Some("octo"), Vec::new(), &facts(), &private);
        assert_eq!(sent["title"], "Chats stop at once");
        assert_eq!(sent["reporter"], "octo");
        let body = sent["body"].as_str().unwrap();
        assert!(body.starts_with("Reported by @octo\n\nChats stop at once"));
        assert!(
            body.contains(
                "- Ghostex 15.2.0, wants to go back to an older version. Before: 15.1.0."
            )
        );
        assert!(body.contains("- Ubuntu 24.04 (6.8.0), x86_64, AppImage"));
        assert!(!body.contains("/home/ada") && !body.contains("ada-laptop"));
    }

    #[test]
    fn a_long_report_keeps_the_facts_and_fits_the_relay() {
        let private = FeedbackScrubContext::default();
        let sent = payload(&"ä🙂 ".repeat(9_000), None, Vec::new(), &facts(), &private);
        assert!(units(sent["title"].as_str().unwrap()) <= TITLE_MAX_UNITS);
        let body = sent["body"].as_str().unwrap();
        assert!(units(body) <= BODY_MAX_UNITS);
        assert!(body.contains("…") && body.contains("AppImage"));
    }

    #[test]
    fn an_answer_is_an_issue_only_when_it_is_the_relays() {
        let good = r#"{"issueNumber":7,"issueUrl":"https://github.com/maddada/Ghostex/issues/7"}"#;
        assert_eq!(filed(201, good).unwrap().number, 7);
        assert!(matches!(
            filed(200, "<html>"),
            Err(NotSent::NoConnection(_))
        ));
        assert!(matches!(filed(429, "{}"), Err(NotSent::NotNow(_))));
        assert!(matches!(filed(504, ""), Err(NotSent::Unsure(_))));
        assert!(matches!(filed(400, "{}"), Err(NotSent::Refused(_))));
    }
}

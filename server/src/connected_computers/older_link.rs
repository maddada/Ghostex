//! Says that a computer's Ghostex needs an update when it is too old for a request sent over an
//! approved link.
//!
//! CDXC:ServerLinks 2026-12-24 WHY:
//! 14.0 and 14.1 close the connection on a request they don't know, which looks the same as a
//! Ghostex that is restarting, so those computers were said to be restarting or not connected.
//! Only a computer that answers right then with a release too old for the request, and still
//! closes the connection on it, needs an update. One that doesn't answer keeps its own words.

use anyhow::{Error, Result};
use ghostex_pair_route::NoAnswer;
use serde_json::Value;

use super::pairs::Reply;
use crate::agent_cli::latest::{is_newer, version_in};

const HEALTH: &str = "/api/health/server";
/// How a computer says itself that it doesn't take a request over a link. Releases up to 14.1.0
/// close the connection instead.
const NOT_TAKEN: &str = "notTakenOverLink";
const OLDER: &str = "olderGhostex";
const OLDER_START: &str = "Update Ghostex on ";

/// The newest release that doesn't take `path` over a link, for what links learned while a refusal
/// was still a closed connection. Only reads: they are asked twice.
fn newest_release_without(path: &str) -> Option<&'static str> {
    match path {
        crate::free_computers::READ_ENDPOINT | "/api/listCoordinators" => Some("14.1.0"),
        crate::coordinators::agent_room::THREAD_ROOM_ENDPOINT => Some("15.2.0"),
        "/api/readPresentationSnapshot" => Some("14.0.0"),
        _ => None,
    }
}

/// Sends a call with `send`, and answers for a computer that is too old for it.
pub(super) fn send_or_ask_for_update(
    path: &str,
    body: &[u8],
    computer: impl FnOnce() -> String,
    send: impl Fn(&str, &[u8]) -> Result<Reply>,
) -> Result<Reply> {
    let first = send(path, body);
    let without = newest_release_without(path);
    let refused = match &first {
        Ok(reply) => code(reply).as_deref() == Some(NOT_TAKEN),
        Err(error) => without.is_some() && cut_off(error),
    };
    if !refused {
        return first;
    }
    let version = send(HEALTH, b"").ok().and_then(|reply| release(&reply));
    if first.is_err() {
        let too_old = version
            .as_deref()
            .zip(without)
            .is_some_and(|(version, without)| !is_newer(version, without));
        if !too_old {
            return first;
        }
        // A build from between two releases names the older one and may know the request: then it
        // was restarting, and answers now.
        let again = send(path, body);
        if !again.as_ref().is_err_and(cut_off) {
            return again;
        }
    }
    refusal(OLDER, message(&computer(), version.as_deref()))
}

/// Whether an error is [`message`]'s.
pub(crate) fn asks_for_update(error: &str) -> bool {
    error.starts_with(OLDER_START)
}

/// The answer to a call this computer doesn't take over a link.
pub(super) fn not_taken(path: &str) -> Result<Reply> {
    refusal(
        NOT_TAKEN,
        format!("This Ghostex doesn't take {path} over a link."),
    )
}

fn message(computer: &str, version: Option<&str>) -> String {
    let on = match version {
        Some(version) => format!("It's on {version}, which"),
        None => "Its version".to_string(),
    };
    format!("{OLDER_START}{computer}. {on} can't do this yet. Update it there, then try again.")
}

fn cut_off(error: &Error) -> bool {
    error.downcast_ref::<NoAnswer>() == Some(&NoAnswer::CutOff)
}

fn refusal(code: &str, message: String) -> Result<Reply> {
    let error = crate::protocol::rpc_error(code, message, None);
    Ok((
        404,
        Some("application/json".into()),
        serde_json::to_vec(&error)?,
    ))
}

fn code((status, _, body): &Reply) -> Option<String> {
    if *status != 404 {
        return None;
    }
    let body: Value = serde_json::from_slice(body).ok()?;
    body["error"].as_str().map(str::to_string)
}

fn release((status, _, body): &Reply) -> Option<String> {
    if *status != 200 {
        return None;
    }
    let body: Value = serde_json::from_slice(body).ok()?;
    version_in(body["version"].as_str()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::cell::Cell;

    const LIST: &str = "/api/readPresentationSnapshot";
    const STATE: &str = crate::free_computers::READ_ENDPOINT;

    /// What the caller hears, and how often `path` was sent, when the computer reports `version`
    /// (none: it doesn't answer) and answers `path` from the `answers`th time on.
    fn ask(path: &str, version: Option<&str>, answers: u32) -> (Result<String, String>, u32) {
        let sent = Cell::new(0);
        let reply = send_or_ask_for_update(
            path,
            b"{}",
            || "Studio".to_string(),
            |asked, _| {
                if asked == HEALTH {
                    let version = version.ok_or(anyhow::anyhow!("off"))?;
                    let body = json!({ "ok": true, "version": version });
                    return Ok((200, None, serde_json::to_vec(&body)?));
                }
                sent.set(sent.get() + 1);
                if sent.get() >= answers {
                    return Ok((200, None, b"{\"message\":\"answer\"}".to_vec()));
                }
                Err(anyhow::anyhow!("io")
                    .context(NoAnswer::CutOff)
                    .context("It may be restarting."))
            },
        );
        let said = reply.map_err(|error| error.to_string()).map(|reply| {
            let body: Value = serde_json::from_slice(&reply.2).unwrap();
            body["message"].as_str().unwrap().to_string()
        });
        (said, sent.get())
    }

    #[test]
    fn only_a_computer_that_answers_and_is_too_old_needs_an_update() {
        let never = u32::MAX;
        for (path, version) in [(LIST, "14.0.0"), (STATE, "14.0.0"), (STATE, "14.1.0")] {
            let (said, _) = ask(path, Some(version), never);
            let said = said.unwrap();
            assert_eq!(
                said,
                format!("Update Ghostex on Studio. It's on {version}, which can't do this yet. Update it there, then try again.")
            );
            assert!(asks_for_update(&said));
        }
        let restarting = || Err("It may be restarting.".to_string());
        // New enough, or not answering at all: it is restarting or off.
        assert_eq!(ask(LIST, Some("14.1.0"), never), (restarting(), 1));
        assert_eq!(ask(STATE, Some("14.2.0"), never), (restarting(), 1));
        assert_eq!(ask(STATE, None, never), (restarting(), 1));
        // It was only restarting, and answers now.
        assert_eq!(ask(STATE, Some("14.1.0"), 2), (Ok("answer".into()), 2));
        // A message is never sent twice.
        let message = "/api/sendSessionChatMessage";
        assert_eq!(ask(message, Some("14.0.0"), never), (restarting(), 1));
    }

    #[test]
    fn a_later_release_says_itself_that_it_does_not_know_a_request() {
        let reply = send_or_ask_for_update(
            "/api/fromTheFuture",
            b"{}",
            || "Studio".to_string(),
            |asked, _| match asked {
                HEALTH => Ok((200, None, br#"{"version":"14.2.0"}"#.to_vec())),
                _ => not_taken(asked),
            },
        )
        .unwrap();
        assert_eq!(code(&reply).as_deref(), Some(OLDER));
        let said = String::from_utf8(reply.2).unwrap();
        assert!(said.contains("Update Ghostex on Studio. It's on 14.2.0, which"));
    }
}

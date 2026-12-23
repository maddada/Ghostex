//! What a reply leaves out before it crosses an approved pair or mesh link.

use super::pairs::Reply;
use anyhow::{Context, Result};
use serde_json::Value;

/// CDXC:RemotePairing 2026-12-22 WHY:
/// The presentation snapshot is this computer's own sidebar, so it carries the user's notes on
/// chats and each project's git origin as git has it, which can hold a token
/// (`https://user:ghp_…@github.com/o/r`). `ghostex sessions --computer` copies the origin into its
/// answer, so an ordinary listing would have put that token in another computer's chat.
pub(super) fn for_the_other_computer(path: &str, reply: Reply) -> Result<Reply> {
    let (status, kind, body) = reply;
    // A refusal holds no list.
    if path != "/api/readPresentationSnapshot" || status != 200 {
        return Ok((status, kind, body));
    }
    let mut body: Value = serde_json::from_slice(&body).context("Unreadable session list.")?;
    clean(&mut body);
    Ok((status, kind, serde_json::to_vec(&body)?))
}

fn clean(value: &mut Value) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(clean),
        Value::Object(map) => {
            map.remove("sessionNote");
            for (key, value) in map.iter_mut() {
                match value {
                    Value::String(url) if key == "gitRemoteOriginUrl" => {
                        *value = origin(url).map_or(Value::Null, Value::String);
                    }
                    _ => clean(value),
                }
            }
        }
        _ => {}
    }
}

/// The git origin without credentials, or nothing when it has a shape that could still hide one.
fn origin(url: &str) -> Option<String> {
    let url = crate::cloud_boxes::without_credentials(url);
    let Some((scheme, rest)) = url.split_once("://") else {
        // `git@github.com:o/r` or a folder. `ext::` and the like run a command, and a `:` before
        // the `@` is a password.
        let user = url.rsplit_once('@').map_or("", |(user, _)| user);
        return (!url.contains("::") && !user.contains(':')).then_some(url);
    };
    let after_user = match scheme.to_ascii_lowercase().as_str() {
        "http" | "https" => rest,
        "ssh" | "git" => rest.split_once('@').map_or(rest, |(_, host)| host),
        _ => return None,
    };
    // An `@` that is still there comes after a password with a `/`, `?` or `#` in it.
    if after_user.contains('@')
        || rest
            .split_once('@')
            .is_some_and(|(user, _)| user.contains([':', '/', '?', '#']))
    {
        return None;
    }
    let end = url.find(['?', '#']).unwrap_or(url.len());
    Some(url[..end].to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_session_list_carries_no_git_token_and_no_private_note() {
        let list = |origin: Option<&str>, note: Option<&str>| {
            let mut session = json!({"sessionId":"G1","title":"Fix login"});
            if let Some(note) = note {
                session["sessionNote"] = json!(note);
            }
            json!({"ok":true,"result":{
                "projects":[{"projectId":"P1","gitRemoteOriginUrl":origin},
                    {"projectId":"P2","gitRemoteOriginUrl":null}],
                "sessions":[session]}})
        };
        let sent = |path: &str, body: &Value| -> Value {
            let reply = (200, None, serde_json::to_vec(body).unwrap());
            serde_json::from_slice(&for_the_other_computer(path, reply).unwrap().2).unwrap()
        };
        let snapshot = "/api/readPresentationSnapshot";
        for (origin, clean) in [
            (
                "https://x-access-token:FAKE@github.com/o/r.git",
                Some("https://github.com/o/r.git"),
            ),
            (
                "https://FAKE@github.com/o/r",
                Some("https://github.com/o/r"),
            ),
            (
                "https://host/o/r?private_token=FAKE",
                Some("https://host/o/r"),
            ),
            ("https://host/o/r#FAKE", Some("https://host/o/r")),
            ("https://user:FA/KE@host/o/r", None),
            ("https::https://FAKE@host/o/r", None),
            ("https:/user:FAKE@host/o/r", None),
            ("user:FAKE@host:o/r", None),
            ("ssh://user:FA/KE@host/o/r", None),
            ("ssh://user:FA?KE@host/o/r", None),
            ("git://user:FA#KE@host/o/r", None),
            ("ssh://git@host:22/o/r", Some("ssh://git@host:22/o/r")),
            ("/home/me/r", Some("/home/me/r")),
            ("ext::tool --token FAKE", None),
            ("ssh://git:FAKE@host/o/r", Some("ssh://git@host/o/r")),
            ("git@github.com:o/r.git", Some("git@github.com:o/r.git")),
        ] {
            let got = sent(snapshot, &list(Some(origin), Some("ask Sam first")));
            assert_eq!(got, list(clean, None));
        }
        // Nothing else is rewritten, and a list that can't be read isn't passed on.
        let other = list(
            Some("https://FAKE@github.com/o/r"),
            Some("a word in a chat"),
        );
        assert_eq!(sent("/api/readSessionChat", &other), other);
        let broken = (200, None, b"{\"projects\":[".to_vec());
        assert!(for_the_other_computer(snapshot, broken).is_err());
    }
}

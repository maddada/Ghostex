//! Where to approve an app's request to manage a computer. These names are hints only.
//! The server checks the device that actually answers.

use super::{
    OWN_OWNER_KEY_IDS, TEST_COPY_LABEL, Transport, in_security_flow, machine_and_host,
    offered_unlock_title, re_added, rpc, text, this_computer_name, with_session,
};
#[cfg(not(ghostex_web))]
use super::{RequestState, request_state};
#[cfg(not(ghostex_web))]
use crate::app::model::GpuiRemoteGxserverRequestTarget;
use serde_json::{Value, json};

/// Why another computer doesn't let this app manage it: its ask waits there, or it got an answer that
/// ends the asking until the user presses again.
#[cfg(not(ghostex_web))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HeldBack {
    /// The ask waits for an Approve there.
    Waiting,
    /// It takes no more asks for now.
    TooMany,
    Denied,
    /// Nobody answered the ask there in time.
    Lapsed,
    /// It is there and hasn't let this app in. Only a click asks.
    NotAsked,
}

/// Reads whether this app's ask on `target`'s computer got a no, for [`held_back`]. Whether that is
/// news. It asks nothing, and what the app itself does next stays as it was.
#[cfg(not(ghostex_web))]
pub(crate) fn read_own_ask(target: &GpuiRemoteGxserverRequestTarget) -> bool {
    let transport = Transport::Remote(target.clone());
    let key = transport.key();
    let Some(id) = with_session(&key, |session| session.waiting_approval.clone()) else {
        return false;
    };
    let no = match request_state(&transport, &id) {
        RequestState::Declined => Some((id, HeldBack::Denied)),
        RequestState::Lapsed => Some((id, HeldBack::Lapsed)),
        _ => None,
    };
    with_session(&key, |session| {
        let news = session.refused_ask != no;
        session.refused_ask = no;
        news
    })
}

/// How this app's ask on `target`'s computer stands. Only for the words on a page: reading it asks
/// nothing and changes nothing.
#[cfg(not(ghostex_web))]
pub(crate) fn held_back(target: &GpuiRemoteGxserverRequestTarget) -> Option<HeldBack> {
    with_session(&Transport::Remote(target.clone()).key(), |session| {
        if session.token.is_some() {
            None
        } else if let Some(id) = &session.waiting_approval {
            let no = session.refused_ask.as_ref().filter(|(of, _)| of == id);
            Some(no.map_or(HeldBack::Waiting, |(_, no)| *no))
        } else if session.flooded.is_some() {
            Some(HeldBack::TooMany)
        } else if session.gave_up {
            Some(if session.lapsed {
                HeldBack::Lapsed
            } else {
                HeldBack::Denied
            })
        } else {
            let not_yet = session.quiet_refused_at.is_some();
            not_yet.then_some(HeldBack::NotAsked)
        }
    })
}

/// Why this app can't make a code or approve on `transport`'s gxserver yet: its owner key waits
/// for an Approve there, or that Approve was denied or lapsed. `None` when neither.
pub(super) fn owner_refusal(transport: &Transport) -> Option<String> {
    refusal(
        transport,
        "Open the pairing code again to retry.",
        |computer| {
            format!(
                "Then you can show {computer}'s pairing code and approve its devices from here."
            )
        },
    )
}

/// [`owner_refusal`] for a click on a page, which the user makes again once this app is approved.
pub(super) fn page_click_refusal(transport: &Transport) -> Option<String> {
    refusal(transport, "Try again to ask once more.", |_| {
        "Then try again here.".to_string()
    })
}

fn refusal(
    transport: &Transport,
    ask_again: &str,
    then: impl Fn(&str) -> String,
) -> Option<String> {
    let (waiting, gave_up, lapsed, words, is_pin, flooded, offered) =
        with_session(&transport.key(), |session| {
            if session.token.is_some() {
                return None;
            }
            Some((
                session.waiting_approval.is_some(),
                session.gave_up,
                session.lapsed,
                session.key_words.clone().unwrap_or_default(),
                session.key_is_pin,
                session.flooded.clone(),
                session.old_key_offer.is_some(),
            ))
        })?;
    if !waiting {
        if flooded.is_some() || !gave_up {
            return flooded;
        }
        return Some(if lapsed {
            format!("The approval request expired. {ask_again}")
        } else {
            "The request to manage devices was denied. Restart Ghostex to ask again.".to_string()
        });
    }
    if offered {
        let (computer, _) = machine_and_host(transport);
        let title = offered_unlock_title(transport);
        return Some(format!(
            "First approve \"{title}\" on this Mac. {}",
            then(&computer)
        ));
    }

    let check_phrase = if is_pin {
        format!("PIN {words}")
    } else {
        format!(
            "{words} (words, because one of the two has an older Ghostex: update it to get a PIN)"
        )
    };
    let me = this_computer_name();
    let names = approver_places(transport);
    let recovery = "If you’ve lost access, open Commands → Ask Ghostex Help and ask how to recover device ownership.";
    if names.is_empty() {
        return Some(format!(
            "Only approve on another device that already manages {} and shows {check_phrase}. {recovery}",
            match transport {
                Transport::Local => me,
                Transport::Remote(_) => machine_and_host(transport).0,
            }
        ));
    }
    let place = names.join(" or ");
    Some(match transport {
        Transport::Local => format!(
            "Open Ghostex on {place} and approve the request to manage {me} only if it shows {check_phrase}. {recovery}"
        ),
        Transport::Remote(_) => {
            let there = machine_and_host(transport).0;
            format!(
                "In Ghostex on {place} approve \"Let {me} manage {there}?\" first, only if it shows {check_phrase}. {}",
                then(&there)
            )
        }
    })
}

/// `transport`'s `/api/securityStatus` for naming where to approve: this app is the one asking,
/// so that computer leaves it out (`exceptKeyIds`, `exceptName`; CDXC:Security 2026-11-20 at
/// `approvers_here` in server/src/server/security_http.rs). Blocks.
fn status_for_places(transport: &Transport) -> Value {
    let params = match transport {
        Transport::Local => json!({ "exceptName": this_computer_name() }),
        Transport::Remote(target) => {
            let server_id =
                crate::app::remote_conn::connected_computers::gpui_remote_machine_server_id(
                    &target.machine_id,
                );
            // Its keys' ids only to a computer this app signed for before (review finding 5).
            if re_added::is_pinned(&target.machine_id) {
                json!({
                    "exceptKeyIds": re_added::own_key_ids(&target.machine_id, server_id.as_deref()),
                    "exceptName": this_computer_name(),
                })
            } else {
                json!({ "exceptName": this_computer_name() })
            }
        }
    };
    in_security_flow(|| rpc(transport, "/api/securityStatus", params)).unwrap_or_default()
}

/// A computer's name as its letters and digits, lower-case ("M7-DESKTOP" is "M7-Desktop", and
/// "Mohamads-MacBook-Pro-2" is "Mohamad's MacBook Pro (2)").
fn same_computer_name(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// CDXC:Security 2026-12-21 WHY: #2006 showed the asking Linux computer as its own
/// approver. An empty `approvesHere` is a filtered answer. Only older servers that omit
/// the field need the key labels, which may still name a previous install on this computer.
pub(super) fn approver_places(transport: &Transport) -> Vec<String> {
    let status = status_for_places(transport);
    let mut asking = vec![same_computer_name(&this_computer_name())];
    let keys = status
        .get("ownerKeys")
        .and_then(Value::as_array)
        .into_iter()
        .flatten();
    let mut own = match transport {
        Transport::Remote(target) => {
            re_added::own_key_ids(&target.machine_id, text(&status, "serverId").as_deref())
        }
        Transport::Local => Vec::new(),
    };
    if let Some(ids) = OWN_OWNER_KEY_IDS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
    {
        own.extend(ids.iter().cloned());
    }
    for key in keys.clone() {
        if text(key, "keyId").is_some_and(|id| own.contains(&id))
            && let Some(label) = text(key, "label")
        {
            asking.push(computer_label(&label));
        }
    }

    let mut entries = Vec::new();
    if let Some(list) = status.get("approvesHere") {
        for entry in list.as_array().into_iter().flatten() {
            if let Some(name) = text(entry, "name").filter(|name| !name.trim().is_empty()) {
                entries.push((name, entry["kind"].as_str().unwrap_or("app")));
            }
        }
    } else {
        for key in keys {
            if text(key, "keyId").is_some_and(|id| own.contains(&id)) {
                continue;
            }
            if matches!(text(key, "platform").as_deref(), Some("ios" | "android")) {
                entries.push((String::new(), "phone"));
            } else if let Some(label) = text(key, "label") {
                entries.push((
                    label.trim_end_matches("(Ghostex app)").trim().to_string(),
                    "app",
                ));
            }
        }
    }

    // That computer's own app last: a headless computer's screen is the one nobody looks at.
    entries.sort_by_key(|(_, kind)| *kind == "thisApp");
    let mut seen = std::collections::HashSet::new();
    let mut names = Vec::new();
    for (mut name, kind) in entries {
        if kind == "phone" {
            let phone = if name.is_empty() {
                "your phone".to_string()
            } else {
                format!("your phone ({name})")
            };
            if !names.contains(&phone) {
                names.push(phone);
            }
            continue;
        }
        let same = computer_label(&name);
        if same.is_empty() || asking.contains(&same) || !seen.insert(same.clone()) {
            continue;
        }
        if kind == "thisApp" {
            let Transport::Remote(_) = transport else {
                continue;
            };
            let there = machine_and_host(transport).0;
            if same_computer_name(&there) == same {
                name = there;
            }
        }
        names.push(name);
    }
    names
}

fn computer_label(label: &str) -> String {
    let label = label.trim().trim_end_matches("(Ghostex app)").trim_end();
    same_computer_name(label.strip_suffix(TEST_COPY_LABEL).unwrap_or(label))
}

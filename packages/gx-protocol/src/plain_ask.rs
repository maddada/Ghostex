//! An approval request as one plain question, for every place that shows it to a person: the
//! desktop card, the Touch ID / Windows Hello prompt and the terminal.
//!
//! gxserver keeps writing its long sentences into `summary` and `detail` (older apps show them as
//! they are, and the desktop reads the asker and computer out of them); this reads those
//! sentences into a question that names both sides, the words to check and one line saying how.
//!
//! CDXC:Security 2026-11-17 DECISION:
//! User, on the approval cards page (docs/2026-11-17/approval-ux/index.html): Q3720 "A card in the
//! middle", Q3721 "Big boxes", Q3722 the "Let … ?" question. One plain question per
//! card naming both sides ("Let m7-arch connect to M7-Desktop?"), one line on what Approve lets it
//! do, the code to check big with "Approve only if m7-arch shows the same PIN.", then Deny and
//! Approve (a code, never words: CDXC:Security 2026-12-26 DECISION in the desktop's
//! native_modal_kit/pairing_code.rs). No ids, keys, addresses, "owner", "Easy Connect" or "Ghostex server S1u". The Touch ID
//! prompt reads the same question ("Ghostex is trying to let m7-arch connect to M7-Desktop.").

use crate::approval::{ApprovalRequest, MeshChange, MeshChangeKind, SensitiveAction};

/// How gxserver ends the summary of a computer asking for a server link (GitHub #674): after the
/// computer's own quoted name, so a name can't make a plain pairing read as a link or the other
/// way round.
pub const SERVER_LINK_SUMMARY_TAIL: &str =
    "\" link its agents with this computer through Easy Connect";

/// How gxserver's detail of a server link's ask names the server id the asking computer gives,
/// followed by that id and a full stop: the app finds the computer whose link back the same click
/// approves by it (CDXC:ServerLinks 2026-12-05 DECISION in server/src/remote_access/server_links.rs).
pub const SERVER_LINK_SERVER_ID: &str = "It says it is Ghostex server ";

/// The server id a server link's ask names in its detail ([`SERVER_LINK_SERVER_ID`]); `None` for
/// any other request.
pub fn server_link_asking_server_id(request: &ApprovalRequest) -> Option<String> {
    if request.action != SensitiveAction::PairingApproveDevice
        || !request.summary.ends_with(SERVER_LINK_SUMMARY_TAIL)
    {
        return None;
    }
    let (_, rest) = request
        .detail
        .as_deref()?
        .split_once(SERVER_LINK_SERVER_ID)?;
    let (id, _) = rest.split_once('.')?;
    let id = id.trim();
    (!id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric())).then(|| id.to_string())
}

/// How gxserver's detail of a server link's ask names what this computer already calls the
/// server it claims to be, followed by that name and a closing quote.
pub const SERVER_LINK_KNOWN_AS: &str = "already knows the server it names as \"";

/// Said beside words: they show only while the asker or this gxserver has a Ghostex from before the
/// PIN (13.7.0), which can show nothing else. True whichever of the two it is.
pub const OLDER_SHOWS_WORDS: &str =
    "One of the two has an older Ghostex, so both show words. Update it to get a PIN instead.";

/// A request worded for a person.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlainAsk {
    /// "Let m7-arch connect to M7-Desktop?"
    pub question: String,
    /// What Approve lets it do: "It can then open your chats and terminals on M7-Desktop."
    pub body: Option<String>,
    /// The match PIN both screens show (CDXC:Security 2026-12-26 in pairing.rs); `None` when no
    /// PIN applies or when reading a legacy pre-PIN request.
    pub pin: Option<String>,
    /// Legacy match words from older gxservers or un-updated 11.2.1+ phones; empty whenever `pin`
    /// is present.
    pub words: Vec<String>,
    /// "Approve only if m7-arch shows the same PIN."
    pub check: Option<String>,
}

impl PlainAsk {
    /// What the system prompt says after "Ghostex is trying to": the question, lower-case first,
    /// without its question mark.
    pub fn prompt_reason(&self) -> String {
        let reason = self.question.trim().trim_end_matches('?');
        let mut chars = reason.chars();
        match chars.next() {
            Some(first) => first.to_lowercase().chain(chars).collect(),
            None => "approve a request".to_string(),
        }
    }
}

/// `request` as one plain question, for the computer it waits on, named `computer` ("this Mac",
/// "M7-Desktop"). `None` for a request this doesn't know how to word (it then shows as gxserver
/// wrote it).
pub fn plain_ask(request: &ApprovalRequest, computer: &str) -> Option<PlainAsk> {
    let summary = request.summary.trim();
    match request.action {
        SensitiveAction::PairingApproveDevice => {
            let name = quoted_name(summary)?;
            let pin = request_pin(request);
            let words = if pin.is_some() {
                Vec::new()
            } else {
                detail_words(request.detail.as_deref())
            };
            if summary.starts_with("Pair ") {
                // gxserver ends an SSH phone's sentence with this; the phone's own name sits
                // before it, so a name saying "signs in over SSH" can't make a new phone read as
                // one that is already in (review of 8abb0a8db).
                let body = if summary.ends_with("\" and signs in over SSH") {
                    format!(
                        "It already reads and replies on {computer} over SSH; adding it also lets it approve asks like this one."
                    )
                } else {
                    format!(
                        "It can then use Ghostex on {computer} from anywhere, and approve asks like this one."
                    )
                };
                let check = if pin.is_some() {
                    Some("Approve only if your phone shows the same PIN.".to_string())
                } else if !words.is_empty() {
                    Some(format!(
                        "Approve only if your phone shows the same words. {OLDER_SHOWS_WORDS}"
                    ))
                } else {
                    None
                };
                return Some(PlainAsk {
                    question: format!("Add {name} to {computer}?"),
                    body: Some(body),
                    pin,
                    check,
                    words,
                });
            }
            if summary.ends_with(SERVER_LINK_SUMMARY_TAIL) {
                // What this computer already calls the server it claims to be (gxserver's
                // detail), so a computer naming another one's id shows under that other name.
                let known = request
                    .detail
                    .as_deref()
                    .and_then(|detail| detail.split_once(SERVER_LINK_KNOWN_AS))
                    .and_then(|(_, rest)| rest.split_once('"'))
                    .map(|(known, _)| one_line(known))
                    .filter(|known| !known.is_empty())
                    .map(|known| {
                        format!(" Ghostex on {computer} already knows that server as {known}.")
                    })
                    .unwrap_or_default();
                let check = if pin.is_some() {
                    Some(format!("Approve only if {name} shows the same PIN."))
                } else if !words.is_empty() {
                    Some(format!(
                        "Approve only if {name} shows the same words. {OLDER_SHOWS_WORDS}"
                    ))
                } else {
                    None
                };
                return Some(PlainAsk {
                    question: format!("Let {name} link its agents with {computer}?"),
                    body: Some(format!(
                        "Agents on {name} can then start, message and read agents on {computer}, and the two keep your synced settings the same. It gets no sign-in to {computer}.{known}"
                    )),
                    pin,
                    check,
                    words,
                });
            }
            let check = if pin.is_some() {
                Some(format!("Approve only if {name} shows the same PIN."))
            } else if !words.is_empty() {
                Some(format!(
                    "Approve only if {name} shows the same words. {OLDER_SHOWS_WORDS}"
                ))
            } else {
                None
            };
            Some(PlainAsk {
                question: format!("Let {name} connect to {computer}?"),
                body: Some(format!(
                    "It can then open your chats and terminals on {computer}, and use your other computers."
                )),
                pin,
                check,
                words,
            })
        }
        SensitiveAction::PairingShowCode => Some(PlainAsk {
            question: format!("Show {}'s pairing code?", computer),
            body: Some(format!(
                "Someone ran ghostex computer-code on {computer}. Approve if it was you."
            )),
            pin: None,
            words: Vec::new(),
            check: None,
        }),
        SensitiveAction::AddApproverKey => {
            let rest = summary.strip_prefix("Let ")?;
            // The asking app writes its own label, which comes first; gxserver's phrase is the
            // last one, so a label saying "show the pairing code of" can't make an "act as you"
            // ask read as the door-only kind (review of 8abb0a8db).
            let door = rest.rfind(" show the pairing code of ");
            let everything = rest.rfind(" act as you on ");
            let (label, does) = match (door, everything) {
                (Some(door), Some(everything)) if everything > door => {
                    (&rest[..everything], ManageKind::Everything)
                }
                (Some(door), _) => (&rest[..door], ManageKind::Door),
                (None, Some(everything)) => (&rest[..everything], ManageKind::Everything),
                (None, None) => return None,
            };
            let asker = one_line(&app_name(label));
            let pin = request_pin(request);
            let words = if pin.is_some() {
                Vec::new()
            } else {
                key_words(summary)
            };
            if asker.is_empty() || (pin.is_none() && words.is_empty()) {
                return None;
            }
            let body = match does {
                ManageKind::Door => format!(
                    "{asker} can then show {computer}'s pairing code and add phones and computers to it."
                ),
                ManageKind::Everything => {
                    format!("{asker} can then do everything you can do on {computer}.")
                }
            };
            let check = if pin.is_some() {
                Some(format!("Approve only if {asker} shows the same PIN."))
            } else {
                Some(format!(
                    "Approve only if {asker} shows the same words. {OLDER_SHOWS_WORDS}"
                ))
            };
            Some(PlainAsk {
                question: format!("Let {asker} manage {computer}?"),
                body: Some(body),
                pin,
                check,
                words,
            })
        }
        SensitiveAction::MeshChange => match request.mesh_change.as_ref()? {
            asked if asked.change == MeshChangeKind::Phone => {
                phone_ask(asked, request_pin(request)?)
            }
            asked => mesh_ask(asked),
        },
        _ => None,
    }
}

/// A phone's ask to change the mesh. The words are translated where the card draws them
/// (packages/i18n/src/sent.rs): the two change together.
fn mesh_ask(asked: &MeshChange) -> Option<PlainAsk> {
    let (name, phone) = (one_line(&asked.name), one_line(&asked.phone));
    if name.is_empty() || phone.is_empty() {
        return None;
    }
    let reach = "Agents there and on your other computers can then read, message and start chats on each other. Phones that use all your computers can then use that one, too.";
    let (question, then) = match (&asked.change, asked.on) {
        (MeshChangeKind::Access, Some(true)) => (
            format!("Turn on Agent access for {name}?"),
            reach.to_string(),
        ),
        (MeshChangeKind::Access, Some(false)) => (
            format!("Turn off Agent access for {name}?"),
            "Agents there and on your other computers can’t reach each other then.".to_string(),
        ),
        (MeshChangeKind::Remove, None) => (
            format!("Take {name} out of your computers?"),
            "All your computers then cut that computer off.".to_string(),
        ),
        (MeshChangeKind::Add, Some(true)) => (
            format!("Connect {name} to all your computers?"),
            reach.to_string(),
        ),
        (MeshChangeKind::Add, Some(false)) => (
            format!("Connect {name} to all your computers?"),
            "Agent access stays off for that computer.".to_string(),
        ),
        (MeshChangeKind::Easy, Some(true)) => (
            "Turn on Fall back to Easy Connect?".to_string(),
            "Your computers then also reach each other while Tailscale is off.".to_string(),
        ),
        (MeshChangeKind::Easy, Some(false)) => (
            "Turn off Fall back to Easy Connect?".to_string(),
            "Your computers then need Tailscale to reach each other.".to_string(),
        ),
        _ => return None,
    };
    let then = match (&asked.change, asked.easy) {
        (_, None) => then,
        (MeshChangeKind::Add, Some(true)) => format!(
            "{then} Fall back to Easy Connect goes on: your computers then also reach each other while Tailscale is off."
        ),
        (MeshChangeKind::Add, Some(false)) => format!(
            "{then} Fall back to Easy Connect goes off: your computers then need Tailscale to reach each other."
        ),
        _ => return None,
    };
    Some(PlainAsk {
        question,
        body: Some(format!("Your phone {phone} asked for this. {then}")),
        pin: None,
        words: Vec::new(),
        check: None,
    })
}

/// A phone that is paired with one of the computers asks to use all of them.
fn phone_ask(asked: &MeshChange, pin: String) -> Option<PlainAsk> {
    let phone = one_line(&asked.phone);
    (!phone.is_empty() && asked.on.is_none()).then(|| PlainAsk {
        question: format!("Let {phone} use all your computers?"),
        body: Some(PHONE_USES_ALL.to_string()),
        pin: Some(pin),
        words: Vec::new(),
        check: Some("Approve only if your phone shows the same PIN.".to_string()),
    })
}

const PHONE_USES_ALL: &str = "It can then open your chats and terminals and approve new phones and computers on all of them, and on computers you add later, without pairing with each one.";

enum ManageKind {
    Door,
    Everything,
}

/// Whether a phone asks to pair here, not a computer.
pub fn pairs_a_phone(request: &ApprovalRequest) -> bool {
    request.action == SensitiveAction::PairingApproveDevice
        && request.summary.trim_start().starts_with("Pair ")
}

/// What the phone that asks to pair calls itself, as its card shows it.
pub fn pairing_phone(request: &ApprovalRequest) -> Option<String> {
    pairs_a_phone(request)
        .then(|| quoted_name(request.summary.trim()))
        .flatten()
}

/// The name in `… calls itself "m7-arch" …`.
fn quoted_name(summary: &str) -> Option<String> {
    let name = summary
        .split_once("calls itself \"")?
        .1
        .split_once('"')?
        .0
        .trim();
    let name = one_line(name);
    (!name.is_empty()).then_some(name)
}

/// Longest name a question shows: past it the rest is cut ("…").
const NAME_MAX_CHARS: usize = 80;

/// A name the asker chose, as one short line: line breaks and other control characters become
/// spaces and it stops at [`NAME_MAX_CHARS`], so it can't push the question's own words off the
/// card or the Touch ID prompt (review of 8abb0a8db; an app's key label has no limit).
pub fn one_line(name: &str) -> String {
    let flat = name
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if flat.chars().count() <= NAME_MAX_CHARS {
        return flat;
    }
    let mut cut: String = flat.chars().take(NAME_MAX_CHARS).collect();
    cut.push('…');
    cut
}

/// The PIN on `request`, from its structured fields only.
/// Never parse caller-controlled text (`summary` / `detail`) for a PIN marker (CWE-451):
/// a legacy caller could put `(PIN: K7M4)` in its device name and spoof a verification PIN.
fn request_pin(request: &ApprovalRequest) -> Option<String> {
    request
        .shown_pin()
        .map(str::trim)
        .filter(|pin| is_valid_pin(pin))
        .map(str::to_string)
}

fn is_valid_pin(pin: &str) -> bool {
    [
        crate::pairing::PAIRING_PIN_LENGTH,
        crate::pairing::SHORT_PAIRING_PIN_LENGTH,
    ]
    .contains(&pin.len())
        && pin
            .bytes()
            .all(|byte| crate::pairing::PAIRING_PIN_ALPHABET.contains(&byte))
}

/// The three words in `… the same three words: a · b · c. …`.
fn detail_words(detail: Option<&str>) -> Vec<String> {
    detail
        .and_then(|detail| detail.split_once("three words: "))
        .and_then(|(_, rest)| rest.split_once('.'))
        .map(|(words, _)| {
            words
                .split('·')
                .map(|word| word.trim().to_string())
                .filter(|word| !word.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

/// The words in `… (key words: angle easel magnet monkey)`.
fn key_words(summary: &str) -> Vec<String> {
    summary
        .rsplit_once("(key words: ")
        .and_then(|(_, rest)| rest.split_once(')'))
        .map(|(words, _)| words.split_whitespace().map(str::to_string).collect())
        .unwrap_or_default()
}

/// "m7-arch" from "m7-arch (Ghostex app)".
fn app_name(label: &str) -> String {
    label
        .trim()
        .trim_end_matches("(Ghostex app)")
        .trim_end_matches("(approvals)")
        .trim()
        .to_string()
}

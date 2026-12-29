//! Lead links: an ordinary session that reports to another ordinary session, its lead, the way a
//! coordinator's thread reports to its coordinator, without the coordinator role.
//!
//! CDXC:LeadLinks 2026-11-20 DECISION:
//! GitHub #678 (WangAxerold leads work from ordinary sessions and polls the host with a watcher to
//! learn when the sessions it started finish or go quiet). From the design page the user picked the
//! minimal version (Q4277 A): `ghostex agents create --lead`, `agents link`, `agents unlink`; the
//! final message of each turn THE LEAD started is forwarded to it (turns the user starts in a linked
//! session stay between them), and the lead is told when a linked session waits on an answer, goes
//! quiet or is closed. The lead stays an ordinary session: no playbook, no reply format, it keeps
//! its own work items, and a linked session keeps its own and can still `agents send` its lead.
//! Consent (Q4282, the user's note): "agent asks but I don't need to allow; Unlink is fine to add but
//! I don't want linking sessions to be a context menu item at all; it's a niche use case, keep the
//! lead thing in the guide", and "agents shouldn't have unneeded info/context about this". So there
//! is no approval step and no Link menu item; the app offers only Unlink (Stop leading is `ghostex lead stop`), and agents
//! learn about leads only from `ghostex agents guide leads`, which opens with "Only when the user
//! says 'use ghostex leads command'" (CDXC:LeadLinks 2026-12-16 in ghostex_cli/agents/command.rs). A session may only make itself a lead; the user's own terminal or the app may link
//! any two. Neither side may be a coordinator or a coordinator's thread (those have threads).
//!
//! CDXC:LeadLinks 2026-11-21 DECISION:
//! GitHub #701 (the same reporter runs a main lead that links sub-leads, each with its own linked
//! workers, and kept a watcher for the sub-leads because links were one level deep). The user
//! picked two levels (Q4329 A), replacing "one level only" above: main lead, sub-lead, workers,
//! never deeper and never a loop (`MAX_LINK_DEPTH`, `depth_refusal`). Each link still reports only
//! the turns its own lead started, so the main lead hears its sub-lead's turns and never its
//! sub-lead's workers'; unlinking a sub-lead keeps its own links; the sidebar and the phone nest
//! both levels. Still taught only in `ghostex agents guide leads` and `agents link --help`, and
//! still no Link menu item.
//!
//! CDXC:LeadLinks 2026-12-16 DECISION:
//! User (Q1720, after the leads vs Coordinator v2 comparison for GitHub #1697): "Keep and grow". Lead links stay a supported second way beside coordinators, not frozen or retired: what lead users ask for can be added. Agents still use them only when the user says "use ghostex leads command" (CDXC:LeadLinks 2026-12-16 in ghostex_cli/agents/command.rs), or enabled leads for their project in its settings (2026-12-29 in project_switch.rs).
//! SEE-ALSO: server/src/server/lead_runtime.rs (the watcher), server/src/storage/migrations/0084_lead_links.sql,
//! server/src/ghostex_cli/agents/guide_leads.md, packages/gx-core/src/sidebar_view/rows.rs (nesting).

mod consent;
mod held;
mod project_switch;
mod records;
mod remote;

pub(crate) use consent::*;
pub(crate) use held::*;
pub(crate) use project_switch::*;
pub(crate) use records::*;
pub(crate) use remote::*;

use rusqlite::Connection;
use serde_json::{json, Map, Value};

use crate::coordinators::SessionKey;
use crate::domain::{DomainRepository, DomainStateError};
use crate::ids::create_global_session_ref;
use crate::security::Principal;

pub const LEAD_LINKS_ENDPOINT: &str = "/api/leadLinks";

fn text(params: &Map<String, Value>, key: &str) -> Option<String> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn ids(
    params: &Map<String, Value>,
    project_key: &str,
    session_key: &str,
) -> Result<SessionKey, DomainStateError> {
    match (text(params, project_key), text(params, session_key)) {
        (Some(project_id), Some(session_id)) => Ok((project_id, session_id)),
        _ => Err(DomainStateError::bad_request(format!(
            "This lead link request needs {project_key} and {session_key}."
        ))),
    }
}

/// Who asked, for the link rules.
///
/// CDXC:LeadLinks 2026-11-20 FIX:
/// Opus review of #678, finding 5 (the coordinator's decision): every caller that was not a
/// session passed as the user, so another computer's agents (`Peer`, the endpoint is
/// remote-allowed) could link, unlink or stop any two sessions here, against "another computer is
/// never the user" (236e4b3ef) and `caller_may_reopen`. Now the owner's app, a paired phone and the
/// token file (the user's own terminal) are the user; a session follows the "only itself as lead"
/// rule; Guest, Extension and Anonymous are refused; and a Peer may never link, and may Unlink or
/// Stop leading only when the desktop app issued its grant (`owner_issued`, the relay work of the
/// same day). The desktop's own menu on another computer's sessions does not come as a Peer: it
/// calls that computer's gxserver over its own connection with its owner session or token
/// (`gpui_remote_gxserver_request_target`), so it counts as the user there.
#[derive(Clone, Debug, PartialEq, Eq)]
enum LinkCaller {
    User,
    Session(SessionKey),
    /// Another computer; `owner_issued` when the desktop app issued its grant.
    Peer {
        owner_issued: bool,
    },
    Refused,
}

fn link_caller(caller: &Principal) -> LinkCaller {
    match caller {
        Principal::Owner { .. } | Principal::Device { .. } | Principal::LocalAgent => {
            LinkCaller::User
        }
        Principal::Session {
            project_id,
            session_id,
            ..
        } => LinkCaller::Session((project_id.clone(), session_id.clone())),
        Principal::Peer { server_id, .. } => LinkCaller::Peer {
            owner_issued: crate::connected_computers::owner_issued(server_id),
        },
        Principal::Guest { .. } | Principal::Extension { .. } | Principal::Anonymous => {
            LinkCaller::Refused
        }
    }
}

const NOT_ALLOWED: &str = "Only the user, or a session on this computer, can change lead links.";

/// The calling session, when an agent session's own token made the call.
fn calling_session(caller: &Principal) -> Option<SessionKey> {
    match caller {
        Principal::Session {
            project_id,
            session_id,
            ..
        } => Some((project_id.clone(), session_id.clone())),
        _ => None,
    }
}

fn is_coordinator_or_thread(db: &Connection, key: &SessionKey) -> bool {
    crate::coordinators::read_coordinator(db, &key.0, &key.1)
        .ok()
        .flatten()
        .is_some()
        || crate::coordinators::read_thread(db, &key.0, &key.1)
            .ok()
            .flatten()
            .is_some()
}

fn session_title(repository: &DomainRepository<'_>, key: &SessionKey) -> String {
    repository
        .get_session(&key.0, &key.1)
        .ok()
        .flatten()
        .and_then(|session| {
            session
                .get("title")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or_default()
}

/// The link rules and the write: `linked` reports to `lead` from now on. Returns the lead it had
/// before, if any. `by_session` says an agent session asked (it may only make itself the lead,
/// checked by the caller); the user (the app, the phone, their own terminal) may also move a
/// session from one lead to another.
///
/// CDXC:LeadLinks 2026-11-20 FIX:
/// Opus review of #678, finding 1: a session could take a session already linked to another lead
/// with `agents link X --lead self`, and the report owed to that lead then went to it. A session
/// already linked elsewhere is now refused to an agent ("only the user can move it"), and any
/// change of lead starts the link afresh (records.rs `write_lead_link`).
///
/// CDXC:LeadLinks 2026-11-20 FIX:
/// Opus review of #678, finding 8: the "one level deep" checks and the write ran separately, so A
/// linking B under itself while B linked A under itself could both pass and leave each leading
/// the other. They run in one `BEGIN IMMEDIATE` transaction now, so the second waits for the first
/// and then sees it.
pub(crate) fn link_checked(
    db: &Connection,
    by_session: bool,
    linked: &SessionKey,
    lead: &SessionKey,
    owed: bool,
) -> Result<Option<SessionKey>, DomainStateError> {
    let transaction =
        rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)
            .map_err(crate::coordinators::sql_error)?;
    let before = link_rules_and_write(&transaction, by_session, linked, lead, owed)?;
    transaction
        .commit()
        .map_err(crate::coordinators::sql_error)?;
    Ok(before)
}

fn link_rules_and_write(
    db: &Connection,
    by_session: bool,
    linked: &SessionKey,
    lead: &SessionKey,
    owed: bool,
) -> Result<Option<SessionKey>, DomainStateError> {
    if linked == lead {
        return Err(DomainStateError::bad_request(
            "A session can't be its own lead.",
        ));
    }
    if is_coordinator_or_thread(db, lead) {
        return Err(DomainStateError::bad_request(
            "A coordinator or a coordinator's thread can't be a lead: a coordinator has threads (ghostex coordinator start-thread).",
        ));
    }
    if is_coordinator_or_thread(db, linked) {
        return Err(DomainStateError::bad_request(
            "That session is a coordinator or a coordinator's thread, so it can't be linked to a lead.",
        ));
    }
    if let Some(refusal) = depth_refusal(db, linked, lead)? {
        return Err(DomainStateError::bad_request(refusal));
    }
    if by_session {
        if let Some(refusal) = lead_consent_refusal(db, lead)? {
            return Err(DomainStateError::bad_request(refusal));
        }
    }
    let before = read_lead_link(db, &linked.0, &linked.1)?.map(|link| link.lead_key());
    if by_session && before.as_ref().is_some_and(|previous| previous != lead) {
        return Err(DomainStateError::bad_request(
            "That session is linked to another lead; only the user can move it.",
        ));
    }
    write_lead_link(db, linked, lead, owed)?;
    Ok(before)
}

/// Links a worker on another computer to `lead`, with the same rules as a local link: an agent
/// session needs the user's Lead consent for itself and can't take a worker already linked to
/// another lead, and the lead must be allowed to lead. The checks and the write run in one
/// `BEGIN IMMEDIATE` transaction, so a consent turned off or a link moved meanwhile is seen.
///
/// CDXC:LeadLinks 2026-12-18 FIX:
/// Review of #1734: a worker started late on another computer (`agents create --computer ... --lead self`, linked when the remote start finished) was written straight to the store without the consent, may-lead and already-linked checks `linkRemote` makes, so a chat without Lead consent could still end up leading it. Both paths now go through this one function.
pub(crate) fn link_remote_checked(
    db: &Connection,
    by_session: bool,
    remote: &RemoteLeadKey,
    lead: &SessionKey,
    title: &str,
    owed: bool,
    report_marker: Option<&str>,
) -> Result<RemoteLeadLink, DomainStateError> {
    crate::coordinators::in_write_transaction(db, |db| {
        if by_session {
            if let Some(refusal) = lead_consent_refusal(db, lead)? {
                return Err(DomainStateError::bad_request(refusal));
            }
        }
        if let Some(refusal) = new_link_refusal(db, lead)? {
            return Err(DomainStateError::bad_request(refusal));
        }
        if by_session
            && read_remote_lead_link(db, &remote.0, &remote.1, &remote.2)
                .is_some_and(|existing| existing.lead_key() != *lead)
        {
            return Err(DomainStateError::bad_request(
                "That remote session is already linked to another lead. Only the user can move it.",
            ));
        }
        write_remote_lead_link(db, remote, lead, title, owed, report_marker)
    })
}

/// How many links a chain may have: a main lead, its sub-leads, and their linked sessions.
pub(crate) const MAX_LINK_DEPTH: usize = 2;

/// The leads above `session`, nearest first. Stops after `MAX_LINK_DEPTH + 1` steps, and at a
/// session seen before (links written before the depth rule can't loop, but a hand-edited table
/// could).
pub(crate) fn leads_above(
    db: &Connection,
    session: &SessionKey,
) -> Result<Vec<SessionKey>, DomainStateError> {
    let mut chain: Vec<SessionKey> = Vec::new();
    let mut at = session.clone();
    while chain.len() <= MAX_LINK_DEPTH {
        let Some(link) = read_lead_link(db, &at.0, &at.1)? else {
            break;
        };
        let lead = link.lead_key();
        if lead == *session || chain.contains(&lead) {
            break;
        }
        chain.push(lead.clone());
        at = lead;
    }
    Ok(chain)
}

/// How many levels of links hang below `session`: 0 when it leads nobody, 1 when its linked
/// sessions lead nobody, and so on (counted up to one past `MAX_LINK_DEPTH`).
fn levels_below(db: &Connection, session: &SessionKey) -> Result<usize, DomainStateError> {
    let mut level = 0;
    let mut current = vec![session.clone()];
    let mut seen = vec![session.clone()];
    while level <= MAX_LINK_DEPTH {
        let mut next = Vec::new();
        for lead in &current {
            for link in links_of_lead(db, &lead.0, &lead.1)? {
                let key = link.key();
                if !seen.contains(&key) {
                    seen.push(key.clone());
                    next.push(key);
                }
            }
        }
        if next.is_empty() {
            // Workers on other computers are leaves one level down: they lead nobody here.
            if current
                .iter()
                .any(|lead| has_remote_links_of_lead(db, &lead.0, &lead.1))
            {
                level += 1;
            }
            break;
        }
        level += 1;
        current = next;
    }
    Ok(level)
}

/// Why linking `linked` under `lead` would make a loop or a chain deeper than `MAX_LINK_DEPTH`.
fn depth_refusal(
    db: &Connection,
    linked: &SessionKey,
    lead: &SessionKey,
) -> Result<Option<&'static str>, DomainStateError> {
    let above = leads_above(db, lead)?;
    if above.contains(linked) {
        return Ok(Some(
            "That would make a loop: the lead already reports to that session, directly or through a sub-lead.",
        ));
    }
    if above.len() + 1 > MAX_LINK_DEPTH {
        return Ok(Some(
            "The lead is already two levels down (it reports to a sub-lead), so it can't lead; links go at most two levels deep: a lead, its sub-leads, and their sessions.",
        ));
    }
    let below = levels_below(db, linked)?;
    if above.len() + 1 + below > MAX_LINK_DEPTH {
        return Ok(Some(if below >= MAX_LINK_DEPTH {
            "That session leads sub-leads, so it can't be linked to a lead; links go at most two levels deep: a lead, its sub-leads, and their sessions."
        } else {
            "That session leads other sessions and the lead reports to a lead itself, so this would make three levels; links go at most two levels deep: a lead, its sub-leads, and their sessions."
        }));
    }
    Ok(None)
}

/// The links below `lead`, its own first and each sub-lead's right after that sub-lead's row.
fn links_in_tree(db: &Connection, lead: &SessionKey) -> Result<Vec<LeadLink>, DomainStateError> {
    let mut rows = Vec::new();
    let mut seen = vec![lead.clone()];
    let mut stack = links_of_lead(db, &lead.0, &lead.1)?;
    stack.reverse();
    while let Some(link) = stack.pop() {
        let key = link.key();
        if seen.contains(&key) || rows.len() > 1_000 {
            continue;
        }
        seen.push(key.clone());
        let mut below = links_of_lead(db, &key.0, &key.1)?;
        below.reverse();
        rows.push(link);
        stack.extend(below);
    }
    Ok(rows)
}

/// Why a session not created yet couldn't be linked under `lead` (`agents create --lead` asks
/// first, so a refused link creates nothing): the lead's own rules and the depth.
fn new_link_refusal(
    db: &Connection,
    lead: &SessionKey,
) -> Result<Option<&'static str>, DomainStateError> {
    if is_coordinator_or_thread(db, lead) {
        return Ok(Some(
            "A coordinator or a coordinator's thread can't be a lead: a coordinator has threads (ghostex coordinator start-thread).",
        ));
    }
    Ok((leads_above(db, lead)?.len() + 1 > MAX_LINK_DEPTH).then_some(
        "The lead is already two levels down (it reports to a sub-lead), so it can't lead; links go at most two levels deep: a lead, its sub-leads, and their sessions.",
    ))
}

/// Every link, each top lead's tree together (`links_in_tree`), so a list shows each row under its
/// own lead (Opus review of #701, finding 4); links no tree reaches (a hand-made loop) come last.
fn all_links_in_trees(db: &Connection) -> Result<Vec<LeadLink>, DomainStateError> {
    let all = list_lead_links(db)?;
    let mut tops: Vec<SessionKey> = Vec::new();
    for link in &all {
        let lead = link.lead_key();
        if read_lead_link(db, &lead.0, &lead.1)?.is_none() && !tops.contains(&lead) {
            tops.push(lead);
        }
    }
    let mut rows = Vec::new();
    for top in &tops {
        rows.extend(links_in_tree(db, top)?);
    }
    for link in all {
        if !rows.iter().any(|row: &LeadLink| row.key() == link.key()) {
            rows.push(link);
        }
    }
    Ok(rows)
}

/// One transcript row as `lead_turn_reply` reads it: a message someone typed (`user`) or the
/// agent's words, with its time (ms) when the transcript has one.
#[derive(Clone, Debug)]
pub(crate) struct TurnRow {
    pub user: bool,
    pub text: String,
    pub at: Option<i64>,
    /// The harness handed the agent its own background work back (`<task-notification>`): nobody
    /// typed it, so `user` is false and `text` empty.
    pub hand_back: bool,
    /// Another row nobody typed that starts a turn of its own (a scheduled wake-up, a slash
    /// command, a Ghostex note): `user` is false and `text` empty.
    pub wake_up: bool,
    /// The row holds a tool call or result: the agent's own work inside a turn (`text` keeps any
    /// words the agent wrote beside the call).
    pub work: bool,
}

/// A lead's message reaches its transcript a moment after the send that marked the link owed.
const LEAD_MESSAGE_SLACK_MS: i64 = 30_000;

/// The reply to the lead's newest message: the agent's last words after that message and before
/// the next message the user typed there. `None` until there is one. `rows` are oldest first;
/// `lead_ref` is the lead's Global Ref, which the sender block of each of its messages names.
///
/// CDXC:LeadLinks 2026-11-20 FIX:
/// Opus review of #678, finding 3: the report took the newest reply newer than `owedSince`, read
/// again on every try, so a retried report (the lead busy) or a lead message that reached a
/// session busy with the user's turn could send the lead the user's own turn, and then count the
/// lead's turn as reported. The reply is now found from the lead's own message (its sender block),
/// so a retry gives the same reply and a turn the user starts afterwards is never sent.
#[cfg(test)]
pub(crate) fn lead_turn_reply(rows: &[TurnRow], lead_ref: &str, owed_ms: i64) -> Option<String> {
    lead_turn(rows, lead_ref, &[], owed_ms)?.reply
}

/// Where the lead's turn stands in a linked session's transcript: found from the lead's newest
/// message (`lead_turn_reply`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LeadTurn {
    /// The agent's last words after the lead's message, before the user typed anything there.
    pub reply: Option<String>,
    /// When the transcript says `reply` was written (ms).
    pub reply_at: Option<i64>,
    /// The user typed a message after the lead's: the session is on the user's own turn now.
    pub user_after: bool,
}

/// The lead's turn, or `None` while its message is not in `rows` (not typed yet, or older than
/// what is owed).
///
/// CDXC:LeadLinks 2026-11-20 FIX:
/// Opus re-review of #678: the waiting and quiet notices fired for whatever the session was doing
/// while a turn was owed, so a turn left owed passed the user's own later turns (and the waiting
/// prompt's summary) to the lead. They are sent only while the lead's turn is open: its message is
/// in the transcript and the user has typed nothing since (`user_after`).
///
/// CDXC:LeadLinks 2026-11-21 FIX:
/// Opus review of #701, finding 1: Ghostex types a worker's report into its busy sub-lead mid-turn,
/// and that report counted as "the user typed", so the main lead got the sub-lead's words from
/// before it (or nothing, leaving the turn owed for good). A report from one of the session's own
/// linked sessions (`own_linked_refs`, by its sender block) belongs to the turn it lands in.
pub(crate) fn lead_turn(
    rows: &[TurnRow],
    lead_ref: &str,
    own_linked_refs: &[String],
    owed_ms: i64,
) -> Option<LeadTurn> {
    let from_lead = |row: &TurnRow| {
        row.user && crate::coordinators::find_own_agent_message_block(&row.text, lead_ref).is_some()
    };
    // A report from one of this session's own linked sessions (it is a sub-lead) is typed into it
    // mid-turn; it belongs to the turn it lands in, never the user's.
    let from_own_linked = |row: &TurnRow| {
        row.user
            && own_linked_refs.iter().any(|linked| {
                crate::coordinators::find_own_agent_message_block(&row.text, linked).is_some()
            })
    };
    let start = rows.iter().rposition(|row| {
        from_lead(row)
            && row
                .at
                .is_none_or(|at| at + LEAD_MESSAGE_SLACK_MS >= owed_ms)
    })?;
    let after = &rows[start + 1..];
    let reply = after
        .iter()
        .take_while(|row| !row.user || from_lead(row) || from_own_linked(row))
        .filter(|row| !row.user && !row.text.trim().is_empty())
        .last();
    Some(LeadTurn {
        reply: reply.map(|row| row.text.clone()),
        reply_at: reply.and_then(|row| row.at),
        user_after: after
            .iter()
            .any(|row| row.user && !from_lead(row) && !from_own_linked(row)),
    })
}

/// Whether the agent wrote new words in a turn its own background work started after the lead's
/// turn was reported: after the lead's message (`reported_owed_ms`, the reported turn's
/// `owedSince`) nobody typed anything, and after the reported reply (`reported_ms`, the reply's own
/// time when the transcript had one, else when the report went out) the harness handed a
/// background job back and the agent answered it.
///
/// CDXC:LeadLinks 2026-12-03 WHY:
/// GitHub #985: a linked Claude Code session starts a background job, says it is waiting and ends
/// the lead's turn, which is reported. The job's hand-back (`<task-notification>`) then starts a
/// new turn with the real answer, and that turn was never reported, since only a turn the lead's
/// message starts is owed. Nobody typed the hand-back, so it continues the lead's task (Codex hands
/// back inside the same turn, so it never needed this). Only a hand-back after the reported reply
/// counts (one inside the reported turn was part of it), and only words written before anything
/// else starts a turn: the user typing ends the lead's task for good, and a report from a
/// sub-lead's own linked session, a scheduled wake-up, a slash command or a Ghostex note starts a
/// turn that is not the lead's (a sub-lead sends its own workers' results on itself, `ghostex
/// agents guide leads`).
pub(crate) fn lead_turn_continued(
    rows: &[TurnRow],
    lead_ref: &str,
    own_linked_refs: &[String],
    reported_owed_ms: i64,
    reported_ms: i64,
) -> bool {
    let from_lead = |row: &TurnRow| {
        row.user && crate::coordinators::find_own_agent_message_block(&row.text, lead_ref).is_some()
    };
    let from_own_linked = |row: &TurnRow| {
        row.user
            && own_linked_refs.iter().any(|linked| {
                crate::coordinators::find_own_agent_message_block(&row.text, linked).is_some()
            })
    };
    let Some(start) = rows.iter().rposition(|row| {
        from_lead(row)
            && row
                .at
                .is_none_or(|at| at + LEAD_MESSAGE_SLACK_MS >= reported_owed_ms)
    }) else {
        return false;
    };
    let mut handed_back = false;
    for row in &rows[start + 1..] {
        let own_report = from_own_linked(row);
        if row.user && !own_report {
            return false;
        }
        // Rows up to the reported reply belong to the turn already reported.
        if !row.at.is_some_and(|at| at > reported_ms) {
            continue;
        }
        if row.hand_back {
            handed_back = true;
        } else if row.wake_up || own_report {
            handed_back = false;
        } else if handed_back && !row.user && !row.text.trim().is_empty() {
            return true;
        }
    }
    false
}

/// The final messages of the lead's turns that ended before its newest one, oldest first: the
/// lead's message started the turn (or one of the session's own linked sessions reported into it),
/// the agent's last row in it was words, not a tool call, and the next message started a new turn.
/// Only replies written after `since_ms` (the last reported reply) count.
///
/// CDXC:LeadLinks 2026-12-16 FIX:
/// GitHub #1693 (the lead side of #1525, which was fixed for coordinators only): a link keeps one
/// `owedSince`, the oldest lead message not reported yet, and its report quoted the turn of the
/// lead's newest message only. When the lead's next message reached the worker in the seconds
/// between a turn's end and its report, the worker was working again before the report went out,
/// and that earlier turn's final message never reached the lead (6 of 6 on 13.5.0 with the next
/// message 3.5 to 5.2 s after the turn ended). The report of the newest turn now carries every
/// earlier lead turn that ended unreported, the way a coordinator's report does
/// (`coordinators::append_earlier_turns`). A message folded into a running turn follows a tool
/// row, so it never makes a progress line look like a finished turn (GitHub #1529).
///
/// CDXC:LeadLinks 2026-12-18 FIX:
/// GitHub #1834: a background job's hand-back did not end a turn here, so with `--report-marker`
/// a marked final message followed within seconds by the hand-back's turn (unmarked) sat inside
/// one long turn, was never listed, and the lead got nothing. On a link with a marker
/// (`hand_back_ends_turn`) a hand-back now ends the turn before it, so its final message is listed
/// and the marker filter keeps it. Links without a marker keep #1529's rule (an `<agent-message>`
/// lands mid-turn, so a hand-back is never a boundary there).
pub(crate) fn earlier_lead_turn_replies(
    rows: &[TurnRow],
    lead_ref: &str,
    own_linked_refs: &[String],
    owed_ms: i64,
    since_ms: Option<i64>,
    hand_back_ends_turn: bool,
) -> Vec<String> {
    let from_lead = |row: &TurnRow| {
        row.user && crate::coordinators::find_own_agent_message_block(&row.text, lead_ref).is_some()
    };
    let from_own_linked = |row: &TurnRow| {
        row.user
            && own_linked_refs.iter().any(|linked| {
                crate::coordinators::find_own_agent_message_block(&row.text, linked).is_some()
            })
    };
    let Some(start) = rows.iter().position(|row| {
        from_lead(row)
            && row
                .at
                .is_none_or(|at| at + LEAD_MESSAGE_SLACK_MS >= owed_ms)
    }) else {
        return Vec::new();
    };
    let mut replies: Vec<String> = Vec::new();
    let mut lead_owns_turn = true;
    // The turn's last row that says anything about it: words, or the agent's own work.
    let mut last: Option<&TurnRow> = None;
    for row in &rows[start + 1..] {
        let starts_turn = row.user || row.wake_up;
        // A background job's hand-back continues the lead's task, but it starts a new turn: the
        // words that ended the turn before it are that turn's final message.
        if hand_back_ends_turn && row.hand_back && !starts_turn {
            let ended_with_words = last.filter(|row| !row.work && !row.hand_back);
            if let Some(reply) = ended_with_words.filter(|_| lead_owns_turn) {
                push_reply(&mut replies, reply, since_ms);
            }
            last = Some(row);
            continue;
        }
        if !starts_turn {
            if row.work || row.hand_back || !row.text.trim().is_empty() {
                last = Some(row);
            }
            continue;
        }
        let ended_with_words = last.filter(|row| !row.work && !row.hand_back);
        if let Some(reply) = ended_with_words.filter(|_| lead_owns_turn) {
            push_reply(&mut replies, reply, since_ms);
        }
        // A report from one of its own linked sessions continues whichever turn it lands in.
        if !from_own_linked(row) {
            lead_owns_turn = from_lead(row);
        }
        last = None;
    }
    replies
}

/// Adds a turn's final message to `replies` when it is newer than the last reported reply and not
/// there yet.
fn push_reply(replies: &mut Vec<String>, reply: &TurnRow, since_ms: Option<i64>) {
    let new = match (since_ms, reply.at) {
        (Some(since), Some(at)) => at > since,
        _ => true,
    };
    let text = reply.text.trim();
    if new && !text.is_empty() && !replies.iter().any(|known| known == text) {
        replies.push(text.to_string());
    }
}

/// The time (ms) of the lead's first message after the reply its last report quoted
/// (`reported_ms`): that message started a turn the report did not cover.
///
/// CDXC:LeadLinks 2026-12-16 FIX:
/// GitHub #1693: when a report went out after the lead's next message had reached the worker (the
/// report quoting the earlier turn, as it should), settling it cleared `owedSince` (which still
/// held the earlier message's time), so the newer turn was never reported. A lead message newer
/// than the reported reply makes the link owed again from that message.
pub(crate) fn lead_message_after_report(
    rows: &[TurnRow],
    lead_ref: &str,
    reported_ms: i64,
) -> Option<i64> {
    rows.iter()
        .filter(|row| {
            row.user
                && crate::coordinators::find_own_agent_message_block(&row.text, lead_ref).is_some()
        })
        .filter_map(|row| row.at)
        .find(|at| *at > reported_ms)
}

/// How far a lead's message may come before `owedSince` (the send is marked after it is typed).
pub(crate) const LEAD_TURN_SLACK_MS: i64 = LEAD_MESSAGE_SLACK_MS;

/// How new a session may be for a link to say its first task is the lead's (`owed`).
const FRESH_SESSION_MS: i64 = 60_000;

/// Whether a link's `owed` is honoured: only for a session just created (`agents create --lead
/// --task`, which links before it queues the task) that has not replied to anything yet.
///
/// CDXC:LeadLinks 2026-11-20 FIX:
/// Opus review of #678, finding 2: `owed` came from the request, so a session could link an
/// existing session under itself with `"owed": true` and get the user's own next turn there
/// forwarded to it. A session that already exists starts owing nothing; its first reported turn
/// is the one the lead starts with a message.
pub(crate) fn honours_owed(session: &Value, now_ms: i64, has_reply: bool) -> bool {
    let created_ms = session
        .get("createdAt")
        .and_then(Value::as_str)
        .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
        .map(|at| at.timestamp_millis());
    !has_reply && created_ms.is_some_and(|created| now_ms - created <= FRESH_SESSION_MS)
}

/// What an endpoint answered, plus the sessions whose sidebar rows changed.
/// A `reportMarker` param: one word of up to 40 letters, digits, `-` or `_`, or "" to forward every
/// finished turn again.
///
/// CDXC:LeadLinks 2026-12-16 DECISION:
/// GitHub #1697, item 3 (40 to 50% of forwarded turns were not results: "waiting for the build", "got it", a sub-lead's reply to the user): the reporter asked for a link that forwards a finished turn only when its last message starts with a marker the lead sets, keeping the three trouble signals (waiting for an answer, no output for 8 minutes, closed) as they are, with today's behaviour the default. The maintainer agreed to add it, taught only to agents whose user says "use ghostex leads command" (guide_leads.md), because most people use coordinators. A turn whose final message lacks the marker settles silently, as if reported, so a later turn its own background work starts is still checked as that task's continuation.
fn report_marker_param(value: &Value) -> Result<String, DomainStateError> {
    let marker = value.as_str().map(str::trim).ok_or_else(|| {
        DomainStateError::bad_request("reportMarker must be a word, or \"\" for every turn.")
    })?;
    if marker.chars().count() > 40
        || !marker
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_'))
    {
        return Err(DomainStateError::bad_request(
            "The report marker must be one word of up to 40 letters, digits, - or _.",
        ));
    }
    Ok(marker.to_string())
}

pub struct LeadLinksOutput {
    pub result: Value,
    pub changed_sessions: Vec<SessionKey>,
}

pub fn handle_lead_links_endpoint(
    caller: &Principal,
    db: &Connection,
    repository: &DomainRepository<'_>,
    server_id: &str,
    params: &Map<String, Value>,
) -> Result<LeadLinksOutput, DomainStateError> {
    let who = link_caller(caller);
    let caller_session = match &who {
        LinkCaller::Session(key) => Some(key.clone()),
        _ => None,
    };
    // Unlink and Stop leading only end links, so the user's own other computer may use them.
    let may_unlink = match &who {
        LinkCaller::User | LinkCaller::Session(_) => true,
        LinkCaller::Peer { owner_issued } => *owner_issued,
        LinkCaller::Refused => false,
    };
    let global_ref = |key: &SessionKey| create_global_session_ref(server_id, &key.0, &key.1);
    match text(params, "op").as_deref().unwrap_or("list") {
        "link" => {
            let linked = ids(params, "projectId", "sessionId")?;
            let lead = ids(params, "leadProjectId", "leadSessionId")?;
            if matches!(who, LinkCaller::Peer { .. } | LinkCaller::Refused) {
                return Err(DomainStateError::bad_request(NOT_ALLOWED));
            }
            if let Some(caller) = &caller_session {
                if caller != &lead {
                    return Err(DomainStateError::bad_request(
                        "A session can only link sessions to itself (--lead self). Only the user can link a session to another lead.",
                    ));
                }
                if let Some(refusal) = lead_consent_refusal(db, &lead)? {
                    return Err(DomainStateError::bad_request(refusal));
                }
            }
            for (key, what) in [(&linked, "session to link"), (&lead, "lead")] {
                if repository.get_session(&key.0, &key.1)?.is_none() {
                    return Err(DomainStateError::not_found(format!(
                        "The {what} was not found on this computer."
                    )));
                }
            }
            let owed = params.get("owed").and_then(Value::as_bool) == Some(true)
                && repository
                    .get_session(&linked.0, &linked.1)?
                    .is_some_and(|session| {
                        honours_owed(
                            &session,
                            chrono::Utc::now().timestamp_millis(),
                            crate::notification_feed::body::last_assistant_message(&session)
                                .is_some(),
                        )
                    });
            let report_marker = match params.get("reportMarker") {
                None | Some(Value::Null) => None,
                Some(value) => Some(report_marker_param(value)?),
            };
            let previous = link_checked(db, caller_session.is_some(), &linked, &lead, owed)?;
            if let Some(marker) = &report_marker {
                set_report_marker(db, &linked, Some(marker))?;
            }
            // `agents create --lead` made this session for the lead: it is a lean Codex worker
            // from its first start when that setting is on (agents/codex_lean.rs). Set here, once
            // the link holds, so a refused link leaves no marker behind (Opus review of #701,
            // finding 2); only a session just created that has not replied yet qualifies.
            let worker = params.get("startedForLead").and_then(Value::as_bool) == Some(true)
                && repository
                    .get_session(&linked.0, &linked.1)?
                    .is_some_and(|session| {
                        honours_owed(
                            &session,
                            chrono::Utc::now().timestamp_millis(),
                            crate::notification_feed::body::last_assistant_message(&session)
                                .is_some(),
                        )
                    });
            if worker {
                mark_lead_worker(db, &linked)?;
            }
            let mut changed = vec![linked.clone(), lead.clone()];
            if let Some(previous) = previous.filter(|previous| *previous != lead) {
                changed.push(previous);
            }
            Ok(LeadLinksOutput {
                result: json!({
                    "linked": true,
                    "globalRef": global_ref(&linked),
                    "leadGlobalRef": global_ref(&lead),
                    "leadTitle": session_title(repository, &lead),
                    "owed": owed,
                    "reportMarker": read_lead_link(db, &linked.0, &linked.1)?
                        .and_then(|link| link.report_marker),
                }),
                changed_sessions: changed,
            })
        }
        // The link rules for a session about to be created under `lead`, so `agents create
        // --lead` refuses before it creates anything (Opus review of #701, finding 2).
        "check" => {
            let lead = ids(params, "leadProjectId", "leadSessionId")?;
            if matches!(who, LinkCaller::Peer { .. } | LinkCaller::Refused) {
                return Err(DomainStateError::bad_request(NOT_ALLOWED));
            }
            if caller_session
                .as_ref()
                .is_some_and(|caller| caller != &lead)
            {
                return Err(DomainStateError::bad_request(
                    "A session can only link sessions to itself (--lead self). Only the user can link a session to another lead.",
                ));
            }
            if caller_session.is_some() {
                if let Some(refusal) = lead_consent_refusal(db, &lead)? {
                    return Err(DomainStateError::bad_request(refusal));
                }
            }
            if repository.get_session(&lead.0, &lead.1)?.is_none() {
                return Err(DomainStateError::not_found(
                    "The lead was not found on this computer.",
                ));
            }
            if let Some(refusal) = new_link_refusal(db, &lead)? {
                return Err(DomainStateError::bad_request(refusal));
            }
            Ok(LeadLinksOutput {
                result: json!({ "allowed": true, "leadTitle": session_title(repository, &lead) }),
                changed_sessions: Vec::new(),
            })
        }
        "checkRemote" => {
            let lead = ids(params, "leadProjectId", "leadSessionId")?;
            if matches!(who, LinkCaller::Peer { .. } | LinkCaller::Refused) {
                return Err(DomainStateError::bad_request(NOT_ALLOWED));
            }
            if caller_session
                .as_ref()
                .is_some_and(|caller| caller != &lead)
            {
                return Err(DomainStateError::bad_request(
                    "A session can only link sessions to itself (--lead self). Only the user can link a session to another lead.",
                ));
            }
            if caller_session.is_some() {
                if let Some(refusal) = lead_consent_refusal(db, &lead)? {
                    return Err(DomainStateError::bad_request(refusal));
                }
            }
            if repository.get_session(&lead.0, &lead.1)?.is_none() {
                return Err(DomainStateError::not_found(
                    "The lead was not found on this computer.",
                ));
            }
            if let Some(refusal) = new_link_refusal(db, &lead)? {
                return Err(DomainStateError::bad_request(refusal));
            }
            Ok(LeadLinksOutput {
                result: json!({ "allowed": true, "leadTitle": session_title(repository, &lead) }),
                changed_sessions: Vec::new(),
            })
        }
        "linkRemote" => {
            let remote_server_id = text(params, "serverId").ok_or_else(|| {
                DomainStateError::bad_request("linkRemote needs serverId.")
            })?;
            let linked = ids(params, "projectId", "sessionId")?;
            let lead = ids(params, "leadProjectId", "leadSessionId")?;
            if matches!(who, LinkCaller::Peer { .. } | LinkCaller::Refused) {
                return Err(DomainStateError::bad_request(NOT_ALLOWED));
            }
            if remote_server_id == server_id {
                return Err(DomainStateError::bad_request(
                    "That session is on this computer: link it without --computer.",
                ));
            }
            if let Some(caller) = &caller_session {
                if caller != &lead {
                    return Err(DomainStateError::bad_request(
                        "A session can only link sessions to itself (--lead self). Only the user can link a session to another lead.",
                    ));
                }
            }
            if repository.get_session(&lead.0, &lead.1)?.is_none() {
                return Err(DomainStateError::not_found(
                    "The lead was not found on this computer.",
                ));
            }
            let report_marker = match params.get("reportMarker") {
                None | Some(Value::Null) => None,
                Some(value) => Some(report_marker_param(value)?),
            };
            let title = text(params, "title").unwrap_or_default();
            let owed = params.get("owed").and_then(Value::as_bool) == Some(true);
            let remote_key = (remote_server_id.clone(), linked.0.clone(), linked.1.clone());
            let saved = link_remote_checked(
                db,
                caller_session.is_some(),
                &remote_key,
                &lead,
                &title,
                owed,
                report_marker.as_deref(),
            )?;
            let remote_ref = create_global_session_ref(&remote_server_id, &linked.0, &linked.1);
            Ok(LeadLinksOutput {
                result: json!({
                    "linked": true,
                    "remote": true,
                    "serverId": remote_server_id,
                    "globalRef": remote_ref,
                    "leadGlobalRef": global_ref(&lead),
                    "leadTitle": session_title(repository, &lead),
                    "owed": saved.owed_since.is_some(),
                    "reportMarker": saved.report_marker,
                }),
                changed_sessions: vec![lead],
            })
        }
        "unlinkRemote" => {
            let remote_server_id = text(params, "serverId").ok_or_else(|| {
                DomainStateError::bad_request("unlinkRemote needs serverId.")
            })?;
            let linked = ids(params, "projectId", "sessionId")?;
            if !may_unlink {
                return Err(DomainStateError::bad_request(NOT_ALLOWED));
            }
            let remote_key = (remote_server_id.clone(), linked.0.clone(), linked.1.clone());
            // Checked and removed in one write transaction, so a link moved meanwhile is not
            // removed for a caller that no longer leads it.
            let existing = crate::coordinators::in_write_transaction(db, |db| {
                let Some(existing) =
                    read_remote_lead_link(db, &remote_key.0, &remote_key.1, &remote_key.2)
                else {
                    return Err(DomainStateError::not_found(
                        "That remote session is not linked to a lead.",
                    ));
                };
                if let Some(caller) = &caller_session {
                    if caller != &existing.lead_key() {
                        return Err(DomainStateError::bad_request(
                            "Only its lead or the user can unlink it.",
                        ));
                    }
                }
                delete_remote_lead_link(db, &remote_key)?;
                Ok(existing)
            })?;
            Ok(LeadLinksOutput {
                result: json!({
                    "unlinked": true,
                    "remote": true,
                    "globalRef": create_global_session_ref(&remote_server_id, &linked.0, &linked.1),
                    "leadGlobalRef": global_ref(&existing.lead_key()),
                }),
                changed_sessions: vec![existing.lead_key()],
            })
        }
        "unlink" => {
            let linked = ids(params, "projectId", "sessionId")?;
            if !may_unlink {
                return Err(DomainStateError::bad_request(NOT_ALLOWED));
            }
            // A subworker becomes an ordinary session (agents/subworker_links/).
            if let Some(link) =
                crate::agents::subworker_links::read_subworker_link(db, "", &linked.0, &linked.1)
            {
                if caller_session
                    .as_ref()
                    .is_some_and(|caller| caller != &link.opener_key() && caller != &linked)
                {
                    return Err(DomainStateError::bad_request(
                        "Only the session that opened it, the session itself or the user can unlink it.",
                    ));
                }
                crate::agents::subworker_links::remove_subworker_link(db, "", &linked.0, &linked.1)?;
                return Ok(LeadLinksOutput {
                    result: json!({
                        "unlinked": true,
                        "globalRef": global_ref(&linked),
                        "leadGlobalRef": global_ref(&link.opener_key()),
                    }),
                    changed_sessions: vec![linked, link.opener_key()],
                });
            }
            let Some(link) = read_lead_link(db, &linked.0, &linked.1)? else {
                return Err(DomainStateError::not_found(
                    "That session is not linked to a lead.",
                ));
            };
            if let Some(caller) = &caller_session {
                if caller != &link.lead_key() && caller != &linked {
                    return Err(DomainStateError::bad_request(
                        "Only its lead, the session itself or the user can unlink it.",
                    ));
                }
            }
            remove_lead_link(db, &linked.0, &linked.1)?;
            Ok(LeadLinksOutput {
                result: json!({
                    "unlinked": true,
                    "globalRef": global_ref(&linked),
                    "leadGlobalRef": global_ref(&link.lead_key()),
                }),
                changed_sessions: vec![linked, link.lead_key()],
            })
        }
        "stopLeading" => {
            let lead = ids(params, "leadProjectId", "leadSessionId")?;
            if !may_unlink {
                return Err(DomainStateError::bad_request(NOT_ALLOWED));
            }
            if let Some(caller) = &caller_session {
                if caller != &lead {
                    return Err(DomainStateError::bad_request(
                        "Only the lead itself or the user can end its links.",
                    ));
                }
            }
            let mut changed = remove_links_of_lead(db, &lead.0, &lead.1)?;
            let remote_removed = delete_remote_links_of_lead(db, &lead)?;
            clear_auto_lead_standing_role(db, &lead);
            let count = changed.len() + remote_removed.len();
            changed.push(lead);
            Ok(LeadLinksOutput {
                result: json!({ "unlinked": count }),
                changed_sessions: changed,
            })
        }
        "list" => {
            let asking = match (text(params, "leadProjectId"), text(params, "leadSessionId")) {
                (Some(project_id), Some(session_id)) => Some((project_id, session_id)),
                _ => None,
            };
            let links = match &asking {
                Some(lead) => links_in_tree(db, lead)?,
                None => all_links_in_trees(db)?,
            };
            let entry = |key: &SessionKey| json!({ "globalRef": global_ref(key), "title": session_title(repository, key) });
            // Each row's leads from the top one down to its own (#701: `agents links` shows the
            // chain), and how many links down it is.
            let mut rows = links
                .iter()
                .map(|link| {
                    let mut chain = leads_above(db, &link.key())?;
                    chain.reverse();
                    let session_row = repository
                        .get_session(&link.project_id, &link.session_id)
                        .ok()
                        .flatten();
                    let state = session_row
                        .as_ref()
                        .map(|session| {
                            if session.get("lifecycleState").and_then(Value::as_str)
                                == Some("sleeping")
                            {
                                "sleeping"
                            } else if session
                                .get("awaitingApproval")
                                .and_then(Value::as_bool)
                                == Some(true)
                            {
                                "waiting"
                            } else {
                                session
                                    .get("activity")
                                    .and_then(Value::as_str)
                                    .filter(|s| !s.is_empty())
                                    .unwrap_or("idle")
                            }
                        })
                        .unwrap_or("closed");
                    Ok(json!({
                        "globalRef": global_ref(&link.key()),
                        "title": session_title(repository, &link.key()),
                        "state": state,
                        "leadGlobalRef": global_ref(&link.lead_key()),
                        "leadTitle": session_title(repository, &link.lead_key()),
                        "leadChain": chain.iter().map(entry).collect::<Vec<_>>(),
                        "depth": chain.len(),
                        "isLead": is_lead(db, &link.project_id, &link.session_id)
                            || has_remote_links_of_lead(db, &link.project_id, &link.session_id),
                        "reportOwed": link.owed_since.is_some(),
                        "reportMarker": link.report_marker,
                        "linkedAt": link.created_at,
                    }))
                })
                .collect::<Result<Vec<_>, DomainStateError>>()?;
            let remote_links = match &asking {
                Some(lead) => {
                    let mut wanted_leads = vec![lead.clone()];
                    for link in &links {
                        wanted_leads.push(link.key());
                    }
                    list_remote_lead_links(db)
                        .into_iter()
                        .filter(|remote| wanted_leads.contains(&remote.lead_key()))
                        .collect::<Vec<_>>()
                }
                None => list_remote_lead_links(db),
            };
            for link in &remote_links {
                let mut chain = leads_above(db, &link.lead_key())?;
                chain.reverse();
                chain.push(link.lead_key());
                let computer = crate::connected_computers::find(&link.server_id)
                    .map(|c| c.name)
                    .unwrap_or_default();
                rows.push(json!({
                    "globalRef": create_global_session_ref(&link.server_id, &link.project_id, &link.session_id),
                    "serverId": link.server_id,
                    "computer": computer,
                    "remote": true,
                    "state": link.state(),
                    "title": link.title,
                    "leadGlobalRef": global_ref(&link.lead_key()),
                    "leadTitle": session_title(repository, &link.lead_key()),
                    "leadChain": chain.iter().map(entry).collect::<Vec<_>>(),
                    "depth": chain.len(),
                    "isLead": false,
                    "reportOwed": link.owed_since.is_some(),
                    "reportMarker": link.report_marker,
                    "linkedAt": link.created_at,
                }));
            }
            let mut result = json!({ "links": rows });
            // The asking session's own leads, top first, when it is linked itself.
            if let Some(lead) = &asking {
                let mut above = leads_above(db, lead)?;
                above.reverse();
                result["reportsTo"] = json!(above.iter().map(entry).collect::<Vec<_>>());
                result["leadEnabled"] = json!(is_lead_enabled(db, lead) || project_allows_leads(db, &lead.0)?);
            }
            Ok(LeadLinksOutput {
                result,
                changed_sessions: Vec::new(),
            })
        }
        other => Err(DomainStateError::bad_request(format!(
            "Unknown lead link op \"{other}\": use link, check, linkRemote, checkRemote, unlink, unlinkRemote, stopLeading or list."
        ))),
    }
}

/// The lead sent one of its linked sessions a message (`/api/sendSessionChatMessage` from the
/// lead's own session): the turn that message starts is owed a report.
pub fn note_lead_send(db: &Connection, caller: &Principal, target: &SessionKey) {
    let Some(caller) = calling_session(caller) else {
        return;
    };
    let Ok(Some(link)) = read_lead_link(db, &target.0, &target.1) else {
        return;
    };
    if link.lead_key() == caller {
        let _ = mark_lead_send(db, target);
    }
}

/// `note_lead_send` for a message route's body (its `projectId` and `sessionId`), from the route
/// that takes a message without typing it now: `agents send --queue` (`/api/queueSessionChatPrompt`).
///
/// CDXC:LeadLinks 2026-11-20 FIX:
/// Opus re-review of #678: a `--with-next` note never starts a turn of its own; it rides in the
/// next message someone else sends, usually the user's, so marking that turn owed either sent the
/// lead the user's turn or left a turn owed that never came. Only a plain send and `--queue` owe a
/// turn now; `agents guide leads` says so.
///
/// CDXC:LeadLinks 2026-11-20 FIX:
/// Opus review of #678, finding 4: only a plain send marked the lead's turn owed, so a lead that
/// queued work for a busy linked session never got its report. The turn is owed from the moment
/// the queued or held message is submitted; `lead_turn_reply` then reports the reply that follows
/// it once it is typed.
pub fn note_lead_send_body(paths: &crate::paths::GxserverPaths, caller: &Principal, body: &Value) {
    let read = |field: &str| {
        body.pointer(&format!("/params/{field}"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    let (Some(project_id), Some(session_id)) = (read("projectId"), read("sessionId")) else {
        return;
    };
    if calling_session(caller).is_none() {
        return;
    }
    if let Ok(db) = crate::storage::open_gxserver_database(paths) {
        note_lead_send(&db, caller, &(project_id, session_id));
    }
}

fn session_key(object: &Map<String, Value>) -> SessionKey {
    let text = |key: &str| {
        object
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    (text("projectId"), text("sessionId"))
}

/// Present-only keys, like the coordinator fields: `leadProjectId` / `leadSessionId` on a linked
/// session (clients nest it under its lead), and `isLead` with `leadLinkCount` on a lead.
fn insert_projection(session: &mut Value, links: &[LeadLink]) {
    let Some(object) = session.as_object_mut() else {
        return;
    };
    let key = session_key(object);
    if let Some(link) = links.iter().find(|link| link.key() == key) {
        object.insert("leadProjectId".to_string(), json!(link.lead_project_id));
        object.insert("leadSessionId".to_string(), json!(link.lead_session_id));
    }
    let count = links.iter().filter(|link| link.lead_key() == key).count();
    if count > 0 {
        object.insert("isLead".to_string(), json!(true));
        object.insert("leadLinkCount".to_string(), json!(count));
    }
}

/// O(L)-indexed local + remote lead link lookup for presentation snapshots.
pub(crate) struct LeadLinksSnapshotData {
    by_linked: std::collections::HashMap<SessionKey, SessionKey>,
    local_count_by_lead: std::collections::HashMap<SessionKey, usize>,
    remote_by_lead: std::collections::HashMap<SessionKey, Vec<Value>>,
}

impl LeadLinksSnapshotData {
    pub(crate) fn load(db: &Connection) -> Self {
        let local_links = list_lead_links(db).unwrap_or_default();
        let mut by_linked = std::collections::HashMap::with_capacity(local_links.len());
        let mut local_count_by_lead: std::collections::HashMap<SessionKey, usize> =
            std::collections::HashMap::new();
        for link in local_links {
            let lead_key = link.lead_key();
            *local_count_by_lead.entry(lead_key.clone()).or_insert(0) += 1;
            by_linked.entry(link.key()).or_insert(lead_key);
        }
        let remote_links = list_remote_lead_links(db);
        let mut remote_by_lead: std::collections::HashMap<SessionKey, Vec<Value>> =
            std::collections::HashMap::new();
        for link in &remote_links {
            remote_by_lead
                .entry(link.lead_key())
                .or_default()
                .push(json!({
                    "serverId": link.server_id,
                    "projectId": link.project_id,
                    "sessionId": link.session_id,
                    "threadState": link.state(),
                }));
        }
        Self {
            by_linked,
            local_count_by_lead,
            remote_by_lead,
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.by_linked.is_empty()
            && self.local_count_by_lead.is_empty()
            && self.remote_by_lead.is_empty()
    }

    pub(crate) fn involved_keys(&self) -> std::collections::HashSet<SessionKey> {
        let mut keys: std::collections::HashSet<SessionKey> =
            self.by_linked.keys().cloned().collect();
        keys.extend(self.local_count_by_lead.keys().cloned());
        keys.extend(self.remote_by_lead.keys().cloned());
        keys
    }

    pub(crate) fn apply_to_session(&self, session: &mut Value) {
        if self.is_empty() {
            return;
        }
        let Some(object) = session.as_object_mut() else {
            return;
        };
        let key = session_key(object);
        if let Some(lead) = self.by_linked.get(&key) {
            object.insert("leadProjectId".to_string(), json!(lead.0));
            object.insert("leadSessionId".to_string(), json!(lead.1));
        }
        let local_count = self.local_count_by_lead.get(&key).copied().unwrap_or(0);
        if local_count > 0 {
            object.insert("isLead".to_string(), json!(true));
            object.insert("leadLinkCount".to_string(), json!(local_count));
        }
        if let Some(remote_rows) = self.remote_by_lead.get(&key) {
            let total = (local_count as u64) + (remote_rows.len() as u64);
            object.insert("isLead".to_string(), Value::Bool(true));
            object.insert("leadLinkCount".to_string(), json!(total));
            object.insert(
                "leadRemoteLinks".to_string(),
                Value::Array(remote_rows.clone()),
            );
        }
    }
}

/// Adds the lead link fields to every session of a presentation snapshot.
pub fn insert_lead_presentation_payload(snapshot: &mut Value, db: &Connection) {
    let data = LeadLinksSnapshotData::load(db);
    if data.is_empty() {
        return;
    }
    let Some(sessions) = snapshot.get_mut("sessions").and_then(Value::as_array_mut) else {
        return;
    };
    for session in sessions.iter_mut() {
        data.apply_to_session(session);
    }
}

/// The same fields on one presentation session (a delta).
pub fn insert_lead_session_projection(session: &mut Value, db: &Connection) {
    if let Ok(links) = list_lead_links(db) {
        if !links.is_empty() {
            insert_projection(session, &links);
        }
    }
    insert_remote_lead_presentation_payload(db, std::slice::from_mut(session));
}

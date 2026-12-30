//! Dismiss all on the Inbox's Pings header: every ping's own Dismiss, with one Undo.
//!
//! The pings leave at once and nothing is sent. Undo forgets the press, so everything is as it was:
//! the order, the tags, half-written answers and who waits. When the time is over each ping still
//! there runs its own Dismiss, the same call one press on it sends today, so the agents hear of it
//! as they do then: quietly, all in one note with their next message
//! (server/src/session_chat_dismissed.rs). One answered, snoozed or asked again meanwhile, here or
//! on another device, is left alone.
//!
//! CDXC:Coordinators 2026-12-25 DECISION:
//! User: "add dismiss all for pings (with undo)". It sits in the Pings header's ⋯ under Mark all as
//! read, where their 2026-12-12 rule puts what is rare on pings (`inbox_pings`), and does to each
//! ping what its own Dismiss does. A card that asks for a permission or a secret is never answered
//! by it: it stays, and the Undo notice says how many stayed and why.
//!
//! CDXC:Coordinators 2026-12-25 WHY:
//! The wait is kept only here, with no copy at gxserver as Catch up's answers have (`held.rs`): if
//! Ghostex closes inside it, nothing was dismissed and every ping is still there. A copy would
//! dismiss them with nobody left to press Undo, and a line of work's question that was dismissed
//! can't be brought back from Recent.
//! SEE-ALSO: apps/desktop/src/app/gx_store/inbox/dismiss_all.rs and the phone's
//! src/inbox/dismissAll.ts, the same press in the Inbox of every project.

use serde_json::{json, Value};

use crate::action::UserAction;
use crate::effect::Effect;
use crate::state::{ChatContext, ChatState};

const TIMER: &str = "extras.inboxDismissAll";

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// The press waiting out its Undo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DismissAll {
    /// Which press this is, so a renderer shows one notice per press.
    pub id: u64,
    pub label: String,
    pub stayed: String,
    pub expires_at_ms: i64,
    pings: Vec<HeldPing>,
}

/// One ping as it was when it was dismissed: the same key asking something else is a new ping.
#[derive(Clone, Debug, PartialEq, Eq)]
struct HeldPing {
    key: String,
    title: String,
    /// When it was asked; `None` when its row does not say.
    since: Option<i64>,
}

impl HeldPing {
    fn of(row: &Value) -> Self {
        Self {
            key: text(row, "key").to_string(),
            title: text(row, "title").to_string(),
            since: row["since"].as_i64(),
        }
    }

    fn is(&self, row: &Value, since: Option<i64>) -> bool {
        self.key == text(row, "key")
            && self.title == text(row, "title")
            && match (self.since, since) {
                (Some(held), Some(now)) => held == now,
                _ => true,
            }
    }
}

/// A row and the copies grouped under it.
fn each(rows: &[Value]) -> impl Iterator<Item = &Value> {
    rows.iter().flat_map(|row| {
        std::iter::once(row).chain(row["duplicates"].as_array().into_iter().flatten())
    })
}

/// Why a ping stays, by what it asks for; `None` for one that is dismissed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stays {
    Permission,
    Secret,
    /// It has no Dismiss of its own: a thread that waits, a blocked line of work.
    Other,
}

/// `row` is a row of the dock or an item of the Inbox of every project (`inbox_catch_up/items.rs`).
pub fn stays(row: &Value) -> Option<Stays> {
    let waits_for = match text(row, "kind") {
        "threadWait" => text(row, "waitKind"),
        kind => kind,
    };
    match waits_for {
        "approval" | "permission" | "trust" | super::owner_asks::KIND => Some(Stays::Permission),
        "secret" => Some(Stays::Secret),
        _ if row["card"].is_object() => Some(Stays::Permission),
        _ if row["dismiss"].is_object() => None,
        _ => Some(Stays::Other),
    }
}

/// What a press does, for its notice.
#[derive(Clone, Copy, Debug, Default)]
pub struct PressCount {
    dismissed: usize,
    permissions: usize,
    secrets: usize,
    others: usize,
}

impl PressCount {
    pub fn add(&mut self, row: &Value) {
        *match stays(row) {
            None => &mut self.dismissed,
            Some(Stays::Permission) => &mut self.permissions,
            Some(Stays::Secret) => &mut self.secrets,
            Some(Stays::Other) => &mut self.others,
        } += 1;
    }

    /// "5 pings dismissed".
    pub fn label(&self) -> String {
        match self.dismissed {
            1 => "1 ping dismissed".to_string(),
            n => format!("{n} pings dismissed"),
        }
    }

    /// What stayed and why: "1 permission and 1 secret still wait for your answer." Empty when
    /// nothing did.
    pub fn stayed(&self) -> String {
        let count = |n: usize, one: &str| {
            (n > 0).then(|| format!("{n} {one}{}", if n == 1 { "" } else { "s" }))
        };
        let wait: Vec<String> = [
            count(self.permissions, "permission"),
            count(self.secrets, "secret"),
        ]
        .into_iter()
        .flatten()
        .collect();
        let mut lines = Vec::new();
        if !wait.is_empty() {
            let one = self.permissions + self.secrets == 1;
            let verb = if one { "waits" } else { "wait" };
            lines.push(format!(
                "{} still {verb} for your answer.",
                wait.join(" and ")
            ));
        }
        if self.others > 0 {
            lines.push(format!("{} can't be dismissed.", self.others));
        }
        lines.join(" ")
    }
}

/// The header's row, `{label, hint, command}`: `null` when no ping has a Dismiss.
pub(super) fn action(rows: &[Value]) -> Value {
    if each(rows).any(|row| row["settled"] != true && stays(row).is_none()) {
        json!({
            "label": "Dismiss all",
            "hint": super::inbox_hints::PINGS_DISMISS,
            "command": { "type": "inboxPings", "op": "dismissAll" },
        })
    } else {
        Value::Null
    }
}

/// Whether the ping `row`, asked `at`, was just dismissed with the others.
pub(super) fn holds(state: &ChatState, row: &Value, at: i64) -> bool {
    (state.extras.panels.inbox_dismiss_all.as_ref())
        .is_some_and(|press| press.pings.iter().any(|ping| ping.is(row, Some(at))))
}

/// The keys of the pings waiting, for the lists that name them their own way.
pub(super) fn held_keys(state: &ChatState) -> impl Iterator<Item = &str> {
    (state.extras.panels.inbox_dismiss_all.iter())
        .flat_map(|press| press.pings.iter().map(|ping| ping.key.as_str()))
}

/// The press while it can be undone, as the dock's `undoToast`, with when it ends.
pub(super) fn undo_toast(state: &ChatState, now_ms: i64) -> Option<(i64, Value)> {
    let press = (state.extras.panels.inbox_dismiss_all.as_ref())
        .filter(|press| press.expires_at_ms > now_ms)?;
    Some((
        press.expires_at_ms,
        json!({
            "id": press.id,
            "label": press.label,
            "detail": press.stayed,
            "undoLabel": "Undo",
            "remainingMs": press.expires_at_ms - now_ms,
            "endsOnTime": true,
            "command": { "type": "inboxPings", "op": "undoDismissAll", "id": press.id },
        }),
    ))
}

/// Puts every ping that has a Dismiss behind one Undo. A press while another still waits joins it:
/// one Undo brings back both.
pub(super) fn press(state: &mut ChatState, context: &ChatContext, id: u64) -> Vec<Effect> {
    let dock = super::work_cards::dock(state, context);
    let rows = dock["rows"].as_array().map_or(&[][..], Vec::as_slice);
    let open: Vec<&Value> = each(rows).filter(|row| row["settled"] != true).collect();
    let mut pings: Vec<HeldPing> = (open.iter())
        .filter(|row| stays(row).is_none())
        .map(|row| HeldPing::of(row))
        .collect();
    if pings.is_empty() {
        return Vec::new();
    }
    let mut count = PressCount::default();
    open.iter().for_each(|row| count.add(row));
    if let Some(before) = state.extras.panels.inbox_dismiss_all.take() {
        count.dismissed += before.pings.len();
        pings.extend(before.pings);
    }
    state.extras.panels.inbox_dismiss_all = Some(DismissAll {
        id,
        label: count.label(),
        stayed: count.stayed(),
        expires_at_ms: context.now_millis() + super::actions::quiet_undo_ms(context),
        pings,
    });
    state.core.timers.arm(
        TIMER,
        context.now_ms,
        super::actions::quiet_undo_ms(context) as f64,
    );
    state.core.request_publish();
    Vec::new()
}

/// Undo on the press `id`: nothing had been sent, so forgetting it brings everything back.
pub(super) fn undo(state: &mut ChatState, id: Option<u64>) {
    let press = &mut state.extras.panels.inbox_dismiss_all;
    if press.as_ref().map(|press| press.id) != id {
        return;
    }
    *press = None;
    state.core.timers.cancel(TIMER);
    state.core.request_publish();
}

/// The time to undo is over: each ping that is still there runs its own Dismiss.
pub(super) fn tick(state: &mut ChatState, context: &ChatContext) -> Vec<Effect> {
    if !state.core.timer_fired(TIMER) {
        return Vec::new();
    }
    let Some(press) = state.extras.panels.inbox_dismiss_all.take() else {
        return Vec::new();
    };
    state.core.request_publish();
    let dock = super::work_cards::dock(state, context);
    let rows = dock["rows"].as_array().map_or(&[][..], Vec::as_slice);
    let commands: Vec<(String, Value)> = each(rows)
        .filter(|row| stays(row).is_none())
        .filter(|row| (press.pings.iter()).any(|ping| ping.is(row, row["since"].as_i64())))
        .map(|row| (text(row, "key").to_string(), row["dismiss"].clone()))
        .collect();
    commands
        .into_iter()
        .filter_map(|(key, command)| {
            Some((key, serde_json::from_value::<UserAction>(command).ok()?))
        })
        .flat_map(|(key, command)| {
            let mut sent = super::inbox_catch_up::held::run_now(state, &command, context);
            for effect in &mut sent {
                // An answer from another device that waits out its own Undo wins (gxserver
                // `held_answers.rs`).
                if let Effect::SendRpc { params, .. } = effect {
                    params["unlessAnswered"] = json!(key);
                }
            }
            sent
        })
        .collect()
}

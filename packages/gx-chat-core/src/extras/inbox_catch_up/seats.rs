//! The bar under every card: five seats, the same ones in the same order on all of them, so the
//! button that goes on stands where it stood on the card before.
//!
//! CDXC:Coordinators 2026-12-26 DECISION:
//! User: "seen button here moves around so i can't just tap in the same spot always", and of six ways picked "Five fixed seats": Later, Snooze, Reply, Open or Dismiss, and last Seen or Next, each in a place of its own. A press in the last seat never approves or answers: on a question, a page to review, a suggestion or an approval it leaves the item waiting (Skip), and Approve (Seen since 2026-12-30, on what is only to look at) stands with the numbered answers above the bar. The same goes for → (Seen).
//!
//! CDXC:Inbox 2026-12-31 DECISION:
//! User, of a question's bar with Later in grey: "I don't understand why we have "Next," "Later," and "Dismiss." They are all similar, so people will be confused ... and it's like not allowing me to click it." Later and Next did the same thing. Skip is the one word for leaving an item in the Inbox, Snooze brings it back at a time, and Dismiss drops it. A seat the card has nothing for is empty, never a grey button; Next is only for an item that is gone from the Inbox.
//! SEE-ALSO: apps/desktop native_chat/inbox_catch_up/seats.rs (their sizes) and native_inbox/run/bar.rs (the full Inbox's), the phone's src/chat/native/cards/InboxCatchUp.tsx and src/screens/inbox/RunFoot.tsx.

use serde_json::{json, Value};

use super::text;

/// `{later, snooze, reply, fourth, next}`. One that is `null` stays empty. `more` is a Dismiss that found its seat taken by a link.
pub(super) fn of(value: &Value) -> Value {
    let looking = value["looking"] == true;
    match text(value, "phase") {
        "status" => status(&value["card"], looking),
        "ask" => ask(&value["ask"], looking, value["solo"] == true),
        "pause" => {
            let pause = &value["pause"];
            let stop = seat(
                "Stop",
                text(&pause["stop"], "hint"),
                &pause["stop"]["command"],
            );
            let go = &pause["go"];
            json!({
                "fourth": stop,
                "next": main(seat("To the top", text(go, "hint"), &go["command"])),
            })
        }
        _ => json!({
            "next": main(seat("Done", "Close Catch up", &value["end"]["back"]["command"])),
        }),
    }
}

fn seat(label: &str, hint: &str, command: &Value) -> Value {
    json!({ "label": label, "hint": hint, "command": command })
}

/// What a tapped-through card is for, against a Next that leaves it waiting.
fn main(mut seat: Value) -> Value {
    seat["main"] = json!(true);
    seat
}

/// Leaves the item where it is.
fn skip(command: &Value) -> Value {
    seat("Skip", "Go on. It stays in your Inbox", command)
}

fn back(command: &Value) -> Value {
    seat("Back", "Go back to where you were", command)
}

fn next(command: &Value, waits: bool) -> Value {
    if waits {
        skip(command)
    } else {
        seat("Next", "Go on to the next one", command)
    }
}

fn status(card: &Value, looking: bool) -> Value {
    let label = text(card, "readLabel");
    let (later, next) = if looking {
        looked_at(
            &card["later"],
            (label != "Back").then(|| seat(label, text(card, "readHint"), &card["read"])),
        )
    } else if label == "Next" {
        (Value::Null, next(&card["read"], card["gone"].is_null()))
    } else {
        (
            skip(&card["later"]),
            main(seat(label, "Mark it seen and go on", &card["read"])),
        )
    };
    let row = json!({ "reply": card["reply"], "replied": card["row"]["replied"] });
    json!({
        "later": later,
        "snooze": snooze(&card["snooze"]),
        "reply": reply(&row),
        "fourth": link(&card["row"]),
        "next": next,
    })
}

fn ask(ask: &Value, looking: bool, alone: bool) -> Value {
    let on = &ask["later"]["command"];
    let dismiss = &ask["dismiss"];
    let dismiss_label = text(dismiss, "label");
    // A page that asks nothing: Seen is all there is to do with it.
    let only_seen = dismiss_label == "Seen";
    let (later, next) = if alone {
        (Value::Null, Value::Null)
    } else if looking {
        let restore = &ask["restore"];
        looked_at(
            on,
            restore.is_object().then(|| {
                seat(
                    text(restore, "label"),
                    text(restore, "hint"),
                    &restore["command"],
                )
            }),
        )
    } else if only_seen {
        (
            skip(on),
            main(seat("Seen", "Mark it seen and go on", &dismiss["command"])),
        )
    } else {
        (Value::Null, next(on, ask["gone"].is_null()))
    };
    let link = link(&ask["row"]);
    let dismiss = (dismiss.is_object() && (alone || !only_seen)).then(|| {
        let hint = if only_seen {
            "Mark it seen"
        } else {
            "Drop it unanswered. Undo from Recent"
        };
        seat(dismiss_label, hint, &dismiss["command"])
    });
    let (fourth, more) = match (link, dismiss) {
        (Some(link), more) => (Some(link), more),
        (None, dismiss) => (dismiss, None),
    };
    json!({
        "later": later,
        "snooze": snooze(&ask["snooze"]),
        "reply": reply(&ask["row"]),
        "fourth": fourth,
        "next": next,
        "more": more,
    })
}

/// A done item opened again: what puts it back, if anything does, and the way back.
fn looked_at(leave: &Value, restore: Option<Value>) -> (Value, Value) {
    match restore {
        Some(restore) => (back(leave), main(restore)),
        None => (Value::Null, main(back(leave))),
    }
}

fn snooze(lengths: &Value) -> Value {
    if !lengths.is_array() {
        return Value::Null;
    }
    json!({ "label": "Snooze", "hint": "Hide it, then bring it back later", "lengths": lengths })
}

fn reply(row: &Value) -> Value {
    let replied = text(row, "replied");
    if replied.is_empty() && !row["reply"].is_object() {
        return Value::Null;
    }
    // A suggestion's says Add to Chat.
    let own = Some(text(&row["reply"], "label")).filter(|label| !label.is_empty());
    json!({
        "label": if replied.is_empty() { own.unwrap_or("Reply") } else { "Replied" },
        "reply": row["reply"],
        "replied": replied,
    })
}

/// A row's link, said in full by the seat's hint: its own words ("Open pull request") are of any
/// length.
fn link(row: &Value) -> Option<Value> {
    let action = &row["statusAction"];
    let label = text(action, "label");
    (row["suggestion"].is_null() && !label.is_empty() && action["command"].is_object()).then(|| {
        let mut open = seat("Open", label, &action["command"]);
        open["link"] = json!(true);
        open
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(value: &Value) -> [Value; 5] {
        let seats = of(value);
        ["later", "snooze", "reply", "fourth", "next"].map(|name| seats[name]["label"].clone())
    }

    /// Nothing on the bar says the same as another seat, and none of them is a grey button.
    #[test]
    fn a_question_has_one_way_on_and_no_dead_seat() {
        let command = json!({ "type": "inboxCatchUp" });
        let ask = json!({
            "phase": "ask",
            "ask": {
                "later": { "command": command },
                "dismiss": { "label": "Dismiss", "command": command },
                "snooze": [],
                "row": { "reply": { "key": "a" } },
            },
        });
        assert_eq!(
            labels(&ask),
            [
                json!(null),
                json!("Snooze"),
                json!("Reply"),
                json!("Dismiss"),
                json!("Skip")
            ]
        );
        let mut gone = ask.clone();
        gone["ask"]["gone"] = json!("Answered somewhere else");
        gone["ask"]["snooze"] = Value::Null;
        gone["ask"]["dismiss"] = Value::Null;
        gone["ask"]["row"] = json!({});
        assert_eq!(
            labels(&gone),
            [
                json!(null),
                json!(null),
                json!(null),
                json!(null),
                json!("Next")
            ]
        );
    }

    #[test]
    fn finished_work_can_be_skipped_or_seen() {
        let command = json!({ "type": "inboxCatchUp" });
        let card = json!({
            "phase": "status",
            "card": { "readLabel": "Seen", "read": command, "later": command, "snooze": [], "row": {} },
        });
        assert_eq!(
            labels(&card),
            [
                json!("Skip"),
                json!("Snooze"),
                json!(null),
                json!(null),
                json!("Seen")
            ]
        );
    }
}

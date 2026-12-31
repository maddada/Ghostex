//! The bar under every card: four seats, the same ones in the same order on all of them, so the
//! button that goes on stands where it stood on the card before.
//!
//! CDXC:Coordinators 2026-12-26 DECISION:
//! User: "seen button here moves around so i can't just tap in the same spot always", and of six ways picked "Five fixed seats": Later, Snooze, Reply, Open or Dismiss, and last Seen or Next, each in a place of its own. A press in the last seat never approves or answers: on a question, a page to review, a suggestion or an approval it leaves the item waiting (Skip), and Approve (Seen since 2026-12-30, on what is only to look at) stands with the numbered answers above the bar. The same goes for → (Seen).
//!
//! CDXC:Inbox 2026-12-31 DECISION:
//! User, of a question's bar with Later in grey: "I don't understand why we have "Next," "Later," and "Dismiss." They are all similar, so people will be confused ... and it's like not allowing me to click it." Later and Next did the same thing. Of three designs they picked "Fewer buttons" (Q4061): "I like the one with the four buttons: seen, open, replies, snooze", and "Let's please call "discard" instead of "dismiss" because that way they understand we are discarding the item, so we get rid of it. That's the name everywhere". So: Snooze, Reply, Open or Discard, and last Seen or an arrow that goes on and leaves the item in the Inbox. Finished work is left there from Snooze's list (Skip for now) or with ←. A seat the card has nothing for is empty, never a grey button.
//! SEE-ALSO: apps/desktop native_chat/inbox_catch_up/seats.rs (their sizes) and native_inbox/run/bar.rs (the full Inbox's), the phone's src/chat/native/cards/InboxCatchUp.tsx and src/screens/inbox/RunFoot.tsx.

use serde_json::{json, Value};

use super::text;

/// `{later, snooze, reply, fourth, next}`. One that is `null` stays empty. `later` and `snooze` share the
/// first seat: a card has one of them. `more` is a Dismiss that found its seat taken by a link.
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
                "next": main(seat(text(go, "short"), text(go, "hint"), &go["command"])),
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

const STAYS: &str = "Go on. It stays in your Inbox";

/// The arrow of the last seat; its word is for a screen reader.
fn arrow(label: &str, hint: &str, command: &Value) -> Value {
    let mut seat = seat(label, hint, command);
    seat["icon"] = json!("arrow-right");
    seat
}

/// The first seat of what is only there to be seen: Snooze, whose list also leaves it for now.
fn first(lengths: &Value, skip: &Value) -> (Value, Value) {
    let Some(lengths) = lengths.as_array().filter(|lengths| !lengths.is_empty()) else {
        return (seat("Skip", STAYS, skip), Value::Null);
    };
    let mut lengths = lengths.clone();
    lengths.push(json!({ "separator": true }));
    lengths.push(json!({ "label": "Skip for now", "hint": STAYS, "skip": true, "command": skip }));
    (Value::Null, snooze(&json!(lengths)))
}

fn back(command: &Value) -> Value {
    seat("Back", "Go back to where you were", command)
}

fn next(command: &Value, waits: bool) -> Value {
    if waits {
        arrow("Skip", STAYS, command)
    } else {
        arrow("Next", "Go on to the next one", command)
    }
}

fn status(card: &Value, looking: bool) -> Value {
    let label = text(card, "readLabel");
    let (later, snooze, next) = if looking {
        looked_at(
            &card["later"],
            (label != "Back").then(|| seat(label, text(card, "readHint"), &card["read"])),
        )
    } else if label == "Next" {
        let next = next(&card["read"], card["gone"].is_null());
        (Value::Null, snooze(&card["snooze"]), next)
    } else {
        let (later, snooze) = first(&card["snooze"], &card["later"]);
        let seen = main(seat(label, "Mark it seen and go on", &card["read"]));
        (later, snooze, seen)
    };
    let row = json!({ "reply": card["reply"], "replied": card["row"]["replied"] });
    json!({
        "later": later,
        "snooze": snooze,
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
    let (later, snooze, next) = if alone {
        (Value::Null, snooze(&ask["snooze"]), Value::Null)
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
        let (later, snooze) = first(&ask["snooze"], on);
        let seen = main(seat("Seen", "Mark it seen and go on", &dismiss["command"]));
        (later, snooze, seen)
    } else {
        let next = next(on, ask["gone"].is_null());
        (Value::Null, snooze(&ask["snooze"]), next)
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
        "snooze": snooze,
        "reply": reply(&ask["row"]),
        "fourth": fourth,
        "next": next,
        "more": more,
    })
}

/// A done item opened again: what puts it back, if anything does, and the way back.
fn looked_at(leave: &Value, restore: Option<Value>) -> (Value, Value, Value) {
    match restore {
        Some(restore) => (back(leave), Value::Null, main(restore)),
        None => (Value::Null, Value::Null, main(back(leave))),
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

    fn lengths() -> Value {
        json!([{ "label": "1 hour", "command": { "type": "snoozeQuestion" } }])
    }

    /// One way on, and no seat that does nothing.
    #[test]
    fn a_question_has_one_way_on_and_no_dead_seat() {
        let command = json!({ "type": "inboxCatchUp" });
        let ask = json!({
            "phase": "ask",
            "ask": {
                "later": { "command": command },
                "dismiss": { "label": "Discard", "command": command },
                "snooze": lengths(),
                "row": { "reply": { "key": "a" } },
            },
        });
        let seats = of(&ask);
        assert_eq!(
            labels(&ask),
            [
                json!(null),
                json!("Snooze"),
                json!("Reply"),
                json!("Discard"),
                json!("Skip")
            ]
        );
        assert_eq!(seats["next"]["icon"], "arrow-right");
        assert_eq!(seats["snooze"]["lengths"], lengths());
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

    /// Finished work can be left in the Inbox too, from Snooze's list.
    #[test]
    fn finished_work_is_seen_or_skipped_from_snooze() {
        let read = json!({ "type": "inboxCatchUp", "op": "read" });
        let later = json!({ "type": "inboxCatchUp", "op": "later" });
        let mut card = json!({
            "phase": "status",
            "card": { "readLabel": "Seen", "read": read, "later": later, "snooze": lengths(), "row": {} },
        });
        assert_eq!(
            labels(&card),
            [
                json!(null),
                json!("Snooze"),
                json!(null),
                json!(null),
                json!("Seen")
            ]
        );
        let last = of(&card)["snooze"]["lengths"]
            .as_array()
            .unwrap()
            .last()
            .cloned()
            .unwrap();
        assert_eq!(last["label"], "Skip for now");
        assert_eq!(last["command"], later);
        // Nothing to snooze it with: Skip has the seat itself.
        card["card"]["snooze"] = Value::Null;
        assert_eq!(
            labels(&card),
            [
                json!("Skip"),
                json!(null),
                json!(null),
                json!(null),
                json!("Seen")
            ]
        );
    }
}

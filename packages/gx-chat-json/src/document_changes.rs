//! What of the document changed since the frame the host has, instead of the whole document.
//!
//! CDXC:SessionChat 2026-12-31 WHY:
//! User, of the phone: "the phone app is really laggy", worst in the long chats of coordinators. A frame carried the
//! whole document whenever anything in it moved. A coordinator's holds its Inbox and board: 2.4 MB with 1,200 work
//! items, sent for every step of a working agent. Each one crossed the phone's main thread as text and was read on the
//! thread that answers touches. Lists are compared by their rows, since in a long one the age of some row changes nearly
//! all the time: with whole fields that alone sent the board again and again.
//!
//! A change is one of three objects, and the phone applies them in `apps/mobile/app/src/chat/rust/documentChanges.ts`:
//! `{"to": value}` in place of the value; `{"keys": {key: change}, "gone": [key]}` in an object; `{"list": [part]}` for a
//! list, whose parts in order are `[from, count]` (rows it had), `[at, change]` with an object (a row it had, changed)
//! and `[value]` (a new row).

use std::collections::{BTreeMap, HashMap};

use serde_json::value::RawValue;

/// The document a host was last sent.
pub(crate) struct SentDocument {
    /// The revision of the frame that brought it, or a change of it.
    pub(crate) revision: u64,
    /// The last revision that had no other document.
    pub(crate) looked: u64,
    pub(crate) json: String,
}

impl SentDocument {
    /// The change that turns this document into `next`, with the `base` it starts from.
    pub(crate) fn patch_to(&self, next: &str) -> String {
        format!(
            "{{\"base\":{},{}",
            self.revision,
            &change(&self.json, next)[1..]
        )
    }
}

fn change(was: &str, is: &str) -> String {
    let inside = match (was.as_bytes().first(), is.as_bytes().first()) {
        (Some(b'{'), Some(b'{')) => fields_change(was, is),
        (Some(b'['), Some(b'[')) => list_change(was, is),
        _ => None,
    };
    match inside {
        Some(inside) if inside.len() < is.len() => inside,
        _ => format!("{{\"to\":{is}}}"),
    }
}

type Fields<'a> = BTreeMap<String, &'a RawValue>;

fn fields_change(was: &str, is: &str) -> Option<String> {
    let was: Fields = serde_json::from_str(was).ok()?;
    let is: Fields = serde_json::from_str(is).ok()?;
    let keys: Vec<String> = is
        .iter()
        .filter_map(|(key, value)| {
            let change = match was.get(key) {
                Some(before) if before.get() == value.get() => return None,
                Some(before) => change(before.get(), value.get()),
                None => format!("{{\"to\":{}}}", value.get()),
            };
            Some(format!("{}:{change}", quoted(key)))
        })
        .collect();
    let gone: Vec<String> = was
        .keys()
        .filter(|key| !is.contains_key(*key))
        .map(|key| quoted(key))
        .collect();
    Some(format!(
        "{{\"keys\":{{{}}},\"gone\":[{}]}}",
        keys.join(","),
        gone.join(",")
    ))
}

fn list_change(was: &str, is: &str) -> Option<String> {
    let was: Vec<&RawValue> = serde_json::from_str(was).ok()?;
    let is: Vec<&RawValue> = serde_json::from_str(is).ok()?;
    let had: HashMap<&str, usize> = was
        .iter()
        .enumerate()
        .map(|(at, row)| (row.get(), at))
        .collect();
    // Only read when some row is not there as it was.
    let mut named: Option<HashMap<String, usize>> = None;
    let mut parts = Vec::new();
    let mut run: Option<(usize, usize)> = None;
    for (index, row) in is.iter().enumerate() {
        // A row equal to several: the one that goes on with the run.
        let next = run.map(|(from, count)| from + count);
        let same = next
            .filter(|&at| was.get(at).is_some_and(|before| before.get() == row.get()))
            .or_else(|| had.get(row.get()).copied());
        if let Some(at) = same {
            match &mut run {
                Some((from, count)) if *from + *count == at => *count += 1,
                _ => {
                    parts.extend(run.take().map(kept));
                    run = Some((at, 1));
                }
            }
            continue;
        }
        parts.extend(run.take().map(kept));
        let before = match name_of(row.get()) {
            Some(name) => named
                .get_or_insert_with(|| {
                    was.iter()
                        .enumerate()
                        .filter_map(|(at, row)| Some((name_of(row.get())?, at)))
                        .collect()
                })
                .get(&name)
                .copied(),
            None => (was.len() == is.len() && row.get().starts_with('{')).then_some(index),
        };
        parts.push(match before {
            Some(at) => format!("[{at},{}]", change(was[at].get(), row.get())),
            None => format!("[{}]", row.get()),
        });
    }
    parts.extend(run.take().map(kept));
    Some(format!("{{\"list\":[{}]}}", parts.join(",")))
}

fn kept((from, count): (usize, usize)) -> String {
    format!("[{from},{count}]")
}

/// What a row of a list goes by while its other fields change.
fn name_of(row: &str) -> Option<String> {
    #[derive(serde::Deserialize)]
    struct Named<'a> {
        #[serde(borrow)]
        key: Option<&'a RawValue>,
        #[serde(borrow)]
        id: Option<&'a RawValue>,
    }
    if !row.starts_with('{') {
        return None;
    }
    let named: Named = serde_json::from_str(row).ok()?;
    Some(named.key.or(named.id)?.get().to_string())
}

fn quoted(key: &str) -> String {
    serde_json::Value::from(key).to_string()
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};

    use super::*;
    use crate::JsonChatCore;

    /// What the phone does with a change.
    fn apply(was: Option<&Value>, change: &Value) -> Value {
        if let Some(value) = change.get("to") {
            return value.clone();
        }
        if let Some(parts) = change.get("list") {
            let was = was.unwrap().as_array().unwrap();
            let mut list = Vec::new();
            for part in parts.as_array().unwrap() {
                let at = part[0].as_u64().unwrap_or_default() as usize;
                match part.get(1) {
                    None => list.push(part[0].clone()),
                    Some(Value::Object(_)) => list.push(apply(was.get(at), &part[1])),
                    Some(count) => {
                        list.extend_from_slice(&was[at..at + count.as_u64().unwrap() as usize]);
                    }
                }
            }
            return Value::Array(list);
        }
        let mut next = was.unwrap().clone();
        let fields = next.as_object_mut().unwrap();
        for (key, change) in change["keys"].as_object().unwrap() {
            let value = apply(fields.get(key), change);
            fields.insert(key.clone(), value);
        }
        for key in change["gone"].as_array().unwrap() {
            fields.remove(key.as_str().unwrap());
        }
        next
    }

    fn turned(was: &Value, is: &Value) -> String {
        let change = change(&was.to_string(), &is.to_string());
        let applied = apply(Some(was), &serde_json::from_str(&change).unwrap());
        assert_eq!(&applied, is, "{change}");
        change
    }

    #[test]
    fn fields_of_any_depth_turn_into_the_next() {
        let same = "é\"\\ stays, and is far too long to be sent again for nothing at all";
        let was = json!({
            "status": "ready", "leaves": 1, "kind": {"a": 1}, "empty": null, "same": same,
            "dock": {"old": 1, "same": same, "statuses": {"rows": [1, 2], "deep": {"x": 1, "same": same}}},
        });
        let is = json!({
            "status": "working", "kind": [1], "empty": {"now": 1}, "new\"key": {"a": null}, "same": same,
            "dock": {"same": same, "statuses": {"rows": [1, 3], "deep": {"x": 2, "same": same}}},
        });
        assert!(!turned(&was, &is).contains("stays"));
        assert_eq!(turned(&is, &is), r#"{"keys":{},"gone":[]}"#);
    }

    #[test]
    fn a_list_sends_only_the_rows_that_changed() {
        let row = |id: usize, age: &str| json!({"key": format!("W{id}"), "title": "A title long enough to matter", "age": age});
        let was: Vec<Value> = (0..40).map(|id| row(id, "8m")).collect();
        let mut is = was.clone();
        is[7] = row(7, "9m");
        let aged = turned(&json!({"rows": was}), &json!({"rows": is}));
        assert!(aged.len() < 100 && !aged.contains("title"), "{aged}");
        // Rows that came, left, moved and changed at once.
        is.remove(3);
        is.insert(0, row(99, "1m"));
        is.swap(10, 20);
        let moved = turned(&json!({"rows": was}), &json!({"rows": is}));
        assert_eq!(moved.matches("\"title\"").count(), 1, "{moved}");
        turned(&json!({"rows": is}), &json!({"rows": []}));
        turned(&json!({"rows": []}), &json!({"rows": is}));
    }

    #[test]
    fn lists_without_names_turn_into_the_next() {
        for (was, is) in [
            (json!([1, 1, 2, 1]), json!([1, 2, 1, 1, 3])),
            (json!([[1], [2]]), json!([[2], [1, 2]])),
            (json!([{"a": 1}, {"a": 1}]), json!([{"a": 1}, {"a": 2}])),
            (
                json!([{"id": 1, "a": 1}, {"id": 1, "a": 2}]),
                json!([{"id": 1, "a": 3}]),
            ),
            (
                json!([null, "x", {"key": null}]),
                json!([{"key": null, "b": 1}, "x"]),
            ),
        ] {
            turned(&json!({ "list": was }), &json!({ "list": is }));
        }
    }

    const CONTEXT: &str = r#"{"nowMs": 1798700000000}"#;
    const NOW: f64 = 1_798_700_000_000.0;

    fn tell(core: &JsonChatCore, event: Value) {
        let answer = core.handle(&event.to_string(), CONTEXT);
        assert!(answer.starts_with('['), "{event}: {answer}");
    }

    fn stream(core: &JsonChatCore, seq: u32, own: Value) {
        let mut frame = json!({
            "projectId": "p", "sessionId": "s", "serverId": "one", "protocolVersion": 1, "epoch": 1,
            "seq": seq, "status": "ready",
        });
        frame
            .as_object_mut()
            .unwrap()
            .extend(own.as_object().unwrap().clone());
        tell(core, json!({"type": "frame", "frame": frame}));
    }

    /// An open chat without messages, before its first drain.
    fn chat() -> JsonChatCore {
        let core = JsonChatCore::new();
        let config = json!({"clientId": "c", "projectId": "p", "sessionId": "s"});
        tell(&core, json!({"type": "start", "config": config}));
        let read = json!({"sessionKey": "p:s", "clientId": "c"});
        tell(&core, json!({"type": "composerBootRead", "read": read}));
        let own = json!({
            "type": "sessionChatSnapshot", "agent": "claude", "messages": [], "hasMore": false, "beforeOffset": 0,
        });
        stream(&core, 1, own);
        core
    }

    fn notice(core: &JsonChatCore, seq: u32, detail: &str) {
        let notice = json!({
            "kind": "usageLimit", "severity": "warning", "source": "screen",
            "title": "Usage limit reached", "detail": detail, "detectedAt": "2026-12-31T09:00:00Z",
        });
        stream(
            core,
            seq,
            json!({"type": "sessionChatState", "terminalNotice": notice}),
        );
    }

    fn drain(core: &JsonChatCore) -> Value {
        serde_json::from_str(&core.frame_changes_at(NOW)).unwrap()
    }

    /// The document as a host that holds none gets it.
    fn whole(core: &JsonChatCore) -> Value {
        let frame: Value = serde_json::from_str(&core.frame_at(-1, NOW)).unwrap();
        frame["snapshot"].clone()
    }

    #[test]
    fn frames_go_by_what_was_sent_not_by_what_was_answered() {
        let core = chat();
        let first = drain(&core);
        assert!(first["snapshot"].is_object() && first.get("documentPatch").is_none());
        // Nothing moved: no document.
        let second = drain(&core);
        assert!(second.get("snapshot").is_none() && second.get("documentPatch").is_none());
        let (mut document, mut base) = (first["snapshot"].clone(), first["revision"].clone());
        for (seq, detail) in [(2, "It resets at 3pm."), (3, "It resets at 4pm.")] {
            notice(&core, seq, detail);
            let next = drain(&core);
            assert!(next.get("snapshot").is_none(), "{next}");
            assert_eq!(next["documentPatch"]["base"], base, "{next}");
            document = apply(Some(&document), &next["documentPatch"]);
            assert_eq!(document, whole(&core));
            base = next["revision"].clone();
        }
        core.forget_sent();
        assert_eq!(drain(&core)["snapshot"], document);
    }

    #[test]
    fn what_broadcast_mode_hides_is_sent_again() {
        let core = chat();
        notice(&core, 2, "jane@private.example has none left.");
        // The core keeps the real text beside a hidden one (`realDetail`); `detail` is what is drawn.
        let drawn = |document: &Value| document["terminalNotice"]["detail"].to_string();
        let shown = drain(&core)["snapshot"].clone();
        assert!(drawn(&shown).contains("jane@private.example"), "{shown}");
        let settings = json!({"hideAccountEmails": true, "screenshotMode": true, "title": null});
        tell(
            &core,
            json!({"type": "settingsChanged", "settings": settings}),
        );
        let hidden = apply(Some(&shown), &drain(&core)["documentPatch"]);
        assert!(drawn(&hidden).contains("has none left"), "{hidden}");
        assert!(!drawn(&hidden).contains("jane"), "{hidden}");
        assert_eq!(hidden, whole(&core));
    }
}

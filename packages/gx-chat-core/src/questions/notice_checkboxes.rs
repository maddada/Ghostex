//! A notice's checkboxes, as one list the renderers draw: `checkboxes`.
//!
//! CDXC:Coordinators 2026-11-16 DECISION in server/src/coordinators/stopped_by_restart.rs (Q68 "A
//! tick per thread"): the stopped-threads card has one Compact first checkbox per thread. gxserver
//! sends those rows as `checkboxes`, with `checkboxesDetail` (the card's words without the names
//! the rows already show), beside the single `checkbox` and full `detail` that clients older than
//! this core still draw. A card with one checkbox (the limit card's Compact first) arrives as
//! `checkbox` only, so it becomes a list of one here: the renderers draw `checkboxes` and nothing
//! else.

use serde_json::{Map, Value};

/// Folds `checkbox`, `checkboxes` and `checkboxesDetail` into `checkboxes` (and `detail`).
pub fn decorate(object: &mut Map<String, Value>) {
    let detail = object.remove("checkboxesDetail");
    let rows = object
        .get("checkboxes")
        .and_then(Value::as_array)
        .is_some_and(|rows| rows.iter().any(Value::is_object));
    if rows {
        object.remove("checkbox");
        if let Some(detail) = detail.filter(Value::is_string) {
            object.insert("detail".to_string(), detail);
        }
        return;
    }
    object.remove("checkboxes");
    if let Some(single) = object.remove("checkbox").filter(Value::is_object) {
        object.insert("checkboxes".to_string(), Value::Array(vec![single]));
    }
}

/// CDXC:Coordinators 2026-12-13 WHY: #1576. A sleeping coordinator has no screen
/// follower to redraw the stopped-threads card after gxserver saves a tick. Apply
/// the acknowledged value and prepare the inverse answer for the next click.
/// A later frame still replaces the whole notice as usual.
pub(super) fn compact_saved(notice: &mut Value, params: &Value) {
    if notice["kind"] != "threadsStoppedByRestart" {
        return;
    }
    // Automatically continue next time (W541): one row, no thread.
    if params["kind"] == "autoContinueWorkers" {
        let Some(checked) = params["checked"].as_bool() else {
            return;
        };
        if let Some(row) = notice
            .get_mut("checkboxes")
            .and_then(Value::as_array_mut)
            .and_then(|rows| {
                rows.iter_mut()
                    .find(|row| row["answer"]["kind"] == "autoContinueWorkers")
            })
        {
            row["checked"] = Value::Bool(checked);
            row["answer"]["checked"] = Value::Bool(!checked);
        }
        return;
    }
    let (Some(project), Some(session), Some(checked)) = (
        params["threadProjectId"].as_str(),
        params["threadSessionId"].as_str(),
        params["checked"].as_bool(),
    ) else {
        return;
    };
    let Some(rows) = notice.get_mut("checkboxes").and_then(Value::as_array_mut) else {
        return;
    };
    if let Some(row) = rows.iter_mut().find(|row| {
        let answer = &row["answer"];
        answer["kind"] == "compactFirst"
            && answer["threadProjectId"] == project
            && answer["threadSessionId"] == session
    }) {
        row["checked"] = Value::Bool(checked);
        row["answer"]["checked"] = Value::Bool(!checked);
    }
}

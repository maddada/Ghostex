//! What the phone's Export and its chat moves say, as a shared fixture: cases with what these
//! functions make of them, kept in the phone app so its port is held to the same answers.
//!
//! CDXC:TranscriptExport 2026-10-31 WHY:
//! The phone's sheet runs in TypeScript in front of a computer it reaches over SSH, and gx-core runs on neither the phone nor its WebAssembly chat core, so `apps/mobile/app/src/contract/handoff/handoff.ts` is a port of `handoff_prefs.rs` and `handoff_target.rs`. So that the two cannot drift, this test runs every case of `handoffFixture.json` through these functions and fails when the file's expected answers differ; `UPDATE_HANDOFF_FIXTURE=1 cargo test handoff_fixture` rewrites them. The phone no longer runs these cases through its port: its tests were removed on 2026-11-11 (issue #557). A checkout without the phone app skips the comparison.

use std::path::PathBuf;

use serde_json::{json, Value};

use crate::handoff_prefs::{
    handoff_history_estimate, handoff_history_stop_index, handoff_include_summary,
    handoff_prefs_json, parse_handoff_prefs,
};
use crate::handoff_target::branch_difference_line;

fn fixture_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../apps/mobile/app/src/contract/handoff/handoffFixture.json")
}

fn text<'a>(case: &'a Value, key: &str) -> &'a str {
    case[key].as_str().unwrap_or_default()
}

fn answer(case: &Value) -> Value {
    match text(case, "kind") {
        "branch" => json!({
            "line": branch_difference_line(
                case["source"].as_str(),
                case["target"].as_str(),
                text(case, "label"),
            ),
        }),
        // What a saved value reads as, written back in this shape.
        "prefs" => handoff_prefs_json(&parse_handoff_prefs(&case["saved"])),
        // The History heading and hint for a saved choice and the computer's count.
        "history" => {
            let history = parse_handoff_prefs(&case["saved"]).history;
            let sizes: Vec<usize> = case["lastTurnsBytes"]
                .as_array()
                .map(|sizes| {
                    sizes
                        .iter()
                        .filter_map(Value::as_u64)
                        .map(|size| size as usize)
                        .collect()
                })
                .unwrap_or_default();
            json!({
                "lastTurns": history.last_turns(),
                "stopIndex": handoff_history_stop_index(history.turns),
                "summary": handoff_include_summary(&history, text(case, "include")),
                "estimate": handoff_history_estimate(
                    &history,
                    case["turns"].as_u64().unwrap_or_default() as usize,
                    case["bytes"].as_u64().unwrap_or_default() as usize,
                    &sizes,
                ),
            })
        }
        other => panic!("unknown case kind {other}"),
    }
}

#[test]
fn handoff_fixture_holds_these_functions_answers() {
    let path = fixture_path();
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return;
    };
    let mut fixture: Value = serde_json::from_str(&raw).expect("the fixture parses");
    let update = std::env::var_os("UPDATE_HANDOFF_FIXTURE").is_some();
    for case in fixture["cases"].as_array_mut().expect("cases") {
        let expected = answer(case);
        if update {
            case["expected"] = expected;
        } else {
            assert_eq!(case["expected"], expected, "{}", text(case, "name"));
        }
    }
    if update {
        let written = serde_json::to_string_pretty(&fixture).expect("the fixture serializes");
        std::fs::write(&path, format!("{written}\n")).expect("the fixture is written");
    }
}

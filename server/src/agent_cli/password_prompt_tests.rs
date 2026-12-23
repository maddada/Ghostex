use super::*;

#[test]
fn the_password_leaves_the_request() {
    let mut body = json!({ "params": { "action": "passwordPromptSubmit", "password": "hunter2" } });
    let password = take_password(&mut body).expect("a password");
    assert_eq!(password.0.as_str(), "hunter2");
    assert!(!body.to_string().contains("hunter2"));
    assert!(take_password(&mut body).is_none());
    assert!(take_password(&mut json!({})).is_none());
    // Something that isn't text is dropped too, never kept in the request.
    let mut odd = json!({ "params": { "password": { "value": "hunter2" } } });
    assert!(take_password(&mut odd).is_none());
    assert!(!odd.to_string().contains("hunter2"));
}

#[test]
fn the_reason_names_the_manager_and_the_computer() {
    let one = ["Claude".to_string()];
    let two = ["Claude".to_string(), "Codex".to_string()];
    assert_eq!(
        reason(&one, &["pacman"], "m7-arch"),
        "Claude was installed with pacman, so updating it needs sudo on m7-arch."
    );
    assert_eq!(
        reason(&two, &["pacman"], "m7-arch"),
        "Claude and Codex were installed with pacman, so updating them needs sudo on m7-arch."
    );
}

#[test]
fn a_run_id_is_only_ever_an_id() {
    let params = |run: &str| json!({ "run": run }).as_object().cloned().unwrap();
    assert!(run_id(&params("../../etc")).is_err());
    assert!(run_id(&params("6e873f4f368540c9a6be6f1fd1db84ad")).is_ok());
    assert!(run_id(&Map::new()).is_err());
}

#[test]
fn the_versions_leave_out_the_packaging_number() {
    let shown = |from: &str, to: &str| {
        let (from, to) = shown_versions(Some(from), to);
        (from.unwrap(), to)
    };
    let pair = |from: &str, to: &str| (from.to_string(), to.to_string());
    assert_eq!(shown("2.1.354-1", "2.1.355-1"), pair("2.1.354", "2.1.355"));
    assert_eq!(shown("1:2.0-1", "1:2.1-3.fc42"), pair("2.0", "2.1"));
    assert_eq!(shown("1.0-beta", "1.0"), pair("1.0-beta", "1.0"));
    // A rebuilt package: only the packaging number says what changes.
    assert_eq!(
        shown("2.1.355-1", "2.1.355-2"),
        pair("2.1.355-1", "2.1.355-2")
    );
    assert_eq!(
        shown_versions(None, "2.1.355-1"),
        (None, "2.1.355".to_string())
    );
}

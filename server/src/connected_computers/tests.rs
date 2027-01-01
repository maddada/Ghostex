use serde_json::json;

use super::registry::{self, Registration};
use super::*;

/// The registry is one per process, so the tests that write to it run one at a time.
pub(crate) fn reset() {
    registry::reset_for_tests();
    pairs::reset_for_tests();
    mesh::reset_for_tests();
    reachability::reset_for_tests();
}

/// The turn of a test that uses the process's connected computers. It starts with none, whatever
/// the test before it left behind.
pub(crate) fn serial() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let turn = LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    reset();
    turn
}

fn outbound(server_id: &str, agent_access: bool) -> Registration {
    Registration::from_params(
        &json!({
            "serverId": server_id,
            "name": "Omarchy",
            "baseUrl": "http://127.0.0.1:58800/",
            "token": "remote-token-value-0123456789abcdefghij",
            "agentAccess": agent_access,
        }),
        "S9l",
    )
    .expect("valid registration")
}

#[test]
fn a_registration_only_points_at_this_computers_loopback() {
    for base_url in [
        "http://10.0.0.4:58744",
        "https://127.0.0.1:58744",
        "http://127.0.0.1",
        "http://127.0.0.1:0",
        "http://example.com:80",
    ] {
        let params = json!({"serverId": "S4k", "baseUrl": base_url, "token": "t"});
        assert!(
            Registration::from_params(&params, "S9l").is_err(),
            "{base_url} must be refused"
        );
    }
    let params = json!({"serverId": "S4k", "baseUrl": "http://localhost:58800", "token": "t"});
    let registration = Registration::from_params(&params, "S9l").unwrap();
    assert_eq!(registration.base_url, "http://127.0.0.1:58800");
    assert!(registration.agent_access, "agent access is on by default");
}

#[test]
fn a_computer_cannot_register_itself_and_errors_never_quote_the_token() {
    let params = json!({"serverId": "S9l", "baseUrl": "http://127.0.0.1:1", "token": "secret-x"});
    let error = Registration::from_params(&params, "S9l").err().unwrap();
    assert!(!error.contains("secret-x"));
    let params =
        json!({"serverId": "S4k", "baseUrl": "http://127.0.0.1:1", "token": "has space secret-y"});
    let error = Registration::from_params(&params, "S9l").err().unwrap();
    assert!(!error.contains("secret-y"));
}

const TTL: std::time::Duration = std::time::Duration::from_secs(60);

#[test]
fn a_renewal_keeps_the_token_and_a_new_way_back_rotates_it() {
    let _serial = serial();
    registry::reset_for_tests();
    let first = registry::issue_grant("S4k", "Omarchy", true, false, TTL, true, true)
        .unwrap()
        .expect("a token");
    let renewed = registry::issue_grant("S4k", "Omarchy", true, false, TTL, true, true)
        .unwrap()
        .expect("renewal");
    assert_eq!(first, renewed);
    assert!(first.starts_with("gxpeer_"));
    assert_eq!(
        authorize_peer_token(&first),
        Some(PeerAuthorization::Allowed {
            server_id: "S4k".into(),
            name: "Omarchy".into()
        })
    );
    let rotated = registry::issue_grant("S4k", "Omarchy", true, true, TTL, true, true)
        .unwrap()
        .expect("rotated");
    assert_ne!(rotated, first);
    assert_eq!(
        authorize_peer_token(&first),
        None,
        "the old token stops working"
    );
    assert!(authorize_peer_token(&rotated).is_some());
    assert_eq!(authorize_peer_token("gxpeer_wrong"), None);
    // Registering a computer hands out nothing.
    registry::register(outbound("S7a", true));
    assert!(authorize_peer_token("remote-token-value-0123456789abcdefghij").is_none());
    registry::reset_for_tests();
}

#[test]
fn turning_agent_access_off_drops_the_token_and_refuses_the_relay() {
    let _serial = serial();
    registry::reset_for_tests();
    let token = registry::issue_grant("S4k", "Omarchy", true, false, TTL, true, true)
        .unwrap()
        .unwrap();
    registry::register(outbound("S4k", true));
    assert_eq!(
        registry::issue_grant("S4k", "Omarchy", false, false, TTL, true, true).unwrap(),
        None
    );
    registry::register(outbound("S4k", false));
    assert_eq!(authorize_peer_token(&token), None);
    let off = find("S4k").unwrap();
    assert!(!off.agent_access);
    assert!(
        off.token().is_empty(),
        "no token is kept for a computer with access off"
    );
    // With access off a registration needs neither an address nor a token.
    assert!(
        Registration::from_params(&json!({"serverId": "S4k", "agentAccess": false}), "S9l").is_ok()
    );
    assert!(registry::unregister("S4k"));
    assert!(find("S4k").is_none());
    registry::reset_for_tests();
}

#[test]
fn the_listing_never_shows_a_token_or_address() {
    let _serial = serial();
    registry::reset_for_tests();
    registry::register(outbound("S4k", true));
    let listed = list();
    let text = listed[0].public_view().to_string();
    assert!(!text.contains("remote-token-value"));
    assert!(!text.contains("58800"));
    assert!(text.contains("Omarchy"));
    registry::reset_for_tests();
}

#[test]
fn relay_paths_name_a_computer_and_an_api_path() {
    assert_eq!(
        parse_relay_path("/api/computers/S4k/relay/api/readSessionChat"),
        Some(("S4k", "/api/readSessionChat"))
    );
    assert_eq!(parse_relay_path("/api/computers/S4k/relay/ext/x"), None);
    assert_eq!(parse_relay_path("/api/computers/../relay/api/x"), None);
    assert_eq!(
        parse_relay_path("/api/computers/S4k/relay/api/../control/stop"),
        None
    );
    // Only the allowlist is forwarded, and never another relay.
    assert!(super::relay::relay_forwards("/api/readSessionChat"));
    assert!(!super::relay::relay_forwards(
        "/api/computers/S5c/relay/api/sendSessionText"
    ));
    assert!(!super::relay::relay_forwards("/api/control/stop"));
    assert!(!super::relay::relay_forwards("/api/enableSshAccess"));
    assert!(!super::relay::relay_forwards("/api/installExtension"));
    assert_eq!(
        relay_base_url("http://127.0.0.1:58744", "S4k"),
        "http://127.0.0.1:58744/api/computers/S4k/relay"
    );
}

fn registration(server_id: &str, agent_access: bool, owner: bool, off_there: bool) -> Registration {
    Registration::from_params(
        &json!({
            "serverId": server_id,
            "name": "Omarchy",
            "baseUrl": "http://127.0.0.1:58800/",
            "token": "remote-token-value-0123456789abcdefghij",
            "agentAccess": agent_access,
            "owner": owner,
            "offOnOtherComputer": off_there,
        }),
        "S9l",
    )
    .expect("valid registration")
}

/// Two computers connected to each other both renew both gxservers. This computer's own switch
/// turned off holds against the other computer's "on" until this computer's app turns it on.
#[test]
fn this_computers_own_off_switch_holds_until_it_turns_it_back_on() {
    let _serial = serial();
    registry::reset_for_tests();
    // On: the other computer's app gets a token here.
    let token = registry::issue_grant("S4k", "Omarchy", true, false, TTL, false, true)
        .unwrap()
        .expect("a token");
    // This computer's app turns the switch off: the token is dropped and a deny is set.
    registry::revoke_grant("S4k", true, TTL);
    assert_eq!(authorize_peer_token(&token), None);
    // The other computer's next renewal asks again: refused, and nothing is minted.
    assert_eq!(
        registry::issue_grant("S4k", "Omarchy", true, false, TTL, false, true),
        Err(registry::GrantDenied)
    );
    assert!(registry::issue_grant("S4k", "Omarchy", true, true, TTL, false, true).is_err());
    // Nor can it register itself back on.
    assert!(!registry::register(registration("S4k", true, false, false)));
    let held = find("S4k").unwrap();
    assert!(!held.agent_access);
    assert_eq!(held.off_by, Some(registry::OffBy::ThisComputer));
    assert!(held.token().is_empty());
    // This computer's app turns it back on: the deny lifts and the other computer is served again.
    assert!(
        registry::issue_grant("S4k", "Omarchy", true, false, TTL, true, true)
            .unwrap()
            .is_some()
    );
    let again = registry::issue_grant("S4k", "Omarchy", true, false, TTL, false, true)
        .unwrap()
        .expect("a token again");
    assert!(authorize_peer_token(&again).is_some());
    assert!(registry::register(registration("S4k", true, false, false)));
    registry::reset_for_tests();
}

/// The refusal names whose switch is off: this computer's, or the other computer's.
#[test]
fn an_off_switch_is_named_on_the_computer_it_belongs_to() {
    let _serial = serial();
    registry::reset_for_tests();
    registry::register(registration("S4k", false, true, false));
    assert_eq!(
        find("S4k").unwrap().off_by,
        Some(registry::OffBy::ThisComputer)
    );
    registry::register(registration("S4k", false, true, true));
    assert_eq!(
        find("S4k").unwrap().off_by,
        Some(registry::OffBy::OtherComputer)
    );
    registry::register(registration("S4k", false, false, false));
    assert_eq!(
        find("S4k").unwrap().off_by,
        Some(registry::OffBy::OtherComputer)
    );
    registry::register(registration("S4k", true, true, false));
    assert_eq!(find("S4k").unwrap().off_by, None);
    registry::reset_for_tests();
}

/// A message an agent relays to another computer is signed and never carries the user's mark,
/// however its body is wrapped; a body the relay cannot read as a message is refused, not passed
/// on (Fable's review of 809e881f4).
#[test]
fn a_relayed_message_body_is_read_as_the_receiver_reads_it_or_refused() {
    use crate::security::{Principal, SessionRole};
    let temp = tempfile::tempdir().unwrap();
    let paths = crate::paths::get_gxserver_paths(Some(temp.path().to_path_buf()));
    let agent = Principal::Session {
        project_id: "P1".into(),
        session_id: "G1".into(),
        role: SessionRole::Agent,
    };
    // A form feed, NBSP and NEL around the body: the receiver trims them, so the relay does too.
    let wrapped = "\u{c}\u{a0}\u{85}{\"params\":{\"projectId\":\"P2\",\"sessionId\":\"G2\",\"text\":\"see #M1\",\"userSend\":true}}\u{b}";
    let marked = relay::marked_message_body(&paths, "S1", "S2", &agent, wrapped.as_bytes())
        .expect("the receiver would read it, so the relay reads it");
    let body: serde_json::Value = serde_json::from_slice(&marked).unwrap();
    assert!(body["params"].get("userSend").is_none());
    // The user's own caller's message leaves marked as theirs; `--as-user` from the terminal
    // carries its label, since the other computer drops `via`.
    let user = relay::marked_message_body(
        &paths,
        "S1",
        "S2",
        &Principal::LocalAgent,
        b"{\"params\":{\"projectId\":\"P2\",\"sessionId\":\"G2\",\"text\":\"see #M1\",\"via\":\"terminal\"}}",
    )
    .unwrap();
    let body: serde_json::Value = serde_json::from_slice(&user).unwrap();
    assert_eq!(body["params"]["userSend"], true);
    assert_eq!(body["params"]["text"], "see #M1\n\nSent from the terminal");
    assert!(body["params"].get("via").is_none());
    // Anything that is not an object with object params is refused.
    for refused in [
        &b"not json"[..],
        b"[1]",
        b"{\"params\":\"x\"}",
        b"{}",
        b"\xff",
    ] {
        assert!(relay::marked_message_body(&paths, "S1", "S2", &agent, refused).is_err());
    }
}

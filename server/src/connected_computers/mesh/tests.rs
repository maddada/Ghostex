use super::*;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use ghostex_pair_route::{
    mesh::{Bundle, Removal, Roster, Signed, Switch},
    Permit,
};
use ring::{
    rand::SystemRandom,
    signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_ASN1_SIGNING},
};

struct Owner(EcdsaKeyPair);
impl Owner {
    fn new() -> Self {
        let rng = SystemRandom::new();
        let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &rng).unwrap();
        Self(
            EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, pkcs8.as_ref(), &rng)
                .unwrap(),
        )
    }
    fn public(&self) -> String {
        STANDARD.encode(self.0.public_key().as_ref())
    }
    fn sign(&self, payload: Vec<u8>, body: String) -> Signed {
        let signature = self.0.sign(&SystemRandom::new(), &payload).unwrap();
        Signed {
            body,
            signer: self.public(),
            signature: STANDARD.encode(signature),
        }
    }
}

/// This computer, S1, in a mesh with S2 and S3 (the hub), with the given switches.
struct Fixture {
    _dir: tempfile::TempDir,
    owner: Owner,
    ids: Vec<Identity>,
    state: State,
}

fn fixture(switches: [Switch; 3]) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let paths = crate::paths::get_gxserver_paths(Some(dir.path().to_owned()));
    std::fs::create_dir_all(&paths.app_state_dir).unwrap();
    let ids: Vec<_> = (1..=3)
        .map(|n| {
            Identity::new(
                format!("S{n}"),
                format!("Computer {n}"),
                format!("100.70.0.{n}:55001").parse().unwrap(),
            )
            .unwrap()
        })
        .collect();
    let owner = Owner::new();
    let roster = Roster {
        mesh: [5; 32],
        epoch: 4,
        hub: "S3".into(),
        members: ids
            .iter()
            .zip(switches)
            .enumerate()
            .map(|(i, (id, access))| Member {
                end: id.public.clone(),
                owner_key: (i == 0).then(|| owner.public()),
                access,
            })
            .collect(),
    };
    let body = roster.body().unwrap();
    let bundle = Bundle {
        log: vec![owner.sign(Roster::signing_payload(&body), body)],
        removals: vec![],
    };
    let mut state = State::load(&paths, "S1").unwrap();
    let joined = Joined {
        mesh: Mesh::join(&bundle, &ids[0].public).unwrap(),
        me: ids[0].clone(),
        settings_recovery: None,
    };
    let _ = state
        .commit(Saved {
            joined: Some(joined),
            ..Saved::default()
        })
        .unwrap();
    state.checked_ms = Some(now_ms());
    Fixture {
        _dir: dir,
        owner,
        ids,
        state,
    }
}

const ON: Switch = Switch { turn: 1, on: true };
const OFF: Switch = Switch { turn: 2, on: false };
const NEVER: Switch = Switch { turn: 0, on: false };

impl Fixture {
    fn remove(&mut self, server_id: &str) -> After {
        let joined = self.state.saved.joined.as_ref().unwrap();
        let next = joined
            .mesh
            .current()
            .unwrap()
            .without_member(server_id, "S1")
            .unwrap()
            .body()
            .unwrap();
        let removal = joined
            .mesh
            .removal(server_id, &next, &self.owner.public())
            .unwrap()
            .body()
            .unwrap();
        let bundle = Bundle {
            log: vec![self.owner.sign(Roster::signing_payload(&next), next)],
            removals: vec![self.owner.sign(Removal::signing_payload(&removal), removal)],
        };
        let mut saved = self.state.saved.clone();
        saved.joined.as_mut().unwrap().mesh.merge(&bundle);
        sync::follow(&mut self.state, saved).unwrap().0
    }
}

#[test]
fn both_switches_have_to_be_on() {
    let _serial = crate::connected_computers::tests::serial();
    crate::connected_computers::tests::reset();
    for (mine, theirs, expected) in [
        (ON, ON, None),
        (ON, NEVER, Some(Closed::Unset)),
        (NEVER, ON, Some(Closed::Unset)),
        (OFF, ON, Some(Closed::OffHere)),
        (ON, OFF, Some(Closed::OffThere)),
        (NEVER, OFF, Some(Closed::OffThere)),
    ] {
        let f = fixture([mine, theirs, ON]);
        assert_eq!(f.state.usable("S2").err(), expected, "{mine:?} {theirs:?}");
        *mesh() = Some(f.state);
        // An off switch covers older links too; one nobody touched leaves them alone.
        let explicit = [mine, theirs].contains(&OFF);
        assert_eq!(off("S2"), explicit);
        assert_eq!(
            list().iter().any(|c| c.server_id == "S2"),
            expected != Some(Closed::Unset)
        );
        assert!(!off("S9"));
        reset_for_tests();
    }
}

#[test]
fn this_computers_own_vetoes_still_count() {
    let _serial = crate::connected_computers::tests::serial();
    crate::connected_computers::tests::reset();
    let f = fixture([ON, ON, ON]);
    let settings = crate::shared_settings_file::shared_settings_path(&f.state.paths);
    std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
    std::fs::write(
        &settings,
        r#"{"remoteMachines":[{"id":"m1","name":"Two","serverId":"S2","agentAccess":false}]}"#,
    )
    .unwrap();
    assert_eq!(f.state.usable("S2").err(), Some(Closed::Vetoed));
    assert!(f.state.usable("S3").is_ok());
    std::fs::write(&settings, "not settings").unwrap();
    assert_eq!(f.state.usable("S3").err(), Some(Closed::Vetoed));
}

#[test]
fn after_a_start_or_sleep_it_checks_before_it_allows() {
    let _serial = crate::connected_computers::tests::serial();
    crate::connected_computers::tests::reset();
    let mut f = fixture([ON, ON, ON]);
    for checked in [
        None,
        Some(now_ms() - sync::STALE_MS - 1000),
        Some(now_ms() + 60_000),
    ] {
        f.state.checked_ms = checked;
        assert_eq!(f.state.usable("S2").err(), Some(Closed::Checking));
    }
    f.state = State::load(&f.state.paths, "S1").unwrap();
    assert_eq!(f.state.usable("S2").err(), Some(Closed::Checking));
}

#[test]
fn a_removed_computer_is_cut_off_and_only_told_goodbye() {
    let _serial = crate::connected_computers::tests::serial();
    crate::connected_computers::tests::reset();
    let mut f = fixture([ON, ON, ON]);
    let (link, _) = f.state.pair_with(&f.ids[1].public).unwrap();
    let after = f.remove("S2");
    assert!(after.close.contains(&link.id));
    assert_eq!(after.cut_off, ["S2"]);
    let paths = f.state.paths.clone();
    // It survives a restart.
    *mesh() = Some(State::load(&paths, "S1").unwrap());
    assert!(off("S2"));
    let Some((
        pair,
        Permit::Endpoint {
            enabled, backup, ..
        },
    )) = lookup(&link.id)
    else {
        panic!("a removed computer is still told that it is out");
    };
    assert!(!enabled && !backup);
    assert!(pair.ends.contains(&f.ids[1].public));
    assert!(authorizes(&link.id, "S2").is_none());
    let ask = serde_json::json!({"version":vec![0u8;32],"agreement":vec![0u8;32],
        "bundle":{"log":[],"removals":[]}});
    let told: serde_json::Value =
        serde_json::from_slice(&answer(&link.id, "S2", ask.to_string().as_bytes()).unwrap())
            .unwrap();
    assert!(told["removed"]["body"].as_str().unwrap().contains("S2"));
    assert!(told.get("bundle").is_none());
}

#[test]
fn being_removed_drops_the_membership_and_its_key() {
    let _serial = crate::connected_computers::tests::serial();
    crate::connected_computers::tests::reset();
    let mut f = fixture([ON, ON, ON]);
    let _ = f.remove("S1");
    assert!(f.state.saved.joined.is_none() && f.state.saved.was_removed);
    let file = std::fs::read_to_string(&f.state.path).unwrap();
    assert!(!file.contains("\"key\""), "the identity's key is gone");
    assert_eq!(f.state.usable("S2").err(), Some(Closed::NotInMesh));
}

#[test]
fn only_the_hub_carries_traffic_for_two_others() {
    let _serial = crate::connected_computers::tests::serial();
    crate::connected_computers::tests::reset();
    let f = fixture([ON, ON, ON]);
    let joined = f.state.saved.joined.clone().unwrap();
    let others = joined.mesh.link(&f.ids[1].public, &f.ids[2].public);
    let next = joined.mesh.current().unwrap().with_hub("S1").unwrap();
    *mesh() = Some(f.state);
    assert!(lookup(&others.id).is_none());
    // S1 is made the hub: it may carry S2 and S3's traffic, and has no backup of its own.
    let body = next.body().unwrap();
    let bundle = Bundle {
        log: vec![f.owner.sign(Roster::signing_payload(&body), body)],
        removals: vec![],
    };
    {
        let mut guard = mesh();
        let state = guard.as_mut().unwrap();
        let mut saved = state.saved.clone();
        saved.joined.as_mut().unwrap().mesh.merge(&bundle);
        let _ = sync::follow(state, saved).unwrap();
    }
    assert!(matches!(lookup(&others.id), Some((_, Permit::Hub))));
    let mine = joined.mesh.link(&f.ids[0].public, &f.ids[1].public).id;
    assert!(matches!(
        lookup(&mine),
        Some((_, Permit::Endpoint { backup: false, .. }))
    ));
}

#[test]
fn removing_the_saved_connection_here_shuts_the_mesh_link_until_allowed() {
    let _serial = crate::connected_computers::tests::serial();
    crate::connected_computers::tests::reset();
    let f = fixture([ON, ON, ON]);
    let paths = f.state.paths.clone();
    *mesh() = Some(f.state);
    pairs::forget_computer(&paths, "S2");
    assert!(!usable_link("S2") && usable_link("S3"));
    // It isn't the mesh saying no, so a connection saved again works on its own.
    assert!(!off("S2"));
}

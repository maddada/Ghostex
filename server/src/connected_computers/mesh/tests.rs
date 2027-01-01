use super::*;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use ghostex_pair_route::{
    mesh::{Bundle, Member, Record, Signed},
    Permit,
};
use ring::{
    rand::SystemRandom,
    signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_ASN1_SIGNING},
};
use serde_json::json;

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
    fn sign(&self, records: Vec<Record>) -> Bundle {
        let sign = |record: Record| {
            let body = record.body().unwrap();
            let payload = Record::signing_payload(&body);
            let signature = self.0.sign(&SystemRandom::new(), &payload).unwrap();
            Signed {
                body,
                signature: STANDARD.encode(signature),
            }
        };
        Bundle {
            records: records.into_iter().map(sign).collect(),
        }
    }
}

/// This computer, S1, in a mesh with S2 and S3 (the hub), with the given switches.
struct Fixture {
    _dir: tempfile::TempDir,
    owner: Owner,
    /// The places of S1, S2 and S3.
    ids: Vec<MemberId>,
    identities: Vec<Identity>,
    state: State,
}

fn fixture(switches: [Access; 3]) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let paths = crate::paths::get_gxserver_paths(Some(dir.path().to_owned()));
    std::fs::create_dir_all(&paths.app_state_dir).unwrap();
    let identities: Vec<_> = (1..=3).map(identity).collect();
    let owner = Owner::new();
    let members: Vec<_> = identities
        .iter()
        .map(|i| Member {
            end: i.public.clone(),
            owner_key: Some(owner.public()),
        })
        .collect();
    let mut mesh = Mesh::open(&owner.sign(vec![Mesh::start(members[0].clone(), switches[0])]));
    let mesh = mesh.as_mut().unwrap();
    let ids: Vec<_> = members.iter().map(Member::id).collect();
    for (member, access) in members.into_iter().zip(switches).skip(1) {
        let add = Record::Add {
            mesh: mesh.id().to_owned(),
            by: ids[0].clone(),
            member,
            access,
        };
        mesh.merge(&owner.sign(vec![add]));
    }
    let hub = mesh.use_hub(&ids[0], &ids[2], 0).unwrap();
    mesh.merge(&owner.sign(vec![hub]));
    let mut state = State::load(&paths, "S1").unwrap();
    let joined = Joined {
        mesh: mesh.clone(),
        me: identities[0].clone(),
        settings_recovery: None,
    };
    let _ = state.commit(Saved {
        joined: Some(joined),
        ..Saved::default()
    });
    state.checked_ms = Some(now_ms());
    Fixture {
        _dir: dir,
        owner,
        ids,
        identities,
        state,
    }
}

/// This computer, S1, linked to S2, for a test of what a link's call may do here.
pub(crate) fn linked_to_s2() -> (tempfile::TempDir, Id) {
    let f = fixture([ON, ON, ON]);
    let link = f.link(0, 1);
    *mesh() = Some(f.state);
    (f._dir, link)
}

fn identity(n: u8) -> Identity {
    Identity::new(
        format!("S{n}"),
        format!("Computer {n}"),
        format!("100.70.0.{n}:55001").parse().unwrap(),
    )
    .unwrap()
}

const ON: Access = Access::On;
const OFF: Access = Access::Off;
const NEVER: Access = Access::Unset;

impl Fixture {
    fn mesh(&self) -> &Mesh {
        self.state.mesh().unwrap()
    }
    fn change(&mut self, records: Vec<Record>) -> After {
        let mut saved = self.state.saved.clone();
        let mesh = &mut saved.joined.as_mut().unwrap().mesh;
        assert!(mesh.merge(&self.owner.sign(records)));
        sync::follow(&mut self.state, saved).0
    }
    fn remove(&mut self, server_id: &str) -> After {
        let place: usize = server_id[1..].parse().unwrap();
        let records = self
            .mesh()
            .remove(&self.ids[0], &self.ids[place - 1], 0)
            .unwrap();
        self.change(records)
    }
    fn link(&self, a: usize, b: usize) -> Id {
        self.mesh().link(&self.ids[a], &self.ids[b]).unwrap().0.id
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
fn a_short_sleep_counts_too() {
    let _serial = crate::connected_computers::tests::serial();
    crate::connected_computers::tests::reset();
    let f = fixture([ON, ON, ON]);
    *mesh() = Some(f.state);
    let usable = || mesh().as_ref().unwrap().usable("S2").err();
    sync::beat_after_sleep_for_tests(2);
    sync::beat_for_tests();
    assert_eq!(usable(), None);
    // Shut before the beat notices, and until a new round has ended.
    sync::beat_after_sleep_for_tests(30);
    assert_eq!(usable(), Some(Closed::Checking));
    assert!(shut_out("S2"), "older links wait for the check too");
    assert!(!off("S2"), "and nothing says its switch is off");
    sync::beat_for_tests();
    assert_eq!(usable(), Some(Closed::Checking));
    mesh().as_mut().unwrap().checked_ms = Some(now_ms());
    assert_eq!(usable(), None);
    assert!(!shut_out("S2"));
    // A switch nobody touched says nothing about older links.
    let mut f = fixture([ON, NEVER, ON]);
    f.state.checked_ms = None;
    *mesh() = Some(f.state);
    assert!(!shut_out("S2") && shut_out("S3"));
}

#[test]
fn a_round_from_before_a_sleep_or_a_join_does_not_count() {
    let _serial = crate::connected_computers::tests::serial();
    for changed in [false, true] {
        crate::connected_computers::tests::reset();
        let mut f = fixture([ON, ON, ON]);
        f.state.checked_ms = None;
        *mesh() = Some(f.state);
        // The others are still busy with an earlier question, so the round waits.
        let soon = std::time::Instant::now();
        let busy: Vec<_> = f.ids[1..]
            .iter()
            .map(|id| sync::Asking::new(id, soon).unwrap())
            .collect();
        let rounds = sync::ROUNDS.load(Ordering::SeqCst);
        let round = std::thread::spawn(sync::round);
        while sync::ROUNDS.load(Ordering::SeqCst) == rounds {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(mesh().as_ref().unwrap().checked_ms, None);
        if changed {
            mesh().as_mut().unwrap().uncheck();
        }
        // Nobody left to ask, so nothing here goes over the network.
        mesh().as_mut().unwrap().saved.joined = None;
        drop(busy);
        round.join().unwrap();
        let checked = mesh().as_ref().unwrap().checked_ms;
        assert_eq!(checked.is_none(), changed);
    }
}

#[test]
fn a_removed_computer_is_cut_off_and_only_told_goodbye() {
    let _serial = crate::connected_computers::tests::serial();
    crate::connected_computers::tests::reset();
    let mut f = fixture([ON, ON, ON]);
    let link = f.link(0, 1);
    let after = f.remove("S2");
    assert!(after.close.contains(&link));
    assert_eq!(
        (after.cut_off, after.shut),
        (vec!["S2".into()], vec!["S2".into()])
    );
    let paths = f.state.paths.clone();
    // It survives a restart, which also finishes taking its older links away.
    *mesh() = Some(State::load(&paths, "S1").unwrap());
    assert!(mesh().as_ref().unwrap().saved.blocked["S2"]
        .cutting
        .is_some());
    assert!(off("S2"));
    let Some((
        pair,
        Permit::Endpoint {
            enabled, backup, ..
        },
    )) = lookup(&link)
    else {
        panic!("a removed computer is still told that it is out");
    };
    assert!(!enabled && !backup);
    assert!(pair.ends.iter().any(|end| end.server_id == "S2"));
    assert!(authorizes(&link, "S2").is_none());
    // Whatever it sends, it gets the removal and nothing else.
    let told: serde_json::Value =
        serde_json::from_slice(&answer(&link, b"not even a message").unwrap()).unwrap();
    let records = told["bundle"]["records"].as_array().unwrap();
    assert_eq!(records.len(), 1);
    assert!(records[0]["body"]
        .as_str()
        .unwrap()
        .contains("\"do\":\"remove\""));
}

/// S2 anew, let in by S3's copy as it was in `known`.
fn anew(f: &Fixture, known: &Mesh) -> Bundle {
    let member = Member {
        end: identity(2).public,
        owner_key: Some(f.owner.public()),
    };
    f.owner.sign(known.add(&f.ids[2], member, true, 0).unwrap())
}

#[test]
fn a_late_sync_does_not_let_a_removed_computer_back() {
    let _serial = crate::connected_computers::tests::serial();
    crate::connected_computers::tests::reset();
    let mut f = fixture([ON, ON, ON]);
    let before = f.mesh().clone();
    let _ = f.remove("S2");
    let late = anew(&f, &before);
    let (s3, path) = (f.ids[2].clone(), f.state.paths.clone());
    *mesh() = Some(f.state);
    let usable = || mesh().as_ref().unwrap().usable("S2").err();
    // S3 was away for the removal, and had let S2 in anew before it heard.
    let _ = sync::take_in(&s3, &late);
    assert_eq!(usable(), Some(Closed::OffThere));
    assert!(off("S2"), "older links stay shut too");
    *mesh() = Some(State::load(&path, "S1").unwrap());
    assert!(off("S2"));
    reset_for_tests();

    // The same click made by somebody who knew.
    let mut f = fixture([ON, ON, ON]);
    let _ = f.remove("S2");
    let on_purpose = anew(&f, f.mesh());
    let s3 = f.ids[2].clone();
    *mesh() = Some(f.state);
    assert!(off("S2"));
    let _ = sync::take_in(&s3, &on_purpose);
    assert_eq!(usable(), None);
    assert!(!off("S2"));
}

#[test]
fn a_computer_let_in_again_by_one_that_is_behind_still_knows_who_is_out() {
    let _serial = crate::connected_computers::tests::serial();
    crate::connected_computers::tests::reset();
    for by_itself in [false, true] {
        let mut f = fixture([ON, ON, ON]);
        let behind = f.mesh().clone();
        let _ = f.remove("S2");
        if by_itself {
            let _ = sync::leave(&mut f.state);
        } else {
            let _ = f.remove("S1");
        }
        assert!(f.state.saved.joined.is_none());
        let paths = f.state.paths.clone();
        f.state = State::load(&paths, "S1").unwrap();
        // A copy that lost a removal isn't taken for a whole one.
        let good = std::fs::read_to_string(&f.state.path).unwrap();
        assert!(good.contains("\"remove\\\""), "{good}");
        std::fs::write(&f.state.path, good.replace("\"remove\\\"", "\"remove_\\\"")).unwrap();
        assert!(State::load(&paths, "S1").is_err());
        std::fs::write(&f.state.path, good).unwrap();
        // S3 heard of neither, and lets S1 in again.
        let me = identity(1);
        let member = Member {
            end: me.public.clone(),
            owner_key: Some(f.owner.public()),
        };
        let mut theirs = behind;
        let records = theirs.add(&f.ids[2], member, true, 0).unwrap();
        theirs.merge(&f.owner.sign(records));
        assert!(theirs
            .members()
            .iter()
            .any(|m| m.member.end.server_id == "S2"));
        f.state.pending = Some(Pending {
            me,
            owner_key: Some(f.owner.public()),
            nonce: [7; 32],
            until: Instant::now() + std::time::Duration::from_secs(60),
        });
        *mesh() = Some(f.state);
        let params = serde_json::json!({
            "action": "join", "bundle": theirs.bundle(), "nonce": vec![7; 32],
        });
        manage::join(&params).unwrap();
        let guard = mesh();
        let state = guard.as_ref().unwrap();
        assert!(state.saved.left.is_empty());
        assert!(state.is_off("S2") && state.called("S2").next().is_none());
        // It was removed itself, and S3 hadn't heard: that also takes an on by somebody who knows.
        assert_eq!(state.is_off("S3"), !by_itself);
        drop(guard);
        reset_for_tests();
    }
}

#[test]
fn an_answer_that_a_removed_computer_held_back_is_not_read() {
    let _serial = crate::connected_computers::tests::serial();
    crate::connected_computers::tests::reset();
    let mut f = fixture([ON, ON, ON]);
    let out = Record::Remove {
        mesh: f.mesh().id().to_owned(),
        by: f.ids[1].clone(),
        gone: f.ids[2].clone(),
        keep: vec![],
    };
    let held = f.owner.sign(vec![out]);
    let _ = f.remove("S2");
    let (s2, s3) = (f.ids[1].clone(), f.ids[2].clone());
    *mesh() = Some(f.state);
    assert!(sync::take_in(&s2, &held).is_err());
    let in_mesh = |id: &str| {
        mesh()
            .as_ref()
            .unwrap()
            .mesh()
            .unwrap()
            .member(id)
            .is_some()
    };
    assert!(in_mesh(&s3) && !in_mesh(&s2));
}

#[test]
fn being_removed_drops_the_membership_and_its_key_but_not_an_off_switch() {
    let _serial = crate::connected_computers::tests::serial();
    crate::connected_computers::tests::reset();
    for (switches, still_off) in [
        ([ON, ON, ON], vec![]),
        ([ON, OFF, ON], vec!["S2"]),
        ([OFF, ON, ON], vec!["S2", "S3"]),
    ] {
        let mut f = fixture(switches);
        let _ = f.remove("S1");
        assert!(f.state.saved.joined.is_none() && f.state.saved.was_removed);
        let file = std::fs::read_to_string(&f.state.path).unwrap();
        assert!(!file.contains("\"key\""), "the identity's key is gone");
        assert_eq!(f.state.usable("S2").err(), Some(Closed::NotInMesh));
        *mesh() = Some(State::load(&f.state.paths, "S1").unwrap());
        for server in ["S2", "S3"] {
            assert_eq!(
                off(server),
                still_off.contains(&server),
                "{switches:?} {server}"
            );
        }
        reset_for_tests();
    }
}

#[test]
fn a_computer_that_goes_with_the_one_that_added_it_is_told() {
    let _serial = crate::connected_computers::tests::serial();
    crate::connected_computers::tests::reset();
    let mut f = fixture([ON, ON, ON]);
    let brought = Member {
        end: identity(4).public,
        owner_key: Some(f.owner.public()),
    };
    let add = Record::Add {
        mesh: f.mesh().id().to_owned(),
        by: f.ids[2].clone(),
        member: brought.clone(),
        access: ON,
    };
    let _ = f.change(vec![add]);
    let mut its_copy = f.mesh().clone();
    // S3 is removed by someone who never saw what it added.
    let out = Record::Remove {
        mesh: f.mesh().id().to_owned(),
        by: f.ids[1].clone(),
        gone: f.ids[2].clone(),
        keep: vec![],
    };
    let after = f.change(vec![out]);
    assert!(f.mesh().member(&brought.id()).is_none());
    assert_eq!(after.last_words.len(), 2, "to S3 and to the one it added");
    let told = after.last_words[1].bundle().unwrap();
    assert!(its_copy.merge(told) && its_copy.member(&brought.id()).is_none());
}

#[test]
fn an_older_link_answers_to_the_mesh_as_well() {
    let _serial = crate::connected_computers::tests::serial();
    crate::connected_computers::tests::reset();
    // Turning a computer off ends calls under way over older links too.
    let mut f = fixture([ON, ON, ON]);
    let turned_off = f.mesh().switch(&f.ids[0], &f.ids[1], false, 0).unwrap();
    let after = f.change(vec![turned_off]);
    assert_eq!(after.shut, ["S2"]);
    assert!(after.cut_off.is_empty(), "the older link itself stays");
    let paths = f.state.paths.clone();
    *mesh() = Some(f.state);
    let refused = pairs::send("S2", "/api/listSessions", b"{}", false);
    assert!(refused.map_or(true, |(status, ..)| status == 403));
    let _ = paths;
}

#[test]
fn a_computer_that_claims_to_be_another_gets_nothing() {
    let _serial = crate::connected_computers::tests::serial();
    crate::connected_computers::tests::reset();
    let mut f = fixture([ON, ON, ON]);
    // S3's app lets in a second "S2" and a second "S1", with keys of its own.
    let mut fakes = vec![];
    for n in [1, 2] {
        let member = Member {
            end: identity(n).public,
            owner_key: None,
        };
        fakes.push(member.id());
        let add = Record::Add {
            mesh: f.mesh().id().to_owned(),
            by: f.ids[2].clone(),
            member,
            access: ON,
        };
        let _ = f.change(vec![add]);
    }
    assert_eq!(f.state.usable("S2").err(), Some(Closed::Unsure));
    let to_fake = f.mesh().link(&f.ids[0], &fakes[1]).unwrap().0.id;
    let real = f.link(0, 1);
    *mesh() = Some(f.state);
    for link in [to_fake, real] {
        assert!(authorizes(&link, "S2").is_none());
        assert!(matches!(
            lookup(&link),
            Some((_, Permit::Endpoint { enabled: false, .. }))
        ));
    }
}

#[test]
fn a_change_that_cannot_be_saved_shuts_everything_until_it_can() {
    let _serial = crate::connected_computers::tests::serial();
    crate::connected_computers::tests::reset();
    let mut f = fixture([ON, ON, ON]);
    let good = f.state.path.clone();
    f.state.path = f.state.paths.root_dir.join("missing\0name");
    let _ = f.remove("S2");
    assert!(f.state.mesh().unwrap().was_removed("S2"));
    assert_eq!(f.state.usable("S3").err(), Some(Closed::Vetoed));
    *mesh() = Some(f.state);
    assert!(off("S3") && off("S9"));
    let mut guard = mesh();
    let state = guard.as_mut().unwrap();
    state.path = good;
    state.save();
    assert!(state.usable("S3").is_ok());
}

#[test]
fn only_the_hub_carries_traffic_for_two_others() {
    let _serial = crate::connected_computers::tests::serial();
    crate::connected_computers::tests::reset();
    let mut f = fixture([ON, ON, ON]);
    let (others, mine) = (f.link(1, 2), f.link(0, 1));
    let with_hub = |state: State| {
        *mesh() = Some(state);
        let found = (lookup(&others), lookup(&mine));
        (found, mesh().take().unwrap())
    };
    let ((other, own), state) = with_hub(f.state);
    assert!(other.is_none());
    assert!(matches!(
        own,
        Some((_, Permit::Endpoint { backup: true, .. }))
    ));
    // S1 is made the hub: it may carry S2 and S3's traffic, and has no backup of its own.
    f.state = state;
    let hub = f.mesh().use_hub(&f.ids[0], &f.ids[0], 0).unwrap();
    let _ = f.change(vec![hub]);
    let ((other, own), _) = with_hub(f.state);
    assert!(matches!(other, Some((_, Permit::Hub))));
    assert!(matches!(
        own,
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

#[test]
fn easy_connect_stays_off_until_the_owner_turns_it_on_again() {
    use ghostex_pair_route::easy::{Doors, Rule, Rules};
    let _serial = crate::connected_computers::tests::serial();
    crate::connected_computers::tests::reset();
    let mut f = fixture([ON, ON, ON]);
    let paths = f.state.paths.clone();
    let rule = |f: &Fixture, on: bool| {
        let rule = f.state.easy.rules().set(f.mesh(), &f.ids[0], on, 0);
        let body = rule.unwrap().body().unwrap();
        let payload = Rule::signing_payload(&body);
        let signature = f.owner.0.sign(&SystemRandom::new(), &payload).unwrap();
        Rules::one(Signed {
            body,
            signature: STANDARD.encode(signature),
        })
    };
    let take = |f: &mut Fixture, rules: &Rules, app: bool| {
        let merge =
            |easy: &mut easy::Easy, mesh: &Mesh| easy.merge(rules, &Doors::default(), mesh, app);
        f.state.with_easy(merge).unwrap()
    };
    assert!(f.state.easy_on() && !f.state.easy.has_to_hear(&f.ids[1]));
    let off = rule(&f, false);
    assert!(take(&mut f, &off, false) && !f.state.easy_on());
    // S2 may still have its door open until it says it knows.
    assert!(f.state.easy.has_to_hear(&f.ids[1]));
    let (s2, mesh_now) = (f.ids[1].clone(), f.mesh().clone());
    let theirs = f.state.easy.part(&mesh_now, false);
    assert!(f.state.easy.same(&s2, &theirs, &mesh_now));
    f.state = State::load(&paths, "S1").unwrap();
    assert!(!f.state.easy_on() && !f.state.easy.has_to_hear(&s2));
    assert!(f.state.easy.has_to_hear(&f.ids[2]));
    let on = rule(&f, true);
    assert!(take(&mut f, &on, false) && f.state.easy_on());

    // A file that can't be read may have said off: only the app here says otherwise.
    std::fs::write(paths.root_dir.join("pairing/computer-doors.json"), "{").unwrap();
    f.state = State::load(&paths, "S1").unwrap();
    assert!(!f.state.easy_on());
    take(&mut f, &on, false);
    assert!(!f.state.easy_on());
    let on = rule(&f, true);
    take(&mut f, &on, true);
    assert!(f.state.easy_on());
}

/// A phone, approved for all of the computers at `at_ms` by this one's owner. Returns its key.
fn approve_phone(f: &mut Fixture, at_ms: u64) -> String {
    use ghostex_pair_route::phones::{Card, Hosts, LetIn, Phone, Phones};
    let phone = Owner::new();
    let sign = |by: &Owner, body: String, payload: &[u8]| Signed {
        signature: STANDARD.encode(by.0.sign(&SystemRandom::new(), payload).unwrap()),
        body,
    };
    let card = Card {
        device_key: phone.public(),
        name: "iPhone".into(),
        platform: "ios".into(),
        ssh_key: "ssh-ed25519 AAAA phone".into(),
        easy_key: None,
        approver_key: None,
        n: 1,
    };
    let body = serde_json::to_string(&card).unwrap();
    let card = sign(&phone, body.clone(), &Card::signing_payload(&body));
    let known = f.state.phones.phones().clone();
    let let_in = LetIn::new(f.mesh(), &f.ids[0], &card, &known, at_ms).unwrap();
    let body = let_in.body().unwrap();
    let let_in = sign(&f.owner, body.clone(), &LetIn::signing_payload(&body));
    let one = Phones::one(Phone::new(card, let_in));
    let merge = |book: &mut phones::Book, mesh: &Mesh| book.merge(&one, &Hosts::default(), mesh);
    assert!(f.state.with_phones(merge).unwrap());
    phone.public()
}

#[test]
fn a_phone_from_before_the_update_is_said_once_and_a_later_one_never() {
    let _serial = crate::connected_computers::tests::serial();
    crate::connected_computers::tests::reset();
    let mut f = fixture([ON, ON, ON]);
    let paths = f.state.paths.clone();
    // It joined while it knew of phones already.
    let known = approve_phone(&mut f, 1);
    assert!(!f.state.phones.came_with_the_update(&known));

    // As after an update: in the mesh, without the file.
    std::fs::remove_file(paths.root_dir.join("pairing/computer-phones.json")).unwrap();
    f.state = State::load(&paths, "S1").unwrap();
    let before = approve_phone(&mut f, 1);
    f.state = State::load(&paths, "S1").unwrap();
    assert!(f.state.phones.came_with_the_update(&before));
    assert!(!f.state.phones.came_with_the_update(&before));
    let after = approve_phone(&mut f, now_ms().unsigned_abs() + 1000);
    assert!(!f.state.phones.came_with_the_update(&after));
}

#[test]
fn a_computer_that_is_out_goes_on_naming_where_a_removed_phone_still_is() {
    use ghostex_pair_route::phones::{short_key, AllFollowed, Followed, SignedFollowed};
    let _serial = crate::connected_computers::tests::serial();
    crate::connected_computers::tests::reset();
    let mut f = fixture([ON, ON, ON]);
    let paths = f.state.paths.clone();
    let key = approve_phone(&mut f, 1);
    // S2 has a Ghostex from before phones, which is known without hearing it again.
    f.state.phones.heard(&f.ids[1], false);
    f.state = State::load(&paths, "S1").unwrap();
    assert!(f.state.phones.take_out(&key, "iPhone", false));
    // This computer has yet to end what else that phone paired here.
    assert!(f.state.phones.unfollowed().contains_key(&key));
    // S3 says that the phone signs in there with an SSH login of its own.
    let note = Followed {
        own_login: [short_key(&key)].into(),
        n: 1,
        ..Followed::default()
    };
    let note = SignedFollowed::new(&f.identities[2], &note).unwrap();
    let note = AllFollowed::one(f.ids[2].clone(), note);
    let hear = |book: &mut phones::Book, mesh: &Mesh| book.take_in_notes(&note, mesh);
    assert!(f.state.with_phones(hear).unwrap());
    f.state.drop_closed();
    *mesh() = Some(f.state);
    assert!(has_own_login_elsewhere(&key));
    assert!(!has_own_login_elsewhere("another"));
    let line = |why: [&str; 2]| {
        let at = |n: usize| json!({"name":format!("Computer {}", n + 2),"why":why[n],"sure":false});
        vec![json!({"phone":"iPhone","at":[at(0), at(1)]})]
    };
    assert_eq!(phones_still_open(), line(["update", "offline"]));

    f.state = mesh().take().unwrap();
    let _ = f.remove("S1");
    *mesh() = Some(State::load(&paths, "S1").unwrap());
    mesh().as_mut().unwrap().drop_closed();
    assert_eq!(phones_still_open(), line(["there", "there"]));
    // Until it is paired here by hand again.
    mesh().as_mut().unwrap().phones.paired_again(&key);
    assert!(phones_still_open().is_empty());
    assert!(mesh().as_ref().unwrap().phones.unfollowed().is_empty());
    reset_for_tests();
}

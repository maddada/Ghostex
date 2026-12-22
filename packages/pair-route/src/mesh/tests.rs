use super::*;
use crate::Identity;
use ring::{
    rand::SystemRandom,
    signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_ASN1_SIGNING},
};

/// A computer with its own app: a link certificate and an owner key.
struct Computer {
    member: Member,
    key: EcdsaKeyPair,
}

impl Computer {
    fn new(n: u8) -> Self {
        let rng = SystemRandom::new();
        let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &rng).unwrap();
        let key = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, pkcs8.as_ref(), &rng)
            .unwrap();
        Self {
            member: Member {
                end: end(n),
                owner_key: Some(STANDARD.encode(key.public_key().as_ref())),
            },
            key,
        }
    }
    fn id(&self) -> MemberId {
        self.member.id()
    }
    fn server(&self) -> &str {
        &self.member.end.server_id
    }
    /// The same computer, let in anew: another certificate, the same app.
    fn again(&mut self, n: u8) {
        self.member.end.certificate = end(n).certificate;
    }
    fn sign(&self, record: &Record) -> Signed {
        let body = record.body().unwrap();
        let signature = self
            .key
            .sign(&SystemRandom::new(), &Record::signing_payload(&body))
            .unwrap();
        Signed {
            body,
            signature: STANDARD.encode(signature),
        }
    }
    fn bundle(&self, records: &[Record]) -> Bundle {
        Bundle {
            records: records.iter().map(|r| self.sign(r)).collect(),
        }
    }
    fn tell(&self, mesh: &mut Mesh, records: &[Record]) -> bool {
        mesh.merge(&self.bundle(records))
    }
    fn add(&self, mesh: &mut Mesh, new: &Computer, on: bool) {
        let records = mesh.add(&self.id(), new.member.clone(), on, 0).unwrap();
        assert!(self.tell(mesh, &records));
    }
    fn remove(&self, mesh: &mut Mesh, gone: &Computer) {
        let records = mesh.remove(&self.id(), gone.server(), 0).unwrap();
        assert!(self.tell(mesh, &records));
    }
    fn switch(&self, mesh: &mut Mesh, who: &Computer, on: bool) {
        let record = mesh.switch(&self.id(), &who.id(), on, 0).unwrap();
        assert!(self.tell(mesh, &[record]));
    }
}

fn end(n: u8) -> End {
    Identity::new(
        format!("S{n}"),
        format!("Computer {n}"),
        format!("100.70.0.{n}:55001").parse().unwrap(),
    )
    .unwrap()
    .public
}

fn names(mesh: &Mesh) -> Vec<&str> {
    let mut names: Vec<_> = mesh
        .members()
        .iter()
        .map(|m| m.member.end.server_id.as_str())
        .collect();
    names.sort();
    names
}

fn access(mesh: &Mesh, of: &Computer) -> Access {
    mesh.member(&of.id()).unwrap().access
}

/// `n` computers in one mesh, all let in by the first, each with its own copy.
fn group(n: u8) -> (Vec<Computer>, Vec<Mesh>) {
    let all: Vec<_> = (1..=n).map(Computer::new).collect();
    let start = Mesh::start(all[0].member.clone(), Access::On);
    let mut mesh = Mesh::open(&all[0].bundle(&[start])).unwrap();
    for new in &all[1..] {
        all[0].add(&mut mesh, new, true);
    }
    let copies = vec![mesh; n as usize];
    (all, copies)
}

/// Everyone hears everyone, whatever the order.
fn settle(meshes: &mut [Mesh]) {
    for _ in 0..3 {
        for i in 0..meshes.len() {
            for j in 0..meshes.len() {
                let offered = meshes[j].bundle();
                meshes[i].merge(&offered);
            }
        }
    }
    for mesh in &meshes[1..] {
        assert!(mesh.version() == meshes[0].version(), "the copies differ");
        assert!(mesh.agreement() == meshes[0].agreement());
    }
    // What is saved reads back the same.
    let saved = serde_json::to_string(&meshes[0]).unwrap();
    assert!(serde_json::from_str::<Mesh>(&saved).unwrap() == meshes[0]);
}

#[test]
fn one_approval_reaches_every_computer_and_links_every_two() {
    let (all, meshes) = group(4);
    let mesh = &meshes[2];
    assert_eq!(names(mesh), ["S1", "S2", "S3", "S4"]);
    let mut ids = BTreeSet::new();
    for a in &all {
        for b in &all {
            if a.id() == b.id() {
                continue;
            }
            let (pair, backup) = mesh.link(&a.id(), &b.id()).unwrap();
            pair.validate().ok();
            assert!(pair == meshes[0].link(&b.id(), &a.id()).unwrap().0);
            assert_eq!(backup, a.server() != "S1" && b.server() != "S1");
            ids.insert(pair.id);
        }
    }
    assert_eq!(ids.len(), 6, "every two have a link of their own");
}

#[test]
fn only_a_computer_that_is_in_can_change_it() {
    let (all, mut meshes) = group(2);
    let (stranger, new) = (Computer::new(8), Computer::new(9));
    let add = meshes[0]
        .add(&all[1].id(), new.member.clone(), true, 0)
        .unwrap();
    // Signed by a stranger, or claiming to be one that is in.
    assert!(!stranger.tell(&mut meshes[0], &add));
    let Record::Add {
        mesh,
        member,
        access,
        ..
    } = add[0].clone()
    else {
        panic!()
    };
    let own = Record::Add {
        mesh,
        by: stranger.id(),
        member,
        access,
    };
    assert!(!stranger.tell(&mut meshes[0], &[own]));
    // Changed after it was signed.
    let mut edited = all[1].bundle(&add);
    edited.records[0].body = edited.records[0].body.replace("\"on\"", "\"off\"");
    assert!(!meshes[0].merge(&edited));
    // A record of another mesh, signed by the right key.
    let other =
        Mesh::open(&all[1].bundle(&[Mesh::start(all[1].member.clone(), Access::On)])).unwrap();
    let foreign = other
        .add(&all[1].id(), new.member.clone(), true, 0)
        .unwrap();
    assert!(!all[1].tell(&mut meshes[0], &foreign));
    // The same record with the right signature is what counts.
    assert!(all[1].tell(&mut meshes[0], &add));
    assert_eq!(names(&meshes[0]), ["S1", "S2", "S9"]);
}

#[test]
fn an_older_copy_cannot_bring_a_removed_computer_back() {
    let (all, mut meshes) = group(3);
    let old = meshes[2].bundle();
    all[0].remove(&mut meshes[0], &all[1]);
    assert_eq!(names(&meshes[0]), ["S1", "S3"]);
    assert!(!meshes[0].merge(&old));
    settle(&mut meshes);
    assert_eq!(names(&meshes[1]), ["S1", "S3"]);
    // Nor can anything it signs from now on.
    let new = Computer::new(9);
    let before = meshes[0].agreement();
    let record = Record::Add {
        mesh: meshes[0].id().into(),
        by: all[1].id(),
        member: new.member.clone(),
        access: Access::On,
    };
    all[1].tell(&mut meshes[0], &[record]);
    assert!(meshes[0].agreement() == before && names(&meshes[0]) == ["S1", "S3"]);
}

#[test]
fn the_computer_that_added_everyone_can_be_removed_or_leave() {
    for leaves in [false, true] {
        let (all, mut meshes) = group(4);
        let by = if leaves { &all[0] } else { &all[2] };
        by.remove(&mut meshes[2], &all[0]);
        settle(&mut meshes);
        assert_eq!(names(&meshes[1]), ["S2", "S3", "S4"]);
        assert_ne!(meshes[1].hub(), all[0].id(), "another one is the hub");
        // And the rest can still add.
        let new = Computer::new(5);
        all[3].add(&mut meshes[3], &new, true);
        settle(&mut meshes);
        assert_eq!(names(&meshes[1]), ["S2", "S3", "S4", "S5"]);
    }
}

#[test]
fn what_a_removed_computer_added_stays_only_when_the_remover_saw_it() {
    let (all, mut meshes) = group(3);
    let (seen, planted) = (Computer::new(4), Computer::new(9));
    all[1].add(&mut meshes[1], &seen, true);
    settle(&mut meshes);
    // S2 adds another one, and only S1 hears of it. Then S1 changes something else on top.
    all[1].add(&mut meshes[1], &planted, true);
    let offered = meshes[1].bundle();
    meshes[0].merge(&offered);
    all[0].switch(&mut meshes[0], &all[2], false);
    // S3 never saw it and removes S2.
    all[2].remove(&mut meshes[2], &all[1]);
    settle(&mut meshes);
    assert_eq!(names(&meshes[0]), ["S1", "S3", "S4"]);
    // What the planted one signed counts for nothing either.
    let more = Record::Add {
        mesh: meshes[0].id().into(),
        by: planted.id(),
        member: Computer::new(8).member,
        access: Access::On,
    };
    planted.tell(&mut meshes[0], &[more]);
    assert_eq!(names(&meshes[0]), ["S1", "S3", "S4"]);
}

#[test]
fn nobody_can_change_another_computers_key_or_certificate() {
    let (all, mut meshes) = group(3);
    let bad = &all[2];
    // S3 lists "S2" with a key and certificate of its own.
    let fake = Computer::new(2);
    let record = Record::Add {
        mesh: meshes[2].id().into(),
        by: bad.id(),
        member: fake.member.clone(),
        access: Access::On,
    };
    bad.tell(&mut meshes[2], &[record]);
    settle(&mut meshes);
    // The real one is still there with its own; both are marked, and neither is let through.
    let twice: Vec<_> = meshes[0].members().iter().filter(|m| m.doubled).collect();
    assert_eq!(twice.len(), 2);
    assert!(meshes[0].member(&all[1].id()).unwrap().member == all[1].member);
    // Removing S3 without having seen the fake one takes it out as well.
    let (_, mut fresh) = (0, vec![meshes[0].clone()]);
    let records = vec![Record::Remove {
        mesh: fresh[0].id().into(),
        by: all[0].id(),
        gone: bad.id(),
        keep: vec![],
    }];
    all[0].tell(&mut fresh[0], &records);
    assert_eq!(names(&fresh[0]), ["S1", "S2"]);
    assert!(fresh[0].members().iter().all(|m| !m.doubled));
}

#[test]
fn a_hostile_computer_cannot_stop_its_own_removal() {
    let (all, mut meshes) = group(3);
    let bad = &all[2];
    let mesh = meshes[2].id().to_owned();
    // As many additions, removals, switches and hub changes as it likes, at the highest numbers.
    let mut flood = vec![];
    for n in 0..200u8 {
        let mut member = Computer::new(10).member;
        member.end.server_id = format!("X{n}");
        flood.push(Record::Add {
            mesh: mesh.clone(),
            by: bad.id(),
            member: member.clone(),
            access: Access::On,
        });
        flood.push(Record::Remove {
            mesh: mesh.clone(),
            by: bad.id(),
            gone: member.id(),
            keep: vec!["ab".repeat(32); 20],
        });
    }
    for who in &all[..2] {
        for by in 0..40u64 {
            flood.push(Record::Switch {
                mesh: mesh.clone(),
                by: bad.id(),
                who: who.id(),
                n: u64::MAX - by,
                on: by % 2 == 0,
                after: BTreeMap::new(),
            });
        }
    }
    flood.push(Record::Hub {
        mesh: mesh.clone(),
        by: bad.id(),
        who: bad.id(),
        n: u64::MAX,
    });
    bad.tell(&mut meshes[2], &flood);
    settle(&mut meshes);
    assert_eq!(access(&meshes[0], &all[1]), Access::Off);
    let size = serde_json::to_vec(&meshes[0].bundle()).unwrap().len();
    assert!(size < crate::LIMIT / 4, "{size}");
    all[0].remove(&mut meshes[0], bad);
    settle(&mut meshes);
    assert!(!names(&meshes[1]).contains(&"S3"));
    // The hub it chose no longer counts, and its offs can be undone.
    assert_eq!(meshes[1].hub(), all[0].id());
    all[0].switch(&mut meshes[0], &all[1], true);
    assert_eq!(access(&meshes[0], &all[1]), Access::On);
}

#[test]
fn a_full_mesh_with_every_limit_used_up_still_takes_a_removal() {
    let (all, mut meshes) = group(3);
    let bad = &all[2];
    let mesh = meshes[2].id().to_owned();
    // Computers that add computers, until no more fit.
    let mut signers: Vec<Computer> = vec![];
    for n in 0..(MAX_ADDS + 20) {
        let mut new = Computer::new(20);
        new.member.end.server_id = format!("X{n}");
        let record = Record::Add {
            mesh: mesh.clone(),
            by: if n < 20 {
                bad.id()
            } else {
                signers[n % 20].id()
            },
            member: new.member.clone(),
            access: Access::On,
        };
        let by = if n < 20 { bad } else { &signers[n % 20] };
        let signed = by.bundle(&[record]);
        meshes[0].merge(&signed);
        signers.push(new);
    }
    assert!(meshes[0].crowded());
    // Each of them signs a removal of each of the first few, so far more than are read.
    for by in &signers[..20] {
        let records: Vec<_> = signers[..6]
            .iter()
            .map(|gone| Record::Remove {
                mesh: mesh.clone(),
                by: by.id(),
                gone: gone.id(),
                keep: vec![],
            })
            .collect();
        by.tell(&mut meshes[0], &records);
    }
    assert!(serde_json::to_vec(&meshes[0].bundle()).unwrap().len() < crate::LIMIT / 2);
    let records = vec![Record::Remove {
        mesh: mesh.clone(),
        by: all[1].id(),
        gone: bad.id(),
        keep: vec![],
    }];
    assert!(all[1].tell(&mut meshes[0], &records));
    assert_eq!(names(&meshes[0]), ["S1", "S2"]);
    assert!(!meshes[0].crowded());
    // Everything it used up is free again.
    assert!(meshes[0].bundle().records.len() < 8);
    let new = Computer::new(9);
    all[0].add(&mut meshes[0], &new, true);
    all[0].remove(&mut meshes[0], &new);
    let saved = serde_json::to_string(&meshes[0]).unwrap();
    assert_eq!(names(&serde_json::from_str(&saved).unwrap()), ["S1", "S2"]);
}

#[test]
fn a_removal_of_a_computer_nobody_added_is_ignored() {
    let (all, mut meshes) = group(2);
    let outside = Computer::new(7);
    let record = Record::Remove {
        mesh: meshes[0].id().into(),
        by: all[1].id(),
        gone: outside.id(),
        keep: vec![],
    };
    assert!(!all[1].tell(&mut meshes[0], &[record]));
    assert_eq!(meshes[0].removed().count(), 0);
}

#[test]
fn two_computers_that_remove_each_other_are_both_out_everywhere() {
    let (all, mut meshes) = group(4);
    all[0].remove(&mut meshes[0], &all[1]);
    all[1].remove(&mut meshes[1], &all[0]);
    settle(&mut meshes);
    assert_eq!(names(&meshes[2]), ["S3", "S4"]);
}

#[test]
fn an_off_switch_survives_changes_made_without_knowing_about_it() {
    // S1 turns S3 off and on again while S2, apart, turns it off once.
    let (all, mut meshes) = group(4);
    all[0].switch(&mut meshes[0], &all[2], false);
    all[0].switch(&mut meshes[0], &all[2], true);
    all[0].switch(&mut meshes[0], &all[2], false);
    all[0].switch(&mut meshes[0], &all[2], true);
    all[1].switch(&mut meshes[1], &all[2], false);
    settle(&mut meshes);
    assert_eq!(access(&meshes[3], &all[2]), Access::Off);
    // It also survives the removal of the computer that signed it, by one that hadn't heard.
    all[0].switch(&mut meshes[0], &all[2], true);
    settle(&mut meshes);
    assert_eq!(access(&meshes[3], &all[2]), Access::On);
    all[1].switch(&mut meshes[1], &all[2], false);
    all[0].remove(&mut meshes[0], &all[1]);
    settle(&mut meshes);
    assert_eq!(access(&meshes[3], &all[2]), Access::Off);
    all[3].switch(&mut meshes[3], &all[2], true);
    settle(&mut meshes);
    assert_eq!(access(&meshes[0], &all[2]), Access::On);
}

#[test]
fn a_computer_added_at_the_same_time_hears_of_every_change() {
    let (all, mut meshes) = group(3);
    let new = Computer::new(4);
    all[1].switch(&mut meshes[1], &all[2], false);
    all[1].remove(&mut meshes[1], &all[1]);
    all[0].add(&mut meshes[0], &new, true);
    meshes.push(Mesh::open(&meshes[0].bundle()).unwrap());
    settle(&mut meshes);
    assert_eq!(names(&meshes[3]), ["S1", "S3", "S4"]);
    assert_eq!(access(&meshes[3], &all[2]), Access::Off);
}

#[test]
fn a_computer_that_turned_itself_off_is_turned_on_only_there() {
    let (all, mut meshes) = group(3);
    all[1].switch(&mut meshes[1], &all[1], false);
    settle(&mut meshes);
    assert!(meshes[0].member(&all[1].id()).unwrap().off_by_itself);
    assert!(meshes[0]
        .switch(&all[0].id(), &all[1].id(), true, 0)
        .is_err());
    // Nor by an app that signs it anyway.
    let record = Record::Switch {
        mesh: meshes[0].id().into(),
        by: all[0].id(),
        who: all[1].id(),
        n: 9,
        on: true,
        after: BTreeMap::from([(all[1].id(), u64::MAX)]),
    };
    all[0].tell(&mut meshes[0], &[record]);
    assert_eq!(access(&meshes[0], &all[1]), Access::Off);
    all[1].switch(&mut meshes[1], &all[1], true);
    settle(&mut meshes);
    assert_eq!(access(&meshes[0], &all[1]), Access::On);
}

#[test]
fn the_switches_the_user_sees_on_stay_on_when_who_turned_them_on_is_removed() {
    let (all, mut meshes) = group(4);
    all[0].switch(&mut meshes[0], &all[3], false);
    settle(&mut meshes);
    all[1].switch(&mut meshes[1], &all[3], true);
    settle(&mut meshes);
    all[0].remove(&mut meshes[0], &all[1]);
    settle(&mut meshes);
    assert_eq!(access(&meshes[2], &all[3]), Access::On);
    // One that never saw it on takes the switch with it.
    all[2].switch(&mut meshes[2], &all[3], false);
    settle(&mut meshes);
    let apart = meshes[0].clone();
    all[2].switch(&mut meshes[2], &all[3], true);
    meshes[0] = apart;
    all[0].remove(&mut meshes[0], &all[2]);
    settle(&mut meshes);
    assert_eq!(access(&meshes[1], &all[3]), Access::Off);
}

#[test]
fn a_removed_computer_comes_back_only_with_a_new_place_and_stays_shut_until_turned_on() {
    let (mut all, mut meshes) = group(3);
    let old = all[1].id();
    all[0].remove(&mut meshes[0], &all[1]);
    // Its old place can't be used again, whoever adds it.
    let same = meshes[0]
        .add(&all[0].id(), all[1].member.clone(), true, 0)
        .unwrap();
    all[0].tell(&mut meshes[0], &same);
    assert_eq!(names(&meshes[0]), ["S1", "S3"]);
    all[1].again(2);
    assert_ne!(all[1].id(), old);
    let new = &all[1];
    all[0].add(&mut meshes[0], new, false);
    settle(&mut meshes);
    assert_eq!(names(&meshes[2]), ["S1", "S2", "S3"]);
    assert_eq!(access(&meshes[2], new), Access::Off);
    // What the old place signs still counts for nothing, though it is the same app and key.
    let record = Record::Switch {
        mesh: meshes[0].id().into(),
        by: old,
        who: new.id(),
        n: 5,
        on: true,
        after: BTreeMap::new(),
    };
    new.tell(&mut meshes[0], &[record]);
    assert_eq!(access(&meshes[0], new), Access::Off);
    all[0].switch(&mut meshes[0], &all[1], true);
    assert_eq!(access(&meshes[0], &all[1]), Access::On);
}

#[test]
fn adding_one_that_is_in_again_gives_it_a_new_place_and_keeps_older_links_as_they_were() {
    let (mut all, mut meshes) = group(3);
    let unset = Computer::new(4);
    all[0].add(&mut meshes[0], &unset, false);
    all.push(unset);
    let old = all[3].id();
    all[3].again(4);
    all[0].add(&mut meshes[0], &all[3], false);
    assert_eq!(access(&meshes[0], &all[3]), Access::Unset);
    assert!(meshes[0].member(&old).is_none());
    assert!(!meshes[0].members().iter().any(|m| m.doubled));
}

#[test]
fn a_damaged_file_is_refused_and_an_edited_message_changes_nothing() {
    let (all, mut meshes) = group(3);
    all[0].remove(&mut meshes[0], &all[1]);
    let good = meshes[0].bundle();
    assert!(Mesh::try_from(good.clone()).is_ok());
    for i in 0..good.records.len() {
        let mut bad = good.clone();
        bad.records[i].signature = STANDARD.encode([7; 70]);
        assert!(Mesh::try_from(bad).is_err(), "record {i}");
    }
    assert!(Mesh::try_from(Bundle::default()).is_err());
    // An address that isn't on Tailscale isn't dialled, whoever signs it.
    let mut away = Computer::new(6);
    away.member.end.address = "192.168.1.9:55001".parse().unwrap();
    assert!(meshes[0]
        .add(&all[0].id(), away.member.clone(), true, 0)
        .is_err());
    let record = Record::Add {
        mesh: meshes[0].id().into(),
        by: all[0].id(),
        member: away.member,
        access: Access::On,
    };
    assert!(!all[0].tell(&mut meshes[0], &[record]));
}

/// Random changes made while apart, heard in any order, end up the same everywhere.
#[test]
fn copies_that_heard_the_same_things_are_the_same() {
    let mut seed = 7u64;
    let mut pick = |n: usize| {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 33) as usize % n
    };
    for _ in 0..12 {
        let (mut all, mut meshes) = group(5);
        for step in 0..25 {
            let (i, j) = (pick(5), pick(all.len()));
            let me = all[i].id();
            if meshes[i].member(&me).is_none() {
                continue;
            }
            match pick(7) {
                0 => {
                    if let Ok(records) = meshes[i].remove(&me, all[j].server(), 0) {
                        all[i].tell(&mut meshes[i], &records);
                    }
                }
                1 => {
                    let new = Computer::new(10 + step);
                    if let Ok(records) = meshes[i].add(&me, new.member.clone(), pick(2) == 0, 0) {
                        all[i].tell(&mut meshes[i], &records);
                        all.push(new);
                    }
                }
                2 | 3 => {
                    let who = all[j].id();
                    if let Ok(record) = meshes[i].switch(&me, &who, pick(2) == 0, 0) {
                        all[i].tell(&mut meshes[i], &[record]);
                    }
                }
                4 => {
                    let who = all[j].id();
                    if let Ok(record) = meshes[i].use_hub(&me, &who, 0) {
                        all[i].tell(&mut meshes[i], &[record]);
                    }
                }
                _ => {
                    let offered = meshes[pick(5)].bundle();
                    meshes[i].merge(&offered);
                }
            }
        }
        settle(&mut meshes);
    }
}

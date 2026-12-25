use super::*;
use crate::Identity;
use ring::{
    rand::SystemRandom,
    signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_ASN1_SIGNING},
};

/// A computer with its own app: a link certificate and an owner key.
pub(crate) struct Computer {
    pub(crate) member: Member,
    key: EcdsaKeyPair,
}

impl Computer {
    pub(crate) fn new(n: u8) -> Self {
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
    pub(crate) fn id(&self) -> MemberId {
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
        let payload = Record::signing_payload(&body);
        self.sign_as(body, &payload)
    }
    pub(crate) fn sign_as(&self, body: String, payload: &[u8]) -> Signed {
        let signature = self.key.sign(&SystemRandom::new(), payload).unwrap();
        Signed {
            body,
            signature: STANDARD.encode(signature),
        }
    }
    pub(crate) fn bundle(&self, records: &[Record]) -> Bundle {
        Bundle {
            records: records.iter().map(|r| self.sign(r)).collect(),
        }
    }
    fn tell(&self, mesh: &mut Mesh, records: &[Record]) -> bool {
        mesh.merge(&self.bundle(records))
    }
    pub(crate) fn add(&self, mesh: &mut Mesh, new: &Computer, on: bool) {
        let records = mesh.add(&self.id(), new.member.clone(), on, 0).unwrap();
        assert!(self.tell(mesh, &records));
    }
    pub(crate) fn remove(&self, mesh: &mut Mesh, gone: &Computer) {
        let records = mesh.remove(&self.id(), &gone.id(), 0).unwrap();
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
    for n in 0..60u8 {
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
                after: BTreeSet::new(),
                nonce: 0,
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

/// Computers that add computers, all let in through `bad`.
fn strangers(mesh: &mut Mesh, bad: &Computer, count: usize) -> Vec<Computer> {
    let mut out: Vec<Computer> = vec![];
    for n in 0..count {
        let mut new = Computer::new(20);
        new.member.end.server_id = format!("X{n}");
        let by = if n < 20 { bad } else { &out[n % 20] };
        let record = Record::Add {
            mesh: mesh.id().into(),
            by: by.id(),
            member: new.member.clone(),
            access: Access::On,
        };
        let signed = by.bundle(&[record]);
        mesh.merge(&signed);
        out.push(new);
    }
    out
}

#[test]
fn a_crowd_goes_with_the_computer_that_brought_it() {
    let (all, mut meshes) = group(3);
    let crowd = strangers(&mut meshes[0], &all[2], MAX_OPEN + 20);
    assert!(meshes[0].crowded() && !meshes[0].full());
    // They all turn the others off, and each other out.
    for by in &crowd[..20] {
        let mut records: Vec<_> = crowd[20..24]
            .iter()
            .map(|x| remove(&meshes[0], by, x, &[]))
            .collect();
        records.push(meshes[0].switch(&by.id(), &all[1].id(), false, 0).unwrap());
        by.tell(&mut meshes[0], &records);
    }
    all[1].remove(&mut meshes[0], &all[2]);
    assert_eq!(names(&meshes[0]), ["S1", "S2"]);
    assert!(!meshes[0].crowded());
    settle(&mut meshes);
    let new = Computer::new(9);
    all[0].add(&mut meshes[0], &new, true);
    assert_eq!(names(&meshes[0]), ["S1", "S2", "S9"]);
}

#[test]
fn a_mesh_without_room_for_more_history_is_off_for_good() {
    for by_removals in [false, true] {
        let (all, mut meshes) = group(3);
        let bad = &all[2];
        let count = if by_removals {
            MAX_ADDS - 2
        } else {
            MAX_ADDS + 9
        };
        let crowd = strangers(&mut meshes[0], bad, count);
        if by_removals {
            assert!(!meshes[0].full());
            for by in &crowd[..20] {
                let records: Vec<_> = crowd[20..40]
                    .iter()
                    .map(|x| remove(&meshes[0], by, x, &[]))
                    .collect();
                by.tell(&mut meshes[0], &records);
            }
        }
        assert!(meshes[0].full());
        // One that already knew S3 is out hears of the flood; one that hadn't stays full too.
        all[0].remove(&mut meshes[1], bad);
        settle(&mut meshes);
        for mesh in &meshes {
            assert!(mesh.full() && mesh.members().iter().all(|m| m.access == Access::Off));
        }
        assert!(meshes[1]
            .switch(&all[0].id(), &all[1].id(), true, 0)
            .is_err());
        assert!(meshes[1].remove(&all[0].id(), &all[1].id(), 0).is_err());
        let size = serde_json::to_vec(&meshes[0].bundle()).unwrap().len();
        assert!(size < crate::LIMIT / 2, "{size}");
    }
}

/// A removal as any program could write it.
fn remove(mesh: &Mesh, by: &Computer, gone: &Computer, keep: &[&Computer]) -> Record {
    Record::Remove {
        mesh: mesh.id().into(),
        by: by.id(),
        gone: gone.id(),
        keep: keep.iter().map(|c| c.id()).collect(),
    }
}

/// The most a copy can hold, as it is sent. Nothing that isn't written the usual way is taken.
#[test]
fn everything_a_copy_can_hold_fits_in_one_message() {
    let (all, mut meshes) = group(2);
    let mesh = &mut meshes[0];
    let ids = |n: usize| (0..n).map(|i| format!("{i:064}")).collect::<Vec<_>>();
    let sent = |record: &Record| {
        let body = record.body().unwrap();
        assert!(Held::parse(&Signed {
            body: body.clone(),
            signature: String::new()
        })
        .is_some());
        let signature = "x".repeat(128);
        serde_json::to_vec(&Signed { body, signature })
            .unwrap()
            .len()
            + 1
    };
    let mut off = mesh
        .switch(&all[0].id(), &all[1].id(), false, u64::MAX)
        .unwrap();
    let mut on = off.clone();
    for (record, names) in [(&mut off, 0), (&mut on, MAX_SWITCHERS + 1)] {
        if let Record::Switch {
            on, after, nonce, ..
        } = record
        {
            *on = names > 0;
            *after = ids(names).into_iter().collect();
            *nonce = u64::MAX;
        }
    }
    let mut out = remove(mesh, &all[0], &all[1], &[]);
    if let Record::Remove { keep, .. } = &mut out {
        *keep = ids(MAX_ADDS);
    }
    let hub = mesh.use_hub(&all[0].id(), &all[1].id(), u64::MAX).unwrap();
    let everyone = MAX_ADDS + 2;
    let most = everyone * 2 * MAX_ADD_BODY
        + (MAX_REMOVALS + 1) * sent(&out)
        + everyone * (MAX_SWITCHERS + 1) * (sent(&on) + sent(&off))
        + everyone * sent(&hub);
    assert!(most < crate::LIMIT * 3 / 4, "{most}");
    let records = everyone * (2 * (MAX_SWITCHERS + 1) + 2) + MAX_REMOVALS + 1;
    assert!(records <= MAX_OFFERED);

    // Padded, with a field of its own, or with something else where an id belongs.
    let body = hub.body().unwrap();
    let mut odd = hub.clone();
    if let Record::Hub { who, .. } = &mut odd {
        *who = "\n".repeat(64);
    }
    for body in [
        format!("{body}\n"),
        body.replace("\"n\":", "\"x\":1,\"n\":"),
        odd.body().unwrap(),
    ] {
        assert!(Held::parse(&Signed {
            body,
            signature: String::new()
        })
        .is_none());
    }
}

#[test]
fn an_on_cannot_undo_offs_that_come_later() {
    let (all, mut meshes) = group(3);
    let bad = &all[2];
    // S3 names every off there is, for itself and for S2, before anyone turned them off.
    for who in [&all[1], bad] {
        let mut on = meshes[0]
            .switch(&bad.id(), &who.id(), true, u64::MAX)
            .unwrap();
        if let Record::Switch { after, .. } = &mut on {
            *after = meshes[0].held.keys().cloned().collect();
        }
        assert!(bad.tell(&mut meshes[0], &[on]));
        all[0].switch(&mut meshes[0], who, false);
        assert_eq!(access(&meshes[0], who), Access::Off);
    }
}

#[test]
fn a_removed_computer_stays_out_when_its_remover_goes_too() {
    // S2 added S4, S4 removed S3 and turned S5 off, then left, and S1 removed S2.
    let (all, mut meshes) = group(3);
    let mesh = &mut meshes[0];
    let (s4, s5) = (Computer::new(4), Computer::new(5));
    all[1].add(mesh, &s4, true);
    all[0].add(mesh, &s5, true);
    s4.remove(mesh, &all[2]);
    s4.switch(mesh, &s5, false);
    s4.remove(mesh, &s4);
    all[0].remove(mesh, &all[1]);
    assert_eq!(names(mesh), ["S1", "S5"]);
    assert_eq!(access(mesh, &s5), Access::Off);
    // The same when who removed the one that let S4 in had never heard of S4.
    let (all, mut meshes) = group(3);
    let s4 = Computer::new(4);
    all[0].add(&mut meshes[0], &s4, true);
    s4.remove(&mut meshes[0], &all[2]);
    all[1].remove(&mut meshes[1], &all[0]);
    settle(&mut meshes);
    assert_eq!(names(&meshes[0]), ["S2"]);
}

#[test]
fn no_later_removal_takes_an_earlier_one_back() {
    let everyone = |all: &[Computer]| all.iter().map(Computer::id).collect::<Vec<_>>();
    // S2 is removed. Then itself, or another one, removes the founder in ways that leave its own
    // signer out, once or many times over.
    for signer in [1, 2] {
        for times in [1, 5] {
            let (all, mut meshes) = group(4);
            let old = meshes[3].bundle();
            all[0].remove(&mut meshes[0], &all[1]);
            for n in 0..times {
                let mut record = remove(&meshes[0], &all[signer], &all[0], &[&all[3]]);
                if let Record::Remove { keep, .. } = &mut record {
                    if times > 1 {
                        *keep = everyone(&all);
                        keep.push(format!("{n:064}"));
                    }
                }
                all[signer].tell(&mut meshes[0], &[record]);
            }
            meshes[0].merge(&old);
            settle(&mut meshes);
            for mesh in &meshes {
                assert!(!names(mesh).contains(&"S2") && !names(mesh).contains(&"S1"));
                assert!(names(mesh).contains(&"S4"));
            }
        }
    }
    // Two that never heard of each other remove the one that let both in.
    let (all, meshes) = group(2);
    let (a, b) = (Computer::new(5), Computer::new(6));
    let (mut with_a, mut with_b) = (meshes[0].clone(), meshes[0].clone());
    all[0].add(&mut with_a, &a, true);
    all[0].add(&mut with_b, &b, true);
    a.remove(&mut with_a, &all[0]);
    b.remove(&mut with_b, &all[0]);
    let mut copies = [with_a, with_b];
    settle(&mut copies);
    assert_eq!(names(&copies[0]), ["S2"]);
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
        after: meshes[0].held.keys().take(MAX_SWITCHERS).cloned().collect(),
        nonce: 0,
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
        after: BTreeSet::new(),
        nonce: 0,
    };
    new.tell(&mut meshes[0], &[record]);
    assert_eq!(access(&meshes[0], new), Access::Off);
    all[0].switch(&mut meshes[0], &all[1], true);
    assert_eq!(access(&meshes[0], &all[1]), Access::On);
}

/// Somebody claims to be S2, which once turned itself off and on again. Taking the claim out works
/// from any computer, and S2 stays on.
#[test]
fn taking_out_a_computer_that_claims_to_be_another_leaves_the_real_one_on() {
    let (all, mut meshes) = group(4);
    all[1].switch(&mut meshes[1], &all[1], false);
    all[1].switch(&mut meshes[1], &all[1], true);
    let fake = Computer::new(2);
    let claim = Record::Add {
        mesh: meshes[2].id().into(),
        by: all[2].id(),
        member: fake.member.clone(),
        access: Access::On,
    };
    all[2].tell(&mut meshes[2], &[claim]);
    settle(&mut meshes);
    assert!(meshes[3].member(&fake.id()).unwrap().doubled);
    all[3].remove(&mut meshes[3], &fake);
    settle(&mut meshes);
    let real = meshes[0].member(&all[1].id()).unwrap();
    assert!(!real.doubled && real.access == Access::On);
}

/// An addition from a copy that hadn't heard of the removal, whether it was made before or after
/// it, turns nothing on. One made knowing of it does.
#[test]
fn a_late_addition_does_not_take_a_removal_back() {
    for on in [true, false] {
        let (mut all, mut meshes) = group(4);
        // S3, apart, lets S2 in anew. Without knowing, S1 removes S2.
        let mut apart = meshes[2].clone();
        all[0].remove(&mut meshes[0], &all[1]);
        all[1].again(2);
        all[2].add(&mut apart, &all[1], on);
        let expected = if on { Access::On } else { Access::Unset };
        assert_eq!(access(&apart, &all[1]), expected);
        // Nor does turning it on there count, as long as S3 hasn't heard.
        all[2].switch(&mut apart, &all[1], true);
        meshes[2] = apart;
        settle(&mut meshes);
        for mesh in &meshes {
            assert_eq!(access(mesh, &all[1]), Access::Off);
            assert!(!mesh.member(&all[1].id()).unwrap().off_by_itself);
        }
        // Now S3 knows, and means it.
        all[2].switch(&mut meshes[2], &all[1], true);
        settle(&mut meshes);
        assert_eq!(access(&meshes[0], &all[1]), Access::On);
        // Another removal is news again, also for who turned it on.
        let mut apart = meshes[3].clone();
        all[0].remove(&mut meshes[0], &all[1]);
        all[1].again(2);
        all[3].add(&mut apart, &all[1], true);
        meshes[3] = apart;
        settle(&mut meshes);
        assert_eq!(access(&meshes[1], &all[1]), Access::Off);
    }
}

#[test]
fn adding_a_removed_computer_on_purpose_turns_it_on_everywhere_and_it_stays_on() {
    let (mut all, mut meshes) = group(4);
    // More often than an on can name offs.
    for _ in 0..MAX_SWITCHERS + 4 {
        all[0].remove(&mut meshes[0], &all[1]);
        settle(&mut meshes);
        all[1].again(2);
        all[2].add(&mut meshes[2], &all[1], true);
        settle(&mut meshes);
        assert_eq!(access(&meshes[3], &all[1]), Access::On);
    }
    // Also when the one that added it is removed.
    all[0].remove(&mut meshes[0], &all[2]);
    settle(&mut meshes);
    assert_eq!(access(&meshes[3], &all[1]), Access::On);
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

/// Random changes made while apart, by computers added meanwhile and by one that signs what it
/// likes, end up the same everywhere. Nobody who was removed is in, and no off is lost.
#[test]
fn whatever_happens_the_copies_agree_and_a_removal_stands() {
    let mut seed = 7u64;
    let mut pick = |n: usize| {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 33) as usize % n
    };
    for run in 0..40 {
        let hostile = run % 2 == 1;
        let (mut all, mut meshes) = group(4);
        let mut gone = BTreeSet::new();
        // Offs of each computer, and the last on somebody signed for it.
        let mut offs: Vec<(MemberId, Signed)> = vec![];
        let mut ons: Vec<(MemberId, Record)> = vec![];
        for step in 0..30 {
            let (i, j) = (pick(meshes.len()), pick(all.len()));
            let (me, who) = (all[i].id(), all[j].id());
            let evil = hostile && i == 3;
            let records = match pick(7) {
                0 if evil => {
                    let keep: Vec<_> = all.iter().filter(|_| pick(2) == 0).collect();
                    Ok(vec![remove(&meshes[i], &all[i], &all[j], &keep)])
                }
                0 => meshes[i].remove(&me, &who, 0),
                1 if all.len() < 10 => {
                    let new = Computer::new(10 + step);
                    let on = pick(2) == 0;
                    let Ok(records) = meshes[i].add(&me, new.member.clone(), on, 0) else {
                        continue;
                    };
                    all[i].tell(&mut meshes[i], &records);
                    if meshes[i].member(&new.id()).is_some() {
                        let copy = Mesh::open(&meshes[i].bundle()).unwrap();
                        meshes.push(copy);
                        all.push(new);
                    }
                    continue;
                }
                2 | 3 => meshes[i]
                    .switch(&me, &who, pick(2) == 0, 0)
                    .map(|record| vec![record]),
                4 => meshes[i].use_hub(&me, &who, 0).map(|record| vec![record]),
                _ => {
                    let offered = meshes[pick(meshes.len())].bundle();
                    meshes[i].merge(&offered);
                    continue;
                }
            };
            for record in records.unwrap_or_default() {
                let signed = all[i].sign(&record);
                meshes[i].merge(&Bundle {
                    records: vec![signed.clone()],
                });
                if !meshes[i].holds(&signed) {
                    continue;
                }
                match &record {
                    Record::Remove { gone: g, .. } => {
                        gone.insert(g.clone());
                    }
                    Record::Switch { who, on: false, .. } => offs.push((who.clone(), signed)),
                    Record::Switch { who, .. } => ons.push((who.clone(), record.clone())),
                    _ => {}
                }
            }
        }
        settle(&mut meshes);
        let mesh = &meshes[0];
        assert!(!mesh.full());
        assert!(gone.iter().all(|id| mesh.member(id).is_none()), "run {run}");
        for (who, off) in offs {
            let undone = ons.iter().any(|(w, on)| {
                matches!(on, Record::Switch { after, .. }
                    if *w == who && after.contains(&off.id()))
            });
            let still = mesh.member(&who).map(|m| m.access);
            assert!(
                undone || still.is_none_or(|a| a == Access::Off),
                "run {run}"
            );
        }
    }
}

use super::*;
use crate::Identity;
use ring::{
    rand::SystemRandom,
    signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_ASN1_SIGNING},
};

/// A computer with its own app: a link certificate and an owner key.
struct Computer {
    end: End,
    key: EcdsaKeyPair,
}

impl Computer {
    fn new(n: u8) -> Self {
        let rng = SystemRandom::new();
        let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &rng).unwrap();
        Self {
            end: end(n),
            key: EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, pkcs8.as_ref(), &rng)
                .unwrap(),
        }
    }
    fn owner(&self) -> String {
        STANDARD.encode(self.key.public_key().as_ref())
    }
    fn member(&self) -> Member {
        Member {
            end: self.end.clone(),
            owner_key: Some(self.owner()),
            access: Switch::default(),
        }
    }
    fn sign(&self, payload: Vec<u8>, body: String) -> Signed {
        let signature = self.key.sign(&SystemRandom::new(), &payload).unwrap();
        Signed {
            body,
            signer: self.owner(),
            signature: STANDARD.encode(signature),
        }
    }
    fn list(&self, roster: &Roster) -> Signed {
        let body = roster.body().unwrap();
        self.sign(Roster::signing_payload(&body), body)
    }
    fn remove(&self, mesh: &mut Mesh, server_id: &str) {
        let hub = mesh
            .members()
            .into_iter()
            .find(|m| m.end.server_id != server_id)
            .unwrap()
            .end
            .server_id;
        let next = mesh
            .current()
            .unwrap()
            .without_member(server_id, &hub)
            .unwrap();
        let removal = mesh
            .removal(server_id, &next.body().unwrap(), &self.owner())
            .unwrap()
            .body()
            .unwrap();
        let bundle = Bundle {
            log: vec![self.list(&next)],
            removals: vec![self.sign(Removal::signing_payload(&removal), removal)],
        };
        assert!(mesh.merge(&bundle).changed);
    }
    fn change(&self, mesh: &mut Mesh, edit: impl FnOnce(Roster) -> Roster) {
        let next = self.list(&edit(mesh.current().unwrap()));
        assert!(mesh.merge(&lists([next])).changed);
    }
}

fn end(n: u8) -> End {
    Identity::new(
        format!("S{n}"),
        format!("Computer {n}"),
        format!("100.70.0.{n}:58752").parse().unwrap(),
    )
    .unwrap()
    .public
}

fn lists(log: impl IntoIterator<Item = Signed>) -> Bundle {
    Bundle {
        log: log.into_iter().collect(),
        removals: vec![],
    }
}

fn names(mesh: &Mesh) -> Vec<String> {
    let mut names: Vec<_> = mesh
        .members()
        .into_iter()
        .map(|m| m.end.server_id)
        .collect();
    names.sort();
    names
}

/// Computers 1..=n, all added by computer 1, each with its own copy.
fn group(n: u8) -> (Vec<Computer>, Vec<Mesh>) {
    let computers: Vec<_> = (1..=n).map(Computer::new).collect();
    let first = &computers[0];
    let start = first.list(&Roster::start([7; 32], first.member()));
    let mut meshes = vec![Mesh::join(&lists([start]), &first.end).unwrap()];
    for new in &computers[1..] {
        first.change(&mut meshes[0], |r| r.with_member(new.member()).unwrap());
        let joined = Mesh::join(meshes[0].bundle(), &new.end).unwrap();
        meshes.push(joined);
    }
    settle(&mut meshes);
    (computers, meshes)
}

fn settle(meshes: &mut [Mesh]) {
    for _ in 0..3 {
        for from in 0..meshes.len() {
            let bundle = meshes[from].bundle().clone();
            for mesh in meshes.iter_mut() {
                mesh.merge(&bundle);
                mesh.verify().unwrap();
            }
        }
    }
}

#[test]
fn one_approval_reaches_every_computer_and_links_every_two() {
    let (computers, meshes) = group(4);
    for mesh in &meshes {
        assert_eq!(names(mesh), ["S1", "S2", "S3", "S4"]);
        assert_eq!(mesh.version(), meshes[0].version());
        assert!(mesh
            .members()
            .iter()
            .all(|m| Access::from(m.access) == Access::Unset));
    }
    // Both sides work out the same link, whatever order they name the ends in.
    let (b, d) = (&computers[1].end, &computers[3].end);
    let link = meshes[1].link(b, d);
    assert!(link == meshes[3].link(d, b));
    link.validate().unwrap();
    assert_eq!(link.hub, computers[0].end.address);
    assert!(meshes[1].has_backup(b, d) && !meshes[1].has_backup(b, &computers[0].end));
    assert!(meshes[0].link_ends(&link.id).is_some());
}

#[test]
fn only_an_owner_on_the_list_can_change_it() {
    let (computers, mut meshes) = group(2);
    let stranger = Computer::new(9);
    let mut wider = meshes[1].current().unwrap();
    wider = wider.with_member(stranger.member()).unwrap();
    assert!(!meshes[1].merge(&lists([stranger.list(&wider)])).changed);

    let mut edited = computers[0].list(&wider);
    edited.body = edited.body.replace("Computer 9", "Computer 8");
    assert!(!meshes[1].merge(&lists([edited])).changed);

    // A list of another mesh, signed by the right owner, changes nothing either.
    wider.mesh = [8; 32];
    assert!(!meshes[1].merge(&lists([computers[0].list(&wider)])).changed);
    assert_eq!(names(&meshes[1]), ["S1", "S2"]);

    // A list signature can't be used as a removal.
    let body = Removal {
        mesh: [7; 32],
        end: computers[1].end.clone(),
        seen: vec![],
    }
    .body()
    .unwrap();
    let crossed = computers[0].sign(Roster::signing_payload(&body), body);
    let bundle = Bundle {
        log: vec![],
        removals: vec![crossed],
    };
    assert!(!meshes[0].merge(&bundle).changed);
}

#[test]
fn a_removal_reaches_a_computer_that_was_away_and_beats_a_newer_list() {
    let (computers, mut meshes) = group(4);
    // Computer 4 is away while 2 removes 3, and 1, which hasn't heard, makes two newer changes.
    computers[1].remove(&mut meshes[1], "S3");
    computers[0].change(&mut meshes[0], |r| r.with_hub("S2").unwrap());
    computers[0].change(&mut meshes[0], |r| r.with_hub("S3").unwrap());
    settle(&mut meshes);
    for mesh in &meshes {
        assert_eq!(names(mesh), ["S1", "S2", "S4"]);
        assert_eq!(mesh.version(), meshes[0].version());
        assert!(mesh.is_removed(&computers[2].end));
    }
    // The hub was the removed computer: nothing goes through it.
    assert!(!meshes[0].has_backup(&computers[0].end, &computers[1].end));
}

#[test]
fn the_computer_that_added_everyone_can_be_removed() {
    let (computers, mut meshes) = group(4);
    computers[2].remove(&mut meshes[2], "S1");
    settle(&mut meshes);
    for mesh in &meshes {
        assert_eq!(names(mesh), ["S2", "S3", "S4"]);
        assert!(!mesh.may_sign(&computers[0].owner()));
    }
    // Its key is worth nothing afterwards.
    let mut back = meshes[1].roster();
    back.epoch += 50;
    let list = computers[0].list(&back.with_member(computers[0].member()).unwrap());
    assert!(!meshes[1].merge(&lists([list])).changed);
}

#[test]
fn a_removed_computer_cannot_leave_another_one_behind() {
    let (computers, mut meshes) = group(3);
    let planted = Computer::new(9);
    // Computer 3 hasn't heard that 1 was removed, and takes 1's planted computer, which signs too.
    computers[1].remove(&mut meshes[1], "S1");
    computers[0].change(&mut meshes[2], |r| r.with_member(planted.member()).unwrap());
    planted.change(&mut meshes[2], |r| r.with_access("S3", true).unwrap());
    assert_eq!(names(&meshes[2]), ["S1", "S2", "S3", "S9"]);
    let (left, right) = meshes.split_at_mut(2);
    right[0].merge(left[1].bundle());
    left[1].merge(right[0].bundle());
    for mesh in [&left[1], &right[0]] {
        assert_eq!(names(mesh), ["S2", "S3"]);
        assert_eq!(
            Access::from(mesh.member("S3").unwrap().access),
            Access::Unset
        );
        mesh.verify().unwrap();
    }
}

#[test]
fn two_computers_that_remove_each_other_are_both_out_everywhere() {
    let (computers, mut meshes) = group(4);
    computers[0].remove(&mut meshes[0], "S2");
    computers[1].remove(&mut meshes[1], "S1");
    let (one, two) = (meshes[0].bundle().clone(), meshes[1].bundle().clone());
    meshes[2].merge(&one);
    meshes[2].merge(&two);
    meshes[3].merge(&two);
    meshes[3].merge(&one);
    assert_eq!(names(&meshes[2]), ["S3", "S4"]);
    assert_eq!(names(&meshes[3]), ["S3", "S4"]);
}

#[test]
fn an_off_switch_survives_a_change_made_without_knowing_about_it() {
    let (computers, mut meshes) = group(3);
    computers[0].change(&mut meshes[0], |r| r.with_access("S3", true).unwrap());
    settle(&mut meshes);
    computers[2].change(&mut meshes[2], |r| r.with_access("S3", false).unwrap());
    computers[0].change(&mut meshes[0], |r| r.with_hub("S2").unwrap());
    computers[0].change(&mut meshes[0], |r| r.with_hub("S1").unwrap());
    settle(&mut meshes);
    for mesh in &meshes {
        assert_eq!(Access::from(mesh.member("S3").unwrap().access), Access::Off);
    }
    // Turned on by someone who saw it off, it's on again.
    computers[1].change(&mut meshes[1], |r| r.with_access("S3", true).unwrap());
    settle(&mut meshes);
    assert_eq!(
        Access::from(meshes[0].member("S3").unwrap().access),
        Access::On
    );
}

#[test]
fn a_removed_computer_can_be_added_again_with_a_new_identity() {
    let (computers, mut meshes) = group(3);
    computers[0].remove(&mut meshes[0], "S3");
    settle(&mut meshes[..2]);
    let again = Computer {
        end: end(3),
        key: Computer::new(3).key,
    };
    let mut member = again.member();
    // The same app, so the same owner key as before.
    member.owner_key = Some(computers[2].owner());
    computers[1].change(&mut meshes[1], |r| r.with_member(member).unwrap());
    let mut rejoined = Mesh::join(meshes[1].bundle(), &again.end).unwrap();
    computers[2].change(&mut rejoined, |r| r.with_hub("S3").unwrap());
    meshes[0].merge(rejoined.bundle());
    assert_eq!(names(&meshes[0]), ["S1", "S2", "S3"]);
    assert_eq!(meshes[0].roster().hub, "S3");
    assert!(meshes[0].is_removed(&computers[2].end) && !meshes[0].is_removed(&again.end));
    // The old identity can't be used to join.
    assert!(Mesh::join(meshes[0].bundle(), &computers[2].end).is_err());
}

#[test]
fn a_computer_can_leave_and_the_rest_carry_on() {
    let (computers, mut meshes) = group(3);
    computers[0].remove(&mut meshes[0], "S1");
    settle(&mut meshes);
    assert_eq!(names(&meshes[1]), ["S2", "S3"]);
    computers[2].change(&mut meshes[2], |r| r.with_hub("S3").unwrap());
    settle(&mut meshes);
    assert_eq!(meshes[1].roster().hub, "S3");
}

#[test]
fn a_long_history_stays_small_and_still_reaches_a_computer_that_was_away() {
    let (computers, mut meshes) = group(3);
    computers[1].change(&mut meshes[1], |r| r.with_access("S2", false).unwrap());
    let off = meshes[1].bundle().clone();
    meshes[0].merge(&off);
    for turn in 0..150 {
        let hub = if turn % 2 == 0 { "S2" } else { "S1" };
        computers[0].change(&mut meshes[0], |r| r.with_hub(hub).unwrap());
    }
    assert!(meshes[0].bundle().log.len() <= KEEP_LOG);
    settle(&mut meshes);
    assert_eq!(meshes[2].version(), meshes[0].version());
    assert_eq!(
        Access::from(meshes[2].member("S2").unwrap().access),
        Access::Off
    );
}

#[test]
fn an_edited_file_is_refused() {
    let (computers, meshes) = group(2);
    let stranger = Computer::new(9);
    let mut broken = meshes[0].clone();
    let wider = meshes[0]
        .current()
        .unwrap()
        .with_member(stranger.member())
        .unwrap();
    broken.bundle.log.push(stranger.list(&wider));
    assert!(broken.verify().is_err());
    broken = meshes[0].clone();
    broken.bundle.log.push(computers[0].list(&wider));
    broken.verify().unwrap();
}

#[test]
fn lists_with_doubled_computers_or_no_hub_are_refused() {
    let (computers, meshes) = group(2);
    let current = meshes[0].current().unwrap();
    assert!(current.with_member(computers[1].member()).is_err());
    assert!(current.with_hub("S9").is_err());
    assert!(current.without_member("S1", "S1").is_err());
    let mut same_address = Computer::new(5).member();
    same_address.end.address = computers[0].end.address;
    assert!(current.with_member(same_address).is_err());
}

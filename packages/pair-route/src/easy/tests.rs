use super::*;
use crate::{
    mesh::{tests::Computer, Access},
    Identity,
};

fn rule(who: &Computer, rules: &Rules, mesh: &Mesh, on: bool) -> Rules {
    let rule = rules.set(mesh, &who.id(), on, 0).unwrap();
    let body = rule.body().unwrap();
    let payload = Rule::signing_payload(&body);
    Rules::one(who.sign_as(body, &payload))
}

fn two() -> (Computer, Computer, Mesh) {
    let (a, b) = (Computer::new(1), Computer::new(2));
    let start = Mesh::start(a.member.clone(), Access::On);
    let mut mesh = Mesh::open(&a.bundle(&[start])).unwrap();
    a.add(&mut mesh, &b, true);
    (a, b, mesh)
}

#[test]
fn an_old_on_never_undoes_a_newer_off() {
    let (a, b, mesh) = two();
    let mut rules = Rules::default();
    assert!(rules.allow(&mesh));
    let first_off = rule(&a, &rules, &mesh, false);
    assert!(rules.merge(&first_off, &mesh) && !rules.allow(&mesh));
    let on = rule(&b, &rules, &mesh, true);
    assert!(rules.merge(&on, &mesh) && rules.allow(&mesh));
    let off = rule(&a, &rules, &mesh, false);
    assert!(rules.merge(&off, &mesh) && !rules.allow(&mesh));
    // Both come back late, in any order.
    assert!(!rules.merge(&on, &mesh) && !rules.merge(&first_off, &mesh));
    let mut other = off.clone();
    other.merge(&on, &mesh);
    assert!(!other.allow(&mesh) && other == rules);
}

#[test]
fn only_a_computer_that_is_in_turns_it_on() {
    let (a, b, mut mesh) = two();
    let mut rules = Rules::default();
    rules.merge(&rule(&a, &rules, &mesh, false), &mesh);
    let mut forged = rule(&b, &rules, &mesh, true);
    // Signed by a computer nobody let in, under b's name.
    let on = forged.on.as_mut().unwrap();
    let payload = Rule::signing_payload(&on.body);
    *on = Computer::new(3).sign_as(on.body.clone(), &payload);
    assert!(!rules.merge(&forged, &mesh) && !rules.allow(&mesh));
    // A record's signature isn't one for this.
    rules.merge(&rule(&b, &rules, &mesh, true), &mesh);
    assert!(rules.allow(&mesh));
    // The computer that turned it on is taken out: the off before it counts again.
    let late = rule(&b, &rules, &mesh, true);
    a.remove(&mut mesh, &b);
    assert!(!rules.allow(&mesh));
    assert!(!{ rules.merge(&late, &mesh) && rules.allow(&mesh) });
}

#[test]
fn a_door_counts_only_from_its_own_computer_and_never_goes_back() {
    let (a, mut b, _) = two();
    let me = Identity::new("S2".into(), "B".into(), "100.70.0.2:55001".parse().unwrap()).unwrap();
    b.member.end = me.public.clone();
    let start = Mesh::start(a.member.clone(), Access::On);
    let mut mesh = Mesh::open(&a.bundle(&[start])).unwrap();
    a.add(&mut mesh, &b, true);
    let door = |n| Door {
        address: format!("tc{}", "A".repeat(40)),
        port: 40_000,
        keys: vec![format!("nodekey:{}", "0a".repeat(32))],
        tailscale: None,
        n,
    };
    let of_b = |n| Doors::one(b.id(), SignedDoor::new(&me, &door(n)).unwrap());
    let mut doors = Doors::default();
    assert!(doors.merge(&of_b(2), &mesh));
    assert!(!doors.merge(&of_b(1), &mesh));
    assert_eq!(doors.get(&b.id()).unwrap().n, 2);
    let other = Identity::new("S2".into(), "B".into(), me.public.address).unwrap();
    let forged = Doors::one(b.id(), SignedDoor::new(&other, &door(9)).unwrap());
    assert!(!doors.merge(&forged, &mesh));
    for bad in ["--allow=x", "tc.example.com", "tcAAAAAAAAAAAAAAAAAA --x"] {
        let door = Door {
            address: bad.into(),
            ..door(9)
        };
        assert!(SignedDoor::new(&me, &door).is_err());
    }
}

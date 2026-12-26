use super::*;
use crate::mesh::{tests::Computer, Access};

fn two() -> (Computer, Computer, Mesh) {
    let (a, b) = (Computer::new(1), Computer::new(2));
    let start = Mesh::start(a.member.clone(), Access::On);
    let mut mesh = Mesh::open(&a.bundle(&[start])).unwrap();
    a.add(&mut mesh, &b, true);
    (a, b, mesh)
}

fn key(phone: &Computer) -> String {
    phone.member.owner_key.clone().unwrap()
}

fn card(phone: &Computer, signer: &Computer, name: &str) -> Signed {
    let card = Card {
        device_key: key(phone),
        name: name.into(),
        platform: "ios".into(),
        ssh_key: "ssh-ed25519 AAAA phone".into(),
        easy_key: None,
        approver_key: None,
        n: 1,
    };
    let body = serde_json::to_string(&card).unwrap();
    let payload = Card::signing_payload(&body);
    signer.sign_as(body, &payload)
}

fn let_in(who: &Computer, phones: &Phones, mesh: &Mesh, card: &Signed) -> Phones {
    let let_in = LetIn::new(mesh, &who.id(), card, phones, 0).unwrap();
    let body = let_in.body().unwrap();
    let payload = LetIn::signing_payload(&body);
    Phones::one(Phone::new(card.clone(), who.sign_as(body, &payload)))
}

#[test]
fn only_an_approval_for_that_very_card_lets_a_phone_in() {
    let (a, b, mesh) = two();
    let (phone, other) = (Computer::new(8), Computer::new(9));
    let mut phones = Phones::default();
    let good = card(&phone, &phone, "iPhone");
    let approved = let_in(&a, &phones, &mesh, &good);
    // Another card of that phone, one it didn't sign, and a signature of a computer nobody let in.
    let mut swapped = approved.clone();
    swapped.let_in.get_mut(&key(&phone)).unwrap().card = card(&phone, &phone, "iPhone 2");
    assert!(!phones.merge(&swapped, &mesh));
    assert!(Card::open(&card(&phone, &other, "iPhone")).is_err());
    let mut stranger = approved.clone();
    let held = stranger.let_in.get_mut(&key(&phone)).unwrap();
    let payload = LetIn::signing_payload(&held.let_in.body);
    held.let_in = other.sign_as(held.let_in.body.clone(), &payload);
    assert!(!phones.merge(&stranger, &mesh));
    assert!(phones.merge(&approved, &mesh) && phones.live().count() == 1);
    // A name that hides something never gets on a screen.
    assert!(Card::open(&card(&other, &other, "iPhone\u{202e}")).is_err());
    let _ = b;
}

#[test]
fn a_phone_that_was_taken_out_stays_out_until_it_is_let_in_again() {
    let (a, b, mut mesh) = two();
    let phone = Computer::new(8);
    let its_card = card(&phone, &phone, "iPhone");
    let mut phones = Phones::default();
    let first = let_in(&a, &phones, &mesh, &its_card);
    phones.merge(&first, &mesh);
    phones.take_out(&key(&phone));
    assert!(!phones.merge(&first, &mesh) && phones.live().count() == 0);
    // A copy that was away hears it.
    let mut away = first.clone();
    assert!(away.merge(&phones, &mesh) && away == phones);
    let again = let_in(&b, &phones, &mesh, &its_card);
    assert!(phones.merge(&again, &mesh) && phones.live().count() == 1);
    assert!(!phones.merge(&away, &mesh));
    // Taken out on a copy that hasn't heard of the last approval: that counts, too.
    let mut behind = first.clone();
    behind.take_out(&key(&phone));
    assert!(behind.merge(&phones, &mesh) && behind.live().count() == 0);
    assert!(phones.merge(&behind, &mesh) && phones == behind);
    // And on one that has never heard of the phone.
    let again = let_in(&b, &phones, &mesh, &its_card);
    assert!(phones.merge(&again, &mesh) && phones.live().count() == 1);
    let mut unaware = Phones::default();
    unaware.take_out(&key(&phone));
    assert!(phones.hear(unaware.all_outs()) && phones.live().count() == 0);
    let again = let_in(&b, &phones, &mesh, &its_card);
    assert!(phones.merge(&again, &mesh) && phones.live().count() == 1);
    // The computer whose app said so is taken out. The marks stay for a copy that was away.
    phones.take_out(&key(&phone));
    a.remove(&mut mesh, &b);
    let outs = phones.outs(&key(&phone)).cloned();
    assert!(phones.merge(&Phones::default(), &mesh) && phones.keys().count() == 0);
    assert!(!phones.merge(&again, &mesh) && phones.outs(&key(&phone)) == outs.as_ref());
    let mut later = Phones::default();
    assert!(later.merge(&phones, &mesh) && later == phones);
    assert!(is_row(&row_id("S1", "x")) && row_id("S1", "x") != row_id("S2", "x"));
}

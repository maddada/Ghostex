use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use ghostex_pair_route::{Identity, mesh::Signed};
use ring::{
    rand::SystemRandom,
    signature::{ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair, KeyPair},
};

/// A computer and its app's key.
struct Computer(Member, EcdsaKeyPair);

impl Computer {
    fn new(n: u8) -> Self {
        let rng = SystemRandom::new();
        let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &rng).unwrap();
        let key = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, pkcs8.as_ref(), &rng)
            .unwrap();
        let address = format!("100.70.0.{n}:55001").parse().unwrap();
        let end = Identity::new(format!("S{n}"), format!("C{n}"), address)
            .unwrap()
            .public;
        let owner_key = Some(STANDARD.encode(key.public_key().as_ref()));
        Self(Member { end, owner_key }, key)
    }
    fn sign(&self, records: &[Record]) -> Bundle {
        let sign = |record: &Record| {
            let body = record.body().unwrap();
            let payload = Record::signing_payload(&body);
            let signature = self.1.sign(&SystemRandom::new(), &payload).unwrap();
            Signed {
                body,
                signature: STANDARD.encode(signature),
            }
        };
        Bundle {
            records: records.iter().map(sign).collect(),
        }
    }
    fn mesh(&self) -> Mesh {
        Mesh::open(&self.sign(&[Mesh::start(self.0.clone(), Access::On)])).unwrap()
    }
    fn add(&self, mesh: &mut Mesh, new: &Computer) {
        let records = mesh.add(&self.0.id(), new.0.clone(), true, 0).unwrap();
        assert!(mesh.merge(&self.sign(&records)));
    }
    /// What S1's app draws when its gxserver answers with `mesh`, remembering `known`.
    fn sees(&self, mesh: &Mesh, known: Option<&Mesh>) -> Shown {
        let status = json!({"serverId":self.0.end.server_id,"mesh":{
            "me":self.0.id(),"records":mesh.bundle(),"members":{}}});
        let own = Own {
            key: self.0.owner_key.clone().unwrap(),
            note: MeshNote {
                mesh: known.map(|mesh| mesh.id().to_owned()),
                ..Default::default()
            },
        };
        Shown::new(status, Ok(own))
    }
}

#[test]
fn it_shows_and_changes_only_records_that_check_out() {
    let (a, b, stranger) = (Computer::new(1), Computer::new(2), Computer::new(9));
    let mut mesh = a.mesh();
    a.add(&mut mesh, &b);
    let shown = a.sees(&mesh, Some(&mesh));
    assert!(shown.may_change() && shown.me().unwrap().id == a.0.id());

    // gxserver slips a computer in: a record nobody in the mesh signed is not shown.
    let mut bundle = mesh.bundle();
    let extra = mesh.add(&a.0.id(), stranger.0.clone(), true, 0).unwrap();
    bundle.records.extend(stranger.sign(&extra).records);
    let mut status = shown.status.clone();
    status["mesh"]["records"] = json!(bundle);
    let shown = Shown::new(status.clone(), shown.own);
    assert_eq!(shown.mesh.as_ref().unwrap().members().len(), 2);

    // A mesh that doesn't check out at all can't be changed, and isn't taken for "no mesh".
    status["mesh"]["records"]["records"][0]["signature"] = json!("AAAA");
    let shown = Shown::new(status, shown.own);
    assert!(shown.unreadable && !shown.may_change());
}

#[test]
fn a_page_remembers_no_addresses_and_nobody_who_waits() {
    let one = Computer::new(1);
    let mut shown = one.sees(&one.mesh(), None);
    shown.status["easy"] = json!({"on":true,"doors":{"S2":{"address":"tc1-door"}}});
    shown.status["phones"] = json!({"takes":true,"waiting":["phone-key"]});
    let panel = Panel {
        shown: Some(shown),
        ..Default::default()
    };
    let kept = panel.known().shown.unwrap();
    assert!(kept.mesh.is_some() && kept.status["easy"]["on"] == true);
    let all = kept.status.to_string();
    assert!(!all.contains("tc1-door") && !all.contains("phone-key"));
}

#[test]
fn a_mesh_is_not_changed_until_the_user_says_it_is_theirs() {
    let (a, stranger) = (Computer::new(1), Computer::new(9));
    let mine = a.mesh();
    // gxserver shows a stranger's mesh that lists this computer with its real key.
    let mut theirs = stranger.mesh();
    stranger.add(&mut theirs, &a);
    // The first one it ever shows isn't taken for the user's either.
    for known in [None, Some(&mine)] {
        let shown = a.sees(&theirs, known);
        assert!(shown.unconfirmed() && !shown.may_change() && shown.signer().is_none());
        assert_eq!(shown.knows_another(), known.is_some());
    }
    assert!(a.sees(&theirs, Some(&theirs)).may_change());
}

#[test]
fn a_click_becomes_records_about_that_click_only() {
    let (a, b, c) = (Computer::new(1), Computer::new(2), Computer::new(3));
    let mut mesh = a.mesh();
    a.add(&mut mesh, &b);
    b.add(&mut mesh, &c);
    let (me, b_id, c_id) = (a.0.id(), b.0.id(), c.0.id());
    let off = records_for(&mesh, &me, &Operation::Access(b_id.clone(), false)).unwrap();
    assert!(matches!(&off[..], [Record::Switch { who, on: false, .. }] if who == &b_id));
    let hub = records_for(&mesh, &me, &Operation::Hub(c_id.clone())).unwrap();
    assert!(matches!(&hub[..], [Record::Hub { who, .. }] if who == &c_id));
    let out = records_for(&mesh, &me, &Operation::Remove(b_id.clone())).unwrap();
    assert!(matches!(&out[..], [Record::Remove { gone, keep, .. }]
        if gone == &b_id && keep == &vec![c_id.clone()]));
    // The confirmation says which computers stay because this one keeps them.
    assert_eq!(
        removal_effects(&mesh, &me, &b_id),
        (vec!["C3".into()], vec![])
    );
}

#[test]
fn a_later_removal_ends_an_old_wish() {
    let (a, b) = (Computer::new(1), Computer::new(2));
    let mut mesh = a.mesh();
    assert_eq!(times_removed(None, "S2"), 0);
    a.add(&mut mesh, &b);
    let wished = times_removed(Some(&mesh), "S2");
    let out = mesh.remove(&a.0.id(), &b.0.id(), 0).unwrap();
    mesh.merge(&a.sign(&out));
    assert!(times_removed(Some(&mesh), "S2") > wished);
}

#[test]
fn a_wish_counts_only_for_the_mesh_it_was_made_in() {
    let (a, b) = (Computer::new(1), Computer::new(2));
    let (mine, other) = (a.mesh(), b.mesh());
    let wish = |mesh: Option<&Mesh>| Wanted {
        server: "S3".into(),
        name: "C3".into(),
        on: false,
        removed: 0,
        mesh: mesh.map(|mesh| mesh.id().to_owned()),
        ..Default::default()
    };
    let mut shown = a.sees(&mine, Some(&mine));
    let own = shown.own.as_mut().unwrap();
    own.note.wanted = vec![wish(Some(&mine)), wish(Some(&other)), wish(None)];
    assert_eq!(shown.wanted(), [&wish(Some(&mine)), &wish(None)]);
    assert!(!wish(Some(&mine)).is_for(None));
}

/// A computer's answer to "status", with whom its group lists and whether it heard from them.
fn answer(of: &Computer, mesh: &Mesh, blocked: Value) -> Value {
    json!({"serverId":of.0.end.server_id,"blocked":blocked,"mesh":{
        "me":of.0.id(),"records":mesh.bundle(),"members":{"x":{"online":true}}}})
}

#[test]
fn a_computer_with_others_only_comes_over_when_that_was_said() {
    let alone = json!({});
    let group = json!({"mesh":{"members":{"x":{"online":true}}}});
    let connected = Wanted::default();
    let asked = Wanted {
        approved: true,
        ..Default::default()
    };
    let told = Wanted {
        moves: true,
        ..Default::default()
    };
    assert_eq!(way(&group, &group, &connected), Way::Asks);
    assert_eq!(way(&group, &group, &told), Way::Here);
    assert_eq!(way(&group, &alone, &connected), Way::Here);
    // One that joined that group after the click wasn't on the card.
    let behind = |server: &str| Behind {
        server: server.into(),
        name: "C".into(),
    };
    let saw = Wanted {
        saw: vec!["S2".into()],
        ..told.clone()
    };
    assert!(!unseen(&[behind("S2")], &saw));
    assert!(unseen(&[behind("S2"), behind("S3")], &saw));
    // Both apps answer the same for one connecting, seen from their own side.
    for (ours, theirs) in [(&group, &alone), (&alone, &group), (&alone, &alone)] {
        let sides = (way(ours, theirs, &connected), way(theirs, ours, &asked));
        assert!(matches!(
            sides,
            (Way::Here, Way::There) | (Way::There, Way::Here)
        ));
    }
}

#[test]
fn what_a_computer_took_out_or_switched_off_stays_shut_for_it() {
    let (a, b, c, d) = (
        Computer::new(1),
        Computer::new(2),
        Computer::new(3),
        Computer::new(4),
    );
    let mut mesh = a.mesh();
    a.add(&mut mesh, &b);
    a.add(&mut mesh, &c);
    a.add(&mut mesh, &d);
    // S9 comes over: it took S2 out of its own group, and keeps S3 off.
    let new = Computer::new(9);
    let mut theirs = new.mesh();
    new.add(&mut theirs, &b);
    let out = theirs.remove(&new.0.id(), &b.0.id(), 0).unwrap();
    theirs.merge(&new.sign(&out));
    let status = answer(&new, &theirs, json!([{"serverId":"S3","why":"off"}]));
    let mut shut: Vec<_> = keep_shut(&mesh, &a.0.id(), &status)
        .unwrap()
        .into_iter()
        .map(|record| match record {
            Record::Switch { who, on: false, .. } => who,
            _ => panic!("not a switch that goes off"),
        })
        .collect();
    let mut expected = vec![b.0.id(), c.0.id()];
    (shut.sort(), expected.sort());
    assert_eq!(shut, expected);
}

#[test]
fn a_wish_ends_after_a_month_or_with_its_connection() {
    let day = 24 * 60 * 60 * 1000;
    let now = 100 * day;
    let wish = |machine: &str, at: u64| Wanted {
        machine: Some(machine.into()),
        at,
        ..Default::default()
    };
    let mut note = MeshNote {
        wanted: vec![
            wish("kept", now - 29 * day),
            wish("old", now - 31 * day),
            wish("gone", now),
            wish("undated", 0),
        ],
        ..Default::default()
    };
    let saved = ["kept", "old", "undated"].map(String::from).into();
    note.drop_old(now, Some(&saved));
    assert_eq!(
        note.wanted,
        [wish("kept", now - 29 * day), wish("undated", now)]
    );
}

#[test]
fn a_read_that_began_earlier_brings_no_computer_back() {
    let (a, b) = (Computer::new(1), Computer::new(2));
    let alone = a.mesh();
    let mut both = a.mesh();
    a.add(&mut both, &b);
    let has_b = |panel: &Panel| panel.shown.as_ref().unwrap().has("S2");
    let mut panel = Panel::default();
    panel.keep(a.sees(&both, Some(&both)));

    // Taken out on the page while Settings' read was on its way, and the page left again.
    let turn = panel.begin_ahead();
    panel.keep(a.sees(&alone, Some(&alone)));
    let mut panel = panel.known();
    panel.end_ahead(turn, a.sees(&both, Some(&both)));
    assert!(!has_b(&panel));

    // Two reads: the one that began last counts, whichever ends first.
    let (first, last) = (panel.begin_ahead(), panel.begin_ahead());
    panel.end_ahead(last, a.sees(&both, Some(&both)));
    panel.end_ahead(first, a.sees(&alone, Some(&alone)));
    assert!(has_b(&panel));
}

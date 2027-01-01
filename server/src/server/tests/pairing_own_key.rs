//! `/api/pairDevice` with the phone's own key for this computer (CDXC:RemotePairing 2027-01-01 in
//! remote_access/pair_device.rs): it counts only once the pairing is approved, and leaves with it.

use super::ssh_pairing_easy_connect::{ed25519_line, Computer, Phone};
use super::*;
use crate::remote_access::pair_device::{
    begin_pairing, cancel_pairing, parse_pair_device_params, PairDeviceError, PairingStarted,
};
use crate::remote_access::paired_devices::{register_device_link_key, remove_paired_device_using};
use crate::remote_access::pairing_code::PendingPairing;
use crate::remote_access::{
    parse_signed_ask, parse_ssh_pairing_params, PairingStatusAnswer, RemotePairingRepository,
};
use crate::security::{now_ms, Principal};
use ghostex_gx_protocol::pairing::{PairingStatus, DEVICE_KEY_ALGORITHM};

/// The key a phone pairs with, and the one of its own for this computer.
fn shared() -> String {
    format!("nodekey:{}", "1".repeat(64))
}
fn own() -> String {
    format!("nodekey:{}", "a".repeat(64))
}
fn other() -> String {
    format!("nodekey:{}", "b".repeat(64))
}

/// What writing the phone's SSH key line comes to.
fn written() -> anyhow::Result<()> {
    Ok(())
}
fn not_written() -> anyhow::Result<()> {
    anyhow::bail!("the key line could not be written")
}

impl Phone {
    /// The body `pairing.ts` sends.
    fn scan(&self, secret: &str, client_key: &str, link_key: Option<&str>) -> Value {
        let mut body = json!({
            "secret": secret,
            "deviceName": "Test phone",
            "platform": "android",
            "sshPublicKey": ed25519_line(),
            "tailcatClientKey": client_key,
            "deviceKey": { "algorithm": DEVICE_KEY_ALGORITHM, "publicKey": self.public_key },
            "supportsPin": true,
            "supportsFullPin": true,
        });
        if let Some(link_key) = link_key {
            body["tailcatLinkKey"] = json!(link_key);
        }
        body
    }
}

impl Computer {
    fn db(&self) -> crate::storage::GxserverDatabase {
        crate::storage::open_gxserver_database(&self.state.paths).unwrap()
    }

    fn code(&self) -> String {
        crate::remote_access::pair_device::forget_pair_device_attempts();
        let runtime = &self.state.remote_pairing_runtime;
        runtime.ensure_secret(&self.db()).unwrap().secret
    }

    fn scanned(&self, body: &Value) -> Result<PairingStarted, PairDeviceError> {
        begin_pairing(
            &self.db(),
            &self.state.remote_pairing_runtime,
            &self.state.security,
            parse_pair_device_params(body)?,
            &self.state.paths,
            "S01",
        )
    }

    fn pending(&self, id: &str) -> PendingPairing {
        let runtime = &self.state.remote_pairing_runtime;
        runtime.pending(id, now_ms()).expect("pending")
    }

    fn approve(&self, id: &str) {
        let owner = Principal::Owner {
            device_id: "this-app".to_string(),
        };
        let approval_id = self.pending(id).approval_id;
        self.state
            .security
            .approvals
            .approve_plain(&approval_id, &owner, now_ms())
            .expect("approve");
    }

    /// Scanned, approved and told so.
    fn pair(&self, phone: &Phone, link_key: Option<&str>) -> Value {
        let body = phone.scan(&self.code(), &shared(), link_key);
        let started = self.scanned(&body).expect("begin");
        self.approve(&started.pending_id);
        let answer = self
            .try_status(phone, &started.pending_id, &written)
            .unwrap();
        assert_eq!(answer.status, PairingStatus::Approved);
        answer.approved.expect("answer")
    }

    /// The keys Easy Connect lets in.
    fn let_in(&self) -> Vec<String> {
        let db = self.db();
        let repository = crate::tailcat::TailcatRepository::new(&db);
        let state = crate::tailcat::read_tailcat_state_or_default(&repository).unwrap();
        let keys = state.allowed_client_keys.into_iter();
        keys.filter(|key| key.starts_with("nodekey:")).collect()
    }

    /// Every own key saved, whether or not its device still is.
    fn own_keys(&self) -> Vec<String> {
        let db = self.db();
        let mut statement = db
            .prepare("SELECT clientKey FROM remote_paired_device_link_keys ORDER BY clientKey")
            .unwrap();
        let keys = statement.query_map([], |row| row.get(0)).unwrap();
        keys.collect::<rusqlite::Result<_>>().unwrap()
    }

    /// `/api/registerEasyConnectClientKey` by `device_id`: whether anything changed.
    fn register(&self, device_id: &str, key: &str) -> bool {
        register_device_link_key(
            &self.state.paths,
            &self.db(),
            &self.state.tailcat_runtime,
            device_id,
            key,
        )
        .unwrap()
        .expect("registered")
    }

    fn remove(&self, device_id: &str) {
        remove_paired_device_using(
            &self.state.paths,
            &self.db(),
            &self.state.tailcat_runtime,
            &self.state.device_api_tokens,
            device_id,
            |_| Ok(true),
        )
        .unwrap()
        .expect("removed");
    }

    fn holds_nothing(&self) {
        assert_eq!(self.let_in(), Vec::<String>::new());
        assert_eq!(self.own_keys(), Vec::<String>::new());
        assert!(self.devices().is_empty());
    }
}

fn status_of(answer: Result<PairingStatusAnswer, PairDeviceError>) -> PairingStatus {
    answer.expect("status").status
}

#[test]
fn the_key_counts_once_approved_and_leaves_with_the_phone() {
    let (_one_at_a_time, computer) = Computer::new();
    let phone = Phone::new();
    let started = computer
        .scanned(&phone.scan(&computer.code(), &shared(), Some(&own())))
        .expect("begin");
    // The owner approves this key with the rest; until then it lets nobody in.
    let pending = computer.pending(&started.pending_id);
    assert_eq!(pending.action.params["tailcatLinkKey"], json!(own()));
    let asked = computer.try_status(&phone, &started.pending_id, &written);
    assert_eq!(status_of(asked), PairingStatus::Pending);
    computer.holds_nothing();

    computer.approve(&started.pending_id);
    computer.holds_nothing();
    let answer = computer.try_status(&phone, &started.pending_id, &written);
    let answer = answer.unwrap().approved.expect("answer");
    assert_eq!(answer["tailcatLinkKey"], json!(own()));
    assert_eq!(computer.let_in(), vec![shared(), own()]);
    assert_eq!(computer.own_keys(), vec![own()]);

    // Registering it again, as an older phone does after its first connect, changes nothing: no helper restarts.
    let device_id = answer["deviceId"].as_str().unwrap();
    assert!(!computer.register(device_id, &own()));

    computer.remove(device_id);
    computer.holds_nothing();
}

#[test]
fn a_denied_cancelled_or_lapsed_pairing_leaves_no_key() {
    let (_one_at_a_time, computer) = Computer::new();
    let phone = Phone::new();
    let ask = || {
        let body = phone.scan(&computer.code(), &shared(), Some(&own()));
        computer.scanned(&body).expect("begin").pending_id
    };

    let denied = ask();
    let approval_id = computer.pending(&denied).approval_id;
    let approvals = &computer.state.security.approvals;
    approvals
        .deny(&approval_id, &Principal::LocalAgent, now_ms())
        .expect("deny");
    let answer = computer.try_status(&phone, &denied, &written);
    assert_eq!(status_of(answer), PairingStatus::Denied);
    computer.holds_nothing();

    let cancelled = ask();
    let timestamp_ms = now_ms();
    let payload = ghostex_gx_protocol::pairing::pairing_cancel_payload(&cancelled, timestamp_ms);
    let back = parse_signed_ask(&json!({
        "pendingId": cancelled,
        "timestampMs": timestamp_ms,
        "signature": phone.sign(&payload),
    }));
    let runtime = &computer.state.remote_pairing_runtime;
    assert!(cancel_pairing(runtime, &computer.state.security, &back.unwrap()).unwrap());
    let answer = computer.try_status(&phone, &cancelled, &written);
    assert_eq!(status_of(answer), PairingStatus::Expired);
    computer.holds_nothing();

    // Approved, but the phone asks for it only after its time.
    let lapsed = ask();
    computer.approve(&lapsed);
    let mut pending = computer.pending(&lapsed);
    pending.expires_at_ms = 1;
    runtime.insert_pending(pending);
    let answer = computer.try_status(&phone, &lapsed, &written);
    assert_eq!(status_of(answer), PairingStatus::Expired);
    computer.holds_nothing();
}

#[test]
fn a_code_lets_one_phone_ask_once() {
    let (_one_at_a_time, computer) = Computer::new();
    let code = computer.code();
    let first = Phone::new();
    computer
        .scanned(&first.scan(&code, &shared(), Some(&own())))
        .expect("begin");
    let second = Phone::new().scan(&code, &other(), Some(&own()));
    let again = computer.scanned(&second);
    assert!(matches!(again, Err(PairDeviceError::CodeExpired)));
    computer.holds_nothing();
}

#[test]
fn a_pairing_that_cannot_be_saved_leaves_no_key() {
    let (_one_at_a_time, computer) = Computer::new();
    let phone = Phone::new();
    let approved = || {
        let body = phone.scan(&computer.code(), &shared(), Some(&own()));
        let id = computer.scanned(&body).expect("begin").pending_id;
        computer.approve(&id);
        id
    };
    let switch = |on: bool| {
        let db = computer.db();
        let repository = crate::tailcat::TailcatRepository::new(&db);
        let mut state = crate::tailcat::read_tailcat_state_or_default(&repository).unwrap();
        state.enabled = on;
        repository.upsert_state(state).unwrap();
    };
    // No SSH key line.
    let id = approved();
    assert!(computer.try_status(&phone, &id, &not_written).is_err());
    computer.holds_nothing();
    // Easy Connect was turned off while the phone waited.
    let id = approved();
    switch(false);
    assert!(computer.try_status(&phone, &id, &written).is_err());
    computer.holds_nothing();
    switch(true);

    // A later pairing that fails takes nothing from the one there is.
    computer.pair(&phone, Some(&own()));
    let id = approved();
    assert!(computer.try_status(&phone, &id, &not_written).is_err());
    assert_eq!(computer.let_in(), vec![shared(), own()]);
    assert_eq!(computer.own_keys(), vec![own()]);
    assert_eq!(computer.devices().len(), 1);
}

#[test]
fn another_devices_key_stays_with_that_device() {
    let (_one_at_a_time, computer) = Computer::new();
    let (owner, claims) = (Phone::new(), Phone::new());
    // Both name one own key and wait; the one saved first has it.
    let body = claims.scan(&computer.code(), &other(), Some(&own()));
    let waiting = computer.scanned(&body).expect("begin").pending_id;
    let device_id = computer.pair(&owner, Some(&own()))["deviceId"].clone();
    computer.approve(&waiting);
    // The other one pairs as if it had sent none, as today: while it waited, and when it asks only now.
    let late = computer.try_status(&claims, &waiting, &written).unwrap();
    assert_eq!(late.approved.unwrap().get("tailcatLinkKey"), None);
    for taken in [own(), shared()] {
        let body = claims.scan(&computer.code(), &other(), Some(&taken));
        let id = computer.scanned(&body).expect("begin").pending_id;
        assert_eq!(computer.pending(&id).tailcat_link_key, None);
        computer.approve(&id);
        let answer = computer.try_status(&claims, &id, &written).unwrap();
        assert_eq!(answer.approved.unwrap().get("tailcatLinkKey"), None);
    }
    assert_eq!(computer.own_keys(), vec![own()]);
    computer.remove(device_id.as_str().unwrap());
    assert_eq!(computer.let_in(), vec![other()]);
    assert_eq!(computer.own_keys(), Vec::<String>::new());
    // Its pairing key is refused as before.
    let body = owner.scan(&computer.code(), &other(), Some(&own()));
    assert!(matches!(
        computer.scanned(&body),
        Err(PairDeviceError::KeyHeldByAnotherDevice { .. })
    ));
}

#[test]
fn a_key_registered_while_the_pairing_is_saved_is_not_left_behind() {
    let (_one_at_a_time, computer) = Computer::new();
    let phone = Phone::new();
    let earlier = computer.pair(&phone, None)["deviceId"].clone();
    let body = phone.scan(&computer.code(), &shared(), Some(&own()));
    let id = computer.scanned(&body).expect("begin").pending_id;
    computer.approve(&id);
    // Writing the key line can take minutes, and the earlier pairing still works meanwhile.
    let registers = || {
        assert!(computer.register(earlier.as_str().unwrap(), &other()));
        Ok(())
    };
    let answer = computer.try_status(&phone, &id, &registers).unwrap();
    assert_eq!(answer.approved.unwrap()["tailcatLinkKey"], json!(own()));
    assert_eq!(computer.let_in(), vec![shared(), own()]);
    assert_eq!(computer.own_keys(), vec![own()]);
    computer.remove(&computer.devices()[0].id);
    computer.holds_nothing();
}

#[test]
fn a_phone_paired_again_has_one_own_key() {
    let (_one_at_a_time, computer) = Computer::new();
    let phone = Phone::new();
    computer.pair(&phone, Some(&own()));
    // The same saved computer on the phone: the same key.
    let answer = computer.pair(&phone, Some(&own()));
    assert_eq!(answer["tailcatLinkKey"], json!(own()));
    // One it found out about too late, or an older app: the key it dials with stays, and it isn't told of another.
    for sent in [Some(other()), None] {
        let answer = computer.pair(&phone, sent.as_deref());
        assert_eq!(answer.get("tailcatLinkKey"), None);
        assert_eq!(computer.let_in(), vec![shared(), own()]);
        assert_eq!(computer.own_keys(), vec![own()]);
        assert_eq!(computer.devices().len(), 1);
    }
    computer.remove(&computer.devices()[0].id);
    computer.holds_nothing();
}

#[test]
fn an_older_phone_pairs_as_before() {
    let (_one_at_a_time, computer) = Computer::new();
    let phone = Phone::new();
    let started = computer
        .scanned(&phone.scan(&computer.code(), &shared(), None))
        .expect("begin");
    let params = computer.pending(&started.pending_id).action.params;
    assert_eq!(params.get("tailcatLinkKey"), None);
    computer.approve(&started.pending_id);
    let answer = computer.try_status(&phone, &started.pending_id, &written);
    let answer = answer.unwrap().approved.expect("answer");
    assert_eq!(answer.get("tailcatLinkKey"), None);
    assert_eq!(computer.let_in(), vec![shared()]);
    assert_eq!(computer.own_keys(), Vec::<String>::new());
}

#[test]
fn a_waiting_key_survives_a_restart_of_the_server() {
    let (_one_at_a_time, computer) = Computer::new();
    let phone = Phone::new();
    let body = phone.scan(&computer.code(), &shared(), Some(&own()));
    let id = computer.scanned(&body).expect("begin").pending_id;
    let pending = computer.pending(&id);
    let approvals = &computer.state.security.approvals;
    let request = approvals
        .read(&pending.approval_id, &Principal::LocalAgent, now_ms())
        .expect("request");
    let back = PendingPairing::from_saved(&pending.saved(), &request).expect("saved");
    assert_eq!(back.tailcat_link_key, Some(own()));
    computer.state.remote_pairing_runtime.insert_pending(back);
    computer.approve(&id);
    let answer = computer.try_status(&phone, &id, &written).unwrap();
    assert_eq!(answer.approved.unwrap()["tailcatLinkKey"], json!(own()));
}

#[test]
fn only_a_scanning_phone_sends_one() {
    let phone = Phone::new();
    let parsed = |body: &Value| parse_pair_device_params(body).map(|it| it.tailcat_link_key);
    let body = phone.scan("code", &shared(), Some(&own()));
    assert_eq!(parsed(&body).unwrap(), Some(own()));
    // It would stop the helper for everyone.
    let malformed = phone.scan("code", &shared(), Some("nodekey:x --allow any"));
    assert!(matches!(
        parsed(&malformed),
        Err(PairDeviceError::BadRequest(_))
    ));
    let twice = phone.scan("code", &shared(), Some(&shared()));
    assert_eq!(parsed(&twice).unwrap(), None);
    let mut computer = body.clone();
    computer["kind"] = json!("computer");
    assert_eq!(parsed(&computer).unwrap(), None);
    let mut alone = body.clone();
    alone.as_object_mut().unwrap().remove("tailcatClientKey");
    assert_eq!(parsed(&alone).unwrap(), None);
    let mut over_ssh = body;
    over_ssh["easyConnect"] = json!(true);
    let over_ssh = parse_ssh_pairing_params(&over_ssh).unwrap();
    assert_eq!(over_ssh.tailcat_client_key, Some(shared()));
    assert_eq!(over_ssh.tailcat_link_key, None);
}

//! Where the answers of a page's copy online wait while this computer is off: a box on Ghostex's relay
//! (server/answer-box, with the user's decision), which this computer empties when it is back.
//!
//! CDXC:Sharing 2026-12-29 WHY:
//! The relay must not be able to read or make up answers. Each box has a key pair of its own: the public half is inside the locked page, so only a visitor who opened it can lock something for this computer, and with the answers goes the copy's answer key, which the relay never sees (`open_sealed`).
//! A box is a file of its own (`sharing/answer-boxes/<share id>.json`), private like a link's, and deleted only once the relay deleted the box: what came in before the user stopped sharing is still collected, then nothing stays there.

use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use aes_gcm::{
    aead::{Aead, KeyInit, Nonce, Payload},
    Aes256Gcm,
};
use axum::http::StatusCode;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use p256::{elliptic_curve::sec1::ToSec1Point as _, PublicKey, SecretKey};
use rand::TryRng;
use ring::hkdf;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq as _;

use crate::server::AppState;

const RELAY: &str = "https://share.ghostex.dev/answers/v1";
/// How often the boxes are looked into while a page has one.
const LOOK: Duration = Duration::from_secs(60);
const LOOK_AT_WORST: Duration = Duration::from_secs(15 * 60);
/// The relay deletes a box after 30 days without a word (server/answer-box/src/store.rs).
const GIVE_UP_MS: i64 = 30 * 24 * 3600 * 1000;
/// A locked answer is at most this big there.
const SEALED_MAX_BYTES: u64 = 1024 * 1024;
/// loader.html repeats it.
const LABEL: &[u8] = b"ghostex answers 1";

/// No `Debug`: it holds keys.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AnswerBox {
    share_id: String,
    page_id: String,
    /// Opens the box on the relay; its name there is this one's hash.
    secret: String,
    /// The half of the key pair that opens the answers.
    private_key: String,
    answer_key: String,
    until_ms: Option<i64>,
    #[serde(default)]
    opened: bool,
    /// When the link ended: collected once more, then deleted.
    #[serde(default)]
    ended_at_ms: Option<i64>,
}

impl AnswerBox {
    fn name(&self) -> String {
        hex::encode(Sha256::digest(self.secret.as_bytes()))
    }
}

pub(super) struct AnswerBoxes {
    dir: PathBuf,
    boxes: Mutex<HashMap<String, AnswerBox>>,
    pub(super) wake: tokio::sync::Notify,
}

impl AnswerBoxes {
    pub(super) fn new(sharing_dir: &Path) -> Self {
        let dir = sharing_dir.join("answer-boxes");
        let boxes = fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|entry| entry.path().extension().is_some_and(|end| end == "json"))
            .filter_map(|entry| fs::read(entry.path()).ok())
            .filter_map(|bytes| serde_json::from_slice::<AnswerBox>(&bytes).ok())
            .map(|one| (one.share_id.clone(), one))
            .collect();
        Self {
            dir,
            boxes: Mutex::new(boxes),
            wake: tokio::sync::Notify::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<String, AnswerBox>> {
        self.boxes.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A box for a link's copy: what the page needs to put answers in. The relay hears of it from
    /// [`Self::look_after`], so a link is made without waiting for it. BLOCKING.
    pub(super) fn make(
        &self,
        share_id: &str,
        page_id: &str,
        answer_key: &str,
        until_ms: Option<i64>,
    ) -> Result<Value, String> {
        let private_key = new_private_key().ok_or("Could not make a key for the answers.")?;
        let one = AnswerBox {
            share_id: share_id.to_string(),
            page_id: page_id.to_string(),
            secret: super::manager::random_hex(32),
            private_key: hex::encode(private_key.to_bytes()),
            answer_key: answer_key.to_string(),
            until_ms,
            opened: false,
            ended_at_ms: None,
        };
        let for_page = json!({
            "url": format!("{}/{}", relay(), one.name()),
            "key": URL_SAFE_NO_PAD.encode(private_key.public_key().to_sec1_point(false).as_bytes()),
        });
        self.write(&one)?;
        self.lock().insert(one.share_id.clone(), one);
        Ok(for_page)
    }

    /// These links are over. BLOCKING.
    pub(super) fn end(&self, share_ids: &[String]) {
        self.end_where(|one| share_ids.contains(&one.share_id));
    }

    /// Ends every box whose link is gone, as `OnlineCopies::keep_only`. BLOCKING.
    pub(super) fn keep_only(&self, share_ids: &[String]) {
        self.end_where(|one| !share_ids.contains(&one.share_id));
    }

    fn end_where(&self, which: impl Fn(&AnswerBox) -> bool) {
        let over: Vec<AnswerBox> = (self.lock().values())
            .filter(|one| one.ended_at_ms.is_none() && which(one))
            .cloned()
            .collect();
        for one in over {
            // Not written: the next start finds its link gone.
            let _ = self.change(&one.share_id, |one| {
                one.ended_at_ms = Some(chrono::Utc::now().timestamp_millis());
            });
        }
        self.wake.notify_one();
    }

    /// Whether answers have a place to wait for this link.
    pub(super) fn is_open(&self, share_id: &str) -> bool {
        self.lock().get(share_id).is_some_and(|one| one.opened)
    }

    fn change(&self, share_id: &str, change: impl FnOnce(&mut AnswerBox)) -> Result<(), String> {
        let mut boxes = self.lock();
        match boxes.get_mut(share_id) {
            Some(one) => {
                change(one);
                self.write(one)
            }
            None => Ok(()),
        }
    }

    fn write(&self, one: &AnswerBox) -> Result<(), String> {
        let bytes = serde_json::to_vec(one).unwrap_or_default();
        let name = format!("{}.json", one.share_id);
        super::links::write_private(&self.dir, &name, &bytes)
            .map_err(|error| format!("Could not save where the answers wait: {error}"))
    }

    fn forget(&self, share_id: &str) {
        self.lock().remove(share_id);
        let _ = fs::remove_file(self.dir.join(format!("{share_id}.json")));
    }

    /// Opens, empties and deletes boxes for as long as gxserver runs; asks nothing while no page
    /// has one.
    pub(super) async fn look_after(self: Arc<Self>, state: Arc<AppState>) {
        let mut wait = LOOK;
        loop {
            let woken = self.wake.notified();
            let all: Vec<AnswerBox> = self.lock().values().cloned().collect();
            if all.is_empty() {
                woken.await;
                wait = LOOK;
                continue;
            }
            let mut failed = None;
            for one in all {
                if let Err(error) = self.look_into(&state, one).await {
                    failed = Some(error);
                }
            }
            wait = match &failed {
                None => LOOK,
                Some(_) => (wait * 2).min(LOOK_AT_WORST),
            };
            if let Some(error) = failed {
                log(&state, "sharing.answerBoxUnreachable", &error);
            }
            if tokio::time::timeout(wait, woken).await.is_ok() {
                wait = LOOK;
            }
        }
    }

    async fn look_into(&self, state: &Arc<AppState>, one: AnswerBox) -> Result<(), String> {
        if !one.opened && one.ended_at_ms.is_none() {
            let until = json!({ "until": one.until_ms });
            ask(&one, Ask::Open(until)).await?.ok()?;
            return self.change(&one.share_id, |one| one.opened = true);
        }
        let listed = ask(&one, Ask::List).await?;
        if listed.status == 404 {
            match one.ended_at_ms {
                Some(_) => self.forget(&one.share_id),
                // The relay lost it; the page still names it.
                None => self.change(&one.share_id, |one| one.opened = false)?,
            }
            return Ok(());
        }
        let listed: Value =
            serde_json::from_slice(&listed.ok()?).map_err(|error| error.to_string())?;
        for answer in listed["answers"].as_array().into_iter().flatten() {
            let Some(id) = (answer["id"].as_str()).and_then(|id| uuid::Uuid::parse_str(id).ok())
            else {
                continue;
            };
            let sealed = ask(&one, Ask::Read(id)).await?;
            if sealed.status != 404 {
                self.take_in(state, &one, id, &sealed.ok()?).await?;
            }
            ask(&one, Ask::Remove(id)).await?.ok()?;
        }
        if let Some(ended) = one.ended_at_ms {
            let gone = ask(&one, Ask::Close).await.and_then(Told::ok);
            let given_up = chrono::Utc::now().timestamp_millis() - ended > GIVE_UP_MS;
            if gone.is_err() && !given_up {
                return gone.map(|_| ());
            }
            self.forget(&one.share_id);
        }
        Ok(())
    }

    /// Hands an answer on as if it had come over the link. Only a failure that can pass is an error;
    /// the rest is not wanted here and is deleted on the relay.
    async fn take_in(
        &self,
        state: &Arc<AppState>,
        one: &AnswerBox,
        id: uuid::Uuid,
        sealed: &[u8],
    ) -> Result<(), String> {
        let Some(mut body) = open_sealed(one, id, sealed) else {
            log(state, "sharing.answerBoxJunk", "not locked for this page");
            return Ok(());
        };
        let name = body["name"].as_str().unwrap_or_default().to_string();
        let answers = body["answers"].take();
        let taken = crate::visual_pages::submit_outside_answers(
            state.clone(),
            &one.page_id,
            &name,
            answers,
            Some(id),
        )
        .await;
        match taken {
            Ok(_) => Ok(()),
            // It got here over the link after all.
            Err((StatusCode::CONFLICT, _)) => Ok(()),
            Err((status, error)) if status.is_server_error() => Err(error),
            Err((_, error)) => {
                log(state, "sharing.answerBoxRefused", &error);
                Ok(())
            }
        }
    }
}

fn log(state: &AppState, event: &str, why: &str) {
    let _ = state.logger.log(crate::logging::GxserverLogInput {
        level: crate::logging::LogLevel::Warn,
        event: event.to_string(),
        server_id: None,
        request_id: None,
        client: None,
        duration_ms: None,
        error: None,
        details: Some(json!({ "reason": why })),
    });
}

/// A debug build can be pointed at a relay of its own.
fn relay() -> String {
    let own = cfg!(debug_assertions).then(|| std::env::var("GHOSTEX_ANSWER_BOX_URL").ok());
    own.flatten().unwrap_or_else(|| RELAY.to_string())
}

fn new_private_key() -> Option<SecretKey> {
    // Out of range about once in 2^32 tries.
    (0..4).find_map(|_| {
        let mut bytes = [0u8; 32];
        rand::rngs::SysRng.try_fill_bytes(&mut bytes).ok()?;
        SecretKey::from_slice(&bytes).ok()
    })
}

/// The visitor's `{name, answers}`: 65 bytes of the visitor's own one-time public key, 12 of nonce,
/// then AES-256-GCM over `{key, body}`, bound to the box and the answer's id.
fn open_sealed(one: &AnswerBox, id: uuid::Uuid, sealed: &[u8]) -> Option<Value> {
    let (theirs, rest) = sealed.split_at_checked(65)?;
    let (nonce, locked) = rest.split_first_chunk::<12>()?;
    let mine = SecretKey::from_slice(&hex::decode(&one.private_key).ok()?).ok()?;
    let shared = mine.diffie_hellman(&PublicKey::from_sec1_bytes(theirs).ok()?);
    let mut key = [0u8; 32];
    hkdf::Salt::new(hkdf::HKDF_SHA256, theirs)
        .extract(shared.raw_secret_bytes())
        .expand(&[LABEL], hkdf::HKDF_SHA256)
        .ok()?
        .fill(&mut key)
        .ok()?;
    let plain = Aes256Gcm::new_from_slice(&key)
        .ok()?
        .decrypt(
            &Nonce::<Aes256Gcm>::from(*nonce),
            Payload {
                msg: locked,
                aad: format!("{}/{id}", one.name()).as_bytes(),
            },
        )
        .ok()?;
    let mut said: Value = serde_json::from_slice(&plain).ok()?;
    let known = said["key"]
        .as_str()?
        .as_bytes()
        .ct_eq(one.answer_key.as_bytes());
    bool::from(known).then(|| said["body"].take())
}

enum Ask {
    Open(Value),
    List,
    Read(uuid::Uuid),
    Remove(uuid::Uuid),
    Close,
}

struct Told {
    status: u16,
    body: Vec<u8>,
}

impl Told {
    fn ok(self) -> Result<Vec<u8>, String> {
        match self.status {
            200 => Ok(self.body),
            status => Err(format!("the relay answered {status}")),
        }
    }
}

async fn ask(one: &AnswerBox, what: Ask) -> Result<Told, String> {
    let url = format!("{}/{}", relay(), one.name());
    let secret = format!("Bearer {}", one.secret);
    tokio::task::spawn_blocking(move || {
        let agent: ureq::Agent = crate::http_agent::config()
            .http_status_as_error(false)
            .max_redirects(0)
            .timeout_global(Some(Duration::from_secs(20)))
            .build()
            .into();
        let mut told = match what {
            Ask::Open(until) => agent
                .put(&url)
                .header("Authorization", &secret)
                .send_json(until),
            Ask::List => agent.get(&url).header("Authorization", &secret).call(),
            Ask::Read(id) => (agent.get(format!("{url}/{id}")))
                .header("Authorization", &secret)
                .call(),
            Ask::Remove(id) => (agent.delete(format!("{url}/{id}")))
                .header("Authorization", &secret)
                .call(),
            Ask::Close => agent.delete(&url).header("Authorization", &secret).call(),
        }
        .map_err(|error| error.to_string())?;
        let body = (told.body_mut().with_config())
            .limit(SEALED_MAX_BYTES)
            .read_to_vec()
            .map_err(|error| error.to_string())?;
        Ok(Told {
            status: told.status().as_u16(),
            body,
        })
    })
    .await
    .unwrap_or_else(|error| Err(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a_box(answer_key: &str) -> AnswerBox {
        AnswerBox {
            share_id: "a1".into(),
            page_id: "p1".into(),
            secret: "5".repeat(64),
            private_key: hex::encode(new_private_key().unwrap().to_bytes()),
            answer_key: answer_key.into(),
            until_ms: None,
            opened: true,
            ended_at_ms: None,
        }
    }

    /// As loader.html does it.
    fn seal(one: &AnswerBox, id: uuid::Uuid, key: &str) -> Vec<u8> {
        let mine = new_private_key().unwrap();
        let theirs = SecretKey::from_slice(&hex::decode(&one.private_key).unwrap()).unwrap();
        let point = mine.public_key().to_sec1_point(false);
        let public = point.as_bytes();
        let shared = mine.diffie_hellman(&theirs.public_key());
        let mut lock = [0u8; 32];
        hkdf::Salt::new(hkdf::HKDF_SHA256, public)
            .extract(shared.raw_secret_bytes())
            .expand(&[LABEL], hkdf::HKDF_SHA256)
            .unwrap()
            .fill(&mut lock)
            .unwrap();
        let said = json!({ "key": key, "body": { "name": "Ada", "answers": { "a": "Tea" } } });
        let locked = Aes256Gcm::new_from_slice(&lock)
            .unwrap()
            .encrypt(
                &Nonce::<Aes256Gcm>::from([7u8; 12]),
                Payload {
                    msg: said.to_string().as_bytes(),
                    aad: format!("{}/{id}", one.name()).as_bytes(),
                },
            )
            .unwrap();
        [public, &[7u8; 12], &locked].concat()
    }

    #[test]
    fn only_answers_locked_in_the_opened_page_are_taken() {
        let (one, id) = (a_box("right"), uuid::Uuid::new_v4());
        let sealed = seal(&one, id, "right");
        assert_eq!(open_sealed(&one, id, &sealed).unwrap()["name"], "Ada");
        // The relay, or anyone without the page, has no answer key.
        assert!(open_sealed(&one, id, &seal(&one, id, "wrong")).is_none());
        // Passed off as another answer, or as one for another box.
        assert!(open_sealed(&one, uuid::Uuid::new_v4(), &sealed).is_none());
        assert!(open_sealed(&a_box("right"), id, &sealed).is_none());
        for cut in [0, 65, 77, sealed.len() - 1] {
            assert!(open_sealed(&one, id, &sealed[..cut]).is_none(), "{cut}");
        }
    }

    #[test]
    fn a_box_outlives_a_restart_and_its_link_until_the_relay_deleted_it() {
        let dir = tempfile::tempdir().unwrap();
        let boxes = AnswerBoxes::new(dir.path());
        let for_page = boxes.make("a1", "p1", "key", Some(5)).unwrap();
        assert!(for_page["url"].as_str().unwrap().len() > 64);
        assert!(!for_page.to_string().contains(&boxes.lock()["a1"].secret));
        boxes.keep_only(&["a1".to_string()]);
        assert!(boxes.lock()["a1"].ended_at_ms.is_none());
        boxes.end(&["a1".to_string()]);
        let again = AnswerBoxes::new(dir.path());
        assert!(again.lock()["a1"].ended_at_ms.is_some());
        again.forget("a1");
        assert!(AnswerBoxes::new(dir.path()).lock().is_empty());
    }
}

//! Where the answers of a page's copy online wait while this computer is off: a box on Ghostex's relay
//! (server/answer-box, with the user's decision), which this computer empties when it is back.
//!
//! CDXC:Sharing 2026-12-29 WHY:
//! The relay must not be able to read or make up answers. Each box has a key pair of its own: the public half is inside the locked page, so only a visitor who opened it can lock something for this computer, and with the answers goes the copy's answer key, which the relay never sees (`open_sealed`).
//! The visitor was told their answers were sent, so none may vanish: what this computer can't take is shown to the user with what was written (`notice.rs`), and only then deleted there. Dropped without a word are only what nobody with the page locked, and what came after the user stopped sharing.
//! A box is a file of its own (`sharing/answer-boxes/<share id>.json`), private like a link's, and deleted only once the relay deleted the box: what came in before the user stopped sharing is still collected, then nothing stays there.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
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

use super::notice::{tell_refused, RefusedAnswers};
use crate::server::AppState;

const RELAY: &str = "https://share.ghostex.dev/answers/v1";
/// How often the boxes are looked into while a page has one.
const LOOK: Duration = Duration::from_secs(60);
const LOOK_AT_WORST: Duration = Duration::from_secs(15 * 60);
/// Answers this much newer than the end of their link still count: this computer's clock may be behind the relay's.
const CLOCK_MS: i64 = 5 * 60 * 1000;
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

    /// The relay takes answers until it hears that the link ended, which can be long after.
    fn came_too_late(&self, at_ms: Option<i64>) -> bool {
        self.ended_at_ms
            .is_some_and(|ended| at_ms.is_none_or(|at| at > ended + CLOCK_MS))
    }

    /// Ended so long ago that the relay deleted it by itself.
    fn given_up(&self, now_ms: i64) -> bool {
        self.ended_at_ms
            .is_some_and(|ended| now_ms - ended > GIVE_UP_MS)
    }
}

enum Collected {
    /// Here now, or thrown away: the relay can delete it.
    Taken,
    /// Not on the relay any more.
    Gone,
    /// This computer can't take it. Deleted there once the user was told.
    Refused(RefusedAnswers),
}

pub(super) struct AnswerBoxes {
    dir: PathBuf,
    boxes: Mutex<HashMap<String, AnswerBox>>,
    /// When the last answers of each link came in from here.
    came: Mutex<HashMap<String, VecDeque<Instant>>>,
    /// Refused answers the user has been told about and the relay still has.
    told: Mutex<HashSet<uuid::Uuid>>,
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
            came: Mutex::default(),
            told: Mutex::default(),
            wake: tokio::sync::Notify::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<String, AnswerBox>> {
        self.boxes.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn came_lock(&self) -> MutexGuard<'_, HashMap<String, VecDeque<Instant>>> {
        self.came.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn told_lock(&self) -> MutexGuard<'_, HashSet<uuid::Uuid>> {
        self.told.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn may_come(&self, share_id: &str) -> bool {
        let mut came = self.came_lock();
        super::proxy::answer_may_come(came.entry(share_id.to_string()).or_default())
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
        self.came_lock().remove(share_id);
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
                let given_up = one.given_up(chrono::Utc::now().timestamp_millis());
                let share_id = one.share_id.clone();
                match self.look_into(&state, one).await {
                    Err(_) if given_up => self.forget(&share_id),
                    Err(error) => failed = Some(error),
                    Ok(()) => {}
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
        let (mut refused, mut failed, mut more) = (Vec::new(), None, false);
        for answer in listed["answers"].as_array().into_iter().flatten() {
            let Some(id) = (answer["id"].as_str()).and_then(|id| uuid::Uuid::parse_str(id).ok())
            else {
                continue;
            };
            let over = one.came_too_late(answer["at"].as_i64()) || self.told_lock().contains(&id);
            if !over && !self.may_come(&one.share_id) {
                more = true;
                break;
            }
            // One that fails stays there; the ones after it don't wait for it.
            let done = match over {
                true => self.remove(&one, id).await,
                false => match self.collect(state, &one, id).await {
                    Ok(Collected::Refused(no)) => {
                        refused.push(no);
                        Ok(())
                    }
                    Ok(Collected::Gone) => Ok(()),
                    Ok(Collected::Taken) => self.remove(&one, id).await,
                    Err(error) => Err(error),
                },
            };
            failed = done.err().or(failed);
        }
        if !refused.is_empty() {
            let ids: Vec<uuid::Uuid> = refused.iter().map(|no| no.id).collect();
            let (state, its) = (state.clone(), one.clone());
            let told = tokio::task::spawn_blocking(move || {
                tell_refused(&state, &its.share_id, &its.page_id, &refused)
            });
            if told.await.unwrap_or(false) {
                self.told_lock().extend(&ids);
                for id in ids {
                    failed = self.remove(&one, id).await.err().or(failed);
                }
            } else {
                failed = Some("The user could not be told about refused answers.".to_string());
            }
        }
        if let Some(error) = failed {
            return Err(error);
        }
        if one.ended_at_ms.is_some() && !more {
            ask(&one, Ask::Close).await?.ok()?;
            self.forget(&one.share_id);
        }
        Ok(())
    }

    async fn remove(&self, one: &AnswerBox, id: uuid::Uuid) -> Result<(), String> {
        ask(one, Ask::Remove(id)).await?.ok()?;
        self.told_lock().remove(&id);
        Ok(())
    }

    /// Reads an answer and hands it on as if it had come over the link. An error can pass: the answer
    /// is tried again.
    async fn collect(
        &self,
        state: &Arc<AppState>,
        one: &AnswerBox,
        id: uuid::Uuid,
    ) -> Result<Collected, String> {
        let sealed = ask(one, Ask::Read(id)).await?;
        if sealed.status == 404 {
            return Ok(Collected::Gone);
        }
        let sealed = &sealed.ok()?;
        let Some(mut body) = open_sealed(one, id, sealed) else {
            log(state, "sharing.answerBoxJunk", "not locked for this page");
            return Ok(Collected::Taken);
        };
        let name = body["name"].as_str().unwrap_or_default().to_string();
        let answers = body["answers"].take();
        let taken = crate::visual_pages::submit_outside_answers(
            state.clone(),
            &one.page_id,
            &name,
            answers.clone(),
            Some(id),
        )
        .await;
        match taken {
            Ok(_) => Ok(Collected::Taken),
            // It got here over the link after all.
            Err((StatusCode::CONFLICT, _)) => Ok(Collected::Taken),
            Err((status, error)) if status.is_server_error() => Err(error),
            Err((_, reason)) => {
                log(state, "sharing.answerBoxRefused", &reason);
                Ok(Collected::Refused(RefusedAnswers {
                    id,
                    name,
                    reason,
                    answers,
                }))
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

/// Whether answers can wait there now, so the switch promises nothing that isn't running. BLOCKING.
pub(super) fn relay_is_up() -> bool {
    let agent: ureq::Agent = crate::http_agent::config()
        .max_redirects(0)
        .timeout_global(Some(Duration::from_secs(4)))
        .build()
        .into();
    let url = format!("{}/healthz", relay().trim_end_matches("/v1"));
    let told = agent.get(&url).call().ok();
    told.and_then(|mut told| {
        let body = (told.body_mut().with_config()).limit(4096).read_to_vec();
        serde_json::from_slice::<Value>(&body.ok()?).ok()
    })
    .is_some_and(|told| told["ok"] == true && told["boxes"].is_u64())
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

    /// Made by `leave` of loader.html in the browsers themselves, with keys made for this test.
    #[test]
    fn what_real_browsers_lock_can_be_opened() {
        let one = AnswerBox {
            secret: "f09638ff4b4529d5809de052d1e379ae483cf4cb02173452a47d5f4c0d58f7c5".into(),
            private_key: "f2d8deeeec4d22e893da3dc777dde85e3ec23e96c08c9805190b607cfe92baae".into(),
            ..a_box("right")
        };
        let id = "5b4e8e80-f83f-473a-b134-099512804a47".parse().unwrap();
        for (browser, sealed) in [
            ("Chrome 159", "BByiWq3DuOojNot4-v02toRxZEBUpgiFJNx7J-d-uak5e6dal38RBTYRCgFYngjV6fGNEsVpxqN7PbrdfneuowVC7TFFDK_SHLNTaM4rfoSuSWGX0Kzccvs4QYy1NaMbKEcFAteWsy-gQDXHMcarNHqGvEGERxoPXnIU43ygriKvuZUoKJJTv5xqalnajRFaXMuNpGdvwmLdy7hcIkbKYQX-x6DciF_0F-VaZi685n80tRxzCBOzMsGh"),
            ("Firefox 151", "BDJ63WdS1HkUCsVZliOHi-jLWvAQ5Zg0V8kEF12h90bt3dkKU1XhO5wUhOK9X5G4T68oUNEqFGpNImUvZhoDjs8Ifz7jrq6GUKvyz4KyxMnAYLV1gkNr3WV7r1wq0pnTICdSyV7gaZVsi4Q5IuPF8sGO2j3d6BHGiyWYBAi30mVPxrc-JMEytNWnNXrVVPiRZRfkUmq8cFl1GF6FrHH4PyOyRhgFGnA4tprAu2_xCJiXZXWOKsCvaO2D"),
        ] {
            let sealed = URL_SAFE_NO_PAD.decode(sealed).unwrap();
            let body = open_sealed(&one, id, &sealed).expect(browser);
            assert_eq!(body["name"], "Ada", "{browser}");
            assert_eq!(body["answers"]["What do you bring?"], "Tea, café, 茶");
        }
    }

    #[test]
    fn after_the_link_ended_nothing_new_counts() {
        let mut one = a_box("right");
        assert!(!one.came_too_late(Some(500)) && !one.given_up(i64::MAX));
        one.ended_at_ms = Some(400);
        assert!(!one.came_too_late(Some(400 + CLOCK_MS)));
        assert!(one.came_too_late(Some(401 + CLOCK_MS)) && one.came_too_late(None));
        assert!(!one.given_up(400 + GIVE_UP_MS) && one.given_up(401 + GIVE_UP_MS));
    }

    #[test]
    fn what_waited_comes_in_at_the_pace_of_the_link() {
        let dir = tempfile::tempdir().unwrap();
        let boxes = AnswerBoxes::new(dir.path());
        assert_eq!((0..50).filter(|_| boxes.may_come("a1")).count(), 10);
        assert!(boxes.may_come("b2"));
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

//! Where an app's address may lead, that nothing goes there unasked, and that it stops with the app.

use super::super::tests::{rig, until, Rig};
use super::*;
use crate::outside_apps::store::Closing;

const SECRET: &str = "whsec_MDEyMzQ1Njc4OTAxMjM0NTY3ODkwMTIzNDU2Nzg5MDE=";
const URL: &str = "https://hooks.example.com/ghostex";

type Sent = Arc<Mutex<Vec<(HashMap<&'static str, String>, Value)>>>;

/// A receiver that answers questions and does with the rest what `does` says.
fn receiver(rig: &Rig, does: impl Fn(usize) -> Got + Send + Sync + 'static) -> Sent {
    let sent = Sent::default();
    let kept = sent.clone();
    let stand_in = move |letter: &Letter| {
        let body: Value = serde_json::from_str(&letter.body).unwrap();
        if body["type"] == "verification" {
            return Got::Taken(json!({ "challenge": body["challenge"] }).to_string());
        }
        let mut all = locked(&kept);
        all.push((letter.headers.clone().into_iter().collect(), body));
        does(all.len())
    };
    let hooks = &rig.runtime().events.hooks;
    assert!(hooks.stand_in.set(Box::new(stand_in)).is_ok());
    sent
}

fn wish(url: &str) -> Value {
    json!({
        "name": "chat.finished",
        "delivery": { "mode": "webhook", "url": url, "secret": SECRET },
        "cursor": null,
    })
}

async fn ask(rig: &Rig, params: &Value) -> Result<Value, (i64, Option<Value>)> {
    let got = subscribe(rig.runtime(), &rig.app(), params).await;
    got.map_err(|wrong| (wrong.code, wrong.data))
}

fn hooks_of(rig: &Rig) -> usize {
    locked(&rig.runtime().events.hooks.all).len()
}

#[test]
fn only_the_internets_own_addresses_are_public() {
    let own = |address: &str| is_public(address.parse().unwrap());
    for address in [
        "1.1.1.1",
        "100.63.0.1",
        "172.32.0.1",
        "2606:4700::1111",
        "2a00:1450::1",
    ] {
        assert!(own(address), "{address}");
    }
    for address in [
        "0.0.0.0",
        "10.1.2.3",
        "100.64.0.1",
        "100.127.255.255",
        "127.0.0.1",
        "169.254.169.254",
        "172.16.0.1",
        "172.31.255.255",
        "192.168.1.1",
        "198.19.0.1",
        "224.0.0.1",
        "255.255.255.255",
        "::",
        "::1",
        "::ffff:1.1.1.1",
        "::ffff:127.0.0.1",
        "64:ff9b::7f00:1",
        "64:ff9b:1::1",
        "2001::1",
        "2001:db8::1",
        "2002:7f00:1::",
        "fc00::1",
        "fd12::1",
        "fe80::1",
        "ff02::1",
        "3fff::1",
    ] {
        assert!(!own(address), "{address}");
    }
}

#[test]
fn a_host_that_leads_home_is_refused_by_the_connection_itself() {
    // `post` is the real one here; none of these leaves this computer.
    for url in [
        "https://localhost/x",
        "https://127.0.0.1/x",
        "https://[::1]/x",
        "https://10.0.0.1/",
    ] {
        let key = hmac::Key::new(hmac::HMAC_SHA256, &[1; 32]);
        let letter = Letter::new(url, "sub", "msg_1", &[key], "{}".into());
        let config = crate::http_agent::config().build();
        let timeout = NextTimeout::default();
        let found = PublicOnly::default().resolve(&url.parse().unwrap(), &config, timeout);
        assert!(matches!(found, Err(ureq::Error::HostNotFound)), "{url}");
        assert_eq!(post(&letter), Got::Nothing);
    }
}

#[test]
fn a_letter_is_signed_with_its_time() {
    let keys = [[1; 32], [2; 32]].map(|key| hmac::Key::new(hmac::HMAC_SHA256, &key));
    let letter = Letter::new(URL, "sub_1", "msg_1", &keys, "{\"a\":1}".into());
    let header = |name: &str| {
        let found = letter.headers.iter().find(|header| header.0 == name);
        found.unwrap().1.clone()
    };
    let signed = format!("msg_1.{}.{{\"a\":1}}", header("webhook-timestamp"));
    let signatures = header("webhook-signature");
    let signatures: Vec<&str> = signatures.split(' ').collect();
    assert_eq!(signatures.len(), 2);
    for (key, signature) in keys.iter().zip(signatures) {
        let tag = STANDARD
            .decode(signature.strip_prefix("v1,").unwrap())
            .unwrap();
        assert!(hmac::verify(key, signed.as_bytes(), &tag).is_ok());
    }
}

#[tokio::test]
async fn addresses_and_secrets_that_are_not_right_are_refused() {
    let rig = rig();
    let sent = receiver(&rig, |_| Got::Taken(String::new()));
    for url in [
        "http://hooks.example.com/",
        "https://hooks.example.com:8443/",
        "https://me:word@hooks.example.com/",
        "https://hooks.example.com/#x",
        "ftp://hooks.example.com/",
        "hooks",
    ] {
        assert_eq!(ask(&rig, &wish(url)).await.unwrap_err().0, -32602, "{url}");
    }
    for secret in [
        "",
        "whsec_",
        "whsec_c2hvcnQ=",
        "MDEyMzQ1Njc4OTAxMjM0NTY3ODkwMTIzNDU2Nzg5MDE=",
    ] {
        let mut asked = wish(URL);
        asked["delivery"]["secret"] = json!(secret);
        assert_eq!(ask(&rig, &asked).await.unwrap_err().0, -32602, "{secret}");
    }
    let mut asked = wish(URL);
    asked["arguments"] = json!({ "projects": [rig.diary.0] });
    assert_eq!(ask(&rig, &asked).await.unwrap_err().0, -32602);
    assert!(locked(&sent).is_empty() && hooks_of(&rig) == 0);
}

#[tokio::test]
async fn an_address_that_does_not_answer_gets_nothing() {
    let rig = rig();
    let asked = Arc::new(Mutex::new(0));
    let count = asked.clone();
    // Each kind of failure in turn.
    let stand_in = move |_: &Letter| {
        let mut count = locked(&count);
        *count += 1;
        match *count {
            1 => Got::Nothing,
            2 => Got::Refused,
            3 => Got::Taken(String::new()),
            _ => Got::Taken("{\"challenge\":\"other\"}".into()),
        }
    };
    let hooks = &rig.runtime().events.hooks;
    assert!(hooks.stand_in.set(Box::new(stand_in)).is_ok());
    let failed = (-32027, Some(json!({ "reason": "challenge_failed" })));
    for _ in 0..QUESTIONS.1 {
        assert_eq!(ask(&rig, &wish(URL)).await, Err(failed.clone()));
    }
    // And after a few, the host is left alone.
    assert_eq!(ask(&rig, &wish(URL)).await.unwrap_err().0, -32025);
    rig.happens(What::Finished, &rig.shop);
    assert_eq!((*locked(&asked), hooks_of(&rig)), (QUESTIONS.1, 0));
}

#[tokio::test]
async fn events_go_out_until_the_app_is_switched_off() {
    let rig = rig();
    let sent = receiver(&rig, |_| Got::Taken(String::new()));
    let begun = ask(&rig, &wish(URL)).await.unwrap();
    assert_eq!(begun["truncated"], false);
    rig.happens(What::Finished, &rig.diary);
    rig.happens(What::Finished, &rig.shop);
    until(|| locked(&sent).len() == 1).await;
    let (headers, body) = locked(&sent)[0].clone();
    assert_eq!(body["name"], "chat.finished");
    assert_eq!(body["data"]["title"], "Shop chat");
    assert_eq!(json!(headers["x-mcp-subscription-id"]), begun["id"]);

    // Asked for again, it is the same one, renewed.
    let again = ask(&rig, &wish(URL)).await.unwrap();
    assert_eq!(again["id"], begun["id"]);
    assert_eq!(again["deliveryStatus"]["active"], true);
    assert_eq!(hooks_of(&rig), 1);

    let app = rig.app().id;
    let _ = rig.state.outside_apps.close(Closing::AppOff(app)).await;
    rig.happens(What::Finished, &rig.shop);
    until(|| hooks_of(&rig) == 0).await;
    assert_eq!(locked(&sent).len(), 1);
}

#[tokio::test]
async fn nothing_goes_out_that_the_user_took_away_while_it_was_read() {
    let app = || "app-1".to_string();
    for (closing, stay) in [
        (Closing::AppOff(app()), 0),
        (Closing::OnlyProjects(app(), Vec::new()), 1),
    ] {
        let rig = rig();
        let sent = receiver(&rig, |_| Got::Taken(String::new()));
        ask(&rig, &wish(URL)).await.unwrap();
        rig.while_reading(closing);
        rig.runtime().events.wake();
        until(|| rig.runtime().has_read()).await;
        rig.runtime().events.wake();
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!((locked(&sent).len(), hooks_of(&rig)), (0, stay));
    }
}

#[tokio::test]
async fn an_event_is_not_sent_again_once_the_app_is_off() {
    let rig = rig();
    let runtime = rig.runtime().clone();
    let sent = receiver(&rig, move |_| {
        let _ = runtime.store.close(Closing::AppOff("app-1".into()));
        Got::Nothing
    });
    ask(&rig, &wish(URL)).await.unwrap();
    rig.happens(What::Finished, &rig.shop);
    until(|| hooks_of(&rig) == 0).await;
    assert_eq!(locked(&sent).len(), 1);
}

#[tokio::test]
async fn unsubscribing_ends_it() {
    let rig = rig();
    receiver(&rig, |_| Got::Taken(String::new()));
    ask(&rig, &wish(URL)).await.unwrap();
    let over = unsubscribe(rig.runtime(), &rig.app(), &wish(URL)).await;
    assert_eq!((over.ok(), hooks_of(&rig)), (Some(json!({})), 0));
}

#[tokio::test]
async fn what_does_not_arrive_is_sent_again_as_the_same_message() {
    let rig = rig();
    let sent = receiver(&rig, |count| match count {
        1 | 2 => Got::Nothing,
        _ => Got::Taken(String::new()),
    });
    ask(&rig, &wish(URL)).await.unwrap();
    rig.happens(What::Finished, &rig.shop);
    until(|| locked(&sent).len() == 3).await;
    let sent = locked(&sent).clone();
    let ids: Vec<_> = sent
        .iter()
        .map(|(headers, _)| &headers["webhook-id"])
        .collect();
    assert!(ids[0] == ids[1] && ids[1] == ids[2]);
    assert_eq!(sent[0].1["eventId"], sent[2].1["eventId"]);
}

#[tokio::test]
async fn an_address_that_stays_silent_is_left_alone_until_it_is_renewed() {
    let rig = rig();
    let sent = receiver(&rig, |_| Got::Nothing);
    ask(&rig, &wish(URL)).await.unwrap();
    for _ in 0..GIVEN_UP_MAX + 2 {
        rig.happens(What::Finished, &rig.shop);
    }
    let all = GIVEN_UP_MAX as usize * (PAUSES.len() + 1);
    until(|| locked(&sent).len() == all).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(locked(&sent).len(), all);
    let renewed = ask(&rig, &wish(URL)).await.unwrap();
    assert_eq!(renewed["deliveryStatus"]["active"], false);
    until(|| locked(&sent).len() > all).await;
}

#[tokio::test]
async fn an_address_that_says_gone_gets_no_more() {
    let rig = rig();
    let sent = receiver(&rig, |_| Got::Gone);
    ask(&rig, &wish(URL)).await.unwrap();
    rig.happens(What::Finished, &rig.shop);
    until(|| hooks_of(&rig) == 0).await;
    rig.happens(What::Finished, &rig.shop);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(locked(&sent).len(), 1);
}

#[tokio::test]
async fn an_app_gets_only_so_many() {
    let rig = rig();
    receiver(&rig, |_| Got::Taken(String::new()));
    for at in 0..PER_APP {
        let url = format!("https://h{at}.example.com/");
        ask(&rig, &wish(&url)).await.unwrap();
    }
    let more = ask(&rig, &wish("https://more.example.com/")).await;
    assert_eq!(more.unwrap_err().0, -32025);
}

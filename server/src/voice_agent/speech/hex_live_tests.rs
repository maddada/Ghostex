//! Hex hears a recording while it is made: the pieces a client sends while recording reach a fake Hex
//! as 16 kHz audio, its words come back as the words so far, a long recording has its text from the
//! live transcription, and whenever there is none (an older Hex, a missing piece, a short recording)
//! the caller is told to transcribe the file.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::json;

use super::hex_live::{self, joined, Heard, Start};

const TOKEN: &str = "hex_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const LONG: Duration = Duration::from_secs(40);
const PIECE: usize = 36_000;

#[test]
fn finished_parts_and_the_current_guess_read_as_one_text() {
    let mut heard = Heard::default();
    heard.take(
        &json!({"type": "partial", "segment": 0, "stable": "Four score", "tentative": " and"}),
    );
    assert_eq!(heard.text(), "Four score and");
    heard.take(&json!({"type": "segment", "segment": 0, "text": "Four score and seven."}));
    heard.take(&json!({"type": "partial", "segment": 1, "stable": "", "tentative": "Years"}));
    assert_eq!(heard.text(), "Four score and seven. Years");
    // A guess that arrives after its part is finished never replaces it.
    heard.take(&json!({"type": "partial", "segment": 0, "stable": "Fore", "tentative": ""}));
    assert_eq!(heard.text(), "Four score and seven. Years");
    heard.take(&json!({"type": "state", "state": "listening"}));
    assert_eq!(heard.text(), "Four score and seven. Years");
}

/// Words cut out with the noise would be missing from what the user sees and from "over".
#[test]
fn only_noise_long_after_the_last_word_is_taken_out() {
    const SECOND: usize = 32_000;
    // Three seconds with words, then noise in pieces of three quarters of a second.
    let (mut part, mut pauses) = (vec![1_u8; 3 * SECOND], vec![SECOND]);
    let settled = part.len();
    for piece in 0..40_u8 {
        part.extend(vec![100 + piece; SECOND * 3 / 4]);
        let newest = part[part.len() - 2 * SECOND..].to_vec();
        hex_live::without_noise(&mut part, settled, &mut pauses);
        assert!(part[..settled].iter().all(|byte| *byte == 1));
        assert!(part.ends_with(&newest));
        assert!(part.len() <= settled + 5 * SECOND);
    }
    assert_eq!(pauses, [SECOND, settled + SECOND]);
}

#[test]
fn a_cut_before_a_capital_ends_the_sentence_unless_it_has_its_mark() {
    let parts = |parts: &[&str]| {
        parts
            .iter()
            .map(|part| part.to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        joined(&parts(&["all men are created equal", "Now we are engaged"])),
        "all men are created equal. Now we are engaged"
    );
    assert_eq!(
        joined(&parts(&[
            "what we say here",
            " but it can",
            "",
            "Never, ",
            "Is it?",
            "Yes"
        ])),
        "what we say here but it can. Never, Is it? Yes"
    );
    assert_eq!(joined(&[]), "");
}

/// What the fake Hex was asked, and the audio it was given.
#[derive(Default)]
struct Seen {
    requests: Vec<String>,
    audio: Vec<u8>,
}

/// A Hex whose discovery file is in `home`; `streams` is whether it has the live transcription.
fn fake_hex(home: &Path, streams: bool) -> Arc<Mutex<Seen>> {
    let listener = TcpListener::bind("127.0.0.1:0").expect("free port");
    let port = listener.local_addr().expect("addr").port();
    std::fs::write(
        home.join("local-api.json"),
        json!({"port": port, "token": TOKEN, "apiVersion": "2", "pid": std::process::id()})
            .to_string(),
    )
    .expect("discovery");
    let seen = Arc::new(Mutex::new(Seen::default()));
    let record = seen.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let record = record.clone();
            std::thread::spawn(move || serve(stream, streams, &record));
        }
    });
    seen
}

fn answer(stream: &mut TcpStream, status: u16, body: &str) {
    let _ = write!(
        stream,
        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
}

fn serve(mut stream: TcpStream, streams: bool, seen: &Mutex<Seen>) {
    let mut reader = BufReader::new(stream.try_clone().expect("clone"));
    let mut request = String::new();
    let _ = reader.read_line(&mut request);
    let mut length = 0;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).is_err() || line.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                length = value.trim().parse().unwrap_or(0);
            }
        }
    }
    let mut body = vec![0u8; length];
    let _ = reader.read_exact(&mut body);
    let request = request.trim_end().trim_end_matches(" HTTP/1.1").to_string();
    seen.lock().unwrap().requests.push(request.clone());
    match request.as_str() {
        "GET /health" => answer(
            &mut stream,
            200,
            r#"{"version": "3.9.1", "apiVersion": "2"}"#,
        ),
        "GET /models" => answer(
            &mut stream,
            200,
            &json!([{"id": "m", "name": "M", "installed": true, "verified": true, "managed": false,
                "languages": ["en"], "supportsLanguageDetection": false}])
            .to_string(),
        ),
        "POST /streams" if streams => answer(
            &mut stream,
            201,
            r#"{"id": 7, "ownerToken": "owner", "language": "en"}"#,
        ),
        "GET /streams/7/events" => {
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n"
            );
            for event in [
                json!({"type": "segment", "segment": 0, "text": "Four score."}),
                json!({"type": "partial", "segment": 1, "stable": "And", "tentative": " seven"}),
            ] {
                let _ = write!(stream, "data: {event}\n\n");
            }
        }
        "POST /streams/7/audio" => {
            seen.lock().unwrap().audio.extend(body);
            answer(&mut stream, 204, "");
        }
        "POST /streams/7/finish" => answer(
            &mut stream,
            200,
            r#"{"text": "Four score. And seven Years ago our fathers", "segments": [{"text": "Four score."}, {"text": "And seven"}, {"text": "Years ago"}, {"text": "our fathers"}]}"#,
        ),
        "POST /streams/7/cancel" | "POST /streams/7/heartbeat" => answer(&mut stream, 204, ""),
        _ if request.starts_with("POST /transcriptions") => answer(
            &mut stream,
            200,
            r#"{"transcript": "warm", "durationMs": 1}"#,
        ),
        _ => answer(&mut stream, 404, r#"{"code": "not_found"}"#),
    }
}

/// A 24 kHz recording as clients make it, `seconds` long.
fn recording(seconds: usize) -> Vec<u8> {
    let mut wav = super::wav::with_header(&vec![1u8; seconds * 48_000]);
    wav[24..28].copy_from_slice(&24_000u32.to_le_bytes());
    wav[28..32].copy_from_slice(&48_000u32.to_le_bytes());
    wav
}

fn start(home: &Path) -> Option<Start> {
    Some(Start {
        discovery: home.join("local-api.json"),
        model: None,
        language: Some("en".to_string()),
        words_needed: false,
    })
}

/// Sends the whole recording in pieces, skipping piece `missing`; answers the last words so far.
fn send(home: &Path, id: &str, wav: &[u8], missing: Option<usize>) -> Option<String> {
    let mut words = None;
    for (number, piece) in wav.chunks(PIECE).enumerate() {
        if Some(number) != missing {
            let done = (number + 1) * PIECE >= wav.len();
            words = hex_live::piece(id, (number * PIECE) as u64, piece, done, || start(home));
        }
    }
    words
}

fn wait_until(what: &str, mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !ready() {
        assert!(Instant::now() < deadline, "never happened: {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn asked(seen: &Mutex<Seen>, request: &str) -> bool {
    let seen = seen.lock().unwrap();
    seen.requests.iter().any(|said| said.starts_with(request))
}

#[test]
fn a_long_recording_has_its_words_while_recording_and_its_text_from_the_live_transcription() {
    let home = tempfile::tempdir().expect("temp");
    let seen = fake_hex(home.path(), true);
    let wav = recording(3);
    let (most, last) = wav.split_at(2 * PIECE);
    send(home.path(), "live-long", most, None);
    // A piece sent again after a lost answer is not heard twice.
    wait_until("the words so far", || {
        hex_live::piece("live-long", PIECE as u64, &most[PIECE..], false, || None).as_deref()
            == Some("Four score. And seven")
    });
    hex_live::piece("live-long", most.len() as u64, last, true, || None);
    let text = hex_live::finish("live-long", wav.len() as u64, LONG, Some("en"));
    assert_eq!(
        text.as_deref(),
        Some("Four score. And seven. Years ago our fathers")
    );
    let heard = seen.lock().unwrap().audio.len() as i64;
    let expected = 3 * 32_000;
    assert!((heard - expected).abs() <= 64, "3 s at 16 kHz, got {heard}");
    assert!(!asked(&seen, "POST /streams/7/cancel"));
}

#[test]
fn a_short_recording_is_transcribed_from_its_file_after_hex_let_go_of_the_live_one() {
    let home = tempfile::tempdir().expect("temp");
    let seen = fake_hex(home.path(), true);
    let wav = recording(3);
    send(home.path(), "live-short", &wav, None);
    let short = Duration::from_secs(3);
    assert_eq!(
        hex_live::finish("live-short", wav.len() as u64, short, None),
        None
    );
    assert!(asked(&seen, "POST /streams/7/cancel"));
    assert!(!asked(&seen, "POST /streams/7/finish"));
}

#[test]
fn a_missing_piece_or_another_language_means_the_file_is_transcribed() {
    let home = tempfile::tempdir().expect("temp");
    let seen = fake_hex(home.path(), true);
    let wav = recording(3);
    let bytes = wav.len() as u64;
    send(home.path(), "live-gap", &wav, Some(1));
    assert_eq!(hex_live::finish("live-gap", bytes, LONG, None), None);
    wait_until("the stream is cancelled", || {
        asked(&seen, "POST /streams/7/cancel")
    });
    send(home.path(), "live-german", &wav, None);
    assert_eq!(
        hex_live::finish("live-german", bytes, LONG, Some("de")),
        None
    );
}

#[test]
fn an_older_hex_gets_the_first_words_so_its_model_is_loaded() {
    let home = tempfile::tempdir().expect("temp");
    let seen = fake_hex(home.path(), false);
    let wav = recording(3);
    send(home.path(), "live-old", &wav, None);
    assert_eq!(
        hex_live::finish("live-old", wav.len() as u64, LONG, None),
        None
    );
    assert!(asked(&seen, "POST /transcriptions?model=m"));
}

#[test]
fn a_finished_file_uploaded_afterwards_and_another_engine_start_nothing() {
    let home = tempfile::tempdir().expect("temp");
    let wav = recording(20);
    let started = std::cell::Cell::new(false);
    let note = || {
        started.set(true);
        start(home.path())
    };
    // The desktop's first piece of a finished recording is 512 KB.
    hex_live::piece("live-upload", 0, &wav[..512 * 1024], false, note);
    assert!(!started.get());
    hex_live::piece("live-engine", 0, &wav[..PIECE], false, || None);
    assert_eq!(
        hex_live::finish("live-engine", wav.len() as u64, LONG, None),
        None
    );
}

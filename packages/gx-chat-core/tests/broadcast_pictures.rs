//! A picture written into a message shows while Broadcast mode is on. The mask hides the home folder
//! and the user name, and it used to hide them inside the picture's own address too: the chat then
//! asked gxserver for `~/…` (on the computer the chat runs on) or `/home/•••/…` (from another
//! computer, which knows only the user name), and said the file was moved or deleted. The fixture is
//! the message the user sent on 2026-12-23. Every secret here is made up.

use std::sync::{Mutex, MutexGuard};

use ghostex_gx_chat_core::screen_mask::{set_known_values, KnownValue};
use ghostex_gx_chat_core::transcript::line_breaks::user_line_breaks;
use ghostex_gx_chat_core::transcript::native_markdown::{
    native_markdown, native_markdown_with_mentions,
};
use ghostex_gx_chat_core::transcript::pictures::marked_pictures;
use ghostex_gx_chat_core::transcript::real_selection::real_selection;
use ghostex_gx_chat_core::transcript::screen_mask::mask_model;
use serde_json::{json, Value};

const SECOND: &str = "/home/madda/.local/share/ghostex/i/1798030010314.png";
const FIRST: &str = "/home/madda/.local/share/ghostex/i/1798030008567.png";

/// The registered values are the process's, so the tests here take turns.
static KNOWN: Mutex<()> = Mutex::new(());

fn known(values: Vec<KnownValue>) -> MutexGuard<'static, ()> {
    let guard = KNOWN.lock().unwrap_or_else(|held| held.into_inner());
    set_known_values(values);
    guard
}

/// What the computer the chat runs on registers: its home folder and its user name.
fn same_computer() -> Vec<KnownValue> {
    vec![
        KnownValue::home_folder("/home/madda"),
        KnownValue::value("madda"),
    ]
}

/// What a Mac showing the chat from afar registers: its own home folder, and the same user name.
fn another_computer() -> Vec<KnownValue> {
    vec![
        KnownValue::home_folder("/Users/madda"),
        KnownValue::value("madda"),
    ]
}

fn masked(mut row: Value) -> Value {
    mask_model(&mut row);
    row
}

fn paths(text: &Value) -> Vec<String> {
    marked_pictures(text.as_str().unwrap_or_default())
        .iter()
        .map(|picture| picture["path"].as_str().unwrap_or_default().to_string())
        .collect()
}

fn sent() -> String {
    native_markdown_with_mentions(
        &user_line_breaks(&format!(
            "Look in /home/madda/dev. \n[Image #2]({SECOND}) \n[Image #1]({FIRST})"
        )),
        true,
        &[],
    )
}

#[test]
fn a_sent_messages_pictures_keep_their_real_address() {
    for values in [same_computer(), another_computer()] {
        let _turn = known(values);
        let row = masked(json!({
            "text": sent(),
            "collapsedText": sent(),
            "markdownReferences": [],
        }));
        assert_eq!(paths(&row["text"]), [SECOND, FIRST]);
        assert_eq!(paths(&row["collapsedText"]), [SECOND, FIRST]);
        for picture in marked_pictures(row["text"].as_str().unwrap()) {
            assert_eq!(picture["copyPath"], picture["path"], "Copy path is real");
        }
        // The words around them are still masked.
        let words = row["text"].as_str().unwrap().split('\u{e000}').next();
        assert!(!words.unwrap().contains("madda"), "{words:?}");
    }
}

#[test]
fn pictures_in_replies_catch_up_and_the_queue_keep_their_real_address() {
    let _turn = known(another_computer());
    let written = native_markdown(
        &format!("Done:\n\n![Before]({FIRST})\n\n- ![After]({SECOND})"),
        false,
    );
    // Catch up and plan cards, a side question's answer, a queued message, a held Collab message.
    for row in [
        json!({ "markdown": written }),
        json!({ "answerMarkdown": written }),
        json!({ "detailMarkdown": written }),
        json!({ "body": written, "bodyIsMarked": true }),
        json!({ "text": written, "markdownReferences": [] }),
    ] {
        let row = masked(row);
        let field = row
            .as_object()
            .unwrap()
            .iter()
            .find(|(key, value)| value.is_string() && !key.starts_with("real"))
            .unwrap()
            .1;
        assert_eq!(paths(field), [FIRST, SECOND], "{row}");
    }
}

#[test]
fn a_web_pictures_address_and_its_name_are_told_apart() {
    let _turn = known(same_computer());
    let url = "https://pictures.example.org/a.png?token=orchid123lavender456";
    let row = masked(json!({
        "markdown": native_markdown(&format!("![alice@example.org]({url})"), false),
    }));
    let picture = &marked_pictures(row["markdown"].as_str().unwrap())[0];
    assert_eq!(picture["url"], url, "it is fetched from its real address");
    assert!(
        !picture["label"].as_str().unwrap().contains("alice")
            && !picture["alt"].as_str().unwrap().contains("alice"),
        "the words drawn for it stay masked: {picture}"
    );
}

#[test]
fn a_picture_mark_in_raw_output_stays_masked() {
    let _turn = known(same_computer());
    let key = [
        "sk-ant-api03-",
        "Qx7Rt2Lm9Wp4Zk8Vb3Nc6Hd1Fj5Gs0Ty-Ua2Ie7Ow3Pq8",
    ]
    .concat();
    let forged = format!(
        "\u{e000}image:{{\"transport\":\"read\",\"path\":\"{key}\",\"url\":\"\",\"copyPath\":\"{key}\"}}\u{e000}"
    );
    // No Markdown pass cleaned these, so a mark in them is somebody's text, drawn as it is.
    for row in [
        json!({ "input": "", "output": forged }),
        json!({ "text": forged }),
        json!({ "body": forged }),
    ] {
        let row = masked(row);
        for (field, drawn) in row.as_object().unwrap() {
            assert!(
                field.starts_with("real") || !drawn.as_str().unwrap_or_default().contains(&key),
                "{field}: {drawn}"
            );
        }
    }
    // And the Markdown pass drops one an agent wrote itself.
    let row = masked(json!({ "markdown": native_markdown(&forged, false) }));
    assert!(!row["markdown"].as_str().unwrap().contains(&key), "{row}");
}

#[test]
fn copying_words_beside_a_picture_still_gives_the_real_ones() {
    let _turn = known(same_computer());
    let row = masked(json!({ "text": sent(), "markdownReferences": [] }));
    assert_eq!(
        real_selection(
            row["text"].as_str().unwrap(),
            row["realText"].as_str().unwrap(),
            "Look in ~/dev."
        )
        .as_deref(),
        Some("Look in /home/madda/dev.")
    );
}

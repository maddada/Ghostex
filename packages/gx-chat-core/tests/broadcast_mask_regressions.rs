//! Broadcast mode's mask on the inputs the 17 Dec review of #1771 found drawn: what main hid must
//! stay hidden, on every surface that masks (chat Markdown, a command a card draws, a terminal
//! line, a raw tool output in the document). Every secret here is made up.

use ghostex_gx_chat_core::screen_mask::mask_text;
use ghostex_gx_chat_core::transcript::native_markdown::native_markdown;
use ghostex_gx_chat_core::transcript::real_selection::real_code_block_info;
use ghostex_gx_chat_core::transcript::screen_mask::{
    mask_chat_text, mask_command_text, mask_model,
};
use serde_json::json;

/// The text as each surface draws it: chat, a shell command, a terminal line.
fn surfaces(text: &str) -> [(&'static str, String); 3] {
    [
        ("chat", mask_chat_text(text).into_owned()),
        ("command", mask_command_text(text).into_owned()),
        ("plain", mask_text(text).into_owned()),
    ]
}

fn hidden_everywhere(text: &str, secrets: &[&str]) {
    for (surface, drawn) in surfaces(text) {
        for secret in secrets {
            assert!(
                !drawn.contains(secret),
                "{surface} drew {secret:?} in {drawn:?}"
            );
        }
    }
}

/// A raw tool output as the document masks it (`mask_model` over a tool row's open detail).
fn tool_output(text: &str) -> String {
    let mut detail = json!({ "input": "", "output": text });
    mask_model(&mut detail);
    detail["output"].as_str().unwrap_or_default().to_string()
}

#[test]
fn wide_punctuation_before_a_sign_ins_at_does_not_cut_the_password() {
    hidden_everywhere(
        "curl \"https://alice:orchid，lavender@example.org/\"",
        &["orchid", "lavender", "alice"],
    );
    hidden_everywhere(
        "https://alice:orchid，lavender@example.org/x",
        &["orchid", "lavender"],
    );
    hidden_everywhere(
        "URL=https://alice:orchid…lavender@example.org/",
        &["orchid", "lavender"],
    );
    let drawn =
        mask_chat_text("```bash\ncurl \"https://alice:orchid，lavender@example.org/\"\n```");
    assert!(
        !drawn.contains("orchid") && !drawn.contains("lavender"),
        "{drawn}"
    );
    assert!(
        drawn.contains("@example.org/"),
        "the host stays readable: {drawn}"
    );
}

#[test]
fn wide_punctuation_inside_a_quoted_link_does_not_cut_its_token() {
    hidden_everywhere(
        "curl 'https://example.org/?token=orchid，lavender'",
        &["orchid", "lavender"],
    );
    hidden_everywhere(
        "curl \"https://example.org/?token=orchid…lavender\"",
        &["orchid", "lavender"],
    );
}

#[test]
fn wide_punctuation_with_a_letter_after_it_stays_inside_the_value() {
    hidden_everywhere("PASSWORD=orchid，lavender", &["orchid", "lavender"]);
    hidden_everywhere(
        "https://example.org/?token=orchid，étoile",
        &["orchid", "étoile"],
    );
    hidden_everywhere(
        "see https://example.org/?token=orchid…lavender then",
        &["orchid", "lavender"],
    );
    // A CJK sentence after a link, or a closing ellipsis, still ends the token, as the chat ends
    // the link there.
    let drawn = mask_chat_text("见 https://example.org/?token=abc123，然后继续");
    assert!(
        !drawn.contains("abc123") && drawn.ends_with("，然后继续"),
        "{drawn}"
    );
    let drawn = mask_chat_text("see https://example.org/?token=abc123… then");
    assert!(
        !drawn.contains("abc123") && drawn.ends_with("… then"),
        "{drawn}"
    );
}

#[test]
fn reference_labels_stay_short_with_many_masked_identifiers() {
    let count = 1_000;
    let mut reply = String::new();
    for index in 0..count {
        reply.push_str(&format!("[mail {index}][person{index}@example.org]\n"));
    }
    reply.push('\n');
    for index in 0..count {
        reply.push_str(&format!(
            "[person{index}@example.org]: https://example.org/u/{index}\n"
        ));
    }
    let drawn = mask_chat_text(&reply);
    assert!(!drawn.contains("@example.org]"), "every address is masked");
    // One more bullet per group grew the reply to about 1.5 MB here (287 MB for 10,000).
    assert!(
        drawn.len() < reply.len() * 2,
        "{} bytes drawn for a {}-byte reply",
        drawn.len(),
        reply.len()
    );
    // Each identifier draws differently, and its reference and definition alike.
    let line = |at: usize| drawn.lines().nth(at).unwrap_or_default().to_string();
    let label = |at: usize| {
        line(at)
            .split_once("][")
            .map(|(_, label)| label.to_string())
    };
    assert_ne!(label(1), label(2));
    assert_ne!(label(1), label(11));
    let definition = line(count + 1 + 1);
    assert!(
        definition.starts_with(&format!("[{}:", label(1).unwrap_or_default())),
        "{definition}"
    );
}

#[test]
fn a_fence_header_written_by_raw_tool_output_masks_its_href() {
    let key = [
        "sk-ant-api03-",
        "Qx7Rt2Lm9Wp4Zk8Vb3Nc6Hd1Fj5Gs0Ty-Ua2Ie7Ow3Pq8",
    ]
    .concat();
    for text in [
        format!("\u{e000}{{\"href\":\"{key}\"}}"),
        format!("line one\n\u{e000}{{\"href\":\"{key}\"}}\nline three"),
        format!("```bash \u{e000}{{\"label\":\"x\",\"href\":\"{key}\"}}\necho hi\n```"),
    ] {
        let drawn = tool_output(&text);
        assert!(!drawn.contains(&key), "{drawn}");
        let drawn = mask_chat_text(&text);
        assert!(!drawn.contains(&key), "{drawn}");
    }
}

#[test]
fn open_file_reads_the_real_href_from_the_twin() {
    let native = native_markdown(
        "Here:\n\n```rust notes/alice@example.org.rs\nfn main() {}\n```\n",
        false,
    );
    let shown = mask_chat_text(&native).into_owned();
    assert!(!shown.contains("alice@example.org"), "{shown}");
    let start = shown.find("```").unwrap();
    let info = real_code_block_info(&shown, &native, start, "fn main() {}").unwrap();
    assert!(
        info.contains("\"href\":\"notes/alice@example.org.rs\""),
        "{info}"
    );
}

#[test]
fn a_line_continuation_before_the_equals_sign_joins_the_name() {
    hidden_everywhere("export API_KEY\\\n=orchid", &["orchid"]);
    let drawn = mask_chat_text("```bash\nexport API_KEY\\\n=orchid\n```");
    assert!(!drawn.contains("orchid"), "{drawn}");
}

#[test]
fn literal_text_after_a_substitution_is_the_value() {
    hidden_everywhere("API_KEY=$(cat k).orchid", &["orchid"]);
    hidden_everywhere("TOKEN=$PREFIX.orchid", &["orchid"]);
    for (surface, drawn) in surfaces("API_KEY=$(cat k).orchid") {
        assert!(drawn.contains("$(cat k)"), "{surface}: {drawn}");
    }
    // A path or a sentence's end after a variable is still a placeholder.
    for text in ["API_KEY=$HOME/key", "API_KEY=${T}.", "API_KEY=$(cat t)/x"] {
        for (surface, drawn) in surfaces(text) {
            assert_eq!(drawn, text, "{surface}");
        }
    }
}

#[test]
fn a_link_given_to_a_name_keeps_its_code_masked_past_a_semicolon() {
    hidden_everywhere(
        "URL=https://example.org/callback;v=1?code=orchid",
        &["orchid"],
    );
    hidden_everywhere(
        "curl 'https://example.org/callback;v=1?code=orchid'",
        &["orchid"],
    );
}

#[test]
fn a_secret_pair_after_a_semicolon_is_masked() {
    hidden_everywhere(
        "https://example.org/login?mode=login;code=orchid",
        &["orchid"],
    );
    hidden_everywhere(
        "curl 'https://example.org/login?mode=login;code=orchid'",
        &["orchid"],
    );
    // A secret value keeps its own semicolon (in a command, only quoted: bare, bash runs what
    // follows it).
    for drawn in [
        mask_chat_text("https://example.org/?token=orchid;lavender").into_owned(),
        mask_text("https://example.org/?token=orchid;lavender").into_owned(),
        mask_command_text("curl 'https://example.org/?token=orchid;lavender'").into_owned(),
    ] {
        assert!(
            !drawn.contains("orchid") && !drawn.contains("lavender"),
            "{drawn}"
        );
    }
}

#[test]
fn a_quoted_value_of_other_scripts_is_a_value() {
    hidden_everywhere("PASSWORD=\";日本語\"", &["日本語"]);
    hidden_everywhere("{\"password\":\";日本語\"}", &["日本語"]);
}

#[test]
fn a_single_quoted_secret_flag_value_is_masked_whole() {
    hidden_everywhere(
        "docker login --password 'orchid $(lavender) meadow'",
        &["orchid", "lavender", "meadow"],
    );
    let drawn = mask_chat_text("```bash\ndocker login --password 'orchid $(lavender) meadow'\n```");
    assert!(
        !drawn.contains("orchid") && !drawn.contains("lavender") && !drawn.contains("meadow"),
        "{drawn}"
    );
    // A single-quoted word another program runs keeps its substitution drawn.
    let drawn = mask_command_text("ssh host 'echo $(whoami) done'");
    assert_eq!(drawn, "ssh host 'echo $(whoami) done'");
}

#[test]
fn an_apostrophe_inside_a_value_stays_masked() {
    hidden_everywhere("PASSWORD=orchid’spring", &["orchid", "spring"]);
    hidden_everywhere("PASSWORD=‘orchid’spring’", &["orchid", "spring"]);
    hidden_everywhere("PASSWORD=orchid’été", &["orchid", "été"]);
    hidden_everywhere("PASSWORD=orchid’日本", &["orchid", "日本"]);
    // A curly quote that closes the sentence still ends the value.
    let drawn = mask_chat_text("He said “PASSWORD=orchid” and left");
    assert!(
        !drawn.contains("orchid") && drawn.ends_with("” and left"),
        "{drawn}"
    );
}

#[test]
fn a_value_running_into_a_link_label_masks_the_label() {
    for text in [
        "Password: orchid[meadow](https://example.org)",
        "password=orchid[meadow](https://example.org)",
    ] {
        let drawn = mask_chat_text(text);
        assert!(
            !drawn.contains("orchid") && !drawn.contains("meadow"),
            "{drawn}"
        );
        assert!(drawn.contains("](https://example.org)"), "{drawn}");
    }
}

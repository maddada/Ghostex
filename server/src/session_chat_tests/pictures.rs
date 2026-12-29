//! Tests that inline tool screenshots and Claude pasted images are saved to `<data>/i/` only when
//! a chat is actually opened (GitHub #2871), that cache hits upgrade cleanly when an unopened chat
//! is opened later, and that existing saved pictures remain readable.

use super::*;
use base64::{engine::general_purpose::STANDARD as BASE64_STANDARD, Engine as _};
use sha2::{Digest, Sha256};

/// Builds a valid minimal PNG with a unique trailing chunk so every test gets its own content hash.
fn unique_png_base64(tag: &str) -> String {
    let mut bytes = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    bytes.extend_from_slice(tag.as_bytes());
    BASE64_STANDARD.encode(&bytes)
}

fn expected_kept_path(prefix: &str, base64_data: &str) -> PathBuf {
    let digest = hex::encode(Sha256::digest(base64_data.trim().as_bytes()));
    ghostex_paths::GhostexPaths::resolve()
        .data_dir
        .join("i")
        .join(format!("{prefix}-{}.png", &digest[..32]))
}

#[test]
fn unopened_decoders_never_write_inline_pictures_across_all_agents() {
    let claude_b64 = unique_png_base64("skip-claude-tool-2871");
    let claude_paste_b64 = unique_png_base64("skip-claude-paste-2871");
    let codex_b64 = unique_png_base64("skip-codex-tool-2871");
    let pi_b64 = unique_png_base64("skip-pi-tool-2871");
    let cc_b64 = unique_png_base64("skip-commandcode-tool-2871");

    let claude_tool_line = json!({
        "type": "user",
        "uuid": "u-tool",
        "message": {
            "role": "user",
            "content": [{
                "type": "tool_result",
                "tool_use_id": "call-1",
                "content": [{"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": claude_b64}}]
            }]
        }
    })
    .to_string();
    let claude_paste_line = json!({
        "type": "user",
        "uuid": "u-paste",
        "message": {
            "role": "user",
            "content": [{"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": claude_paste_b64}}]
        }
    })
    .to_string();
    let codex_line = json!({
        "type": "response_item",
        "payload": {
            "type": "function_call_output",
            "call_id": "call-2",
            "output": [{"type": "input_image", "image_url": format!("data:image/png;base64,{codex_b64}")}]
        }
    })
    .to_string();
    let pi_line = json!({
        "type": "message",
        "id": "m-pi",
        "message": {
            "role": "toolResult",
            "toolCallId": "call-3",
            "toolName": "codemode",
            "content": [{"type": "image", "data": pi_b64}]
        }
    })
    .to_string();
    let cc_line = json!({
        "type": "message",
        "id": "m-cc",
        "message": {
            "role": "user",
            "meta": {"source": "tool"},
            "content": [{
                "type": "tool_result",
                "tool_use_id": "call-4",
                "content": [{"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": cc_b64}}]
            }]
        }
    })
    .to_string();

    // Default (Skip) and ExistingOnly must write nothing when files do not exist yet.
    assert!(decode_claude_transcript_line(&claude_tool_line, "fb").is_some());
    assert!(decode_claude_transcript_line_existing_pictures(&claude_tool_line, "fb").is_some());
    assert!(decode_claude_transcript_line(&claude_paste_line, "fb").is_some());
    assert!(decode_claude_transcript_line_existing_pictures(&claude_paste_line, "fb").is_some());
    assert!(decode_codex_transcript_line(&codex_line, "fb").is_some());
    assert!(decode_codex_transcript_line_existing_pictures(&codex_line, "fb").is_some());
    assert!(decode_pi_transcript_line(&pi_line, "fb").is_some());
    assert!(decode_pi_transcript_line_existing_pictures(&pi_line, "fb").is_some());
    assert!(decode_commandcode_transcript_line(&cc_line, "fb").is_some());
    assert!(decode_commandcode_transcript_line_existing_pictures(&cc_line, "fb").is_some());

    let expected = [
        expected_kept_path("tool", &claude_b64),
        expected_kept_path("ghostex-paste", &claude_paste_b64),
        expected_kept_path("tool", &codex_b64),
        expected_kept_path("tool", &pi_b64),
        expected_kept_path("tool", &cc_b64),
    ];
    for path in &expected {
        assert!(!path.exists(), "Skip/ExistingOnly must not write {path:?}");
    }

    // Save writes each picture and emits its path.
    let saved_claude = decode_claude_transcript_line_saving_pictures(&claude_tool_line, "fb")
        .expect("saved claude tool");
    assert_eq!(saved_claude.role, SessionChatRole::Tool);
    assert!(saved_claude.blocks.iter().any(
        |b| matches!(b, SessionChatBlock::ImageRef { path: Some(p), .. } if p.contains("tool-"))
    ));
    assert!(decode_claude_transcript_line_saving_pictures(&claude_paste_line, "fb").is_some());
    assert!(decode_codex_transcript_line_saving_pictures(&codex_line, "fb").is_some());
    assert!(decode_pi_transcript_line_saving_pictures(&pi_line, "fb").is_some());
    assert!(decode_commandcode_transcript_line_saving_pictures(&cc_line, "fb").is_some());

    for path in &expected {
        assert!(path.is_file(), "Save must write {path:?}");
    }

    // ExistingOnly now finds the already-saved files without rewriting them.
    let existing_claude =
        decode_claude_transcript_line_existing_pictures(&claude_tool_line, "fb").expect("existing");
    assert!(existing_claude.blocks.iter().any(
        |b| matches!(b, SessionChatBlock::ImageRef { path: Some(p), .. } if p.contains("tool-"))
    ));
}

#[test]
fn tail_cache_upgrades_unopened_chat_when_opened_later_and_restores_deleted_picture() {
    let b64_first = unique_png_base64("cache-first-2871");
    let b64_second = unique_png_base64("cache-second-2871");
    let first_path = expected_kept_path("tool", &b64_first);
    let second_path = expected_kept_path("tool", &b64_second);
    let _ = fs::remove_file(&first_path);
    let _ = fs::remove_file(&second_path);

    let u1 = json!({
        "type": "user",
        "uuid": "u1",
        "parentUuid": null,
        "timestamp": "2026-12-29T10:00:00.000Z",
        "message": {"role": "user", "content": "take a screenshot"}
    });
    let t1 = json!({
        "type": "user",
        "uuid": "t1",
        "parentUuid": "u1",
        "timestamp": "2026-12-29T10:00:01.000Z",
        "message": {
            "role": "user",
            "content": [{
                "type": "tool_result",
                "tool_use_id": "call-1",
                "content": [{"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": b64_first}}]
            }]
        }
    });
    let path = write_temp_transcript(&[&u1.to_string(), &t1.to_string()]);

    // 1. Background sweep reads unopened chat (default = Skip): populates tail cache, writes 0 files.
    let bg = read_session_chat_tail_page(SessionChatTranscriptAgent::Claude, &path, 20, None)
        .expect("bg read");
    assert!(!first_path.exists(), "background read must not write image");
    let SessionChatTailPage::Page { messages, .. } = &*bg else {
        panic!("expected Page");
    };
    assert!(messages
        .iter()
        .flat_map(|m| &m.blocks)
        .all(|b| !matches!(b, SessionChatBlock::ImageRef { path: Some(_), .. })));

    // 2. Chat is opened later with transcript file UNCHANGED: must miss Skip cache, write image,
    //    and return the image path.
    let opened = read_session_chat_tail_page_with_pictures(
        SessionChatTranscriptAgent::Claude,
        &path,
        20,
        None,
        DecodePictures::Save,
    )
    .expect("opened read");
    assert!(
        first_path.is_file(),
        "opening chat later must save first image"
    );
    let SessionChatTailPage::Page { messages, .. } = &*opened else {
        panic!("expected Page");
    };
    assert!(messages.iter().flat_map(|m| &m.blocks).any(|b| matches!(
        b,
        SessionChatBlock::ImageRef { path: Some(p), .. } if Path::new(p) == first_path
    )));

    // 3. Chat closes; agent appends a second screenshot; background sweep reads it (grows with Skip):
    //    must NOT write second image.
    let t2 = json!({
        "type": "user",
        "uuid": "t2",
        "parentUuid": "t1",
        "timestamp": "2026-12-29T10:00:02.000Z",
        "message": {
            "role": "user",
            "content": [{
                "type": "tool_result",
                "tool_use_id": "call-2",
                "content": [{"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": b64_second}}]
            }]
        }
    });
    {
        let mut f = fs::OpenOptions::new().append(true).open(&path).unwrap();
        writeln!(f, "{t2}").unwrap();
    }
    let _bg_after_grow =
        read_session_chat_tail_page(SessionChatTranscriptAgent::Claude, &path, 20, None)
            .expect("bg grow read");
    assert!(
        !second_path.exists(),
        "background read after growth must not save second image"
    );

    // 4. User re-opens chat with transcript unchanged after growth: must miss Skip-grown cache
    //    and save second image.
    let reopened = read_session_chat_tail_page_with_pictures(
        SessionChatTranscriptAgent::Claude,
        &path,
        20,
        None,
        DecodePictures::Save,
    )
    .expect("reopened read");
    assert!(
        second_path.is_file(),
        "reopening chat must save second image"
    );
    let SessionChatTailPage::Page { messages, .. } = &*reopened else {
        panic!("expected Page");
    };
    assert!(messages.iter().flat_map(|m| &m.blocks).any(|b| matches!(
        b,
        SessionChatBlock::ImageRef { path: Some(p), .. } if Path::new(p) == second_path
    )));

    // 5. Simulate 60-day cleanup removing an extracted picture while the Save page is cached:
    //    next Save read must notice the missing file and restore it.
    fs::remove_file(&first_path).unwrap();
    assert!(!first_path.exists());
    let _restored = read_session_chat_tail_page_with_pictures(
        SessionChatTranscriptAgent::Claude,
        &path,
        20,
        None,
        DecodePictures::Save,
    )
    .expect("restored read");
    assert!(
        first_path.is_file(),
        "opening chat after picture deletion must restore missing file"
    );
}

#[tokio::test]
async fn caller_picture_saving_policy_allows_real_viewers_and_blocks_agents_and_peers() {
    use crate::security::{Principal, SessionRole};
    use crate::session_chat_read::{caller_may_save_pictures, decode_pictures_for_read};

    let empty = serde_json::Map::new();
    let mut omit = serde_json::Map::new();
    omit.insert("omitPictures".into(), json!(true));

    // Real viewers (desktop owner, paired phone, Collab guest, local/SSH client without session header).
    for viewer in [
        Principal::Owner {
            device_id: "d-desktop".into(),
        },
        Principal::Device {
            device_id: "d-phone".into(),
        },
        Principal::Guest {
            share_id: "share-1".into(),
        },
        Principal::LocalAgent,
    ] {
        assert!(caller_may_save_pictures(&viewer), "{viewer:?}");
        assert_eq!(
            decode_pictures_for_read(caller_may_save_pictures(&viewer), &empty, 30),
            DecodePictures::Save,
            "{viewer:?}"
        );
        assert_eq!(
            decode_pictures_for_read(caller_may_save_pictures(&viewer), &omit, 30),
            DecodePictures::Skip,
            "omitPictures must skip for {viewer:?}"
        );
        assert_eq!(
            decode_pictures_for_read(caller_may_save_pictures(&viewer), &empty, 0),
            DecodePictures::Skip,
            "limit == 0 must skip for {viewer:?}"
        );
    }

    // Non-viewers (session tokens, peer relays, extensions, anonymous).
    for non_viewer in [
        Principal::Session {
            project_id: "P1".into(),
            session_id: "S1".into(),
            role: SessionRole::Agent,
        },
        Principal::Session {
            project_id: "P1".into(),
            session_id: "S1".into(),
            role: SessionRole::Coordinator,
        },
        Principal::Peer {
            server_id: "S90".into(),
            name: "other".into(),
        },
        Principal::Extension {
            extension_id: "ext-1".into(),
        },
        Principal::Anonymous,
    ] {
        assert!(!caller_may_save_pictures(&non_viewer), "{non_viewer:?}");
        assert_eq!(
            decode_pictures_for_read(caller_may_save_pictures(&non_viewer), &empty, 30),
            DecodePictures::Skip,
            "{non_viewer:?}"
        );
    }

    // Shared token carrying `X-Ghostex-Caller-Session` (CLI inside an agent pane) must also skip.
    let agent_cli = crate::audit::Caller::SharedToken {
        claimed_session: Some("S1:P1:G1".into()),
    };
    let saves_in_agent_pane = crate::audit::with_caller(agent_cli, async {
        caller_may_save_pictures(&Principal::LocalAgent)
    })
    .await;
    assert!(
        !saves_in_agent_pane,
        "LocalAgent with claimed session header must not save pictures"
    );
}

#[test]
fn codex_and_pi_tail_cache_upgrade_and_existing_pictures_stay_readable() {
    // Pre-seed an existing picture in `<data>/i/` as if saved by an older Ghostex version.
    let old_b64 = unique_png_base64("preexisting-old-picture-2871");
    let old_path = expected_kept_path("tool", &old_b64);
    fs::create_dir_all(old_path.parent().unwrap()).unwrap();
    let old_bytes = BASE64_STANDARD.decode(&old_b64).unwrap();
    fs::write(&old_path, &old_bytes).unwrap();

    // Verify `handle_read_session_chat_image_http` serves the pre-existing picture untouched.
    let img_body = json!({ "params": { "path": old_path.to_string_lossy() } });
    let img_resp = crate::session_chat_files::handle_read_session_chat_image_http(
        "/api/readSessionChatImage".into(),
        "req-old-img".into(),
        &img_body,
        |_| None,
    );
    assert_eq!(img_resp.response.status(), axum::http::StatusCode::OK);
    assert!(
        old_path.is_file(),
        "pre-existing picture must not be deleted"
    );

    // Codex rollout with a fresh screenshot: Skip writes nothing, then Save on unchanged file writes it.
    let codex_b64 = unique_png_base64("codex-tail-cache-2871");
    let codex_pic = expected_kept_path("tool", &codex_b64);
    let _ = fs::remove_file(&codex_pic);
    let meta = json!({
        "type": "session_meta",
        "timestamp": "2026-12-29T10:00:00.000Z",
        "payload": {"id": "codex-2871-test"}
    });
    let out = json!({
        "type": "response_item",
        "timestamp": "2026-12-29T10:00:01.000Z",
        "payload": {
            "type": "function_call_output",
            "call_id": "c-codex-1",
            "output": [{"type": "input_image", "image_url": format!("data:image/png;base64,{codex_b64}")}]
        }
    });
    let codex_file = write_temp_transcript(&[&meta.to_string(), &out.to_string()]);
    let _ = read_session_chat_tail_page(SessionChatTranscriptAgent::Codex, &codex_file, 20, None)
        .expect("codex skip read");
    assert!(!codex_pic.exists(), "Codex Skip read must not write image");
    let _ = read_session_chat_tail_page_with_pictures(
        SessionChatTranscriptAgent::Codex,
        &codex_file,
        20,
        None,
        DecodePictures::Save,
    )
    .expect("codex save read");
    assert!(codex_pic.is_file(), "Codex Save read must write image");

    // Pi tree transcript with a fresh screenshot: Skip writes nothing, then Save writes it.
    let pi_b64 = unique_png_base64("pi-tail-cache-2871");
    let pi_pic = expected_kept_path("tool", &pi_b64);
    let _ = fs::remove_file(&pi_pic);
    let pi_root = json!({"type": "session", "id": "root", "timestamp": "2026-12-29T10:00:00.000Z"});
    let pi_res = json!({
        "type": "message",
        "id": "m1",
        "parentId": "root",
        "timestamp": "2026-12-29T10:00:01.000Z",
        "message": {
            "role": "toolResult",
            "toolCallId": "c-pi-1",
            "toolName": "codemode",
            "content": [{"type": "image", "data": pi_b64}]
        }
    });
    let pi_file = write_temp_transcript(&[&pi_root.to_string(), &pi_res.to_string()]);
    let _ = read_session_chat_tail_page(SessionChatTranscriptAgent::Pi, &pi_file, 20, None)
        .expect("pi skip read");
    assert!(!pi_pic.exists(), "Pi Skip read must not write image");
    let _ = read_session_chat_tail_page_with_pictures(
        SessionChatTranscriptAgent::Pi,
        &pi_file,
        20,
        None,
        DecodePictures::Save,
    )
    .expect("pi save read");
    assert!(pi_pic.is_file(), "Pi Save read must write image");
}

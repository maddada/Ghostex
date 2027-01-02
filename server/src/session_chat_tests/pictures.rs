//! Tests that inline tool screenshots and Claude pasted images are saved to `<data>/i/` only when
//! a chat is actually opened (GitHub #2871), that cache hits upgrade cleanly when an unopened chat
//! is opened later, and that existing saved pictures remain readable.

use super::*;
use base64::{engine::general_purpose::STANDARD as BASE64_STANDARD, Engine as _};
use sha2::{Digest, Sha256};
use std::sync::atomic::{AtomicU64, Ordering};

/// Builds a valid minimal PNG with a unique per-run, per-call trailing chunk so parallel or
/// repeated test runs never collide on `<data>/i/` content hashes.
fn unique_png_base64(tag: &str) -> String {
    static NEXT_NONCE: AtomicU64 = AtomicU64::new(0);
    let nonce = NEXT_NONCE.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut bytes = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    bytes.extend_from_slice(format!("{tag}-{pid}-{nanos}-{nonce}").as_bytes());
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
            DecodePictures::ExistingOnly,
            "omitPictures must use ExistingOnly (save nothing, still resolve already-saved) for {viewer:?}"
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
            user_acted: None,
        },
        Principal::Extension {
            extension_id: "ext-1".into(),
        },
        Principal::Anonymous,
    ] {
        assert!(!caller_may_save_pictures(&non_viewer), "{non_viewer:?}");
        assert_eq!(
            decode_pictures_for_read(caller_may_save_pictures(&non_viewer), &empty, 30),
            DecodePictures::ExistingOnly,
            "{non_viewer:?} must use ExistingOnly (never save new, still see already-saved)"
        );
        assert_eq!(
            decode_pictures_for_read(caller_may_save_pictures(&non_viewer), &empty, 0),
            DecodePictures::Skip,
            "limit == 0 must skip for {non_viewer:?}"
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

#[test]
fn is_extracted_picture_path_only_matches_inside_data_image_dir() {
    let dir = ghostex_paths::GhostexPaths::resolve().data_dir.join("i");
    assert!(crate::session_chat_files::is_extracted_picture_path(
        &dir.join("tool-abc123.png").to_string_lossy()
    ));
    assert!(crate::session_chat_files::is_extracted_picture_path(
        &dir.join("ghostex-paste-def456.png").to_string_lossy()
    ));
    assert!(!crate::session_chat_files::is_extracted_picture_path(
        "/tmp/elsewhere/ghostex-paste-1.png"
    ));
    assert!(!crate::session_chat_files::is_extracted_picture_path(
        "/tmp/elsewhere/tool-1.png"
    ));
    assert!(!crate::session_chat_files::is_extracted_picture_path(
        &dir.join("user-pasted.png").to_string_lossy()
    ));
}

#[test]
fn tail_cache_non_save_grow_caches_idle_reads_and_reopen_saves_new_picture() {
    let first_b64 = unique_png_base64("grow-preserve-first-2871");
    let second_b64 = unique_png_base64("grow-preserve-second-2871");
    let first_path = expected_kept_path("tool", &first_b64);
    let second_path = expected_kept_path("tool", &second_b64);
    let _ = fs::remove_file(&first_path);
    let _ = fs::remove_file(&second_path);

    // Include a user message mentioning a non-existent `/tmp/.../ghostex-paste-1.png` outside
    // `<data>/i/` to verify it does not invalidate the cached Save page or block grow().
    let u1 = json!({
        "type": "user",
        "uuid": "u-ext-paste",
        "parentUuid": null,
        "timestamp": "2026-12-29T10:00:00.000Z",
        "message": {
            "role": "user",
            "content": "See [Image #1](/tmp/nonexistent-2871/ghostex-paste-1.png)"
        }
    });
    let t1 = json!({
        "type": "user",
        "uuid": "t-preserve-1",
        "parentUuid": "u-ext-paste",
        "timestamp": "2026-12-29T10:00:01.000Z",
        "message": {
            "role": "user",
            "content": [{
                "type": "tool_result",
                "tool_use_id": "call-p1",
                "content": [{"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": first_b64}}]
            }]
        }
    });
    let path = write_temp_transcript(&[&u1.to_string(), &t1.to_string()]);

    // 1. Open chat with Save: writes first_path and caches a Save page.
    let _ = read_session_chat_tail_page_with_pictures(
        SessionChatTranscriptAgent::Claude,
        &path,
        20,
        None,
        DecodePictures::Save,
    )
    .expect("initial save");
    assert!(first_path.is_file());

    // 2. ExistingOnly reader immediately sees first_path (cached Save hit) without writing anything.
    let existing = read_session_chat_tail_page_with_pictures(
        SessionChatTranscriptAgent::Claude,
        &path,
        20,
        None,
        DecodePictures::ExistingOnly,
    )
    .expect("existing hit");
    let SessionChatTailPage::Page { messages, .. } = existing.as_ref() else {
        panic!("expected page");
    };
    assert!(messages.iter().any(|m| m.blocks.iter().any(|b| matches!(
        b,
        SessionChatBlock::ImageRef { path: Some(p), .. } if p == &first_path.to_string_lossy()
    ))));

    // 3. Append a second screenshot, then read with ExistingOnly and Skip:
    //    neither writes second_path, and the grown page is cached so repeated idle reads hit cache.
    let t2 = json!({
        "type": "user",
        "uuid": "t-preserve-2",
        "parentUuid": "t-preserve-1",
        "timestamp": "2026-12-29T10:00:02.000Z",
        "message": {
            "role": "user",
            "content": [{
                "type": "tool_result",
                "tool_use_id": "call-p2",
                "content": [{"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": second_b64}}]
            }]
        }
    });
    {
        use std::io::Write;
        let mut f = fs::OpenOptions::new().append(true).open(&path).unwrap();
        writeln!(f, "{t2}").unwrap();
    }
    let _ = read_session_chat_tail_page_with_pictures(
        SessionChatTranscriptAgent::Claude,
        &path,
        20,
        None,
        DecodePictures::ExistingOnly,
    )
    .expect("existing grow");
    let _ = read_session_chat_tail_page_with_pictures(
        SessionChatTranscriptAgent::Claude,
        &path,
        20,
        None,
        DecodePictures::Skip,
    )
    .expect("skip hit");
    assert!(
        !second_path.exists(),
        "ExistingOnly/Skip grow must not write second screenshot"
    );

    // 4. Subsequent Save read upgrades the cached non-Save entry and writes second_path, bumping
    //    saved_picture_generation() so the next ExistingOnly read sees both pictures.
    let gen_before = crate::session_chat_files::saved_picture_generation();
    let saved2 = read_session_chat_tail_page_with_pictures(
        SessionChatTranscriptAgent::Claude,
        &path,
        20,
        None,
        DecodePictures::Save,
    )
    .expect("save upgrade");
    assert!(second_path.is_file());
    assert!(
        crate::session_chat_files::saved_picture_generation() > gen_before,
        "saving a new picture must bump saved_picture_generation"
    );
    let SessionChatTailPage::Page { messages, .. } = saved2.as_ref() else {
        panic!("expected page");
    };
    assert!(messages.iter().any(|m| m.blocks.iter().any(|b| matches!(
        b,
        SessionChatBlock::ImageRef { path: Some(p), .. } if p == &second_path.to_string_lossy()
    ))));

    let existing2 = read_session_chat_tail_page_with_pictures(
        SessionChatTranscriptAgent::Claude,
        &path,
        20,
        None,
        DecodePictures::ExistingOnly,
    )
    .expect("existing sees newly saved");
    let SessionChatTailPage::Page { messages, .. } = existing2.as_ref() else {
        panic!("expected page");
    };
    assert!(messages.iter().any(|m| m.blocks.iter().any(|b| matches!(
        b,
        SessionChatBlock::ImageRef { path: Some(p), .. } if p == &second_path.to_string_lossy()
    ))));
    let _ = fs::remove_file(&first_path);
    let _ = fs::remove_file(&second_path);
}

#[test]
fn codex_fork_from_message_with_cold_cache_saves_tool_screenshot() {
    let shot_b64 = unique_png_base64("codex-fork-at-cold-cache-2871");
    let shot_path = expected_kept_path("tool", &shot_b64);
    let _ = fs::remove_file(&shot_path);

    let temp_dir = tempfile::tempdir().unwrap();
    let codex_id = format!(
        "019b2871-0000-7000-8000-{:012x}",
        (std::process::id() as u64) & 0xffff_ffff_ffff
    );
    let meta = json!({
        "type": "session_meta",
        "timestamp": "2026-12-29T10:00:00.000Z",
        "payload": {"id": codex_id}
    });
    let user = json!({
        "type": "event_msg",
        "timestamp": "2026-12-29T10:00:01.000Z",
        "payload": {"type": "user_message", "message": "take a screenshot"}
    });
    let out = json!({
        "type": "response_item",
        "timestamp": "2026-12-29T10:00:02.000Z",
        "payload": {
            "type": "function_call_output",
            "call_id": "call-fork-shot",
            "output": [{"type": "input_image", "image_url": format!("data:image/png;base64,{shot_b64}")}]
        }
    });
    let reply = json!({
        "type": "event_msg",
        "timestamp": "2026-12-29T10:00:03.000Z",
        "payload": {"type": "agent_message", "message": "Screenshot captured."}
    });
    // Brand-new temp rollout file with valid Codex UUID stem -> guaranteed cold tail cache!
    let codex_file = temp_dir
        .path()
        .join(format!("rollout-2026-12-29T10-00-00-{codex_id}.jsonl"));
    fs::write(&codex_file, format!("{meta}\n{user}\n{out}\n{reply}\n")).unwrap();

    // Find the assistant reply's message id with a Skip read (so cache stays Skip / cold for Save).
    let skip_page =
        read_session_chat_tail_page(SessionChatTranscriptAgent::Codex, &codex_file, 20, None)
            .expect("skip read");
    assert!(
        !shot_path.exists(),
        "Skip read must not materialize screenshot before fork"
    );
    let SessionChatTailPage::Page { messages, .. } = skip_page.as_ref() else {
        panic!("expected page");
    };
    let reply_id = messages
        .iter()
        .find(|m| m.role == SessionChatRole::Assistant)
        .expect("assistant reply")
        .id
        .clone();

    let handover = temp_dir.path().join("handover.md");
    fs::write(&handover, "# Handover").unwrap();
    let session = json!({
        "projectId": "P-fork-2871",
        "sessionId": "S-fork-2871",
        "title": "Codex Fork Test",
        "agentId": "codex",
        "runtimeSettings": {
            "agentSessionId": codex_id,
            "agentSessionPath": codex_file.to_string_lossy(),
        }
    });
    let seed = crate::joined_chat::fork_at::seed_from_handover(
        temp_dir.path(),
        &session,
        &reply_id,
        &handover,
        1,
        false,
    )
    .expect("fork_at::seed_from_handover");

    assert!(
        shot_path.is_file(),
        "fork_at::up_to_message must materialize tool screenshot into <data>/i/"
    );
    let archived = crate::joined_chat::history::read_all(
        Path::new(&seed.joined.history),
        seed.joined.history_bytes,
    )
    .expect("read archived fork history");
    assert!(
        archived.iter().any(|row| {
            row.blocks.iter().any(|block| matches!(
            block,
            SessionChatBlock::ImageRef { path: Some(p), .. } if p == &shot_path.to_string_lossy()
        ))
        }),
        "archived fork history must retain the saved screenshot path"
    );
    let _ = fs::remove_file(&shot_path);
}

#[test]
fn joined_chat_export_saves_inline_pictures_and_includes_paths() {
    let paste_b64 = unique_png_base64("joined-export-paste-2871");
    let shot_b64 = unique_png_base64("joined-export-shot-2871");
    let paste_path = expected_kept_path("ghostex-paste", &paste_b64);
    let shot_path = expected_kept_path("tool", &shot_b64);
    let _ = fs::remove_file(&paste_path);
    let _ = fs::remove_file(&shot_path);

    let temp_dir = tempfile::tempdir().unwrap();
    let history_folder = temp_dir.path().join("joined-history");
    let earlier_row = SessionChatMessage {
        id: "old-agent-u1".into(),
        role: SessionChatRole::User,
        blocks: vec![SessionChatBlock::Text {
            text: "Started on Codex".into(),
        }],
        timestamp: Some(1_700_000_000_000),
        source: SessionChatSource::Transcript,
        turn_id: None,
        byte_offset: None,
        async_questions: None,
        queued: false,
        api_error: None,
        custom_message: None,
        compaction: None,
    };
    let written = crate::joined_chat::history::append(&history_folder, None, &[earlier_row])
        .expect("append earlier history");

    // Current agent (Claude) after switching agents: holds an inline pasted image and tool shot.
    let u_paste = json!({
        "type": "user",
        "uuid": "u-joined-paste",
        "parentUuid": null,
        "timestamp": "2026-12-29T10:00:00.000Z",
        "message": {
            "role": "user",
            "content": [
                {"type": "text", "text": "Inspect this [Image #1]"},
                {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": paste_b64}}
            ]
        }
    });
    let t_shot = json!({
        "type": "user",
        "uuid": "t-joined-shot",
        "parentUuid": "u-joined-paste",
        "timestamp": "2026-12-29T10:00:01.000Z",
        "message": {
            "role": "user",
            "content": [{
                "type": "tool_result",
                "tool_use_id": "call-j1",
                "content": [{"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": shot_b64}}]
            }]
        }
    });
    let a_reply = json!({
        "type": "assistant",
        "uuid": "a-joined-reply",
        "parentUuid": "t-joined-shot",
        "timestamp": "2026-12-29T10:00:02.000Z",
        "message": {
            "role": "assistant",
            "stop_reason": "end_turn",
            "content": [{"type": "text", "text": "Checked both images."}]
        }
    });
    let claude_file = write_temp_transcript(&[
        &u_paste.to_string(),
        &t_shot.to_string(),
        &a_reply.to_string(),
    ]);

    let joined = crate::joined_chat::record::JoinedChat {
        history: written.path.to_string_lossy().into_owned(),
        history_bytes: written.bytes,
        since: 1_700_000_000_000,
        last_agent_id: "codex".into(),
        ..Default::default()
    };
    let mut runtime = serde_json::Map::new();
    runtime.insert("agentSessionId".into(), json!("claude-joined-2871"));
    runtime.insert(
        "agentSessionPath".into(),
        json!(claude_file.to_string_lossy()),
    );
    joined.write_to(&mut runtime);
    let session = json!({
        "projectId": "P-joined-2871",
        "sessionId": "S-joined-2871",
        "title": "Joined Export Test",
        "agentId": "claude",
        "runtimeSettings": runtime,
    });
    crate::joined_chat::registry::note_session(&session);
    crate::joined_chat::registry::note_file("P-joined-2871", "S-joined-2871", &claude_file);

    let exports_dir = temp_dir.path().join("exports");
    let data_dir = ghostex_paths::GhostexPaths::resolve().data_dir;
    let claude_path_str = claude_file.to_string_lossy().into_owned();
    let request = crate::session_transcript_export::SessionTranscriptExportRequest {
        agent: Some("claude"),
        agent_session_id: Some("claude-joined-2871"),
        agent_session_path: Some(&claude_path_str),
        session_id: "S-joined-2871",
        session_title: Some("Joined Export Test"),
        exports_dir: &exports_dir,
        selection: None,
        data_dir: Some(&data_dir),
        project_path: None,
    };

    // Counting before export must NOT write any inline pictures.
    let _counts = crate::session_transcript_export::count_session_transcript(&request)
        .expect("count joined transcript");
    assert!(
        !paste_path.exists() && !shot_path.exists(),
        "count_session_transcript must not materialize inline pictures"
    );

    // Actual export must materialize the inline pictures and carry/link them.
    let outcome = crate::session_transcript_export::export_session_transcript(&request)
        .expect("export joined transcript");
    assert!(paste_path.is_file(), "export must materialize pasted image");
    assert!(shot_path.is_file(), "export must materialize tool shot");
    let exported_md = fs::read_to_string(&outcome.path).expect("read exported markdown");
    assert!(
        !outcome.carried_files.is_empty(),
        "export must carry materialized image files next to the handover: {exported_md}"
    );
    crate::joined_chat::registry::forget_session("P-joined-2871", "S-joined-2871");
    let _ = fs::remove_file(&paste_path);
    let _ = fs::remove_file(&shot_path);
}

#[test]
fn claude_existing_only_keeps_missing_pasted_image_slot_aligned() {
    let unsaved_b64 = unique_png_base64("slot-align-unsaved-1");
    let saved_b64 = unique_png_base64("slot-align-saved-2");
    let unsaved_path = expected_kept_path("ghostex-paste", &unsaved_b64);
    let saved_path = expected_kept_path("ghostex-paste", &saved_b64);
    let _ = fs::remove_file(&unsaved_path);
    let _ = fs::remove_file(&saved_path);

    // Pre-seed ONLY the second image on disk.
    let saved_on_disk = crate::session_chat_files::pasted_picture_path(&saved_b64)
        .expect("materialize second image");
    assert_eq!(saved_on_disk, saved_path);

    let line = json!({
        "type": "user",
        "uuid": "u-two-pastes",
        "message": {
            "role": "user",
            "content": [
                {"type": "text", "text": "Compare [Image #1] and [Image #2]"},
                {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": unsaved_b64}},
                {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": saved_b64}}
            ]
        }
    })
    .to_string();

    let decoded =
        decode_claude_transcript_line_existing_pictures(&line, "fb").expect("decodes user row");
    assert!(!unsaved_path.exists(), "unsaved image #1 must stay unsaved");
    let text = decoded
        .blocks
        .iter()
        .find_map(|block| match block {
            SessionChatBlock::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .expect("text block");
    let expected = format!(
        "Compare [Image #1] and [Image #2]({})",
        saved_path.to_string_lossy()
    );
    assert_eq!(
        text, expected,
        "missing Image #1 must stay bare and saved Image #2 must stay attached to [Image #2]"
    );
    let _ = fs::remove_file(&saved_path);
}

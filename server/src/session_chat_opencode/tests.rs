use super::*;
use crate::session_chat::{
    SessionChatBlock, SessionChatInteractivePrompt, SessionChatQuestionSelection, SessionChatRole,
};
use serde_json::{json, Value};

#[test]
fn large_opencode_image_is_shrunk_to_send_budget() {
    let image = image::RgbImage::from_fn(1800, 1800, |x, y| {
        let value = x
            .wrapping_mul(747_796_405)
            .wrapping_add(y.wrapping_mul(2_891_336_453));
        image::Rgb([value as u8, (value >> 8) as u8, (value >> 16) as u8])
    });
    let mut original = Vec::new();
    image::DynamicImage::ImageRgb8(image)
        .write_to(
            &mut std::io::Cursor::new(&mut original),
            image::ImageFormat::Png,
        )
        .unwrap();
    assert!(original.len() > OPENCODE_IMAGE_TARGET_BYTES);
    let (prepared, encoding) = opencode_image_bytes(original).unwrap();
    assert!(prepared.len() <= OPENCODE_IMAGE_TARGET_BYTES);
    assert!(matches!(encoding, "png" | "jpg"));
    let decoded = image::load_from_memory(&prepared).unwrap();
    assert_eq!((decoded.width(), decoded.height()), (1800, 1800));
}

fn form(fields: Value) -> Snapshot {
    Snapshot {
        info: json!({}),
        messages: vec![],
        permissions: vec![],
        working: false,
        forms: vec![json!({"id":"frm_test","title":"Choose","fields":fields})],
    }
}

#[test]
fn rejects_session_ids_that_escape_api_or_mirror_directory() {
    for id in [
        "",
        "../credentials",
        "ses_a/b",
        "ses_a?x",
        "ses_a%2f",
        "ses_a\\b",
        "ses_a\n",
    ] {
        assert!(!safe_id(id), "{id}");
    }
    assert!(safe_id("ses_f29725ec3ffeKdTeyuiZsbly2t"));
}

#[test]
fn pasted_image_references_survive_windows_paths_and_queue_storage() {
    let draft = r"Compare [Image #1](C:\test folder\shot (2).png) and [Image #2](/tmp/second.png). [Image #3](C:\test folder\shot (2).png) [File #4](/tmp/readme.md)";
    assert_eq!(
        super::attachments::image_references(draft),
        vec![r"C:\test folder\shot (2).png", "/tmp/second.png"]
    );
    assert!(super::attachments::image_references(
        "[Image #no](ignored.png) [Image #1](broken\n.png)"
    )
    .is_empty());
}

#[test]
fn mutable_text_reasoning_and_tools_keep_stable_identity() {
    let mut messages = vec![
        json!({"id":"msg_user","type":"user","text":"Run test","time":{"created":12}}),
        json!({"id":"msg_reply","type":"assistant","time":{"created":14},"content":[
            {"type":"reasoning","text":"Thinking"},{"type":"text","text":"Starting"},
            {"type":"tool","id":"call_1","name":"bash","state":{"status":"streaming","input":"{\"command\":\"echo ok\"}"}}
        ]}),
    ];
    let first = decode_messages(&messages);
    assert_eq!(first.len(), 4);
    assert_eq!(first[1].role, SessionChatRole::Reasoning);
    assert_eq!(first[3].turn_id.as_deref(), Some("msg_user"));
    messages[1]["content"][1]["text"] = json!("Starting now");
    messages[1]["content"][2]["state"] = json!({"status":"completed","input":{"command":"echo ok"},"content":[{"type":"text","text":"ok"}]});
    let second = decode_messages(&messages);
    assert_eq!(first[2].id, second[2].id);
    assert_eq!(first[3].id, second[3].id);
    assert_eq!(second[4].role, SessionChatRole::Tool);
    assert!(
        matches!(&second[4].blocks[0],SessionChatBlock::ToolResult{output,is_error:Some(false), call_id: None, patch: None } if output=="ok")
    );
    for row in second {
        assert_eq!(
            decode_line(&serde_json::to_string(&row).unwrap(), "").unwrap(),
            row
        );
    }
}

#[test]
fn errors_compaction_and_shell_output_remain_visible() {
    let rows = decode_messages(&[
        json!({"id":"msg_error","type":"assistant","content":[],"error":{"type":"provider","message":"Rate limit"}}),
        json!({"id":"msg_compact","type":"compaction","status":"completed"}),
        json!({"id":"msg_shell","type":"shell","command":"echo hello","output":{"output":"hello"},"exit":0}),
    ]);
    assert_eq!(rows.len(), 4);
    assert!(matches!(&rows[0].blocks[0],SessionChatBlock::Text{text} if text=="Rate limit"));
    assert!(
        matches!(&rows[3].blocks[0],SessionChatBlock::ToolResult{output,..} if output=="hello")
    );
}

#[test]
fn images_preserve_mime_and_title() {
    let rows = decode_messages(&[
        json!({"id":"msg_img","type":"user","text":"See image","files":[{"mime":"image/png","data":"eA==","name":"sample.png"}]}),
    ]);
    assert!(
        matches!(&rows[0].blocks[1], SessionChatBlock::ImageRef{url:Some(url),alt:Some(alt),..} if url=="data:image/png;base64,eA==" && alt=="sample.png")
    );
    let linked = decode_messages(&[
        json!({"id":"msg_linked","type":"user","text":"See [Image #1](C:\\pictures\\sample.png)","files":[{"mime":"image/png","data":"eA==","name":"sample.png"}]}),
    ]);
    assert_eq!(
        linked[0].blocks.len(),
        1,
        "the numbered picture already renders inline"
    );
}

#[test]
fn permissions_take_precedence_and_preserve_exact_request_id() {
    let mut input = form(json!([{"key":"x","type":"string"}]));
    input
        .permissions
        .push(json!({"id":"per_exact","action":"edit","resources":["one.rs","two.rs"]}));
    match interactive_prompt(&input).unwrap() {
        SessionChatInteractivePrompt::Approval {
            tool,
            summary,
            tool_use_id,
            ..
        } => {
            assert_eq!(tool, "edit");
            assert_eq!(summary.as_deref(), Some("one.rs\ntwo.rs"));
            assert_eq!(tool_use_id.as_deref(), Some("per_exact"));
        }
        _ => panic!("expected permission"),
    }
}

#[test]
fn questions_offer_boolean_multiselect_and_free_text() {
    let input = form(
        json!([{"type":"boolean","key":"accept"},{"type":"multiselect","key":"features","custom":true,"options":[{"value":"machine-value","label":"Readable"}]},{"type":"string","key":"note"}]),
    );
    let SessionChatInteractivePrompt::Question {
        questions,
        tool_use_id,
    } = interactive_prompt(&input).unwrap()
    else {
        panic!()
    };
    assert_eq!(tool_use_id.as_deref(), Some("frm_test"));
    assert_eq!(questions[0].options[1].label, "No");
    assert!(questions[1].multi_select);
    assert_eq!(questions[1].options[0].label, "Readable");
    assert_eq!(questions[2].allow_custom, Some(true));
}

#[test]
fn external_and_conditional_forms_are_not_misrepresented() {
    // An external (browser sign-in) step is a question with its link, answered Done or Cancel.
    let external = form(json!([{"type":"external","key":"auth","url":"https://example.com"}]));
    let SessionChatInteractivePrompt::Question { questions, .. } =
        interactive_prompt(&external).unwrap()
    else {
        panic!("expected a question")
    };
    assert_eq!(
        questions[0].question,
        "Open this page and finish there.\nhttps://example.com"
    );
    let pick = |index: usize| {
        form_reply(
            &external.forms[0],
            &[SessionChatQuestionSelection {
                indices: vec![index],
                other: None,
            }],
        )
    };
    assert_eq!(
        pick(0),
        Ok(FormReply::Answer(json!({"answer":{"auth":true}})))
    );
    assert_eq!(pick(1), Ok(FormReply::Cancel));
    // A conditional field is asked in the chat and says when it applies; a hidden one is left out.
    let SessionChatInteractivePrompt::Question { questions, .. } = interactive_prompt(&form(
        json!([{"type":"string","key":"answer","when":{"key":"earlier","op":"eq","value":"yes"}},{"type":"string","key":"secret","hidden":true}]),
    ))
    .unwrap() else {
        panic!("expected a question")
    };
    assert_eq!(questions.len(), 1);
    assert_eq!(
        questions[0].question,
        "answer (only when \u{201c}earlier\u{201d} is yes)"
    );
}

#[test]
fn model_config_edits_preserve_comments_and_other_settings() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("opencode.jsonc");
    std::fs::write(
        &path,
        "{\n // keep this note\n \"model\": \"old/model\",\n \"shell\": \"pwsh\",\n}\n",
    )
    .unwrap();
    patch_config(
        &path,
        "model",
        &json!({"providerID":"opencode","model":"test","variant":"high"}),
    )
    .unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("// keep this note"));
    let value = read_config(&text).unwrap();
    assert_eq!(value["shell"], "pwsh");
    assert_eq!(value["model"]["variant"], "high");
    std::fs::write(&path, "[]").unwrap();
    assert!(patch_config(&path, "model", &json!("bad")).is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "[]");
}

#[test]
fn composer_model_follows_the_conversation_not_a_default() {
    let catalog = json!({"agents":{"opencode":{"models":[
        {"value":"opencode/big-pickle","label":"Big Pickle"},
        {"value":"deepseek/deepseek-flash","label":"DeepSeek Flash"}
    ]}}});
    let reply = |provider: &str, id: &str| json!({"type":"assistant","model":{"providerID":provider,"id":id}});
    let messages = vec![
        reply("opencode", "big-pickle"),
        json!({"type":"user"}),
        reply("deepseek", "deepseek-flash"),
        json!({"type":"idle"}),
    ];
    // No selection on the session (OpenCode leaves it unset, or null): the latest reply's model.
    for info in [json!({}), json!({"model":null})] {
        let model = mirror::detected_model(&info, &messages, Some(&catalog)).unwrap();
        assert_eq!(
            (model.value.as_str(), model.label.as_str()),
            ("deepseek/deepseek-flash", "DeepSeek Flash")
        );
    }
    // A switch made in the TUI or the picker is the session's selection and wins over older replies.
    let info = json!({"model":{"providerID":"openrouter","id":"deepseek/deepseek-v4.1-flash-1017","variant":"high"}});
    let model = mirror::detected_model(&info, &messages, Some(&catalog)).unwrap();
    assert_eq!(model.value, "openrouter/deepseek/deepseek-v4.1-flash-1017");
    // A model the catalog does not list keeps its own id, never another model's name.
    assert_eq!(model.label, "deepseek/deepseek-v4.1-flash-1017");
    assert_eq!(model.variant.as_deref(), Some("high"));
    // A new conversation with no selection and no reply has no model yet.
    assert!(mirror::detected_model(&json!({}), &[], Some(&catalog)).is_none());
}

#[test]
fn token_usage_and_tasks_follow_latest_assistant_state() {
    let mut snapshot = form(json!([]));
    snapshot.messages = vec![
        json!({"type":"assistant","tokens":{"input":10,"output":3,"reasoning":2,"cache":{"read":20,"write":5}},"content":[{"type":"tool","name":"todowrite","state":{"status":"completed","input":{"todos":[{"content":"Verify","status":"in_progress"}]}}}]}),
    ];
    assert_eq!(usage(&snapshot).unwrap().used_tokens, Some(40));
    assert_eq!(tasks(&snapshot).unwrap().tasks[0].subject, "Verify");
    snapshot
        .messages
        .push(json!({"type":"compaction","status":"completed"}));
    assert!(usage(&snapshot).is_none());
}

/// Exercises the installed OpenCode's public API; creates and removes only its own session.
#[test]
#[ignore = "requires the local OpenCode service"]
fn live_service_questions_permissions_and_controls() {
    let client = Client::discover().expect("OpenCode service");
    let directory = tempfile::tempdir().unwrap();
    let created=client.request("POST","/api/session",Some(json!({"title":"Ghostex adapter integration test","location":{"directory":directory.path()},"permissions":[{"action":"*","resource":"*","effect":"ask"}]}))).unwrap();
    let id = created["data"]["id"].as_str().unwrap().to_string();
    struct Cleanup<'a>(&'a Client, String);
    impl Drop for Cleanup<'_> {
        fn drop(&mut self) {
            let _ = self.0.session(&self.1, "", "DELETE", None);
        }
    }
    let _cleanup = Cleanup(&client, id.clone());
    assert!(client.messages(&id).unwrap().is_empty());
    let fields = json!([
        {"type":"string","key":"choice","required":true,"options":[{"value":"stored-value","label":"Friendly label"}]},
        {"type":"multiselect","key":"features","custom":true,"options":[{"value":"first-value","label":"First"}]},
        {"type":"boolean","key":"enabled"}, {"type":"integer","key":"count"}
    ]);
    let created = client
        .session(
            &id,
            "/form",
            "POST",
            Some(json!({"title":"Integration question","fields":fields})),
        )
        .unwrap();
    let form_id = created["data"]["id"].as_str().unwrap();
    let args = json!({"kind":"question","toolUseId":form_id,"selections":[{"indices":[0]},{"indices":[0],"other":"custom value"},{"indices":[1]},{"indices":[],"other":"3"}]});
    answer(&id, args.as_object().unwrap()).unwrap();
    let settled = client
        .session(&id, &format!("/form/{form_id}"), "GET", None)
        .unwrap();
    assert!(settled.to_string().contains("stored-value"), "{settled}");
    assert!(client.session(&id, "/form", "GET", None).unwrap()["data"]
        .as_array()
        .unwrap()
        .is_empty());
    let permission = client
        .session(
            &id,
            "/permission",
            "POST",
            Some(json!({"action":"edit","resources":["integration-only.txt"]})),
        )
        .unwrap();
    assert_eq!(permission["data"]["effect"], "ask");
    let permission_id = permission["data"]["id"].as_str().unwrap();
    assert!(answer(
        &id,
        json!({"kind":"approval","toolUseId":"per_stale","approvalSend":"1"})
            .as_object()
            .unwrap()
    )
    .is_err());
    answer(
        &id,
        json!({"kind":"approval","toolUseId":permission_id,"approvalSend":""})
            .as_object()
            .unwrap(),
    )
    .unwrap();
    assert!(
        client.session(&id, "/permission", "GET", None).unwrap()["data"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let permission = client
        .session(
            &id,
            "/permission",
            "POST",
            Some(json!({"action":"edit","resources":["allow-once.txt"]})),
        )
        .unwrap();
    let permission_id = permission["data"]["id"].as_str().unwrap();
    answer(
        &id,
        json!({"kind":"approval","toolUseId":permission_id,"approvalSend":"1"})
            .as_object()
            .unwrap(),
    )
    .unwrap();
    client.session(&id, "/interrupt", "POST", None).unwrap();
    let catalog = model_catalog(
        &client,
        &client.session(&id, "", "GET", None).unwrap()["data"],
    )
    .unwrap();
    assert!(catalog["agents"]["opencode"]["models"].is_array());
    assert!(catalog["agents"]["opencode"]["efforts"].is_array());
    let form = client
        .session(
            &id,
            "/form",
            "POST",
            Some(json!({"title":"Cancel test","fields":[{"type":"boolean","key":"cancel"}]})),
        )
        .unwrap();
    interrupt(&id, Some(form["data"]["id"].as_str().unwrap())).unwrap();
    assert!(client.session(&id, "/form", "GET", None).unwrap()["data"]
        .as_array()
        .unwrap()
        .is_empty());
    if let Some(model) = catalog["agents"]["opencode"]["models"]
        .as_array()
        .unwrap()
        .first()
    {
        select(
            &id,
            json!({"model":model["value"],"scope":"session","options":{"mode":"plan"}})
                .as_object()
                .unwrap(),
        )
        .unwrap();
        let info = client.session(&id, "", "GET", None).unwrap();
        assert_eq!(info["data"]["agent"], "plan");
        assert!(info["data"]["model"].is_object());
    }
    let message_id = format!("msg_gx_{}", uuid::Uuid::new_v4().simple());
    let body = json!({"id":message_id,"text":"Image admission test","resume":false,"files":[{"uri":"data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAAXNSR0IArs4c6QAAAARnQU1BAACxjwv8YQUAAAAJcEhZcwAADsMAAA7DAcdvqGQAAAALSURBVBhXY2BABwAAEgABp3qZbgAAAABJRU5ErkJggg==","name":"pixel.png"}]});
    let first = client
        .session(&id, "/prompt", "POST", Some(body.clone()))
        .unwrap();
    let retry = client.session(&id, "/prompt", "POST", Some(body)).unwrap();
    assert_eq!(first["data"]["id"], retry["data"]["id"]);
    assert!(first.to_string().contains("image/png"));
}

#[test]
#[ignore = "requires the local OpenCode service"]
fn live_service_pagination_rewind_children_and_shell() {
    let client = Client::discover().unwrap();
    let directory = tempfile::tempdir().unwrap();
    let create = |parent: Option<&str>| {
        client.request("POST","/api/session",Some(json!({"title":"Ghostex transcript integration test","location":{"directory":directory.path()},"parentID":parent}))).unwrap()["data"]["id"].as_str().unwrap().to_string()
    };
    let template = create(None);
    struct Cleanup<'a>(&'a Client, Vec<String>);
    impl Drop for Cleanup<'_> {
        fn drop(&mut self) {
            for id in self.1.iter().rev() {
                let _ = self.0.session(id, "", "DELETE", None);
            }
        }
    }
    let mut cleanup = Cleanup(&client, vec![template.clone()]);
    let root = format!("ses_gx_{}", uuid::Uuid::new_v4().simple());
    let prefix = format!("msg_gx_{}", uuid::Uuid::new_v4().simple());
    let mut info = client.session(&template, "", "GET", None).unwrap()["data"].clone();
    info["id"] = json!(root);
    info["time"]["idle"] = json!(chrono::Utc::now().timestamp_millis());
    let messages:Vec<Value>=(0..205).map(|i|json!({"id":format!("{prefix}_{i}"),"type":"user","time":{"created":i+1},"text":format!("Pagination row {i}"),"files":[],"agents":[],"skills":[]})).collect();
    client
        .request(
            "POST",
            "/api/experimental/session/import",
            Some(json!({"info":info,"messages":messages})),
        )
        .unwrap();
    cleanup.1.push(root.clone());
    let rows = client.messages(&root).unwrap();
    assert_eq!(rows.len(), 205);
    assert_eq!(rows[204]["text"], "Pagination row 204");
    let child_id = format!("ses_gx_{}", uuid::Uuid::new_v4().simple());
    let mut child_info = client.session(&root, "", "GET", None).unwrap()["data"].clone();
    child_info["id"] = json!(child_id);
    child_info["parentID"] = json!(root);
    client
        .request(
            "POST",
            "/api/experimental/session/import",
            Some(json!({"info":child_info,"messages":[]})),
        )
        .unwrap();
    cleanup.1.push(child_id.clone());
    assert_eq!(child(&root, &child_id).unwrap()["id"], child_id);
    assert!(child("ses_unrelated", &child_id).is_err());
    assert_eq!(fleet(&root, &[]).unwrap().unwrap().agents.len(), 1);
    rewind(&root, &format!("{prefix}_203")).unwrap();
    assert_eq!(client.messages(&root).unwrap().len(), 203);
    client
        .send(
            &child_id,
            "!echo OPENCODE_SHELL_TEST",
            &[],
            Some(&format!("{prefix}_shell")),
        )
        .unwrap();
    let start = std::time::Instant::now();
    loop {
        let messages = client.messages(&child_id).unwrap();
        if messages
            .iter()
            .any(|row| row["type"] == "shell" && row["status"] != "running")
        {
            assert!(decode_messages(&messages).iter().any(|row|row.blocks.iter().any(|block|matches!(block,SessionChatBlock::ToolResult{output,..} if output.contains("OPENCODE_SHELL_TEST")))));
            break;
        }
        assert!(start.elapsed() < std::time::Duration::from_secs(15));
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let command = if cfg!(windows) {
        "!powershell -NoProfile -Command Start-Sleep -Seconds 20"
    } else {
        "!sleep 20"
    };
    let start = std::time::Instant::now();
    client
        .send(
            &child_id,
            command,
            &[],
            Some(&format!("{prefix}_long_shell")),
        )
        .unwrap();
    assert!(
        start.elapsed() < std::time::Duration::from_secs(5),
        "chat must acknowledge a running shell before it finishes"
    );
    interrupt(&child_id, None).unwrap();
    let start = std::time::Instant::now();
    loop {
        if !client
            .messages(&child_id)
            .unwrap()
            .iter()
            .any(|m| m["type"] == "shell" && m["status"] == "running")
        {
            break;
        }
        assert!(start.elapsed() < std::time::Duration::from_secs(10));
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

/// The lineup every thread's OpenCode tab lists (issue #390) is built from `/api/model` the same
/// way as an OpenCode thread's own.
#[test]
fn lineup_entry_keys_rows_by_provider_and_keeps_their_variants() {
    let entry = lineup_entry(&json!({"location":{"directory":"/home"},"data":[
        {"id":"particle-ai/particle-1","providerID":"openrouter","name":"Particle-1","variants":[{"id":"low"},{"id":"high"}],"limit":{"context":200000}},
        {"id":"big-pickle","providerID":"opencode","name":" ","variants":[]}
    ]}), None, || Some(json!({"data":[{"id":"openrouter","name":"OpenRouter"}]})))
    .unwrap();
    assert_eq!(entry["name"], "OpenCode");
    assert_eq!(
        entry["models"][0]["value"],
        "openrouter/particle-ai/particle-1"
    );
    assert_eq!(entry["models"][0]["label"], "Particle-1 \u{b7} OpenRouter");
    assert_eq!(entry["models"][0]["efforts"], json!(["low", "high"]));
    assert_eq!(entry["models"][0]["contextWindow"], 200000);
    // A model OpenCode names with a blank string is labelled by its id, so the catalog stays valid.
    assert_eq!(entry["models"][1]["label"], "big-pickle \u{b7} opencode");
    assert_eq!(entry["efforts"], json!(["high", "low"]));
    assert!(lineup_entry(&json!({"data": null}), None, || None).is_none());
}

/// Issue #482: OpenCode Console and OpenCode Go list the same models under the same names. Each
/// name says its provider, by OpenCode's own provider name (else its id), so the rows, the pill
/// (which shows the row label) and the search tell them apart.
#[test]
fn lineup_entry_names_the_provider_of_every_model() {
    let models = json!({"location":{"directory":"/home"},"data":[
        {"id":"deepseek-v4.1-flash","providerID":"opencode","name":"DeepSeek V4.1 Flash","variants":[]},
        {"id":"deepseek-v4.1-flash","providerID":"opencode-go","name":"DeepSeek V4.1 Flash","variants":[]},
        {"id":"kimi-k3","providerID":"opencode","name":"Kimi K3","variants":[]},
        {"id":"kimi-k3","providerID":"opencode-go","name":"Kimi K3","variants":[]},
        {"id":"moonshotai/kimi-k3","providerID":"openrouter","name":"Kimi K3","variants":[]},
        {"id":"glm-5.3","providerID":"opencode-go","name":"GLM-5.3","variants":[]},
        {"id":"glm-5.3","providerID":"zai","name":"GLM-5.3","variants":[]},
        {"id":"iceman-free","providerID":"opencode","name":"Iceman Free","variants":[]}
    ]});
    let mut asked = 0;
    let entry = lineup_entry(&models, None, || {
        asked += 1;
        Some(json!({"data":[
            {"id":"opencode","name":"OpenCode Console"},
            {"id":"opencode-go","name":"OpenCode Go"},
            {"id":"openrouter","name":"OpenRouter"}
        ]}))
    })
    .unwrap();
    assert_eq!(asked, 1);
    let rows: Vec<(&str, &str)> = entry["models"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            (
                row["value"].as_str().unwrap(),
                row["label"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            (
                "opencode/deepseek-v4.1-flash",
                "DeepSeek V4.1 Flash \u{b7} OpenCode Console"
            ),
            (
                "opencode-go/deepseek-v4.1-flash",
                "DeepSeek V4.1 Flash \u{b7} OpenCode Go"
            ),
            ("opencode/kimi-k3", "Kimi K3 \u{b7} OpenCode Console"),
            ("opencode-go/kimi-k3", "Kimi K3 \u{b7} OpenCode Go"),
            ("openrouter/moonshotai/kimi-k3", "Kimi K3 \u{b7} OpenRouter"),
            ("opencode-go/glm-5.3", "GLM-5.3 \u{b7} OpenCode Go"),
            // A provider OpenCode's provider list does not name shows its id.
            ("zai/glm-5.3", "GLM-5.3 \u{b7} zai"),
            (
                "opencode/iceman-free",
                "Iceman Free \u{b7} OpenCode Console"
            ),
        ]
    );
    // Without a provider list every name still says which provider it is.
    let entry = lineup_entry(&models, None, || None).unwrap();
    assert_eq!(
        entry["models"][1]["label"],
        "DeepSeek V4.1 Flash \u{b7} opencode-go"
    );

    // The pill names the thread's model by that row label, so it says the provider too.
    let catalog = json!({"agents":{"opencode":entry}});
    let model = detected_model(
        &json!({"model":{"providerID":"opencode-go","id":"kimi-k3"}}),
        &[],
        Some(&catalog),
    )
    .unwrap();
    assert_eq!(model.label, "Kimi K3 \u{b7} opencode-go");
}

/// The shape OpenCode 2.6.7 leaves when a turn cannot start: no assistant message, and the error on
/// the `idle` row that ends the turn.
#[test]
fn a_turn_that_could_not_start_says_why_once() {
    let idle = |error: Value| json!({"id":"msg_3","type":"idle","outcome":"failed","error":error,"time":{"created":3}});
    let user = json!({"id":"msg_1","type":"user","text":"hi","time":{"created":1}});
    let unavailable =
        json!({"type":"provider.no-route","message":"Model unavailable: neon/kimi-k3"});
    let rows = decode_messages(&[user.clone(), idle(unavailable.clone())]);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1].role, SessionChatRole::System);
    let shown = serde_json::to_string(&rows[1]).unwrap();
    assert!(shown.contains("Model unavailable: neon/kimi-k3"));
    assert!(shown.contains("neon.com/guides/opencode-neon-ai-gateway"));
    // The assistant's own error is the same failure, so the idle row adds nothing.
    let assistant = json!({"id":"msg_2","type":"assistant","content":[],"error":{"message":"Rate limited"},"time":{"created":2}});
    let rows = decode_messages(&[
        user.clone(),
        assistant,
        idle(json!({"message":"Rate limited"})),
    ]);
    assert_eq!(
        rows.iter()
            .filter(|row| row.role == SessionChatRole::System)
            .count(),
        1
    );
    // Two failed ends of one turn say it once, and an interrupted one reads as every agent's does.
    let rows = decode_messages(&[user.clone(), idle(unavailable.clone()), idle(unavailable)]);
    assert_eq!(rows.len(), 2);
    let rows = decode_messages(&[
        user.clone(),
        idle(json!({"type":"aborted","message":"Step interrupted"})),
    ]);
    assert_eq!(rows.len(), 2);
    assert!(!serde_json::to_string(&rows[1])
        .unwrap()
        .contains("Step interrupted"));
    // What OpenCode 2.6.7 writes for a turn the user stopped: the idle row has no error.
    let stopped = json!({"id":"msg_3","type":"idle","outcome":"interrupted","time":{"created":3}});
    assert_eq!(decode_messages(&[user.clone(), stopped]).len(), 1);
    // A turn that ended well has no error row.
    let done = json!({"id":"msg_3","type":"idle","outcome":"completed","time":{"created":3}});
    assert_eq!(decode_messages(&[user, done]).len(), 1);
}

#[test]
fn reads_the_variables_the_user_gave_opencodes_server() {
    assert_eq!(
        parse_service_env(
            r#"{"env":{"NEON_AI_GATEWAY_BASE_URL":"https://gateway.example","N":1}}"#
        ),
        [(
            "NEON_AI_GATEWAY_BASE_URL".to_string(),
            "https://gateway.example".to_string()
        )]
    );
    assert!(parse_service_env("{}").is_empty());
    assert!(parse_service_env("not json").is_empty());
}

#[test]
fn an_empty_xdg_config_home_counts_as_unset() {
    let home = std::path::Path::new("/home/someone");
    let unset = home.join(".config/opencode");
    assert_eq!(config_dir_in(None, home), unset);
    assert_eq!(config_dir_in(Some("".into()), home), unset);
    assert_eq!(
        config_dir_in(Some("/xdg".into()), home),
        std::path::Path::new("/xdg/opencode")
    );
}

struct MockOpenCodeState {
    session_id: String,
    pages: Vec<Vec<Value>>,
    updated_at: i64,
    idle_at: i64,
    working: bool,
    page_delay: std::time::Duration,
    message_requests: usize,
    session_requests: usize,
}

/// One event stream serves the whole test process, so a pretended reconnect drops the pages and
/// waits of every chat another test reads just then. That test runs apart from the others.
static EVENT_STREAM: std::sync::RwLock<()> = std::sync::RwLock::new(());

enum StreamUse {
    Shared(#[allow(dead_code)] std::sync::RwLockReadGuard<'static, ()>),
    Alone(#[allow(dead_code)] std::sync::RwLockWriteGuard<'static, ()>),
}

struct MockOpenCodeServer {
    _stream: StreamUse,
    home: tempfile::TempDir,
    state: std::sync::Arc<std::sync::Mutex<MockOpenCodeState>>,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    addr: std::net::SocketAddr,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl MockOpenCodeServer {
    fn start(initial: MockOpenCodeState) -> Self {
        let shared = EVENT_STREAM.read().unwrap_or_else(|e| e.into_inner());
        Self::start_with(StreamUse::Shared(shared), initial)
    }

    /// For a test that pretends the event stream reconnected.
    fn start_alone(initial: MockOpenCodeState) -> Self {
        let alone = EVENT_STREAM.write().unwrap_or_else(|e| e.into_inner());
        Self::start_with(StreamUse::Alone(alone), initial)
    }

    fn start_with(stream: StreamUse, initial: MockOpenCodeState) -> Self {
        use std::io::{BufRead, BufReader, Write};
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock opencode");
        listener.set_nonblocking(true).expect("nonblocking");
        let addr = listener.local_addr().expect("addr");
        let home = tempfile::tempdir().expect("mock home");
        let state_dir = state_directory_for(home.path());
        std::fs::create_dir_all(&state_dir).expect("state dir");
        std::fs::write(
            state_dir.join("service.json"),
            json!({
                "url": format!("http://127.0.0.1:{}", addr.port()),
                "password": "test-password",
            })
            .to_string(),
        )
        .expect("service.json");
        let state = std::sync::Arc::new(std::sync::Mutex::new(initial));
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let server_state = state.clone();
        let server_stop = stop.clone();
        let thread = std::thread::spawn(move || {
            while !server_stop.load(std::sync::atomic::Ordering::Acquire) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));
                        let mut reader = BufReader::new(stream.try_clone().expect("clone stream"));
                        let mut request_line = String::new();
                        if reader.read_line(&mut request_line).unwrap_or(0) == 0 {
                            continue;
                        }
                        loop {
                            let mut header = String::new();
                            if reader.read_line(&mut header).unwrap_or(0) == 0
                                || header == "\r\n"
                                || header == "\n"
                            {
                                break;
                            }
                        }
                        let path = request_line.split_whitespace().nth(1).unwrap_or("/");
                        let (body, delay) = {
                            let mut st = server_state.lock().expect("lock mock state");
                            let sid = st.session_id.clone();
                            let base = format!("/api/session/{sid}");
                            if path == base {
                                st.session_requests += 1;
                                (
                                    json!({
                                        "data": {
                                            "id": sid,
                                            "time": {
                                                "created": 1000,
                                                "updated": st.updated_at,
                                                "idle": st.idle_at,
                                            }
                                        }
                                    }),
                                    std::time::Duration::ZERO,
                                )
                            } else if path == format!("{base}/permission")
                                || path == format!("{base}/form")
                            {
                                (json!({"data": []}), std::time::Duration::ZERO)
                            } else if path == "/api/session/active" {
                                let data = if st.working {
                                    json!({ sid: {} })
                                } else {
                                    json!({})
                                };
                                (json!({"data": data}), std::time::Duration::ZERO)
                            } else if let Some(rest) = path.strip_prefix(&format!("{base}/message"))
                            {
                                st.message_requests += 1;
                                let page_index = rest
                                    .split("cursor=")
                                    .nth(1)
                                    .and_then(|c| c.split('&').next())
                                    .and_then(|c| c.parse::<usize>().ok())
                                    .unwrap_or(0);
                                let rows = st.pages.get(page_index).cloned().unwrap_or_default();
                                let next = (page_index + 1 < st.pages.len())
                                    .then(|| (page_index + 1).to_string());
                                let cursor = match next {
                                    Some(next) => json!({"next": next}),
                                    None => json!({}),
                                };
                                (json!({"data": rows, "cursor": cursor}), st.page_delay)
                            } else {
                                (json!({"data": {}}), std::time::Duration::ZERO)
                            }
                        };
                        if !delay.is_zero() {
                            std::thread::sleep(delay);
                        }
                        let payload = body.to_string();
                        let response = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            payload.len(),
                            payload
                        );
                        let _ = stream.write_all(response.as_bytes());
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(std::time::Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            _stream: stream,
            home,
            state,
            stop,
            addr,
            thread: Some(thread),
        }
    }

    fn client(&self) -> Client {
        let _ = self.addr;
        Client::discover_for_home(self.home.path()).expect("discover mock client")
    }
}

impl Drop for MockOpenCodeServer {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[test]
fn idle_unchanged_conversation_skips_message_pagination_while_stream_connected() {
    let sid = format!("ses_reval_{}", uuid::Uuid::new_v4().simple());
    let server = MockOpenCodeServer::start_alone(MockOpenCodeState {
        session_id: sid.clone(),
        pages: vec![vec![
            json!({"id": "msg_1", "type": "user", "text": "hi", "time": {"created": 1000}}),
            json!({"id": "msg_2", "type": "assistant", "time": {"created": 1100, "completed": 1200}, "content": [{"type": "text", "text": "done"}]}),
            json!({"id": "msg_3", "type": "idle", "outcome": "completed", "time": {"created": 1200}}),
        ]],
        updated_at: 1200,
        idle_at: 1200,
        working: false,
        page_delay: std::time::Duration::ZERO,
        message_requests: 0,
        session_requests: 0,
    });
    let client = server.client();
    let mirror_file = server.home.path().join(format!("{sid}.jsonl"));

    // Initial read fetches messages and writes the mirror file.
    let first = mirror::refresh_mirror_for_test(
        &client,
        &sid,
        &mirror_file,
        Some(std::time::Duration::from_secs(5)),
        None,
        true,
        1,
        false,
    )
    .expect("initial refresh");
    assert_eq!(first, MirrorRefresh::Updated);
    assert_eq!(server.state.lock().unwrap().message_requests, 1);

    // After freshness expires while the stream stays connected with no event, lightweight
    // revalidation confirms nothing changed without fetching any message pages.
    let revalidated = mirror::refresh_mirror_for_test(
        &client,
        &sid,
        &mirror_file,
        Some(std::time::Duration::from_secs(5)),
        None,
        true,
        1,
        true,
    )
    .expect("lightweight revalidation");
    assert_eq!(revalidated, MirrorRefresh::Unchanged);
    assert_eq!(
        server.state.lock().unwrap().message_requests,
        1,
        "idle unchanged conversation must not re-paginate messages"
    );
    assert_eq!(server.state.lock().unwrap().session_requests, 2);

    // `form.created` carries `data.form.sessionID` (not `data.sessionID`) and must trigger a full
    // refetch on the next read.
    events::handle_event_for_test(&json!({
        "type": "form.created",
        "data": {"form": {"id": "frm_1", "sessionID": sid}}
    }));
    let after_form = mirror::refresh_mirror_for_test(
        &client,
        &sid,
        &mirror_file,
        Some(std::time::Duration::from_secs(5)),
        None,
        true,
        1,
        false,
    )
    .expect("refresh after form event");
    assert_eq!(after_form, MirrorRefresh::Unchanged);
    assert_eq!(
        server.state.lock().unwrap().message_requests,
        2,
        "form.created must mark the conversation stale"
    );

    // A stream reconnect bumps GENERATION and forces a full refetch (WHY 2026-10-17).
    events::bump_generation_for_test();
    let _ = mirror::refresh_mirror_for_test(
        &client,
        &sid,
        &mirror_file,
        Some(std::time::Duration::from_secs(5)),
        None,
        true,
        2,
        false,
    )
    .expect("refresh after reconnect");
    assert_eq!(server.state.lock().unwrap().message_requests, 3);

    // Explicit `invalidate` always forces a fresh read (WHY 2026-11-10 / 2026-11-26).
    invalidate(&sid);
    let _ = mirror::snapshot_for_test(&client, &sid, &mirror_file, None, true, 2, false)
        .expect("fresh snapshot after invalidate");
    assert_eq!(server.state.lock().unwrap().message_requests, 4);
}

#[test]
fn background_fetch_respects_total_budget_keeps_last_mirror_and_backs_off() {
    let sid = format!("ses_budget_{}", uuid::Uuid::new_v4().simple());
    let server = MockOpenCodeServer::start(MockOpenCodeState {
        session_id: sid.clone(),
        pages: vec![vec![
            json!({"id": "msg_init_u", "type": "user", "text": "initial", "time": {"created": 1000}}),
            json!({"id": "msg_init_a", "type": "assistant", "time": {"created": 1100, "completed": 1200}, "content": [{"type": "text", "text": "KEEP_PREVIOUS_MIRROR"}]}),
            json!({"id": "msg_init_i", "type": "idle", "outcome": "completed", "time": {"created": 1200}}),
        ]],
        updated_at: 1200,
        idle_at: 1200,
        working: false,
        page_delay: std::time::Duration::ZERO,
        message_requests: 0,
        session_requests: 0,
    });
    let client = server.client();
    let mirror_file = server.home.path().join(format!("{sid}.jsonl"));

    // First fetch writes the initial mirror file.
    assert_eq!(
        mirror::refresh_mirror_for_test(&client, &sid, &mirror_file, None, None, false, 1, false)
            .expect("initial"),
        MirrorRefresh::Updated
    );
    let before_text = std::fs::read_to_string(&mirror_file).expect("mirror text");
    assert!(before_text.contains("KEEP_PREVIOUS_MIRROR"));

    // Zero-progress timeout (page 0 takes 350ms > 180ms budget): must error, keep the previous
    // mirror intact, and enter exponential backoff.
    {
        let mut st = server.state.lock().unwrap();
        st.pages = (0..6)
            .map(|i| {
                vec![json!({
                    "id": format!("msg_u_{i}"),
                    "type": "user",
                    "text": format!("turn {i}"),
                    "time": {"created": 1000 + i as i64 * 10}
                })]
            })
            .collect();
        st.pages.push(vec![
            json!({"id": "msg_new_a", "type": "assistant", "time": {"created": 2000, "completed": 2100}, "content": [{"type": "text", "text": "NEW_AFTER_RECOVERY"}]}),
            json!({"id": "msg_new_i", "type": "idle", "outcome": "completed", "time": {"created": 2100}}),
        ]);
        st.updated_at = 2100;
        st.idle_at = 2100;
        st.page_delay = std::time::Duration::from_millis(350);
        st.message_requests = 0;
    }
    let started = std::time::Instant::now();
    let timed_out = mirror::refresh_mirror_for_test(
        &client,
        &sid,
        &mirror_file,
        Some(std::time::Duration::from_millis(180)),
        Some((
            std::time::Duration::from_secs(30),
            std::time::Duration::from_secs(120),
        )),
        false,
        1,
        true,
    );
    assert!(
        timed_out.is_err(),
        "zero-progress timeout must fail and trigger backoff"
    );
    assert!(
        started.elapsed() < std::time::Duration::from_millis(600),
        "total fetch budget must stop quickly (took {:?})",
        started.elapsed()
    );
    assert_eq!(
        std::fs::read_to_string(&mirror_file).expect("mirror kept"),
        before_text,
        "timed-out refresh must keep the previous mirror file on disk"
    );

    // Immediate next background attempt backs off without hitting OpenCode again.
    let reqs_after_timeout = server.state.lock().unwrap().message_requests;
    let backed_off = mirror::refresh_mirror_for_test(
        &client,
        &sid,
        &mirror_file,
        Some(std::time::Duration::from_millis(180)),
        Some((
            std::time::Duration::from_secs(30),
            std::time::Duration::from_secs(120),
        )),
        false,
        1,
        true,
    )
    .expect("backed off returns Ok(BackedOff)");
    assert_eq!(backed_off, MirrorRefresh::BackedOff);
    assert_eq!(
        server.state.lock().unwrap().message_requests,
        reqs_after_timeout,
        "backed-off conversation must not hit /message again"
    );

    // Unbounded `messages_until(..., None)` (the send path) still reads all slow pages cleanly.
    server.state.lock().unwrap().page_delay = std::time::Duration::from_millis(30);
    let all_rows = client
        .messages_until(&sid, None)
        .expect("unbounded read succeeds even past background budget");
    assert_eq!(all_rows.len(), 8);

    // Once OpenCode recovers and SSE reconnects (connect_gen advances), backoff clears and the
    // mirror updates.
    server.state.lock().unwrap().page_delay = std::time::Duration::ZERO;
    let recovered = mirror::refresh_mirror_for_test(
        &client,
        &sid,
        &mirror_file,
        Some(std::time::Duration::from_secs(5)),
        Some((
            std::time::Duration::from_secs(30),
            std::time::Duration::from_secs(120),
        )),
        true,
        2,
        true,
    )
    .expect("recovered after reconnect");
    assert_eq!(recovered, MirrorRefresh::Updated);
    assert!(std::fs::read_to_string(&mirror_file)
        .expect("updated mirror")
        .contains("NEW_AFTER_RECOVERY"));
}

#[test]
fn slow_history_past_chunk_budget_resumes_from_last_cursor_and_arrives() {
    let sid = format!("ses_resume_{}", uuid::Uuid::new_v4().simple());
    let mut pages: Vec<Vec<Value>> = (0..6)
        .map(|i| {
            vec![json!({
                "id": format!("msg_r_{i}"),
                "type": "user",
                "text": format!("page {i}"),
                "time": {"created": 1000 + i as i64 * 10}
            })]
        })
        .collect();
    pages.push(vec![
        json!({"id": "msg_r_final", "type": "assistant", "time": {"created": 2000, "completed": 2100}, "content": [{"type": "text", "text": "RESUMED_SLOW_HISTORY_OK"}]}),
        json!({"id": "msg_r_idle", "type": "idle", "outcome": "completed", "time": {"created": 2100}}),
    ]);
    let server = MockOpenCodeServer::start(MockOpenCodeState {
        session_id: sid.clone(),
        pages,
        updated_at: 2100,
        idle_at: 2100,
        working: false,
        // 7 pages * 120ms = 840ms, exceeds one 750ms chunk budget (with 500ms stop margin, ~2-3
        // pages complete per chunk).
        page_delay: std::time::Duration::from_millis(120),
        message_requests: 0,
        session_requests: 0,
    });
    let client = server.client();
    let mirror_file = server.home.path().join(format!("{sid}.jsonl"));

    let mut chunks = 0usize;
    let mut final_outcome = None;
    for _ in 0..10 {
        chunks += 1;
        let outcome = mirror::refresh_mirror_for_test(
            &client,
            &sid,
            &mirror_file,
            Some(std::time::Duration::from_millis(750)),
            Some((
                std::time::Duration::from_secs(30),
                std::time::Duration::from_secs(120),
            )),
            true,
            1,
            false,
        )
        .expect("resumable chunk must not error or back off");
        if outcome == MirrorRefresh::Updated {
            final_outcome = Some(outcome);
            break;
        }
        assert_eq!(
            outcome,
            MirrorRefresh::InProgress,
            "partial chunk must report InProgress (not BackedOff)"
        );
    }
    assert_eq!(final_outcome, Some(MirrorRefresh::Updated));
    assert!(
        chunks >= 2,
        "test must span multiple chunks to verify cursor resumption (took {chunks})"
    );
    let total_msg_reqs = server.state.lock().unwrap().message_requests;
    assert_eq!(
        total_msg_reqs, 7,
        "resumed pagination must fetch each of the 7 pages once without restarting from page 0"
    );
    let text = std::fs::read_to_string(&mirror_file).expect("mirror written");
    assert!(text.contains("RESUMED_SLOW_HISTORY_OK"));
    assert!(text.contains("page 0"));
}

#[test]
fn background_pacing_skips_deltas_and_mid_turn_churn_but_runs_on_turn_end_and_no_delivery_backoff()
{
    let sid = format!("ses_pace_{}", uuid::Uuid::new_v4().simple());
    let server = MockOpenCodeServer::start(MockOpenCodeState {
        session_id: sid.clone(),
        pages: vec![vec![
            json!({"id": "msg_p_u", "type": "user", "text": "work", "time": {"created": 1000}}),
            json!({"id": "msg_p_a", "type": "assistant", "time": {"created": 1100}, "content": [{"type": "text", "text": ""}]}),
        ]],
        updated_at: 1100,
        idle_at: 0,
        working: true,
        page_delay: std::time::Duration::ZERO,
        message_requests: 0,
        session_requests: 0,
    });
    let client = server.client();
    let mirror_file = server.home.path().join(format!("{sid}.jsonl"));

    assert_eq!(
        mirror::refresh_mirror_for_test(&client, &sid, &mirror_file, None, None, true, 1, false)
            .expect("initial"),
        MirrorRefresh::Updated
    );
    assert_eq!(server.state.lock().unwrap().message_requests, 1);
    let initial_mirror = std::fs::read_to_string(&mirror_file).expect("initial mirror");

    // Simulate a slow conversation whose previous full read took 30s.
    mirror::set_last_fetch_duration_for_test(&sid, std::time::Duration::from_secs(30));

    // Streaming text deltas must NOT cause background mirror rewrites or /message reads.
    events::handle_event_for_test(&json!({
        "type": "session.text.delta",
        "data": {"sessionID": sid, "assistantMessageID": "msg_p_a", "ordinal": 0, "delta": "token "}
    }));
    assert_eq!(
        mirror::refresh_mirror_for_test(&client, &sid, &mirror_file, None, None, true, 1, false)
            .expect("delta skip"),
        MirrorRefresh::Unchanged
    );
    assert_eq!(server.state.lock().unwrap().message_requests, 1);
    assert_eq!(
        std::fs::read_to_string(&mirror_file).expect("mirror unchanged on delta"),
        initial_mirror
    );

    // Routine non-delta mid-turn event (tool step) within the 30s cooldown must NOT re-fetch all
    // message pages yet.
    events::handle_event_for_test(&json!({
        "type": "message.updated",
        "data": {"sessionID": sid}
    }));
    assert_eq!(
        mirror::refresh_mirror_for_test(&client, &sid, &mirror_file, None, None, true, 1, false)
            .expect("cooldown skip"),
        MirrorRefresh::Unchanged
    );
    assert_eq!(
        server.state.lock().unwrap().message_requests,
        1,
        "mid-turn event within per-chat cooldown must skip full pagination"
    );

    // Turn-end event (`session.execution.succeeded`) bypasses cooldown immediately.
    {
        let mut st = server.state.lock().unwrap();
        st.working = false;
        st.updated_at = 2500;
        st.idle_at = 2500;
        st.pages = vec![vec![
            json!({"id": "msg_p_u", "type": "user", "text": "work", "time": {"created": 1000}}),
            json!({"id": "msg_p_a", "type": "assistant", "time": {"created": 1100, "completed": 2500}, "content": [{"type": "text", "text": "TURN_END_IMMEDIATE_OK"}]}),
            json!({"id": "msg_p_i", "type": "idle", "outcome": "completed", "time": {"created": 2500}}),
        ]];
    }
    events::handle_event_for_test(&json!({
        "type": "session.execution.succeeded",
        "data": {"sessionID": sid}
    }));
    assert_eq!(
        mirror::refresh_mirror_for_test(&client, &sid, &mirror_file, None, None, true, 1, false)
            .expect("turn end runs immediately"),
        MirrorRefresh::Updated
    );
    assert_eq!(server.state.lock().unwrap().message_requests, 2);
    assert!(std::fs::read_to_string(&mirror_file)
        .expect("mirror updated")
        .contains("TURN_END_IMMEDIATE_OK"));

    // Delivery-style no-backoff timeout (`record_backoff: None`) must NOT put off background reads.
    server.state.lock().unwrap().page_delay = std::time::Duration::from_millis(300);
    let delivery_err = mirror::refresh_mirror_for_test_with_opts(
        &client,
        &sid,
        &mirror_file,
        Some(std::time::Duration::from_millis(120)),
        true,
        None,
        false,
        1,
        true,
    );
    assert!(delivery_err.is_err());
    server.state.lock().unwrap().page_delay = std::time::Duration::ZERO;
    let bg_after = mirror::refresh_mirror_for_test(
        &client,
        &sid,
        &mirror_file,
        Some(std::time::Duration::from_secs(5)),
        Some((
            std::time::Duration::from_secs(30),
            std::time::Duration::from_secs(120),
        )),
        false,
        1,
        true,
    )
    .expect("background read not backed off by delivery failure");
    assert_ne!(bg_after, MirrorRefresh::BackedOff);
}

#[test]
fn lead_summary_reads_only_small_endpoints_without_message_pagination() {
    let sid = format!("ses_summary_{}", uuid::Uuid::new_v4().simple());
    let server = MockOpenCodeServer::start(MockOpenCodeState {
        session_id: sid.clone(),
        pages: vec![vec![
            json!({"id": "msg_s_1", "type": "user", "text": "hi", "time": {"created": 1000}}),
        ]],
        updated_at: 1200,
        idle_at: 1200,
        working: true,
        page_delay: std::time::Duration::ZERO,
        message_requests: 0,
        session_requests: 0,
    });
    let client = server.client();
    let summary = mirror::lead_summary_for_test(&client, &sid, true, true).expect("lead summary");
    assert!(summary.working);
    assert_eq!(summary.info["time"]["idle"].as_i64(), Some(1200));
    assert_eq!(
        server.state.lock().unwrap().message_requests,
        0,
        "lead_summary must never paginate /message"
    );
    assert_eq!(server.state.lock().unwrap().session_requests, 1);
}

fn slow_two_page_server(sid: &str) -> MockOpenCodeServer {
    MockOpenCodeServer::start(MockOpenCodeState {
        session_id: sid.to_string(),
        pages: vec![
            vec![json!({"id": "m_u", "type": "user", "text": "go", "time": {"created": 1000}})],
            vec![
                json!({"id": "m_a", "type": "assistant", "time": {"created": 2000, "completed": 2100}, "content": [{"type": "text", "text": "DONE"}]}),
                json!({"id": "m_i", "type": "idle", "outcome": "completed", "time": {"created": 2100}}),
            ],
        ],
        updated_at: 2100,
        idle_at: 2100,
        working: false,
        page_delay: std::time::Duration::from_millis(300),
        message_requests: 0,
        session_requests: 0,
    })
}

/// GitHub #3387: with the event stream away and a history longer than one part, a waiting report
/// is answered by the first complete read that began after it asked, however old that read is by
/// then; a read already under way when it asked is not enough.
#[test]
fn a_waiting_report_is_answered_by_one_full_read_with_the_stream_away() {
    use super::mirror::{confirmation, request_confirmation, take_awaited_confirmation};
    let sid = format!("ses_confirm_{}", uuid::Uuid::new_v4().simple());
    let server = slow_two_page_server(&sid);
    let client = server.client();
    let mirror_file = server.home.path().join(format!("{sid}.jsonl"));
    let part = || {
        mirror::refresh_mirror_for_test(
            &client,
            &sid,
            &mirror_file,
            Some(std::time::Duration::from_millis(700)),
            None,
            false,
            1,
            false,
        )
        .expect("a part of the history")
    };
    assert_eq!(part(), MirrorRefresh::InProgress);
    let ticket = request_confirmation(&sid);
    let waiting = Confirmation::Waiting {
        unreachable_since: None,
    };
    assert_eq!(part(), MirrorRefresh::Updated);
    assert_eq!(
        confirmation(&sid, ticket),
        waiting,
        "that read began before"
    );
    assert!(!take_awaited_confirmation(&sid));

    assert_eq!(part(), MirrorRefresh::InProgress);
    assert_eq!(confirmation(&sid, ticket), waiting);
    assert_eq!(part(), MirrorRefresh::Unchanged);
    // Longer than a read counts as fresh without the stream.
    std::thread::sleep(std::time::Duration::from_millis(600));
    assert_eq!(
        confirmation(&sid, ticket),
        Confirmation::Ended { at: Some(2100) }
    );
    assert!(take_awaited_confirmation(&sid), "the supervisor is woken");
    assert!(!take_awaited_confirmation(&sid), "once");
}

#[test]
fn a_page_without_an_answer_keeps_the_pages_read_before_it() {
    let sid = format!("ses_keep_{}", uuid::Uuid::new_v4().simple());
    let server = slow_two_page_server(&sid);
    let client = server.client();
    let mirror_file = server.home.path().join(format!("{sid}.jsonl"));
    let part = |millis| {
        mirror::refresh_mirror_for_test(
            &client,
            &sid,
            &mirror_file,
            Some(std::time::Duration::from_millis(millis)),
            None,
            true,
            1,
            false,
        )
    };
    assert_eq!(part(700).expect("first page"), MirrorRefresh::InProgress);
    assert!(part(150).is_err(), "the second page gets no answer in time");
    assert_eq!(part(2_000).expect("second page"), MirrorRefresh::Updated);
    assert_eq!(
        server.state.lock().unwrap().message_requests,
        3,
        "the first page is not read again"
    );
}

/// Only a read of the messages may say what an idle chat is compared with: a change the stream
/// never reported is noticed even when the turn observer saw the new state first.
#[test]
fn a_change_seen_by_the_small_read_first_still_reads_the_messages() {
    let sid = format!("ses_seen_{}", uuid::Uuid::new_v4().simple());
    let server = slow_two_page_server(&sid);
    server.state.lock().unwrap().page_delay = std::time::Duration::ZERO;
    let client = server.client();
    let mirror_file = server.home.path().join(format!("{sid}.jsonl"));
    let read = || {
        mirror::refresh_mirror_for_test(&client, &sid, &mirror_file, None, None, true, 1, true)
            .expect("read")
    };
    assert_eq!(read(), MirrorRefresh::Updated);
    {
        let mut state = server.state.lock().unwrap();
        state.updated_at = 3000;
        state.pages[1].push(json!({"id": "m_a2", "type": "assistant", "time": {"created": 2900, "completed": 3000}, "content": [{"type": "text", "text": "LATER"}]}));
    }
    mirror::lead_summary_for_test(&client, &sid, true, true).expect("the observer's read");
    assert_eq!(read(), MirrorRefresh::Updated);
    assert!(std::fs::read_to_string(&mirror_file)
        .expect("mirror")
        .contains("LATER"));
}

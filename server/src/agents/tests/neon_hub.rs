//! Neon Hub: OpenCode on Neon's AI Gateway under its own name, logo and default model. It must
//! stay apart from plain OpenCode and from Antigravity, whose model is Gemini 4 Neon.

use ghostex_gx_protocol::agent_presets::NEON_HUB_DEFAULT_MODEL;
use serde_json::{json, Map, Value};

use super::*;
use crate::agent_model_pins::{default_key, resolve_launch_default, session_default_key};
use crate::domain::DomainRepository;

fn map(value: Value) -> Map<String, Value> {
    value.as_object().cloned().expect("object")
}

/// A new session of `agent_id`, stored, with `saved` as the project's agent list.
fn created(
    db: &rusqlite::Connection,
    agent_id: &str,
    saved: Value,
) -> (Value, Value, LifecycleParams) {
    let repository = DomainRepository::new(db, "S7k");
    let project = repository
        .create_project(&map(json!({
            "customAgents": saved,
            "name": "Neon",
            "path": std::env::temp_dir()
        })))
        .expect("project");
    let params = create_agent_session_params_for_project(
        db,
        &project,
        &map(json!({ "agentId": agent_id, "projectId": project["projectId"] })),
    )
    .expect("create params");
    let session = repository
        .create_session(&params, false)
        .expect("create session");
    let lifecycle = LifecycleParams {
        project_id: session["projectId"].as_str().unwrap().to_string(),
        session_id: session["sessionId"].as_str().unwrap().to_string(),
    };
    (project, session, lifecycle)
}

fn launch_command(session: &Value) -> &str {
    session["launchSettings"]["agentLaunchPlan"]["command"]
        .as_str()
        .expect("launch command")
}

#[test]
fn a_new_neon_hub_session_runs_opencode_on_its_own_default_model() {
    let (_temp, db) = open_test_database();
    let (project, session, _) = created(&db, "neon-hub", json!([]));
    assert_eq!(session["agentId"], "neon-hub");
    assert_eq!(session["title"], "Neon Hub Session");
    assert!(launch_command(&session).starts_with("opencode"));
    assert_eq!(
        session["runtimeSettings"]["agentModelPin"]["model"],
        NEON_HUB_DEFAULT_MODEL
    );
    assert_eq!(
        session_agent_family_id(&project, &session).as_deref(),
        Some("opencode")
    );
    assert!(switchable_session_agents(&project, &session).is_empty());
}

#[test]
fn plain_opencode_keeps_its_own_default() {
    let (_temp, db) = open_test_database();
    let (project, session, _) = created(&db, "opencode", json!([]));
    assert_eq!(session["agentId"], "opencode");
    assert_eq!(session["title"], "OpenCode Session");
    assert!(session["runtimeSettings"]["agentModelPin"]
        .get("model")
        .is_none());
    assert_eq!(
        session_agent_family_id(&project, &session).as_deref(),
        Some("opencode")
    );
    assert!(!switchable_session_agents(&project, &session)
        .iter()
        .any(|agent| agent.agent_id == "neon-hub"));
}

#[test]
fn a_wrapper_command_and_full_permissions_reach_the_launch_and_the_resume() {
    let (_temp, db) = open_test_database();
    let saved = json!([{
        "agentId": "neon-hub", "command": "neon-opencode", "icon": "neon", "name": "Neon Hub",
        "acceptAllMode": "enabled"
    }]);
    let (project, mut session, _) = created(&db, "neon-hub", saved);
    assert!(launch_command(&session).starts_with("neon-opencode --auto"));
    session["runtimeSettings"]["agentSessionId"] = json!("ses_neonhub1");
    let plan = build_agent_resume_plan(&project, &session, &normalize_agent_settings(None));
    let primary = plan["primaryCommand"].as_str().expect("resume command");
    assert!(primary.contains("neon-opencode"), "{primary}");
    assert!(primary.contains("--auto"), "{primary}");
    assert!(primary.contains("ses_neonhub1"), "{primary}");
}

#[test]
fn a_resumed_session_stays_neon_hub_when_its_process_reads_as_opencode() {
    let (_temp, db) = open_test_database();
    let repository = DomainRepository::new(&db, "S7k");
    for agent_id in ["neon-hub", "opencode"] {
        let (_, session, lifecycle) = created(&db, agent_id, json!([]));
        apply_live_process_session_identity(
            &repository,
            &session,
            &lifecycle.project_id,
            &lifecycle.session_id,
            Some("opencode".to_string()),
            Some("ses_live1".to_string()),
            None,
        )
        .expect("live process identity");
        let updated = repository
            .get_session(&lifecycle.project_id, &lifecycle.session_id)
            .expect("read")
            .expect("session");
        assert_eq!(updated["agentId"], agent_id);
        assert_eq!(updated["runtimeSettings"]["agentSessionId"], "ses_live1");
        assert!(!launch_agent_mismatch(&updated, Some("opencode")));
        assert!(launch_agent_mismatch(&updated, Some("antigravity")));
    }
}

#[test]
fn a_fork_stays_neon_hub() {
    let (_temp, db) = open_test_database();
    let (project, mut session, _) = created(&db, "neon-hub", json!([]));
    // OpenCode forks in its Native host.
    session["runtimeSettings"][crate::acp::SESSION_NON_CLI_ACTIVE_KEY] = json!(true);
    session["runtimeSettings"][crate::acp::SESSION_ACP_FAMILY_KEY] = json!("opencode");
    session["runtimeSettings"]["agentSessionId"] = json!("ses_neonhub1");
    let settings = normalize_agent_settings(None);
    let plan = build_agent_fork_plan(&project, &session, &settings);
    assert!(plan.to_string().contains("ses_neonhub1"), "{plan}");
    let fork = create_agent_fork_session_params(&project, &session, &plan);
    assert_eq!(fork["agentId"], "neon-hub");
    session["agentId"] = json!("opencode");
    session["runtimeSettings"]["launchAgentId"] = json!("opencode");
    let fork = create_agent_fork_session_params(&project, &session, &plan);
    assert_eq!(fork["agentId"], "opencode");
}

#[test]
fn only_its_whole_name_is_neon_hub() {
    for name in ["neon-hub", "Neon Hub", "NEON-HUB", "neon_hub"] {
        assert_eq!(normalize_agent_id(Some(name)).as_deref(), Some("neon-hub"));
    }
    for name in ["neon", "Gemini 4 Neon", "gemini-4-neon", "antigravity"] {
        assert_ne!(normalize_agent_id(Some(name)).as_deref(), Some("neon-hub"));
    }
    assert_eq!(
        infer_agent_id_from_command("agy --model gemini-4-neon --effort high").as_deref(),
        Some("antigravity")
    );
    assert_eq!(
        infer_agent_id_from_command("opencode run -m neon/kimi-k3").as_deref(),
        Some("opencode")
    );
}

#[test]
fn an_antigravity_session_titled_neon_stays_antigravity() {
    let (_temp, db) = open_test_database();
    let repository = DomainRepository::new(&db, "S7k");
    let (project, session, lifecycle) = created(&db, "antigravity", json!([]));
    for title in [
        "Neon",
        "Neon Hub",
        "Gemini 4 Neon (High)",
        "neon: fix login",
    ] {
        assert!(!matches!(
            get_terminal_title_detected_agent_name(title).as_deref(),
            Some("neon-hub" | "opencode")
        ));
        repository
            .update_session(&map(json!({
                "projectId": lifecycle.project_id, "sessionId": lifecycle.session_id, "title": title
            })))
            .expect("rename");
        let renamed = repository
            .get_session(&lifecycle.project_id, &lifecycle.session_id)
            .expect("read")
            .expect("session");
        assert_eq!(renamed["agentId"], "antigravity");
        assert_eq!(
            session_agent_family_id(&project, &renamed).as_deref(),
            Some("antigravity")
        );
    }
    assert_eq!(session["agentId"], "antigravity");
}

#[test]
fn default_models_do_not_leak_between_neon_hub_and_opencode() {
    let settings = map(json!({ "agentDefaultModels": {
        "neon-hub": "neon/glm-5-3", "opencode": "openai/gpt-6-luna"
    } }));
    let model = |key: &str| resolve_launch_default(key, Some(&settings)).map(|pin| pin.model);
    assert_eq!(model("neon-hub").as_deref(), Some("neon/glm-5-3"));
    assert_eq!(model("opencode").as_deref(), Some("openai/gpt-6-luna"));
    // Another provider's model is no Neon Hub default, whoever wrote it there.
    let foreign = map(json!({ "agentDefaultModels": { "neon-hub": "openai/gpt-6-luna" } }));
    assert_eq!(
        resolve_launch_default("neon-hub", Some(&foreign)).map(|pin| pin.model),
        Some(NEON_HUB_DEFAULT_MODEL.to_string())
    );
    assert_eq!(default_key("neon-hub", "opencode"), "neon-hub");
    assert_eq!(default_key("opencode", "opencode"), "opencode");
    assert_eq!(
        session_default_key(&json!({ "agentId": "custom-oc-1" }), "opencode"),
        "opencode"
    );
}

#[test]
fn a_coordinator_thread_on_neon_hub_takes_only_the_gateways_models() {
    let (_temp, db) = open_test_database();
    let repository = DomainRepository::new(&db, "S7k");
    let project = repository
        .create_project(&map(
            json!({ "name": "Neon", "path": std::env::temp_dir() }),
        ))
        .expect("project");
    let start = |agent: &str, model: &str| {
        create_agent_session_params_for_project(
            &db,
            &project,
            &map(json!({
                "agentId": agent, "projectId": project["projectId"], "agentModel": model,
                "coordinatorThread": true
            })),
        )
    };
    assert!(start("neon-hub", "neon/grok-4-7").is_ok());
    let refused = start("neon-hub", "openai/gpt-6-luna").expect_err("another provider's model");
    assert!(refused
        .message
        .contains("Neon Hub runs the models of Neon's AI Gateway"));
    assert!(start("opencode", "openai/gpt-6-luna").is_ok());
}

/// The desktop and the phone open a session's chat by the icon and the name gxserver sends, so a
/// change here needs the phone's `agentIcons.ts` and `session-chat-agents.generated.ts` too.
#[test]
fn clients_get_its_icon_id_and_name() {
    // Turning it on in Settings saves its row, with the icon; without a row the icon is the id.
    let turned_on = json!([{
        "agentId": "neon-hub", "command": "opencode", "icon": "neon", "isDefault": true, "name": "Neon Hub"
    }]);
    for (saved, icon) in [(turned_on, "neon"), (json!([]), "neon-hub")] {
        let (_temp, db) = open_test_database();
        let (project, session, _) = created(&db, "neon-hub", saved);
        let row = crate::presentation::project_presentation_session(
            &project,
            "group",
            &session,
            "2026-12-24T12:00:00Z",
        );
        assert_eq!(row["agentId"], "neon-hub");
        assert_eq!(row["agentIcon"], icon);
        assert_eq!(row["agentName"], "Neon Hub");
    }
}

#[test]
fn a_custom_agent_with_the_neon_logo_has_opencodes_chat() {
    let (_temp, db) = open_test_database();
    let saved = json!([{
        "agentId": "custom-gateway-1", "command": "opencode", "icon": "neon", "name": "Gateway"
    }]);
    let (_, session, _) = created(&db, "custom-gateway-1", saved);
    assert_eq!(
        crate::session_chat_follower::session_chat_agent_for_session(&session).as_deref(),
        Some("opencode")
    );
}

/// The create the app's Ghostex AI, GBots and coordinators send with no model named.
fn coordinator_params(agent_id: &str, icon: &str) -> Map<String, Value> {
    let rows = [json!({ "agentId": agent_id, "command": "opencode", "icon": icon, "name": "x" })];
    map(crate::coordinators::coordinator_create_params(
        crate::coordinators::CoordinatorLaunch {
            agent_rows: &rows,
            project_id: "P1",
            agent_id,
            title: None,
            goal: "Goal".to_string(),
            task: "Task".to_string(),
            model: None,
            effort: None,
        },
    ))
}

#[test]
fn ghostex_ai_and_gbots_start_neon_hub_on_its_own_default() {
    let params = coordinator_params("neon-hub", "neon");
    assert_eq!(params["agentModel"], NEON_HUB_DEFAULT_MODEL);
    // Never the gateway's default for OpenCode itself, whose own Kimi or Luna it may be.
    assert_ne!(
        coordinator_params("opencode", "opencode").get("agentModel"),
        Some(&json!(NEON_HUB_DEFAULT_MODEL))
    );
    // The launch takes it, which refused OpenCode's default (a 400 before).
    let (_temp, db) = open_test_database();
    let repository = DomainRepository::new(&db, "S7k");
    let project = repository
        .create_project(&map(
            json!({ "name": "Neon", "path": std::env::temp_dir() }),
        ))
        .expect("project");
    let mut params = params;
    params.insert("projectId".into(), project["projectId"].clone());
    assert!(create_agent_session_params_for_project(&db, &project, &params).is_ok());
}

#[test]
fn generate_name_renames_it_through_opencodes_service() {
    use crate::server::{is_generic_agent_session_title, normalize_agent_name};
    // The service branch of manual_title.rs is keyed by this name.
    assert_eq!(
        normalize_agent_name(Some("neon-hub")).as_deref(),
        Some("opencode")
    );
    assert_eq!(normalize_agent_name(Some("neon")).as_deref(), Some("neon"));
    assert!(is_generic_agent_session_title(
        Some("neon-hub"),
        Some("Neon Hub Session")
    ));
    assert!(!is_generic_agent_session_title(
        Some("neon-hub"),
        Some("Fix the Neon Hub login")
    ));
}

#[test]
fn saved_models_follow_newer_versions_within_the_gateway() {
    let model = |value: &str, label: &str| json!({ "value": value, "label": label, "efforts": ["low", "high"] });
    let catalog = json!({ "agents": { "opencode": { "name": "OpenCode", "efforts": ["low", "high"], "models": [
        model("neon/glm-5-2", "GLM-5.2"), model("neon/glm-5-3", "GLM-5.3"),
        model("opencode-go/glm-5.4", "GLM-5.4")
    ] } } });
    let follow = |agent: &str| {
        let entry = crate::agent_model_catalog::catalog_agent_in(&catalog, agent).expect("lineup");
        crate::agent_model_follow::follow_in(agent, &entry, "neon/glm-5-2", None)
            .map(|newer| newer.model)
    };
    assert_eq!(follow("neon-hub").as_deref(), Some("neon/glm-5-3"));
    assert_eq!(follow("opencode").as_deref(), Some("opencode-go/glm-5.4"));
    let lineup = crate::agent_model_catalog::catalog_agent_in(&catalog, "neon-hub").unwrap();
    assert_eq!(lineup["name"], "Neon Hub");
    assert!(crate::agent_model_catalog::catalog_agent_in(&catalog, "neon").is_none());
}

#[test]
fn its_native_and_terminal_lookups_read_opencodes() {
    assert_eq!(
        crate::acp::canonical_native_family("neon-hub"),
        Some("opencode")
    );
    assert_eq!(crate::acp::canonical_native_family("neon"), None);
    assert!(crate::opencode_turn_activity::runs_opencode("neon-hub"));
    assert!(!crate::opencode_turn_activity::runs_opencode("neon"));
}

#[test]
fn a_neon_hub_chat_takes_no_other_providers_model() {
    let refusal = |agent: &str, model: &str| {
        crate::session_chat_codex_picker::other_agents_model_refusal(
            &json!({ "agentId": agent }),
            model,
        )
    };
    assert!(refusal("neon-hub", "openai/gpt-6-luna")
        .is_some_and(|text| text.contains("Switch this chat to OpenCode")));
    assert_eq!(refusal("neon-hub", "neon/glm-5-3"), None);
    assert_eq!(refusal("neon-hub", ""), None);
    assert_eq!(refusal("opencode", "openai/gpt-6-luna"), None);
}

#[test]
fn a_custom_agent_with_the_neon_logo_counts_as_opencode_in_the_picker() {
    let icons =
        |agents: Value| crate::agents::enabled_agent_icons(&json!({ "customAgents": agents }));
    let row = |id: &str, command: &str| json!({ "agentId": id, "command": command, "icon": "neon", "name": "x", "hidden": false });
    // A wrapper command, so the answer does not depend on the CLIs installed here.
    let custom = icons(json!([row("custom-gateway-1", "my-opencode")]));
    assert!(!custom.contains(&"neon".to_string()), "{custom:?}");
    assert!(custom.contains(&"opencode".to_string()), "{custom:?}");
    let neon_hub = icons(json!([row("neon-hub", "neon-opencode")]));
    assert!(neon_hub.contains(&"neon".to_string()), "{neon_hub:?}");
}

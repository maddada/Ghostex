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

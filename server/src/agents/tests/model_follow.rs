//! A saved model pick starts on the newest version of its family; a model named for one start
//! runs as named (agent_model_follow.rs).

use serde_json::{json, Map, Value};

use super::*;
use crate::domain::DomainRepository;

fn claude_launch(extra: Value) -> (String, Map<String, Value>) {
    let (_temp, db) = open_test_database();
    let repository = DomainRepository::new(&db, "S7k");
    let project = repository
        .create_project(
            json!({
                "customAgents": [{ "agentId": "claude", "command": "claude", "icon": "claude" }],
                "name": "Model follow",
                "path": std::env::temp_dir()
            })
            .as_object()
            .expect("project params"),
        )
        .expect("project created");
    let mut params = json!({
        "agentId": "claude",
        "projectId": project["projectId"],
        "title": "Claude Agent"
    });
    for (key, value) in extra.as_object().expect("extra params") {
        params[key] = value.clone();
    }
    let create = create_agent_session_params_for_project(
        &db,
        &project,
        params.as_object().expect("create params"),
    )
    .expect("create params");
    let runtime = create["runtimeSettings"]
        .as_object()
        .cloned()
        .expect("runtime settings");
    let command = runtime["agentCommand"]
        .as_str()
        .expect("agent command")
        .to_string();
    (command, runtime)
}

#[test]
fn a_saved_pick_starts_on_the_newest_version_of_its_family() {
    let (command, runtime) = claude_launch(json!({
        "agentModel": "claude-opus-5-5[1m]",
        "agentEffort": "high",
        crate::agent_model_follow::SAVED_PICK_PARAM: true,
    }));
    assert_eq!(command, "claude --model 'opus[1m]' --effort high");
    assert_eq!(
        runtime["agentModelPin"][crate::agent_model_follow::FOLLOWED_FROM_KEY],
        json!({ "model": "claude-opus-5-5[1m]", "effort": "high" })
    );
}

#[test]
fn a_model_named_for_one_start_runs_exactly_as_named() {
    let (command, runtime) = claude_launch(json!({
        "agentModel": "claude-opus-5-5",
        "agentEffort": "high",
    }));
    assert_eq!(command, "claude --model claude-opus-5-5 --effort high");
    assert!(runtime["agentModelPin"]
        .get(crate::agent_model_follow::FOLLOWED_FROM_KEY)
        .is_none());
}

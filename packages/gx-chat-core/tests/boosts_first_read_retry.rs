//! A chat on a connected computer whose first Boosts read failed (its link was not up yet, a
//! timeout, a restart): typing `*` asks again and the picker fills in, instead of the chat
//! counting that computer as one without Boosts until it is closed. Only a gxserver that does not
//! know `/api/boosts` ends the reads (CDXC:Boosts 2026-12-15 in `extras/boosts.rs`).

use ghostex_gx_chat_core::extras::boosts::{picker_choices, read_if_due};
use ghostex_gx_chat_core::{
    ActionKind, ChatContext, ChatCore, ChatRpcMethod, Effect, Event, RpcOutcome, UserAction,
};
use serde_json::json;

const NOW_MS: f64 = 1_793_622_600_000.0;

fn core() -> ChatCore {
    let mut core = ChatCore::new();
    core.state_mut().core.controller_started = true;
    core.state_mut().session.agent = Some("claude".into());
    core
}

/// The chat's first Boosts read, answered with `outcome`.
fn first_read(core: &mut ChatCore, outcome: RpcOutcome) {
    let mut next_id = 900;
    let effect = read_if_due(core.state_mut(), || {
        next_id += 1;
        next_id
    })
    .expect("the chat reads its Boosts once it has started");
    let Effect::SendRpc { request_id, .. } = effect else {
        panic!("a Boosts read: {effect:?}");
    };
    core.handle(
        Event::RpcSettled {
            request_id,
            outcome: Box::new(outcome),
        },
        ChatContext::at(NOW_MS),
    );
}

/// Types `text` into the chat box with the caret at its end; the Boosts reads that go out.
fn type_text(core: &mut ChatCore, text: &str) -> Vec<u64> {
    let mut action = UserAction::new(ActionKind::ComposerSelection);
    action.params.insert("text".into(), json!(text));
    action
        .params
        .insert("caret".into(), json!(text.encode_utf16().count()));
    core.handle(Event::Action(Box::new(action)), ChatContext::at(NOW_MS))
        .into_iter()
        .filter_map(|effect| match effect {
            Effect::SendRpc {
                request_id, method, ..
            } if method == ChatRpcMethod::Boosts => Some(request_id),
            _ => None,
        })
        .collect()
}

fn listing() -> RpcOutcome {
    RpcOutcome::Ok {
        result: json!({"boosts": [], "custom": [], "on": true, "hintSeen": true}),
    }
}

#[test]
fn star_asks_again_after_the_first_read_could_not_reach_the_computer() {
    let mut core = core();
    first_read(
        &mut core,
        RpcOutcome::Err {
            code: None,
            message: "Remote gxserver tunnel is not reachable.".into(),
            endpoint: Some("/api/boosts".into()),
        },
    );
    assert!(picker_choices(&core.state().extras.boosts).is_empty());

    let reads = type_text(&mut core, "*");
    assert_eq!(reads.len(), 1, "typing * reads the Boosts again");
    core.handle(
        Event::RpcSettled {
            request_id: reads[0],
            outcome: Box::new(listing()),
        },
        ChatContext::at(NOW_MS),
    );
    let choices = picker_choices(&core.state().extras.boosts);
    assert!(
        choices.iter().any(|(id, _, _)| id == "live-page"),
        "the * picker offers Live page: {choices:?}"
    );
}

#[test]
fn a_gxserver_without_boosts_is_not_asked_again() {
    let mut core = core();
    first_read(
        &mut core,
        RpcOutcome::Err {
            code: Some("notFound".into()),
            message: "No gxserver endpoint for POST /api/boosts.".into(),
            endpoint: Some("/api/boosts".into()),
        },
    );
    assert!(type_text(&mut core, "*").is_empty());
    assert!(picker_choices(&core.state().extras.boosts).is_empty());
}

//! A typed or picked `/model` in a Claude chat: the model Claude confirms is the pill at once,
//! whatever version an alias turned out to mean (14.0.0 smoke on winvm: `/model sonnet` read
//! Sonnet 5.6 for about 6 s after Claude had confirmed Sonnet 5.5), and a typed one shows nothing
//! before Claude answers (Mac16, W816: `/model claude-fable-5-2` read Fable 5.2 before Claude
//! answered, fell back to Haiku when the answer was slow and stayed up after a refusal).

use ghostex_gx_chat_core::menus::{
    catalog::{parse_agent_model_catalog, AgentModelCatalog},
    option_catalog::{session_option_catalog, SessionOptionCatalog},
    option_store::OptionStore,
    option_values::{DetectedOptions, OptionSource, OptionState},
    time::iso_from_millis,
};
use serde_json::json;

/// When the user sends the switch.
const SENT: i64 = 1_797_900_000_000;
/// When Claude confirmed it on winvm.
const CONFIRMED: i64 = SENT + 4_530;

/// Claude Code's lineup as gxserver publishes it: `current` is Claude Code 2.1.354 and later,
/// whose aliases run 5.6; otherwise an older one, whose aliases run 5.5 and 5.6 is typed by id.
fn catalog(current: bool) -> SessionOptionCatalog {
    let levels = ["low", "medium", "high", "max"];
    let model =
        |value: &str, label: &str| json!({"value": value, "label": label, "efforts": levels});
    let models = if current {
        vec![
            model("opus[1m]", "Opus 5.6"),
            model("sonnet", "Sonnet 5.6"),
            model("haiku", "Haiku 5.5"),
            model("claude-opus-5-5", "Opus 5.5"),
            model("claude-sonnet-5-5", "Sonnet 5.5"),
        ]
    } else {
        vec![
            model("opus[1m]", "Opus 5.5"),
            model("sonnet", "Sonnet 5.5"),
            model("haiku", "Haiku 5.5"),
            model("claude-opus-5-6", "Opus 5.6"),
            model("claude-sonnet-5-6", "Sonnet 5.6"),
        ]
    };
    let catalog: AgentModelCatalog = parse_agent_model_catalog(&json!({
        "schemaVersion": 1, "updatedAt": "2026-12-22", "effortLabels": {},
        "agents": {"claude": {"name": "Claude Code", "efforts": levels, "models": models}}
    }))
    .unwrap();
    session_option_catalog(&catalog, Some("claude")).unwrap()
}

/// What gxserver reads from a Native Claude host at `at`: the driver's model, as the terminal
/// evidence a Native chat publishes.
fn detected(model: &str, label: &str, at: i64) -> DetectedOptions {
    DetectedOptions::from_value(&json!({
        "model": {"value": model, "label": label, "source": "terminal"},
        "detectedAt": iso_from_millis(at),
    }))
    .unwrap()
}

/// A chat that Claude reports running `model` since before the switch.
fn chat_on(catalog: &SessionOptionCatalog, model: &str, label: &str) -> OptionStore {
    let mut store = OptionStore::seeded(Some(catalog), None, &OptionState::new(), SENT - 60_000);
    store.apply_detected(Some(catalog), Some(&detected(model, label, SENT - 30_000)));
    assert_eq!(pill(&store, catalog), model);
    store
}

fn pill(store: &OptionStore, catalog: &SessionOptionCatalog) -> String {
    store.state()[&catalog.model.id].value.clone()
}

fn pill_label(store: &OptionStore, catalog: &SessionOptionCatalog) -> Option<String> {
    store.state()[&catalog.model.id].label.clone()
}

/// Types `/model <alias>`, lets gxserver read the old model first, then Claude's confirmation.
fn type_alias_then_confirm(
    catalog: &SessionOptionCatalog,
    from: (&str, &str),
    alias: &str,
    confirmed: (&str, &str, &str),
) {
    let mut store = chat_on(catalog, from.0, from.1);
    store.reconcile_typed_command(Some(catalog), &format!("/model {alias}"), SENT);
    assert_eq!(
        pill_label(&store, catalog).as_deref(),
        Some(from.1),
        "`/model {alias}` shows no guessed version before Claude answers"
    );
    store.apply_detected(Some(catalog), Some(&detected(from.0, from.1, SENT + 150)));
    assert_eq!(pill_label(&store, catalog).as_deref(), Some(from.1));
    store.apply_detected(
        Some(catalog),
        Some(&detected(confirmed.0, confirmed.1, CONFIRMED)),
    );
    assert_eq!(
        pill_label(&store, catalog).as_deref(),
        Some(confirmed.2),
        "`/model {alias}`: Claude's answer is the pill at once"
    );
    assert_eq!(
        store.state()[&catalog.model.id].source,
        OptionSource::Detected
    );
    assert_eq!(
        store.next_wake_ms(),
        None,
        "nothing left waiting on the grace window"
    );
}

#[test]
fn a_typed_alias_takes_the_version_an_older_claude_code_confirms() {
    let older = catalog(false);
    let current = catalog(true);
    // winvm: the catalog called `sonnet` Sonnet 5.6, its Claude Code ran Sonnet 5.5.
    type_alias_then_confirm(
        &current,
        ("claude-opus-5-5", "Opus 5.5"),
        "sonnet",
        ("claude-sonnet-5-5", "Sonnet 5.5", "Sonnet 5.5"),
    );
    type_alias_then_confirm(
        &older,
        ("claude-sonnet-5-6", "Sonnet 5.6"),
        "opus",
        ("claude-opus-5-5", "Opus 5.5", "Opus 5.5"),
    );
    type_alias_then_confirm(
        &older,
        ("claude-opus-5-6", "Opus 5.6"),
        "haiku",
        ("claude-haiku-5-5", "Haiku 5.5", "Haiku 5.5"),
    );
}

#[test]
fn a_typed_alias_takes_the_version_a_current_claude_code_confirms() {
    let current = catalog(true);
    type_alias_then_confirm(
        &current,
        ("claude-opus-5-5", "Opus 5.5"),
        "sonnet",
        ("claude-sonnet-5-6", "Sonnet 5.6", "Sonnet 5.6"),
    );
    type_alias_then_confirm(
        &current,
        ("claude-sonnet-5-5", "Sonnet 5.5"),
        "opus",
        ("claude-opus-5-6[1m]", "Opus 5.6 (1M context)", "Opus 5.6"),
    );
    type_alias_then_confirm(
        &current,
        ("claude-opus-5-5", "Opus 5.5"),
        "haiku",
        ("claude-haiku-5-5", "Haiku 5.5", "Haiku 5.5"),
    );
}

#[test]
fn a_typed_full_id_shows_nothing_until_claude_confirms_it() {
    for (current, id, label) in [
        (true, "claude-sonnet-5-5", "Sonnet 5.5"),
        (true, "claude-opus-5-5", "Opus 5.5"),
        (false, "claude-sonnet-5-6", "Sonnet 5.6"),
        (false, "claude-opus-5-6", "Opus 5.6"),
    ] {
        let catalog = catalog(current);
        let mut store = chat_on(&catalog, "haiku", "Haiku 5.5");
        store.reconcile_typed_command(Some(&catalog), &format!("/model {id}"), SENT);
        assert_eq!(
            pill(&store, &catalog),
            "haiku",
            "{id}: no label before Claude answers"
        );
        assert_eq!(
            store.next_wake_ms(),
            None,
            "{id}: nothing to fall back from"
        );
        store.apply_detected(
            Some(&catalog),
            Some(&detected("haiku", "Haiku 5.5", SENT + 150)),
        );
        assert_eq!(pill(&store, &catalog), "haiku");
        // Claude keeps the 1M context the chat had: the answer carries `[1m]`.
        let answered = format!("{id}[1m]");
        store.apply_detected(
            Some(&catalog),
            Some(&detected(
                &answered,
                &format!("{label} (1M context)"),
                CONFIRMED,
            )),
        );
        assert_eq!(
            pill_label(&store, &catalog).as_deref(),
            Some(label),
            "{id}: confirmed"
        );
        assert_eq!(
            store.state()[&catalog.model.id].source,
            OptionSource::Detected
        );
    }
}

#[test]
fn a_slow_confirmation_of_a_typed_id_never_flips_the_pill_back() {
    // Claude Code checks a full id with the API before it answers; on Mac16 that took longer
    // than the grace window.
    let current = catalog(true);
    let mut store = chat_on(&current, "haiku", "Haiku 5.5");
    store.reconcile_typed_command(Some(&current), "/model claude-sonnet-5-5", SENT);
    for at in [SENT + 5_000, SENT + 10_500, SENT + 14_000] {
        store.expire(at);
        assert_eq!(pill_label(&store, &current).as_deref(), Some("Haiku 5.5"));
        assert!(!store.take_unconfirmed(), "no grace window ran out");
    }
    store.apply_detected(
        Some(&current),
        Some(&detected("claude-sonnet-5-5", "Sonnet 5.5", SENT + 15_000)),
    );
    assert_eq!(pill_label(&store, &current).as_deref(), Some("Sonnet 5.5"));
}

#[test]
fn a_typed_id_claude_refuses_leaves_the_pill_on_the_running_model() {
    // Mac16: "Model 'claude-fable-5-2' not found". Claude keeps its model and nothing changes.
    let current = catalog(true);
    let mut store = chat_on(&current, "haiku", "Haiku 5.5");
    store.reconcile_typed_command(Some(&current), "/model claude-opus-5-5", SENT);
    store.apply_detected(
        Some(&current),
        Some(&detected("haiku", "Haiku 5.5", SENT + 1_200)),
    );
    store.expire(SENT + 11_000);
    assert_eq!(pill_label(&store, &current).as_deref(), Some("Haiku 5.5"));
    assert_eq!(
        store.state()[&current.model.id].source,
        OptionSource::Detected
    );
    assert_eq!(store.next_wake_ms(), None);
}

#[test]
fn a_typed_effort_still_shows_at_once() {
    let current = catalog(true);
    let mut store = chat_on(&current, "claude-opus-5-5", "Opus 5.5");
    store.reconcile_typed_command(Some(&current), "/effort high", SENT);
    assert_eq!(store.state()["effort"].value, "high");
    assert_eq!(store.state()["effort"].source, OptionSource::Dispatched);
}

#[test]
fn a_failed_pick_never_brings_back_an_earlier_unconfirmed_one() {
    let current = catalog(true);
    let mut store = chat_on(&current, "haiku", "Haiku 5.5");
    let first = store.begin_dispatch([("model".to_string(), "claude-opus-5-5".to_string())], SENT);
    store.complete(first, SENT + 50);
    let second = store.begin_dispatch(
        [("model".to_string(), "claude-sonnet-5-5".to_string())],
        SENT + 300,
    );
    assert_eq!(pill(&store, &current), "claude-sonnet-5-5");
    store.rollback(second);
    assert_eq!(
        pill_label(&store, &current).as_deref(),
        Some("Haiku 5.5"),
        "back to what Claude reported, not the first pick's guess"
    );

    // With nothing read from Claude yet: back to what showed before either pick.
    let mut store = OptionStore::seeded(Some(&current), None, &OptionState::new(), SENT - 60_000);
    let before = store.state().get(&current.model.id).cloned();
    let first = store.begin_dispatch([("model".to_string(), "claude-opus-5-5".to_string())], SENT);
    store.complete(first, SENT + 50);
    let second = store.begin_dispatch(
        [("model".to_string(), "claude-sonnet-5-5".to_string())],
        SENT + 300,
    );
    store.rollback(second);
    assert_eq!(store.state().get(&current.model.id).cloned(), before);
    store.apply_detected(
        Some(&current),
        Some(&detected("claude-opus-5-5", "Opus 5.5", SENT + 2_000)),
    );
    assert_eq!(pill_label(&store, &current).as_deref(), Some("Opus 5.5"));
}

#[test]
fn a_picked_alias_row_takes_the_confirmed_version_without_flashing_the_old_one() {
    // The picker's Sonnet row (`sonnet`, labelled Sonnet 5.6) on a chat already on Sonnet 5.5.
    let current = catalog(true);
    let mut store = chat_on(&current, "claude-sonnet-5-5", "Sonnet 5.5");
    store.record_dispatched(&current.model.id, "sonnet", SENT);
    assert_eq!(pill(&store, &current), "sonnet");
    store.apply_detected(
        Some(&current),
        Some(&detected("claude-sonnet-5-5", "Sonnet 5.5", SENT + 150)),
    );
    assert_eq!(
        pill(&store, &current),
        "sonnet",
        "the model from before the switch is not Claude's answer"
    );
    store.apply_detected(
        Some(&current),
        Some(&detected("claude-sonnet-5-6", "Sonnet 5.6", CONFIRMED)),
    );
    assert_eq!(pill_label(&store, &current).as_deref(), Some("Sonnet 5.6"));
    assert_eq!(
        store.state()[&current.model.id].source,
        OptionSource::Detected
    );
    assert_eq!(store.next_wake_ms(), None);

    // The same row when the chat's Claude Code is older than the catalog: it answers Sonnet 5.5.
    let mut store = chat_on(&current, "claude-opus-5-5", "Opus 5.5");
    store.record_dispatched(&current.model.id, "sonnet", SENT);
    store.apply_detected(
        Some(&current),
        Some(&detected("claude-opus-5-5", "Opus 5.5", SENT + 150)),
    );
    assert_eq!(pill(&store, &current), "sonnet");
    store.apply_detected(
        Some(&current),
        Some(&detected("claude-sonnet-5-5", "Sonnet 5.5", CONFIRMED)),
    );
    assert_eq!(pill(&store, &current), "claude-sonnet-5-5");
    assert_eq!(pill_label(&store, &current).as_deref(), Some("Sonnet 5.5"));
    assert_eq!(store.next_wake_ms(), None);
}

#[test]
fn another_family_from_before_the_switch_still_waits_out_the_grace_window() {
    let current = catalog(true);
    let mut store = chat_on(&current, "claude-opus-5-5", "Opus 5.5");
    store.record_dispatched(&current.model.id, "sonnet", SENT);
    store.apply_detected(
        Some(&current),
        Some(&detected("claude-opus-5-5", "Opus 5.5", SENT + 2_000)),
    );
    assert_eq!(pill(&store, &current), "sonnet");
    assert!(store.next_wake_ms().is_some());
}

#[test]
fn launch_flags_never_confirm_a_picked_alias_row() {
    let current = catalog(true);
    let mut store = chat_on(&current, "claude-opus-5-5", "Opus 5.5");
    store.record_dispatched(&current.model.id, "sonnet", SENT);
    let launch = DetectedOptions::from_value(&json!({
        "model": {"value": "claude-sonnet-5-5", "label": "Sonnet 5.5", "source": "launch"},
        "detectedAt": iso_from_millis(SENT + 1_000),
    }))
    .unwrap();
    store.apply_detected(Some(&current), Some(&launch));
    assert_eq!(
        pill(&store, &current),
        "sonnet",
        "the agent has not answered yet"
    );
    assert!(store.next_wake_ms().is_some());
}

#[test]
fn a_typed_alias_retires_a_model_request_still_waiting_for_claude() {
    let older = catalog(false);
    let mut store = chat_on(&older, "haiku", "Haiku 5.5");
    // The picker's Opus 5.6 row, then a typed alias before Claude answered the pick.
    store.record_dispatched(&older.model.id, "claude-opus-5-6", SENT);
    assert_eq!(pill(&store, &older), "claude-opus-5-6");
    store.reconcile_typed_command(Some(&older), "/model sonnet", SENT + 500);
    assert_eq!(
        pill_label(&store, &older).as_deref(),
        Some("Haiku 5.5"),
        "back to what Claude last reported, with no guess for the alias"
    );
    assert_eq!(store.next_wake_ms(), None);
    store.apply_detected(
        Some(&older),
        Some(&detected("claude-sonnet-5-5", "Sonnet 5.5", CONFIRMED)),
    );
    assert_eq!(pill_label(&store, &older).as_deref(), Some("Sonnet 5.5"));
}

#[test]
fn a_typed_alias_without_the_rows_variant_retires_a_waiting_request_too() {
    // The catalog's Opus row is `opus[1m]`; the user types the bare alias.
    let older = catalog(false);
    let mut store = chat_on(&older, "haiku", "Haiku 5.5");
    store.record_dispatched(&older.model.id, "claude-opus-5-6", SENT);
    store.reconcile_typed_command(Some(&older), "/model opus", SENT + 500);
    assert_eq!(pill_label(&store, &older).as_deref(), Some("Haiku 5.5"));
    assert_eq!(store.next_wake_ms(), None);
    store.apply_detected(
        Some(&older),
        Some(&detected("claude-opus-5-5", "Opus 5.5", CONFIRMED)),
    );
    assert_eq!(pill_label(&store, &older).as_deref(), Some("Opus 5.5"));
}

#[test]
fn a_typed_alias_never_brings_back_an_earlier_unconfirmed_guess() {
    // Nothing read from Claude yet: two picks, then a typed alias, before any answer.
    let older = catalog(false);
    let mut store = OptionStore::seeded(Some(&older), None, &OptionState::new(), SENT - 60_000);
    store.record_dispatched(&older.model.id, "claude-opus-5-6", SENT);
    store.record_dispatched(&older.model.id, "claude-sonnet-5-6", SENT + 200);
    store.reconcile_typed_command(Some(&older), "/model haiku", SENT + 400);
    assert_ne!(
        store.state().get(&older.model.id).map(|entry| entry.source),
        Some(OptionSource::Dispatched),
        "neither earlier guess comes back"
    );
    store.apply_detected(
        Some(&older),
        Some(&detected("claude-haiku-5-5", "Haiku 5.5", CONFIRMED)),
    );
    assert_eq!(pill_label(&store, &older).as_deref(), Some("Haiku 5.5"));
}

#[test]
fn the_model_from_before_the_switch_minus_its_variant_is_no_answer() {
    let current = catalog(true);
    let mut store = chat_on(&current, "claude-sonnet-5-4[1m]", "Sonnet 5.4 (1M context)");
    store.record_dispatched(&current.model.id, "sonnet", SENT);
    store.apply_detected(
        Some(&current),
        Some(&detected("claude-sonnet-5-4", "Sonnet 5.4", SENT + 150)),
    );
    assert_eq!(
        pill(&store, &current),
        "sonnet",
        "a stale read is not Claude's answer"
    );
    assert!(store.next_wake_ms().is_some());
}

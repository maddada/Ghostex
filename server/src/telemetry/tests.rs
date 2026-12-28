//! Unit tests for the extension whitelist, the `surface.opened` and heartbeat shapes, and the
//! opt-out. Nothing here touches the process-global telemetry handle or the network: the opt-out
//! test builds a private `Telemetry` whose queue is inspected and never flushed.

use std::time::{Duration, SystemTime};

use serde_json::{json, Value};

use super::{
    capture::surface_opened_properties,
    client_events::surface_opened_details,
    extensions::{self, EnabledExtensions, ExtensionRef},
    heartbeat::{heartbeat_properties, HeartbeatSnapshot},
    taxonomy::{self, PropertyValue, EVENT_HEARTBEAT, EVENT_SURFACE_OPENED},
};

/// An id published by the official Store for these tests. The Store set is add-only and shared
/// by every test in this binary, so each test uses ids no other test treats as custom.
const OFFICIAL_ID: &str = "test-official-canvas";
const CUSTOM_ID: &str = "my-secret-tool";

fn remember_official() {
    extensions::remember_official_store_ids([OFFICIAL_ID]);
}

fn snapshot(enabled_extensions: EnabledExtensions) -> HeartbeatSnapshot {
    HeartbeatSnapshot {
        project_count: 3,
        session_count: Some(10),
        running_session_count: Some(2),
        agents_used: Some(vec!["claude", "codex"]),
        default_agent: "claude",
        preferred_interface: "chat",
        extension_count: 3,
        built_in_extensions_on: extensions::built_in_extensions_on(Some(&json!({
            "githubViewTabHidden": false,
        }))),
        enabled_extensions,
        remote_machine_count: 0,
        days_since_install: 4,
        coordinators: Vec::new(),
        achievements_earned: vec!["captain-on-deck"],
        getting_started_steps_done: 1,
    }
}

#[test]
fn built_in_ids_resolve_to_the_catalog() {
    assert_eq!(
        extensions::resolve_extension("github"),
        ExtensionRef::BuiltIn("github")
    );
    assert_eq!(
        extensions::resolve_extension("storybook"),
        ExtensionRef::BuiltIn("storybook")
    );
    // The desktop's Claude view id is aliased to its catalog entry.
    assert_eq!(
        extensions::resolve_extension("claude-web"),
        ExtensionRef::BuiltIn("claudeWeb")
    );
}

#[test]
fn official_store_id_is_kept_and_custom_id_is_not() {
    remember_official();
    assert_eq!(
        extensions::resolve_extension(OFFICIAL_ID),
        ExtensionRef::Store(OFFICIAL_ID.to_string())
    );
    assert_eq!(
        extensions::resolve_extension(CUSTOM_ID),
        ExtensionRef::Custom
    );
    assert_eq!(extensions::resolve_extension(""), ExtensionRef::Custom);
}

#[test]
fn store_catalog_cache_feeds_the_whitelist() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("catalog-cache.json"),
        json!({
            "schemaVersion": 1,
            "extensions": [
                { "name": "test-cached-btop" },
                { "name": "Bad Name With Spaces" },
            ],
        })
        .to_string(),
    )
    .unwrap();
    extensions::load_official_store_ids(dir.path());
    assert!(extensions::is_official_store_id("test-cached-btop"));
    assert!(!extensions::is_official_store_id("Bad Name With Spaces"));
}

#[test]
fn enabled_report_lists_official_ids_and_counts_the_rest() {
    remember_official();
    let report = extensions::enabled_extensions_report([
        (OFFICIAL_ID, true),
        (CUSTOM_ID, true),
        ("another-local-thing", true),
        ("test-disabled-custom", false),
    ]);
    assert_eq!(report.store, vec![OFFICIAL_ID.to_string()]);
    assert_eq!(report.custom_count, 2);
}

#[test]
fn surface_opened_for_an_official_extension_view() {
    remember_official();
    let (extension, client) = surface_opened_details(
        "extension",
        Some(&json!({ "surface": "extension", "extension": OFFICIAL_ID, "client": "desktop" })),
    )
    .unwrap();
    let properties = surface_opened_properties("extension", extension.as_ref(), client);
    let encoded = taxonomy::validate(EVENT_SURFACE_OPENED, &properties).unwrap();
    assert_eq!(
        Value::Object(encoded),
        json!({ "surface": "extension", "extension": OFFICIAL_ID, "client": "desktop" })
    );
}

#[test]
fn surface_opened_never_carries_a_custom_extension_id() {
    let (extension, client) =
        surface_opened_details("extension", Some(&json!({ "extension": CUSTOM_ID }))).unwrap();
    let properties = surface_opened_properties("extension", extension.as_ref(), client);
    let encoded = Value::Object(taxonomy::validate(EVENT_SURFACE_OPENED, &properties).unwrap());
    assert_eq!(
        encoded,
        json!({ "surface": "extension", "extension": "custom" })
    );
    assert!(!encoded.to_string().contains(CUSTOM_ID));

    // A caller that smuggles a custom id in as a Store id has the whole event dropped.
    let smuggled = surface_opened_properties(
        "extension",
        Some(&ExtensionRef::Store(CUSTOM_ID.to_string())),
        None,
    );
    assert!(taxonomy::validate(EVENT_SURFACE_OPENED, &smuggled).is_err());
}

#[test]
fn surface_opened_shapes_for_views_and_phone_screens() {
    for surface in [
        "changes",
        "terminal",
        "work",
        "claude",
        "automations",
        "quick_access",
    ] {
        let surface = taxonomy::match_enum(taxonomy::SURFACES, surface).unwrap();
        let (extension, client) = surface_opened_details(surface, None).unwrap();
        assert!(extension.is_none());
        let encoded = taxonomy::validate(
            EVENT_SURFACE_OPENED,
            &surface_opened_properties(surface, None, client),
        )
        .unwrap();
        assert_eq!(Value::Object(encoded), json!({ "surface": surface }));
    }

    let (_, client) =
        surface_opened_details("mobile_terminal", Some(&json!({ "client": "mobile" }))).unwrap();
    assert_eq!(client, Some("mobile"));
    // A phone screen must come from the phone, and a desktop view must not.
    assert!(surface_opened_details("mobile_terminal", None).is_none());
    assert!(surface_opened_details("changes", Some(&json!({ "client": "mobile" }))).is_none());
    assert!(surface_opened_details("changes", Some(&json!({ "client": "watch" }))).is_none());
    assert!(taxonomy::match_enum(taxonomy::SURFACES, "my-secret-view").is_none());
}

#[test]
fn heartbeat_carries_the_extension_snapshot() {
    remember_official();
    let report = extensions::enabled_extensions_report([(OFFICIAL_ID, true), (CUSTOM_ID, true)]);
    let encoded = taxonomy::validate(EVENT_HEARTBEAT, &heartbeat_properties(&snapshot(report)))
        .map(Value::Object)
        .unwrap();
    assert_eq!(encoded["store_extensions_enabled"], json!([OFFICIAL_ID]));
    assert_eq!(encoded["custom_extensions_enabled"], json!(1.0));
    let built_in = encoded["built_in_extensions_on"].as_array().unwrap();
    assert!(built_in.contains(&json!("github")));
    // Off by default and not switched on in the settings above.
    assert!(!built_in.contains(&json!("claudeWeb")));
    assert!(!encoded.to_string().contains(CUSTOM_ID));
}

#[test]
fn heartbeat_with_a_smuggled_store_id_is_dropped() {
    let mut snapshot = snapshot(EnabledExtensions::default());
    snapshot.enabled_extensions.store = vec![CUSTOM_ID.to_string()];
    assert!(taxonomy::validate(EVENT_HEARTBEAT, &heartbeat_properties(&snapshot)).is_err());

    // A Store id inside the built-in list is rejected too.
    let mixed = [(
        "built_in_extensions_on",
        PropertyValue::ExtensionList(vec![ExtensionRef::Custom]),
    )];
    assert!(taxonomy::validate(EVENT_HEARTBEAT, &mixed).is_err());
}

fn write_settings(paths: &crate::paths::GxserverPaths, settings: Value, modified: SystemTime) {
    std::fs::create_dir_all(&paths.app_config_dir).unwrap();
    let path = paths.app_config_dir.join(super::gate::SETTINGS_FILE_NAME);
    std::fs::write(&path, settings.to_string()).unwrap();
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(modified)
        .unwrap();
}

#[test]
fn opt_out_queues_nothing_and_opt_in_queues_the_event() {
    remember_official();
    let home = tempfile::tempdir().unwrap();
    let paths = crate::paths::get_gxserver_paths(Some(home.path().to_path_buf()));
    let telemetry = super::queue::telemetry_for_test(paths.clone());
    let properties = surface_opened_properties(
        "extension",
        Some(&ExtensionRef::Store(OFFICIAL_ID.to_string())),
        Some("desktop"),
    );

    // Distinct mtimes, because the gate's settings cache is keyed by mtime.
    let base = SystemTime::now() - Duration::from_secs(600);
    write_settings(&paths, json!({ "analyticsEnabled": false }), base);
    telemetry.enqueue(EVENT_SURFACE_OPENED, &properties);
    assert!(telemetry.queued_for_test().is_empty());

    write_settings(
        &paths,
        json!({ "analyticsEnabled": true }),
        base + Duration::from_secs(60),
    );
    telemetry.enqueue(EVENT_SURFACE_OPENED, &properties);
    let queued = telemetry.queued_for_test();
    assert_eq!(queued.len(), 1);
    assert_eq!(queued[0].0, EVENT_SURFACE_OPENED);
    assert_eq!(queued[0].1["extension"], json!(OFFICIAL_ID));

    // Opting out again drops what was queued, so it is never sent.
    write_settings(
        &paths,
        json!({ "analyticsEnabled": false }),
        base + Duration::from_secs(120),
    );
    telemetry.enqueue(EVENT_SURFACE_OPENED, &properties);
    assert!(telemetry.queued_for_test().is_empty());
}

// CDXC:Telemetry 2026-11-20: the privacy review of 591004b37 (Boosts, extensions, the daily
// settings snapshot, account plans). Each case is something a user typed, or a value outside the
// closed tables, that must never reach PostHog.

use super::settings_snapshot::{self as snapshot, AccountsReport, BoostsReport, SnapshotFacts};
use super::taxonomy::{EVENT_BOOSTS_USED, EVENT_BOOST_USED, EVENT_SETTINGS_SNAPSHOT};

#[test]
fn snapshot_rejects_typed_values_unknown_labels_keys_and_plans() {
    // A value typed into a select setting, not one of its choices.
    let typed = [("sidebar_view", PropertyValue::Enum("alice's sidebar"))];
    assert!(taxonomy::validate(EVENT_SETTINGS_SNAPSHOT, &typed).is_err());
    // A number where a range label belongs.
    let raw = [("glass_blur", PropertyValue::Enum("37"))];
    assert!(taxonomy::validate(EVENT_SETTINGS_SNAPSHOT, &raw).is_err());
    let raw_count = [("claude_accounts", PropertyValue::Number(137.0))];
    assert!(taxonomy::validate(EVENT_SETTINGS_SNAPSHOT, &raw_count).is_err());
    // A key the snapshot does not list.
    let unknown = [("home_folder", PropertyValue::Bool(true))];
    assert!(taxonomy::validate(EVENT_SETTINGS_SNAPSHOT, &unknown).is_err());
    // A plan outside the table.
    let plan = [("claude_top_plan", PropertyValue::Enum("ultra"))];
    assert!(taxonomy::validate(EVENT_SETTINGS_SNAPSHOT, &plan).is_err());
    assert_eq!(
        snapshot::claude_plan(&json!({"organizationType": "acme_internal"})),
        Some("other")
    );
    assert_eq!(
        snapshot::codex_plan(&json!("acme-enterprise-x")),
        Some("other")
    );
    // The person record takes only its own few keys.
    let person = [(
        taxonomy::PERSON_SET_KEY,
        PropertyValue::PersonSet(vec![("dark_theme_preset", PropertyValue::Enum("black"))]),
    )];
    assert!(taxonomy::validate(EVENT_SETTINGS_SNAPSHOT, &person).is_err());
    // A choice Settings lists passes.
    let listed = [("sidebar_view", PropertyValue::Enum("unified"))];
    assert!(taxonomy::validate(EVENT_SETTINGS_SNAPSHOT, &listed).is_ok());
}

#[test]
fn boosts_used_names_only_ghostex_boosts() {
    for id in ["custom", "custom-1", "my-secret-boost"] {
        let list_properties = [("boosts", PropertyValue::EnumList(vec![id]))];
        assert!(
            taxonomy::validate(EVENT_BOOSTS_USED, &list_properties).is_err(),
            "{id} must not be sendable on boosts.used"
        );
        let single_properties = [
            ("boost", PropertyValue::Enum(id)),
            ("category", PropertyValue::Enum("work")),
        ];
        assert!(
            taxonomy::validate(EVENT_BOOST_USED, &single_properties).is_err(),
            "{id} must not be sendable on boost.used"
        );
    }
    // Custom category and custom_boost_count are rejected on usage events: custom Boosts are
    // never tracked at all.
    let custom_category = [
        ("boost", PropertyValue::Enum("live-page")),
        ("category", PropertyValue::Enum("custom")),
    ];
    assert!(taxonomy::validate(EVENT_BOOST_USED, &custom_category).is_err());
    let custom_count_bucket = [(
        "custom_boost_count",
        PropertyValue::Enum(taxonomy::count_bucket(1)),
    )];
    assert!(taxonomy::validate(EVENT_BOOSTS_USED, &custom_count_bucket).is_err());
    let raw_count = [("custom_boost_count", PropertyValue::Number(1.0))];
    assert!(taxonomy::validate(EVENT_BOOSTS_USED, &raw_count).is_err());

    // Every built-in Ghostex Boost passes boost.used validation with its mapped category.
    for boost in ghostex_gx_chat_core::extras::boosts::BOOSTS {
        let category = super::capture::boost_category(boost.id)
            .expect("every built-in Boost maps to a known telemetry category");
        let single = [
            ("agent", PropertyValue::Enum("claude")),
            ("source", PropertyValue::Enum("chat")),
            ("boost", PropertyValue::Enum(boost.id)),
            ("category", PropertyValue::Enum(category)),
        ];
        assert!(
            taxonomy::validate(EVENT_BOOST_USED, &single).is_ok(),
            "built-in boost {} must validate",
            boost.id
        );
    }
    let ghostex = [(
        "boosts",
        PropertyValue::EnumList(vec!["live-page", "chart", "image-gen", "video-gen"]),
    )];
    assert!(taxonomy::validate(EVENT_BOOSTS_USED, &ghostex).is_ok());
}

#[test]
fn custom_boosts_emit_no_usage_events_and_only_builtin_boosts_track() {
    let home = tempfile::tempdir().unwrap();
    let paths = crate::paths::get_gxserver_paths(Some(home.path().to_path_buf()));
    std::fs::create_dir_all(&paths.app_state_dir).unwrap();
    std::fs::write(
        paths.app_state_dir.join("boosts.json"),
        serde_json::to_string(&json!({
            "on": true,
            "custom": [{
                "id": "custom-secret123",
                "label": "My Private Workflow",
                "icon": "sparkles",
                "prompt": "Run my internal secret checklist"
            }]
        }))
        .unwrap(),
    )
    .unwrap();

    let telemetry = super::queue::telemetry_for_test(paths.clone());
    let now = SystemTime::now() - Duration::from_secs(60);
    write_settings(&paths, json!({ "analyticsEnabled": true }), now);
    let session = json!({ "agentId": "claude" });

    // 1. A message with ONLY a user-created Boost expands normally for the agent, but queues
    //    strictly 0 PostHog events (not even an anonymous or hashed one).
    let custom_only = "[My Private Workflow](boost:custom-secret123) please review this";
    let (built_in, expanded) = crate::boosts::expand_and_built_in(&paths, custom_only, custom_only);
    assert!(expanded.contains("Run my internal secret checklist"));
    assert!(built_in.is_empty());
    let events = super::capture::boost_usage_events(&session, "chat", &built_in);
    assert!(events.is_empty());
    for (event, properties) in events {
        telemetry.enqueue(event, &properties);
    }
    assert!(telemetry.queued_for_test().is_empty());

    // 2. Even if a caller passes a custom ID directly to boost_usage_events, nothing is emitted.
    assert!(
        super::capture::boost_usage_events(&session, "chat", &["custom", "custom-secret123"])
            .is_empty()
    );

    // 3. A message with BOTH a built-in Boost and a user-created Boost emits ONLY the built-in
    //    Boost events and never mentions or counts the custom Boost.
    let mixed = "[Image Gen](boost:image-gen) [My Private Workflow](boost:custom-secret123) go";
    let (built_in, expanded) = crate::boosts::expand_and_built_in(&paths, mixed, mixed);
    assert!(expanded.contains("Run my internal secret checklist"));
    assert_eq!(built_in, vec!["image-gen"]);
    for (event, properties) in super::capture::boost_usage_events(&session, "chat", &built_in) {
        telemetry.enqueue(event, &properties);
    }
    let queued = telemetry.queued_for_test();
    assert_eq!(queued.len(), 2);
    assert_eq!(queued[0].0, EVENT_BOOST_USED);
    assert_eq!(queued[0].1["boost"], json!("image-gen"));
    assert_eq!(queued[0].1["category"], json!("work"));
    assert_eq!(queued[1].0, EVENT_BOOSTS_USED);
    assert_eq!(queued[1].1["boosts"], json!(["image-gen"]));
    let serialized = serde_json::to_string(&queued).unwrap();
    for forbidden in [
        "custom-secret123",
        "My Private Workflow",
        "custom_boost_count",
        "\"custom\"",
    ] {
        assert!(
            !serialized.contains(forbidden),
            "custom boost data {forbidden} must never appear in usage events: {serialized}"
        );
    }
}

#[test]
fn snapshot_of_personal_settings_carries_none_of_them() {
    remember_official();
    let settings = json!({
        "windowGlassImageDark": "/Users/alice/Pictures/alice-at-home.png",
        "windowGlassVideoLight": "/Users/alice/Movies/holiday.mp4",
        "themeRoles": { "accent": "#a1b2c3" },
        "terminalGhosttyTheme": "Alice Private Palette",
        "sidebarView": "typed by alice",
        "windowGlass": "frosted",
        "sidebarDefaultWidthPx": 287,
    });
    let facts = SnapshotFacts {
        linux: None,
        remote_machine_count: 1,
        workspace_count: Some(137),
        boosts: BoostsReport {
            on: true,
            custom: 2,
            edited: 0,
        },
        accounts: Some(AccountsReport {
            counts: [("claude", 137)].into_iter().collect(),
            claude_plans: vec!["max_20x"],
            codex_plans: vec![],
        }),
        store_extensions: vec![
            (OFFICIAL_ID.to_string(), "1.4.2".to_string()),
            // A version the check refuses: this entry goes, the snapshot stays.
            (OFFICIAL_ID.to_string(), "1.4.2+build5".to_string()),
            (CUSTOM_ID.to_string(), "0.1.0".to_string()),
        ],
        custom_extensions_installed: 1,
        app_update_auto_install: false,
        app_update: Some(crate::app_update::KnownAppUpdate {
            available: true,
            major_behind: true,
        }),
    };
    let properties = snapshot::snapshot_properties(Some(&settings), &facts);
    let encoded =
        taxonomy::validate(EVENT_SETTINGS_SNAPSHOT, &properties).expect("the snapshot validates");
    let text = Value::Object(encoded.clone()).to_string();
    for personal in [
        "alice",
        "/Users",
        "#a1b2c3",
        "Private Palette",
        "holiday",
        "my-secret-tool",
        "137",
        "build5",
    ] {
        assert!(!text.contains(personal), "{personal} leaked: {text}");
    }
    assert_eq!(encoded["glass_picture_dark_set"], json!(true));
    assert_eq!(encoded["glass_video_light_set"], json!(true));
    assert!(encoded.get("sidebar_view").is_none());
    assert!(encoded.get("terminal_palette_dark").is_none());
    assert_eq!(encoded["sidebar_width"], json!("260-299"));
    assert_eq!(encoded["workspace_count"], json!("11+"));
    assert_eq!(encoded["claude_accounts"], json!("11+"));
    assert_eq!(encoded["custom_boost_count"], json!("2"));
    assert_eq!(
        encoded["store_extensions_installed"],
        json!([format!("{OFFICIAL_ID}@1.4.2")])
    );
}

#[test]
fn linux_version_only_for_known_distros_and_only_numbers() {
    assert_eq!(
        snapshot::linux_distro_version("other", "AcmeCorp-Internal-2"),
        None
    );
    assert_eq!(
        snapshot::linux_distro_version("ubuntu", "AcmeCorp-Internal-2"),
        None
    );
    assert_eq!(snapshot::linux_distro_version("other", "24.04"), None);
    assert_eq!(
        snapshot::linux_distro_version("ubuntu", "24.04"),
        Some("24.04".to_string())
    );
    assert_eq!(
        snapshot::linux_distro_version("fedora", "41"),
        Some("41".to_string())
    );
    assert_eq!(snapshot::linux_distro("acmecorp"), "other");
    assert_eq!(snapshot::linux_desktop("Acme-Session"), Some("other"));
    assert_eq!(snapshot::linux_desktop("ubuntu:GNOME"), Some("gnome"));
}

#[test]
fn built_in_changes_skip_ids_a_new_release_added() {
    let known = extensions::known_built_in_extensions();
    assert!(known.contains(&"github"));
    let previous_known: Vec<String> = known
        .iter()
        .filter(|id| **id != "github")
        .map(|id| id.to_string())
        .collect();
    let previous_on: Vec<String> = vec![];
    // github is new since the last snapshot and on by default: not a user's switch.
    let changes =
        extensions::built_in_extension_changes(&previous_known, &previous_on, &known, &["github"]);
    assert!(changes.is_empty());
    let previous_known: Vec<String> = known.iter().map(|id| id.to_string()).collect();
    let changes =
        extensions::built_in_extension_changes(&previous_known, &previous_on, &known, &["github"]);
    assert_eq!(changes, vec![("github", true)]);
}

#[test]
fn weekly_identity_rotates_in_both_directions_and_survives_reload() {
    use super::{gate::TelemetryMode, identity, queue::telemetry_for_test, task};

    let home = tempfile::tempdir().unwrap();
    let paths = crate::paths::get_gxserver_paths(Some(home.path().to_path_buf()));
    let telemetry = telemetry_for_test(paths.clone());
    let base = SystemTime::now() - Duration::from_secs(600);
    write_settings(&paths, json!({ "analyticsEnabled": true }), base);
    let full = telemetry.distinct_id(TelemetryMode::Full, true).unwrap();

    write_settings(
        &paths,
        json!({ "analyticsEnabled": false }),
        base + Duration::from_secs(60),
    );
    let weekly_preview = telemetry.distinct_id_for_preview(TelemetryMode::WeeklyCountOnly);
    assert!(identity::read_mode_id(&paths, TelemetryMode::WeeklyCountOnly).is_none());
    task::purge_for_mode(&paths, Some(&telemetry), TelemetryMode::WeeklyCountOnly);
    assert!(identity::read_mode_id(&paths, TelemetryMode::Full).is_none());
    let weekly = identity::read_mode_id(&paths, TelemetryMode::WeeklyCountOnly).unwrap();
    assert_ne!(full, weekly);
    assert_eq!(weekly_preview.as_deref(), Some(weekly.as_str()));

    // Encode weekly submissions on both sides of a daemon restart. The ID is
    // persisted independently of the week's timestamp.
    for current in [&telemetry, &telemetry_for_test(paths.clone())] {
        current.enqueue_weekly_count(false);
        let batch = current.take_batch();
        let id = current
            .distinct_id(TelemetryMode::WeeklyCountOnly, true)
            .unwrap();
        let encoded = current.encode_batch(&batch, &id);
        assert_eq!(encoded[0]["distinct_id"], json!(weekly));
        assert_eq!(encoded[0]["properties"]["analytics_enabled"], json!(false));
    }

    write_settings(
        &paths,
        json!({ "analyticsEnabled": true }),
        base + Duration::from_secs(120),
    );
    telemetry.retire_other_ids(TelemetryMode::Full);
    assert!(identity::read_mode_id(&paths, TelemetryMode::WeeklyCountOnly).is_none());
    let new_full = telemetry.distinct_id(TelemetryMode::Full, true).unwrap();
    assert_ne!(new_full, weekly);
    assert_ne!(new_full, full);

    write_settings(
        &paths,
        json!({ "analyticsEnabled": false }),
        base + Duration::from_secs(180),
    );
    task::purge_for_mode(&paths, Some(&telemetry), TelemetryMode::WeeklyCountOnly);
    let new_weekly = identity::read_mode_id(&paths, TelemetryMode::WeeklyCountOnly).unwrap();
    assert_ne!(new_weekly, weekly);
    assert_ne!(new_weekly, new_full);
}

#[test]
fn hard_opt_out_wipes_both_identities_and_never_flushes() {
    use super::{gate, identity, queue::telemetry_for_test, state, task};

    // Set the real launch gate in a subprocess so other tests have their usual gate.
    const CHILD: &str = "GHOSTEX_TELEMETRY_HARD_OPT_OUT_TEST_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "telemetry::tests::hard_opt_out_wipes_both_identities_and_never_flushes",
            ])
            .env(CHILD, "1")
            .env("DO_NOT_TRACK", "1")
            .output()
            .unwrap();
        assert!(
            result.status.success() && String::from_utf8_lossy(&result.stdout).contains("1 passed"),
            "{}\n{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr),
        );
        return;
    }

    let home = tempfile::tempdir().unwrap();
    let paths = crate::paths::get_gxserver_paths(Some(home.path().to_path_buf()));
    crate::storage::initialize_gxserver_storage(&paths).unwrap();
    let db = crate::storage::open_gxserver_database(&paths).unwrap();
    state::write_last_weekly_count_at(&db, "2026-11-25T00:00:00.000Z");
    assert!(state::read_analytics_state(&db).is_some());
    for filename in [identity::FULL_ID_FILE, identity::WEEKLY_ID_FILE] {
        identity::persist_install_id(&paths, filename, &identity::generate_install_id());
        assert!(paths.root_dir.join(filename).is_file());
    }
    let mut telemetry = telemetry_for_test(paths.clone());
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    telemetry.endpoint.batch_url = format!("http://{}/batch/", listener.local_addr().unwrap());
    assert_eq!(gate::mode(&paths), gate::TelemetryMode::Off);

    // A previously queued event must be discarded at the flush boundary.
    telemetry.requeue_front(vec![super::queue::QueuedEvent {
        event: taxonomy::EVENT_INSTALL_WEEKLY_COUNT.to_string(),
        properties: Default::default(),
        timestamp: "2026-11-25T00:00:00.000Z".to_string(),
        attempts: 0,
    }]);
    task::flush_telemetry(&telemetry);
    assert!(telemetry.queued_for_test().is_empty());
    telemetry.enqueue_weekly_count(false);
    assert!(telemetry.queued_for_test().is_empty());
    assert!(telemetry
        .distinct_id_for_preview(gate::TelemetryMode::Off)
        .is_none());
    assert!(state::read_analytics_state(&db).is_none());
    for filename in [identity::FULL_ID_FILE, identity::WEEKLY_ID_FILE] {
        assert!(!paths.root_dir.join(filename).exists());
    }
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

#[test]
fn session_facts_handle_plain_terminals_and_omitted_counts_validate() {
    let home = tempfile::tempdir().unwrap();
    let paths = crate::paths::get_gxserver_paths(Some(home.path().to_path_buf()));
    crate::storage::initialize_gxserver_storage(&paths).unwrap();
    let db = crate::storage::open_gxserver_database(&paths).unwrap();
    let now = "2026-12-28T00:00:00.000Z";
    db.execute(
        "INSERT INTO projects (projectId, name, path, createdAt, updatedAt) VALUES (?1, ?2, ?3, ?4, ?5)",
        rusqlite::params!["p1", "Demo", "/tmp/demo", now, now],
    )
    .unwrap();
    // Native Claude session + plain terminal session (no nonCliMode / acpMode in JSON) + claude-cloud session.
    db.execute(
        "INSERT INTO sessions (projectId, sessionId, kind, title, lifecycleState, providerStateJson, zmxName, agentId, runtimeSettingsJson, createdAt, updatedAt) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        rusqlite::params!["p1", "s1", "agent", "Native", "running", "{}", "zmx-s1", "claude", r#"{"nonCliMode":true}"#, now, now],
    )
    .unwrap();
    db.execute(
        "INSERT INTO sessions (projectId, sessionId, kind, title, lifecycleState, providerStateJson, zmxName, agentId, runtimeSettingsJson, createdAt, updatedAt) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        rusqlite::params!["p1", "s2", "terminal", "Shell", "running", "{}", "zmx-s2", None::<String>, r#"{}"#, now, now],
    )
    .unwrap();
    db.execute(
        "INSERT INTO sessions (projectId, sessionId, kind, title, lifecycleState, providerStateJson, zmxName, agentId, runtimeSettingsJson, createdAt, updatedAt) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        rusqlite::params!["p1", "s3", "agent", "Cloud", "running", "{}", "zmx-s3", "claude-cloud", r#"{"agentCommand":"ghostex claude-cloud attach"}"#, now, now],
    )
    .unwrap();

    let repo = crate::domain::DomainRepository::new(&db, "S1");
    let counts = super::heartbeat::collect_domain_counts(&repo);
    assert_eq!(counts.session_count, Some(3));
    assert_eq!(counts.running_session_count, Some(3));
    assert_eq!(counts.agents_used, Some(vec!["claude", "claude-cloud"]));
    let live = super::heartbeat::collect_live_session_mode_counts(&repo).unwrap();
    assert_eq!(live.claude_native, 1);
    assert_eq!(live.native_total(), 1);
    assert_eq!(live.terminal_total(), 0);

    // Failed session read omits counts cleanly instead of sending 0.
    let mut missing = snapshot(EnabledExtensions::default());
    missing.session_count = None;
    missing.running_session_count = None;
    missing.agents_used = None;
    let encoded_hb = taxonomy::validate(EVENT_HEARTBEAT, &heartbeat_properties(&missing)).unwrap();
    assert!(!encoded_hb.contains_key("session_count"));
    assert!(!encoded_hb.contains_key("running_session_count"));
    assert!(!encoded_hb.contains_key("agents_used"));
    assert!(encoded_hb["$set"].get("session_count").is_none());

    let modes = super::capture::resolve_install_session_modes(None);
    let rollup_props = super::capture::session_mode_daily_rollup_properties(
        modes,
        None,
        super::state::SessionModeSwitchCounts::default(),
    );
    let encoded_rollup =
        taxonomy::validate(taxonomy::EVENT_SESSION_MODE_DAILY_ROLLUP, &rollup_props).unwrap();
    assert!(!encoded_rollup.contains_key("live_native_total"));
    assert!(!encoded_rollup.contains_key("live_claude_native"));
}

#[test]
fn lane1_taxonomy_drops_labels_and_privacy_invariants() {
    assert_eq!(
        taxonomy::resolve_agent(Some("claude-cloud"), Some("ghostex claude-cloud attach")),
        "claude-cloud"
    );
    assert!(!taxonomy::is_known_event("session_mode.state"));
    assert!(!taxonomy::is_known_event("sidebar_layout.changed"));
    assert!(taxonomy::validate(
        taxonomy::EVENT_RELIABILITY_ERROR,
        &[("category", PropertyValue::Enum("native_chat_init_failed"))]
    )
    .is_err());
    assert!(taxonomy::validate(
        taxonomy::EVENT_RELIABILITY_ERROR,
        &[("category", PropertyValue::Enum("loopback_telemetry_failed"))]
    )
    .is_err());
    assert!(taxonomy::validate(
        taxonomy::EVENT_SESSION_MODE_SWITCHED,
        &[
            ("agent", PropertyValue::Enum("claude")),
            ("direction", PropertyValue::Enum("native_to_terminal")),
            ("source", PropertyValue::Enum("unknown")),
            ("client", PropertyValue::Enum("unknown")),
        ]
    )
    .is_ok());
    assert!(taxonomy::validate(
        taxonomy::EVENT_ONBOARDING_STEP,
        &[
            ("step", PropertyValue::Enum("started")),
            ("client", PropertyValue::Enum("mobile")),
        ]
    )
    .is_ok());
    assert!(taxonomy::validate(
        taxonomy::EVENT_INSTALL_WEEKLY_COUNT,
        &[
            ("analytics_enabled", PropertyValue::Bool(false)),
            (
                taxonomy::PROCESS_PERSON_PROFILE_KEY,
                PropertyValue::Bool(false)
            ),
            ("source", PropertyValue::Enum("settings")),
        ]
    )
    .is_err());
    // Ghostex's own notes never produce boost events or activity.
    assert!(super::capture::boost_usage_events(
        &json!({ "agentId": "claude" }),
        "ghostexNote",
        &["live-page"],
    )
    .is_empty());
}

#[test]
fn mobile_onboarding_and_ghostex_notes_do_not_pollute_desktop_funnel_or_hold() {
    use super::{capture, client_events, gate, onboarding, queue, state};

    // Run in an isolated subprocess so process-global telemetry/gate/funnel state starts clean.
    const CHILD: &str = "GHOSTEX_TELEMETRY_LANE1_ISOLATION_TEST_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "telemetry::tests::mobile_onboarding_and_ghostex_notes_do_not_pollute_desktop_funnel_or_hold",
            ])
            .env(CHILD, "1")
            .env_remove("GHOSTEX_TELEMETRY_DISABLED")
            .env_remove("DO_NOT_TRACK")
            .output()
            .unwrap();
        assert!(
            result.status.success() && String::from_utf8_lossy(&result.stdout).contains("1 passed"),
            "{}\n{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr),
        );
        return;
    }

    let home = tempfile::tempdir().unwrap();
    let paths = crate::paths::get_gxserver_paths(Some(home.path().to_path_buf()));
    crate::storage::initialize_gxserver_storage(&paths).unwrap();
    write_settings(
        &paths,
        json!({ "analyticsEnabled": true }),
        SystemTime::now(),
    );
    let telemetry = queue::init(paths.clone());

    // Brand-new install: onboarding hold is active.
    assert!(gate::is_onboarding_held(&paths));

    // 1. Mobile onboarding steps must neither open the computer's funnel nor lift its hold.
    client_events::record_client_event(&json!({
        "event": "onboarding.step",
        "properties": { "step": "started", "client": "mobile", "platform": "ios" },
    }));
    client_events::record_client_event(&json!({
        "event": "onboarding.step",
        "properties": { "step": "completed", "client": "mobile", "platform": "ios" },
    }));
    assert!(
        gate::is_onboarding_held(&paths),
        "mobile onboarding completion must not lift desktop first-run hold"
    );
    assert!(
        !onboarding::claim("first_session"),
        "mobile onboarding start must not open the computer's 14-day funnel"
    );

    // 2. Retired sidebar_layout.changed and removed error categories are silently ignored.
    let count_before_ignored = telemetry.queued_for_test().len();
    client_events::record_client_event(&json!({
        "event": "sidebar_layout.changed",
        "properties": { "layout": "rail", "source": "settings" },
    }));
    client_events::record_client_event(&json!({
        "event": "reliability.error",
        "properties": { "category": "native_chat_init_failed" },
    }));
    client_events::record_client_event(&json!({
        "event": "reliability.error",
        "properties": { "category": "loopback_telemetry_failed" },
    }));
    assert_eq!(telemetry.queued_for_test().len(), count_before_ignored);

    // Verify queued mobile onboarding steps carry client = "mobile".
    let queued = telemetry.queued_for_test();
    assert_eq!(queued.len(), 2);
    assert_eq!(queued[0].0, taxonomy::EVENT_ONBOARDING_STEP);
    assert_eq!(queued[0].1["step"], json!("started"));
    assert_eq!(queued[0].1["client"], json!("mobile"));
    assert_eq!(queued[1].1["step"], json!("completed"));
    assert_eq!(queued[1].1["client"], json!("mobile"));

    // 3. Open the desktop funnel, clear activity, and verify GhostexNote does NOT claim
    //    first_prompt or record activity.
    client_events::record_client_event(&json!({
        "event": "onboarding.step",
        "properties": { "step": "started" },
    }));
    state::clear_pending_activity();
    let count_before_note = telemetry.queued_for_test().len();
    capture::prompt_sent(&json!({ "agentId": "claude" }), "ghostexNote");
    assert!(
        state::read_in_memory_activity_at().is_none(),
        "GhostexNote must not count as user activity"
    );
    assert_eq!(
        telemetry.queued_for_test().len(),
        count_before_note,
        "GhostexNote must not emit prompt.sent or first_prompt"
    );

    // A real user prompt afterwards MUST still claim first_prompt and note activity.
    capture::prompt_sent(&json!({ "agentId": "claude" }), "chat");
    assert!(state::read_in_memory_activity_at().is_some());
    let queued = telemetry.queued_for_test();
    let tail = &queued[count_before_note..];
    assert_eq!(tail.len(), 2);
    assert_eq!(tail[0].0, taxonomy::EVENT_PROMPT_SENT);
    assert_eq!(tail[0].1["source"], json!("chat"));
    assert_eq!(tail[1].0, taxonomy::EVENT_ONBOARDING_STEP);
    assert_eq!(tail[1].1["step"], json!("first_prompt"));
    assert_eq!(tail[1].1["client"], json!("desktop"));

    // Desktop completed lifts the hold.
    client_events::record_client_event(&json!({
        "event": "onboarding.step",
        "properties": { "step": "completed", "screen": "done" },
    }));
    assert!(!gate::is_onboarding_held(&paths));
}

#[test]
fn achievements_and_getting_started_taxonomy_rejects_free_form_strings() {
    use super::taxonomy::{
        EVENT_ACHIEVEMENT_ACTION, EVENT_ACHIEVEMENT_EARNED, EVENT_GETTING_STARTED,
    };

    // Valid achievement.earned
    let earned = taxonomy::validate(
        EVENT_ACHIEVEMENT_EARNED,
        &[
            ("achievement", PropertyValue::Enum("captain-on-deck")),
            ("tier", PropertyValue::Enum("main")),
            ("group", PropertyValue::Enum("first_steps")),
            ("is_getting_started", PropertyValue::Bool(true)),
            ("earned_count", PropertyValue::Number(1.0)),
            ("main_earned_count", PropertyValue::Number(1.0)),
        ],
    )
    .expect("valid achievement.earned");
    assert_eq!(earned["achievement"], json!("captain-on-deck"));
    assert_eq!(earned["tier"], json!("main"));
    assert_eq!(earned["group"], json!("first_steps"));
    assert_eq!(earned["is_getting_started"], json!(true));

    // Free-form badge/tier/group rejected
    assert!(taxonomy::validate(
        EVENT_ACHIEVEMENT_EARNED,
        &[("achievement", PropertyValue::Enum("alice-custom-badge"))]
    )
    .is_err());
    assert!(taxonomy::validate(
        EVENT_ACHIEVEMENT_EARNED,
        &[("tier", PropertyValue::Enum("secret-tier"))]
    )
    .is_err());
    assert!(taxonomy::validate(
        EVENT_ACHIEVEMENT_EARNED,
        &[("group", PropertyValue::Enum("Alice Group"))]
    )
    .is_err());

    // Valid achievement.action
    let viewed = taxonomy::validate(
        EVENT_ACHIEVEMENT_ACTION,
        &[
            ("action", PropertyValue::Enum("badge_viewed")),
            ("achievement", PropertyValue::Enum("admiral")),
            ("tier", PropertyValue::Enum("full")),
            ("client", PropertyValue::Enum("desktop")),
        ],
    )
    .expect("valid achievement.action");
    assert_eq!(viewed["action"], json!("badge_viewed"));
    assert_eq!(viewed["tier"], json!("full"));

    let shared = taxonomy::validate(
        EVENT_ACHIEVEMENT_ACTION,
        &[
            ("action", PropertyValue::Enum("share_post_x")),
            ("client", PropertyValue::Enum("desktop")),
        ],
    )
    .expect("valid share action");
    assert_eq!(shared["action"], json!("share_post_x"));

    // Unknown action / badge rejected
    assert!(taxonomy::validate(
        EVENT_ACHIEVEMENT_ACTION,
        &[("action", PropertyValue::Enum("tweet_body"))]
    )
    .is_err());
    assert!(taxonomy::validate(
        EVENT_ACHIEVEMENT_ACTION,
        &[
            ("action", PropertyValue::Enum("badge_viewed")),
            ("achievement", PropertyValue::Enum("my-repo-name")),
        ]
    )
    .is_err());

    // Valid getting_started.action (including completion milestones)
    for action in [
        "shown",
        "folded",
        "unfolded",
        "step_pressed",
        "remove_asked",
        "removed",
        "first_steps_completed",
        "completed",
    ] {
        let mut props = vec![
            ("action", PropertyValue::Enum(action)),
            ("earned_count", PropertyValue::Number(6.0)),
            ("steps_done", PropertyValue::Number(6.0)),
            ("part", PropertyValue::Enum("going_further")),
        ];
        if action == "step_pressed" {
            props.push(("step", PropertyValue::Enum("show-me")));
        }
        assert!(
            taxonomy::validate(EVENT_GETTING_STARTED, &props).is_ok(),
            "{action} must validate"
        );
    }
    assert!(taxonomy::validate(
        EVENT_GETTING_STARTED,
        &[("part", PropertyValue::Enum("secret-part"))]
    )
    .is_err());

    // Achievements surface opens validate on both desktop and mobile
    assert_eq!(
        taxonomy::match_enum(taxonomy::SURFACES, "achievements"),
        Some("achievements")
    );
    assert_eq!(
        taxonomy::match_enum(taxonomy::SURFACES, "mobile_achievements"),
        Some("mobile_achievements")
    );
    assert!(
        surface_opened_details("achievements", Some(&json!({ "client": "desktop" }))).is_some()
    );
    assert!(
        surface_opened_details("mobile_achievements", Some(&json!({ "client": "mobile" })))
            .is_some()
    );
    assert!(surface_opened_details("achievements", Some(&json!({ "client": "mobile" }))).is_none());
    assert!(
        surface_opened_details("mobile_achievements", Some(&json!({ "client": "desktop" })))
            .is_none()
    );

    // Heartbeat carries achievement and Getting started progress counts on event and $set
    let hb = taxonomy::validate(
        EVENT_HEARTBEAT,
        &heartbeat_properties(&snapshot(EnabledExtensions::default())),
    )
    .expect("heartbeat validates");
    assert_eq!(hb["achievements_earned"], json!(["captain-on-deck"]));
    assert_eq!(hb["achievements_earned_count"], json!(1.0));
    assert_eq!(hb["getting_started_steps_done"], json!(1.0));
    assert_eq!(hb["$set"]["achievements_earned_count"], json!(1.0));
    assert_eq!(hb["$set"]["getting_started_steps_done"], json!(1.0));
}

#[test]
fn achievements_events_honor_opt_out_and_onboarding_hold() {
    use super::{
        gate,
        queue::telemetry_for_test,
        taxonomy::{EVENT_ACHIEVEMENT_ACTION, EVENT_ACHIEVEMENT_EARNED, EVENT_GETTING_STARTED},
    };

    let home = tempfile::tempdir().unwrap();
    let paths = crate::paths::get_gxserver_paths(Some(home.path().to_path_buf()));
    let telemetry = telemetry_for_test(paths.clone());
    let base = SystemTime::now() - Duration::from_secs(600);

    // 1. Settings OFF drops all Getting started and Achievements product events
    write_settings(&paths, json!({ "analyticsEnabled": false }), base);
    telemetry.enqueue(
        EVENT_ACHIEVEMENT_EARNED,
        &[
            ("achievement", PropertyValue::Enum("captain-on-deck")),
            ("tier", PropertyValue::Enum("main")),
            ("group", PropertyValue::Enum("first_steps")),
            ("is_getting_started", PropertyValue::Bool(true)),
            ("earned_count", PropertyValue::Number(1.0)),
            ("main_earned_count", PropertyValue::Number(1.0)),
        ],
    );
    telemetry.enqueue(
        EVENT_ACHIEVEMENT_ACTION,
        &[
            ("action", PropertyValue::Enum("badge_viewed")),
            ("achievement", PropertyValue::Enum("captain-on-deck")),
            ("tier", PropertyValue::Enum("main")),
            ("client", PropertyValue::Enum("desktop")),
        ],
    );
    telemetry.enqueue(
        EVENT_GETTING_STARTED,
        &[
            ("action", PropertyValue::Enum("shown")),
            ("earned_count", PropertyValue::Number(0.0)),
            ("steps_done", PropertyValue::Number(0.0)),
            ("part", PropertyValue::Enum("getting_started")),
        ],
    );
    assert!(telemetry.queued_for_test().is_empty());

    // 2. Brand-new install with analytics ON still holds outbound flushes during onboarding
    write_settings(
        &paths,
        json!({ "analyticsEnabled": true }),
        base + Duration::from_secs(60),
    );
    assert!(gate::is_onboarding_held_with_released(&paths, false));
    telemetry.enqueue(
        EVENT_GETTING_STARTED,
        &[
            ("action", PropertyValue::Enum("shown")),
            ("earned_count", PropertyValue::Number(0.0)),
            ("steps_done", PropertyValue::Number(0.0)),
            ("part", PropertyValue::Enum("getting_started")),
        ],
    );
    assert_eq!(telemetry.queued_for_test().len(), 1);
}

//! `Effect::ReadComposerBoot`: the one read the chat waits for before it publishes anything.
//!
//! The deleted QuickJS brain's `start` awaited `composer('read')` and only then built its
//! controller, and `ChatCore::republish` reproduces that: nothing ships until [`ComposerBootRead`] lands. This is
//! the Rust port of `nativeComposerRequest(sessionKey, {operation: 'read'})` in the deleted
//! `apps/desktop/sidebar/session-chat-runtime/native-composer.ts`, key for key and in the same
//! write order.

use ghostex_gx_chat_core::composer::storage::{
    StoredDraftRecord, decode_stored_draft, decode_summary, decode_verbose,
};
use ghostex_gx_chat_core::menus::context::preferences::{
    context_preferences_key, recommended_preferences, serialize_preferences,
};
use ghostex_gx_chat_core::menus::context::status::ContextDetailsAgent;
use ghostex_gx_chat_core::{ChatSettings, ComposerBootRead, StorageKey};
use serde_json::{Map, Value, json};

use super::storage;

/// What the boot read's records did, which is how the caller tells a refusal from an empty profile.
///
/// CDXC:SessionChat 2026-09-22 WHY:
/// `native-host.ts`'s `start` had a `.catch` that emptied the transcript and published
/// `{status: 'error'}`, and it fired when `composer('read')` REJECTED, not when a record was absent:
/// every accessor inside that operation caught for itself. The one thing that makes all of them
/// fail at once is client storage being unavailable (`initializeClientStorage()` throwing), so the
/// host's equivalent test is "every read this pass attempted refused". A profile that has simply
/// never opened chat refuses nothing and boots normally, which is the case that must not be
/// mistaken for the failure.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct BootReads {
    /// Logical reads (and writes) that refused, which the caller adds to `storageRefused`.
    pub(super) errors: usize,
    /// Logical reads (and writes) attempted, cached or uncached.
    pub(super) attempts: usize,
    /// Diagnostic count of uncached backend queries/scans executed during boot.
    #[allow(dead_code)]
    pub(super) backend_ops: usize,
    /// Diagnostic count of uncached backend queries/scans that refused during boot.
    #[allow(dead_code)]
    pub(super) backend_errors: usize,
}

impl BootReads {
    /// Whether client storage answered nothing at all, which is the boot read failing.
    pub(super) fn all_refused(&self) -> bool {
        self.attempts > 0 && self.errors == self.attempts
    }

    fn attempt(&mut self) {
        self.attempts += 1;
    }

    fn refused(&mut self) {
        self.errors += 1;
    }
}

/// Reads everything the chat needs at boot for one session.
///
/// All 16 point reads and 2 prefix scans execute inside one batched storage pass (with global
/// singletons served from memory after the first boot), instead of 18 sequential SQLite queries.
/// Every read that fails is treated as "nothing stored", which is what the TypeScript's `catch`
/// around each accessor did; the caller counts the refusals and tests [`BootReads::all_refused`].
pub(super) fn read(session_key: &str, now_ms: i64, errors: &mut BootReads) -> ComposerBootRead {
    let keys: [(&str, &str); 16] = [
        ("statusLineDefault", ""),
        ("chatClient", ""),
        ("drafts", session_key),
        ("modelCatalog", ""),
        ("claudeContext", ""),
        ("codexContext", ""),
        ("cursorContext", ""),
        ("hermesContext", ""),
        ("piContext", ""),
        ("basicContext", ""),
        ("notices", session_key),
        ("summary", session_key),
        ("verbose", session_key),
        ("simple", session_key),
        ("quietView", session_key),
        ("viewSync", session_key),
    ];
    let scans: [(&str, &str); 2] = [
        ("sessionOptions", session_key),
        ("modelOutbox", session_key),
    ];

    let (mut values, mut scan_rows) = match storage::read_batch(&keys, &scans, now_ms) {
        Ok(batch) => {
            // Decide total boot refusal from the logical reads rather than only uncached backend
            // operations, so a warm boot with readable cached preferences preserves partial boot
            // the same way a cold boot does when record reads fail.
            let logical_attempts = batch.values.len() + batch.scans.len();
            let logical_errors = batch.values.iter().filter(|slot| slot.is_err()).count()
                + batch.scans.iter().filter(|slot| slot.is_err()).count();
            errors.attempts += logical_attempts;
            errors.errors += logical_errors;
            errors.backend_ops += batch.backend_ops;
            errors.backend_errors += batch.backend_errors;
            (batch.values, batch.scans)
        }
        Err(_) => {
            // Preserve `BootReads::all_refused()` when client storage is completely unavailable.
            let ops = keys.len() + scans.len();
            errors.attempts += ops;
            errors.errors += ops;
            errors.backend_ops += ops;
            errors.backend_errors += ops;
            (
                vec![Err("unregistered"); keys.len()],
                vec![Err("unregistered"); scans.len()],
            )
        }
    };

    let take_slot = |slot: &mut Result<Option<String>, &'static str>| -> (bool, Option<String>) {
        match std::mem::replace(slot, Ok(None)) {
            Ok(raw) => (true, raw.filter(|text| !text.is_empty())),
            Err(_) => (false, None),
        }
    };

    let (status_line_ok, status_line_default) = take_slot(&mut values[0]);
    let (client_id_ok, stored_client_id) = take_slot(&mut values[1]);
    let (_, stored_draft) = take_slot(&mut values[2]);
    let (_, model_catalog_raw) = take_slot(&mut values[3]);
    let (claude_ok, mut claude_raw) = take_slot(&mut values[4]);
    let (codex_ok, mut codex_raw) = take_slot(&mut values[5]);
    let (cursor_ok, mut cursor_raw) = take_slot(&mut values[6]);
    let (hermes_ok, mut hermes_raw) = take_slot(&mut values[7]);
    let (pi_ok, mut pi_raw) = take_slot(&mut values[8]);
    let (basic_ok, mut basic_raw) = take_slot(&mut values[9]);
    let (_, notices_raw) = take_slot(&mut values[10]);
    let (_, summary_raw) = take_slot(&mut values[11]);
    let (_, verbose_raw) = take_slot(&mut values[12]);
    let (_, simple_raw) = take_slot(&mut values[13]);
    let (_, quiet_view_raw) = take_slot(&mut values[14]);
    let (_, view_sync_raw) = take_slot(&mut values[15]);

    if status_line_ok && client_id_ok && status_line_default.is_none() {
        let existing = stored_client_id.is_some();
        let contexts_ok = [claude_ok, codex_ok, cursor_ok, hermes_ok, pi_ok, basic_ok]
            .into_iter()
            .all(|ok| ok);
        // Writing the `new` marker does not inspect context preferences; require all context reads
        // to have succeeded only when migrating an existing profile.
        if !existing || contexts_ok {
            keep_status_line_for_existing_users(
                existing,
                [
                    &mut claude_raw,
                    &mut codex_raw,
                    &mut cursor_raw,
                    &mut hermes_raw,
                    &mut pi_raw,
                    &mut basic_raw,
                ],
                now_ms,
                errors,
            );
        }
    }

    let client_id = match stored_client_id {
        Some(stored) => stored,
        None if client_id_ok => mint_client_id(now_ms, errors),
        // Never overwrite an unreadable `chatClient` preference or mask `all_refused()` with a
        // replacement write when the read itself failed.
        None => generate_client_id(now_ms),
    };
    let stored = stored_draft.map(|raw| decode_stored_draft(&raw));
    let entry = entry_with_version(stored.as_ref());
    let model_catalog = parse(model_catalog_raw);
    let claude_context = parse(claude_raw);
    let codex_context = parse(codex_raw);
    let cursor_context = parse(cursor_raw);
    let hermes_context = parse(hermes_raw);
    let pi_context = parse(pi_raw);
    let basic_context = parse(basic_raw);
    let dismissed_notice = parse(notices_raw);
    let summary_mode = decode_summary(summary_raw.as_deref());
    let verbose_override = decode_verbose(verbose_raw.as_deref());
    let simple_override = decode_verbose(simple_raw.as_deref());
    let quiet_view = decode_verbose(quiet_view_raw.as_deref());
    let view_sync = parse(view_sync_raw);

    let model_outbox_rows = scan_rows.pop().and_then(Result::ok).unwrap_or_default();
    let option_rows = scan_rows.pop().and_then(Result::ok).unwrap_or_default();

    ComposerBootRead {
        session_key: session_key.to_string(),
        client_id,
        entry,
        next_version: next_draft_version(),
        option_states: scoped_from_rows(option_rows, session_key),
        model_outboxes: scoped_from_rows(model_outbox_rows, session_key),
        model_catalog,
        chat_settings: serde_json::to_value(chat_settings()).unwrap_or(Value::Null),
        context_preferences: json!({
            "claude": claude_context,
            "codex": codex_context,
            "cursor": cursor_context,
            "hermes": hermes_context,
            "pi": pi_context,
            "basic": basic_context,
        }),
        dismissed_notice,
        summary_mode,
        verbose_override: match verbose_override {
            Some(verbose) => Value::Bool(verbose),
            None => Value::Null,
        },
        simple_override: match simple_override {
            Some(simple) => Value::Bool(simple),
            None => Value::Null,
        },
        quiet_view: match quiet_view {
            Some(on) => Value::Bool(on),
            None => Value::Null,
        },
        view_sync,
    }
}

/// `nativeChatSettings(sessionKey)`: the two settings the chat reads from the app rather than from
/// its own storage.
///
/// CDXC:SessionChat 2026-09-23 WHY:
/// The boot read is the ONLY channel these reach the chat through. The `chatSettings` push that the
/// deleted `broker.ts` would have sent never fired on desktop, because
/// `relay_session_chat_runtime_request` forwards only `limit` and `beforeOffset` and so dropped the
/// `catalog` flag that turned it on. The host used to answer a constant `false` here, so a chat under
/// the Rust brain showed full account emails in its status line, account panel and context rows
/// while Settings said to hide them. `hideAccountEmails` is the same Settings key the TypeScript
/// read (`hud.settings`, fed from this settings file). `title` stays `null`: the TypeScript looked
/// it up in the service's `sessionsById` by `projectId:sessionId`, and on desktop that map was never
/// fed (the `hydrate` message carried no groups), so it was `null` under QuickJS too.
pub(super) fn chat_settings() -> ChatSettings {
    let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
    let object = settings.object();
    ChatSettings {
        hide_account_emails: crate::app::screenshot_mode::account_emails_hidden(),
        // CDXC:ScreenshotMode 2026-12-16 in app/screenshot_mode.rs: the chat also drops the model
        // pill's account mark and names no account.
        screenshot_mode: Some(crate::app::screenshot_mode::screenshot_mode_on()),
        title: None,
        // CDXC:CatchMeUp 2026-10-12 WHY: only a settings object that names `chatCatchMeUp` speaks for it. The web page has no settings file, and an unset key is the default anyway, so otherwise gxserver's `catchUp` on the chat read decides; answering `false` here hid the button on the web while the switch was on.
        catch_up: object.get("chatCatchMeUp").and_then(Value::as_bool),
        // The Session details panel is always on (CDXC:SessionDetails 2026-11-27 in
        // packages/settings-catalog/src/data/official_extensions.rs).
        session_details: Some(true),
        send_on_pick: object.get("chatSendOnPick").and_then(Value::as_bool),
        branch_changed_card: object.get("chatBranchChangedCard").and_then(Value::as_bool),
        queue_while_working: Some(
            object
                .get("chatQueueWhileWorking")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        ),
        answers_wait_for_idle: object
            .get("chatAnswersWaitForIdle")
            .and_then(Value::as_bool),
        all_orchestrator_efforts: object
            .get("orchestratorAllEfforts")
            .and_then(Value::as_bool),
        varied_working_words: object
            .get("chatVariedWorkingWords")
            .and_then(Value::as_bool),
        inbox_reply_in_chat: object
            .get("chatInboxReplyArrow")
            .and_then(Value::as_str)
            .map(|arrow| arrow == "chat"),
        model_picks_session_only: object
            .get("chatModelPickScope")
            .and_then(Value::as_str)
            .map(|scope| scope == "session"),
        marked_heading_strength: object
            .get("markedHandoversHeadingStrength")
            .and_then(Value::as_f64),
        chat_text_strength: object
            .get("sessionChatTextStrengthPercent")
            .and_then(Value::as_f64),
        // The core builds the card for Tool call lines (Extensions > Experimental), which draws it
        // as one quiet line. The Tool call cards switch is retired (Q2775, settings catalog
        // `migrate_retired_chat_looks`).
        tool_cards: object.get("chatToolCallLines").and_then(Value::as_bool),
        detailed_default: object
            .get("sessionChatDetailedView")
            .and_then(Value::as_bool),
        // An empty object is a web page whose settings have not arrived yet, which says nothing
        // and leaves the look to gxserver's `chatLook` on the chat read; otherwise an unset key is
        // its default, so switching a setting back to Default reaches an open chat.
        chat_look: (!object.is_empty()).then(|| {
            let option = |key: &str| {
                Some(
                    object
                        .get(key)
                        .and_then(Value::as_str)
                        .unwrap_or("default")
                        .to_string(),
                )
            };
            ghostex_gx_chat_core::protocol::ChatLookSettings {
                message_layout: option("chatMessageLayout"),
                user_style: option("chatUserMessageStyle"),
                // Agent work is retired (Q2773, Q2774): the core draws Default.
                agent_work: None,
                // Status line in the chat is gone (CDXC:SessionChat 2026-11-27 DECISION in
                // server/src/session_chat_read.rs): the working line stays above the chat box.
                status_in_transcript: Some(false),
                spacing: option("chatMessageSpacing"),
                agent_bubble: Some(
                    object
                        .get("chatAgentReplyBubble")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                ),
                sender_names: Some(
                    object
                        .get("chatShowMessageSender")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                ),
            }
        }),
        // Quiet View (gx-chat-core `transcript/quiet_view.rs`), the same way: a web page whose
        // settings have not arrived says nothing, and its chats stay in the full view until then.
        quiet_view: (!object.is_empty()).then(|| {
            let switch = |key: &str, default: bool| {
                object.get(key).and_then(Value::as_bool).unwrap_or(default)
            };
            ghostex_gx_chat_core::transcript::quiet_view::QuietViewSettings {
                coordinators: switch("chatQuietViewCoordinators", true),
                chats: switch("chatQuietViewChats", true),
                expand_last: switch("chatQuietViewExpandLast", true),
                calm: switch("chatQuietViewCalm", false),
            }
        }),
        // The desktop draws its own status line, which is what its gxserver sends the phone
        // (gx-chat-core `menus/context/computer_pins.rs`).
        status_line_from_computer: None,
        // The Chat Status Line built-in extension, off by default; a web page whose settings have
        // not arrived reads that default, so the line never shows before the computer says it is on.
        status_line: Some(ghostex_settings_catalog::built_in_extensions::enabled(
            object,
            ghostex_settings_catalog::built_in_extensions::CHAT_STATUS_LINE,
        )),
        // The chat box row switches Settings > Experience sets (gx-chat-core `composer/row.rs`);
        // a web page whose settings have not arrived keeps the whole row.
        composer_row: (!object.is_empty()).then(|| {
            let switch = |key: &str| object.get(key).and_then(Value::as_bool).unwrap_or(true);
            ghostex_gx_chat_core::composer::row::ComposerRowSettings {
                mode_picker: switch("chatComposerModePicker"),
                terminal_button: switch("chatComposerTerminalButton"),
                context_ring: switch("chatComposerContextRing"),
                maximize: switch("chatComposerMaximize"),
                // Regular offers no Switch to Terminal-based (CDXC:Experience 2026-12-03 in
                // packages/settings-catalog/src/experience.rs).
                switch_to_terminal_based:
                    ghostex_settings_catalog::experience::offers_switch_to_terminal_based(object),
            }
        }),
        offer_compact_before_sending: (!object.is_empty()).then(|| {
            object
                .get("offerCompactBeforeSending")
                .and_then(Value::as_bool)
                .unwrap_or(true)
        }),
        compact_before_sending_choice: object
            .get(ghostex_gx_chat_core::composer::compact_prompt::CHOICE_SETTING)
            .and_then(Value::as_str)
            .filter(|choice| matches!(*choice, "compact" | "send"))
            .map(str::to_string),
        compact_chats_above: (!object.is_empty()).then(|| {
            object
                .get("claudeIdleCompactAbove")
                .and_then(|value| {
                    value.as_u64().or_else(|| {
                        value
                            .as_str()
                            .and_then(|text| text.trim().parse::<u64>().ok())
                    })
                })
                .unwrap_or(
                    ghostex_gx_chat_core::composer::compact_prompt::DEFAULT_COMPACT_CHATS_ABOVE,
                )
        }),
        preferred_agent_interface: (!object.is_empty()).then(|| {
            object
                .get("preferredAgentInterface")
                .and_then(Value::as_str)
                .unwrap_or("chat")
                .to_string()
        }),
        preferred_agent_interface_overrides: (!object.is_empty()).then(|| {
            object
                .get("preferredAgentInterfaceOverrides")
                .and_then(Value::as_object)
                .map(|map| {
                    map.iter()
                        .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                        .collect()
                })
                .unwrap_or_default()
        }),
        agent_session_mode: (!object.is_empty()).then(|| {
            object
                .get("agentSessionMode")
                .and_then(Value::as_object)
                .map(|map| {
                    map.iter()
                        .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                        .collect()
                })
                .unwrap_or_default()
        }),
        native_switch_dismissed_agents: (!object.is_empty()).then(|| {
            object
                .get("nativeSwitchOfferDismissedAgents")
                .and_then(Value::as_str)
                .map(|raw| {
                    raw.split(',')
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default()
        }),
    }
}

/// `sessionChatDraftClientId()`: this computer's opaque draft-origin id, minted on first sight.
///
/// CDXC:Drafts 2026-09-10 WHY:
/// It is PERSISTED, and the startup outbox replay uses the same one as the composer: a fresh id
/// every mount makes this client's own last push look like another device and pops the conflict bar
/// against itself. The Step 4 host read the record and answered with an empty string when it was
/// absent, which is a fresh install, a new profile, or any user who had never opened chat: every
/// draft echo then came back unattributed and the outbox rows carried no `clientId` at all. The
/// shape is `packages/core-ui/chat/session-chat-client-id.ts` (deleted 2026-10-01)'s, `gx-` then two base-36 runs,
/// because an id is compared and stored but never parsed. A refused write is counted and the
/// in-memory id is used anyway, which is what the TypeScript's `catch` does for private mode.
pub(super) fn client_id(now_ms: i64, errors: &mut BootReads) -> String {
    if let Some(stored) = load("chatClient", "", now_ms, errors) {
        return stored;
    }
    mint_client_id(now_ms, errors)
}

fn generate_client_id(now_ms: i64) -> String {
    format!(
        "gx-{}{}",
        base36(u64::from_be_bytes(
            super::platform::random_bytes()[..8]
                .try_into()
                .unwrap_or_default()
        )),
        base36(now_ms.max(0) as u64)
    )
}

fn mint_client_id(now_ms: i64, errors: &mut BootReads) -> String {
    let key = StorageKey {
        store: "chatClient".to_string(),
        suffix: String::new(),
    };
    let created = generate_client_id(now_ms);
    errors.attempt();
    if storage::write(&key, Some(&created), now_ms).is_err() {
        errors.refused();
    }
    created
}

/// Writes each agent's recommended status line into a record that was never saved, once, for a
/// person who already used the chat, so the default that pins nothing never takes their line away.
///
/// CDXC:SessionChatDetectedOptions 2026-11-09 DECISION:
/// User: "let's please disable showing the status line below the chat composer for claude/codex/etc by default for new users (nothing pinned there in statusline config). keep people's configs as they are tho". An unsaved record used to mean the recommended pins, so everyone who never opened the editor sees that line today and would lose it when the default became empty. Someone who used the chat before has this computer's chat client id (it is minted on a chat's first boot, before this change existed); a new install has none yet, so it gets the empty default. The `statusLineDefault` record says this ran, so a new user who pins something later, or clears everything, is never mistaken for an old one. It lives in client storage with the records it protects: the desktop's database, the web page's own storage and (the phone's twin, `src/chat/rust/boot.ts`) the phone's, so each keeps its own people's lines and no computer's choice reaches another. A refused read or write leaves the marker unwritten and the next chat boot tries again; a record the person already saved is never overwritten.
fn keep_status_line_for_existing_users(
    existing: bool,
    mut slots: [&mut Option<String>; 6],
    now_ms: i64,
    errors: &mut BootReads,
) {
    let mut complete = true;
    if existing {
        for (agent, slot) in ContextDetailsAgent::ALL.into_iter().zip(slots.iter_mut()) {
            if slot.is_some() {
                continue;
            }
            let key = context_preferences_key(agent);
            let serialized = serialize_preferences(&recommended_preferences(agent));
            if storage::write(&key, Some(&serialized), now_ms).is_err() {
                complete = false;
            } else {
                **slot = Some(serialized);
            }
        }
    }
    if complete {
        let marker = StorageKey {
            store: "statusLineDefault".to_string(),
            suffix: String::new(),
        };
        if storage::write(&marker, Some(if existing { "kept" } else { "new" }), now_ms).is_err() {
            errors.refused();
        }
    }
}

/// `Number.prototype.toString(36)`: lower-case digits, most significant first.
fn base36(mut value: u64) -> String {
    const DIGITS: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    if value == 0 {
        return "0".to_string();
    }
    let mut out = Vec::new();
    while value > 0 {
        out.push(DIGITS[(value % 36) as usize]);
        value /= 36;
    }
    out.reverse();
    String::from_utf8(out).unwrap_or_default()
}

/// One stored record, or `None` when it is absent, empty or unreadable.
fn load(store: &str, suffix: &str, now_ms: i64, errors: &mut BootReads) -> Option<String> {
    errors.attempt();
    match storage::read(
        &StorageKey {
            store: store.to_string(),
            suffix: suffix.to_string(),
        },
        now_ms,
    ) {
        Ok(value) => value.filter(|raw| !raw.is_empty()),
        Err(_) => {
            errors.refused();
            None
        }
    }
}

/// `entry: { ...stored, version }`.
///
/// CDXC:Drafts 2026-09-19 WHY:
/// A stored revision is reused only when the entry is neither submitted nor parked. A parked draft
/// was handed to the terminal, so the composer opens empty; reusing its revision made the next blur
/// save claim "" under the revision gxserver holds for the handed-off text, and every save failed
/// with "Two editors changed the same draft revision". It starts a fresh draft instead, which is
/// what the live handoff already does with `nextVersion`.
///
/// With nothing stored the object holds ONLY `version`, because `{ ...null, version }` has no other
/// key. A caller that expects `text` to be present would read a default it was never given.
fn entry_with_version(stored: Option<&StoredDraftRecord>) -> Value {
    let reuse = stored.and_then(|record| {
        if record.submitted || record.parked {
            return None;
        }
        record.version.clone()
    });
    let version = match reuse {
        Some(version) => json!({"draftId": version.draft_id, "revision": version.revision}),
        None => next_draft_version(),
    };
    let Some(record) = stored else {
        return json!({ "version": version });
    };
    let mut entry = Map::new();
    entry.insert("text".into(), Value::String(record.text.clone()));
    if let Some(updated_at) = record.updated_at {
        entry.insert("updatedAt".into(), Value::from(updated_at));
    }
    entry.insert("submitted".into(), Value::Bool(record.submitted));
    entry.insert("parked".into(), Value::Bool(record.parked));
    entry.insert("version".into(), version);
    Value::Object(entry)
}

/// `nextSessionChatDraftVersion()`: a fresh identity at revision 1.
///
/// The core generates no ids on purpose (it reads no random source and must cross UniFFI), so the
/// host mints them, in the same v4 shape `crypto.randomUUID()` produces.
pub(super) fn next_draft_version() -> Value {
    json!({"draftId": super::platform::uuid_v4(), "revision": 1})
}

/// `{ "<sessionKey>[#<scope>]": <value> }` for every stored record of this session.
///
/// `storedSessionChatOptionKeys` and `storedModelSelectionKeys` take exactly the keys that are the
/// session key itself or start with `<sessionKey>#`, and hand back the part after the store's own
/// prefix. The `#` scope is how one session's pills are remembered per worktree or per draft agent,
/// so a session with scopes whose unscoped row alone was read opened on another scope's options.
fn scoped_from_rows(rows: Vec<(String, String)>, session_key: &str) -> Value {
    let mut states = Map::new();
    let scoped_prefix = format!("{session_key}#");
    for (suffix, raw) in rows {
        // The scan is a prefix scan, so a sibling session whose key merely starts with this one's
        // (`p:s` against `p:s2`) would come back too. Only the key itself and its `#` scopes count.
        if suffix != session_key && !suffix.starts_with(&scoped_prefix) {
            continue;
        }
        if let Ok(value) = serde_json::from_str::<Value>(&raw) {
            states.insert(suffix, value);
        }
    }
    Value::Object(states)
}

/// A stored JSON record, or `null` when it is missing or unreadable.
fn parse(raw: Option<String>) -> Value {
    raw.and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        .unwrap_or(Value::Null)
}

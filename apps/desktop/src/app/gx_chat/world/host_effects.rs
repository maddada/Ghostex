//! Effects handled by the host, including draft operations and deferred storage writes.

use super::*;

/// A handoff's `draftSubmitted` carries what `composer('park')` minted, which is the host's.
///
/// `native-host.ts` spread the park answer into the request (`{...handoff, text, version}`), and
/// the view reads `nextVersion` out of it to start the composer's next draft. The core has no
/// random source and no view state, so both the handoff id and the next revision are made here and
/// merged on the way past.
pub(super) fn adopt_park_answer(
    world: &mut World,
    key: &str,
    mut request: HostRequest,
) -> HostRequest {
    if request.kind != ghostex_gx_chat_core::RequestKind::DraftSubmitted {
        return request;
    }
    // Every send adopts a fresh revision, which is what `composer('submitted')` answers with.
    request
        .params
        .insert("nextVersion".into(), boot::next_draft_version());
    if request.method != "handoff" {
        return request;
    }
    if let Some(park) = world.parked.remove(key) {
        request
            .params
            .insert("handoffId".into(), Value::String(park.handoff_id));
        request
            .params
            .insert("content".into(), Value::String(park.content));
        request
            .params
            .insert("draftVersion".into(), park.draft_version);
    }
    request
}

/// Performs one host-side effect and queues the event that answers it.
pub(super) fn perform(
    world: &mut World,
    key: &str,
    session_key: &str,
    effect: Effect,
    answers: &mut Vec<Event>,
    requests: &mut Vec<HostRequest>,
) {
    let now_ms = now_millis();
    match effect {
        Effect::ReadStorage { key: storage_key } => {
            let value = read_storage(world, &storage_key, now_ms);
            answers.push(Event::StorageLoaded {
                key: storage_key,
                value,
            });
        }
        // One host operation that reads several records and answers once. The COUNT of round trips
        // is part of the contract, not an optimisation, so the batch stays one answer.
        Effect::ReadStorageBatch { keys } => {
            let records = keys
                .into_iter()
                .map(|storage_key| {
                    let value = read_storage(world, &storage_key, now_ms);
                    ghostex_gx_chat_core::StorageRecord {
                        key: storage_key,
                        value,
                    }
                })
                .collect();
            answers.push(Event::StorageBatchLoaded { records });
        }
        Effect::WriteStorage {
            key: storage_key,
            value,
            durable,
        } => {
            let pending_key = (storage_key.store.clone(), storage_key.suffix.clone());
            if !durable && !is_draft_operation(&storage_key.store) {
                if let Some(event) =
                    transport::context_preference_event(&storage_key.store, value.as_deref())
                {
                    world.broadcasts.push((key.to_string(), event));
                }
                let now = Instant::now();
                let first_queued_at = world
                    .pending_writes
                    .get(&pending_key)
                    .map_or(now, |existing| existing.first_queued_at);
                let flush_at = (now + NON_DURABLE_WRITE_DEBOUNCE)
                    .min(first_queued_at + NON_DURABLE_WRITE_MAX_WAIT);
                world.pending_writes.insert(
                    pending_key,
                    PendingStorageWrite {
                        chat_key: key.to_string(),
                        session_key: session_key.to_string(),
                        storage_key: storage_key.clone(),
                        value,
                        first_queued_at,
                        flush_at,
                    },
                );
                answers.push(Event::StorageWritten {
                    key: storage_key,
                    error: None,
                });
                return;
            }
            if is_draft_operation(&storage_key.store) {
                flush_pending_writes_for(world, Some(key), now_ms);
            } else {
                world.pending_writes.remove(&pending_key);
            }
            let error = match write_storage(world, key, session_key, &storage_key, &value, now_ms) {
                Ok(()) => {
                    if let Some(event) =
                        transport::context_preference_event(&storage_key.store, value.as_deref())
                    {
                        world.broadcasts.push((key.to_string(), event));
                    }
                    None
                }
                Err(reason) => {
                    world.counters.storage_refused += 1;
                    Some(reason.to_string())
                }
            };
            answers.push(Event::StorageWritten {
                key: storage_key,
                error,
            });
        }
        // One outcome for the whole batch, because the host operation it stands for is one call.
        // The writes go out in the order given and the first refusal names the failure.
        Effect::WriteStorageBatch { writes } => {
            let mut keys = Vec::with_capacity(writes.len());
            let mut error = None;
            for write in writes {
                if is_draft_operation(&write.key.store) {
                    flush_pending_writes_for(world, Some(key), now_ms);
                } else {
                    world
                        .pending_writes
                        .remove(&(write.key.store.clone(), write.key.suffix.clone()));
                }
                if let Err(reason) =
                    write_storage(world, key, session_key, &write.key, &write.value, now_ms)
                {
                    world.counters.storage_refused += 1;
                    error.get_or_insert_with(|| reason.to_string());
                }
                keys.push(write.key);
            }
            answers.push(Event::StorageBatchWritten { keys, error });
        }
        // `composer('flush')` is `flushDraftSaves(sessionKey)`: flush any coalesced non-durable
        // writes for this chat first, then kick the outbox retry ladder if anything is still queued.
        Effect::FlushStorage { store } => {
            flush_pending_writes_for(world, Some(key), now_ms);
            let drained = outbox::pending(session_key, now_ms).is_empty();
            if !drained
                && let Some(request) = saves::next_retry_write(world, key, session_key, now_ms)
            {
                requests.push(request);
            }
            answers.push(Event::StorageWritten {
                key: ghostex_gx_chat_core::StorageKey {
                    store,
                    suffix: String::new(),
                },
                // A queued revision is a delivery the daemon has not taken yet, not a storage
                // failure: the ladder keeps trying and the send goes on, which is what the
                // TypeScript's already-resolved `flushDraftSaves` did for an empty queue.
                error: None,
            });
        }
        Effect::ReadComposerBoot { .. } => {
            flush_pending_writes_for(world, Some(key), now_ms);
            let mut errors = boot::BootReads::default();
            let mut read = boot::read(session_key, now_ms, &mut errors);
            world.counters.storage_refused += errors.errors as u64;
            // The cached record is this computer's lineup; a chat on another computer starts on
            // that computer's (or the bundled one until it pushes), never this one's.
            if let Some(identity) = world
                .store
                .get(key)
                .map(|retained| &retained.identity)
                .filter(|identity| identity.machine_id.is_some())
            {
                read.model_catalog = world
                    .transport
                    .catalog(identity)
                    .cloned()
                    .unwrap_or(Value::Null);
            }
            // Client storage answered nothing at all, which is `composer('read')` rejecting rather
            // than a profile with nothing saved. The core empties the transcript and draws
            // `{status: 'error'}`; without this arm it never starts a controller and therefore
            // never publishes again, so the pane stays blank with no explanation.
            if errors.all_refused() {
                answers.push(Event::ComposerBootFailed {
                    error: BOOT_READ_FAILURE.to_string(),
                });
                return;
            }
            // `start` in `native-host.ts` pushed `{kind: 'composerInit', method: 'restore', params:
            // result}` from the same answer. It is the ONLY path that gives the view its client id,
            // its draft id and its draft revision, so without it every save is refused with "Two
            // editors changed the same draft revision" and the composer never reports itself ready.
            requests.push(HostRequest {
                id: None,
                kind: ghostex_gx_chat_core::RequestKind::ComposerInit,
                method: "restore".to_string(),
                params: match serde_json::to_value(&read) {
                    Ok(Value::Object(params)) => params,
                    _ => serde_json::Map::new(),
                },
            });
            answers.push(Event::ComposerBootRead(Box::new(read)));
        }
        // The retained transcript cache, keyed by this chat's RETENTION key, which is what `key`
        // already is (`identity.rs`: `JSON.stringify([machineId, projectId, sessionId])`, the same
        // string `session::persistence::storage_key` builds).
        Effect::ReadRetainedSnapshot => {
            // A page box paints from its chat's copy (`boot_config`'s `retainedKey` names it too).
            let conversation = ChatIdentity::from_retention_key(key)
                .map_or_else(|| key.to_string(), |identity| identity.conversation_key());
            let value = match retained::read(&conversation, now_ms) {
                Ok(value) => value,
                Err(_) => {
                    world.counters.storage_refused += 1;
                    None
                }
            };
            answers.push(Event::RetainedSnapshotLoaded { value });
        }
        // The only writer of the record now: the app runtime's retained store that wrote it beside
        // the core until 2026-09-25 is deleted with its socket. Nothing answers the effect; a failed
        // cache write is not a failure the chat reports, and the live stream stays authoritative.
        Effect::WriteRetainedSnapshot { value } => {
            // The chat keeps its own copy; its page boxes only read it.
            let page_box = ChatIdentity::from_retention_key(key)
                .is_some_and(|identity| identity.page_box.is_some());
            if !page_box && retained::write_async(key.to_string(), value, now_ms).is_err() {
                world.counters.storage_refused += 1;
            }
        }
        Effect::Subscribe { limit, catalog } => {
            if let Some(identity) = world
                .store
                .get(key)
                .map(|retained| retained.identity.clone())
            {
                world.transport.follow(key, &identity, limit);
            }
            // `broker.ts` posted the catalog in effect with every `catalog` subscribe.
            if let Some(catalog) = catalog
                .then(|| {
                    let identity = &world.store.get(key)?.identity;
                    world.transport.catalog(identity).cloned()
                })
                .flatten()
            {
                answers.push(Event::ModelCatalogChanged { catalog });
            }
        }
        Effect::Unsubscribe => {
            if let Some(identity) = world
                .store
                .get(key)
                .map(|retained| retained.identity.clone())
            {
                world.transport.unfollow(key, &identity);
            }
        }
        Effect::Reconnect => {
            if let Some(identity) = world
                .store
                .get(key)
                .map(|retained| retained.identity.clone())
            {
                world.transport.refresh(&identity);
            }
        }
        Effect::SetTimer { delay_ms } => match delay_ms {
            Some(delay) => {
                world.wakes.insert(
                    key.to_string(),
                    Instant::now() + Duration::from_millis(delay.max(1)),
                );
            }
            None => {
                world.wakes.remove(key);
            }
        },
        effect @ (Effect::Speak { .. }
        | Effect::StopSpeaking { .. }
        | Effect::SetReadAloudAuto { .. }) => read_aloud::perform(world, key, effect),
        _ => {}
    }
}

/// One stored read, or the one store the core names that is a QUERY rather than a record.
///
/// CDXC:SessionChat 2026-11-13 WHY:
/// `composerHistory` is `composer('history')`, not a row: the suffix it arrives with is the session
/// it was asked from, and the answer is that chat's own sent log (`host_records.rs`,
/// `session_sent_contents`). Left to the catalog the read answers `unregistered`, which the core
/// reads as an empty ring. The array is OLDEST FIRST, which is what `recall_previous` walks
/// backwards from.
fn read_storage(
    world: &mut World,
    storage_key: &ghostex_gx_chat_core::StorageKey,
    now_ms: i64,
) -> Option<String> {
    if storage_key.store == ghostex_gx_chat_core::composer::storage::COMPOSER_HISTORY_STORE {
        let entries = host_records::session_sent_contents(&storage_key.suffix, now_ms);
        return serde_json::to_string(&entries).ok();
    }
    if let Some(pending) = world
        .pending_writes
        .get(&(storage_key.store.clone(), storage_key.suffix.clone()))
    {
        return pending.value.clone();
    }
    match storage::read(storage_key, now_ms) {
        Ok(value) => value,
        Err(_) => {
            world.counters.storage_refused += 1;
            None
        }
    }
}

fn is_draft_operation(store: &str) -> bool {
    use ghostex_gx_chat_core::composer::storage::{
        DRAFT_PARK_STORE, DRAFT_RECEIVE_STORE, DRAFT_SUBMITTED_STORE,
    };
    matches!(
        store,
        DRAFT_SUBMITTED_STORE | DRAFT_PARK_STORE | DRAFT_RECEIVE_STORE
    )
}

/// Flushes coalesced non-durable writes whose debounce or max-wait deadline has passed.
pub(super) fn flush_due_pending_writes(world: &mut World, now_ms: i64) {
    if world.pending_writes.is_empty() {
        return;
    }
    let now = Instant::now();
    let due_keys: Vec<(String, String)> = world
        .pending_writes
        .iter()
        .filter(|(_, write)| write.flush_at <= now)
        .map(|(k, _)| k.clone())
        .collect();
    for key in due_keys {
        if let Some(write) = world.pending_writes.remove(&key)
            && write_storage(
                world,
                &write.chat_key,
                &write.session_key,
                &write.storage_key,
                &write.value,
                now_ms,
            )
            .is_err()
        {
            world.counters.storage_refused += 1;
        }
    }
}

/// Flushes coalesced non-durable writes immediately for one chat (or all chats when `chat_key` is
/// `None`).
pub(super) fn flush_pending_writes_for(world: &mut World, chat_key: Option<&str>, now_ms: i64) {
    if world.pending_writes.is_empty() {
        return;
    }
    let keys: Vec<(String, String)> = world
        .pending_writes
        .iter()
        .filter(|(_, write)| chat_key.is_none_or(|target| write.chat_key == target))
        .map(|(k, _)| k.clone())
        .collect();
    for key in keys {
        if let Some(write) = world.pending_writes.remove(&key)
            && write_storage(
                world,
                &write.chat_key,
                &write.session_key,
                &write.storage_key,
                &write.value,
                now_ms,
            )
            .is_err()
        {
            world.counters.storage_refused += 1;
        }
    }
}

/// One stored write, or one of the three draft operations the core names as a store.
///
/// `composer('submitted')`, `composer('park')` and `composer('receive')` are conditional on what is
/// already on disk and touch records the core does not own, so they are performed here rather than
/// written through (`draft_ops.rs`). Anything else is an ordinary catalogued row.
fn write_storage(
    world: &mut World,
    key: &str,
    session_key: &str,
    storage_key: &ghostex_gx_chat_core::StorageKey,
    value: &Option<String>,
    now_ms: i64,
) -> Result<(), &'static str> {
    use ghostex_gx_chat_core::composer::storage::{
        DRAFT_PARK_STORE, DRAFT_RECEIVE_STORE, DRAFT_SUBMITTED_STORE,
    };
    let operation = matches!(
        storage_key.store.as_str(),
        DRAFT_SUBMITTED_STORE | DRAFT_PARK_STORE | DRAFT_RECEIVE_STORE
    );
    if !operation {
        return storage::write(storage_key, value.as_deref(), now_ms);
    }
    let payload: Value = value
        .as_deref()
        .and_then(|raw| serde_json::from_str(raw).ok())
        .unwrap_or(Value::Null);
    match storage_key.store.as_str() {
        DRAFT_SUBMITTED_STORE => {
            let mut refusals = 0u64;
            let settled = draft_ops::submitted(session_key, &payload, now_ms, &mut refusals);
            world.counters.storage_refused += refusals;
            settled
        }
        DRAFT_PARK_STORE => {
            let park = draft_ops::park(session_key, &payload, now_ms)?;
            world.parked.insert(key.to_string(), park);
            Ok(())
        }
        _ => draft_ops::receive(session_key, &payload, now_ms),
    }
}

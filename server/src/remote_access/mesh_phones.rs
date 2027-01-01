//! A pairing here for a phone the user let in on another of their computers
//! (`ghostex_pair_route::phones`): what an approved pairing writes, without the asking.
//!
//! CDXC:RemotePairing 2026-12-26 WHY:
//! Nobody is at this computer when it happens, so nothing here may show an administrator prompt.
//! Where Windows keeps the account's keys behind one, the phone waits for one click in Settings ›
//! Devices, and so does the key line of a phone that was taken out. The row starts with a token
//! nobody has: the phone gets its own with its device key (`/api/renewDeviceToken`).
//! SEE-ALSO: finish_pairing in pair_device.rs, connected_computers/mesh/phone_rows.rs.
use super::{
    authorized_keys::{
        append_authorized_key, keys_need_a_prompt, parse_ssh_public_key, remove_authorized_key,
        remove_authorized_key_without_prompt,
    },
    paired_devices::{
        allow_list_adding, forget_approver_key, reload_device_api_tokens,
        remove_paired_device_using, tailcat_key_held_by_another_device,
    },
    repository::{
        now_iso, PairedDeviceStatus, RemotePairedDeviceRecord, RemotePairingRepository,
        StoredDeviceKey,
    },
};
use crate::{
    auth::{hash_device_api_token, mint_device_api_token, DeviceApiTokens},
    paths::GxserverPaths,
    security::{now_ms, Principal, SecurityState},
    tailcat::{with_tailcat_state, TailcatRuntime},
};
use anyhow::{Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use ghostex_gx_protocol::{
    approval::{ApproverKey, ApproverPresence},
    pairing::DEVICE_KEY_ALGORITHM,
};
use ghostex_pair_route::phones::Card;
use rusqlite::Connection;

#[derive(Clone)]
pub(crate) struct Tools {
    pub(crate) paths: GxserverPaths,
    pub(crate) tailcat: TailcatRuntime,
    pub(crate) tokens: DeviceApiTokens,
    pub(crate) security: SecurityState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Added {
    Ready,
    /// Windows asks for an administrator first.
    NeedsPrompt,
}

/// Lets the phone with `card` in under `id`. `prompt`: its owner is here and asked for it.
pub(crate) fn add(
    tools: &Tools,
    db: &Connection,
    id: &str,
    card: &Card,
    prompt: bool,
) -> Result<Added> {
    let repository = RemotePairingRepository::new(db);
    let key = parse_ssh_public_key(&card.ssh_key)?;
    if let Some(existing) = repository.find_device(id)? {
        add_easy_key(tools, db, id, card)?;
        backfill_approver_key(tools, db, &existing, card)?;
        return Ok(Added::Ready);
    }
    if !prompt && keys_need_a_prompt()? {
        return Ok(Added::NeedsPrompt);
    }
    anyhow::ensure!(
        !super::windows_account::this_account_is_entra_id(),
        "{}",
        super::windows_account::ENTRA_ID_PHONE_REFUSAL
    );
    let device_key = STANDARD
        .decode(&card.device_key)
        .context("Invalid phone details.")?;
    // A line left over from an earlier try would stay when this pairing goes.
    remove_authorized_key_without_prompt(id)?;
    let approver_key = prepared_approver_key(id, card);
    let now = now_iso();
    repository.insert_device(&RemotePairedDeviceRecord {
        id: id.to_owned(),
        name: card.name.clone(),
        platform: card.platform.clone(),
        ssh_key_fingerprint: key.fingerprint(),
        tailcat_client_key: None,
        api_token_hash: Some(hash_device_api_token(&mint_device_api_token())),
        paired_at: now.clone(),
        last_seen_at: None,
        status: PairedDeviceStatus::Paired,
        device_key: Some(StoredDeviceKey {
            algorithm: DEVICE_KEY_ALGORITHM.to_owned(),
            public_key: card.device_key.clone(),
            key_id: crate::security::approver_key_id(&device_key),
        }),
        // Over already, so only the phone's device key gets a working one.
        api_token_expires_at: Some(now),
        approver_key_id: approver_key.as_ref().map(|k| k.key_id.clone()),
        legacy_key_line_removed: false,
    })?;
    if let Err(error) = append_authorized_key(&key, id, &card.name) {
        repository.remove_device(id)?;
        return Err(error);
    }
    add_easy_key(tools, db, id, card)?;
    if let Some(approver_key) = approver_key {
        add_approver_key(tools, approver_key);
    }
    reload_device_api_tokens(db, &tools.tokens)?;
    // A phone keeps the door from now on, as after a pairing (`finish_pairing`).
    tools.security.note_owner_device(now_ms());
    Ok(Added::Ready)
}

/// The phone's Easy Connect key goes on this computer's list while its owner has Easy Connect on
/// here, also when that is later (CDXC:RemotePairing 2026-12-26 in tailcat/status.rs).
fn add_easy_key(tools: &Tools, db: &Connection, id: &str, card: &Card) -> Result<()> {
    let repository = RemotePairingRepository::new(db);
    let has = |device: &RemotePairedDeviceRecord| device.tailcat_client_key == card.easy_key;
    let Some(client_key) = card.easy_key.as_deref() else {
        return Ok(());
    };
    if repository.find_device(id)?.as_ref().is_none_or(has)
        || !crate::tailcat::easy_connect_turned_on(db)?
    {
        return Ok(());
    }
    with_tailcat_state(&tools.paths, db, Some(&tools.tailcat), |state| {
        if state.enabled
            && tailcat_key_held_by_another_device(db, client_key, &card.device_key)?.is_none()
        {
            repository.set_tailcat_client_key(id, client_key)?;
            state.allowed_client_keys = allow_list_adding(&state.allowed_client_keys, client_key);
        }
        Ok(())
    })
}

/// Validates the phone's approver key from `card` and computes its canonical `key_id`, so both the
/// SQLite row (`approver_key_id`) and `security.approver_keys` hold the same key.
fn prepared_approver_key(id: &str, card: &Card) -> Option<ApproverKey> {
    let with = card.approver_key.as_ref()?;
    let algorithm = serde_json::from_value(serde_json::json!(with.algorithm)).ok()?;
    crate::security::ApproverKeys::default()
        .insert(ApproverKey {
            key_id: String::new(),
            device_id: id.to_owned(),
            label: card.name.clone(),
            platform: card.platform.clone(),
            algorithm,
            public_key: with.public_key.trim().to_string(),
            presence: ApproverPresence::Biometric,
            added_at_ms: 0,
        })
        .ok()
}

/// Backfills `approver_key_id` for a mesh-paired phone added before #3038 persisted it on the
/// SQLite row. Only binds when the row is an active `Paired` mesh row (`is_row`) with no existing
/// `approver_key_id` and the exact same proven `device_key.public_key` as the signed mesh `card`.
pub(crate) fn backfill_approver_key(
    tools: &Tools,
    db: &Connection,
    existing: &RemotePairedDeviceRecord,
    card: &Card,
) -> Result<bool> {
    if !ghostex_pair_route::phones::is_row(&existing.id)
        || existing.status != PairedDeviceStatus::Paired
        || existing.approver_key_id.is_some()
    {
        return Ok(false);
    }
    let same_device_key = existing
        .device_key
        .as_ref()
        .is_some_and(|stored| stored.public_key == card.device_key);
    if !same_device_key {
        return Ok(false);
    }
    let Some(approver_key) = prepared_approver_key(&existing.id, card) else {
        return Ok(false);
    };
    if let Some(stored) = tools.security.approver_keys.get(&approver_key.key_id) {
        if matches!(
            stored.presence,
            ApproverPresence::NoPrompt | ApproverPresence::Other(_)
        ) {
            return Ok(false);
        }
    } else {
        add_approver_key(tools, approver_key.clone());
    }
    RemotePairingRepository::new(db).set_approver_key_id(&existing.id, &approver_key.key_id)
}

/// What the phone approves with, unless this computer knows that key from a pairing of its own.
fn add_approver_key(tools: &Tools, key: ApproverKey) {
    let known = tools.security.approver_keys.list();
    if known
        .iter()
        .any(|existing| existing.public_key == key.public_key)
    {
        return;
    }
    let _ = tools.security.add_approver_key(key, now_ms());
}

/// Ends the pairing `id`: its token, keys and approvals at once. `line_left` hears of a key line
/// that is still there, because Windows asks for an administrator first or its file refused.
pub(crate) fn remove(
    tools: &Tools,
    db: &Connection,
    id: &str,
    line_left: impl FnOnce(&str) -> Result<()>,
) -> Result<()> {
    let removed =
        remove_paired_device_using(&tools.paths, db, &tools.tailcat, &tools.tokens, id, |id| {
            match remove_authorized_key_without_prompt(id) {
                Ok(Some(removed)) => return Ok(removed),
                Ok(None) => {}
                Err(error) => {
                    eprintln!("[gxserver] could not take a phone's SSH key away yet: {error:#}");
                }
            }
            // Before the pairing goes, which is all that still names the line. The rest of what it
            // had ends in any case.
            if let Err(error) = line_left(id) {
                eprintln!("[gxserver] could not remember a phone's SSH key: {error:#}");
            }
            Ok(false)
        })?;
    if let Some(device) = removed {
        forget_approver_key(&tools.security, &device, &Principal::Anonymous);
        tools
            .security
            .retire_trusted_manager_keys_for_device_ids(&device.id);
    }
    Ok(())
}

/// Takes away the key line [`remove`] left. The owner is here and asked for it.
pub(crate) fn remove_line(id: &str) -> Result<()> {
    remove_authorized_key(id).map(|_| ())
}

/// The same with nobody here to ask. Returns whether it is gone.
pub(crate) fn remove_line_without_prompt(id: &str) -> bool {
    remove_authorized_key_without_prompt(id).is_ok_and(|removed| removed.is_some())
}

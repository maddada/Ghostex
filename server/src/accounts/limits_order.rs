//! The order the user arranged Usage > Limits' cards in, kept on this computer so every client of
//! it (the app here, the web build, a phone, another computer's app) shows the same order.
//!
//! CDXC:AgentProviders 2026-12-08 DECISION:
//! User, on the Limits cards: "allow people to rearrange them and this needs to be saved on main
//! machine and shared with others". The order lives in the accounts registry (`limitsOrder`, a list
//! of card keys from gx-chat-core's `limits_card_key`), `list` and `titlebar` answer it, and
//! `setLimitsOrder` saves a client's new order. A client sends the cards it shows; the keys it does
//! not show (another computer's accounts, which only some clients list) keep their place after
//! them, so a phone that sees one computer never drops the order of the rest.
//! SEE-ALSO: packages/gx-chat-core/src/menus/limits_cards.rs (`limits_cards_in_order`, the order
//! it is drawn in), apps/desktop/src/app/window/usage_window/limits_drag.rs and
//! apps/mobile/app/src/usage/ (the drag that saves it).

use serde_json::{Map, Value};

use super::model::Registry;
use crate::domain::DomainStateError;

/// Keys kept at most, and the longest key: far above any account list, small enough that a bad
/// client can't grow the registry.
const MOST_KEYS: usize = 400;
const LONGEST_KEY: usize = 512;

/// `setLimitsOrder`: `order` is the cards the client shows, in their new order.
pub(crate) fn set(
    registry: &mut Registry,
    params: &Map<String, Value>,
) -> Result<(), DomainStateError> {
    let shown = params
        .get("order")
        .and_then(Value::as_array)
        .ok_or_else(|| DomainStateError::bad_request("Send the cards' new order."))?;
    let mut shown_keys = Vec::with_capacity(shown.len());
    for key in shown {
        let key = key
            .as_str()
            .map(str::trim)
            .filter(|key| !key.is_empty() && key.len() <= LONGEST_KEY)
            .ok_or_else(|| DomainStateError::bad_request("A card in the new order has no name."))?;
        shown_keys.push(key.to_string());
    }
    registry.limits_order = merged(&registry.limits_order, &shown_keys);
    Ok(())
}

/// `shown` in its order, then the saved keys it leaves out in theirs, each once.
fn merged(saved: &[String], shown: &[String]) -> Vec<String> {
    let mut order: Vec<String> = Vec::with_capacity(saved.len() + shown.len());
    for key in shown.iter().chain(saved) {
        if !order.contains(key) {
            order.push(key.clone());
        }
    }
    order.truncate(MOST_KEYS);
    order
}

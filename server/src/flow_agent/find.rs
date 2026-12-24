//! What fits the lane somebody is about to make, for the New lane box.

use std::collections::HashSet;

use ghostex_gx_core::flow_lanes::{FlowFind, FlowFindAsk};
use serde_json::{json, Value};

use crate::domain::DomainStateError;
use crate::server::AppState;

use super::file::open;
use super::lists::read_lanes;
use super::model::{ask, room, ALL_LANES_CHARS};
use super::organizer::blocking;

/// `within` keeps it to these lanes, the ones of the Space the lane is made in.
pub(super) async fn find(
    state: &AppState,
    name: String,
    within: Option<HashSet<String>>,
) -> Result<Value, String> {
    let question = blocking(state, move |state| {
        let db = open(state)?;
        let lanes = read_lanes(state, &db)?;
        let chars = room(state, ALL_LANES_CHARS).map_err(DomainStateError::bad_request)?;
        Ok(FlowFindAsk::new(&lanes.list, within.as_ref(), &name, chars))
    })
    .await?;
    let finds: Vec<FlowFind> = match question {
        Some(question) => question.read(&ask(state, &question.prompt, "Flow: a new lane").await?),
        None => Vec::new(),
    };
    Ok(json!({ "finds": finds }))
}

//! CDXC:RemotePairing 2026-12-20 DECISION: Q2061. The computer managing both
//! endpoints can approve one named pair. The agents' switch is a separate click.
//! No pairing, grant or SSH change on discovery. Older computers keep Link computers.
use super::*;
use crate::app::{gx_store::gx_rpc_with_timeout, model::GpuiRemoteGxserverRequestTarget};
use std::time::Duration;

#[derive(Default)]
pub(super) struct Panel {
    busy: bool,
    refreshing: bool,
    rows: Vec<Value>,
    pending_removals: bool,
    local_server_id: Option<String>,
    endpoint_states: std::collections::BTreeMap<Vec<u8>, Vec<(String, Option<bool>)>>,
    notice: String,
    loaded: bool,
}
type Target = Option<GpuiRemoteGxserverRequestTarget>;
const UPDATE: &str =
    "Update Ghostex on all three computers to use direct connections with a backup.";

fn pair_id_bytes(value: &Value) -> Option<Vec<u8>> {
    value
        .as_array()?
        .iter()
        .map(|n| n.as_u64().and_then(|v| u8::try_from(v).ok()))
        .collect()
}

fn hub_access_status_label(states: &[(String, Option<bool>)]) -> String {
    let [a, b] = states else {
        return "Agent access · Checking endpoints…".into();
    };
    match (a.1, b.1) {
        (Some(true), Some(true)) => "Agent access · On (both computers)".into(),
        (Some(false), Some(false)) => "Agent access · Off (both computers)".into(),
        (Some(true), Some(false)) => {
            format!("Agent access · Off (on on {} only — both must be on)", a.0)
        }
        (Some(false), Some(true)) => {
            format!("Agent access · Off (on on {} only — both must be on)", b.0)
        }
        (Some(false), None) => {
            format!("Agent access · Off ({} is off; {} offline)", a.0, b.0)
        }
        (None, Some(false)) => {
            format!("Agent access · Off ({} is off; {} offline)", b.0, a.0)
        }
        (Some(true), None) => {
            format!("Agent access · Unknown ({} is on; {} offline)", a.0, b.0)
        }
        (None, Some(true)) => {
            format!("Agent access · Unknown ({} is on; {} offline)", b.0, a.0)
        }
        (None, None) => "Agent access · Unknown (reconnect both computers to check)".into(),
    }
}

async fn fetch_hub_endpoint_states(
    rows: &[Value],
    targets: Vec<(String, GpuiRemoteGxserverRequestTarget)>,
) -> std::collections::BTreeMap<Vec<u8>, Vec<(String, Option<bool>)>> {
    let mut needed = std::collections::BTreeSet::new();
    for row in rows {
        if row["other"].is_string() {
            continue;
        }
        for sid in row["servers"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            needed.insert(sid.to_owned());
        }
    }
    let mut remote_lists: std::collections::BTreeMap<String, Vec<Value>> =
        std::collections::BTreeMap::new();
    for sid in needed {
        if let Some((_, target)) = targets.iter().find(|(t_sid, _)| t_sid == &sid) {
            if let Ok(listed) = call(Some(target.clone()), json!({"action":"list"})).await {
                let remote_rows = listed["pairs"].as_array().cloned().unwrap_or_default();
                remote_lists.insert(sid, remote_rows);
            }
        }
    }
    let mut out = std::collections::BTreeMap::new();
    for row in rows {
        if row["other"].is_string() {
            continue;
        }
        let Some(id_bytes) = pair_id_bytes(&row["id"]) else {
            continue;
        };
        let names = row["names"].as_array().cloned().unwrap_or_default();
        let servers = row["servers"].as_array().cloned().unwrap_or_default();
        let mut pair_states = Vec::new();
        for i in 0..2 {
            let name = names
                .get(i)
                .and_then(Value::as_str)
                .unwrap_or("Computer")
                .to_owned();
            let sid = servers.get(i).and_then(Value::as_str).unwrap_or_default();
            let enabled = remote_lists.get(sid).and_then(|list| {
                list.iter()
                    .find(|r| pair_id_bytes(&r["id"]).as_deref() == Some(id_bytes.as_slice()))
                    .map(|r| r["enabled"] == true)
            });
            pair_states.push((name, enabled));
        }
        out.insert(id_bytes, pair_states);
    }
    out
}

async fn call(target: Target, mut params: Value) -> Result<Value, String> {
    params["version"] = json!(1);
    let reply = gx_rpc_with_timeout(
        target,
        "/api/approvedComputerPair",
        params,
        Duration::from_secs(20),
    )
    .await
    .map_err(|e| {
        if e.code.as_deref() == Some("notFound")
            || crate::app::link_computers::is_unknown_route(&e.message)
        {
            UPDATE.into()
        } else {
            e.message
        }
    })?;
    if reply["version"] != 1 {
        return Err(UPDATE.into());
    }
    Ok(reply)
}

// The desktop holds the owner sessions. gxserver retains the work until
// each exact approval has been removed, including across restarts.
async fn list_and_retry(
    targets: &[(String, GpuiRemoteGxserverRequestTarget)],
    background: bool,
) -> Result<Value, String> {
    let list = json!({"action":"list","background":background});
    let listed = call(None, list.clone()).await?;
    let changed = retry_pending(&listed, background, async |sid, params| {
        let target = match sid {
            Some(server) => Some(
                targets
                    .iter()
                    .find(|(id, _)| id == &server)
                    .ok_or_else(|| "Computer offline.".to_owned())?
                    .1
                    .clone(),
            ),
            None => None,
        };
        call(target, params).await
    })
    .await?;
    if changed {
        call(None, list).await
    } else {
        Ok(listed)
    }
}

async fn retry_pending(
    listed: &Value,
    background: bool,
    mut send: impl AsyncFnMut(Option<String>, Value) -> Result<Value, String>,
) -> Result<bool, String> {
    let mut changed = false;
    // One endpoint retiring its key closes both directions. Quietly clean
    // up a stale row on the second computer if it ever reconnects.
    for item in ["pendingRemovals", "cleanupRemovals"]
        .into_iter()
        .flat_map(|key| listed[key].as_array().into_iter().flatten())
    {
        let Some(servers) = item["servers"].as_array() else {
            continue;
        };
        for sid in servers {
            let Some(server) = sid.as_str() else { continue };
            let params = json!({"action":"remove","expected":sid,"id":item["id"],
                "removingHub":listed["serverId"],"background":background});
            let Ok(reply) = send(Some(server.to_owned()), params).await else {
                continue;
            };
            changed = true;
            // A signed peer acknowledgement also covers a deleted computer
            // whose owner tunnel has already been torn down.
            for confirmed in servers {
                if confirmed == sid || reply["peerNotified"] == true {
                    send(
                        None,
                        json!({"action":"confirmRemoval","expected":listed["serverId"],
                        "id":item["id"],"server":confirmed,"background":background}),
                    )
                    .await?;
                }
            }
            if reply["peerNotified"] == true {
                break;
            }
        }
    }
    Ok(changed)
}

fn has_pending_removals(list: &Value) -> bool {
    list["pendingRemovals"]
        .as_array()
        .is_some_and(|rows| !rows.is_empty())
}

#[derive(Clone)]
struct Participant {
    server: String,
    target: Target,
}

impl Participant {
    async fn request(&self, mut params: Value) -> Result<Value, String> {
        params["expected"] = json!(self.server);
        call(self.target.clone(), params).await
    }
}

#[derive(Clone)]
enum Operation {
    List,
    Allow([Participant; 3]),
    RemoveBackup(Participant, Value),
    Change(Vec<Participant>, Value, Option<bool>),
}

async fn change(ends: &[Participant], id: &Value, access: Option<bool>) -> Result<(), String> {
    let mut error = None;
    for end in ends {
        let action = if access.is_some() { "access" } else { "remove" };
        if let Err(e) = end
            .request(json!({"action":action,"id":id,"enabled":access}))
            .await
        {
            error = Some(e);
        }
    }
    if let Some(e) = error {
        return Err(e);
    }
    Ok(())
}

async fn run(op: Operation) -> Result<String, String> {
    match op {
        Operation::List => Ok("".into()),
        Operation::RemoveBackup(end, id) => {
            let reply = end
                .request(json!({"action":"removeBackup","id":id}))
                .await?;
            if reply.get("peerNotified").is_none() {
                return Ok("Backup stopped on this computer. Only the direct link remains.".into());
            }
            if reply["peerNotified"] == false || reply["hubNotified"] == false {
                return Ok("Backup removed here. Reconnect any offline computer to remove its backup entry too.".into());
            }
            Ok("Backup removed on all computers. Only the direct link remains.".into())
        }
        Operation::Change(ends, id, access) => {
            if access.is_none() {
                // Save the removal on the main computer before trying either
                // endpoint. A peer notification can retire the relay first.
                let local = ends
                    .iter()
                    .find(|end| end.target.is_none())
                    .ok_or_else(|| "Check this computer in Devices.".to_owned())?;
                let reply = local.request(json!({"action":"remove","id":id})).await?;
                if reply.get("peerNotified").is_none() {
                    return Ok("Backup stopped on this computer.".into());
                }
                if reply["peerNotified"] == false || reply["hubNotified"] == false {
                    return Ok("Pair removed here. Check Approved pairs on the offline computer when it reconnects.".into());
                }
                return Ok("Pair removed on both endpoints and the backup computer.".into());
            }
            if let Err(error) = change(&ends, &id, access).await {
                if access == Some(true) && ends.len() > 1 {
                    let _ = change(&ends, &id, Some(false)).await;
                }
                return Err(format!("{error} Check Approved pairs on both computers."));
            }
            Ok(match access {
                Some(true) if ends.len() > 1 => "Agent access is on for both computers.",
                Some(true) => "Agent access is on here. The other computer must also allow it.",
                Some(false) => "Agent access off. Both directions are blocked.",
                None => "Pair removed. Its direct and backup paths are closed.",
            }
            .into())
        }
        Operation::Allow(ends) => {
            let targets = ends
                .iter()
                .filter_map(|end| Some((end.server.clone(), end.target.clone()?)))
                .collect::<Vec<_>>();
            // Deliver any earlier removal before prepare issues fresh keys.
            // Other pairs with a shared endpoint do not block this approval.
            list_and_retry(&targets, false).await?;
            let mut prepared = vec![];
            for end in &ends {
                let reply = end.request(json!({"action":"prepare"})).await?;
                if reply["end"]["serverId"] != end.server {
                    return Err("A computer changed. Check Devices again.".into());
                }
                prepared.push(reply);
            }
            let id = &prepared[2]["nonce"];
            let entry = json!({"pair":{"id":id,"ends":[prepared[0]["end"],prepared[1]["end"]],"hub":prepared[2]["end"]["address"]},
                "hub_id":ends[2].server,"hub_name":prepared[2]["end"]["name"],"enabled":false});
            let allow = async {
                // Verify on the main computer first so both saved computers and their
                // known identities are checked before either endpoint stores a key.
                for end in [&ends[2], &ends[0], &ends[1]] {
                    let reply = end
                        .request(json!({"action":"allow","id":id,"entry":entry}))
                        .await?;
                    if reply["enabled"] != false {
                        return Err("Couldn’t confirm Agent access is off. Update Ghostex on all three computers and try again.".to_string());
                    }
                }
                Ok::<_, String>(())
            }
            .await;
            if let Err(error) = allow {
                if change(
                    &[ends[2].clone(), ends[0].clone(), ends[1].clone()],
                    id,
                    None,
                )
                .await
                .is_err()
                {
                    return Err(format!(
                        "{error} Open Approved pairs on each computer to check for an unfinished link."
                    ));
                }
                return Err(error);
            }
            Ok("Approved both ways. Agent access is off until you turn it on.".into())
        }
    }
}

impl GhostexGpuiApp {
    /// Removes approved pairs on this computer and any reachable endpoints when a saved
    /// computer is deleted from `remoteMachines` (before its tunnel is torn down).
    pub(crate) fn sync_gpui_removed_remote_machine_pairs_after_settings_save(
        &mut self,
        previous_settings: &serde_json::Map<String, Value>,
        next_settings: &serde_json::Map<String, Value>,
        cx: &mut Context<Self>,
    ) {
        let removed_ids = gpui_removed_remote_machine_ids(previous_settings, next_settings);
        if removed_ids.is_empty() {
            return;
        }
        let removed_servers: Vec<String> = removed_ids
            .iter()
            .filter_map(|mid| {
                crate::app::remote_conn::connected_computers::gpui_remote_machine_server_id(mid)
                    .or_else(|| crate::app::owner_security::re_added::first_server_id(mid))
            })
            .collect();
        let targets = self.collect_pair_remote_targets();
        let local_server = crate::app::helpers::gpui_local_gxserver_server_id().unwrap_or_default();
        cx.spawn(async move |_this, _cx| {
            let Ok(listed) = call(None, json!({"action":"list"})).await else {
                return;
            };
            let local_server = listed["serverId"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .unwrap_or(local_server);
            let rows = listed["pairs"].as_array().cloned().unwrap_or_default();
            for row in rows {
                let id = &row["id"];
                if row["other"].is_string() {
                    let other = row["other"].as_str().unwrap_or_default();
                    let hub_id = row["hubId"].as_str().unwrap_or_default();
                    if removed_servers.iter().any(|s| s == other) {
                        let _ = call(
                            None,
                            json!({"action":"remove","id":id,"expected":local_server}),
                        )
                        .await;
                    } else if removed_servers.iter().any(|s| s == hub_id) {
                        let _ = call(
                            None,
                            json!({"action":"removeBackup","id":id,"expected":local_server}),
                        )
                        .await;
                    }
                } else {
                    let servers = row["servers"].as_array().cloned().unwrap_or_default();
                    if !servers.iter().any(|s| {
                        s.as_str()
                            .is_some_and(|sid| removed_servers.iter().any(|r| r == sid))
                    }) {
                        continue;
                    }
                    let hub_id = row["hubId"].as_str().unwrap_or(local_server.as_str());
                    let _ = call(None, json!({"action":"remove","id":id,"expected":hub_id})).await;
                }
            }
            let _ = list_and_retry(&targets, true).await;
        })
        .detach();
    }

    pub(crate) fn retry_pair_removals_on_registration(&self, cx: &mut Context<Self>) {
        let targets = self.collect_pair_remote_targets();
        cx.spawn(async move |_, _| {
            let _ = list_and_retry(&targets, true).await;
        })
        .detach();
    }

    fn collect_pair_remote_targets(&self) -> Vec<(String, GpuiRemoteGxserverRequestTarget)> {
        let mut targets: Vec<(String, GpuiRemoteGxserverRequestTarget)> = self
            .remote_gxserver_connections
            .iter()
            .filter_map(|(mid, conn)| {
                let sid =
                    crate::app::remote_conn::connected_computers::gpui_remote_machine_server_id(
                        mid,
                    )
                    .or_else(|| crate::app::owner_security::re_added::first_server_id(mid))?;
                Some((sid, conn.request_target()))
            })
            .collect();
        let c = &self.native_sidebar.checks;
        for p in computers(c) {
            if local_id(&p.id) {
                continue;
            }
            if let (Some(sid), Some(Some(target))) =
                (server_id(c, &p.id), self.link_pair_target(&p.id))
            {
                if !targets.iter().any(|(existing, _)| existing == sid) {
                    targets.push((sid.to_owned(), target));
                }
            }
        }
        targets
    }

    pub(super) fn refresh_approved_pairs_quietly(&mut self, cx: &mut Context<Self>) {
        let panel = &mut self.native_sidebar.checks.pairs;
        if panel.busy || panel.refreshing {
            return;
        }
        panel.refreshing = true;
        let targets = self.collect_pair_remote_targets();
        cx.spawn(async move |this, cx| {
            let listed = list_and_retry(&targets, true).await;
            let parsed_rows = listed
                .as_ref()
                .ok()
                .and_then(|r| r["pairs"].as_array())
                .cloned()
                .unwrap_or_default();
            let local_sid = listed
                .as_ref()
                .ok()
                .and_then(|r| r["serverId"].as_str())
                .map(str::to_owned);
            let endpoint_states = if listed.is_ok() {
                fetch_hub_endpoint_states(&parsed_rows, targets).await
            } else {
                Default::default()
            };
            let _ = this.update(cx, |app, cx| {
                let panel = &mut app.native_sidebar.checks.pairs;
                panel.refreshing = false;
                if listed.is_ok() {
                    panel.pending_removals = listed.as_ref().is_ok_and(has_pending_removals);
                    panel.loaded = true;
                    panel.rows = parsed_rows;
                    if local_sid.is_some() {
                        panel.local_server_id = local_sid;
                    }
                    panel.endpoint_states = endpoint_states;
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn pair_action(&mut self, op: Operation, cx: &mut Context<Self>) {
        let panel = &mut self.native_sidebar.checks.pairs;
        if panel.busy {
            return;
        }
        panel.busy = true;
        let targets = self.collect_pair_remote_targets();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = run(op).await;
            let rows = list_and_retry(&targets, false).await;
            let parsed_rows = rows
                .as_ref()
                .ok()
                .and_then(|r| r["pairs"].as_array())
                .cloned()
                .unwrap_or_default();
            let local_sid = rows
                .as_ref()
                .ok()
                .and_then(|r| r["serverId"].as_str())
                .map(str::to_owned);
            let endpoint_states = if rows.is_ok() {
                fetch_hub_endpoint_states(&parsed_rows, targets).await
            } else {
                Default::default()
            };
            let _ = this.update(cx, |app, cx| {
                let panel = &mut app.native_sidebar.checks.pairs;
                panel.busy = false;
                panel.refreshing = false;
                panel.pending_removals = rows.as_ref().is_ok_and(has_pending_removals);
                panel.loaded = rows.is_ok();
                panel.rows = parsed_rows;
                if local_sid.is_some() {
                    panel.local_server_id = local_sid;
                }
                panel.endpoint_states = endpoint_states;
                panel.notice = match (result, rows) {
                    (Err(e), _) | (_, Err(e)) => e,
                    (Ok(msg), _) => msg,
                };
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn approved_pair_panel(&self, c: &Checks, cx: &mut Context<Self>) -> AnyElement {
        let panel = &c.pairs;
        let mut body = v_flex().w_full().gap(px(8.));
        if panel.busy {
            return body
                .child(muted("Checking computer permissions…"))
                .into_any_element();
        }
        let local = ghostex_gx_core::LOCAL_MACHINE_ID;
        let local_fallback = crate::app::helpers::gpui_local_gxserver_server_id();
        let hub = server_id(c, local)
            .or(panel.local_server_id.as_deref())
            .or(local_fallback.as_deref())
            .unwrap_or_default();
        let pc = computers(c);
        let participant = |id: &str| {
            Some(Participant {
                server: server_id(c, id)?.to_owned(),
                target: self.link_pair_target(id)?,
            })
        };
        let mut index = 9700;
        let mut press = |label, look, op: Operation| {
            index += 1;
            button(label, index, look, None)
                .on_click(cx.listener(move |app, _, _, cx| app.pair_action(op.clone(), cx)))
        };
        body = body.child(h_flex().child(press(
            if panel.loaded {
                "Refresh approved pairs"
            } else {
                "Approved pairs"
            },
            Look::Secondary,
            Operation::List,
        )));
        if !panel.notice.is_empty() {
            body = body.child(muted(panel.notice.clone()))
        }
        if panel.pending_removals {
            body = body.child(muted("Pair removal pending. A direct link may still work until a computer reconnects. Ghostex will retry automatically."));
        }
        if !panel.loaded && panel.refreshing {
            body = body.child(muted("Loading approved pairs…"));
        } else if panel.loaded && panel.rows.is_empty() {
            body = body.child(muted("No approved pairs on this computer."));
        }
        for row in &panel.rows {
            let server = if row["other"].is_string() {
                hub
            } else {
                row["hubId"].as_str().unwrap_or(hub)
            };
            let id = &row["id"];
            let mut actions = h_flex().flex_wrap().gap(px(8.));
            let mut ends = vec![];
            let access_status = if row["other"].is_string() {
                ends.push(Participant {
                    server: server.into(),
                    target: None,
                });
                if row["backupRemoved"] != true {
                    actions = actions.child(press(
                        "Remove backup",
                        Look::Secondary,
                        Operation::RemoveBackup(ends[0].clone(), id.clone()),
                    ));
                }
                let enabled = row["enabled"] == true;
                actions = actions.child(press(
                    if enabled {
                        "Agent access on · Turn off"
                    } else {
                        "Agent access off · Turn on"
                    },
                    Look::Secondary,
                    Operation::Change(ends.clone(), id.clone(), Some(!enabled)),
                ));
                if enabled {
                    "Agent access · On on this computer (other computer must also be on)".to_owned()
                } else {
                    "Agent access · Off on this computer".to_owned()
                }
            } else {
                for key in row["servers"].as_array().into_iter().flatten() {
                    if let Some(p) = pc
                        .iter()
                        .filter_map(|p| participant(&p.id))
                        .find(|p| key == &p.server)
                    {
                        ends.push(p)
                    }
                }
                if ends.len() == 2 {
                    actions = actions
                        .child(press(
                            "Turn Agent access on",
                            Look::Secondary,
                            Operation::Change(ends.clone(), id.clone(), Some(true)),
                        ))
                        .child(press(
                            "Turn Agent access off",
                            Look::Secondary,
                            Operation::Change(ends.clone(), id.clone(), Some(false)),
                        ));
                }
                let hub_participant = Participant {
                    server: server.into(),
                    target: None,
                };
                actions = actions.child(press(
                    "Remove backup",
                    Look::Secondary,
                    Operation::RemoveBackup(hub_participant.clone(), id.clone()),
                ));
                ends.push(hub_participant);
                pair_id_bytes(id)
                    .and_then(|bytes| panel.endpoint_states.get(&bytes))
                    .map(|states| hub_access_status_label(states))
                    .unwrap_or_else(|| "Agent access · Refresh to check endpoints".into())
            };
            let label = format!(
                "{} ↔ {} · {}",
                row["names"][0].as_str().unwrap_or_default(),
                row["names"][1].as_str().unwrap_or_default(),
                if row["backupRemoved"] == true {
                    "Direct only".into()
                } else {
                    format!("Backup via {}", text(row, "hub"))
                }
            );
            body = body.child(muted(label))
                .child(muted(access_status))
                .child(muted("Remove pair closes both paths. If this pair is off, removing it can restore agent access through a separately approved connection. Turn off Agent access in Saved computers to block those links too."));
            if row["other"].is_string()
                && let Some(saved) = pc
                    .iter()
                    .find(|p| server_id(c, &p.id) == row["other"].as_str())
            {
                body = body.child(muted(format!("{} will stay saved separately.", saved.name)));
            }
            // Always offer Remove pair on Hub too (even when endpoints are offline) so the
            // owner can always stop relaying and drop the local entry immediately.
            actions = actions.child(press(
                "Remove pair",
                Look::Danger,
                Operation::Change(ends.clone(), id.clone(), None),
            ));
            if !row["other"].is_string() && ends.len() < 3 {
                body = body.child(muted("Backup stops immediately. Ghostex retries direct link removal when a computer reconnects."));
            }
            body = body.child(actions);
        }
        // A manager sees the suggestion as soon as it knows both endpoints.
        // For larger sets use the existing pair picker, never a guessed pair.
        let remotes = pc.iter().filter(|p| !local_id(&p.id)).collect::<Vec<_>>();
        let suggested = match remotes.as_slice() {
            [a, b] => Some((a.id.clone(), b.id.clone())),
            _ => None,
        };
        if c.pair.is_none() && remotes.len() > 2 {
            body=body.child(muted("Select two other computers on the map to offer a direct link with this computer as backup."));
        }
        if let Some((a, b)) = c.pair.as_ref().or(suggested.as_ref())
            && a != b
            && !local_id(a)
            && !local_id(b)
        {
            let ids = [a.as_str(), b.as_str(), local];
            let ready = ids.iter().all(|id| report(c, id).is_some());
            if !ready {
                body = body
                    .child(muted("Check the three computers before approving a link."))
                    .child(h_flex().child(
                        button("Check connections", 9901, Look::Secondary, None).on_click(
                            cx.listener(|app, _, _, cx| app.request_device_checks(true, cx)),
                        ),
                    ));
            } else if ids
                .iter()
                .any(|id| report(c, id).is_none_or(|r| r["pairVersion"] != 1))
            {
                body = body.child(muted(UPDATE));
            } else if let (Some(left), Some(right), Some(main)) =
                (participant(a), participant(b), participant(local))
            {
                let exists = panel.rows.iter().any(|row| {
                    row["servers"].as_array().is_some_and(|v| {
                        v.iter().any(|s| s == &left.server) && v.iter().any(|s| s == &right.server)
                    })
                });
                if !exists {
                    let name = |id: &str| {
                        pc.iter()
                            .find(|p| p.id == id)
                            .map(|p| p.name.clone())
                            .unwrap_or_default()
                    };
                    let label = format!(
                        "Locked · Allow {} and {} to connect both ways?",
                        name(a),
                        name(b)
                    );
                    let detail = format!(
                        "Try direct first, then use {} as backup. All three need Tailscale.",
                        name(local)
                    );
                    body=body.child(v_flex().gap(px(8.)).rounded(px(12.)).bg(card_fill()).p(px(14.))
                        .child(div().font_weight(FontWeight::SEMIBOLD).child(crate::app::screenshot_mode::masked_string(label)))
                        .child(muted(detail))
                        .child(muted("Only an owner of both computers can approve here. Remove the pair on either computer to stop both paths."))
                        .child(div().font_weight(FontWeight::SEMIBOLD).child(crate::app::screenshot_mode::masked_string("Agent access · Off on both computers")))
                        .child(muted("Allow both ways keeps it off. Turn it on separately to let agents read, message and start chats in both directions."))
                        .child(h_flex().child(press("Allow both ways",Look::Primary,Operation::Allow([left,right,main])))));
                }
            }
        }
        body.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::hub_access_status_label;

    #[test]
    fn n1_retries_only_confirmed_removals_when_one_owner_connection_returns() {
        use serde_json::json;
        let id = [7u8; 32];
        let listed = json!({"serverId":"Sh","pendingRemovals":[{"id":id,"servers":["Sa","Sb"]}]});
        for (online, peer_notified, expected) in [
            (false, false, vec![]),
            (true, false, vec!["Sb"]),
            (true, true, vec!["Sa", "Sb"]),
        ] {
            let mut confirmed = Vec::new();
            let changed = futures::executor::block_on(super::retry_pending(
                &listed,
                true,
                async |sid, params| {
                    assert_eq!(params["id"], json!(id));
                    assert_eq!(params["background"], true);
                    if let Some(server) = sid {
                        assert_eq!(params["action"], "remove");
                        assert_eq!(params["expected"], server);
                        assert_eq!(params["removingHub"], "Sh");
                        if !online || server == "Sa" {
                            return Err("offline".into());
                        }
                        Ok(json!({"peerNotified":peer_notified}))
                    } else {
                        assert_eq!(params["action"], "confirmRemoval");
                        assert_eq!(params["expected"], "Sh");
                        confirmed.push(params["server"].as_str().unwrap().to_owned());
                        Ok(json!({}))
                    }
                },
            ))
            .unwrap();
            assert_eq!(changed, online);
            assert_eq!(confirmed, expected);
        }
    }

    #[test]
    fn p1_a_leftover_row_is_cleaned_up_without_a_pending_warning() {
        use serde_json::json;
        let list = json!({"serverId":"Sh","pendingRemovals":[],
            "cleanupRemovals":[{"id":[2],"servers":["Sb"]}]});
        assert!(!super::has_pending_removals(&list));
        let mut calls = vec![];
        futures::executor::block_on(super::retry_pending(&list, true, async |sid, params| {
            calls.push((sid, params["action"].clone()));
            Ok(json!({}))
        }))
        .unwrap();
        assert_eq!(
            calls,
            vec![
                (Some("Sb".to_owned()), json!("remove")),
                (None, json!("confirmRemoval"))
            ]
        );
    }

    #[test]
    fn hub_access_status_reports_on_off_half_on_and_offline() {
        assert_eq!(
            hub_access_status_label(&[("Mac".into(), Some(true)), ("Mini".into(), Some(true))]),
            "Agent access · On (both computers)"
        );
        assert_eq!(
            hub_access_status_label(&[("Mac".into(), Some(false)), ("Mini".into(), Some(false))]),
            "Agent access · Off (both computers)"
        );
        assert_eq!(
            hub_access_status_label(&[("Mac".into(), Some(true)), ("Mini".into(), Some(false))]),
            "Agent access · Off (on on Mac only — both must be on)"
        );
        assert_eq!(
            hub_access_status_label(&[("Mac".into(), Some(false)), ("Mini".into(), None)]),
            "Agent access · Off (Mac is off; Mini offline)"
        );
        assert_eq!(
            hub_access_status_label(&[("Mac".into(), Some(true)), ("Mini".into(), None)]),
            "Agent access · Unknown (Mac is on; Mini offline)"
        );
        assert_eq!(
            hub_access_status_label(&[("Mac".into(), None), ("Mini".into(), None)]),
            "Agent access · Unknown (reconnect both computers to check)"
        );
    }
}

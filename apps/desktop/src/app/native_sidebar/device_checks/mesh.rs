//! The mesh on the Devices page: what gxserver says about it, and the owner's changes.
//!
//! CDXC:RemotePairing 2026-12-22 DECISION:
//! User (W769, W731): a computer is added to the mesh, not connected to each other computer: one
//! approval on one computer, and it reaches every other one. Nothing joins until it is clicked.
//! gxserver writes each new list, this app checks that it says what was clicked and signs it.
use super::*;
use crate::app::{
    gx_store::gx_rpc_with_timeout,
    model::GpuiRemoteGxserverRequestTarget,
    owner_security::mesh_sign::{MeshText, mesh_signer, sign_mesh_text},
};
use std::time::Duration;

type Target = Option<GpuiRemoteGxserverRequestTarget>;

#[derive(Default)]
pub(super) struct Panel {
    pub(super) busy: bool,
    polling: bool,
    pub(super) status: Option<Value>,
    pub(super) signer: Option<String>,
    pub(super) notice: String,
    /// The computer whose approval card is open, and its Agent access switch there.
    pub(super) adding: Option<(Candidate, bool)>,
    /// The member whose Remove was clicked once.
    pub(super) removing: Option<String>,
    pub(super) advanced: bool,
}

/// A saved computer that isn't in the mesh.
#[derive(Clone)]
pub(super) struct Candidate {
    pub(super) server: String,
    pub(super) name: String,
    pub(super) target: Target,
    pub(super) old_ghostex: bool,
}

#[derive(Clone)]
pub(super) enum Operation {
    Add(Candidate, bool),
    Remove(String),
    Access(String, bool),
    Hub(String),
    /// A step only this computer's gxserver takes: no signature.
    Local(Value),
}

/// Whether an answer means that computer's gxserver is from before the mesh.
fn too_old(code: Option<&str>, message: &str) -> bool {
    code == Some("notFound") || crate::app::link_computers::is_unknown_route(message)
}

async fn call(target: Target, name: &str, mut params: Value) -> Result<Value, String> {
    params["version"] = json!(1);
    gx_rpc_with_timeout(target, "/api/computerMesh", params, Duration::from_secs(20))
        .await
        .map_err(|e| {
            if too_old(e.code.as_deref(), &e.message) {
                format!("Update Ghostex on {name} to add it to your mesh.")
            } else {
                e.message
            }
        })
}

async fn status(background: bool) -> Result<Value, String> {
    call(
        None,
        "this computer",
        json!({"action":"status","background":background}),
    )
    .await
}

/// What the user clicked, as the next list has to show it.
enum Click<'a> {
    Start {
        end: &'a Value,
        signer: &'a str,
    },
    Add {
        end: &'a Value,
        owner_key: &'a Value,
        on: bool,
    },
    Remove {
        server: &'a str,
    },
    Access {
        server: &'a str,
        on: bool,
    },
    Hub {
        server: &'a str,
    },
}

const CHANGED: &str = "The mesh changed while you were deciding. Check it and try again.";

/// Refuses to sign a list that says anything but `click` applied to the list the user saw.
fn check_draft(shown: &Value, draft: &Value, click: &Click) -> Result<(), String> {
    let refuse = || CHANGED.to_owned();
    let read = |key: &str| -> Result<Option<Value>, String> {
        match &draft[key] {
            Value::Null => Ok(None),
            Value::String(body) => serde_json::from_str(body).map(Some).map_err(|_| refuse()),
            _ => Err(refuse()),
        }
    };
    let list = read("list")?;
    let removal = read("removal")?;
    let id = |m: &Value| m["end"]["serverId"].clone();
    let members = |list: &Value| list["members"].as_array().cloned().unwrap_or_default();
    let before = members(shown);
    let find = |server: &str| before.iter().find(|m| id(m) == server).cloned();

    // The computer a removal cuts off is the one clicked, or the old identity of one added again.
    let gone = match click {
        Click::Remove { server } => Some(find(server).ok_or_else(refuse)?),
        Click::Add { end, .. } => end["serverId"].as_str().and_then(find),
        _ => None,
    };
    match (&gone, &removal) {
        (None, None) => {}
        (Some(gone), Some(removal))
            if removal["end"] == gone["end"] && removal["mesh"] == shown["mesh"] => {}
        _ => return Err(refuse()),
    }
    let Some(list) = list else {
        // Only the last computer leaves without a list.
        return match click {
            Click::Remove { .. } if before.len() == 1 => Ok(()),
            _ => Err(refuse()),
        };
    };
    let after = members(&list);
    if let Click::Start { end, signer } = click {
        let [first] = after.as_slice() else {
            return Err(refuse());
        };
        let fine = &first["end"] == *end
            && first["ownerKey"] == *signer
            && list["epoch"] == 1
            && list["hub"] == end["serverId"];
        return if fine { Ok(()) } else { Err(refuse()) };
    }
    let mut expected: Vec<Value> = before
        .into_iter()
        .filter(|m| gone.as_ref().is_none_or(|g| id(g) != id(m)))
        .collect();
    let mut hub = shown["hub"].clone();
    match click {
        Click::Start { .. } => {}
        Click::Add { end, owner_key, on } => {
            let Some(added) = after.last() else {
                return Err(refuse());
            };
            if &added["end"] != *end
                || &added["ownerKey"] != *owner_key
                || (added["access"]["on"] == true) != *on
            {
                return Err(refuse());
            }
            expected.push(added.clone());
        }
        Click::Remove { server } => {
            if hub == *server {
                hub = list["hub"].clone();
            }
        }
        Click::Access { server, on } => {
            let changed = after.iter().find(|m| id(m) == *server).ok_or_else(refuse)?;
            if changed["access"]["on"] != *on {
                return Err(refuse());
            }
            for member in expected.iter_mut().filter(|m| id(m) == *server) {
                member["access"] = changed["access"].clone();
            }
        }
        Click::Hub { server } => hub = json!(server),
    }
    let next_epoch = shown["epoch"].as_u64().unwrap_or(u64::MAX - 1) + 1;
    // Removing and adding again in one step counts twice.
    let steps = list["epoch"].as_u64().unwrap_or(0).checked_sub(next_epoch);
    let fine = after == expected
        && list["mesh"] == shown["mesh"]
        && list["hub"] == hub
        && matches!(steps, Some(0 | 1));
    if fine { Ok(()) } else { Err(refuse()) }
}

/// Signs a checked draft. The key store may ask the OS, so off the main thread.
async fn sign(executor: &gpui::BackgroundExecutor, draft: Value) -> Result<Value, String> {
    executor
        .spawn(async move {
            let part = |kind, key: &str| -> Result<Vec<Value>, String> {
                draft[key]
                    .as_str()
                    .map(|body| sign_mesh_text(kind, body))
                    .transpose()
                    .map(|signed| signed.into_iter().collect())
            };
            Ok(json!({
                "log":part(MeshText::List, "list")?,
                "removals":part(MeshText::Removal, "removal")?,
            }))
        })
        .await
}

struct Owner {
    server: String,
    signer: String,
    executor: gpui::BackgroundExecutor,
    background: bool,
}

impl Owner {
    async fn local(&self, mut params: Value) -> Result<Value, String> {
        params["expected"] = json!(self.server);
        params["background"] = json!(self.background);
        call(None, "this computer", params).await
    }

    /// Has gxserver write the list for `click`, checks it against `shown` and signs it.
    async fn signed(
        &self,
        shown: &Value,
        mut ask: Value,
        click: Click<'_>,
    ) -> Result<Value, String> {
        ask["action"] = json!("draft");
        ask["signer"] = json!(self.signer);
        let draft = self.local(ask).await?;
        check_draft(shown, &draft, &click)?;
        sign(&self.executor, draft).await
    }

    async fn apply(&self, shown: &Value, ask: Value, click: Click<'_>) -> Result<Value, String> {
        let bundle = self.signed(shown, ask, click).await?;
        self.local(json!({"action":"apply","bundle":bundle}))
            .await?;
        Ok(bundle)
    }

    async fn start(&self, on: bool) -> Result<Value, String> {
        let ready = self.local(json!({"action":"prepare"})).await?;
        let bundle = self
            .signed(
                &Value::Null,
                json!({"op":"start","on":on}),
                Click::Start {
                    end: &ready["end"],
                    signer: &self.signer,
                },
            )
            .await?;
        self.local(json!({"action":"join","bundle":bundle,"nonce":ready["nonce"]}))
            .await?;
        status(self.background).await
    }

    async fn add(&self, shown: &Value, new: &Candidate, on: bool) -> Result<String, String> {
        let there = async |mut params: Value| {
            params["expected"] = json!(new.server);
            params["background"] = json!(self.background);
            call(new.target.clone(), &new.name, params).await
        };
        // Ask the new computer first: nothing here changes when it can't join.
        let ready = there(json!({"action":"prepare"})).await?;
        if ready["end"]["serverId"] != json!(new.server) {
            return Err("That computer answered as a different one. Check it in Devices.".into());
        }
        let mine = &shown["mesh"]["id"];
        if ready["mesh"].is_string() && &ready["mesh"] != mine {
            return Err(format!(
                "{} is already in a mesh. Open Settings › Devices on it and add this computer there, or remove it from that mesh first.",
                new.name
            ));
        }
        let started;
        let shown = if shown["mesh"].is_null() {
            started = self.start(on).await?;
            &started
        } else {
            shown
        };
        let bundle = self
            .apply(
                &shown["mesh"]["list"],
                json!({"op":"add","end":ready["end"],"ownerKey":ready["ownerKey"],"on":on}),
                Click::Add {
                    end: &ready["end"],
                    owner_key: &ready["ownerKey"],
                    on,
                },
            )
            .await?;
        there(json!({"action":"join","bundle":bundle,"nonce":ready["nonce"]}))
            .await
            .map_err(|error| {
                format!("{} is on the list but hasn’t joined yet. Remove it and add it again. ({error})", new.name)
            })?;
        Ok(format!(
            "{} is in your mesh. It reaches the others as soon as they are online.",
            new.name
        ))
    }
}

async fn run(op: Operation, shown: Value, owner: Owner) -> Result<String, String> {
    let list = &shown["mesh"]["list"];
    match op {
        Operation::Local(params) => {
            owner.local(params).await?;
            Ok(String::new())
        }
        Operation::Add(new, on) if new.target.is_none() => {
            owner
                .local(json!({"action":"want","server":new.server,"name":new.name,"on":on}))
                .await?;
            Ok(format!("{} joins your mesh when it connects.", new.name))
        }
        Operation::Add(new, on) => owner.add(&shown, &new, on).await,
        Operation::Remove(server) => {
            let ask = json!({"op":"remove","server":server});
            owner
                .apply(list, ask, Click::Remove { server: &server })
                .await?;
            Ok(String::new())
        }
        Operation::Access(server, on) => {
            let ask = json!({"op":"access","server":server,"on":on});
            let click = Click::Access {
                server: &server,
                on,
            };
            owner.apply(list, ask, click).await?;
            Ok(String::new())
        }
        Operation::Hub(server) => {
            let ask = json!({"op":"hub","server":server});
            owner
                .apply(list, ask, Click::Hub { server: &server })
                .await?;
            Ok(String::new())
        }
    }
}

impl GhostexGpuiApp {
    /// Reads the mesh now and every few seconds while Devices is open.
    pub(super) fn poll_mesh(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.native_sidebar.checks.mesh.polling, true) {
            return;
        }
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let signer = executor.spawn(async { mesh_signer().ok() }).await;
            let _ = this.update(cx, |app, _| app.native_sidebar.checks.mesh.signer = signer);
            loop {
                let answer = status(true).await;
                let open = this.update(cx, |app, cx| {
                    let checks = &mut app.native_sidebar.checks;
                    if !checks.mesh.busy
                        && let Ok(answer) = answer
                        && checks.mesh.status.as_ref() != Some(&answer)
                    {
                        checks.mesh.status = Some(answer);
                        cx.notify();
                    }
                    if !checks.open {
                        checks.mesh.polling = false;
                    }
                    checks.open
                });
                if !matches!(open, Ok(true)) {
                    return;
                }
                executor.timer(Duration::from_secs(5)).await;
            }
        })
        .detach();
    }

    pub(super) fn mesh_action(&mut self, op: Operation, cx: &mut Context<Self>) {
        let panel = &mut self.native_sidebar.checks.mesh;
        if std::mem::replace(&mut panel.busy, true) {
            return;
        }
        panel.notice.clear();
        let shown = panel.status.clone();
        let executor = cx.background_executor().clone();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = async {
                let shown = match shown {
                    Some(shown) => shown,
                    None => status(false).await?,
                };
                let signer = executor.spawn(async { mesh_signer() }).await?;
                let owner = Owner {
                    server: text(&shown, "serverId").to_owned(),
                    signer,
                    executor: executor.clone(),
                    background: false,
                };
                run(op, shown, owner).await
            }
            .await;
            let answer = status(false).await;
            let _ = this.update(cx, |app, cx| {
                let panel = &mut app.native_sidebar.checks.mesh;
                panel.busy = false;
                panel.removing = None;
                match result {
                    Ok(done) => {
                        panel.notice = done;
                        panel.adding = None;
                    }
                    Err(error) => panel.notice = error,
                }
                if let Ok(answer) = answer {
                    panel.status = Some(answer);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Adds the computers the owner chose while they were away, now that some connected.
    pub(super) fn finish_wanted_joins(
        targets: Vec<(String, GpuiRemoteGxserverRequestTarget)>,
        cx: &mut Context<Self>,
    ) {
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let Ok(first) = status(true).await else {
                return;
            };
            let wanted = first["wanted"].as_array().cloned().unwrap_or_default();
            for item in wanted {
                let Some((server, target)) = targets
                    .iter()
                    .find(|(id, _)| item["serverId"] == json!(id))
                    .cloned()
                else {
                    continue;
                };
                let new = Candidate {
                    server,
                    name: text(&item, "name").to_owned(),
                    target: Some(target),
                    old_ghostex: false,
                };
                let done: Result<String, String> = async {
                    let shown = status(true).await?;
                    let signer = executor.spawn(async { mesh_signer() }).await?;
                    let owner = Owner {
                        server: text(&shown, "serverId").to_owned(),
                        signer,
                        executor: executor.clone(),
                        background: true,
                    };
                    owner.add(&shown, &new, item["on"] == true).await
                }
                .await;
                // It stays wanted when it fails, and the page says why.
                if let Err(error) = done {
                    log::warn!("could not finish adding a computer to the mesh: {error}");
                    let _ = this.update(cx, |app, _| {
                        app.native_sidebar.checks.mesh.notice = error;
                    });
                }
            }
            let answer = status(true).await;
            let _ = this.update(cx, |app, cx| {
                if let Ok(answer) = answer {
                    app.native_sidebar.checks.mesh.status = Some(answer);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The computer `machine_id` was just paired with "Add it to your mesh" on.
    pub(crate) fn join_mesh_after_pairing(&mut self, machine_id: &str, cx: &mut Context<Self>) {
        let machine_id = machine_id.to_owned();
        let name = crate::app::connect_computer_lifecycle::saved_machine_name(&machine_id);
        cx.spawn(async move |this, cx| {
            // Its server id comes with its first registration, moments after it connects.
            for _ in 0..60 {
                let found = this
                    .update(cx, |app, _| {
                        app.collect_pair_remote_targets()
                            .into_iter()
                            .find(|(server, target)| {
                                target.machine_id == machine_id && !server.is_empty()
                            })
                    })
                    .ok()
                    .flatten();
                if let Some((server, target)) = found {
                    let Ok(shown) = status(false).await else {
                        return;
                    };
                    let want = json!({"action":"want","expected":shown["serverId"],
                        "server":server,"name":name,"on":shown["newComputersOn"]});
                    if call(None, "this computer", want).await.is_ok() {
                        let _ = this.update(cx, |_, cx| {
                            Self::finish_wanted_joins(vec![(server, target)], cx)
                        });
                    }
                    return;
                }
                cx.background_executor().timer(Duration::from_secs(1)).await;
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(n: u8, on: bool) -> Value {
        json!({"end":{"serverId":format!("S{n}"),"name":format!("C{n}"),"certificate":[n]},
            "ownerKey":format!("k{n}"),"access":{"turn":on as u8,"on":on}})
    }
    fn list(epoch: u64, hub: &str, members: Vec<Value>) -> Value {
        json!({"mesh":[1],"epoch":epoch,"hub":hub,"members":members})
    }
    fn draft(list: &Value, removal: Option<Value>) -> Value {
        json!({"list":list.to_string(),"removal":removal.map(|r| r.to_string())})
    }

    #[test]
    fn it_signs_only_the_change_that_was_clicked() {
        let shown = list(4, "S1", vec![member(1, true), member(2, false)]);
        let new = member(3, false);
        let click = || Click::Add {
            end: &new["end"],
            owner_key: &new["ownerKey"],
            on: false,
        };
        let good = list(
            5,
            "S1",
            vec![member(1, true), member(2, false), new.clone()],
        );
        assert!(check_draft(&shown, &draft(&good, None), &click()).is_ok());
        // Another computer slipped in, a switch flipped, the hub moved, a removal on the side,
        // a different mesh, or access on for the new one.
        let extra = list(
            5,
            "S1",
            vec![
                member(1, true),
                member(2, false),
                member(9, true),
                new.clone(),
            ],
        );
        let flipped = list(5, "S1", vec![member(1, true), member(2, true), new.clone()]);
        let moved = list(
            5,
            "S2",
            vec![member(1, true), member(2, false), new.clone()],
        );
        let mut other = good.clone();
        other["mesh"] = json!([2]);
        let opened = list(
            5,
            "S1",
            vec![member(1, true), member(2, false), member(3, true)],
        );
        for bad in [&extra, &flipped, &moved, &other, &opened] {
            assert!(
                check_draft(&shown, &draft(bad, None), &click()).is_err(),
                "{bad}"
            );
        }
        let removal = json!({"mesh":[1],"end":member(2, false)["end"],"seen":[]});
        assert!(check_draft(&shown, &draft(&good, Some(removal)), &click()).is_err());
    }

    #[test]
    fn a_removal_names_the_clicked_computer_and_nothing_else_changes() {
        let shown = list(
            4,
            "S2",
            vec![member(1, true), member(2, true), member(3, true)],
        );
        let click = Click::Remove { server: "S2" };
        let after = list(5, "S1", vec![member(1, true), member(3, true)]);
        let gone = |n| json!({"mesh":[1],"end":member(n, true)["end"],"seen":[]});
        assert!(check_draft(&shown, &draft(&after, Some(gone(2))), &click).is_ok());
        assert!(check_draft(&shown, &draft(&after, Some(gone(3))), &click).is_err());
        assert!(check_draft(&shown, &draft(&after, None), &click).is_err());
        let both = list(5, "S1", vec![member(1, true)]);
        assert!(check_draft(&shown, &draft(&both, Some(gone(2))), &click).is_err());
    }

    #[test]
    fn a_switch_changes_one_computer() {
        let shown = list(4, "S1", vec![member(1, true), member(2, false)]);
        let click = Click::Access {
            server: "S2",
            on: true,
        };
        let good = list(5, "S1", vec![member(1, true), member(2, true)]);
        let bad = list(5, "S1", vec![member(1, false), member(2, true)]);
        assert!(check_draft(&shown, &draft(&good, None), &click).is_ok());
        assert!(check_draft(&shown, &draft(&bad, None), &click).is_err());
        assert!(check_draft(&shown, &draft(&shown, None), &click).is_err());
    }
}

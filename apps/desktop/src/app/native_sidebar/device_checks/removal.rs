//! Forget one outbound connection. Paired callers and their keys are a separate grant.
#[cfg(not(ghostex_web))]
use super::mesh::{end_bringing_in, look, now_ms};
#[cfg(not(ghostex_web))]
use super::mesh_answer::No;
#[cfg(not(ghostex_web))]
use super::mesh_saved::connected_since;
use super::*;
#[cfg(not(ghostex_web))]
use crate::app::owner_security::re_added::{first_server_id, others_saved};
#[cfg(not(ghostex_web))]
use futures::future::{Either, select};
#[cfg(not(ghostex_web))]
use std::time::{Duration, Instant};

/// What a removal can't say for certain ended, or knows didn't.
#[cfg(not(ghostex_web))]
#[derive(Clone, Copy)]
enum StillIn {
    Yes,
    Unknown,
}

/// How long the look at whether it is still one of the user's computers may take. The key store may
/// never answer, and the computer has to be forgotten all the same.
#[cfg(not(ghostex_web))]
const LOOKS_WITHIN: Duration = Duration::from_secs(20);

pub(super) struct Remove {
    machine: Value,
    name: String,
    saving: bool,
    failed: bool,
}

#[cfg(not(ghostex_web))]
impl Remove {
    pub(super) fn saved_as(&self) -> Option<&str> {
        self.machine["id"].as_str()
    }

    /// The user confirmed it, and it runs or stopped halfway.
    pub(super) fn unfinished(&self) -> bool {
        self.saving || self.failed
    }
}

fn saved() -> Vec<Value> {
    crate::shared_settings::shared_sidebar_settings_snapshot()
        .object()
        .get("remoteMachines")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

fn unique(machines: &[Value], id: &str) -> Option<usize> {
    if id.trim().is_empty() || local_id(id) {
        return None;
    }
    let mut found = machines.iter().enumerate().filter(|(_, v)| v["id"] == id);
    let idx = found.next()?.0;
    found.next().is_none().then_some(idx)
}

impl GhostexGpuiApp {
    pub(super) fn is_this_computer(&self, id: &str) -> bool {
        if local_id(id) {
            return true;
        }
        #[cfg(not(ghostex_web))]
        if self
            .remote_gxserver_connections
            .get(id)
            .is_some_and(|c| c.this_computer)
        {
            return true;
        }
        let c = &self.native_sidebar.checks;
        let own = c
            .reports
            .first()
            .and_then(|(_, r)| r.as_ref().ok())
            .and_then(|r| r["origin"].as_str())
            .filter(|s| !s.is_empty());
        own.is_some() && direct_row(c, id).and_then(|r| r["serverId"].as_str()) == own
    }

    pub(crate) fn review_remote_removal(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.native_sidebar.checks.open || self.native_sidebar.checks.removal.is_some() {
            return;
        }
        if self.is_this_computer(id) {
            self.native_sidebar.checks.notice =
                Some("This entry points to this computer. It can’t be removed here.".into());
            self.return_to_overview(cx);
            return;
        }
        let mut list = saved();
        let checks = &mut self.native_sidebar.checks;
        let Some(idx) = unique(&list, id) else {
            checks.notice = Some(
                "No unique saved computer here. Refresh Saved computers to check the entry.".into(),
            );
            self.return_to_overview(cx);
            return;
        };
        let machine = list.swap_remove(idx);
        let name = device_name(&machine).to_string();
        checks.notice = None;
        checks.removal = Some(Remove {
            machine,
            name,
            saving: false,
            failed: false,
        });
        cx.notify();
    }

    pub(super) fn removal_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let remove = self.native_sidebar.checks.removal.as_ref()?;
        let mut panel=v_flex().w_full().max_w(px(560.)).gap(px(15.)).bg(card_fill()).rounded(px(14.)).border_1()
            .border_color(titlebar_popup_menu_border_color()).p(px(22.))
            .child(div().text_size(px(19.)).font_weight(FontWeight::SEMIBOLD).child(format!("Remove {}?",remove.name)))
            .child("Forget the saved connection from this computer and disconnect it. To reconnect, add it again.")
            .child(muted(format!("{} keeps its files, sessions and any connection back to you. Manage incoming access separately in Pairing & access.",remove.name)));
        if cfg!(ghostex_web) {
            panel=panel.child("Only the desktop owner can forget a computer here. Open its editor on the host, choose Remove computer and confirm there.");
        }
        if remove.failed {
            panel=panel.child(if cfg!(ghostex_web){"The desktop didn’t confirm opening. On the host, go to Settings → Devices → Saved computers and choose Remove."}else{"Couldn’t verify removal. Check the connection and reopen Saved computers before trying again."});
        }
        if remove.saving {
            panel = panel.child("Checking saved connections…");
        } else {
            let failed = remove.failed;
            panel = panel.child(
                h_flex()
                    .flex_wrap()
                    .gap(px(10.))
                    .child(action("Cancel", 0).on_click(cx.listener(|app, _, _, cx| {
                        app.native_sidebar.checks.removal = None;
                        cx.notify()
                    })))
                    .child(
                        action(
                            if failed {
                                "Refresh saved computers"
                            } else if cfg!(ghostex_web) {
                                "Open on desktop"
                            } else {
                                "Remove computer"
                            },
                            0,
                        )
                        .on_click(cx.listener(move |app, _, _, cx| {
                            if failed {
                                app.show_controls("remoteMachines", cx)
                            } else {
                                app.forget_confirmed(cx)
                            }
                        })),
                    ),
            );
        }
        Some(
            v_flex()
                .id("remote-removal")
                .size_full()
                .overflow_y_scroll()
                .items_center()
                .p(px(24.))
                .text_size(px(15.))
                .text_color(titlebar_active_text_color())
                .child(panel)
                .into_any_element(),
        )
    }

    fn forget_confirmed(&mut self, cx: &mut Context<Self>) {
        if self
            .native_sidebar
            .checks
            .removal
            .as_ref()
            .is_some_and(|r| self.is_this_computer(r.machine["id"].as_str().unwrap_or_default()))
        {
            self.native_sidebar.checks.removal = None;
            self.native_sidebar.checks.notice =
                Some("The selected computer changed. Check the saved entry again.".into());
            cx.notify();
            return;
        }
        let Some(remove) = self.native_sidebar.checks.removal.as_mut() else {
            return;
        };
        if remove.saving || remove.failed {
            return;
        }
        let id = remove.machine["id"].as_str().unwrap_or_default().to_owned();
        let list = saved();
        if unique(&list, &id).is_none_or(|idx| list[idx] != remove.machine) {
            remove.failed = true;
            cx.notify();
            return;
        }
        remove.saving = true;
        cx.notify();
        #[cfg(not(ghostex_web))]
        self.end_then_forget(id, cx);
        // The browser may ask the desktop to display the saved record. It cannot write
        // remoteMachines via the settings API. No removal or consent travels in this request.
        #[cfg(ghostex_web)]
        {
            let machine = remove.machine.clone();
            cx.spawn(async move |app,cx|{
                let answer=crate::app::gx_store::gx_rpc(None,"/api/dispatchRendererCommand",
                    json!({"action":"openSettings","payload":{"tab":"remote","remoteMachineId":id}})).await;
                let _=app.update(cx,|app,cx|{
                    let c=&mut app.native_sidebar.checks;
                    let Some(r)=c.removal.as_mut().filter(|r|r.machine==machine&&r.saving) else{return};
                    if answer.is_ok_and(|v|v["ok"]==true||v["accepted"]==true){
                        c.notice=Some(format!("Request sent. On the host, open {} under Settings → Devices → Saved computers and confirm removal there. Then recheck here.",r.name));
                        c.removal=None;
                        app.return_to_overview(cx);
                        return;
                    }else{r.saving=false;r.failed=true}
                    cx.notify();
                });
            }).detach();
        }
    }

    /// Ends a connect that is still running for the saved computer `id`, then forgets it: else that
    /// connect brings the computer in right after.
    #[cfg(not(ghostex_web))]
    fn end_then_forget(&mut self, id: String, cx: &mut Context<Self>) {
        let checks = &self.native_sidebar.checks;
        let says = server_id(checks, &id).or_else(|| direct_row(checks, &id)?["serverId"].as_str());
        // Only while it is certain which computer this is.
        let server = first_server_id(&id).filter(|first| says.is_none_or(|says| says == first));
        let no = No::to_removed(server.as_deref(), Some(&id), others_saved(&id));
        no.clone().say(cx);
        self.main_card_without_removed(cx);
        let (pressed, before) = (Instant::now(), now_ms());
        let executor = cx.background_executor().clone();
        cx.spawn(async move |app, cx| {
            let ended = end_bringing_in(&executor, no, before).await;
            let still_in = match (&server, ended) {
                (_, Err(why)) => {
                    log::warn!("a connect still runs while its computer is removed: {why}");
                    Some(StillIn::Unknown)
                }
                (Some(server), Ok(())) => {
                    let limit = Box::pin(executor.timer(LOOKS_WITHIN));
                    let now = select(Box::pin(look(&executor, true)), limit).await;
                    match now {
                        Either::Left((Ok(now), _)) => now.has(server).then_some(StillIn::Yes),
                        Either::Left((Err(_), _)) | Either::Right(_) => Some(StillIn::Unknown),
                    }
                }
                (None, Ok(())) => None,
            };
            let _ = app.update(cx, |app, cx| {
                if connected_since(&id, pressed) {
                    return app.stays_saved(&id, cx);
                }
                // Also when the page was closed meanwhile: the user confirmed it.
                let mut list = saved();
                if let Some(idx) = unique(&list, &id) {
                    list.remove(idx);
                    app.handle_gpui_app_modal_update_settings_patch_message(
                        &json!({"type":"updateSettingsPatch","source":"settings:remoteMachines","patch":{"remoteMachines":list}}),
                        cx,
                    );
                }
                let gone = saved().iter().all(|machine| machine["id"] != id.as_str());
                app.finish_forgetting(&id, gone, still_in, cx);
            });
        })
        .detach();
    }

    /// The user connected `id` again while its removal still ran.
    #[cfg(not(ghostex_web))]
    fn stays_saved(&mut self, id: &str, cx: &mut Context<Self>) {
        let checks = &mut self.native_sidebar.checks;
        if let Some(remove) = checks
            .removal
            .take_if(|r| r.saving && r.machine["id"] == id)
        {
            let stays = format!(
                "{} was connected again meanwhile, so it stays.",
                remove.name
            );
            checks.notice = Some(stays);
            cx.notify();
        }
    }

    #[cfg(not(ghostex_web))]
    fn finish_forgetting(
        &mut self,
        id: &str,
        ok: bool,
        still_in: Option<StillIn>,
        cx: &mut Context<Self>,
    ) {
        let c = &mut self.native_sidebar.checks;
        let Some(remove) = c
            .removal
            .as_mut()
            .filter(|r| r.saving && r.machine["id"] == id)
        else {
            return;
        };
        if ok {
            let mut notice = format!("Removed {} from this computer.", remove.name);
            notice += match still_in {
                Some(StillIn::Yes) => {
                    " It is still one of your connected computers. To take it out, choose Remove… in its ⋯ menu."
                }
                Some(StillIn::Unknown) => {
                    " Ghostex couldn’t check whether it is still one of your connected computers. If it shows up in the list, choose Remove… in its ⋯ menu."
                }
                None => "",
            };
            c.notice = Some(notice);
            c.removal = None;
            c.stale = true;
            if c.busy || c.running.is_some() {
                c.pending_refresh = true
            } else {
                c.reports.clear();
                c.sources.clear();
                self.request_device_checks(false, cx)
            }
            self.return_to_overview(cx);
        } else {
            remove.saving = false;
            remove.failed = true;
        }
        cx.notify()
    }
}

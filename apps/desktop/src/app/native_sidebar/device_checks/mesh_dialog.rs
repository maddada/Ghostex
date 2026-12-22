//! The small dialog over the Devices page: adding a computer to the mesh, removing one, starting
//! again (CDXC:RemoteMachines 2026-12-22 DECISION in mesh_card.rs).
use super::mesh::{Ask, Operation, Shown, removal_effects};
use super::mesh_card::names;
use super::*;
use crate::app::window::settings_modal::{fields::settings_dialog_sheet, palette::SettingsPalette};

/// The dialog's title, its one line, and the button that goes ahead.
struct Words {
    title: String,
    line: String,
    go: &'static str,
    look: Look,
    stay: &'static str,
}

fn words(ask: &Ask, shown: Option<&Shown>, busy: bool) -> Option<Words> {
    let members = || {
        shown
            .and_then(|s| s.mesh.as_ref())
            .into_iter()
            .flat_map(|m| m.members())
    };
    Some(match ask {
        Ask::Add(new, _) => {
            let others: Vec<String> = members().map(|m| m.member.end.name.clone()).collect();
            let line = if new.target.is_none() {
                "It’s offline. It joins when it’s back.".to_owned()
            } else {
                match others.as_slice() {
                    [] => "It reaches this computer, and this computer reaches it.".to_owned(),
                    [one] => format!("It reaches {one}, and {one} reaches it."),
                    [_, _] | [_, _, _] => {
                        format!("It reaches {}, and they reach it.", names(&others))
                    }
                    more => format!(
                        "It reaches your other {} computers, and they reach it.",
                        more.len()
                    ),
                }
            };
            Words {
                title: format!("Add {} to your mesh?", new.name),
                line,
                // The first time it can wait on that computer's own SSH login.
                go: if busy { "Adding…" } else { "Add" },
                look: Look::Primary,
                stay: "Cancel",
            }
        }
        Ask::Remove(id) => {
            let shown = shown?;
            let (mesh, me) = (shown.mesh.as_ref()?, shown.me()?);
            if &me.id == id {
                return Some(Words {
                    title: "Leave your mesh?".into(),
                    line: "Switches you turned on from here go off. To come back, it has to be added again.".into(),
                    go: if busy { "Leaving…" } else { "Leave" },
                    look: Look::Danger,
                    stay: "Stay",
                });
            }
            let away: Vec<String> = members()
                .filter(|m| &m.id != id && m.id != me.id && shown.about(&m.id)["online"] != true)
                .map(|m| m.member.end.name.clone())
                .collect();
            let mut line = match away.as_slice() {
                [] => "Every computer in your mesh cuts it off.".to_owned(),
                [one] => format!("{one} is offline and cuts it off when it’s back."),
                more => format!(
                    "{} are offline and cut it off when they’re back.",
                    names(more)
                ),
            };
            let (stay, along) = removal_effects(mesh, &me.id, id);
            match along.as_slice() {
                [] => {}
                [one] => line += &format!(" {one} goes too."),
                more => line += &format!(" {} go too.", names(more)),
            }
            match stay.as_slice() {
                [] => {}
                [one] => line += &format!(" {one}, which it added, stays."),
                more => line += &format!(" {}, which it added, stay.", names(more)),
            }
            Words {
                title: format!("Remove {}?", mesh.member(id)?.member.end.name),
                line,
                go: if busy { "Removing…" } else { "Remove" },
                look: Look::Danger,
                stay: "Keep",
            }
        }
        Ask::StartAgain => Words {
            title: "Start again?".into(),
            // A mesh that can't be read takes what it kept off with it; leaving one keeps that.
            line: if shown.is_some_and(|s| s.mesh.is_some()) {
                "This computer forgets its mesh. Then add your computers to a new one."
            } else {
                "Computers you removed or turned off here can use older links again."
            }
            .into(),
            go: "Start again",
            look: Look::Danger,
            stay: "Keep",
        },
    })
}

impl GhostexGpuiApp {
    pub(super) fn ask_about_mesh(&mut self, ask: Ask, window: &mut Window, cx: &mut Context<Self>) {
        let panel = &mut self.native_sidebar.checks.mesh;
        if panel.busy {
            return;
        }
        panel.ask = Some(ask);
        panel.notice.clear();
        let focus = panel.focus.get_or_insert_with(|| cx.focus_handle());
        window.focus(focus, cx);
        cx.notify();
    }

    /// While it works the answer can't be taken back, so the dialog stays until it is done.
    fn close_mesh_dialog(&mut self, cx: &mut Context<Self>) {
        let panel = &mut self.native_sidebar.checks.mesh;
        if !panel.busy {
            panel.ask = None;
            panel.notice.clear();
            cx.notify();
        }
    }

    /// What the dialog asks now, if that still makes sense for the mesh as it is.
    fn question(&self) -> Option<(&Ask, Words)> {
        let panel = &self.native_sidebar.checks.mesh;
        let ask = panel.ask.as_ref()?;
        Some((ask, words(ask, panel.shown.as_ref(), panel.busy)?))
    }

    pub(super) fn mesh_question(&self) -> Option<&Ask> {
        self.question().map(|(ask, _)| ask)
    }

    pub(super) fn mesh_dialog(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let panel = &self.native_sidebar.checks.mesh;
        let (ask, words) = self.question()?;
        let focus = panel.focus.as_ref()?;
        let busy = panel.busy;
        let op = match ask {
            Ask::Add(new, on) => Operation::Add(new.clone(), *on),
            Ask::Remove(id) => Operation::Remove(id.clone()),
            Ask::StartAgain => Operation::Local(json!({"action":"forget"})),
        };
        let mut body = vec![];
        if let Ask::Add(_, on) = ask {
            let on = *on;
            let row = h_flex()
                .id("mesh-add-access")
                .mx(px(-8.))
                .px(px(8.))
                .h(px(36.))
                .items_center()
                .justify_between()
                .rounded(px(8.));
            let row = if busy {
                row
            } else {
                Self::agent_switch_row(
                    row,
                    "Agent access".into(),
                    on,
                    |app, cx| {
                        if let Some(Ask::Add(_, on)) = &mut app.native_sidebar.checks.mesh.ask {
                            *on = !*on;
                        }
                        cx.notify();
                    },
                    cx,
                )
            };
            body.push(
                row.child("Agent access")
                    .child(Self::agent_switch(on, busy))
                    .into_any_element(),
            );
        }
        if !panel.notice.is_empty() {
            body.push(
                div()
                    .text_size(px(13.))
                    .text_color(channel_color(false))
                    .child(crate::app::screenshot_mode::masked_string(
                        panel.notice.clone(),
                    ))
                    .into_any_element(),
            );
        }
        let quiet = |b: gpui::Stateful<gpui::Div>| b.opacity(0.6).cursor_default();
        let stay = button(words.stay, 9498, Look::Secondary, None);
        let go = button(words.go, 9499, words.look, None);
        let (stay, go) = if busy {
            (quiet(stay), quiet(go))
        } else {
            (
                stay.on_click(cx.listener(|app, _, _, cx| app.close_mesh_dialog(cx))),
                go.on_click(cx.listener(move |app, _, _, cx| app.mesh_action(op.clone(), cx))),
            )
        };
        let p = SettingsPalette::resolve(&self.gpui_native_panel_palette());
        Some(settings_dialog_sheet(
            &p,
            "mesh-dialog",
            focus,
            crate::app::screenshot_mode::masked_string(words.title),
            Some(crate::app::screenshot_mode::masked_string(words.line).into_any_element()),
            440.,
            None,
            20.,
            // An empty body still has a gap on both sides.
            if body.is_empty() { 8. } else { 16. },
            false,
            body,
            Some(
                h_flex()
                    .w_full()
                    .justify_end()
                    .gap(px(8.))
                    .child(stay)
                    .child(go)
                    .into_any_element(),
            ),
            |app: &mut Self, _, cx| app.close_mesh_dialog(cx),
            window,
            cx,
        ))
    }
}

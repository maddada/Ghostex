//! The small dialog over the Devices page: connecting a computer to the others, picking the main
//! one, taking one out, starting again (CDXC:RemoteMachines 2026-12-22 DECISION in mesh_card.rs).
use super::mesh::{
    Ask, Candidate, Operation, Shown, call, has_others, left_behind, removal_effects,
};
use super::mesh_card::names;
use super::mesh_easy::off_there;
use super::*;
use crate::app::gx_chat::session_directory::computer_icon;
use crate::app::window::easy_fallback_row;
use crate::app::window::native_modal_kit::UI_TEXT_BODY;
use crate::app::window::settings_modal::fields::{
    ComputerDropdownLook, ComputerOption, computer_dropdown,
};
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
        Ask::Add(new, on, leaves, _) => {
            let others: Vec<String> = members().map(|m| m.member.end.name.clone()).collect();
            let mut line = if new.target.is_none() {
                ghostex_i18n::tr("It’s offline. It comes in when it’s back.").to_owned()
            } else {
                match others.as_slice() {
                    [] => {
                        ghostex_i18n::tr("It reaches this computer, and this computer reaches it.")
                            .to_owned()
                    }
                    [one] => ghostex_i18n::tr_args(
                        "It reaches {name}, and {name} reaches it.",
                        &[("name", one)],
                    ),
                    [_, _] | [_, _, _] => ghostex_i18n::tr_args(
                        "It reaches {names}, and they reach it.",
                        &[("names", &names(&others))],
                    ),
                    more => ghostex_i18n::tr_args(
                        "It reaches your other {count} computers, and they reach it.",
                        &[("count", &more.len().to_string())],
                    ),
                }
            };
            if let Some(left) = leaves {
                line += " ";
                let left: Vec<String> = left.iter().map(|one| one.name.clone()).collect();
                line += &if left.is_empty() {
                    ghostex_i18n::tr("It leaves its own group for that.").to_owned()
                } else {
                    ghostex_i18n::tr_args(
                        "It leaves {names} behind for that.",
                        &[("names", &names(&left))],
                    )
                };
            }
            let phones = shown.filter(|_| *on).map(Shown::live_phones);
            if let Some(phones) = phones.filter(|phones| !phones.is_empty()) {
                line += " ";
                line += &ghostex_i18n::tr_args(
                    "It also lets in {names}.",
                    &[("names", &names(&phones))],
                );
            }
            Words {
                title: ghostex_i18n::tr_args(
                    "Connect {name} to your others?",
                    &[("name", &new.name)],
                ),
                line,
                // The first time it can wait on that computer's own SSH login.
                go: if busy { "Connecting…" } else { "Connect" },
                look: Look::Primary,
                stay: "Cancel",
            }
        }
        Ask::Main(_) => Words {
            title: "Change your main computer?".into(),
            line: "Nobody gets disconnected.".into(),
            go: if busy { "Changing…" } else { "Change" },
            look: Look::Primary,
            stay: "Cancel",
        },
        Ask::Remove(id) => {
            let shown = shown?;
            let me = shown.me()?;
            if &me.id == id {
                return Some(Words {
                    title: "Take this computer out?".into(),
                    line: "Switches you turned on from here go off. To come back, it has to be connected again.".into(),
                    go: if busy { "Taking it out…" } else { "Take out" },
                    look: Look::Danger,
                    stay: "Stay",
                });
            }
            // Any other is taken out with everything else between the two (removal.rs).
            return None;
        }
        Ask::StartAgain => Words {
            title: "Start again?".into(),
            // A mesh that can't be read takes what it kept off with it; leaving one keeps that.
            line: if shown.is_some_and(|s| s.mesh.is_some()) {
                "This computer forgets the others. Then connect them again."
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

/// Who cuts computer `id` off, and what goes with it when it is taken out of the group.
pub(super) fn who_cuts_it_off(shown: &Shown, id: &str) -> Option<String> {
    let (mesh, me) = (shown.mesh.as_ref()?, shown.me()?);
    let away: Vec<String> = mesh
        .members()
        .iter()
        .filter(|m| m.id != id && m.id != me.id && shown.about(&m.id)["online"] != true)
        .map(|m| m.member.end.name.clone())
        .collect();
    let mut line = match away.as_slice() {
        [] => ghostex_i18n::tr("All your computers cut it off.").to_owned(),
        [one] => ghostex_i18n::tr_args(
            "{name} is offline and cuts it off when it’s back.",
            &[("name", one)],
        ),
        more => ghostex_i18n::tr_args(
            "{names} are offline and cut it off when they’re back.",
            &[("names", &names(more))],
        ),
    };
    let (stay, along) = removal_effects(mesh, &me.id, id);
    match along.as_slice() {
        [] => {}
        [one] => {
            line += " ";
            line += &ghostex_i18n::tr_args("{name} goes too.", &[("name", one)]);
        }
        more => {
            line += " ";
            line += &ghostex_i18n::tr_args("{names} go too.", &[("names", &names(more))]);
        }
    }
    match stay.as_slice() {
        [] => {}
        [one] => {
            line += " ";
            line += &ghostex_i18n::tr_args("{name}, which it added, stays.", &[("name", one)]);
        }
        more => {
            line += " ";
            line += &ghostex_i18n::tr_args(
                "{names}, which it added, stay.",
                &[("names", &names(more))],
            );
        }
    }
    let phones = shown.phones_let_in_by(id);
    if !phones.is_empty() {
        line += " ";
        line += &ghostex_i18n::tr_args(
            "{names} was let in there and goes too, except where it was paired by itself. Pair it with another computer again.",
            &[("names", &names(&phones))],
        );
    }
    Some(line)
}

impl GhostexGpuiApp {
    pub(super) fn ask_about_mesh(&mut self, ask: Ask, window: &mut Window, cx: &mut Context<Self>) {
        let panel = &mut self.native_sidebar.checks.mesh;
        if panel.busy {
            return;
        }
        if panel.old {
            self.native_sidebar.checks.notice = Some("Can’t check right now".into());
            return cx.notify();
        }
        let leaves = match &ask {
            Ask::Add(new, _, None, _) if new.target.is_some() => Some(new.clone()),
            _ => None,
        };
        panel.ask = Some(ask);
        panel.notice.clear();
        panel.told.clear();
        let focus = panel.focus.get_or_insert_with(|| cx.focus_handle());
        window.focus(focus, cx);
        self.native_sidebar.checks.notice = None;
        cx.notify();
        if let Some(new) = leaves {
            self.read_whom_it_leaves(new, cx);
        }
    }

    /// Says in the open dialog whom `new` leaves behind, when it has others of its own.
    fn read_whom_it_leaves(&mut self, new: Candidate, cx: &mut Context<Self>) {
        let Some(shown) = self.native_sidebar.checks.mesh.shown.clone() else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let params = json!({"action":"status","background":true});
            let Ok(status) = call(new.target, &new.name, params).await else {
                return;
            };
            let _ = this.update(cx, |app, cx| {
                if let Some(Ask::Add(asked, _, _, easy)) = &mut app.native_sidebar.checks.mesh.ask
                    && asked.server == new.server
                    && let Some(off) = off_there(&status)
                {
                    *easy = easy.starts_off(off);
                    cx.notify();
                }
            });
            if !has_others(&status) {
                return;
            }
            let left = left_behind(&status, &shown);
            let _ = this.update(cx, |app, cx| {
                let panel = &mut app.native_sidebar.checks.mesh;
                if let Some(Ask::Add(asked, _, leaves, _)) = &mut panel.ask
                    && asked.server == new.server
                    && !panel.busy
                {
                    *leaves = Some(left);
                    cx.notify();
                }
            });
        })
        .detach();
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

    /// The computers to pick the main one from.
    fn main_choices(
        &self,
        picked: &str,
        busy: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let shown = self.native_sidebar.checks.mesh.shown.as_ref();
        let mut members: Vec<(String, String)> = shown
            .and_then(|s| s.mesh.as_ref())
            .into_iter()
            .flat_map(|m| m.members())
            .map(|m| (m.member.end.name.clone(), m.id.clone()))
            .collect();
        members.sort_by_key(|(name, id)| (name.to_lowercase(), id.clone()));
        let options = members
            .into_iter()
            .map(|(name, id)| ComputerOption {
                icon: Some(computer_icon(&id)),
                this_computer: false,
                unavailable: None,
                name,
                id,
            })
            .collect();
        computer_dropdown(
            &SettingsPalette::resolve(&self.gpui_native_dialog_palette()),
            "main-computer-choices",
            options,
            picked,
            ComputerDropdownLook {
                disabled: busy.into(),
                ..ComputerDropdownLook::fill()
            },
            |app: &mut Self, id, _, cx| {
                if let Some(Ask::Main(picked)) = &mut app.native_sidebar.checks.mesh.ask {
                    *picked = id;
                }
                cx.notify();
            },
            window,
            cx,
        )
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
            Ask::Add(new, on, leaves, easy) => {
                Operation::Add(new.clone(), *on, leaves.clone(), Some(*easy))
            }
            Ask::Main(id) => Operation::Hub(id.clone()),
            Ask::Remove(id) => Operation::Remove(id.clone()),
            Ask::StartAgain => Operation::Local(json!({"action":"forget"})),
        };
        let mut body = vec![];
        if let Ask::Add(_, on, _, easy) = ask {
            let (on, easy) = (*on, easy.on);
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
                    ghostex_i18n::tr("Agent access").into(),
                    on,
                    |app, cx| {
                        if let Some(Ask::Add(_, on, _, _)) = &mut app.native_sidebar.checks.mesh.ask
                        {
                            *on = !*on;
                        }
                        cx.notify();
                    },
                    cx,
                )
            };
            body.push(
                row.child(ghostex_i18n::tr("Agent access"))
                    .child(Self::agent_switch(on, busy))
                    .into_any_element(),
            );
            body.push(easy_fallback_row(
                &self.gpui_native_dialog_palette(),
                "mesh-add-easy",
                easy,
                busy,
                |app: &mut Self, _| {
                    if let Some(Ask::Add(_, _, _, easy)) = &mut app.native_sidebar.checks.mesh.ask {
                        easy.flip();
                    }
                },
                cx,
            ));
        }
        if let Ask::Main(picked) = ask {
            body.push(self.main_choices(picked, busy, window, cx));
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
        // What the answer does, in view under the question.
        body.insert(
            0,
            div()
                .text_size(px(UI_TEXT_BODY))
                .line_height(px(20.))
                .text_color(p.muted)
                .child(crate::app::screenshot_mode::masked_string(
                    ghostex_i18n::tr(&words.line),
                ))
                .into_any_element(),
        );
        Some(settings_dialog_sheet(
            &p,
            "mesh-dialog",
            focus,
            crate::app::screenshot_mode::masked_string(words.title),
            None,
            440.,
            None,
            20.,
            12.,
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

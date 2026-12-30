//! What turning Sync switches on, or picking a main computer, would change on the user's other
//! computers: the confirm that shows it before anything changes (`/api/previewSettingsSync`), and
//! the card that offers Everything else on the main computer. "Use <main>'s settings" on the other
//! pages asks the same way (tabs/follow_main.rs).
//!
//! CDXC:SettingsSync 2026-12-28 DECISION:
//! The coordinator, for the user (Live page Q3318, Q3319): computers whose settings differ today are never overwritten silently, so someone who already has several computers sees what will change first. Nothing is asked when nothing would change.
//! SEE-ALSO: server/src/settings_sync/own_report.rs (the answer), follow_main.rs (the copy and Go back).
use super::super::super::fields::{
    ButtonVariant, RowSpec, SettingsDialogSpec, Wait, dialog_footer, setting_row, settings_button,
    settings_dialog, settings_section, switch_control,
};
use super::super::super::palette::SettingsPalette;
use super::super::super::store::{SettingsStore, store_gxserver_rpc};
use super::{READ_TIMEOUT, SyncTab, flag, list, primary_name, text};
use ghostex_i18n::{tr, tr_args, tr_sent};
use gpui::{
    AnyElement, Context, Div, Entity, FocusHandle, FontWeight, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window, div, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};
use std::collections::BTreeSet;

const THIS: &str = "this computer";

/// What the confirm would do.
#[derive(Clone, PartialEq)]
pub(crate) enum Ask {
    /// Turn these Sync switches on (their settings keys).
    Switches(Vec<&'static str>),
    /// Pick this computer as the main one.
    Main(String),
}

struct Pending {
    ask: Ask,
    answer: Value,
    /// The switches left on in the confirm.
    chosen: BTreeSet<String>,
    show_list: bool,
    /// Not drawn yet: it opens after an answer, with the keys still on the page behind it.
    opening: bool,
}

pub(crate) struct TurnOnState {
    pending: Option<Pending>,
    /// The newest question: an answer to an older or ended one doesn't open anything.
    asked: u64,
    focus: FocusHandle,
}

impl TurnOnState {
    pub(crate) fn new(focus: FocusHandle) -> Self {
        Self {
            pending: None,
            asked: 0,
            focus,
        }
    }

    /// The page is left: a question that still waits for its answer doesn't come any more.
    pub(super) fn end(&mut self) {
        self.asked += 1;
        self.pending = None;
    }
}

pub(super) fn count_settings(count: usize) -> String {
    match count {
        1 => tr("1 setting").to_string(),
        count => tr_args("{count} settings", &[("count", &count.to_string())]).to_string(),
    }
}

/// The lines of a list of changes: a setting's name, and "before → after" at the right.
pub(super) fn change_rows(p: &SettingsPalette, changes: &[Value]) -> Vec<AnyElement> {
    changes
        .iter()
        .map(|change| {
            h_flex()
                .w_full()
                .gap(px(16.0))
                .py(px(3.0))
                .items_start()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(Hsla::from(p.foreground))
                        .child(crate::app::screenshot_mode::masked_string(text(
                            change, "title",
                        ))),
                )
                .child(
                    div()
                        .max_w(gpui::relative(0.6))
                        .text_color(Hsla::from(p.muted))
                        .child(crate::app::screenshot_mode::masked_string(format!(
                            "{} → {}",
                            text(change, "from"),
                            text(change, "to")
                        ))),
                )
                .into_any_element()
        })
        .collect()
}

/// One computer in the confirm: its name and what changes there, over the chosen switches.
struct ComputerChanges {
    name: String,
    changes: Vec<Value>,
    known: bool,
}

impl Pending {
    fn picks_main(&self) -> bool {
        matches!(self.ask, Ask::Main(_))
    }

    fn computers(&self) -> Vec<ComputerChanges> {
        let mut computers: Vec<(String, ComputerChanges)> = Vec::new();
        for category in list(&self.answer, "categories") {
            if !self.picks_main() && !self.chosen.contains(&text(&category, "settingKey")) {
                continue;
            }
            for computer in list(&category, "computers") {
                let id = text(&computer, "serverId");
                let index = computers.iter().position(|(known, _)| *known == id);
                let index = index.unwrap_or_else(|| {
                    let name = text(&computer, "name");
                    computers.push((
                        id,
                        ComputerChanges {
                            name: if flag(&computer, "thisComputer") {
                                tr(THIS).to_string()
                            } else {
                                super::short_id(&name)
                            },
                            changes: Vec::new(),
                            known: true,
                        },
                    ));
                    computers.len() - 1
                });
                let entry = &mut computers[index].1;
                entry.changes.extend(list(&computer, "changes"));
                entry.known &= flag(&computer, "known");
            }
        }
        computers
            .into_iter()
            .map(|(_, computer)| computer)
            .collect()
    }

    /// Nothing would change on any computer, and every one of them is known.
    fn changes_nothing(&self) -> bool {
        flag(&self.answer["main"], "known")
            && !list(&self.answer, "categories")
                .iter()
                .any(|category| flag(category, "merged"))
            && self
                .computers()
                .iter()
                .all(|computer| computer.known && computer.changes.is_empty())
    }
}

/// A view that shows what turning a Sync switch on, or picking a main computer, changes on the
/// user's computers before it is saved: Settings > Sync, and "Use <main>'s settings" on the other
/// pages (tabs/follow_main.rs).
pub(crate) trait AsksFirst: Sized + 'static {
    /// `None` once Settings is closed.
    fn store(&self) -> Option<Entity<SettingsStore>>;
    fn question(&mut self) -> &mut TurnOnState;
    /// The preview is being read, or is there.
    fn reading(&mut self, reading: bool);
    fn failed(&mut self, error: String, cx: &mut Context<Self>);
    /// Saves what was asked about.
    fn save(&mut self, path: &'static str, params: Value, cx: &mut Context<Self>);

    /// Asks what `ask` would change, then does it at once when nothing would, or shows the confirm.
    fn ask_first(&mut self, ask: Ask, cx: &mut Context<Self>) {
        let params = match &ask {
            Ask::Switches(keys) => json!({ "switches": keys }),
            Ask::Main(server_id) => json!({ "mainServerId": server_id }),
        };
        let Some(store) = self.store() else {
            return;
        };
        self.reading(true);
        cx.notify();
        self.question().asked += 1;
        let asked = self.question().asked;
        let this = cx.weak_entity();
        store_gxserver_rpc(
            &store,
            "/api/previewSettingsSync",
            params,
            READ_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    page.reading(false);
                    if page.question().asked != asked {
                        cx.notify();
                        return;
                    }
                    match result {
                        Ok(answer) => {
                            let chosen = match &ask {
                                Ask::Switches(keys) => {
                                    keys.iter().map(|key| key.to_string()).collect()
                                }
                                Ask::Main(_) => BTreeSet::new(),
                            };
                            page.question().pending = Some(Pending {
                                ask,
                                answer,
                                chosen,
                                show_list: false,
                                opening: true,
                            });
                            if page
                                .question()
                                .pending
                                .as_ref()
                                .is_some_and(Pending::changes_nothing)
                            {
                                page.do_what_was_asked(cx);
                            }
                        }
                        Err(error) => page.failed(error, cx),
                    }
                    cx.notify();
                });
            },
            cx,
        );
    }

    fn do_what_was_asked(&mut self, cx: &mut Context<Self>) {
        let Some(pending) = self.question().pending.take() else {
            return;
        };
        match pending.ask {
            Ask::Switches(_) => self.save(
                "/api/turnOnSettingsSync",
                json!({ "switches": pending.chosen }),
                cx,
            ),
            Ask::Main(server_id) => self.save(
                "/api/setSettingsSyncPrimary",
                json!({ "serverId": server_id }),
                cx,
            ),
        }
    }

    fn close_turn_on(&mut self, cx: &mut Context<Self>) {
        self.question().pending = None;
        cx.notify();
    }

    /// The confirm, while it is asked.
    fn render_turn_on_dialog(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let focus = self.question().focus.clone();
        if std::mem::take(&mut self.question().pending.as_mut()?.opening) {
            focus.focus(window, cx);
        }
        let pending = self.question().pending.as_ref()?;
        let p = &p.nested_dialog();
        let main = super::short_id(&text(&pending.answer["main"], "name"));
        let categories = list(&pending.answer, "categories");
        let computers = pending.computers();
        let picks_main = pending.picks_main();

        let title = match (&pending.ask, categories.as_slice()) {
            (Ask::Main(_), _) => tr_args("Make {name} your main computer?", &[("name", &main)]),
            (_, [one]) => tr_args(
                "Use {computer}'s settings for {category}?",
                &[
                    ("computer", &main),
                    ("category", &tr_sent(&text(one, "label"))),
                ],
            ),
            _ => tr_args(
                "Use {computer}'s settings on all your computers?",
                &[("computer", &main)],
            ),
        };
        let changing: Vec<String> = computers
            .iter()
            .filter(|computer| !computer.changes.is_empty())
            .map(|computer| computer.name.clone())
            .collect();
        let changing = changing.join(", ");
        let count: usize = computers
            .iter()
            .map(|computer| computer.changes.len())
            .sum();
        let main_known = flag(&pending.answer["main"], "known");
        // Put together from every computer: no list of changes, so said in words.
        let merged: Vec<&Value> = categories
            .iter()
            .filter(|category| flag(category, "merged"))
            .collect();
        // The main computer is known, but it hasn't said yet what it has for one of these.
        let main_silent = main_known
            && categories
                .iter()
                .any(|category| category["mainKnown"] == json!(false));
        let first = if !main_known {
            tr_args(
                "Your other computers and phones will use {computer}'s settings for what syncs.",
                &[("computer", &main)],
            )
        } else {
            match count {
                0 if main_silent || !merged.is_empty() => String::new(),
                0 => tr("Nothing changes on the computers Ghostex knows about.").into(),
                1 => tr_args(
                    "1 setting on {computer} changes.",
                    &[("computer", &changing)],
                ),
                count => tr_args(
                    "{count} settings on {computers} change.",
                    &[("count", &count.to_string()), ("computers", &changing)],
                ),
            }
        };
        let mut description = vec![first.to_string()];
        if !merged.is_empty() {
            let names: Vec<String> = merged
                .iter()
                .map(|category| tr_sent(&text(category, "label")))
                .collect();
            description.push(tr_args(
                "{categories}: what your computers have is put together. Where two differ, {computer}'s is used.",
                &[("categories", &names.join(", ")), ("computer", &main)],
            ));
        }
        // Spaces have a backup file of their own instead (server spaces_bridge.rs).
        if categories
            .iter()
            .any(|category| text(category, "settingKey") != "syncSpaces")
        {
            description.push(
                tr("Each computer keeps a copy of its own first, and Go back in Settings > Sync brings it back.")
                    .to_string(),
            );
        }
        description.retain(|sentence| !sentence.is_empty());
        let description = description.join(" ");
        let unknown: Vec<String> = computers
            .iter()
            .filter(|computer| !computer.known)
            .map(|computer| computer.name.clone())
            .collect();

        let mut body: Vec<AnyElement> = Vec::new();
        let muted = |line: String| {
            div()
                .text_size(px(13.0))
                .line_height(px(18.0))
                .text_color(Hsla::from(p.muted))
                .child(crate::app::screenshot_mode::masked_string(line))
                .into_any_element()
        };
        if !main_known {
            body.push(muted(tr_args(
                "{computer} has an older Ghostex or hasn't been on lately, so what changes isn't known yet. Update Ghostex there first to see it.",
                &[("computer", &main)],
            ).to_string()));
        } else if main_silent {
            body.push(muted(tr_args(
                "{computer} hasn't sent its settings for this yet, so what changes isn't known. Cancel and try again in a moment to see it.",
                &[("computer", &main)],
            ).to_string()));
        } else if !unknown.is_empty() {
            body.push(muted(tr_args(
                "Not known yet for {computers}: an older Ghostex, or not on lately. Update Ghostex there first to see what changes.",
                &[("computers", &unknown.join(", "))],
            ).to_string()));
        }
        // Several switches at once: each can be left off.
        if !picks_main && categories.len() > 1 {
            let rows = categories.iter().map(|category| {
                let key = text(category, "settingKey");
                let label = text(category, "label");
                let there = list(category, "computers");
                let count: usize = there
                    .iter()
                    .map(|computer| list(computer, "changes").len())
                    .sum();
                let on = pending.chosen.contains(&key);
                let toggled = key.clone();
                h_flex()
                    .w_full()
                    .gap(px(10.0))
                    .py(px(4.0))
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_color(Hsla::from(p.foreground))
                            .child(tr_sent(&label)),
                    )
                    .child(
                        div()
                            .text_size(px(13.0))
                            .text_color(Hsla::from(p.muted))
                            .child(match count {
                                0 if flag(category, "merged") => tr("put together").to_string(),
                                // A computer that hasn't said what it has.
                                0 if !there.iter().all(|computer| flag(computer, "known")) => {
                                    tr("not known yet").to_string()
                                }
                                0 => tr("the same").to_string(),
                                count => count_settings(count),
                            }),
                    )
                    .child(switch_control(
                        p,
                        SharedString::from(format!("sync-turn-on-{key}")),
                        label,
                        on,
                        false,
                        None,
                        move |page: &mut Self, next, _window, cx| {
                            if let Some(pending) = page.question().pending.as_mut() {
                                if next {
                                    pending.chosen.insert(toggled.clone());
                                } else {
                                    pending.chosen.remove(&toggled);
                                }
                            }
                            cx.notify();
                        },
                        cx,
                    ))
            });
            body.push(v_flex().w_full().children(rows).into_any_element());
        }
        if count > 0 {
            let show_list = pending.show_list;
            body.push(
                div()
                    .flex()
                    .child(settings_button(
                        p,
                        "sync-turn-on-show",
                        if show_list {
                            "Hide the list".to_string()
                        } else {
                            match count {
                                1 => tr("Show the setting").to_string(),
                                count => tr_args(
                                    "Show the {count} settings",
                                    &[("count", &count.to_string())],
                                )
                                .to_string(),
                            }
                        },
                        None,
                        ButtonVariant::Outline,
                        false,
                        None,
                        |page: &mut Self, _window, cx| {
                            if let Some(pending) = page.question().pending.as_mut() {
                                pending.show_list = !pending.show_list;
                            }
                            cx.notify();
                        },
                        cx,
                    ))
                    .into_any_element(),
            );
            if show_list {
                let groups = computers
                    .iter()
                    .filter(|computer| !computer.changes.is_empty())
                    .map(|computer| {
                        v_flex()
                            .w_full()
                            .pb(px(8.0))
                            .child(
                                div()
                                    .pt(px(4.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(Hsla::from(p.foreground))
                                    .child(crate::app::screenshot_mode::masked_string(
                                        // Only "this computer" is ours to write with a capital.
                                        if computer.name == tr(THIS) {
                                            capital(&computer.name)
                                        } else {
                                            computer.name.clone()
                                        },
                                    )),
                            )
                            .children(change_rows(p, &computer.changes))
                    });
                body.push(
                    div()
                        .id("sync-turn-on-list")
                        .w_full()
                        .max_h(px(260.0))
                        .overflow_y_scroll()
                        .children(groups)
                        .into_any_element(),
                );
            }
        }
        let nothing_chosen = !picks_main && pending.chosen.is_empty();
        let cancel = settings_button(
            p,
            "sync-turn-on-cancel",
            "Cancel",
            None,
            ButtonVariant::Outline,
            false,
            None,
            |page: &mut Self, _window, cx| page.close_turn_on(cx),
            cx,
        );
        let confirm = settings_button(
            p,
            "sync-turn-on-confirm",
            if picks_main {
                tr_args("Use {computer}", &[("computer", &main)]).to_string()
            } else {
                "Turn on".to_string()
            },
            None,
            ButtonVariant::Primary,
            nothing_chosen,
            None,
            |page: &mut Self, _window, cx| page.do_what_was_asked(cx),
            cx,
        );
        Some(settings_dialog(
            p,
            SettingsDialogSpec::new("sync-turn-on-dialog", title)
                .width(460.0)
                .spacing(20.0, 16.0)
                .enter_cancels()
                .description(
                    crate::app::screenshot_mode::masked_string(description).into_any_element(),
                ),
            body,
            Some(dialog_footer(vec![cancel, confirm])),
            Some(&focus),
            |page: &mut Self, _window, cx| page.close_turn_on(cx),
            window,
            cx,
        ))
    }
}

impl AsksFirst for SyncTab {
    fn store(&self) -> Option<Entity<SettingsStore>> {
        Some(self.store.clone())
    }

    fn question(&mut self) -> &mut TurnOnState {
        &mut self.turn_on
    }

    fn reading(&mut self, reading: bool) {
        self.loading = reading;
        if reading {
            self.wait = Wait::default();
        }
    }

    fn failed(&mut self, error: String, _cx: &mut Context<Self>) {
        self.error = Some(error);
    }

    fn save(&mut self, path: &'static str, params: Value, cx: &mut Context<Self>) {
        self.call(path, params, cx);
    }
}

impl SyncTab {
    /// The card that offers Everything else to a main computer whose other computers have settings
    /// of their own (the "Set things once" card offers it with the rest).
    pub(super) fn everything_else_offer(
        &mut self,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let status = self.status.clone()?;
        if !flag(&status, "offerEverythingElse") {
            return None;
        }
        let main = primary_name(Some(&status))?;
        let disabled = self.waits(cx);
        let later = settings_button(
            p,
            "sync-everything-else-later",
            "Not now",
            None,
            ButtonVariant::Outline,
            disabled,
            None,
            |page: &mut Self, _window, cx| {
                page.call(
                    "/api/answerSettingsSyncOffer",
                    json!({ "accept": false, "offer": "everythingElse" }),
                    cx,
                )
            },
            cx,
        );
        let see = settings_button(
            p,
            "sync-everything-else-see",
            "See what changes",
            None,
            ButtonVariant::Default,
            disabled,
            None,
            |page: &mut Self, _window, cx| {
                page.ask_first(Ask::Switches(vec!["syncEverythingElse"]), cx)
            },
            cx,
        );
        let row = setting_row(
            p,
            "syncOfferEverythingElse",
            RowSpec::new("Set everything else once too"),
            None,
            h_flex()
                .gap(px(8.0))
                .child(later)
                .child(see)
                .into_any_element(),
            cx,
        );
        settings_section(
            p,
            "New: Everything else",
            Some(tr_args(
                "How chats look, the sidebar, the terminal, the browser and more were set on each computer by hand. Your other computers can use {computer}'s now.",
                &[("computer", &main)],
            ).to_string().into()),
            None,
            vec![row],
        )
    }
}

fn capital(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

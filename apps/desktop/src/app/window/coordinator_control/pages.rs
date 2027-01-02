//! What the Control panel's window shows: its list of pages, the four pages, and what opens over
//! them. Saving is in coordinator_control.rs.
use super::super::native_modal_kit::*;
use super::super::settings_modal::{
    catalog::SettingOption,
    fields::{
        self, ButtonVariant, MenuRow, MoreMenu, OpenRow, RowSpec,
        row::{Here, here_line},
    },
    page::{CONTENT_GUTTER, CONTENT_MAX_WIDTH},
    rail, shell,
};
use super::super::work_kinds::{
    CARRY_ON, CLOSE_FINISHED, CONTINUE_WORKERS, KindRow, LOW_USAGE, RULES, SWITCH_TO,
    WorkKindsLook, agent_name, computer_options, kinds_of, low_usage_words, models_in_short,
    names_several, pick_label, same_kind, same_models,
};
use super::suggestion::{Suggested, suggested};
use super::{
    Ask, BOX_LINES, ControlPanel, Over, PanelAction, PanelPage, is_rules, other_list, pick, rows,
    text, words_of,
};
use crate::app::screenshot_mode::masked_string;
use ghostex_gx_chat_core::transcript::line_breaks::user_line_breaks;
use ghostex_gx_core::protocol::coordinator_icon::COORDINATOR_ICON_PATH;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, Div, Entity, FontWeight, InteractiveElement as _, IntoElement,
    KeyDownEvent, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, div, px,
};
use gpui_component::{
    h_flex,
    input::{Textarea, TextareaState},
    v_flex,
};
use serde_json::{Value, json};

/// The list of pages at the left.
const LIST_WIDTH: f32 = 196.;
/// Under this width the pages stand above, as on the phone.
const ROOMY: f32 = LIST_WIDTH + 470.;
/// The latest changes a page shows before "Show all".
const CHANGES_SHOWN: usize = 5;
/// The room for a rule's time, left of what it says.
const WHEN_WIDTH: f32 = 176.;
const SECTION_GAP: f32 = 28.;

/// When a rule counts (server/src/coordinators/standing_rules.rs).
pub(super) const TIMES: [(&str, &str); 6] = [
    ("always", "Always"),
    ("after-merge", "After merge to main"),
    ("after-done", "After any task finishes"),
    ("after-approval", "After your approval"),
    ("before-done", "Before marking done"),
    ("when-unowned", "When a task sits unowned"),
];

/// The Playbook page's switches by their name in a draft's `config`. The last two are in
/// work_kinds.rs, as Settings has them too.
pub(super) const SWITCHES: [(&str, &str, &str); 7] = [
    (
        "inboxAndPages",
        "Inbox and Live pages",
        "Questions, results and pages for you go to your Inbox.",
    ),
    (
        "workItems",
        "Work items",
        "Every task you give it has a place in the Work panel.",
    ),
    (
        "autoHeal",
        "Automatic recovery",
        "Nudges a thread that stopped before it was done.",
    ),
    (
        "reminders",
        "Follow-up reminders",
        "Reminds the coordinator when it strays from its playbook.",
    ),
    (
        "blockSubagents",
        "Keep work in Ghostex threads",
        "Work goes to threads you can open, not to helpers inside an agent.",
    ),
    (
        "replyLengthCheck",
        "Check reply length",
        "Asks for a shorter answer when one gets too long.",
    ),
    (
        "stepLines",
        "Updates in the chat",
        "One line in its chat for each step and result.",
    ),
];

impl PanelPage {
    const ALL: [Self; 4] = [Self::Overview, Self::Models, Self::Memory, Self::Playbook];

    /// The page a menu or a link names.
    pub(crate) fn named(name: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|page| page.id() == name)
            .unwrap_or_default()
    }
    fn id(self) -> &'static str {
        match self {
            Self::Overview => "overview",
            Self::Models => "models",
            Self::Memory => "memory",
            Self::Playbook => "playbook",
        }
    }
    fn title(self) -> &'static str {
        match self {
            Self::Overview => "Overview",
            Self::Models => "Models",
            Self::Memory => "Memory",
            Self::Playbook => "Playbook",
        }
    }
    fn about(self) -> &'static str {
        match self {
            Self::Overview => "What it is for, and what changed",
            Self::Models => "Who does the work, and where",
            Self::Memory => "What it must do and should know",
            Self::Playbook => "How it works",
        }
    }
    fn icon(self) -> &'static str {
        match self {
            Self::Overview => "titlebar/layout-dashboard.svg",
            Self::Models => "titlebar/cpu.svg",
            Self::Memory => "titlebar/brain.svg",
            Self::Playbook => "titlebar/book.svg",
        }
    }
}

/// "2:05 PM" today, "24 Dec, 2:05 PM" before, on this computer's clock.
fn change_time(at: &Value) -> String {
    let Ok(at) = chrono::DateTime::parse_from_rfc3339(at.as_str().unwrap_or_default()) else {
        return String::new();
    };
    let at = at.with_timezone(&chrono::Local);
    let today = at.date_naive() == chrono::Local::now().date_naive();
    crate::app::helpers::clock::moment(&at, if today { "{time}" } else { "%-d %b, {time}" })
}

pub(super) fn on_off(on: bool) -> String {
    ghostex_i18n::tr(if on { "On" } else { "Off" }).to_string()
}

/// One of `said` by its value, in the app's language.
pub(super) fn label_of(said: &[(&str, &str)], value: &str) -> String {
    said.iter()
        .find(|(known, _)| *known == value)
        .map(|(_, label)| ghostex_i18n::tr(label).to_string())
        .unwrap_or_default()
}

fn options_of<const N: usize>(said: &[(&str, &str); N]) -> [SettingOption; N] {
    said.map(|(value, label)| SettingOption {
        value: value.into(),
        label: label.into(),
    })
}

impl ControlPanel {
    fn note(&self, said: impl Into<SharedString>) -> Div {
        div()
            .text_size(px(13.))
            .line_height(px(18.85))
            .text_color(hsla(self.p.muted))
            .child(tr_text(said))
    }
    fn button(
        &self,
        id: impl Into<SharedString>,
        label: &str,
        variant: ButtonVariant,
        press: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .flex_shrink_0()
            .child(fields::settings_button(
                &self.p,
                id.into(),
                label.to_string(),
                None,
                variant,
                false,
                None,
                press,
                cx,
            ))
            .into_any_element()
    }
    fn section(
        &self,
        title: &str,
        about: Option<&'static str>,
        rows: Vec<AnyElement>,
    ) -> Option<Div> {
        fields::settings_section(
            &self.p,
            title.to_string(),
            about.map(Into::into),
            None,
            rows,
        )
    }

    // ---- What is not as in Settings ----

    /// A value of its own at `path` of the draft that isn't what Settings has.
    fn own(&self, path: &str, base: &Value) -> Option<&Value> {
        self.draft
            .pointer(path)
            .filter(|own| !own.is_null() && *own != "" && *own != base)
    }
    /// "Changed here", what Settings has, and the way back.
    fn changed_here(
        &self,
        path: &str,
        base: &Value,
        settings: Option<String>,
        cx: &mut Context<Self>,
    ) -> Option<Here> {
        self.own(path, base)?;
        let path = path.to_string();
        let back = bind_press(cx, move |this: &mut Self, _, cx| {
            this.put_own(&path, Value::Null, &Value::Null, cx)
        });
        Some(Here::Changed(back, settings.map(Into::into)))
    }
    /// The parts of the playbook that can be changed here, with their path in the draft.
    fn playbook_parts(&self) -> Vec<(String, String)> {
        let defaults = &self.data["defaults"];
        let mut parts: Vec<_> = rows(&defaults["sections"])
            .iter()
            .map(|part| {
                (
                    format!("/config/sections/{}", text(&part["id"])),
                    ghostex_i18n::tr_sent(&text(&part["label"])),
                )
            })
            .collect();
        for (key, label) in [
            ("extraRules", "Extra rules"),
            ("workerRules", "What every thread is told"),
        ] {
            parts.push((
                format!("/config/{key}"),
                ghostex_i18n::tr(label).to_string(),
            ));
        }
        parts
    }
    fn is_own_text(&self, path: &str) -> bool {
        self.draft.pointer(path).is_some_and(Value::is_string)
            && self.text_at(path).trim() != self.base_text(path).trim()
    }
    /// How many things on `page` are not as in Settings.
    fn differences(&self, page: PanelPage) -> usize {
        if !self.data.is_object() {
            return 0;
        }
        let (config, defaults) = (&self.draft["config"], &self.data["defaults"]);
        match page {
            PanelPage::Overview => usize::from(self.suggestion()),
            PanelPage::Memory => rows(&self.draft["standingRules"])
                .iter()
                .chain(rows(&self.draft["sharedStandingRules"]))
                .filter(|rule| rule["confirmed"] == false)
                .count(),
            PanelPage::Models if !self.follows_settings() => 0,
            PanelPage::Models => {
                let kinds = self.kind_rows();
                let low = &self.data["shared"]["lowUsage"];
                let carry_on = json!(self.data["shared"]["carryOn"] != false);
                let low = [
                    ("carryOn", &carry_on),
                    ("choice", &low["choice"]),
                    ("otherAgent", &low["otherAgent"]),
                ];
                kinds.iter().filter(|row| row.only || row.changed).count()
                    + low
                        .iter()
                        .filter(|(key, base)| {
                            self.own(&format!("/config/lowUsage/{key}"), base).is_some()
                        })
                        .count()
                    + config["computerRules"]
                        .as_object()
                        .map_or(0, |own| own.len())
            }
            PanelPage::Playbook => {
                let switches = SWITCHES
                    .iter()
                    .map(|(key, _, _)| *key)
                    .chain(["continueWorkers", "closeFinished"])
                    .filter(|key| !defaults[*key].is_null())
                    .filter(|key| {
                        self.own(&format!("/config/{key}"), &defaults[*key])
                            .is_some()
                    })
                    .count();
                let own_playbook = self.own("/config/mode", &defaults["mode"]).is_some();
                switches
                    + usize::from(own_playbook)
                    + self
                        .playbook_parts()
                        .iter()
                        .filter(|(path, _)| self.is_own_text(path))
                        .count()
            }
        }
    }

    // ---- The window ----

    fn list_of_pages(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.p;
        let (name, about) = self.names();
        let head = h_flex()
            .w_full()
            .min_w_0()
            .px(px(10.))
            .pt(px(8.))
            .pb(px(12.))
            .gap(px(10.))
            .items_center()
            .child(fields::settings_icon(COORDINATOR_ICON_PATH, 18., p.foreground).flex_shrink_0())
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .text_size(px(13.))
                            .line_height(px(18.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(name),
                    )
                    .children(about.map(|about| {
                        div()
                            .truncate()
                            .text_size(px(12.))
                            .line_height(px(16.))
                            .text_color(hsla(p.muted))
                            .child(about)
                    })),
            );
        let pages = PanelPage::ALL.into_iter().map(|page| {
            let marks = self.differences(page);
            div()
                .relative()
                .w_full()
                .child(rail::rail_page(
                    &p,
                    page.id(),
                    page.title(),
                    page.icon(),
                    self.page == page,
                    false,
                    bind_press(cx, move |this: &mut Self, _, cx| this.go(page, cx)),
                ))
                .when(marks > 0, |row| {
                    row.child(
                        h_flex()
                            .absolute()
                            .right(px(12.))
                            .top_0()
                            .bottom_0()
                            .items_center()
                            .child(self.marks(marks)),
                    )
                })
        });
        v_flex()
            .w(px(LIST_WIDTH))
            .h_full()
            .flex_shrink_0()
            .p(px(8.))
            .gap(px(2.))
            .rounded(px(MODAL_RADIUS_SECTION))
            .border_1()
            .border_color(hsla(p.hairline))
            .bg(hsla(p.raised))
            .child(head)
            .children(pages)
            .child(div().flex_1())
            .when(!self.fresh(), |list| {
                list.child(rail::rail_page(
                    &p,
                    "chat",
                    "Change it in the chat",
                    "modals/settings/message-circle.svg",
                    false,
                    false,
                    bind_press(cx, |this: &mut Self, _, cx| {
                        this.leave(PanelAction::Chat, cx)
                    }),
                ))
            })
            .into_any_element()
    }
    /// A dot and how many things are not as in Settings.
    fn marks(&self, count: usize) -> Div {
        h_flex()
            .items_center()
            .gap(px(5.))
            .text_size(px(12.))
            .text_color(hsla(self.p.muted))
            .child(
                div()
                    .size(px(6.))
                    .rounded_full()
                    .bg(hsla(self.p.foreground)),
            )
            .child(count.to_string())
    }
    fn names(&self) -> (String, Option<String>) {
        let name = if self.name.trim().is_empty() {
            let unnamed = if self.fresh() {
                "New coordinator"
            } else {
                "Coordinator"
            };
            ghostex_i18n::tr(unnamed).to_string()
        } else {
            masked_string(self.name.clone())
        };
        let project = (!self.project.trim().is_empty()).then(|| masked_string(&*self.project));
        (name, project)
    }
    /// The same pages above, for a narrow window.
    fn pages_above(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.p;
        let pages = PanelPage::ALL.into_iter().map(|page| {
            let on = self.page == page;
            let marked = self.differences(page) > 0;
            h_flex()
                .id(SharedString::from(format!("control-page-{}", page.id())))
                .role(gpui::Role::Tab)
                .aria_label(ghostex_i18n::tr(page.title()).to_string())
                .aria_selected(on)
                .flex_1()
                .h(px(32.))
                .items_center()
                .justify_center()
                .gap(px(6.))
                .rounded(px(MODAL_RADIUS_CONTROL))
                .cursor_pointer()
                .text_size(px(13.))
                .text_color(hsla(if on { p.foreground } else { p.muted }))
                .when(on, |tab| {
                    tab.bg(hsla(p.raised_hover)).font_weight(FontWeight::MEDIUM)
                })
                .on_press(cx, move |this: &mut Self, _, cx| this.go(page, cx))
                .child(tr_text(page.title()))
                .when(marked, |tab| {
                    tab.child(div().size(px(6.)).rounded_full().bg(hsla(p.foreground)))
                })
        });
        h_flex()
            .w_full()
            .p(px(3.))
            .gap(px(2.))
            .rounded(px(MODAL_RADIUS_SECTION))
            .border_1()
            .border_color(hsla(p.hairline))
            .bg(hsla(p.raised))
            .children(pages)
            .into_any_element()
    }
    /// ⋯: profiles, and the way back to Settings.
    fn more(&mut self, compact: bool, cx: &mut Context<Self>) -> AnyElement {
        let p = self.p;
        let names: Vec<String> = self.data["profiles"]
            .as_object()
            .into_iter()
            .flat_map(|all| all.keys().cloned())
            .collect();
        let mut list: Vec<MenuRow<Self>> = Vec::new();
        if !names.is_empty() {
            list.push(MenuRow::note("Load profile"));
            for name in names {
                let label = name.clone();
                list.push(MenuRow::action(label, move |this: &mut Self, cx| {
                    this.load_profile(&name, cx)
                }));
            }
        }
        list.push(
            MenuRow::action("Save as profile…", |this: &mut Self, cx| {
                this.show(Over::Profile, cx)
            })
            .group(),
        );
        list.push(MenuRow::action(
            "Use Settings for everything",
            |this: &mut Self, cx| this.use_settings(cx),
        ));
        if compact && !self.fresh() {
            list.push(
                MenuRow::action("Change it in the chat", |this: &mut Self, cx| {
                    this.leave(PanelAction::Chat, cx)
                })
                .group(),
            );
        }
        fields::settings_more_menu(
            self,
            &p,
            MoreMenu {
                page: "control-panel",
                key: "more",
                tooltip: "More".into(),
                size: 32.,
            },
            list,
            cx,
        )
    }
    fn header(&mut self, compact: bool, cx: &mut Context<Self>) -> AnyElement {
        let p = self.p;
        let more = self.data.is_object().then(|| self.more(compact, cx));
        let close = fields::settings_icon_button(
            &p,
            "control-close",
            fields::icon::X,
            16.,
            32.,
            ButtonVariant::Ghost,
            Some("Close".into()),
            false,
            |this: &mut Self, _, cx| this.leave(PanelAction::Close, cx),
            cx,
        );
        let (title, about) = if compact {
            (
                ghostex_i18n::tr("Control panel").to_string(),
                self.names().0,
            )
        } else {
            (
                ghostex_i18n::tr(self.page.title()).to_string(),
                ghostex_i18n::tr(self.page.about()).to_string(),
            )
        };
        h_flex()
            .w_full()
            .items_start()
            .gap(px(8.))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(20.))
                            .line_height(px(26.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(title),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(13.))
                            .line_height(px(18.))
                            .text_color(hsla(p.muted))
                            .child(about),
                    ),
            )
            .children(more)
            .child(close)
            .into_any_element()
    }
    /// Why something couldn't be read or saved, and what can be done about it.
    fn trouble(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.error.is_empty() {
            return None;
        }
        let mut line = h_flex()
            .w_full()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .flex_1()
                    .min_w(px(200.))
                    .text_size(px(13.))
                    .line_height(px(18.85))
                    .text_color(hsla(self.p.destructive))
                    .child(masked_string(ghostex_i18n::tr_sent(&self.error))),
            );
        if !self.data.is_object() {
            line = line.child(self.button(
                "control-retry",
                "Try again",
                ButtonVariant::Outline,
                |this, _, cx| {
                    this.schedule_loading_indicator(cx);
                    this.refresh(cx)
                },
                cx,
            ));
        } else if self.unsaved() && !self.fresh() {
            line = line
                .child(self.button(
                    "control-put-back",
                    "Put it back",
                    ButtonVariant::Ghost,
                    |this, _, cx| {
                        this.put_back(cx);
                        cx.notify()
                    },
                    cx,
                ))
                .child(self.button(
                    "control-retry",
                    "Try again",
                    ButtonVariant::Outline,
                    |this, _, cx| this.changed(cx),
                    cx,
                ));
        }
        Some(line.into_any_element())
    }

    // ---- Overview ----

    /// A text on a card, without a frame of its own: a press anywhere on it starts writing.
    fn bare_box(&self, input: &Entity<TextareaState>, most: usize, cx: &Context<Self>) -> Div {
        let p = &self.p;
        div()
            .w_full()
            .min_w_0()
            .text_size(px(14.))
            .line_height(px(20.))
            .child(fields::with_room_for_text(
                input,
                most,
                Textarea::new(input)
                    .appearance(false)
                    .bordered(false)
                    .focus_bordered(false)
                    .placeholder_color(hsla(p.muted))
                    .caret_color(hsla(p.foreground))
                    .w_full()
                    .px(px(0.))
                    .py(px(0.))
                    .text_size(px(14.))
                    .line_height(px(20.))
                    .text_color(hsla(p.foreground)),
                cx,
            ))
    }
    fn labelled_text(
        &mut self,
        path: &'static str,
        label: &'static str,
        placeholder: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let input = self.text_box(path, placeholder, BOX_LINES, window, cx);
        let bare = self.bare_box(&input, BOX_LINES, cx);
        let press = input.clone();
        v_flex()
            .id(SharedString::from(format!("control-text{path}")))
            .w_full()
            .px(px(fields::ROW_PADDING_X))
            .py(px(10.))
            .gap(px(4.))
            .cursor_text()
            .on_click(move |_, window, cx| {
                press.update(cx, |input, cx| input.focus(window, cx));
            })
            .child(
                div()
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .text_color(hsla(self.p.muted))
                    .child(tr_text(label)),
            )
            .child(bare)
            .into_any_element()
    }
    fn overview(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut page = Vec::new();
        if let Some(card) = self.suggestion_card(cx) {
            page.push(card);
        }
        let mut texts = vec![
            self.labelled_text("/goal", "Goal", "What should it get done?", window, cx),
            self.labelled_text(
                "/instructions",
                "Instructions",
                "What should every thread know?",
                window,
                cx,
            ),
        ];
        if self.fresh() {
            texts.push(self.labelled_text(
                "/firstRequest",
                "First request",
                "What should it start with?",
                window,
                cx,
            ));
        }
        page.extend(
            self.section("Goal and instructions", None, texts)
                .map(IntoElement::into_any_element),
        );
        if self.fresh() {
            page.extend(self.starts_with(cx));
        } else {
            page.extend(self.latest_changes(cx));
        }
        page
    }
    fn suggestion_card(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.suggestion() {
            return None;
        }
        let pending = &self.data["pending"];
        // A Ghostex from before gives no suggestion on top of what changed since.
        let stale = self.older() && pending["revision"] != self.data["revision"];
        let said = suggested(&self.data);
        let detail = match said.as_slice() {
            _ if stale => ghostex_i18n::tr("It is from before the latest changes.").to_string(),
            [] => String::new(),
            [only] => masked_string(only.text.clone()),
            [first, rest @ ..] => ghostex_i18n::tr_args(
                "{change}, and {count} more",
                &[
                    ("change", &masked_string(first.text.clone())),
                    ("count", &rest.len().to_string()),
                ],
            ),
        };
        let buttons = h_flex()
            .gap(px(8.))
            .child(self.button(
                "control-dismiss",
                "Dismiss",
                ButtonVariant::Ghost,
                |this, _, cx| this.settle(Ask::Dismiss, cx),
                cx,
            ))
            .when(!stale, |line| {
                line.child(self.button(
                    "control-look",
                    "Look",
                    ButtonVariant::Outline,
                    |this, _, cx| this.show(Over::Suggestion, cx),
                    cx,
                ))
            });
        let row = fields::settings_list_item_wrapped(
            &self.p,
            tr_text("Your coordinator suggests a change"),
            div().child(detail).into_any_element(),
            Some(buttons.into_any_element()),
        );
        self.section("", None, vec![row])
            .map(IntoElement::into_any_element)
    }
    fn latest_changes(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = &self.p;
        // An older Ghostex lists the switches alone.
        let older: Vec<Value>;
        let all = match self.data["history"].as_array() {
            Some(all) => all.as_slice(),
            None => {
                older = rows(&self.data["changes"])
                    .iter()
                    .map(|change| {
                        let mut change = change.clone();
                        let to = if change["isOn"] == true { "on" } else { "off" };
                        change["text"] = json!(format!("{} turned {to}", text(&change["label"])));
                        change
                    })
                    .collect();
                &older
            }
        };
        let shown = if self.all_changes {
            all.len()
        } else {
            CHANGES_SHOWN
        };
        let mut list: Vec<AnyElement> = all
            .iter()
            .take(shown)
            .map(|change| {
                let number = change["number"].as_u64().unwrap_or_default();
                let undone = change["undoneAt"].as_str().is_some_and(|at| !at.is_empty());
                let detail = if undone {
                    ghostex_i18n::tr("Undone").to_string()
                } else {
                    let who = if change["by"] == "you" {
                        "You"
                    } else {
                        "Coordinator"
                    };
                    format!("{}, {}", ghostex_i18n::tr(who), change_time(&change["at"]))
                };
                let undo = (!undone && change["canUndo"] == true).then(|| {
                    self.button(
                        format!("control-undo-{number}"),
                        "Undo",
                        ButtonVariant::Ghost,
                        move |this, _, cx| this.ask(Ask::Undo(number), cx),
                        cx,
                    )
                });
                let said = ghostex_i18n::tr_sent(change["text"].as_str().unwrap_or_default());
                div()
                    .when(undone, |row| row.opacity(0.5))
                    .child(fields::settings_list_item_wrapped(
                        p,
                        masked_string(said),
                        div().child(detail).into_any_element(),
                        undo,
                    ))
                    .into_any_element()
            })
            .collect();
        if list.is_empty() {
            return None;
        }
        if all.len() > shown {
            list.push(
                h_flex()
                    .id("control-all-changes")
                    .w_full()
                    .min_h(px(40.))
                    .px(px(fields::ROW_PADDING_X))
                    .items_center()
                    .cursor_pointer()
                    .hover(move |row| row.bg(hsla(p.raised_hover)))
                    .text_size(px(13.))
                    .text_color(hsla(p.muted))
                    .role(gpui::Role::Button)
                    .on_press(cx, |this: &mut Self, _, cx| {
                        this.all_changes = true;
                        cx.notify()
                    })
                    .child(tr_text("Show all"))
                    .into_any_element(),
            );
        }
        self.section("Latest changes", None, list)
            .map(IntoElement::into_any_element)
    }
    /// What a coordinator that isn't started yet begins with, page by page.
    fn starts_with(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let changed = |page: PanelPage| match self.differences(page) {
            0 => None,
            1 => Some(ghostex_i18n::tr("1 thing changed here").to_string()),
            count => Some(ghostex_i18n::tr_args(
                "{count} things changed here",
                &[("count", &count.to_string())],
            )),
        };
        let models = changed(PanelPage::Models).unwrap_or_else(|| {
            let first = self.kind_rows().into_iter().find_map(|row| {
                let model = rows(&row.kind["models"]).first().map(pick_label)?;
                Some((text(&row.kind["name"]), model))
            });
            match first {
                Some((kind, model)) => ghostex_i18n::tr_args(
                    "As in Settings. {kind} starts with {model}",
                    &[("kind", ghostex_i18n::tr(&kind)), ("model", &model)],
                ),
                None => ghostex_i18n::tr("As in Settings").to_string(),
            }
        });
        let count = |list: &str| rows(&self.draft[list]).len() + self.given(list).len();
        let own = count("standingRules") + count("memory");
        let all = count("sharedStandingRules") + count("sharedMemory");
        let memory = match (own, all) {
            (0, 0) => ghostex_i18n::tr("Nothing yet").to_string(),
            (0, all) => ghostex_i18n::tr_args(
                "{count} from all coordinators in {project}",
                &[
                    ("count", &all.to_string()),
                    ("project", &masked_string(&*self.project)),
                ],
            ),
            (1, 0) => ghostex_i18n::tr("1 rule or note").to_string(),
            (own, _) => ghostex_i18n::tr_args(
                "{count} rules and notes",
                &[("count", &(own + all).to_string())],
            ),
        };
        let playbook = changed(PanelPage::Playbook).unwrap_or_else(|| {
            ghostex_i18n::tr("Ghostex's, every switch as in Settings").to_string()
        });
        let list = [
            (PanelPage::Models, models),
            (PanelPage::Memory, memory),
            (PanelPage::Playbook, playbook),
        ]
        .into_iter()
        .map(|(page, detail)| {
            fields::settings_open_row(
                &self.p,
                format!("control-starts-{}", page.id()),
                OpenRow {
                    title: page.title().into(),
                    detail: Some(detail),
                    ..OpenRow::default()
                },
                move |this: &mut Self, _, cx| this.go(page, cx),
                cx,
            )
        })
        .collect();
        self.section("It starts with", None, list)
            .map(IntoElement::into_any_element)
    }

    // ---- Models ----

    /// Settings' kinds of work as this coordinator uses them, and those it has beside them.
    pub(super) fn kind_rows(&self) -> Vec<KindRow> {
        let own = rows(&self.draft["config"]["work"]);
        let mut all: Vec<KindRow> = kinds_of(&self.data["shared"])
            .into_iter()
            .map(|base| {
                let instead = own
                    .iter()
                    .find(|kind| kind["id"] == base["id"] && kind["only"] != true);
                let Some(instead) = instead else {
                    return KindRow {
                        kind: base,
                        ..KindRow::default()
                    };
                };
                let mut kind = instead.clone();
                kind["name"] = base["name"].clone();
                if rows(&kind["models"]).is_empty() {
                    kind["models"] = base["models"].clone();
                }
                let settings = (!same_models(&kind, &base)).then(|| models_in_short(&base).into());
                KindRow {
                    changed: !same_kind(&kind, &base),
                    settings,
                    kind,
                    only: false,
                }
            })
            .collect();
        // One without models of its own starts the focused work's, as its threads do.
        let focused = all
            .iter()
            .find(|row| row.kind["id"] == "hard")
            .map(|row| row.kind["models"].clone())
            .unwrap_or_default();
        for kind in own.iter().filter(|kind| kind["only"] == true) {
            let mut kind = kind.clone();
            if rows(&kind["models"]).is_empty() {
                kind["models"] = focused.clone();
            }
            all.push(KindRow {
                kind,
                only: true,
                ..KindRow::default()
            });
        }
        all
    }
    fn own_switch(
        &self,
        id: &'static str,
        (label, description): (&'static str, &'static str),
        path: String,
        base: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.p;
        let on = self
            .draft
            .pointer(&path)
            .and_then(Value::as_bool)
            .unwrap_or(base);
        let here = self.changed_here(&path, &json!(base), Some(on_off(base)), cx);
        let control = fields::switch_control(
            &p,
            format!("{id}-switch"),
            label,
            on,
            false,
            None,
            move |this: &mut Self, next, _, cx| this.put_own(&path, json!(next), &json!(base), cx),
            cx,
        );
        let spec = RowSpec::new(label).description(description).here(here);
        fields::editor_switch_row(&p, id, spec, control)
    }
    /// When usage runs low, as in Settings.
    fn low_usage(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.p;
        let shared = self.data["shared"].clone();
        let own = self.draft["config"]["lowUsage"].clone();
        let kinds: Vec<Value> = self.kind_rows().into_iter().map(|row| row.kind).collect();
        let mut list = Vec::new();
        // Only a list of models has a next one.
        if names_several(&kinds) {
            list.push(self.own_switch(
                "coordinator-panel-carry-on",
                CARRY_ON,
                "/config/lowUsage/carryOn".into(),
                shared["carryOn"] != false,
                cx,
            ));
        }
        let base = shared["lowUsage"]["choice"].clone();
        let choice = text(if own["choice"].is_null() {
            &base
        } else {
            &own["choice"]
        });
        let here = self.changed_here(
            "/config/lowUsage/choice",
            &base,
            Some(label_of(&LOW_USAGE, &text(&base))),
            cx,
        );
        let control = fields::settings_segmented(
            &p,
            "coordinator-panel-low-usage",
            &options_of(&LOW_USAGE),
            Some(choice.as_str()),
            move |this: &mut Self, next, _, cx| {
                this.put_own("/config/lowUsage/choice", json!(next), &base, cx)
            },
            cx,
        );
        list.push(fields::editor_row(
            &p,
            "coordinator-panel-low-usage",
            RowSpec::new("When an agent runs low")
                .description(low_usage_words(&choice))
                .here(here)
                .stacked(self.stacked),
            control,
        ));
        if choice == "switch" {
            let base = shared["lowUsage"]["otherAgent"].clone();
            let agent = text(if own["otherAgent"].is_null() {
                &base
            } else {
                &own["otherAgent"]
            });
            let options: Vec<_> = rows(&self.data["agents"])
                .iter()
                .map(|agent| SettingOption {
                    label: ghostex_i18n::tr_args(
                        "{agent}, matched by kind",
                        &[("agent", &agent_name(&text(&agent["name"])))],
                    ),
                    value: text(&agent["agentId"]),
                })
                .collect();
            let name = text(&pick(&self.data["agents"], "agentId", &base)["name"]);
            let settings = (!name.is_empty()).then(|| agent_name(&name).to_string());
            let here = self.changed_here("/config/lowUsage/otherAgent", &base, settings, cx);
            let control = fields::settings_select(
                self,
                &p,
                "coordinator-panel-switch-to",
                &options,
                &agent,
                Some(240.),
                false,
                None,
                move |this, next, _, cx| {
                    this.put_own("/config/lowUsage/otherAgent", json!(next), &base, cx)
                },
                w,
                cx,
            );
            list.push(fields::editor_row(
                &p,
                "coordinator-panel-switch-to",
                RowSpec::new(SWITCH_TO.0)
                    .description(SWITCH_TO.1)
                    .dependent()
                    .here(here),
                control,
            ));
        }
        self.section("When usage runs low", None, list)
            .map(IntoElement::into_any_element)
    }
    /// Where threads run: a rule per computer, as in Settings.
    fn computer_rules(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.p;
        let options = options_of(&RULES);
        let mut list = Vec::new();
        for computer in rows(&self.data["computerRules"].clone()) {
            let (id, name) = (text(&computer["serverId"]), text(&computer["name"]));
            if id.is_empty() {
                continue;
            }
            let base = text(&computer["rule"]);
            let own = self.draft["config"]["computerRules"][&id]["rule"].clone();
            let rule = own.as_str().unwrap_or(&base).to_string();
            let label = if computer["local"] == true {
                ghostex_i18n::tr_args("{name} (this computer)", &[("name", &name)])
            } else {
                name.clone()
            };
            let back = id.clone();
            let here = own.is_string().then(|| {
                let back = bind_press(cx, move |this: &mut Self, _, cx| {
                    this.put_rule(&back, None, cx)
                });
                Here::Changed(back, Some(label_of(&RULES, &base).into()))
            });
            let element = format!("coordinator-panel-computer-{id}");
            let control = fields::settings_select(
                self,
                &p,
                element.clone(),
                &options,
                &rule,
                Some(200.),
                false,
                None,
                move |this, next, _, cx| {
                    let next =
                        (next != base).then(|| json!({ "name": name.clone(), "rule": next }));
                    this.put_rule(&id, next, cx)
                },
                w,
                cx,
            );
            let mut spec = RowSpec::named(label).here(here);
            if computer["offline"] == true {
                spec = spec.description("Not connected now.");
            }
            list.push(fields::editor_row(&p, element, spec, control));
        }
        self.section(
            "Where threads run",
            Some("When agents may start work on each computer."),
            list,
        )
        .map(IntoElement::into_any_element)
    }
    fn models(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if !self.follows_settings() {
            let old =
                "Update Ghostex on that computer to change this coordinator's thread models here.";
            return vec![self.note(old).into_any_element()];
        }
        let look = WorkKindsLook {
            palette: self.p,
            rows: self.kind_rows(),
            agents: rows(&self.data["agents"]).to_vec(),
            no_room: self.data["noRoom"].clone(),
            computers: computer_options(&self.data["computerRules"]),
            own_kinds: true,
            lists: true,
            coming: false,
        };
        let list = self.kinds.update(cx, |kinds, cx| {
            kinds.show(look);
            kinds.rows(|_| true, cx)
        });
        let add = h_flex()
            .w_full()
            .justify_end()
            .child(fields::settings_button(
                &self.p,
                "coordinator-panel-add-kind",
                "Add kind of work",
                Some(fields::icon::PLUS),
                ButtonVariant::Outline,
                false,
                None,
                |this: &mut Self, window, cx| {
                    this.kinds.update(cx, |kinds, cx| kinds.add(window, cx));
                },
                cx,
            ));
        let mut page = Vec::new();
        page.extend(
            self.section(
                "Thread models",
                Some("As in Settings, until you change one here."),
                list,
            )
            .map(|section| section.child(add).into_any_element()),
        );
        page.extend(self.low_usage(w, cx));
        page.extend(self.computer_rules(w, cx));
        page
    }

    // ---- Memory ----

    // CDXC:Coordinators 2026-12-13 DECISION (W181, Live page `7b9c504139d87808eceab3da55adc9a1`):
    // Standing rules live inside the Memory page (zero new Control panel tab).
    // CDXC:Coordinators 2027-01-02: one list of rules and one of notes, with the ones of all the
    // project's coordinators (MEM-1, 2026-12-27) among them, each saying so.
    fn memory(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut page = Vec::new();
        for rules in [true, false] {
            let (own, title, about, add) = if rules {
                (
                    "standingRules",
                    "Rules",
                    "What it must do, and when.",
                    "Add a rule",
                )
            } else {
                ("memory", "Notes", "What it should know.", "Add a note")
            };
            let mut all: Vec<(&'static str, usize, Value)> = Vec::new();
            for list in [other_list(own), own] {
                let found = rows(&self.draft[list]).iter().cloned().enumerate();
                all.extend(found.map(|(at, row)| (list, at, row)));
            }
            // What it heard in the chat and the user hasn't kept yet comes first.
            all.sort_by_key(|(_, _, row)| row["confirmed"] != false);
            let given = self.given(other_list(own));
            let mut list: Vec<AnyElement> = given.iter().map(|row| self.given_row(row)).collect();
            list.extend(
                all.into_iter()
                    .map(|(list, at, row)| self.memory_row(list, at, Some(row), w, cx)),
            );
            // One that was removed meanwhile stays in its own list.
            let writing = self
                .edit
                .as_ref()
                .filter(|edit| edit.was.is_none())
                .map(|edit| edit.list)
                .filter(|list| [own, other_list(own)].contains(list));
            list.push(match writing {
                Some(to) => self.memory_row(to, rows(&self.draft[to]).len(), None, w, cx),
                None => self.add_to_memory(own, add, cx),
            });
            page.extend(
                self.section(title, Some(about), list)
                    .map(IntoElement::into_any_element),
            );
        }
        page
    }
    /// A rule or note of all the project's coordinators, in the panel of a new one (`given`).
    fn given_row(&self, row: &Value) -> AnyElement {
        let when = row["when"].as_str().map(|when| {
            let (_, label) = TIMES
                .iter()
                .find(|(time, _)| *time == when)
                .unwrap_or(&TIMES[0]);
            div()
                .w(px(WHEN_WIDTH))
                .flex_shrink_0()
                .text_size(px(13.))
                .line_height(px(20.))
                .text_color(hsla(self.p.muted))
                .child(tr_text(*label))
        });
        let said = v_flex()
            .flex_1()
            .min_w_0()
            .gap(px(4.))
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .text_size(px(14.))
                    .line_height(px(20.))
                    .child(masked_string(words_of(row))),
            )
            .child(self.for_all_line());
        let line = h_flex()
            .w_full()
            .min_h(px(44.))
            .px(px(fields::ROW_PADDING_X))
            .py(px(11.))
            .gap(px(12.))
            .items_start();
        if self.stacked && when.is_some() {
            line.child(v_flex().flex_1().min_w_0().children(when).child(said))
        } else {
            line.children(when).child(said)
        }
        .into_any_element()
    }
    /// Says under a rule or note that all the project's coordinators have it.
    fn for_all_line(&self) -> Div {
        h_flex()
            .items_center()
            .gap(px(6.))
            .text_size(px(12.))
            .line_height(px(16.))
            .text_color(hsla(self.p.muted))
            .child(fields::settings_icon(
                "modals/settings/users.svg",
                13.,
                self.p.muted,
            ))
            .child(self.all_coordinators())
    }
    fn add_to_memory(
        &self,
        list: &'static str,
        label: &'static str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.p;
        h_flex()
            .id(SharedString::from(format!("control-add-{list}")))
            .role(gpui::Role::Button)
            .aria_label(ghostex_i18n::tr(label).to_string())
            .w_full()
            .min_h(px(44.))
            .px(px(fields::ROW_PADDING_X))
            .gap(px(10.))
            .items_center()
            .cursor_pointer()
            .hover(move |row| row.bg(hsla(p.raised_hover)))
            .text_size(px(14.))
            .text_color(hsla(p.muted))
            .on_press(cx, move |this: &mut Self, window, cx| {
                this.write_row(list, None, window, cx)
            })
            .child(fields::settings_icon(fields::icon::PLUS, 15., p.muted))
            .child(tr_text(label))
            .into_any_element()
    }
    /// One rule or note: `row` as it stands at `at` of `list`, or the one that is being added.
    fn memory_row(
        &mut self,
        list: &'static str,
        at: usize,
        row: Option<Value>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.p;
        let id = format!("control-{list}-{at}");
        let group: SharedString = id.clone().into();
        let heard = row.as_ref().is_some_and(|row| row["confirmed"] == false);
        let for_all = list.starts_with("shared");
        let when = is_rules(list).then(|| self.when(&id, list, row.clone(), w, cx));
        let writing = self
            .edit
            .as_ref()
            .filter(|edit| edit.list == list && edit.was == row)
            .map(|edit| (edit.input.clone(), edit.changed));
        let mut said = v_flex().flex_1().min_w_0().gap(px(4.));
        let is_writing = writing.is_some();
        let changed = writing.as_ref().is_some_and(|(_, changed)| *changed);
        match (writing, &row) {
            (Some((input, _)), now) => {
                let now = now.as_ref().filter(|_| changed).map(words_of);
                said = said
                    .children(now.map(|now| {
                        div()
                            .w_full()
                            .min_w_0()
                            .text_size(px(14.))
                            .line_height(px(20.))
                            .child(masked_string(now))
                    }))
                    .child(self.bare_box(&input, BOX_LINES, cx))
            }
            (None, Some(row)) => {
                let edit = row.clone();
                said = said.child(
                    div()
                        .id(SharedString::from(format!("{id}-text")))
                        .w_full()
                        .min_w_0()
                        .text_size(px(14.))
                        .line_height(px(20.))
                        .cursor_text()
                        .on_press(cx, move |this: &mut Self, window, cx| {
                            this.write_row(list, Some(edit.clone()), window, cx)
                        })
                        .child(masked_string(words_of(row))),
                )
            }
            (None, None) => {}
        }
        let small = |line: Div| {
            line.text_size(px(12.))
                .line_height(px(16.))
                .text_color(hsla(p.muted))
        };
        if heard && !changed {
            said = said.child(small(div()).child(tr_text("It heard this in the chat. Keep it?")));
        }
        if for_all {
            said = said.child(self.for_all_line());
        }
        if changed {
            said = said.child(self.changed_meanwhile(&id, cx));
        }
        let mut line = h_flex()
            .group(group.clone())
            .w_full()
            .min_h(px(44.))
            .px(px(fields::ROW_PADDING_X))
            .py(px(11.))
            .gap(px(12.))
            .items_start();
        if self.stacked && when.is_some() {
            line = line.child(v_flex().flex_1().min_w_0().children(when).child(said));
        } else {
            line = line.children(when).child(said);
        }
        let Some(row) = row.filter(|_| !changed) else {
            return line.into_any_element();
        };
        if heard {
            let (keep, drop) = (row.clone(), row);
            return line
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .gap(px(8.))
                        .child(self.button(
                            format!("{id}-drop"),
                            "Remove",
                            ButtonVariant::Ghost,
                            move |this, _, cx| this.put_row(list, &drop, None, cx),
                            cx,
                        ))
                        .child(self.button(
                            format!("{id}-keep"),
                            "Keep",
                            ButtonVariant::Outline,
                            move |this, _, cx| {
                                let mut kept = keep.clone();
                                kept["confirmed"] = json!(true);
                                this.put_row(list, &keep, Some(kept), cx)
                            },
                            cx,
                        )),
                )
                .into_any_element();
        }
        // An older Ghostex has no lists for all of a project's coordinators.
        let can_move = self.draft[other_list(list)].is_array();
        let tools = h_flex()
            .flex_shrink_0()
            .my(px(-5.))
            .gap(px(2.))
            .when(!is_writing, |tools| {
                tools
                    .opacity(0.)
                    .group_hover(group, |tools| tools.opacity(1.))
            })
            .children(can_move.then(|| {
                let moved = row.clone();
                let tip: SharedString = if for_all {
                    tr_text("Only in this coordinator")
                } else {
                    self.all_coordinators()
                };
                fields::settings_icon_button(
                    &p,
                    SharedString::from(format!("{id}-move")),
                    if for_all {
                        "titlebar/user.svg"
                    } else {
                        "modals/settings/users.svg"
                    },
                    15.,
                    30.,
                    ButtonVariant::Ghost,
                    Some(tip),
                    false,
                    move |this: &mut Self, _, cx| this.move_row(list, &moved, cx),
                    cx,
                )
            }))
            .child({
                let edit = row.clone();
                fields::settings_icon_button(
                    &p,
                    SharedString::from(format!("{id}-edit")),
                    fields::icon::PENCIL,
                    15.,
                    30.,
                    ButtonVariant::Ghost,
                    Some("Edit".into()),
                    false,
                    move |this: &mut Self, window, cx| {
                        this.write_row(list, Some(edit.clone()), window, cx)
                    },
                    cx,
                )
            })
            .child(fields::settings_icon_button(
                &p,
                SharedString::from(format!("{id}-remove")),
                fields::icon::TRASH,
                15.,
                30.,
                ButtonVariant::Ghost,
                Some("Remove".into()),
                false,
                move |this: &mut Self, _, cx| this.put_row(list, &row, None, cx),
                cx,
            ));
        line.child(tools).into_any_element()
    }
    /// Under what was typed in a rule or note that the coordinator or another device changed or
    /// removed.
    fn changed_meanwhile(&self, id: &str, cx: &mut Context<Self>) -> Div {
        h_flex()
            .w_full()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .flex_1()
                    .min_w(px(160.))
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .child(tr_text("This was changed or removed meanwhile.")),
            )
            .child(self.button(
                format!("{id}-discard"),
                "Discard",
                ButtonVariant::Ghost,
                |this, _, cx| {
                    this.drop_typed();
                    this.error.clear();
                    cx.notify()
                },
                cx,
            ))
            .child(self.button(
                format!("{id}-keep-mine"),
                "Keep mine",
                ButtonVariant::Outline,
                |this, _, cx| this.keep_mine(cx),
                cx,
            ))
    }
    fn all_coordinators(&self) -> SharedString {
        if self.project.trim().is_empty() {
            return tr_text("All coordinators in this project");
        }
        ghostex_i18n::tr_args(
            "All coordinators in {project}",
            &[("project", &masked_string(&*self.project))],
        )
        .into()
    }
    /// When a rule counts: plain words that open a list of times.
    fn when(
        &mut self,
        id: &str,
        list: &'static str,
        rule: Option<Value>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.p;
        let now = match &rule {
            Some(rule) => text(&rule["when"]),
            None => self.new_when.to_string(),
        };
        let now = TIMES
            .iter()
            .find(|(time, _)| *time == now)
            .unwrap_or(&TIMES[0]);
        let select: SharedString = format!("{id}-when").into();
        let open = self.fields.open_select.as_ref() == Some(&select)
            || self.fields.pending_open_select.as_ref() == Some(&select);
        let frame = div().w(px(WHEN_WIDTH)).flex_shrink_0();
        if open {
            return frame
                .my(px(-7.))
                .ml(px(-10.))
                .child(fields::settings_select(
                    self,
                    &p,
                    select,
                    &options_of(&TIMES),
                    now.0,
                    Some(WHEN_WIDTH),
                    false,
                    None,
                    move |this, next, _, cx| {
                        let next = TIMES.iter().find(|(time, _)| *time == next);
                        let Some((next, _)) = next else { return };
                        match &rule {
                            None => this.new_when = next,
                            Some(was) => {
                                let mut rule = was.clone();
                                rule["when"] = json!(next);
                                this.put_row(list, was, Some(rule), cx);
                            }
                        }
                        cx.notify();
                    },
                    w,
                    cx,
                ))
                .into_any_element();
        }
        frame
            .child(
                h_flex()
                    .id(SharedString::from(format!("{id}-time")))
                    .role(gpui::Role::Button)
                    .aria_label(ghostex_i18n::tr(now.1).to_string())
                    .min_h(px(20.))
                    .gap(px(5.))
                    .items_center()
                    .cursor_pointer()
                    .text_size(px(13.))
                    .line_height(px(20.))
                    .text_color(hsla(p.muted))
                    .hover(move |line| line.text_color(hsla(p.foreground)))
                    .on_press(cx, move |this: &mut Self, _, cx| {
                        this.fields.close_select();
                        this.fields.pending_open_select = Some(select.clone());
                        cx.notify();
                    })
                    .child(tr_text(now.1))
                    .child(fields::settings_icon(
                        fields::icon::CHEVRON_DOWN,
                        13.,
                        p.muted,
                    )),
            )
            .into_any_element()
    }

    // ---- Playbook ----

    fn playbook(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = self.p;
        let defaults = self.data["defaults"].clone();
        let mut switches: Vec<AnyElement> = SWITCHES
            .into_iter()
            // A computer on an older version refuses a switch it doesn't know.
            .filter(|(key, _, _)| defaults[*key].is_boolean())
            .map(|(key, label, about)| {
                self.own_switch(
                    key,
                    (label, about),
                    format!("/config/{key}"),
                    defaults[key] == true,
                    cx,
                )
            })
            .collect();
        if self.follows_settings() {
            for (id, words, key) in [
                (
                    "coordinator-panel-continue-workers",
                    CONTINUE_WORKERS,
                    "continueWorkers",
                ),
                (
                    "coordinator-panel-close-finished",
                    CLOSE_FINISHED,
                    "closeFinished",
                ),
            ] {
                let base = defaults[key] == true;
                switches.push(self.own_switch(id, words, format!("/config/{key}"), base, cx));
            }
        }
        let mut page: Vec<AnyElement> = self
            .section("Switches", None, switches)
            .map(IntoElement::into_any_element)
            .into_iter()
            .collect();

        const WHOSE: [(&str, &str); 2] = [("ghostex", "Ghostex's"), ("custom", "My own")];
        let base = json!(if defaults["mode"] == "custom" {
            "custom"
        } else {
            "ghostex"
        });
        let own = match self.draft["config"]["mode"].as_str() {
            Some("") | None => text(&base),
            Some(own) => own.to_string(),
        };
        let here = self.own("/config/mode", &base).is_some().then(|| {
            let back = bind_press(cx, |this: &mut Self, _, cx| {
                this.draft["config"]["mode"] = json!("");
                this.changed(cx)
            });
            Here::Changed(back, Some(label_of(&WHOSE, &text(&base)).into()))
        });
        let whose = fields::settings_segmented(
            &p,
            "control-playbook",
            &options_of(&WHOSE),
            Some(own.as_str()),
            move |this: &mut Self, next, _, cx| {
                this.draft["config"]["mode"] = if base == next { json!("") } else { json!(next) };
                this.changed(cx)
            },
            cx,
        );
        let mut list = vec![fields::editor_row(
            &p,
            "control-playbook",
            RowSpec::new("Playbook").here(here).stacked(self.stacked),
            whose,
        )];
        let mut parts = self.playbook_parts();
        if own == "custom" {
            // Its own playbook has no parts of Ghostex's and nothing to add to them.
            parts.retain(|(path, _)| path == "/config/workerRules");
            let path = "/config/customPrompt";
            let input = self.text_box(
                path,
                "Write the whole playbook yourself.",
                BOX_LINES * 2,
                w,
                cx,
            );
            let bare = self.bare_box(&input, BOX_LINES * 2, cx);
            list.push(
                div()
                    .id("control-own-playbook")
                    .w_full()
                    .min_h(px(120.))
                    .px(px(fields::ROW_PADDING_X))
                    .py(px(12.))
                    .cursor_text()
                    .on_click(move |_, window, cx| {
                        input.update(cx, |input, cx| input.focus(window, cx));
                    })
                    .child(bare)
                    .into_any_element(),
            );
        }
        for (path, label) in parts {
            list.push(self.playbook_part(path, label, cx));
        }
        let read = fields::settings_button(
            &p,
            "control-read",
            "Read it all",
            Some(fields::icon::EYE),
            ButtonVariant::Outline,
            false,
            None,
            |this: &mut Self, _, cx| {
                this.preview = None;
                this.show(Over::Read { threads: false }, cx);
                this.ask(Ask::Preview, cx)
            },
            cx,
        );
        page.extend(
            fields::settings_section(
                &p,
                "Playbook",
                Some("How it works, in writing.".into()),
                Some(read),
                list,
            )
            .map(IntoElement::into_any_element),
        );
        page
    }
    /// A part of the playbook: a row that opens its text.
    fn playbook_part(&self, path: String, label: String, cx: &mut Context<Self>) -> AnyElement {
        let p = self.p;
        let here = self.is_own_text(&path).then(|| {
            let id: SharedString = format!("control-part{path}").into();
            let path = path.clone();
            let back = bind_press(cx, move |this: &mut Self, _, cx| {
                this.use_base_text(&path, cx)
            });
            here_line(&p, &id, Here::Changed(back, None))
        });
        let open = path.clone();
        h_flex()
            .id(SharedString::from(format!("control-open{path}")))
            .role(gpui::Role::Button)
            .aria_label(ghostex_i18n::tr(&label).to_string())
            .w_full()
            .min_h(px(fields::ROW_MIN_HEIGHT))
            .px(px(fields::ROW_PADDING_X))
            .py(px(10.))
            .gap(px(12.))
            .items_center()
            .cursor_pointer()
            .hover(move |row| row.bg(hsla(p.raised_hover)))
            .on_press(cx, move |this: &mut Self, _, cx| {
                this.show(Over::Text(open.clone()), cx)
            })
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(4.))
                    .child(div().text_size(px(14.)).child(tr_text(label)))
                    .children(here),
            )
            .child(fields::settings_icon(fields::icon::CHEVRON_RIGHT, 16., p.muted).flex_shrink_0())
            .into_any_element()
    }

    // ---- What opens over a page ----

    fn over_header(
        &self,
        title: String,
        note: Option<String>,
        controls: Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        fields::sub_page_header(
            &self.p,
            fields::SubPageHeader {
                id: "control-over".into(),
                back: self.page.title().into(),
                icon: None,
                title: title.into(),
                tag: None,
                note: note.map(Into::into),
                controls,
            },
            |this: &mut Self, _, cx| this.show(Over::Nothing, cx),
            cx,
        )
    }
    /// How many lines of text fit under a page's header.
    fn lines_over(window: &Window) -> usize {
        ((f32::from(window.viewport_size().height) - 220.) / 20.).clamp(8., 60.) as usize
    }
    fn text_page(
        &mut self,
        path: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let p = self.p;
        let label = self
            .playbook_parts()
            .into_iter()
            .find(|(part, _)| part == path)
            .map(|(_, label)| ghostex_i18n::tr(&label).to_string())
            .unwrap_or_default();
        let note = (path == "/config/workerRules")
            .then(|| ghostex_i18n::tr("Counts for threads it starts from now on.").to_string());
        let header = self.over_header(label, note, Vec::new(), cx);
        let hint = match path {
            "/config/extraRules" => "What should it do beyond the playbook?",
            "/config/workerRules" => "What should every thread be told?",
            _ => "",
        };
        let lines = Self::lines_over(window);
        let input = self.text_box(path, hint, lines, window, cx);
        let text = fields::settings_textarea(
            &p,
            &input,
            fields::textarea_height(lines),
            lines,
            false,
            false,
            window,
            cx,
        );
        let here = self.is_own_text(path).then(|| {
            let path = path.to_string();
            let back = bind_press(cx, move |this: &mut Self, _, cx| {
                this.use_base_text(&path, cx)
            });
            here_line(&p, &"control-over".into(), Here::Changed(back, None))
        });
        vec![
            header,
            v_flex()
                .w_full()
                .gap(px(10.))
                .child(text)
                // Its room is kept, so the first letter typed moves nothing.
                .child(div().min_h(px(16.)).children(here))
                .into_any_element(),
        ]
    }
    fn read_page(
        &mut self,
        threads: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let p = self.p;
        const READERS: [(&str, &str); 2] = [("coordinator", "Coordinator"), ("threads", "Threads")];
        let who = fields::settings_segmented(
            &p,
            "control-readers",
            &options_of(&READERS),
            Some(if threads { "threads" } else { "coordinator" }),
            |this: &mut Self, next, _, cx| {
                this.show(
                    Over::Read {
                        threads: next == "threads",
                    },
                    cx,
                )
            },
            cx,
        );
        let header = self.over_header(
            ghostex_i18n::tr("Playbook").to_string(),
            Some(
                ghostex_i18n::tr(if threads {
                    "What every thread it starts reads"
                } else {
                    "What the coordinator reads"
                })
                .to_string(),
            ),
            vec![who],
            cx,
        );
        let Some((guide, worker)) = &self.preview else {
            return vec![header, modal_spinner(p.muted)];
        };
        let (id, shown) = if threads {
            ("control-read-threads", worker.trim().to_string())
        } else {
            let parts = [
                user_line_breaks(&self.text_at("/goal")),
                user_line_breaks(&self.text_at("/instructions")),
                guide.clone(),
            ];
            let parts: Vec<_> = parts
                .iter()
                .map(|part| part.trim())
                .filter(|part| !part.is_empty())
                .collect();
            ("control-read-coordinator", parts.join("\n\n"))
        };
        let room = f32::from(window.viewport_size().height) - 190.;
        vec![
            header,
            MarkdownBox::new(id, shown, &p)
                .framed()
                .scrolls_within(room.max(180.))
                .into_any_element(),
        ]
    }
    fn suggestion_page(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = self.p;
        let header = self.over_header(
            ghostex_i18n::tr("Your coordinator suggests a change").to_string(),
            Some(ghostex_i18n::tr("Nothing has changed yet.").to_string()),
            Vec::new(),
            cx,
        );
        let list = suggested(&self.data)
            .into_iter()
            .enumerate()
            .map(|(at, Suggested { page, text, words })| {
                v_flex()
                    .w_full()
                    .px(px(fields::ROW_PADDING_X))
                    .py(px(12.))
                    .gap(px(4.))
                    .child(div().text_size(px(14.)).child(masked_string(text)))
                    .child(
                        div()
                            .text_size(px(12.))
                            .line_height(px(16.))
                            .text_color(hsla(p.muted))
                            .child(tr_text(page.title())),
                    )
                    .when(!words.trim().is_empty(), |row| {
                        row.child(
                            div().pt(px(6.)).child(
                                MarkdownBox::new(format!("control-suggested-{at}"), words, &p)
                                    .typed()
                                    .framed()
                                    .scrolls_within(260.),
                            ),
                        )
                    })
                    .into_any_element()
            })
            .collect();
        let card = self.section("", None, list);
        let buttons = h_flex()
            .w_full()
            .justify_end()
            .gap(px(8.))
            .child(self.button(
                "control-suggestion-dismiss",
                "Dismiss",
                ButtonVariant::Ghost,
                |this, _, cx| this.settle(Ask::Dismiss, cx),
                cx,
            ))
            .child(self.button(
                "control-suggestion-use",
                "Use it",
                ButtonVariant::Primary,
                |this, _, cx| this.use_suggestion(cx),
                cx,
            ));
        vec![
            header,
            v_flex()
                .w_full()
                .gap(px(12.))
                .children(card)
                .child(buttons)
                .into_any_element(),
        ]
    }
    fn profile_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.p;
        let id: SharedString = "control-profile-name".into();
        let name = fields::FieldStates::text_state(
            self,
            &id,
            "",
            Some("Name"),
            |_: &mut Self, _, _, cx| cx.notify(),
            window,
            cx,
        );
        let typed = name.read(cx).value().trim().to_string();
        let row = fields::editor_row(
            &p,
            "control-profile-name",
            RowSpec::new("Name"),
            fields::settings_text_input(&p, &name, Some(260.), false, window, cx),
        );
        let body = self
            .section("", None, vec![row])
            .map(IntoElement::into_any_element);
        let save = fields::settings_button(
            &p,
            "control-profile-save",
            "Save",
            None,
            ButtonVariant::Primary,
            typed.is_empty(),
            Some("Enter a name first.".into()),
            move |this: &mut Self, _, cx| this.ask(Ask::SaveProfile(typed.clone()), cx),
            cx,
        );
        let about = self.note("Keeps the models, the switches and the playbook. What it is for and what it remembers stay here.");
        let focus = self.focus.clone();
        fields::settings_dialog_sheet(
            &p,
            "control-profile",
            &focus,
            tr_text("Save as profile"),
            Some(about.into_any_element()),
            440.,
            None,
            16.,
            12.,
            false,
            body.into_iter().collect(),
            Some(
                h_flex()
                    .w_full()
                    .justify_end()
                    .child(save)
                    .into_any_element(),
            ),
            |this: &mut Self, _, cx| this.show(Over::Nothing, cx),
            window,
            cx,
        )
    }

    fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.fields.open_select.is_some() {
            self.fields.close_select();
        } else if self.edit.as_ref().is_some_and(|edit| !edit.changed) {
            self.drop_typed();
            window.focus(&self.focus, cx);
        } else if self.over != Over::Nothing {
            self.show(Over::Nothing, cx);
        } else {
            self.close_from_corner(window, cx)
        }
        cx.notify();
    }
}

impl Render for ControlPanel {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.show_changed_row(w, cx);
        let p = self.p;
        let width = f32::from(w.viewport_size().width);
        let compact = width < ROOMY;
        let list_width = if compact { 0. } else { LIST_WIDTH };
        self.stacked = width - list_width - CONTENT_GUTTER * 2. - shell::BODY_PADDING < 480.;
        let gutter = if compact { 4. } else { CONTENT_GUTTER };
        let column = || {
            v_flex()
                .w_full()
                .max_w(px(CONTENT_MAX_WIDTH + CONTENT_GUTTER * 2.))
                .min_w_0()
                .pl(px(gutter))
                .pr(px(gutter + shell::BODY_PADDING))
        };

        let content = if !self.data.is_object() {
            let waits = self.loading_visible && self.error.is_empty();
            waits
                .then(|| {
                    h_flex()
                        .items_center()
                        .gap(px(8.))
                        .child(modal_spinner(p.muted))
                        .child(self.note("Loading Control panel…"))
                        .into_any_element()
                })
                .into_iter()
                .collect()
        } else {
            match self.over.clone() {
                Over::Text(path) => self.text_page(&path, w, cx),
                Over::Read { threads } => self.read_page(threads, w, cx),
                Over::Suggestion => self.suggestion_page(cx),
                Over::Nothing | Over::Profile => match self.page {
                    PanelPage::Overview => self.overview(w, cx),
                    PanelPage::Models => self.models(w, cx),
                    PanelPage::Memory => self.memory(w, cx),
                    PanelPage::Playbook => self.playbook(w, cx),
                },
            }
        };
        // A page that opened over this one has its own name and way back.
        let own_header =
            self.data.is_object() && !matches!(self.over, Over::Nothing | Over::Profile);
        let gap = if own_header { 16. } else { SECTION_GAP };
        let body = column()
            .gap(px(gap))
            .pt(px(4.))
            .pb(px(12.))
            .children(self.trouble(cx))
            .children(content);
        let head = column()
            .flex_shrink_0()
            .pb(px(14.))
            .gap(px(12.))
            .child(self.header(compact, cx))
            .when(compact, |head| head.child(self.pages_above(cx)));
        let list = if compact {
            div().into_any_element()
        } else {
            self.list_of_pages(cx)
        };
        let page = v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .when(!own_header, |page| page.child(head))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(
                        div()
                            .id("control-body")
                            .size_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .child(body),
                    )
                    .child(modal_edge_scrollbar(&self.scroll)),
            );
        let dialog = match self.over {
            Over::Profile => Some(self.profile_dialog(w, cx)),
            _ => self.kinds.update(cx, |kinds, cx| kinds.dialog(w, cx)),
        };
        shell::settings_surface("coordinator-controls", &p)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, w, cx| {
                if e.keystroke.key == "escape" {
                    this.escape(w, cx)
                }
            }))
            .child(shell::settings_layout(list, page))
            .children(dialog)
    }
}

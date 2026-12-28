//! The card for a rules file an agent doesn't read to the end: who stops where, what falls away,
//! and what to do about it. gxserver finds it (server/src/agents_hub/rules_file_cut.rs, which holds
//! the limits); the words are put together here so they come in the person's language.
//! SEE-ALSO: the phone's apps/mobile/app/src/screens/settings/agentsHub/RulesFileCard.tsx (the same words).
use super::super::native_modal_kit::hsla;
use super::library_ui::*;
use super::model::*;
use super::widgets::{HubButtonSize, HubButtonVariant, hub_button};
use super::window::{AgentsHubModalCommand, GpuiAgentsHubModalWindow};
use ghostex_i18n::{tr, tr_args};
use gpui::{
    AnyElement, Context, IntoElement, ParentElement as _, SharedString, Styled as _, div, px,
};
use gpui_component::{h_flex, v_flex};

/// "Antigravity misses part of AGENTS.md".
fn card_title(file: &HubRulesFile) -> String {
    match file.readers.as_slice() {
        [only] => tr_args(
            "{agent} misses part of {file}",
            &[("agent", &only.name), ("file", &file.name)],
        ),
        [first, .., last] => tr_args(
            "{first} and {second} miss part of {file}",
            &[
                ("first", &first.name),
                ("second", &last.name),
                ("file", &file.name),
            ],
        ),
        [] => file.name.clone(),
    }
}

/// How far one agent reads, and what it never sees.
fn reader_line(reader: &HubRulesReader) -> String {
    let limit = reader.limit_kb.to_string();
    let percent = reader.percent.to_string();
    let numbers = [
        ("agent", reader.name.as_str()),
        ("limit", limit.as_str()),
        ("percent", percent.as_str()),
    ];
    let shared = !reader.with.is_empty();
    if shared && reader.percent == 0 {
        return tr_args(
            "{agent} reads {limit} KB of rules in all, and other files fill that. It never sees this one.",
            &numbers,
        );
    }
    let read = if shared {
        tr_args(
            "{agent} reads {limit} KB of rules in all, so only the first {percent}% of this file.",
            &numbers,
        )
    } else {
        tr_args(
            "{agent} reads the first {limit} KB, {percent}% of this file.",
            &numbers,
        )
    };
    let lost = match reader.heading.as_deref() {
        Some(heading) => tr_args(
            "It never sees “{heading}” and what comes after.",
            &[("heading", heading)],
        ),
        None => tr("It never sees the end.").to_string(),
    };
    format!("{read} {lost}")
}

/// The words the new chat starts with, not sent.
fn shorten_prompt(file: &HubRulesFile) -> String {
    let Some(reader) = file.readers.first() else {
        return String::new();
    };
    let limit = reader.limit_bytes.to_string();
    let size = file.size_bytes.to_string();
    let others = reader.with.join(", ");
    let words = [
        ("file", file.name.as_str()),
        ("agent", reader.name.as_str()),
        ("limit", limit.as_str()),
        ("size", size.as_str()),
        ("others", others.as_str()),
        ("heading", reader.heading.as_deref().unwrap_or_default()),
    ];
    let why = if !reader.with.is_empty() {
        tr_args(
            "Please shorten {file}. {agent} reads only {limit} bytes of rules files in all, and {others} count too, so part of {file} never reaches it. Bring them under {limit} bytes together.",
            &words,
        )
    } else if reader.heading.is_some() {
        tr_args(
            "Please shorten {file}. {agent} reads only the first {limit} of its {size} bytes, so the rules from “{heading}” on never reach it. Bring it under {limit} bytes.",
            &words,
        )
    } else {
        tr_args(
            "Please shorten {file}. {agent} reads only the first {limit} of its {size} bytes, so the end never reaches it. Bring it under {limit} bytes.",
            &words,
        )
    };
    let how = tr_args(
        "Keep what every task needs, with the most important rules first. Move rules for one area into files of their own, and say in {file} when to read each one. Don't drop a rule or change what it means without asking me: show me first what you want to cut.",
        &words,
    );
    format!("{why}\n\n{how}")
}

impl GpuiAgentsHubModalWindow {
    pub(crate) fn rules_file_row(
        &self,
        problem: &HubProblem,
        file: &HubRulesFile,
        index: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let hp = self.hp;
        let title = h_flex()
            .min_w_0()
            .flex_wrap()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .min_w_0()
                    .text_size(px(14.0))
                    .line_height(px(19.0))
                    .text_color(hsla(hp.foreground))
                    .child(masked(card_title(file))),
            )
            .children(
                problem
                    .place
                    .as_ref()
                    .map(|place| tag(&hp, masked(place.machine_name.clone()))),
            );
        let lines = file.readers.iter().map(|reader| {
            div()
                .w_full()
                .text_size(px(13.0))
                .line_height(px(18.0))
                .text_color(hsla(hp.muted))
                .child(masked(reader_line(reader)))
        });
        let project = problem
            .place
            .as_ref()
            .map(|place| place.project_path.clone())
            .or_else(|| self.project_path());
        let ask = {
            let machine_id = problem.place.as_ref().map(|place| place.machine_id.clone());
            let draft = shorten_prompt(file);
            hub_button(
                &hp,
                SharedString::from(format!("agents-hub-rules-ask-{index}")),
                HubButtonVariant::Quiet,
                HubButtonSize::Small,
                None,
                Some(SharedString::from(tr("Ask an agent to shorten it"))),
                project.is_none(),
                move |this: &mut Self, _window, cx| {
                    if let Some(project_path) = project.clone() {
                        this.send(
                            AgentsHubModalCommand::NewChat {
                                machine_id: machine_id.clone(),
                                project_path,
                                draft: draft.clone(),
                            },
                            cx,
                        );
                    }
                },
                cx,
            )
        };
        let open = {
            let target = HubFileTarget {
                path: file.path.clone(),
                title: file.name.clone(),
                subtitle: match problem.place.as_ref() {
                    Some(place) => format!("{} · {}", place.machine_name, file.path),
                    None => file.path.clone(),
                },
                line: file.readers.first().map(|reader| reader.line),
                place: problem.place.clone(),
                ..HubFileTarget::default()
            };
            hub_button(
                &hp,
                SharedString::from(format!("agents-hub-rules-open-{index}")),
                HubButtonVariant::Outline,
                HubButtonSize::Small,
                None,
                Some(SharedString::from(tr("Open it there"))),
                false,
                move |this: &mut Self, window, cx| {
                    this.open_view(HubView::File(target.clone()), window, cx)
                },
                cx,
            )
        };
        let hide = {
            let place = problem.place.clone();
            hub_button(
                &hp,
                SharedString::from(format!("agents-hub-rules-hide-{index}")),
                HubButtonVariant::Outline,
                HubButtonSize::Small,
                None,
                Some(SharedString::from(tr("Hide for this project"))),
                self.busy.contains("hideRulesFileCut"),
                move |this: &mut Self, _window, cx| {
                    this.fix_at(place.as_ref(), "hideRulesFileCut".into(), None, cx)
                },
                cx,
            )
        };
        h_flex()
            .w_full()
            .items_start()
            .gap(px(12.0))
            .px(px(14.0))
            .py(px(12.0))
            .child(
                div()
                    .flex_shrink_0()
                    .w(px(24.0))
                    .h(px(19.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(attention_dot(&hp)),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(4.0))
                    .child(title)
                    .children(lines)
                    .child(
                        h_flex()
                            .pt(px(6.0))
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(ask)
                            .child(open)
                            .child(hide),
                    ),
            )
            .into_any_element()
    }
}

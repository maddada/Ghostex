//! The reading page of a skill an agent brought with it: its name, its whole description and its
//! text. The agent owns the file, so nothing here changes it.
//!
//! CDXC:AgentLauncher 2026-12-28 DECISION:
//! User, on the list "Built into Antigravity" whose rows did nothing on a click: "pls let me click here to read those". Every row of that list opens this page, for every agent; Back returns to the same place in the list.
//! SEE-ALSO: the phone opens the same file in its viewer (apps/mobile/app/src/screens/settings/agentsHub/ListViews.tsx, `BuiltInView`).
use super::super::native_modal_kit::{MarkdownBox, MarkdownColors, hsla};
use super::library_dialogs::skill_body;
use super::library_file::toolbar_button;
use super::library_ui::*;
use super::model::*;
use super::widgets::*;
use super::window::{AgentsHubModalCommand, GpuiAgentsHubModalWindow};
use gpui::{AnyElement, Context, IntoElement, ParentElement as _, Styled as _, Window, div, px};
use gpui_component::v_flex;
use serde_json::json;

/// The skill the reading page shows, and its text once gxserver sent it.
pub(crate) struct HubReading {
    /// Which opening this is, so a late answer for the skill before lands nowhere.
    opening: u64,
    text: ReadingText,
}

enum ReadingText {
    Loading,
    Text(String),
    /// Why there is only the description.
    Missing(String),
}

const NO_TEXT: &str = "This is all there is to read: the skill's text isn't on this computer.";

impl GpuiAgentsHubModalWindow {
    pub(crate) fn load_reading(&mut self, target: &HubReadTarget, cx: &mut Context<Self>) {
        self.file_openings += 1;
        let opening = self.file_openings;
        let on_disk = !target.skill_file.is_empty();
        self.reading = Some(HubReading {
            opening,
            text: if on_disk {
                ReadingText::Loading
            } else {
                ReadingText::Missing(NO_TEXT.into())
            },
        });
        if !on_disk {
            return;
        }
        let params = self.with_project(json!({ "path": target.skill_file }));
        self.rpc(
            "/api/readAgentsHubFile",
            params,
            move |this, result, _window, _cx| {
                let Some(reading) = this
                    .reading
                    .as_mut()
                    .filter(|reading| reading.opening == opening)
                else {
                    return;
                };
                reading.text = match result {
                    Ok(answer) if answer["tooBig"].as_bool() == Some(true) => {
                        ReadingText::Missing("The skill's text is too long to show here.".into())
                    }
                    Ok(answer) if answer["exists"].as_bool() == Some(true) => {
                        let text = skill_body(answer["content"].as_str().unwrap_or("")).trim();
                        if text.is_empty() {
                            ReadingText::Missing("This is all there is to read: the skill has no text besides its description.".into())
                        } else {
                            ReadingText::Text(text.to_string())
                        }
                    }
                    Ok(_) => ReadingText::Missing(NO_TEXT.into()),
                    Err(error) => {
                        ReadingText::Missing(format!("Couldn't open the skill's text. {error}"))
                    }
                };
            },
            cx,
        );
    }

    pub(crate) fn render_built_in_skill(
        &mut self,
        target: HubReadTarget,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let hp = self.hp;
        let subtitle = self
            .library
            .as_ref()
            .map(|library| whose(library, &target))
            .unwrap_or_default();
        let head = v_flex()
            .flex_shrink_0()
            .w_full()
            .max_w(px(PAGE_MAX_WIDTH))
            .mx_auto()
            .px(px(PAGE_SIDE))
            .pt(px(22.0))
            .pb(px(16.0))
            .gap(px(8.0))
            .children(self.render_back(cx))
            .child(detail_head(
                &hp,
                Some(lead_icon(&hp, ICON_BOOK)),
                &target.name,
                &subtitle,
                self.reading_actions(&target, cx),
            ));
        let page = match self.reading.as_ref().map(|reading| &reading.text) {
            Some(ReadingText::Text(text)) => reading_markdown(&target.description, text),
            Some(ReadingText::Missing(why)) => {
                reading_markdown(&target.description, &format!("*{}*", plain_markdown(why)))
            }
            _ => reading_markdown(&target.description, "*Opening the skill's text…*"),
        };
        let colors = MarkdownColors {
            light: hp.light,
            foreground: hsla(hp.foreground),
            muted: hsla(hp.muted),
            panel: hsla(hp.raised),
            hairline: hsla(hp.line),
        };
        page_frame()
            .child(head)
            .child(
                div().flex_1().min_h_0().w_full().child(
                    MarkdownBox::new(
                        format!("agents-hub-reading-{}", target.skill_file),
                        page,
                        colors,
                    )
                    .text_size(14.0)
                    .fills_page(PAGE_MAX_WIDTH, PAGE_SIDE),
                ),
            )
            .into_any_element()
    }

    /// Copy path and Open folder, as on a shared skill's page.
    fn reading_actions(&self, target: &HubReadTarget, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if target.skill_file.is_empty() {
            return Vec::new();
        }
        let hp = self.hp;
        let copied = self.path_copied();
        let copy = target.skill_file.clone();
        let open = target.skill_file.clone();
        vec![
            toolbar_button(
                &hp,
                "agents-hub-reading-copy-path",
                if copied { ICON_CHECK } else { ICON_COPY },
                if copied {
                    "Path copied"
                } else {
                    "Copy file path"
                },
                false,
                move |this: &mut Self, _window, cx| this.copy_path(copy.clone(), cx),
                cx,
            ),
            toolbar_button(
                &hp,
                "agents-hub-reading-open-folder",
                ICON_FOLDER_OPEN,
                "Open containing folder",
                false,
                move |this: &mut Self, _window, cx| {
                    this.send(AgentsHubModalCommand::OpenPath { path: open.clone() }, cx)
                },
                cx,
            ),
        ]
    }
}

/// Where the skill comes from, and that it is only here to read.
fn whose(library: &HubAnswer, target: &HubReadTarget) -> String {
    let agent = library.agent_name(&target.agent_id);
    let owner = target
        .folder_of
        .as_ref()
        .map(|owner| library.agent_name(owner));
    let from = match (&owner, &target.plugin) {
        (Some(owner), Some(plugin)) => {
            format!("From {owner}'s {plugin} plugin; {agent} uses it too.")
        }
        (Some(owner), None) => format!("Comes with {owner}; {agent} uses it too."),
        (None, Some(plugin)) => format!("From {agent}'s {plugin} plugin."),
        (None, None) => format!("Comes with {agent}."),
    };
    format!("{from} You can read it here, but not change it.")
}

/// The page as one Markdown text, so the description and the skill scroll together.
fn reading_markdown(description: &str, text: &str) -> String {
    let description = plain_markdown(description);
    if description.is_empty() {
        return format!("{text}\n");
    }
    format!("**When agents use it**\n\n{description}\n\n---\n\n{text}\n")
}

/// `text` with the signs Markdown would act on written out: a description is plain words, and
/// names such as `mcp__browser__*` must not turn bold.
fn plain_markdown(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.trim().chars() {
        if matches!(
            ch,
            '\\' | '`' | '*' | '_' | '[' | ']' | '#' | '~' | '|' | '$' | '!'
        ) {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

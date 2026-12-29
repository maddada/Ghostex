//! Moves the question forms still open in the old coordinator's chat: each becomes a Live page that
//! asks the same in the new coordinator.
//!
//! CDXC:Coordinators 2026-12-28 WHY:
//! A form lives in the chat that wrote it, so it cannot move itself. It used to arrive as a to-do with only its title: the description, the choices, the recommendation and the user's For later were gone, and somebody who puts questions off for days came back to a list they could not answer. A Live page holds a whole form, answers to the new coordinator and moves on again as it is; a to-do holds one question, without a note or an answer in the user's own words beside its choices.

use std::path::{Path, PathBuf};

use ghostex_gx_chat_core::questions::form_links::{link_runs, plain_words, shown_label};
use ghostex_gx_chat_core::questions::resource_index::ResourceEntry;
use ghostex_gx_chat_core::transcript::links::{classify_link_href, LinkTarget};
use ghostex_gx_chat_core::transcript::question_forms::{
    FormQuestion, QuestionForm, DEFAULT_FORM_TITLE,
};
use ghostex_gx_protocol::snooze::INDEFINITE_MS;

use super::*;
use crate::session_chat_open_questions::{OpenForm, PutOff};

/// The old coordinator's chat, as the moved forms name it.
pub(super) struct Source<'a> {
    pub session: &'a Value,
    pub title: &'a str,
    pub global_ref: &'a str,
    /// Where this gxserver answers, for the pages' addresses.
    pub base_url: &'a str,
    /// The forms that still wait, and the ids of all the chat can read back.
    pub open: Vec<OpenForm>,
    pub known: &'a HashSet<String>,
    /// Lowercased ids of the forms and pages the user took off the list.
    pub removed: &'a HashSet<String>,
    pub resources: &'a [ResourceEntry],
}

pub(super) struct Transfer {
    pub moved: Vec<Value>,
    pub pages: NewPages,
    /// What a form whose words are gone becomes.
    pub todos: Vec<NeedsYouItem>,
}

/// The page files written for forms before the import commits, deleted again when it never does.
#[derive(Default)]
pub(super) struct NewPages {
    root_dir: PathBuf,
    /// `(form id, page id)`.
    written: Vec<(String, String)>,
}

impl NewPages {
    pub(super) fn written(&self) -> &[(String, String)] {
        &self.written
    }

    pub(super) fn keep(&mut self) {
        self.written.clear();
    }
}

impl Drop for NewPages {
    fn drop(&mut self) {
        for (_, page_id) in &self.written {
            crate::visual_pages::discard_page(&self.root_dir, page_id);
        }
    }
}

pub(super) fn transfer(
    state: &Arc<AppState>,
    mut source: Source<'_>,
    dest_ref: &str,
    put_offs: &[PutOff],
    tag_state: &mut TransferTagState,
    dry_run: bool,
) -> Result<Transfer, DomainStateError> {
    let mut out = Transfer {
        moved: Vec::new(),
        pages: NewPages {
            root_dir: state.paths.root_dir.clone(),
            written: Vec::new(),
        },
        todos: Vec::new(),
    };
    for open in std::mem::take(&mut source.open) {
        let form = open.form;
        let tags: Vec<String> = (form.questions.iter())
            .map(|question| match question.tag.trim() {
                "" => tag_state.fresh(),
                tag => tag_state.assign(tag),
            })
            .collect();
        let title = form_title(&form);
        let mut row = moved_row(&form.id, &tags, &title);
        if !dry_run {
            let page_id = write_page(
                state,
                &source,
                dest_ref,
                &form,
                &tags,
                &title,
                open.asked_at,
            )?;
            row["url"] = json!(format!("{}/visual/{page_id}", source.base_url));
            out.pages.written.push((form.id, page_id));
        }
        out.moved.push(row);
    }
    // One only the index still knows: its reply is in a transcript the chat no longer reads.
    for entry in source.resources {
        if entry.kind != "form"
            || entry.status != "waiting"
            || source.known.contains(&entry.id)
            || source.removed.contains(&entry.id.to_ascii_lowercase())
        {
            continue;
        }
        let mut tags: Vec<String> = entry.tags.iter().map(|tag| tag_state.assign(tag)).collect();
        if tags.is_empty() {
            tags.push(tag_state.fresh());
        }
        let title = match entry.title.trim() {
            "" => format!("Open question from {}", source.title),
            title => title.to_string(),
        };
        let mut row = moved_row(&entry.id, &tags, &title);
        row["textMissing"] = json!(true);
        out.moved.push(row);
        out.todos.push(NeedsYouItem {
            tag: tags[0].clone(),
            title,
            detail: format!(
                "Moved from a question form in the chat \"{}\" ({}). Its text can't be read back: open that chat for the choices. Tags: {}.",
                source.title,
                source.global_ref,
                tags.join(", ")
            ),
            asked_at: asked_iso(entry.at_ms).unwrap_or_else(now_iso),
            // The user was told about it where it was asked.
            notified: true,
            snoozed_until: (put_offs.iter())
                .find(|put_off| put_off.id == entry.id)
                .map(|put_off| put_off.until.unwrap_or(INDEFINITE_MS))
                .map(crate::session_needs_you::snooze_end_iso),
            kind: crate::session_needs_you::REMINDER_KIND.to_string(),
            ..NeedsYouItem::default()
        });
    }
    Ok(out)
}

fn moved_row(id: &str, tags: &[String], title: &str) -> Value {
    json!({ "id": id, "tag": tags.first(), "tags": tags, "title": title })
}

fn asked_iso(at_ms: Option<i64>) -> Option<String> {
    let asked = chrono::DateTime::from_timestamp_millis(at_ms?)?;
    Some(asked.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
}

/// The form's own title, or its first question when it was given none.
fn form_title(form: &QuestionForm) -> String {
    let title = match form.title.trim() {
        "" | DEFAULT_FORM_TITLE => &form.questions[0].title,
        title => title,
    };
    let title = plain_words(title).trim().to_string();
    // The Inbox leaves out a page that is titled like an agent's own task.
    if crate::session_chat_open_questions::is_agent_task_page(&title) {
        return format!("Question: {title}");
    }
    title
}

fn write_page(
    state: &Arc<AppState>,
    source: &Source<'_>,
    dest_ref: &str,
    form: &QuestionForm,
    tags: &[String],
    title: &str,
    asked_at: Option<i64>,
) -> Result<String, DomainStateError> {
    let folder = Path::new(source.session["cwd"].as_str().unwrap_or("/"));
    let prepare = |pictures: Option<&Path>| {
        crate::visual_pages::prepare_written_page(&page_html(form, tags, title, pictures))
    };
    let failed = |error: String| {
        DomainStateError::corrupt_state(format!(
            "Could not write the Live page for \"{title}\": {error}"
        ))
    };
    // Pictures that are too large together must not cost the question.
    let page = (prepare(Some(folder)).or_else(|_| prepare(None))).map_err(failed)?;
    let mut marks = vec![
        ("importedFromSessionRef", json!(source.global_ref)),
        ("importedAt", json!(now_iso())),
    ];
    // It waits since it was asked, not since the move.
    if let Some(asked) = asked_iso(asked_at) {
        marks.push(("createdAt", json!(asked)));
    }
    crate::visual_pages::publish_system_page(state, title, &page, Some(dest_ref), &marks)
        .map_err(|error| failed(error.to_string()))
}

/// The form as a question page, each question with its own tag of `tags`.
fn page_html(form: &QuestionForm, tags: &[String], title: &str, pictures: Option<&Path>) -> String {
    let mut body = String::new();
    for (question, tag) in form.questions.iter().zip(tags) {
        body.push_str(&format!(
            "<gx-question {}>\n",
            question_attributes(question, tag)
        ));
        if !question.detail.trim().is_empty() {
            body.push_str(&format!(
                "<p style=\"white-space:pre-wrap\">{}</p>\n",
                words_html(question.detail.trim(), pictures)
            ));
        }
        for choice in &question.choices {
            let label = shown_label(&choice.label).unwrap_or_else(|| choice.label.clone());
            let recommended = if choice.recommended {
                " recommended"
            } else {
                ""
            };
            body.push_str(&format!(
                "<gx-choice value=\"{}\"{recommended}>{}",
                esc_html(&choice.value),
                esc_html(&label)
            ));
            if !choice.detail.trim().is_empty() {
                body.push_str(&format!(
                    "<small style=\"white-space:pre-wrap\">{}</small>",
                    words_html(choice.detail.trim(), pictures)
                ));
            }
            body.push_str("</gx-choice>\n");
        }
        body.push_str("</gx-question>\n");
    }
    let title = esc_html(title);
    format!(
        "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
         {}\n<title>{title}</title>\n</head>\n<body>\n<gx-questions>\n\
         <header><h1>{title}</h1></header>\n{body}</gx-questions>\n</body>\n</html>\n",
        crate::visual_pages::PAGE_VERSION_META_TAG
    )
}

fn question_attributes(question: &FormQuestion, tag: &str) -> String {
    let mut attributes = format!("tag=\"{}\"", esc_html(tag));
    // No `name`, so the answer comes under the title: a form's own name may be the number it was
    // asked under, which the new coordinator uses for another question.
    let title = title_words(&question.title);
    attributes.push_str(&format!(" title=\"{}\"", esc_html(&title)));
    if question.multiple {
        attributes.push_str(" multiple");
    }
    if question.text {
        attributes.push_str(" type=\"text\"");
    }
    if !question.placeholder.is_empty() {
        attributes.push_str(&format!(
            " placeholder=\"{}\"",
            esc_html(&question.placeholder)
        ));
    }
    if question.no_preselect {
        attributes.push_str(" preselect=\"false\"");
    }
    attributes
}

/// A question's title, whose links to the web the page draws itself.
fn title_words(title: &str) -> String {
    link_runs(title)
        .into_iter()
        .map(|run| match run.href {
            Some(href) if is_web(&href) && href != run.text => format!("[{}]({href})", run.text),
            href => with_path(run.text, href.as_deref()),
        })
        .collect()
}

/// A link's words, and behind them the file they open: a page opens no files of this computer.
fn with_path(words: String, href: Option<&str>) -> String {
    match href {
        Some(href) if href != words && !is_web(href) => format!("{words} ({href})"),
        _ => words,
    }
}

/// A form's words as its card shows them: only links are read, everything else stands as written
/// (gx-chat-core's questions/form_links.rs). A link to a picture shows the picture, which the page
/// then keeps; `pictures` is the chat's folder, or `None` to leave them out.
fn words_html(text: &str, pictures: Option<&Path>) -> String {
    let mut html = String::new();
    for run in link_runs(text) {
        let href = run.href.as_deref();
        if let Some(href) = href.filter(|href| is_web(href)) {
            let words = esc_html(&run.text);
            html.push_str(&format!("<a href=\"{}\">{words}</a>", esc_html(href)));
            continue;
        }
        let picture =
            (href.map(classify_link_href).zip(pictures)).and_then(|(link, folder)| match link {
                LinkTarget::File(path) => crate::visual_pages::picture_source(&path, folder),
                _ => None,
            });
        let Some(picture) = picture else {
            html.push_str(&esc_html(&with_path(run.text, run.href.as_deref())));
            continue;
        };
        // The mark of a Markdown image.
        if html.ends_with('!') {
            html.pop();
        }
        let words = esc_html(&run.text);
        html.push_str(&format!("<img alt=\"{words}\" src=\"{picture}\">"));
    }
    html
}

fn is_web(href: &str) -> bool {
    let href = href.to_ascii_lowercase();
    href.starts_with("https://") || href.starts_with("http://")
}

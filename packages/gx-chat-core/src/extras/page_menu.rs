//! A Live page's own menu: which rows it has, under which headings, in what order, with their words
//! and icons. The open page's ⋯ menu and every row the page has somewhere (Recent, the Inbox, Catch
//! up) are built from this one list.
//!
//! CDXC:LivePages 2026-12-26 DECISION:
//! User, of a done page in Recent whose menu had only Show in chat: "show all the options i get if i open that page and look on the top right of it or click the 3 dots there. and allow me to also unanswer a page which just takes it out of answered state (doesn't take agent anything) then i do my edits and send it againt othat agent". So a row has what the open page has, and Take back answer stands first on an answered one. Only the open page has Find in page, Export as PDF, Reload, the switch of its theme, Keep open, Hide and Close: they act on what is on screen.
//! SEE-ALSO: apps/desktop/src/app/window/visual_page_modal/more_menu_panel.rs (the open page's
//! menu), inbox_menu.rs (the rows of the lists), server/src/visual_pages/take_back.rs (what taking
//! an answer back does), apps/mobile/app/src/chat/native/cards/CardMoreMenu.tsx (the phone's page).

use serde_json::{json, Value};

use crate::state::ChatState;

/// What a row of a page's menu does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageAction {
    /// Opens the chat that sent the page. The open page's only: a list's row has a row of its own for
    /// it (inbox_menu.rs), in the same words.
    OpenSender,
    TakeBack,
    PutBack,
    Snooze,
    Dismiss,
    AskForChanges,
    CopyReference,
    ShareLink,
    OpenInBrowser,
    More,
    Find,
    Star,
    Unstar,
    Export,
    ExportPdf,
    SendToClaude,
    Import,
    Light,
    Dark,
    Reload,
}

impl PageAction {
    /// Its name on a row's `menu`.
    pub fn name(self) -> &'static str {
        match self {
            Self::OpenSender => "openThread",
            Self::TakeBack => "takeBack",
            Self::PutBack => "putBack",
            Self::Snooze => "snooze",
            Self::Dismiss => "dismiss",
            Self::AskForChanges => "askForChanges",
            Self::CopyReference => "copyReference",
            Self::ShareLink => "shareLink",
            Self::OpenInBrowser => "openInBrowser",
            Self::More => "more",
            Self::Find => "findInPage",
            Self::Star | Self::Unstar => "star",
            Self::Export => "exportPage",
            Self::ExportPdf => "exportPdf",
            Self::SendToClaude => "sendToClaude",
            Self::Import => "importAnswers",
            Self::Light | Self::Dark => "pageTheme",
            Self::Reload => "reload",
        }
    }

    /// The action `name` stands for on a row with this `pageMenu`.
    pub fn named(name: &str, page: &Value) -> Option<Self> {
        Some(match name {
            "takeBack" => Self::TakeBack,
            "putBack" => Self::PutBack,
            "copyReference" => Self::CopyReference,
            "shareLink" => Self::ShareLink,
            "openInBrowser" => Self::OpenInBrowser,
            "more" => Self::More,
            "star" if page["starred"] == true => Self::Unstar,
            "star" => Self::Star,
            "exportPage" => Self::Export,
            "sendToClaude" => Self::SendToClaude,
            "importAnswers" => Self::Import,
            _ => return None,
        })
    }

    pub fn label(self) -> &'static str {
        match self {
            // The client draws "Go to" and the chat's name.
            Self::OpenSender => "Open chat",
            Self::TakeBack => "Take back answer",
            Self::PutBack => "Put answer back",
            Self::Snooze => "Snooze",
            Self::Dismiss => "Dismiss",
            Self::AskForChanges => "Ask for changes\u{2026}",
            Self::CopyReference => "Copy reference",
            Self::ShareLink => "Share link\u{2026}",
            Self::OpenInBrowser => "Open in browser",
            Self::More => "More",
            Self::Find => "Find in page",
            Self::Star => "Star page",
            Self::Unstar => "Unstar page",
            Self::Export => "Export page",
            Self::ExportPdf => "Export as PDF",
            Self::SendToClaude => "Send to Claude",
            Self::Import => "Import answers",
            Self::Light => "Light theme",
            Self::Dark => "Dark theme",
            Self::Reload => "Reload",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            // The client draws the agent's logo where it knows it.
            Self::OpenSender => "titlebar/message.svg",
            Self::TakeBack => "titlebar/arrow-back-up.svg",
            Self::PutBack => "titlebar/circle-check.svg",
            Self::Snooze | Self::Dark => "modals/settings/moon.svg",
            Self::Dismiss => "titlebar/x.svg",
            Self::AskForChanges => "titlebar/edit.svg",
            Self::CopyReference => "titlebar/hash.svg",
            Self::ShareLink => "titlebar/link.svg",
            Self::OpenInBrowser => "titlebar/external-link.svg",
            Self::More => "titlebar/dots.svg",
            Self::Find => "modals/settings/search.svg",
            Self::Star => "titlebar/star.svg",
            Self::Unstar => "titlebar/star-filled.svg",
            Self::Export => "titlebar/file-down.svg",
            Self::ExportPdf => "titlebar/file-text.svg",
            Self::SendToClaude => "titlebar/send.svg",
            Self::Import => "titlebar/file-up.svg",
            Self::Light => "modals/settings/sun.svg",
            Self::Reload => "titlebar/reload.svg",
        }
    }

    /// What it does, for a client that says so on hover.
    pub fn hint(self) -> &'static str {
        match self {
            Self::TakeBack => super::inbox_hints::TAKE_BACK,
            Self::PutBack => super::inbox_hints::PUT_BACK,
            Self::CopyReference => {
                "Copy a link to this page, named by its title, to paste into any chat, including another agent's."
            }
            Self::ShareLink => "Make a link for someone without Ghostex.",
            Self::OpenInBrowser => "Open this page in your web browser.",
            Self::Find => "Look for words in this page.",
            Self::Star => "Keep this page in Resources, under Starred.",
            Self::Unstar => "Take this page out of Starred.",
            Self::Export => {
                "Save this page as one file that anyone can open and answer in a browser."
            }
            Self::ExportPdf => "Save this page as a PDF, with your answers and notes.",
            Self::SendToClaude => {
                "Start a chat in which Claude puts a copy of this page on claude.ai. Only you can open it until you press Share there."
            }
            Self::Import => "Send the agent the answers someone gave in an exported page.",
            Self::Reload => "Load this page again. What you picked and wrote stays.",
            _ => "",
        }
    }
}

/// Where the reader's answer to a page is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PageAnswer {
    /// Not given, or it can't be taken back.
    #[default]
    None,
    Sent,
    TakenBack,
}

/// Which rows a page has now.
#[derive(Clone, Copy, Debug, Default)]
pub struct PageOffers {
    /// The chat that sent the page is known and still there.
    pub sender: bool,
    pub answer: PageAnswer,
    /// The page still waits for answers.
    pub snooze: bool,
    /// The page is still on a list.
    pub dismiss: bool,
    pub ask_for_changes: bool,
    pub copy_reference: bool,
    /// Whether the page is starred; `None` while its session is not known.
    pub starred: Option<bool>,
    /// Whether the open page is light; `None` where its theme can't be switched.
    pub light: Option<bool>,
    /// The page can be searched: it is there to see.
    pub find: bool,
    /// The page is on screen, so it can be loaded again and printed as a PDF.
    pub reload: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageLine {
    Heading(&'static str),
    Separator,
    Row(PageAction),
}

/// The heading over Take back answer and Put answer back.
pub const ANSWER: &str = "Your answer";
/// The heading of the rows that take the page somewhere, which the lists' own rows stand under too.
pub const ELSEWHERE: &str = "Use elsewhere";

fn answer_lines(answer: PageAnswer) -> Vec<PageLine> {
    let action = match answer {
        PageAnswer::None => return Vec::new(),
        PageAnswer::Sent => PageAction::TakeBack,
        PageAnswer::TakenBack => PageAction::PutBack,
    };
    vec![PageLine::Heading(ANSWER), PageLine::Row(action)]
}

/// The rows under [`ELSEWHERE`], and More after them.
fn elsewhere_lines(offers: &PageOffers) -> Vec<PageLine> {
    let mut lines = Vec::with_capacity(5);
    if offers.copy_reference {
        lines.push(PageLine::Row(PageAction::CopyReference));
    }
    lines.extend([
        PageLine::Row(PageAction::ShareLink),
        PageLine::Row(PageAction::OpenInBrowser),
        PageLine::Separator,
        PageLine::Row(PageAction::More),
    ]);
    lines
}

/// The open page's menu.
pub fn lines(offers: &PageOffers) -> Vec<PageLine> {
    let mut lines = Vec::new();
    if offers.sender {
        lines.push(PageLine::Row(PageAction::OpenSender));
    }
    lines.extend(answer_lines(offers.answer));
    if offers.snooze || offers.dismiss {
        lines.push(PageLine::Heading("Off my list"));
    }
    // Snooze first, always (User: "put snooze as top option here").
    if offers.snooze {
        lines.push(PageLine::Row(PageAction::Snooze));
    }
    if offers.dismiss {
        lines.push(PageLine::Row(PageAction::Dismiss));
    }
    if offers.ask_for_changes {
        lines.push(PageLine::Heading("Tell the agent"));
        lines.push(PageLine::Row(PageAction::AskForChanges));
    }
    lines.push(PageLine::Heading(ELSEWHERE));
    lines.extend(elsewhere_lines(offers));
    lines
}

/// The row that switches the theme of a page that is `light` now, or dark.
pub fn theme_action(light: bool) -> PageAction {
    match light {
        true => PageAction::Dark,
        false => PageAction::Light,
    }
}

/// The hotkey that opens the find bar, which its row shows.
pub const FIND_HOTKEY: &str = "findInFocusedView";

/// What More opens.
///
/// CDXC:LivePages 2026-12-29 DECISION:
/// User, of the open page's menu on the phone: "pls add find in page here in live page on phone (and in pc also should have it under more basically". So Find in page leads More wherever a page is on screen. On the computer it opens the bar Cmd+F or Ctrl+F opens (apps/desktop/src/app/page_find_bar.rs), on the phone a bar of the same kind as the chat's Find (apps/mobile/app/src/chat/native/cards/PageFindBar.tsx).
///
/// CDXC:SessionChat 2026-11-16 DECISION: the user picked the ⋯ menu for the page window's star (Q3545 on the star-resources page); the rest is on questions/later.rs `starred_page_ids`.
pub fn more(offers: &PageOffers) -> Vec<PageAction> {
    let star = offers.starred.map(|starred| match starred {
        true => PageAction::Unstar,
        false => PageAction::Star,
    });
    // The page's theme is switched here, not on the page (CDXC:SessionChat 2026-12-06 DECISION in
    // server/src/visual_pages/kit.rs), and named by what a press does.
    let theme = offers.light.map(theme_action);
    (offers.find.then_some(PageAction::Find).into_iter())
        .chain(star)
        .chain([PageAction::Export])
        .chain(offers.reload.then_some(PageAction::ExportPdf))
        .chain([PageAction::SendToClaude, PageAction::Import])
        .chain(theme)
        // Here and not in the page's right-click menu (CDXC:ContextMenus 2026-12-26 DECISION in
        // apps/desktop/src/cef/shell/browser_handlers.rs).
        .chain(offers.reload.then_some(PageAction::Reload))
        .collect()
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// The page a row is about, `None` for a row that opens no page.
fn page_of(row: &Value) -> Option<(&str, &str, &str)> {
    let page = &row["open"]["page"];
    let (id, url) = (text(page, "pageId"), text(page, "url"));
    (!id.is_empty() && !url.is_empty()).then(|| (id, url, text(page, "title")))
}

/// Where the reader's answer to the page `id` is, from what gxserver says of it.
pub(super) fn answer_of(state: &ChatState, id: &str) -> PageAnswer {
    let view = state.session.resource_index.view();
    if view.is_taken_back(id) {
        return PageAnswer::TakenBack;
    }
    let sent = view.page_by_id_ignore_ascii_case(id).is_some_and(|page| {
        page.status == "answered"
            && !page.seen_only()
            && !page.withdrawn_by_user
            && page.replaced_by.is_none()
    });
    if sent {
        PageAnswer::Sent
    } else {
        PageAnswer::None
    }
}

/// Where the reader's answers are, by page id, for the menu of a page's card in the chat (the
/// document's `pageAnswer`): `sent` or `takenBack`. `answered` holds the answered pages drawn.
pub(crate) fn answers_of(
    state: &ChatState,
    answered: &[String],
) -> std::collections::BTreeMap<String, String> {
    let sent = (answered.iter()).filter(|id| answer_of(state, id) == PageAnswer::Sent);
    (sent.map(|id| (id.clone(), "sent".to_string())))
        .chain(
            (state.session.resource_index.view().taken_back_ids())
                .map(|id| (id.clone(), "takenBack".to_string())),
        )
        .collect()
}

/// Puts `pageMenu` on each of `rows` that is about a page: `{id, url, title, reference, starred,
/// star, answer}`, `answer` being the command of Take back answer or Put answer back, or `null`.
/// `starred` holds the chat's starred pages.
pub(super) fn mark(
    state: &ChatState,
    rows: &mut [Value],
    starred: &std::collections::BTreeSet<String>,
) {
    for row in rows {
        let Some((id, url, title)) = page_of(row) else {
            continue;
        };
        let title = if title.is_empty() {
            text(row, "title")
        } else {
            title
        };
        let stars = starred.contains(id);
        let answer = match answer_of(state, id) {
            PageAnswer::None => Value::Null,
            PageAnswer::Sent => json!({ "type": "takeBackAnswer", "id": id }),
            PageAnswer::TakenBack => json!({ "type": "putAnswerBack", "id": id }),
        };
        row["pageMenu"] = json!({
            "id": id,
            "url": url,
            "title": title,
            "reference": crate::transcript::item_references::page_link(title, id),
            "starred": stars,
            "star": { "type": "pageStar", "id": id, "starred": !stars },
            "answer": answer,
        });
    }
}

/// The command that takes the answer of a marked `row` back.
pub(super) fn take_back_command(row: &Value) -> Option<Value> {
    let answer = &row["pageMenu"]["answer"];
    (answer["type"] == "takeBackAnswer").then(|| answer.clone())
}

/// Whether a refusal says that the page's computer has a Ghostex from before 2026-12-26, which
/// can't take an answer back.
pub fn is_older_computer(message: &str) -> bool {
    let words = message.to_ascii_lowercase();
    words.contains("takebackvisualpageanswers")
        || words.contains("unknown")
        || words.contains("404")
        || words.trim_end_matches('.') == "not found"
}

/// What the notice says after an answer was taken back.
pub const TAKEN_BACK: &str = "Answer taken back";
pub const NOT_TOLD: &str = "The agent wasn't told.";

/// The notice after an answer was taken back, with its Undo, and when it goes.
pub(super) fn undo_toast(state: &ChatState, now_ms: i64) -> Option<(i64, Value)> {
    let notice = (state.extras.panels.taken_back_notice.as_ref())
        .filter(|notice| notice.done && notice.until_ms > now_ms)?;
    Some((
        notice.until_ms,
        json!({
            "id": notice.toast_id,
            "label": TAKEN_BACK,
            "detail": NOT_TOLD,
            "undoLabel": "Undo",
            "remainingMs": notice.until_ms - now_ms,
            "command": { "type": "putAnswerBack", "id": notice.id },
        }),
    ))
}

fn entry(action: PageAction) -> Value {
    json!({ "action": action.name(), "label": action.label() })
}

/// The page rows of a list row's `menu`: what stands first, and what follows its own rows under
/// [`ELSEWHERE`]. Both empty for a row that is not about a page.
pub fn row_entries(row: &Value) -> (Vec<Value>, Vec<Value>) {
    let page = &row["pageMenu"];
    if !page.is_object() {
        return (Vec::new(), Vec::new());
    }
    let offers = PageOffers {
        answer: match text(&page["answer"], "type") {
            "takeBackAnswer" => PageAnswer::Sent,
            "putAnswerBack" => PageAnswer::TakenBack,
            _ => PageAnswer::None,
        },
        copy_reference: page["reference"].is_string(),
        starred: page["starred"].as_bool(),
        ..PageOffers::default()
    };
    let entries = |lines: Vec<PageLine>| {
        lines
            .into_iter()
            .map(|line| match line {
                PageLine::Heading(label) => json!({ "heading": true, "label": label }),
                PageLine::Separator => json!({ "separator": true }),
                PageLine::Row(PageAction::More) => {
                    let mut row = entry(PageAction::More);
                    row["rows"] = more(&offers).into_iter().map(entry).collect();
                    row
                }
                PageLine::Row(action) => entry(action),
            })
            .collect()
    };
    let first = answer_lines(offers.answer);
    (entries(first), entries(elsewhere_lines(&offers)))
}

//! The ? pill and the Resources list as the renderers get them.

use super::*;

/// The document's `openQuestions`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenQuestions {
    /// How many forms and question pages are unanswered and not put off For later; the ? pill shows
    /// while this is above zero.
    pub count: u32,
    /// What the ? pill counts and shows for: any unanswered questions the dock above the chat box
    /// cannot show, so a question is counted in one place only (0 for forms and pages, which all
    /// dock above the chat box whether loaded or older than the loaded rows).
    #[serde(default)]
    pub pill_count: u32,
    /// The pill's text: "Previous question ↑".
    pub text: String,
    /// What a screen reader says for it.
    pub accessibility_label: String,
    /// The newest unanswered form's or page's id, or `null` when none waits. The renderers ping the
    /// pill when this changes without `count` dropping: a new question arrived.
    pub newest: Option<String>,
    /// The last jump, or `null` before the first.
    pub jump: Option<OpenQuestionJump>,
    /// Every form, page and chart in the list; the Resources pill shows while this is above zero.
    #[serde(default)]
    pub total: u32,
    /// The list's header detail: "2 unanswered · 1 for later".
    #[serde(default)]
    pub summary: String,
    /// The list's sections in order for the picked filter, each only when it has rows.
    #[serde(default)]
    pub sections: Vec<QuestionListSection>,
    /// The filters over the list, All, Html, Q&A and Charts, each with its count.
    #[serde(default)]
    pub filters: Vec<QuestionListFilter>,
    /// The picked filter's id (`all`, `html`, `qa`, `charts`); `questionListFilter` picks one.
    #[serde(default)]
    pub filter: String,
    /// The words in the list's search field (`questionListSearch`); `sections` holds only the rows
    /// that match them.
    #[serde(default)]
    pub query: String,
    /// How many rows `sections` leaves out (`page_sections`); the list ends in a "Show more" row
    /// while this is above zero, and `questionListMore` adds a page.
    #[serde(default)]
    pub remaining: u32,
    /// The form, page or chart last opened from the list, or stepped to with a page's Previous and
    /// Next: its row is marked "Last opened".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_opened: Option<String>,
}

/// One of the list's filters.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuestionListFilter {
    pub id: String,
    pub label: String,
    pub count: u32,
}

/// One folding section of the pill's list.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuestionListSection {
    /// `unanswered` or `earlier` (`GROUPS`).
    pub id: String,
    pub title: String,
    pub count: u32,
    /// Newest first.
    pub rows: Vec<QuestionListRow>,
    /// How many of this group's rows the page cut (`page_sections`): its own "Show more" sits under
    /// its rows while this is above zero, and a folded group shows none.
    #[serde(default)]
    pub remaining: u32,
}

/// One form, page or chart in the list; a click sends `jumpToQuestion {id}`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuestionListRow {
    /// The form's id, the page's id, or the chart's (`questions/content.rs` `chart_id`).
    pub id: String,
    /// `form` (Q&A), `page` (HTML) or `chart`.
    pub kind: String,
    pub title: String,
    /// Where it stands: `waiting` (unanswered), `later` (put off For later, still unanswered),
    /// `answered`, `seen` (a page that only waited to be seen, done with: `SEEN_STATUS`),
    /// `withdrawn`, `canceled` (removed by the reader), `unread` or `opened` (a page that asks nothing:
    /// `UNREAD_STATUS`, `OPENED_STATUS`), or `other` for a page or chart that asks nothing. The renderers
    /// tell rows apart by it (the icon's colour, the For later marker and button).
    #[serde(default)]
    pub status: String,
    /// The Q-tags it asks.
    pub tags: Vec<String>,
    /// When it was asked, as a message's time reads ("14:03", "yesterday at 09:12"); empty when
    /// the transcript does not say.
    pub time: String,
    /// How long ago (`message_time::age_label`: "now", "4m", "23h", "3d") as of this
    /// document; empty when the transcript gives no time. The renderers recompute it from `at_ms`.
    #[serde(default)]
    pub age: String,
    /// The epoch milliseconds it was asked at, when the transcript says.
    #[serde(default)]
    pub at_ms: Option<i64>,
    /// The full date, for a tooltip.
    pub time_title: String,
    /// The thread that posted this page, on a row of a coordinator's list.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub thread: String,
    /// A page the reader starred (`questions::later::starred_page_ids`): the row shows a star
    /// and the list's Starred filter shows it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub starred: bool,
}

/// One jump to a question: scroll to `item` once per `revision`, then highlight `target` (the
/// form's id or the page's id).
///
/// CDXC:SessionChat 2026-10-20 WHY:
/// Where a jump lands, on every renderer: a reply that fits on screen is shown whole; a taller one has its end at the bottom of the transcript, unless that leaves the question above the top, and then the question's top sits `questionJumpMargin` (`scroll-bottom.json`) below the transcript's top. The question is the form question asking `question` when the form shows it, else the whole form or page card. The renderers measure the card inside the row after the row is drawn, so long unmeasured rows above it do not matter. Supersedes always aligning a tall reply's end, which left a form near the top of a long reply above the screen (user: "because im being scrolled to the bottom of the message and its sometimes loing").
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenQuestionJump {
    pub revision: u64,
    pub item: usize,
    pub target: String,
    /// The tag a Q-tag link named, so the jump lands on that question inside the form; `null` for
    /// the pill's jumps, which land on the card.
    pub question: Option<String>,
}

/// What the pill remembers between clicks.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OpenQuestionsState {
    /// The question the last jump went to, which the next click steps back from.
    pub last: Option<String>,
    pub jump: Option<OpenQuestionJump>,
    /// The list's picked filter; empty is All.
    pub filter: String,
    /// The words in the list's search field; empty when nothing is searched.
    pub query: String,
    /// How many pages of the long sections the list shows; 0 is the first page.
    pub pages: u32,
    /// What the list last opened (`OpenQuestions::last_opened`).
    pub last_opened: Option<String>,
    /// The pages the list showed, in its order, when one was opened from it: what the open page's
    /// Previous and Next go through (`step_page`), whatever the list shows by then.
    pub steps: Vec<String>,
}

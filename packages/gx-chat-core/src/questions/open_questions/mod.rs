//! The "Previous question" pill and the jumps to a question: which forms and question pages are
//! still waiting on the reader, which one each click of the pill goes to, and the transcript row a
//! Q-tag link lands on. What counts as asked, answered and obsolete is
//! `transcript/open_questions.rs`; the renderers scroll to `jump.item` once per `jump.revision` and
//! highlight `jump.target` briefly.
//!
//! CDXC:SessionChat 2026-10-14 DECISION:
//! User (Q81 = C): a "Previous question ↑" pill next to Scroll to bottom while the chat has unanswered questions; each click scrolls to the next older unanswered one, wrapping, and highlights it briefly. A form whose answers are queued or sending is no longer waiting on the reader. Then: "I don't like the emoji in the Previous question thing. Remove that icon and remove the number." Supersedes the same day's "❓ 2 · Previous question ↑" pill. Q-tag links only appear where the agent names a question and do nothing until clicked.
//!
//! CDXC:SessionChat 2026-10-24 DECISION:
//! User: "please remove the setting that alows disabling/enabling previous questions button". The pill always shows while a question is unanswered; the `chatPreviousQuestion` setting (off by default since 2026-10-14, for testing) is gone, and a value saved in an old settings file is ignored. Supersedes the 2026-10-14 off-by-default switch.

//!
//! CDXC:SessionChat 2026-10-27 DECISION:
//! User: "i want hovering over the ? mark "Previous questions" pill in the chat view to show me a list of all the questions. should look like this threads one in terms of having sections and i really care about the "already answered ones" so i can click to jump to those previously answered ones. make sure we sort by date". The pill carries a list of every question form and question page in the chat (`sections`), in the Links card's folding sections: Unanswered, For later, Answered and Withdrawn, each with its count, rows newest first, each row the page's title (or the form's first question), its tags and its time; a row jumps to its card and flashes it. Its count, attention dot and ping are only for unanswered ones (`count`). On the desktop hovering opens the list; on the phone a tap opens it.
//!
//! CDXC:SessionChat 2026-10-28 DECISION:
//! User: "please make the menu that appears when clicking on question not appear on hover, instead should appear when clicking on a new button we add there. call this button resources so that i can just click on the ? mark pill to jump between questions or click on this new button to see the list that we show. show the new resources button between threads and ? pills in the bar and give resources a different icon". The list now opens from a Resources pill (`chatPills`, extras/chat_pills.rs, right after the ? pill and before Threads) while the list has any row (`total`); a second click or Escape closes it. The ? pill never opens a list: a click only steps through the questions (`previous`). Supersedes the 2026-10-27 hover and the click that opened the list when nothing waited.
//!
//! CDXC:SessionChat 2026-10-28 DECISION:
//! User: "The question mark button here keeps jumping me between questions/inline html i already answered pls fix", then "let's not show the ? pill here unless there's an unanswered question (that i didn't set to 'for later')". The ? pill shows only while at least one question form or page is unanswered and not put off For later (`count`); answered, withdrawn and For later ones no longer keep it on screen, the Resources pill lists them and is where For later ones are reached. A click steps only through those (`previous`), never to an answered or For later one, and its dot, ping and ?/count swap follow the same count. Supersedes the 2026-10-27 pill that stayed while the chat had any question, the same day's click that opened the list when none waited, and the 2026-10-28 stepping into For later and Answered ones when none was unanswered.
//!
//! CDXC:SessionChat 2026-10-27 DECISION:
//! User, of the list: "we're not indicating HTML pages from normal questions here", "also please show "All" "Html" "Q&A" "Charts" as 4 selections so i can jump to previous generated content", "also i wanna see even Htmls that don't have any questions in them so i can jump back to them". Every row says what it is (`kind`: an HTML page, a Q&A form or a chart), and four filters sit over the list (`filters`, the reader's pick `filter`): All, Html (pages, with or without questions), Q&A (```questions forms) and Charts (```visual drawings: charts, stats, tables). Forms and question pages keep the Unanswered, For later, Answered and Withdrawn sections; pages that ask nothing are listed under Pages and charts under Charts, newest first. The pill's count, dot and ping stay about unanswered questions only.
//!
//! CDXC:SessionChat 2026-11-06 DECISION:
//! User: "i hate saying 'inline html' and 'inline q' and inline graphs. can we have different name for those?", then "Let's say ghostex page / gx page, ghostex form / gx form, ghostex visuals / gx visuals", everywhere. The filters read All, Pages, Forms and Visuals (ids `html`, `qa`, `charts` unchanged), and an untitled row is a "Ghostex page", "Ghostex form" or "Ghostex visual". Supersedes the 2026-10-27 labels Html, Q&A and Charts.
//! CDXC:SessionChat 2026-11-19 DECISION:
//! User picked "Live page" (Q4207, Q4208): an untitled page row is now a "Live page", superseding "Ghostex page" above; the Pages filter keeps its name.

// A title shows a link's words, not its Markdown (`questions/form_links.rs`).
use crate::questions::form_links::plain_words;
use serde::{Deserialize, Serialize};

use crate::effect::Effect;
use crate::questions::resource_index::ResourceEntry;
use crate::state::{ChatContext, ChatState, Stamped};
use crate::transcript::open_questions::{tag_target, Asker, AskerKind};
use crate::transcript::page_answers::PageAnswers;

mod filters;
mod index;
mod jumps;
mod on_the_way;
mod project;
mod rows;
mod status;
mod types;
mod waiting;

pub use filters::*;
use index::*;
pub use jumps::*;
pub use on_the_way::*;
pub use project::*;
pub use rows::*;
pub use status::*;
pub use types::*;
pub use waiting::*;

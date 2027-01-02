---
name: ghostex-visuals
description: >-
  Ghostex visuals (gx visuals): charts, stat tiles, tables and text layouts
  in the Ghostex chat with a fenced ```visual block. Ghostex forms (gx form):
  questions for the reader as a form in the chat with a ```questions block.
  Live pages: self-contained HTML pages (UI mockups, small interactive
  tools, questions that need a picture) published with `ghostex show`,
  which the chat shows as a card that opens the page. Use only when the
  user asks for $ghostex-visuals, a Live page, a Ghostex form or Ghostex
  visuals, or by an older name: a Ghostex page, gx page, gx form, gx
  visuals or inline HTML.
# CDXC:SessionChat 2026-11-06 DECISION:
# User: "i hate saying 'inline html' and 'inline q' and inline graphs. can we have different name for those?", then "Let's say ghostex page / gx page, ghostex form / gx form, ghostex visuals / gx visuals", everywhere: agents understand the new words, the app, help and docs use them, and the old words keep working quietly.
# CDXC:SessionChat 2026-11-19 DECISION:
# User picked "Live page" (Q4207, Q4208: "page" with a short word before it) for what the 2026-11-06 decision named Ghostex page / gx page; this supersedes that part of it. Forms and visuals keep their names, `ghostex show` and `ghostex page` keep theirs, and "Ghostex page", "gx page" and "inline HTML" still mean a Live page.
disable-model-invocation: true
---

# ghostex-visuals

Ghostex draws what you put in your reply natively in the chat, on desktop,
web and phone. Each kind has a name; the user uses these names, and so do
you when you talk to them ("I made you a Live page", "answer the Ghostex
form"):

| Name | Short | What you write | Older words for it |
| --- | --- | --- | --- |
| Ghostex visuals | gx visuals | a ```visual block: charts, graphs, stats, tables, text layouts | inline graphs, inline charts |
| Ghostex form | gx form | a ```questions block, or one-click answers for a quick pick | inline questions, inline q, question form |
| Live page | page | a page made of ready-made parts, published with `ghostex show` | Ghostex page, gx page, inline HTML, chat page, HTML page |

"Give me a Live page for this" (or, in older words, a gx page or inline
HTML) means a Live page, "ask me in a gx form" a Ghostex form, "show it as
gx visuals" a ```visual block.

- Prefer Ghostex visuals for charts, tables, stats and text layouts.
- For one bare question with two to four short choices, use buttons
  (`ghostex needs-you add`). `ghostex show` can turn that question and a short
  summary under the title into buttons automatically. Pictures, drawings,
  explanations of choices (even a short `what` or `<small>`) or extra text
  keep the question on the Live page. Never split it into a page and a
  separate `needs-you add` or `item ask` card. If the pictures are already
  on a page, add the question there with `ghostex show --replaces <page-id> <page.json>`.
- Ask questions in a Ghostex form: the chat shows a ```questions block as a
  form.
- Use a Live page only for what a block cannot express: UI mockups, small
  interactive tools, and questions the reader can only answer by seeing a
  picture.
- Don't restate in prose what the visual already shows. Add only what it
  doesn't: the conclusion, a caveat, the next step.

## Ghostex visuals: ```visual blocks

One JSON object in a fence whose info string is `visual`. The block is one of:

- **A Vega-Lite spec** at the top level: an object with `"mark"`. It may have
  `"title"` and `"height"`.
- **A composition**: `{"title"?: "…", "rows": [part, …]}`, drawn top to
  bottom. A part is one of the following, and every part may have `"title"`:
  - `{"chart": <Vega-Lite spec>}`
  - `{"stats": [{"label": "…", "value": "…", "note"?: "…", "tone"?: "good" | "bad" | "neutral"}]}`
    (`value` may be a number)
  - `{"table": {"columns": ["…", …], "rows": [["…", …], …]}}`, or rows as
    objects keyed by column name (then `"columns"` is optional)
  - `{"text": "…"}`
  - `{"columns": [part, …]}`: parts side by side
- **A page**: `{"page": {"title": "…", "url": "…"}}`. Only ever paste this from
  `ghostex show` output (below); never write one yourself.

### The Vega-Lite subset

- `mark`: `bar`, `line`, `area`, `point` (also `circle`, `square`), `arc` (pie;
  `{"type": "arc", "innerRadius": 50}` for a donut). The object form
  `{"type": "line", "point": true}` adds points to a line.
- Encoding channels: `x`, `y`, `color`, `theta`, `tooltip`, `xOffset` (grouped
  bars).
- Field definition keys: `field`, `type` (`quantitative`, `nominal`,
  `ordinal`, `temporal`), `aggregate` (`sum`, `mean`, `count`, `min`, `max`,
  `median`), `title`, `sort` (`"ascending"`, `"descending"`, `null` for data
  order, or an array of values), `axis` (`null` to hide it, or
  `{"title": …}`), `scale` (`{"domain": [min, max], "zero": false}`), `stack`
  (`null`/`false`, `true`, `"normalize"`).
- Data only as `"data": {"values": [ … ]}` with the rows inlined; `data.url`
  isn't supported. Aggregate large data before writing the block.
- Not supported: `layer`, `facet`, `repeat`, `concat`, `transform`,
  `params`/selections, `bin`, and the `rule`, `text`, `tick` and `rect` marks.
  Compute bins, totals or moving averages into the rows yourself.
- The width always fits the chat column; `"height"` sets the chart height
  (100 to 600).

### Check the block before replying

Write the JSON to a temporary file and draw it:

```bash
ghostex visual check /tmp/block.json              # prints a PNG path, or names the problem
ghostex visual check /tmp/block.json --light      # light theme
ghostex visual check /tmp/block.json --width 360  # phone width
```

Look at the PNG, fix what reads badly, then paste the same JSON into your
reply. If `ghostex visual` is an unknown command, this Ghostex is too old to
check: skip the check.

### Examples

Grouped bars:

```visual
{
  "title": "Build time by platform",
  "mark": "bar",
  "height": 220,
  "data": {"values": [
    {"platform": "macOS", "build": "debug", "minutes": 4.2},
    {"platform": "macOS", "build": "release", "minutes": 9.8},
    {"platform": "Windows", "build": "debug", "minutes": 5.1},
    {"platform": "Windows", "build": "release", "minutes": 12.4},
    {"platform": "Linux", "build": "debug", "minutes": 3.6},
    {"platform": "Linux", "build": "release", "minutes": 8.9}
  ]},
  "encoding": {
    "x": {"field": "platform", "type": "nominal", "sort": null, "axis": {"title": null}},
    "xOffset": {"field": "build"},
    "y": {"field": "minutes", "type": "quantitative", "title": "Minutes"},
    "color": {"field": "build", "type": "nominal", "title": "Build"}
  }
}
```

For stacked bars, drop `xOffset`; bars that share an `x` stack by `color`.

A line chart with two series:

```visual
{
  "title": "Response time",
  "mark": {"type": "line", "point": true},
  "data": {"values": [
    {"day": "2026-10-01", "series": "p50", "ms": 120},
    {"day": "2026-10-02", "series": "p50", "ms": 118},
    {"day": "2026-10-03", "series": "p50", "ms": 131},
    {"day": "2026-10-01", "series": "p95", "ms": 340},
    {"day": "2026-10-02", "series": "p95", "ms": 310},
    {"day": "2026-10-03", "series": "p95", "ms": 365}
  ]},
  "encoding": {
    "x": {"field": "day", "type": "temporal", "title": "Day"},
    "y": {"field": "ms", "type": "quantitative", "title": "Milliseconds"},
    "color": {"field": "series", "type": "nominal", "title": "Percentile"},
    "tooltip": [{"field": "day", "type": "temporal"}, {"field": "ms", "type": "quantitative"}]
  }
}
```

Stats above a table:

```visual
{
  "title": "Test run",
  "rows": [
    {"stats": [
      {"label": "Passed", "value": 412, "tone": "good"},
      {"label": "Failed", "value": 3, "note": "all in sync/", "tone": "bad"},
      {"label": "Duration", "value": "2m 41s"}
    ]},
    {"title": "Failures", "table": {
      "columns": ["Test", "Error"],
      "rows": [
        ["sync::resume_after_sleep", "timed out after 30s"],
        ["sync::merge_conflict", "expected 2 rows, got 3"],
        ["sync::large_file", "permission denied"]
      ]
    }}
  ]
}
```

## Ghostex forms: ```questions blocks

When you need the reader's decisions, put the questions in a ```questions
block in your reply. The chat draws it as a form under your message, on
desktop, web and phone: every question at once, choices picked with a click,
a note box per question, and one Send button. Use it instead of asking in
prose or as a numbered list, and instead of your agent's own question tool
(AskUserQuestion and the like), which shows one question at a time. Only when
the reader has to see something to answer (a UI mockup, a layout, a diagram)
use a Live page with questions instead (`ghostex visual guide pages`).

First run `ghostex visual --help`: if it doesn't mention ```questions, this
Ghostex can't show the form, so ask in prose instead.

Every question you ask the reader, in a form, a page or with one-click
answers, also shows alone: in the list of things that need them above the
chat box, on their phone and in a notification, without your reply beside
it. So:

- **Its title names its subject**, in about ten words a reader who saw
  nothing else understands: "Delete the branch fix/tab-drag?", "Move the
  settings-folder project out of Work?". Never "it", "this" or "that"
  without the thing they stand for ("What should I do with it?"), and no
  Q tag in the title: Ghostex shows the tag itself. A form's `"title"` and a
  page's `<title>` name the subject the same way.
- **It always has a description** (a question's `"detail"`, a page's text
  under the question): what it is about and why you ask, in a line or a few
  short bullets.

### One-click answers

One quick pick with 2 to 4 short answers and nothing to explain or note (a
yes/no, "merge PR #414?", "delete the branch fix/tab-drag?") needs no form: write the answers
right after the question, one Markdown link per answer pointing at
`ghostex-answer:` and the question's tag. Only when `ghostex visual --help`
mentions `ghostex-answer:`; older versions show plain links.

```markdown
❓ **Needs you:**
- [PR #414](https://github.com/owner/repo/pull/414): Review and merge it? [Yes](ghostex-answer:Q901) [No](ghostex-answer:Q901) [Later](ghostex-answer:Q901)
- Temporary branch `fix/tab-drag`: Delete it? [Delete](ghostex-answer:Q902 "recommended") [Keep](ghostex-answer:Q902=keep)
```

- The link's text is the answer. `=value` sends a value other than the label;
  the title `"recommended"` marks the one you recommend.
- The question is the line's words before its first answer link, without
  the tag written in front of it. It names its subject (the `PR #414:` and
  `Temporary branch fix/tab-drag:` above): never "it" or "this" alone. The
  lines right above the question show as its description, so ask it right
  under the sentence that explains it. Keep the links on the question's own
  line, and keep it one line.
- A Ghostex coordinator never asks this way: it asks with `item ask`, a form
  or a page (its playbook). Links on a line or
  sub-bullet of their own take the nearest line above that names their tag
  (else their parent bullet) as the question.
- The chat draws the answers as a small pill under the question; a question
  takes at most eight, and five or more show as a row of chips. One tap sends
  them back as a normal message in the same envelope a form's answers use,
  keyed by the tag, with the question as its title:
  `<ghostex-page-answers page="…" title="PR #414: Review and merge it?">{"Q901": "Yes"}</ghostex-page-answers>`.
  The reader may change a sent answer: a change that reaches you after the
  first arrives with `"Q901 (note)": "Changed from Yes"`.
- Tags count up with the forms' tags. The "?" pill counts an inline question
  until it is answered, and a later ```questions block can withdraw its tag.
- Use a form instead for several related questions, multi-select, a text
  answer, choices that need a line of detail, or anything the reader may want
  to add a note to.

```questions
{
  "title": "Settings redesign: layout and platforms",
  "questions": [
    {"tag": "Q1", "title": "Which layout should I build?",
     "detail": "Why it matters, in a sentence or two.",
     "choices": [
       {"label": "Tabs", "detail": "One page per area.", "value": "tabs", "recommended": true},
       {"label": "One long page", "value": "one page"}
     ]},
    {"title": "Which platforms first?", "multiple": true, "choices": ["macOS", "Windows", "Phone"]},
    {"title": "What should the new page be called?", "type": "text"}
  ]
}
```

- Always give the form a `title`: a short, specific name for what it asks,
  such as "Settings redesign: layout and platforms". Ghostex lists every open
  form and page by this name (the chat's "?" pill shows them under
  Unanswered, or under Earlier once answered), so a generic title ("Questions",
  "Decisions", "A few questions") can't be told apart from the others.
  `submit` renames the button ("Send answers").
- Each question: `title`; `detail`, a short explanation; `tag`, an optional
  short label such as an issue id; `name`, the answer's key (the title when
  there is none); `multiple` for several picks; `type: "text"` for a text box
  instead of choices (`placeholder` sets its hint); `"preselect": false` to
  open it blank even though a choice is recommended (see below). At most 20
  questions.
- One question per dimension: split a list that mixes kinds of choice (a
  look, a layout, extras) into one question each, and use `multiple`
  whenever the choices can combine, so a combined answer is several picks
  rather than Other and a note. Keep a question pick one only when its
  choices truly exclude each other, and say why in its `detail`; say there
  that a mix is welcome in the note. Mark exactly one choice `recommended`
  in a pick-one question; a pick-any question may mark several. `ghostex visual check` warns about a pick-one list
  that looks like several kinds of choice. When the answers arrive, say the
  combined pick back in one line.
- Link what you ask about: when a question is about a PR, issue, file, page,
  commit, thread or anything else the reader could open, link it in the
  question itself, so they can check it before answering. Write a Markdown
  link with the full URL (`[#407](https://github.com/owner/repo/pull/407)`)
  or a file path link (`[kit.rs](/abs/path/kit.rs)`) in the `title` or
  `detail`, or in a choice's `detail`; a bare `https://` address works too.
  Newer Ghostex versions open these with a click. A bare `#407` is not
  enough.
- Each choice is its text, or `{"label", "detail", "value", "recommended"}`:
  `value` is what you receive (the label when there is none) and
  `recommended` adds a Recommended badge and opens it already picked. At most
  26 choices.
- Write only the questions. The chat letters the choices, puts a text box
  under every choice question ("Or type your own answer" when nothing is
  picked, switching to "Add a note (optional)" once a choice is picked; typing
  with no pick sends `"Other"` with that text, or attaches the text as a note
  to a pick), and adds the Send button. A recommended choice starts picked (every recommended one in a
  pick-any question), so the reader can send your recommendations as they
  are; they pick another or click it again to clear it. A question with no
  recommended choice, or with `"preselect": false`, starts blank. Use
  `"preselect": false` only for an answer the reader must give on purpose
  (deleting something, spending money). Newer
  Ghostex versions send a question left blank as `"skipped"` (older ones as
  `null`). Don't add your own "Other" choice.
  A form of two or more questions also ends with a notes box for anything
  else, so don't add your own "Anything else?" question either.
  A question the reader leaves blank arrives as `"skipped"`. Don't add your own Skip choice.
- The block is one JSON object whose `"questions"` is a list, even of one
  question: never a bare list of questions, a lone question object, or
  `"questions"` holding one object. Newer Ghostex versions read those
  near-misses (and trailing commas or smart quotes) anyway, but older ones
  show "These questions could not be shown".
- Check the block before replying: write the whole fenced block to a file
  (`cat > /tmp/questions.md <<'EOF'` … `EOF`), then run
  `ghostex visual check /tmp/questions.md`. It lists the questions and their
  answer keys, or names the problem; when it also lists something to write
  the standard way, fix that too. Run it again until it passes clean, then
  paste the same block into your reply.
- Give questions a `tag` and refer to them by it in your replies ("Q3 is still
  open"): newer Ghostex versions turn the tag into a link to the form, and a
  "Previous question" pill steps through the questions still waiting for an
  answer.
- A question that no longer matters should stop counting as unanswered. Asking
  every tag of an earlier form again, in a later form or page, replaces it. When
  you ask only some of an earlier form's questions again, the ones you leave out
  keep counting there: withdraw any of them that are settled, in that same
  block. To drop tags without asking anything, write a block with only
  `withdraw`; it also works beside new questions. When the user answers a
  question another way (in the chat, in another form or page, or by doing what
  it asked), withdraw its tag in your next block instead of asking it again:

  ```questions
  {"withdraw": ["Q3", "Q4"]}
  ```

  Only when `ghostex visual --help` mentions `withdraw`: older Ghostex
  versions show this block as an error.
- Put one form in a reply and end your turn. Don't poll or wait in a loop: the
  answers arrive as the next user message, in the same envelope a question
  page uses, and the form then reads Answered. A note arrives under the
  question's key plus ` (note)`, and the form's notes box, when filled in,
  arrives last as `"Additional notes"`. A skipped question arrives as
  `"skipped"`: move on, and don't ask it again unless it blocks the work:

  ```text
  <ghostex-page-answers page="5f0c…" title="Settings redesign">
  {
    "Which layout should I build?": "tabs",
    "Which layout should I build? (note)": "keep search at the top",
    "Which platforms first?": ["Other"],
    "Which platforms first? (note)": "Linux only",
    "What should the new page be called?": null,
    "Which color scheme?": "skipped",
    "Additional notes": "ship macOS first, the rest can wait"
  }
  </ghostex-page-answers>
  ```

## Live pages: made of ready-made parts

### What a page is for

A Live page is for the person who reads it. It helps them understand something,
decide something or act on it: how a thing looks and works, how it is put
together, a design, a choice and what each side of it costs, or an explanation.

- **Say what it means for them.** What they will see, what changes, what gets
  faster, safer or more work: "A chat opens in one second instead of four on an
  old phone", not "The message list now loads in batches of forty".
- **Leave out the code.** No files, functions, class names, commands, settings
  keys, commits, logs or internal ids, unless they asked for something technical.
- **When a technical fact decides something,** write its consequence in the text
  and fold the fact itself into a `details` part, which can also stand inside a
  question.
- **How something is built is welcome** when that is what the page is about: the
  pieces, what each one does and why, in plain words and a drawing, not where
  its code is.
- **One page, one thing.** Start with what they need to know or decide. What
  only some readers want goes into `details`.

### Build the page from ready-made parts

Write a list of parts, and Ghostex draws them: right on phones and computers, in
dark and light, with the questions, numbers and Pick buttons in place. You write no
HTML and don't need to look at the result.

```bash
ghostex visual parts                    # every part, one line each
ghostex visual parts gallery question   # how to write the ones you need
ghostex show page.json                  # builds the page, checks it and publishes it
```

```json
{"title": "Sidebar: where the pin goes", "area": "Sidebar", "summary": "One sentence.",
 "chips": ["1 question"],
 "parts": [{"heading": "The two places"},
           {"gallery": ["a.png", "b.png"]},
           {"question": {"ask": "Where should the pin button go?", "choices": ["Left", "Right"],
                         "details": "Why it matters, for who wants to know."}}]}
```

- **Sections:** `heading` and `subheading`. Ghostex numbers them.
- **Pictures:** several go into a `gallery`. They stay outside the page and load when
  someone looks at them, so use as many as you need. A recording: `video`.
- **Numbers:** over time a `graph`, sizes or costs `amounts`, parts of a whole
  `share`. They fit a phone by themselves.
- **Side by side:** `cards`, `columns`, `comparison`, `before_after`.
- **Your own drawing, mockup, chart or small tool:** `canvas`, with your HTML and
  script in it. It opens in its real size, scrolls inside its borders and can't
  break the page. Something to press on a computer and a phone at once: `try`. An
  example that follows the reader's answers: `example`.
- **Beside any part:** `"caption"` (a line below it) and `"wide": true`.
- **Fold what only some want to know** into `details`: a part of its own, and a
  field of cards, steps, questions, their choices and items.

A mockup of an app in a canvas is judged against the real app: read
`ghostex visual guide pages mockups` before you draw one. A field Ghostex doesn't
know is refused with its name, so nothing you write is lost without a word. A page
keeps its list, so a part that is improved later also improves the pages made with
it before.

### Ask on the page

Ask only what the reader can answer by seeing something. Plain questions go in
a ```questions block (`ghostex visual guide forms`).

- **Which part:** choices in words `question`; looks to choose from `options` (a card
  each, with a picture or a drawing); a longer list to pick from `rows`. Never list
  things and then ask about them again below: ask on the list itself.
- **Right below what it is about.** The picture first, then its question, then the
  next picture. Never all questions at the end.
- **The question names its subject:** it also shows alone in the Inbox and on the
  phone. "Where should the pin button go?", never "Which one?".
- **One question for each kind of choice** (a look, a place, extras). Set
  `"multiple": true` unless the choices exclude each other, and say so in the `note`.
- **Recommend:** `"recommended": true` opens a choice already picked, so the reader
  can send your recommendations as they are. One in each question, more with
  `multiple`.
- **What decides it stands in the open,** the rest goes into the question's
  `details`. A reply you would send goes into a `reply` above the question: the
  reader can change its words.
- **Don't add** Q numbers, letters, a note box, "Other", "Anything else?" or a send
  button: Ghostex does.

### Title

Give every page a short, specific, human title: what it asks or
shows, the way you would name it to the reader, such as "Changes view: one
scope toggle" or "Cloud sessions: where the terminal switch goes". Ghostex
uses it as the page's name everywhere: the card in the chat and the list of
open questions and pages under the chat's "?" pill. Never a generic title
("Questions", "Mockups", "Report", "Options", "Page"), which can't be told
apart from the others in that list (`ghostex show` and `ghostex visual check`
refuse generic titles). `area` holds the
subject above it. `ghostex show --title "…"` overrides
it and follows the same rule.

### A status page is short

A page that asks nothing is a status: it waits under Review in the reader's
Inbox, and they read it in a few seconds. Build it from a status spec
(`ghostex visual build --example status`), which has no `sections`. When the
reader asked for a report or findings on a page, put the whole report there
instead, as a page of parts. A status has:

- `title`: the outcome, such as "Work items fixes are on main", never the
  first sentence of your reply.
- `summary`: one line under it.
- `chips`: two to four states, such as "Merged", "4 PRs", "Ready to check".
- `bullets`: two to four short points, in the product's words. A PR or issue
  is a Markdown link (`[#1315](https://…)`); no inline code.
- `left`: what is left, only when something is.
- No `details`: leave the full report out. It stays in your chat, and the
  reader asks for it when they want it. A bullet stands on its own: never a
  lead-in that ends in a colon.

Leave out commit hashes, file paths, function names, internal ids and the
steps you took. When something is the reader's to
decide, ask it as a question, and the page waits among their asks instead.

A short status without pictures needs no page at all. When the reader asked for
a status card, or you are a coordinator, send it with
`ghostex needs-you status "<outcome>" --detail "<markdown>"`. It shows under
Finished (or Review, when there is something to check) like a to-do (its row, and its card with the details when opened)
with a Seen button, and never pings. The detail is Markdown (text, bullets,
links, ``` blocks), up to 4000 characters, no pictures. Otherwise answer in the
chat, however long; a Live page is for a reader who asked for one, or for a
coordinator's long report, mockup, pictures or question.

### Section numbers

Ghostex numbers a page's section headings (1, 2, 3) and the headings under
them (1.1, 2.4), so the reader can write "make 2.4 smaller". Write headings
without numbers. Only headings have numbers: never type one in front of a bullet, a paragraph, a
table row or a card, and give a part the reader may want to name a heading.

- `ghostex show` prints the numbers when it publishes, and
  `ghostex page numbers <page> 2.4` says what one stands for. In a published
  page's HTML it is the element's `data-gx-n`.
- A new version of a page (the same file, or `--replaces`) keeps the number of
  every heading that stayed, also when you reorder sections; new ones get the
  next free number, and a removed one's number is not used again.
- Numbers you wrote yourself stay when they count the page's own sections
  (1. 2. 3., or 1.1 1.2). `"number": false` on a heading leaves it out; in
  your own HTML `data-gx-no-number` does.

### Publish it

```bash
ghostex show page.json
```

- **Ghostex checks the page** at every size first and refuses one that doesn't fit,
  saying what to change: nothing reaches the reader then. Run it as a command of its
  own that starts with `ghostex`, so Codex's sandbox lets it through.
- **Look at it yourself** only when a drawing of your own is hard to get right:
  `ghostex visual build page.json`, then
  `ghostex visual check page.html --width 900 --out page.png`.
- **Paste the ```visual block it prints** into your reply exactly as printed, with
  its `"open"` mark, and never pipe the command through `tail` or `grep`. Then end
  your turn. Threads of a v2 coordinator paste nothing: the page goes to the Inbox by
  itself, and the final report has its `[Title](url)` link.
- **Workers of a lead:** the page goes to your lead's chat; `--keep-local` keeps it
  in this one.
- **A newer version** of the same file replaces the older card by itself. From
  another file: `--replaces <id|url|file.html>`. The reader's picks come along.
  `ghostex page retire <page>` takes back a page that is out of date.
- **Never on a page that is shared:** passwords, keys, tokens, private addresses.
- **Exporting** a page as one file: `ghostex visual guide pages export`.

### When the answers come

They arrive as the next user message. Don't poll or wait in a loop.

```text
<ghostex-page-answers page="7ea5c5be1f2d68ebc9e40f790db0ef29" title="Settings redesign">
{
  "Which layout should I build?": "tabs",
  "Which layout should I build? (note)": "keep search at the top",
  "Which platforms first?": ["Windows", "Phone"],
  "Which color scheme?": "skipped",
  "Additional notes": "ship macOS first [Image #1](/Users/me/…/shot.png)"
}
</ghostex-page-answers>
```

- The key is the question's `name`, or its words. You get the choice's `value`, or
  its title; `"Other"` means the note holds the answer. `"skipped"`: move on and don't
  ask again unless it blocks the work. On `rows` a line's own note arrives as
  `"<key> · <value> (note)"`.
- Say a combined pick back in one line ("Building A + D + G").
- **A page that asks nothing** ends with "Reply about this page" and a Seen button.
  Seen alone sends you nothing; a reply arrives as `{"seen": true, "reply": "…"}`.
- `answers-from="Q1: Ben's answer"` names whose answer the user took over from a shared
  page. It is the user's own answer all the same.
- `<ghostex-page-change>` asks for edits and has the exact `--replaces` command;
  `<ghostex-page-withdrawn>` means nobody will answer that page any more.

### One card on its own

On a page with five or more questions the reader can send one card before the
rest ("Send this one"), so its work can start while they read on. You then get
only that card, and the page stays open:

```text
<ghostex-page-card page="7ea5c5be1f2d68ebc9e40f790db0ef29" title="Triage" tags="Q2310" open="21">
{
  "Ghostex #2110": "merge",
  "Ghostex #2110 (note)": "start a thread for this"
}
The user sent only this card. The other 21 questions on the page are still open: …
</ghostex-page-card>
```

- Act on every card in the message, and on those only: cards that belong
  together, or were sent within the same few seconds, arrive in one message.
  The others are not answered: don't act on them, don't ask them again, and
  don't retire or replace the page while they are open.
  When you must publish a newer version, use `--replaces` and keep the sent
  cards' tags, so they stay marked as sent; a question you ask anew needs a
  new tag.
- The card shows how its work goes when you say so:
  `ghostex page card <page id> Q2310 working --thread <session ref>` when it
  starts, `… finished --link <url>` with the result, `… left` when they asked
  to leave it. A coordinator starts its thread with
  `ghostex coordinator start-thread … --card <page id>#Q2310`, which marks the
  card as working by itself.
- With `change="true"` the reader changed a card they sent before: the message
  holds what it `was` and what it is `now`. Adjust the work, and say what can't
  be undone.
- What they send at the end holds only the cards not sent before
  (`already-sent="…"` names the others). A page whose every card was sent on
  its own is finished without another message, unless they wrote in "Anything
  else?": that comes when they press Send.

## Mockups in a Live page

### Mockups that look like the app

A mockup is judged against the app it draws. One that looks like a generic
dashboard, or goes muddy on the glass, gets redone. Before drawing, look at
the real view (a screenshot; for Ghostex, the GPUI web build) and read its
colours, radii, fonts and sizes from the app's source.

- **Opaque, in the app's own palette.** The window, cards and controls are
  solid fills from the app's source: the dark set on the mockup's class, the
  light set under `[data-gx-theme=light]`, so the reader's switch flips the
  mockup with the page. Never `--gx-card`, translucent fills or
  `backdrop-filter` inside a mockup: glass on the page's glass goes muddy.
  Frame it as a window (a hairline, its real radius, a soft shadow).
- **Real logos and icons, never letter avatars.** Embed the app's own
  artwork by path. A one-colour SVG drawn in `currentColor` goes in as a mask,
  so it takes the colour the app gives it. With no artwork, use the app's
  generic icon for that kind (a desktop for a machine), never a coloured
  letter in a square.
- **State, quietly.** One word, or a small dot and a word, in the muted text
  colour. At most one accent colour in the whole mockup (red for a failure),
  never as a coloured border, a tinted card or a row of coloured pills.
  Neutral buttons, one primary.
- **Real sizes.** The app's real widths, type sizes and spacing. One main
  mockup, sized to its content rather than to the window. Thumbnails that
  compare options may be schematic (grey bars), in the same palette.
- **Nothing stray.** Every word inside the mockup is one the app shows: no
  notes, quotes or labels of your own in it, nothing peeking past its edges.
- **When in doubt, compare it with the real thing.** Render it
  (`ghostex visual check page.html --width 1280 --out page.png`, again with
  `--light`), open the picture next to a screenshot of the real view, and
  redo the mockup if it wouldn't pass for a screenshot of the app.

```css
.app { --a-win: #0d0d0d; --a-card: #161616; --a-line: rgba(255,255,255,.08); --a-fg: #e5e5e5; --a-muted: #9ca2ab;
  background: var(--a-win); color: var(--a-fg); font: 14px/1.35 Helvetica, Arial, sans-serif; }
[data-gx-theme=light] .app { --a-win: #f5f5f5; --a-card: #fff; --a-line: rgba(0,0,0,.14); --a-fg: #262626; --a-muted: #626262; }
.logo { display: inline-block; width: 16px; height: 16px; background: var(--c, var(--a-fg)); mask: center / contain no-repeat; }
.l-claude { mask-image: url(/abs/path/to/Ghostex/packages/core-ui/assets/claude.svg); } /* <i class="logo l-claude" style="--c:#d97757"> */
```

That palette is Ghostex's Settings. In a Ghostex checkout: colours and sizes
in `apps/desktop/src/app/window/settings_modal/` (`palette.rs`,
`fields/row.rs`); agent logos in `packages/core-ui/assets/<agent>.svg`, their
brand colours in `settings_modal/tabs/agents/logos.rs` (white logos take the
text colour in light); icons in `apps/desktop/assets/titlebar/` and
`apps/desktop/assets/modals/settings/`; the app icon in
`apps/desktop/resources/AppIcon.appiconset/`.

## Exported Live pages

### Exported pages

Every Live page can be exported: one HTML file that opens in any browser
without Ghostex, for the user to send to someone else (a customer, a teammate,
an issue's author) who answers it there. The user presses Export on the page's
card or in its window's ⋯ menu (on the phone, on its card or sheet); you can write the same file yourself with
`ghostex visual export <file.html or page id> --out <file.html>` (Ghostex
releases after 11.5.0; an older one says `visual export` is unknown, and
its pages have no Export button). Nothing about the
page changes: write it as usual. In the exported file the kit's send button
reads Export answers and shows the answers as JSON (Copy, Download .json), and
a page's own `ghostex.submit(answers)` does the same there (`ghostex.exported`
is set in an exported page). The file makes no requests and keeps its draft in
the browser; what the page itself loads from https still needs the internet,
so keep a page meant for export self-contained, and pictures can't be pasted
into it. Its local recordings go into the file (on Ghostex newer than 15.0.0; before
that they don't play there), up to 24 MB together (6 MB when exported on the
phone). A larger one is replaced by its picture and a line saying so, and
`visual export` tells you. When the user drops or pastes that JSON into the chat, you receive the
page's usual answers message, keyed the same way as the page's own Send, so
read it the same way. Several people may answer one exported page, so answers
to the same page can arrive more than once, once per person. A JSON for a page
from another computer arrives with the title it carries. The JSON itself, if
the user pastes it somewhere you read, looks like this:

```json
{
  "ghostexPageAnswers": 1,
  "page": "7ea5c5be1f2d68ebc9e40f790db0ef29",
  "title": "Settings redesign",
  "exportedAt": "2026-11-13T09:30:00.000Z",
  "answers": {"Q1": "tabs", "Q1 (note)": "keep search at the top"},
  "questions": [{"tag": "Q1", "question": "Which layout should I build?",
                 "key": "Q1", "value": "tabs", "label": "Tabs",
                 "note": "keep search at the top"}]
}
```

## A Live page drawn by hand

### Almost never needed

The ready-made parts (`ghostex visual parts`) draw nearly every page, and a `canvas`
holds whatever they don't have: a mockup, a diagram, a chart of a special kind, a
small tool with its own script. It can't break the page, fits a phone by itself, and
later repairs reach it. A page written by hand has none of that, and is the
kind that ends up looking broken.

Write a whole page by hand only when the page itself is what you show and no `canvas`,
`try` or `example` can hold it. Say in your reply why. The rest of this guide is for
that case.

### Build the page from a spec (options and reports)

The older way to describe a page, from before the ready-made parts. Pages written with it
keep working; start a new one with the parts.

When the decision is about how something behaves, put it inside a task the
reader can finish: a working example (an `example` in the spec, or
`<gx-example>` in your own HTML; see "A working example" below) that does what
the picked option says, shows the result, and has a way back (Cancel, Undo,
the kit's Restart). Side-by-side cards with pictures are for how something
looks. The example `ghostex visual build --example` prints has one of each.

For options compared side by side and for reports, don't write the HTML:
give Ghostex a short JSON spec and let it build the page. It writes the cards
with their Pick buttons, the Recommended ribbon, each question right under
its cards with a matching choice per card, and the column, so none of it can
come out wrong.

```bash
ghostex visual build --example > page.json   # a spec to start from
ghostex visual build page.json               # writes page.html next to it
ghostex show page.html                       # checks the page, then publishes it
```

The spec: `title` (the page's name, see Title below), `area` (the eyebrow),
`summary` (the lede), `facts` or `chips` (small chips) and `sections`, in reading order (a status page has no
sections; see "A status page is short"). Each section can have a `heading`,
`text` (a string, or a list of paragraphs), a `picture` with a `caption`,
`bullets` (Markdown links work), `cards` (`label`, `title`, `text`; a report's status cards)
and `example`: a working example, with `html` (its markup), `screens` (the
named states behind its buttons, such as `["Working", "Asked first"]`) and
`script` (JavaScript as a string, a list of lines, or a `.js` file next to the
spec), which goes at the end of the page and can use `ghostex.picks` and
`ghostex.example`. Put the example's question in the same section, so its
cards sit right under the example. When two or more sections each show a
competing choice of a question asked further down, give each one
`"pick": {"question": "layout", "choice": "tabs"}` (that question's `name` and
the choice's `value`) so each gets its Pick button. Never put `"pick"` (or
`data-question` / `data-choice`) on pictures for a yes/change question
("Merge it?", "Build it?", "Repair it?", "Seen") or on a single choice: leave
them as plain sections or figures.
A section that asks something adds `question` (its text; `tag`, `name`,
`note` and `multiple` are optional) and either:

- `options`: two to four options, each with `title`, a `picture` (an image
  path, relative to the spec or absolute) or `html` (a small mockup of your
  own), `summary` (one line on how it works), `pros` and `cons` (a string or
  a list), `stats` (`[["Work", "S"], ["Old phones", "Safe"]]`, in order),
  `recommended: true` on the one you recommend, and an optional `value`
  (the answer you get back; the title's words by default) and `choice` (the
  short line under the choice). Each option gets its own card and its own
  picture: never draw two options in one picture.
- `choices`: the same fields without pictures, for a plain choice.
- `"type": "text"` for a text box.

A page with no question is a report (`<gx-page>`, Seen). Letters
(A., B., C.) are added for you. Write the HTML yourself only for what the
spec can't hold (an interactive tool, a full-window mockup), from the
skeleton below.

### A working example: picks, screens and Restart

Wrap a working example in `<gx-example screens="Working, Asked first,
Archived">` (or give a spec section an `example`). The kit draws it on a
card with a bar under it: the named screens, which open that state when
pressed, and Restart. Each shows only once the page's script answers it
(`onScreen`, `onRestart`). The example stays mounted while the reader picks;
only Restart starts it over. A still drawing needs no `<gx-example>`: use a
`canvas`, or put it on the page as it is. In the page's script:

```js
ghostex.picks.get("archive");                  // the pick now: a value, a list for `multiple`, or null
ghostex.picks.on("archive", (value) => draw()); // now and on every change, also when a saved draft comes back
ghostex.example.onScreen((name) => open(name)); // a Screens button, or `ghostex visual check --screens`
ghostex.example.onRestart(() => reset());       // puts the example back to its start; without it there is no Restart button
ghostex.example.at("Asked first");             // tell the bar which screen the example is on
```

A question is named by its `name`, title or tag. Never read the kit's buttons
(`aria-pressed`) to learn the picks: use `ghostex.picks`. Keep every named
screen reachable from `onScreen`. `ghostex show` checks the example as it
opens, not its other screens; to try those too:

```bash
ghostex visual check page.html --screens   # every size, then every size again on each named screen
```

It fails when a screen overflows, or when nothing answered `onScreen` for it.
Older Ghostex versions have no `ghostex.picks` or `ghostex.example`; check
they exist before using them if the page may open there.

### Writing the HTML yourself

For a mockup or a small interactive tool, write **one self-contained HTML file**
from this skeleton, and keep its `<meta name="ghostex-page" content="v2">`:

```html
<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="ghostex-page" content="v2">
<title>Changes view: one scope toggle</title>
<style>
  /* Only what your mockups need: no page chrome (see below). */
</style>
</head>
<body>
<gx-page>
  <header>
    <span class="gx-eyebrow">Changes view</span>
    <h1>One scope toggle</h1>
    <p class="gx-lede">What this page is for, in a sentence or two.</p>
  </header>

  <h2>Today</h2>
  <p>What the reader should notice.</p>
  <figure class="gx-figure">
    <div class="gx-frame"><!-- the mockup, at its real size --></div>
    <figcaption>Drawn from native_changes/render.rs</figcaption>
  </figure>
</gx-page>
</body>
</html>
```

The marker tells Ghostex the page was written for this layout. A page laid
out with `<gx-page>` or `<gx-questions>` counts as this layout even without
it; any other page without it shows the reader a notice that an older
version of this guide made the page, and `ghostex show` says so when you
publish.

### Layout

- Everything goes in `<gx-page>`, which centres its children in one 720px
  column. Text, notes, mockups up to 720px wide and question cards all sit
  there. If a page skips `<gx-page>` and `<gx-questions>`, Ghostex still gives
  it the same 720px column automatically (and `ghostex visual check` notes it),
  so never add your own page-width wrapper.
- Style the content inside `<gx-page>` or `<gx-questions>`. Leave their grid
  to the kit and skip `:not(:defined)` fallbacks. These tags stay undefined
  even when the page is ready.
- Use `<gx-wide>` only for something wider than the column: a mockup of a
  whole window, or variants side by side. It is a centred band up to 1120px,
  and what it holds is centred as a group, so a heading lines up with the
  mockup under it. `<gx-wide size="full">` spans the whole window; it is
  rarely needed.
  Columns you lay out yourself in it must also look right when they wrap to
  one: size the tracks to the mockup and add `justify-content: center`.
  `ghostex visual check` fails a wide block whose mockups fill one side only.
  In `<gx-wide>` Ghostex lines up a tab bar, switch, legend or caption with
  the page's text, or with the mockup's left edge when that is further left,
  so give those no side margins; the check warns when your own CSS keeps one
  far left of the text.
- A mockup keeps its real size: give the mockup itself a fixed width and put
  it inside a `.gx-frame`, which scrolls sideways on a narrow window instead
  of squeezing it. Put notes and captions above or below it, never beside it.

### Phones, foldables and large text

Every page must read well at any width from a 360px phone through a 900px
foldable or tablet to a computer, and with the phone's large text setting
(it makes text bigger, not boxes). Readers often open pages in the Ghostex
phone app. Design mobile-first: write one column, then let it widen.

- Side by side only in rows that wrap: options in a `.gx-options` row, cards
  in a `.gx-grid`, stats in `.gx-stats`, or your own
  `grid-template-columns: repeat(auto-fit, minmax(min(100%, 280px), 1fr))`.
  Pick the minimum from the widest thing a column holds: a column with a
  340px mockup needs 340px plus the card's padding (`style="--gx-option-min:380px"`
  on the `.gx-options` row, `--gx-grid-min` on a `.gx-grid`). Never a bare
  `grid-template-columns: 1fr 1fr`, a row of fixed widths, or a breakpoint
  that only switches at 600px: a foldable is 700 to 900px wide.
- Grid and flex children that hold text get `min-width: 0`, and their text
  must wrap: no `white-space: nowrap` on anything longer than a pill, and
  `overflow-wrap: anywhere` on long paths, URLs and commands.
- Pills, chips, badges, keys and IDs get `white-space: nowrap` and
  `flex: none`, so `SPX-123` never breaks into `SPX-` over `123`.
- Keep stat values short (a number or two or three words); `.gx-stats`
  wraps them and puts fewer stats on a row when a word doesn't fit.
- Anything with a real, fixed width (a device frame, a toolbar, a panel or
  composer mockup) gets that width on itself and goes in a `.gx-frame`:
  the frame stays inside its column and scrolls sideways, with a fade at the
  edge, instead of the mockup being squashed or cut. Never give the
  `.gx-frame` itself a `width` or `min-width`.
- No `overflow: hidden` on text without `text-overflow: ellipsis`, no fixed
  heights on boxes of text, and nothing see-through or in normal flow placed
  over text (transparent `position: absolute` labels, negative margins; an
  opaque floating menu or popover over mockup text is fine).
- Outside a `.gx-frame`: no `width` or `min-width` over 360px, no `100vw`,
  and no `white-space: nowrap` on a sentence.
- Images shrink to the column by themselves; on the phone a tap opens them
  full size.

Ghostex fits a page that misses some of these (it widens or stacks the
columns, keeps frames inside their column, keeps the pills whole and makes a
too-wide block scroll sideways), but a page that needs it reads worse, and
some mistakes it can't fix.

`ghostex show` checks every page itself before it publishes it, so publish
when the page is ready; you don't need to check it first. If something is
wrong it refuses, says what, and nothing reaches the reader: fix what it lists
and run it again.

Whether you look at the page before you send it is up to you. The check finds
what doesn't fit, not what looks wrong, so a look can be worth it for a mockup
you drew yourself, and rarely is for text, options or screenshots:

```bash
ghostex visual check page.html --width 900 --out page.png   # one size, one picture
ghostex visual check page.html   # 360, 600, 900 and 1280px, then 360 and 900px with 130% text
                                 # (add --screens for a working example's named screens)
```

Run `ghostex visual check` and `ghostex show` as commands of their own that
start with `ghostex` (not after `cd … &&`, and with no variables in front), so
Codex's sandbox lets them reach Ghostex, which opens the page for you.

Both open the page at the same sizes and list, by CSS selector, every box
whose content overflows it or is cut off, content a sideways scroller can't
reach, and text drawn over other text; `visual check` also saves a screenshot
of each size and ends with an error while any are left. They also fail,
under "Pick buttons", on a question that sits under mockups with no Pick
button tied, and on lettered choices ("A. …", "B. …") asked under one
combined picture: give each option its own card (see Live pages with
questions), or build the page from a spec, and, under "Nothing to pick", on a
question with no `<gx-choice>` of its own, a card tied to a question or choice
that does not exist, and an option card (one marked Recommended, or one in a
`.gx-options` row of lettered or Recommended options) with no Pick button; each
line says the markup that fixes it. `ghostex show` repairs safe mechanical slips
first, then checks (generic titles and question placement too), for both local
files and `--computer` remote pages, and refuses before printing a chat card
while overflow, overlap, unpickable cards or repeated lists remain. `--no-check` is
refused; for a rare emergency pass `--allow-broken --reason "<why>"`. If
`visual check` can't read an `.html` file, this Ghostex is older than the check:
skip it.

A file is one page. Both refuse a file that holds a second copy of the page or
anything after its closing `</html>`, which a script patching the built file
easily leaves behind. Change the spec and build again instead.

### No page chrome of your own

Ghostex injects the page's look, so a page that styles itself fights it:

- No colours, backgrounds or fonts on `html`, `body` or `:root`, no
  `color-scheme`, no padding or margins on `body`, and no container or
  `max-width` wrapper of your own.
- No Dark / Light switch: Ghostex gives the reader one (in the page window's
  ⋯ menu, or beside the title in a browser). A page follows Ghostex's theme,
  and the reader flips the whole page with it.
- No toolbars, buttons, tabs, callouts or cards of your own: use these.
  - `<span class="gx-eyebrow">`, `<h1>`, `<p class="gx-lede">` in the
    `<header>`; `<h2>` for sections, `<h3>` for parts.
  - `<div class="gx-callout">` (add `data-tone="warn"`, `"good"` or `"bad"`).
  - `<div class="gx-card">`, several in a `<div class="gx-grid">`.
  - Options compared side by side: `<div class="gx-options">` holding one tied
    `<section data-question data-choice>` per option, each also listed as a
    `<gx-choice>` in the question under the row (see Live pages with questions), a
    `<span class="gx-ribbon">Recommended</span>` first in the recommended one,
    `<div class="gx-chips"><span class="gx-chip"><b>38</b> files</span></div>`
    for small facts,
    `<ul class="gx-pc"><li class="gx-pro">One click</li><li class="gx-con">Needs Undo</li></ul>`
    for an option's trade-offs and
    `<div class="gx-stats"><div class="gx-stat"><small>Time</small><b>28m</b></div></div>`
    for the numbers each option is judged by (one quiet line in an option).
  - `<gx-example screens="A, B">` around a working example, not a still drawing (see
    "A working example" above).
  - `<figure class="gx-figure">` with an `<img>` or a `.gx-frame`, and a
    `<figcaption>`.
  - `<gx-tabs>` with one child per tab: `<section data-tab="Before">…`. The
    kit adds the tab bar.
  - `<span class="gx-seg"><button aria-pressed="true">A</button><button>B</button></span>`
    for a segmented control in your own tool, `<button class="gx-button">`
    (add `gx-primary` for the main action).
  - Tables, lists, `<code>` and `<pre>` are styled already.

### Theme

Ghostex paints every page itself: a soft neutral grey backdrop (or, in
the desktop's page window, the app's blurred artwork or wallpaper under a
readable glass tint) behind frosted glass cards, so leave `html` and `body`
backgrounds transparent and never paint them.
Style what you draw with the theme tokens, so it reads right in dark and
light: `--gx-bg`, `--gx-surface` (soft fills inside a card), `--gx-raised`
(controls), `--gx-card` and `--gx-card-border` (a glass panel of your own;
add `backdrop-filter: blur(22px)`), `--gx-line`, `--gx-line-strong`,
`--gx-fg` (titles), `--gx-text`, `--gx-muted`, `--gx-accent`, `--gx-pick`
(the neutral ink of a highlight or a pick), `--gx-warn`, `--gx-good`,
`--gx-bad`, `--gx-code-bg`, `--chart-1` … `--chart-6`, `--font-sans` and
`--font-mono`. Never an opaque black or grey slab around your own content:
it hides the backdrop and reads as a hole in the glass. A mockup of an app
window is the exception, framed as a window (below).

### Make it look good

A page is judged at a glance, first as the card in the chat, which shows its
top (the header and the first lines), then in the window. Aim for the look of
`examples/plan-review.html` beside this skill: copy its shape, not its words.

- **A strong top.** A short `.gx-eyebrow` (area · purpose), a specific `<h1>`
  that says what is being decided, a one-line `.gx-lede`, and a row of
  `.gx-chip` facts. The first options start right under it, so the card
  shows them too.
- **Compare side by side.** Two to four options in one `.gx-options` row
  inside `<gx-wide>`, at most two to a line (the row puts a third and fourth
  under the first two; never squeeze four into one line), each a tied
  section: a title (`A. Name`, the kit adds its Pick button), one line on how it works, a small but real picture (a
  mini UI, lanes on a timeline, a chart, a before and after), and the two or
  three `.gx-stat` numbers it is judged by. Draw every option on the same
  scale (the same axis, the same units), so the differences show without
  reading. Mark the recommended one with a `.gx-ribbon` and `recommended`.
- **Then one question.** The `<gx-question>` sits directly under the row,
  with one `<gx-choice>` per card, in the same order, its `value` exactly the
  card's `data-choice`. Always write those choices: the cards get their Pick
  buttons from them. When every choice has its tied variant, the question
  shows only what was picked and its note, not the choices again, so put each
  option's trade-off on its card (a `.how` line, `.gx-stat`s).
- **One question per dimension.** When the variants differ in more than one
  way (a look, a layout, extras), split them: one `.gx-options` row and one
  question for each kind of choice, never one long list that mixes them, so
  A + D + G is three picks, not Other and a note. Give a question `multiple`
  unless its choices truly exclude each other, and when they do, say why in
  its `<p>` ("one surface only"). Say there that a mix is welcome in the
  note, and mark every choice you recommend. `ghostex visual check` warns
  about a pick-one list that looks like several kinds of choice. When the
  answers arrive, say the combined pick back in one line ("Building A + D +
  G").
- **Not too long.** Header, options and question fit roughly one screen.
  Leave out what the reader won't use to decide: more pages are better than
  one long one.
- **Glass around, the app inside.** Rely on the kit's cards and tokens for
  the page; a mockup follows "Mockups that look like the app" above.

Older Ghostex versions don't have `.gx-options`, `.gx-ribbon`, `.gx-chip` or
`.gx-stat` and show those blocks plainly, one under another; the page still
works.

### Images, sandbox, publishing

1. Libraries from an https CDN load fine. Local images are embedded
   automatically, by absolute path (`<img src="/Users/me/shot.png">`,
   `url(C:/shots/a.png)`) or, from Ghostex 10.23, by a path relative to the
   HTML file (`<img src="img/a.png">`, `srcset`, CSS `url(img/a.png)`). On
   older versions use absolute paths. `ghostex show` refuses a page whose
   local images are missing or not images and names them; fix those paths.
   The finished page, images included, can be up to 8 MiB (older versions
   also cap the HTML file itself at 512 KiB). `ghostex visual check` ends
   with the page's size, the space left and its largest parts first (each
   image by its path, inline scripts and styles, what Ghostex adds), so you
   know what to shrink before `ghostex show` refuses it. Embed screenshots with
   `<img>`, at full size while the page fits that limit: the reader can open such
   a picture and zoom in (not a CSS background), and a shrunken one stays blurry. On macOS, photograph the
   part of the screen (`screencapture -x -R x,y,w,h`), not one window (`-l`): alone, a
   see-through window loses what is behind it and its dark panels turn grey. Every other request must be
   https. Video and audio never play on their own (on Ghostex newer than
   12.8.0 `autoplay` and a `play()` the reader didn't start are refused), so
   give every `<video>` and `<audio>` `controls`.
   Use `<video src="demo.webm" controls playsinline preload="none"></video>`.
   Prefer WebM (VP9 and Opus) for older viewers. Keep the original file beside
   the HTML or use a direct HTTPS media URL. Ghostex stores local recordings
   separately and can make a WebM alternative for MP4 clips up to two minutes.
   A video may offer several `<source>` files: the player uses one the reader's
   device can play (H.264 first on phones) and tries the others if it fails.
   Web videos load from their host on Play. Avoid private URLs and filenames
   in labels. Share the Live page link so recipients can stream long recordings.
   Passwords, keys and tokens never go to GitHub, Discord or a public share link.
2. The page runs in a sandbox with no origin of its own: `localStorage`,
   cookies and requests to `http://` or `localhost` don't work. Keep state in
   memory. The one way back to you is the reader's answers (below).
   A set of pages (a cover page and its decks) can link to each other by a
   path relative to the HTML file (`<a href="decks/sales.html">`): on
   Ghostex newer than 11.12.0 the reader goes to that file's own page in
   place. Write each linked file as a Live page (the skeleton above) in the
   cover's folder or under it, and publish only the cover: a page opened
   through its link answers to you like the cover, its answers and Mark as
   read reach you, and it waits in the reader's Needs you once opened. A file
   outside the cover's folder opens only if you publish it with
   `ghostex show` yourself. Link only pages you wrote: a linked page can send
   you answers as the reader, so a page someone else wrote could speak to you
   in the reader's name. One cover's links make at most 50 such pages; past that a
   link opens read-only. On older versions such a link says 404, so give each
   page its own card there.
3. Publish it:

   ```bash
   ghostex show page.html --title "Settings: where the extension catalog lives"
   ```

   If it says the page has no `ghostex-page` marker, you wrote it from an
   older copy of this skill: load the skill again and use the skeleton above.
4. Paste the ```visual block it prints into your reply exactly as printed
   (`ghostex show` prints only that 3-line block on stdout and writes notes and
   warnings to stderr, so never pipe it through `tail` or `grep`).
   The chat shows it as a card for your page. Clicking the card opens the page
   where the reader chose under Settings > Chat > Open Live pages in: a
   floating window over the chat (the default), the Files view or their
   browser, and the floating window's ⋯ menu has Open in browser. The
   reader decides, so publish every page the same way and leave the block's
   `"open": "popup"` mark in: some older Ghostex apps float only a marked card
   and open any other in the browser. Older Ghostex versions print the block
   without `"open"`; paste it as printed.

   A page with no questions (a report, a mockup to look at, a comparison)
   waits for the reader until they mark it seen: Ghostex ends it with a
   "Reply about this page" box and gives it the bar a page with questions has,
   with Seen in place of Send (it says Send as soon as they type a
   reply), and its
   block carries `"awaitsSeen": true`, which keeps it in the reader's list of
   things that need them. Pressing Seen with no reply marks it seen and
   clears it from their list without sending a message to your chat; if they
   write a reply and press Send, you receive the page's answers
   message with `{"seen": true}` and `"reply"`:

   ```
   <ghostex-page-answers page="7fb3c974921c07aade81deda4809122d" title="Release notes draft">
   {
     "seen": true,
     "reply": "Looks good, ship it."
   }
   </ghostex-page-answers>
   ```

   Read the reply like any message from the reader. Do not add a button of
   your own for this.

   **Worker threads of a v2 coordinator:** `ghostex show` delivers your page
   straight to the coordinator's Inbox and chat without pasting a ```visual
   block. In your final report, cite the clickable `[Title](url)` `/visual/<id>`
   link printed on stderr, never a raw local `.html` file path.

   **Workers of a lead:** by default `ghostex show` delivers your page to your
   lead's chat. Pass `--keep-local` when you are talking directly to the user
   (for example, as a sub-lead) and want the page to stay in this chat instead
   (then paste the ```visual block as usual). Coordinator threads cannot use
   `--keep-local`; their pages always go to their coordinator's Inbox.

Publishing a newer version of the same file with `ghostex show` replaces its
older cards by itself. To replace an older page from a different file, pass
`--replaces <id|url|file.html>` to `ghostex show` (the reader's draft picks
carry over automatically). To take back a page that is out of date, with its
open questions, run `ghostex page retire <page>` (newer Ghostex;
`ghostex page --help` says how). When the reader asks for edits from a Live
page's menu or send bar, Ghostex sends `<ghostex-page-change>` with their
note, what the section numbers in it stand for, picks so far, and the exact
`--replaces` command; when they withdraw a
page, Ghostex delivers `<ghostex-page-withdrawn>` so you stop waiting for its
answers.

If `ghostex show` is an unknown command, say this Ghostex is too old to show
pages and give the HTML file's path instead.

### Live pages with questions

Only for questions the reader can answer by seeing something: two layouts to
choose between, a mockup to react to, a diagram to mark up. Plain questions go
in a ```questions block (above). Write the page with the question kit every
page has. First run `ghostex show help`: if it doesn't mention
`gx-questions`, this Ghostex can't take answers from a page, so ask in the
chat instead.

A question page is the same skeleton (keep the marker) with
`<gx-questions>` in place of `<gx-page>`. Every variant carries `data-question`
and `data-choice` (first bullet below), which gives it a Pick button:

```html
<gx-questions>
  <header>
    <span class="gx-eyebrow">Settings</span>
    <h1>Settings redesign</h1>
    <p class="gx-lede">Two layouts for the page, then the header.</p>
  </header>
  <gx-wide><div class="gx-options">
    <section data-question="Q1" data-choice="tabs"><h3>A. Tabs</h3><!-- mockup A --></section>
    <section data-question="Q1" data-choice="one page"><h3>B. One long page</h3><!-- mockup B --></section>
  </div></gx-wide>
  <gx-question tag="Q1" title="Which layout should I build?">
    <p>Why it matters, in a sentence or two.</p>
    <gx-choice value="tabs" recommended>A. Tabs<small>One page per area.</small></gx-choice>
    <gx-choice value="one page">B. One long page</gx-choice>
  </gx-question>
  <section data-question="Q2" data-choice="Compact"><h3>A. Compact</h3><!-- header mockup --></section>
  <section data-question="Q2" data-choice="Large title"><h3>B. Large title</h3><!-- header mockup --></section>
  <gx-question tag="Q2" title="Which header style?">
    <gx-choice>Compact</gx-choice>
    <gx-choice>Large title</gx-choice>
  </gx-question>
</gx-questions>
```

- **Every card's choice is written in its question.** For each tied card,
  the `<gx-question>` under it lists a `<gx-choice>` whose `value` is the
  card's `data-choice` (as `tabs` and `one page` above). A question with cards
  above it and no `<gx-choice>` of its own shows no choices to pick
  in older Ghostex versions, so `ghostex visual check` fails it and prints
  the lines to add. Only rows (`<gx-pick>`, `data-pick`, below) make their own
  choices; cards never replace them. Cards that only compare (Today and a
  proposal) are no choice: put them in a `.gx-grid` of `.gx-card` with no
  `.gx-ribbon`, since a card marked Recommended, or a `.gx-options` row of
  lettered cards, must have a Pick button.
- **Tie every variant to its choice, so each mockup has a Pick button at the
  right end of its title and the reader never has to scroll down to choose.**
  Wrap the variant's title and its mockup in one element with `data-question`
  (the question's `name`, title or tag) and `data-choice` (the choice's
  value, label or letter), for example
  `<section data-question="Q1" data-choice="tabs"><h3>A. Tabs</h3>…</section>`
  (as in the example above). The kit puts a Pick button by that title (or,
  when a short eyebrow line such as `<div class="gx-eyebrow">1 · High</div>`
  sits right above the title, at the right end of that eyebrow), shows
  the variant picked there and in the question (clicking either clears both).
  It adds no note box under the mockup (the reader's notes go in the
  question's own note box), so never tell the reader they can write a note
  under each mockup. Older Ghostex versions ignore the attributes; the
  question still works.
  - A question whose variants you did not tie still gets Pick buttons when the
    kit can read them: a heading above the question (after the previous
    question) that starts with a choice's letter (`A. Tabs`, `Option B:`) or
    is exactly a choice's label gets that choice's Pick button. Never rely on
    it: a heading that matches nothing, or two choices, or the same choice as
    another heading, gets no button, because a wrong Pick is worse than none.
  - When a question sits under mockups and no Pick could be tied,
    `ghostex visual check` fails and `ghostex show` says so, naming the
    question. Add the attributes and check again. Never put `data-question` /
    `data-choice` (or `"pick"`) on pictures for a yes/change question
    ("Merge it?", "Build it?", "Repair it?", "Seen") or on a single choice —
    leave them as plain sections or figures, and they pass without Pick buttons.
    For other context pictures (such as a before-and-after pair above a
    non-yes/no question), put `data-gx-no-pick` on each `<figure>` or on the
    element around them so the checker leaves them alone — never use
    `data-gx-no-pick` on designs the reader chooses between. (`ghostex visual build`
    adds it automatically for a report section's own pictures.)
- **A list you ask about carries its picks on its rows** (see "Lists you
  ask about" below): never list the items above a question and then again
  as its choices.
- Put the whole page in one `<gx-questions>`. It lays out like `<gx-page>`:
  the column, with `<gx-wide>` only for mockups wider than 720px (the
  wide Settings mockups above; the small header mockups stay in the column).
  Never put a mockup inside a question.
- Each question sits directly below the visual it asks about: a mockup, then
  its question, then the next mockup and its question, so the reader answers
  while the picture is still on screen instead of scrolling back up. When one
  question compares several variants, put them side by side (or stacked)
  immediately above that question, with nothing in between, and keep them
  compact enough to be seen together with it. Side-by-side variants go in a
  `.gx-options` row (inside `<gx-wide>`), so they stack on a phone; see
  Make it look good. Draw each variant once, in the
  page's theme; the reader checks the other theme with the switch. Never
  collect all the mockups first and all the questions at the end (or all the
  questions at the top): `ghostex visual check` and `ghostex show` refuse pages
  that group all visuals together away from their questions.
- `<gx-question>`: `title`; `tag`, an optional short label such as an issue
  id; `name`, the answer's key (the title when there is none); `multiple`
  for several picks; `type="text"` for a text box instead of choices;
  `preselect="false"` to open it blank even though a choice is
  recommended (for an answer the reader must give on purpose, such as
  deleting something); `type="menus"` for named `<select>` menus whose answer is
  `{"<menu name>": "<value>"}` (an `<option data-when="agent=Claude">` shows
  only while the menu named `agent` has that value, `a=x; b=y` needs both;
  `<select data-look="tiles">` draws its options as logo tiles, with
  `data-logo` naming a logo class and `data-note` a small line, and
  `data-look="seg"` as segmented buttons);
  `together="<word>"`, the same word on questions whose answers only work
  together (they are then sent together, see One card on its own). Content
  before its choices, such as a `<p>`, explains the question. Link what the
  question is about here too: a Markdown link or a bare `https://` address in
  `title` becomes a link, and a `<p>` takes an `<a href>`.
- `<gx-choice>`: its text is the choice and a `<small>` inside is a one-line
  detail. `value` is what you receive (the text without the `<small>` when
  there is none). `recommended` adds a Recommended badge and opens it
  already picked (every recommended one for `multiple`), so the reader can
  send your recommendations as they are; mark exactly one per pick-one
  question. A recommended row or a card with a `.gx-ribbon` opens picked
  too. `picked` picks a choice without the badge; when a question has
  `picked` choices it opens on those instead. A `data-pick` row takes
  `data-picked`.
- List a question's choices in exactly the order its variants appear above
  it: the first variant on the page is the first choice, and a variant
  lettered "A." is choice a. Never move the recommended choice to the top;
  mark it with `recommended` where it already sits. A question whose choices
  run C, B, A under mockups A, B, C makes the reader pick the wrong one.
- Write only that markup. When every choice of a question has its tied
  variant or row, the question shows what was picked as chips and its
  text box, not the choices again (still write the `<gx-choice>` lines for
  tied cards; only rows make their own). The kit letters the choices, puts a
  text box ("Or type your own answer" when nothing is picked, switching to
  "Add a note (optional)" once a choice is picked; typing with no pick sends
  `"Other"` with that text, or adds a note to a pick) under every choice
  question, ends the page with
  an "Anything else?" box (the reader can type there and paste or attach images), and adds
  the send bar: on a computer a row at the top that says how much is answered, and Send in the
  page's bottom right corner; on a phone both flat on the bottom edge (above the keyboard while the
  reader types). The page ends above them, so leave no space for them and put nothing fixed there. Nothing is preselected
  unless you mark it `recommended` or `picked` (the reader can also click a
  pick again to clear it), and a question left blank arrives as `"skipped"` (`null` in older
  Ghostex versions). Don't write your
  own form, button, "Other" choice, note box or "Anything else?" question.
- Once sent, the page is locked; opening it again shows the answers and an
  Answered note.
- Paste the block exactly as `ghostex show` printed it: for a question page it
  lists the page's tags (`"questions": ["Q1", "Q2"]`), which is how the chat
  counts the page as unanswered and links its tags.
- After pasting the card, end your turn. Don't poll or wait in a loop: the
  answers arrive as the next user message, which the chat shows as an answers
  card while the page's card reads Answered. A note arrives under the
  question's key plus ` (note)`, and the "Anything else?" box, when filled
  in, arrives last as `"Additional notes"`. A pasted or attached image arrives as an
  `[Image #N](path)` reference you can open:

  ```text
  <ghostex-page-answers page="7ea5c5be1f2d68ebc9e40f790db0ef29" title="Settings redesign">
  {
    "Which layout should I build?": "tabs",
    "Which layout should I build? (note)": "keep search at the top",
    "Which platforms first?": ["Other"],
    "Which platforms first? (note)": "Linux only",
    "Additional notes": "keep search at the top [Image #1](/Users/me/…/shot.png)"
  }
  </ghostex-page-answers>
  ```
- On a page shared through a link the user can put another person's answer on
  their own page before they send. `answers-from="Q1: Ben's answer; Q2:
  Chloe's note"` then names whose it was. These are the user's own answers all
  the same: they chose them. An added note stands under the user's as
  `Ben: …`.

### One card on its own

On a page with two or more questions the reader can send one card before the
rest ("Send this one"), so its work can start while they read on. You then get
only that card, and the page stays open:

```text
<ghostex-page-card page="7ea5c5be1f2d68ebc9e40f790db0ef29" title="Triage" tags="Q2310" open="21">
{
  "Ghostex #2110": "merge",
  "Ghostex #2110 (note)": "start a thread for this"
}
The user sent only this card. The other 21 questions on the page are still open: …
</ghostex-page-card>
```

- Act on every card in the message, and on those only: cards that belong
  together, or were sent within the same few seconds, arrive in one message.
  The others are not answered: don't act on them, don't ask them again, and
  don't retire or replace the page while they are open.
  When you must publish a newer version, use `--replaces` and keep the sent
  cards' tags, so they stay marked as sent; a question you ask anew needs a
  new tag.
- The card shows how its work goes when you say so:
  `ghostex page card <page id> Q2310 working --thread <session ref>` when it
  starts, `… finished --link <url>` with the result, `… left` when they asked
  to leave it. A coordinator starts its thread with
  `ghostex coordinator start-thread … --card <page id>#Q2310`, which marks the
  card as working by itself.
- With `change="true"` the reader changed a card they sent before: the message
  holds what it `was` and what it is `now`. Adjust the work, and say what can't
  be undone.
- What they send at the end holds only the cards not sent before
  (`already-sent="…"` names the others). A page whose every card was sent on
  its own is finished without another message, unless they wrote in "Anything
  else?": that comes when they press Send.

### A Live page about one card

Beside "Send this one" stands "Live page": the reader wants one card explained
before they answer it. You get the card's words, links and questions, with
what they picked and wrote so far:

```text
<ghostex-page-card page="7ea5c5be1f2d68ebc9e40f790db0ef29" title="Triage" tags="Q2310" open="21" asks="live-page" ask="explain-…">
{
  "Live page about this card": "A closed page goes on playing",
  "Note so far": "I don't get what stays open"
}
The user wants a Live page about this card. They have not answered it: …
```

- It is no answer. The question stays open: don't act on it, and don't retire
  or replace the page it is on.
- Explain that one card in plain words: what happens now, what each answer
  would change, and what you recommend, with pictures where they help. Leave
  the question itself on the page it is on.
- When they send the rest of the page meanwhile, you get those answers as
  cards, with "Asked for a Live page, no answer yet: Q2310." Those questions
  wait for your page: never take the recommended answer for theirs, and don't
  start on part of them when several are named. "Note on …, no answer yet" is
  what they typed there, not an answer.
- Publish it with `ghostex show <file.html> --about <page id>#Q2310`, as the
  message says: the card then links to your page.

### Lists you ask about: picks on rows

When a page lists items (feature requests, issues, files, findings) and asks
which ones, or which one, the reader picks on each item's own row. Never write
the items above a question and then again as its `<gx-choice>` lines: the
reader would read a row, scroll down to find it in the question, pick, and
scroll back. `ghostex visual check` refuses a question that repeats three or
more items listed above it. Only when `ghostex visual --help` mentions
`<gx-pick>`; older Ghostex versions show the rows as plain text.

Write each item once, as a `<gx-pick value="…">` holding Markdown (as long as
it needs: paragraphs, lists, tables, fenced code, links, images by path,
quotes, and raw HTML for a small mockup in a `.gx-frame`), inside an element
with `data-question` naming the question. Start each with a heading: it is the
row's title and its label. The question gets no `<gx-choice>` lines; the kit
makes them from the rows, in their order. This is for rows only: mockup cards
tied with `data-question` + `data-choice` still need their `<gx-choice>` lines
(see Live pages with questions):

```html
<div data-question="Q7">
  <div data-pick-group>
    <h3>Agent workflow</h3>
    <gx-pick value="FB-34" recommended>
      ##### `FB-34` Edit ticket details after it is created

      Agents can't change a ticket's requester email once it exists.

      - Requester email and name
      - Description

      > I copy the email into a note, then ping an admin.
    </gx-pick>
    <gx-pick value="FB-29">
      ##### `FB-29` Canned responses in New ticket

      | Where | Today | After |
      |---|---|---|
      | New ticket | No | Yes |
    </gx-pick>
  </div>
</div>
<gx-question tag="Q7" multiple title="Which of these go in before cutover?">
  <p>Whatever you leave unpicked is planned for after cutover.</p>
</gx-question>
```

- **Rows in HTML:** `data-pick="value"` on any element (an `article`, an
  `li`, a table's `tr`) works the same, with `data-recommended`; its first
  child heading is its title. `data-question` may sit on the row itself.
- **Side by side:** put the rows in a `.gx-options` row (with
  `data-question` on it) to compare two to four as cards, for example for a
  pick-one question.
- **Groups:** wrap rows in an element with `data-pick-group` whose first
  heading names the group; for pick many its heading gets a checkbox that
  picks the whole group.
- **What the kit adds:** a checkbox at the start of every row (a radio for a
  question without `multiple`; the whole row picks, links, code, tables and
  pictures in it do their own thing), a Note on every row, a filter, Picked
  only and Pick recommended above a list of eight rows or more, a bar at the
  bottom of the screen while the rows are on it, and the keys (arrows or J
  and K, Space, O to open a row, N for its note). A row longer than about 16
  lines folds behind Show more, which names what it hides. Don't add any of
  this yourself, and don't shorten an item to fit: write it whole.
- **The question** under the rows shows what was picked as chips and
  its text box. Give it the `title`, `tag`, `multiple` and a `<p>`, nothing
  else. A `<gx-choice>` you do write for a row (to give it another label)
  is matched to the row by its value or label.
- **The answers** have the usual shape: the picked values as a list (one
  value for pick one), keyed by the question, and each row's note as
  `"<key> · <value> (note)"`:

  ```text
  {"Which of these go in before cutover?": ["FB-34", "FB-30"],
   "Which of these go in before cutover? · FB-30 (note)": "after the import",
   "Which of these go in before cutover? (note)": "revisit search later"}
  ```

For an answer the kit can't ask for, such as a ranking or a spot on a
mockup, a page can send its own: `ghostex.submit(answers)` posts any JSON
under 1 MiB and returns a promise that rejects with an `Error` saying why it
wasn't sent. While Ghostex can't be reached (a dropped phone link, a restart)
newer versions keep trying instead of rejecting and call an optional second
argument, `ghostex.submit(answers, onRetry)`, with a message to show each
time; `ghostex.answered` and `ghostex.answers` tell a reopened page what
was sent; an element with `data-gx-answered` is where the Answered note goes.
A page takes one set of answers either way.
Call it from a button the reader presses. It rejects when they pressed nothing
in the last few seconds, so a page never answers when it loads, from a timer,
or because a choice was picked.

What the reader picks and types is kept until they send, also when they close
and reopen the page: the kit's picks and the value of every named `input`,
`textarea` and `select` are saved and filled back in on their own. For other
state (a ranking, marks on a mockup), call `ghostex.saveDraft(value)` with any
JSON as it changes and read it back from `ghostex.draft` when the page loads;
check `ghostex.saveDraft` exists first, since older Ghostex versions lack it.

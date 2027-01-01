//! The question kit every published page carries: an agent writes its questions as markup and the
//! kit draws them the same way on every page.
//! Whenever you change `KIT_STYLE` or `KIT_SCRIPT` (or any file included into them), bump
//! `KIT_REV` in `server/src/visual_pages/builtin.rs` so computers relaying pages from an older
//! connected computer upgrade them to your fix.
//!
//! ```html
//! <gx-questions>
//!   <h1>Settings redesign</h1>
//!   <gx-wide>…a full-width mockup the questions refer to…</gx-wide>
//!   <gx-question tag="Q1" title="Which layout?">
//!     <p>Why this matters.</p>
//!     <gx-choice recommended>Tabs<small>One page per area.</small></gx-choice>
//!     <gx-choice>One long page</gx-choice>
//!   </gx-question>
//!   <gx-question title="Anything else?" type="text"></gx-question>
//! </gx-questions>
//! ```
//!
//! A mockup can stand for one choice: an element with `data-question` (the question's `name`,
//! title or tag) and `data-choice` (the choice's value, label or letter), usually the element
//! holding the variant's title and its mockup, gets a Pick button at the right end of its first
//! heading's row. Clicking the card's background or plain text toggles the same choice and
//! updates both the card and the question. Notes stay in the question's own note box.
//!
//! ```html
//! <section data-question="Q1" data-choice="tabs"><h3>A. Tabs</h3>…mockup…</section>
//! ```
//!
//! A question with choices and no tied mockup gets them tied by the kit (`autoTie`): a heading above
//! it (after the previous question) that starts with a choice's letter ("A. Same layout") or reads as
//! its label gets that choice's Pick button, at the right end of the heading's row. A heading that
//! matches nothing or is ambiguous stays untouched, and a question under mockups that gets no Pick is
//! listed in `window.__ghostexKit.untied` for `ghostex show` / `ghostex visual check` to warn about.
//!
//! A question that lists no `<gx-choice>` but has cards tied to it gets its choices made from those
//! cards (`addCardChoices`), so the reader can always pick; the kit reports it in
//! `window.__ghostexKit.made`, with the questions left with only "Other" (`empty`), the tied cards
//! whose question or choice does not exist (`orphans`) and the option cards that look pickable but
//! carry no Pick button (`loose`), all of which `ghostex visual check` refuses.
//!
//! A list of items asked about carries its picks on its rows (`bindRows`): a `<gx-pick value>` (its
//! Markdown already rendered by prepare.rs) or any element with `data-pick`, tied to the question
//! named by its own `question` / `data-question` or the nearest `data-question` around it. Each row
//! becomes a choice of its question when the question doesn't list it, gets a checkbox (a radio for
//! pick one), a Note and, when long, a fold; `[data-pick-group]` groups rows under a checkbox. A
//! question whose every choice has its row or picture shows the picks as chips instead of its list,
//! and a question that repeats items listed above it is reported in `window.__ghostexKit.repeated`.
//!
//! The page template (v2, pages that carry `<meta name="ghostex-page" content="v2">`, version.rs):
//! `<gx-page>` and `<gx-questions>` lay their children out in one centred column
//! (`--gx-text-width`, 720px, with a `--gx-gutter` on each side). A `<gx-wide>` child is a centred
//! band up to `--gx-wide-width` (1120px; `size="full"` for the whole window) whose blocks are
//! centred as a group, each as wide as its widest frame and never narrower than the column, so a
//! variant's heading, its Pick button and its mockup share the same edges. A `<header>` child holds
//! the eyebrow, title and lede, and the kit puts the reader's Dark / Light switch beside the title
//! on a v2 page. The kit also styles headings, code, tables and a few components (`.gx-eyebrow`,
//! `.gx-lede`, `.gx-callout`, `.gx-card`, `.gx-grid`, `.gx-figure`, `.gx-frame`, `.gx-seg`,
//! `.gx-button`, `<gx-tabs>`, and for options compared side by side `.gx-options`, `.gx-ribbon`,
//! `.gx-chips`/`.gx-chip` and `.gx-stats`/`.gx-stat`), all at low specificity so a page's own CSS wins. Every colour is a
//! theme token (theme.rs `THEME_STYLE`). A page that paints its own background in the other theme
//! moves the theme to match ("follow paint") and gets no switch.
//!
//! CDXC:SessionChat 2026-10-27 DECISION:
//! User, on a published page whose sections ran from the window's left edge while its title sat in the centred column, with the Pick button at the far right: "why is the stuff u shared here not centered … pls fix and make future generated ones … not have this issue", then picked the Editorial look and 720/1120 widths. `<gx-wide>` used to span the window, and its auto margins centred only children with their own width, so headings, notes and frame wrappers started at the left edge; it is now a bounded centred band whose content is centred as a group.
//!
//! CDXC:SessionChat 2026-12-25 DECISION:
//! User, on a page whose mockups filled only the left half of the wide band after its two columns fell to one: "why is this not centered in this live page fix". A single mockup narrower than its `.gx-frame` is centred in it, and `ghostex visual check` fails a wide block whose mockups sit off centre (`offcentre` in ghostex_cli/visual_page_check/).
//!
//! CDXC:SessionChat 2026-12-06 DECISION:
//! User, after a Live page written with `<main>` instead of `<gx-page>` stretched edge-to-edge across the window ("super bad"), picked (Q633): Ghostex fixes pages that skip `<gx-page>` / `<gx-questions>` itself instead of relying on agents. Any Live page (not a Ghostex App, `data-gx-app`) with no `<gx-page>` and no `<gx-questions>` (ignoring the kit's own `gx-questions[data-gx-seen]` footer) gets the same 720px centred column, gutters, typography and header layout on `<body>`, leaving its own markup untouched; a top-level wrapper holding `<gx-wide>` (such as `<main>`) keeps `<gx-wide>` at up to 1120px while its other children stay in the 720px column. Because `builtin.rs` swaps the injected kit on every serve, pages already published and old phones (11.2.1+) get the fix too, and `ghostex visual check` notes in one line when Ghostex gave a page the column.
//!
//! A choice question
//! (`multiple` for several picks) letters its choices and ends with a custom-answer / note box
//! (typing without picking a choice answers `"Other"` with that text); a `type="text"` question is
//! a text box. A question left blank when the answers are
//! sent goes as `"skipped"` (see the
//! SessionChat 2026-12-24 DECISION on `SKIPPED` in packages/gx-visual/src/questions.rs). The kit adds the send button, posts the answers with `ghostex.submit`
//! keyed by each question's `name` (its title when it has none), with a non-empty note as
//! `"<key> (note)"`, and shows a sent page's answers locked when it is opened again. Until then it
//! keeps the reader's picks as the page's draft on the host (theme.rs `PAGE_API`), so closing and
//! reopening the page brings them back.
//!
//! CDXC:SessionChat 2026-10-11 DECISION:
//! User: "please same style for the html modal also and the inline questions": each question is a "Clear ask, clear answer" card like the chat's (apps/desktop/src/app/native_chat/ask_card.rs): a tile beside the tag chip and title (see the later decision on the yellow "?"), picks that turn green with it, options that light up amber when picked (the mockup Pick button too), and a footer bar with the status and a filled send button showing its key. It keeps the chat card's send button and its bright labels and titles at medium weight, and a picked option, the tile, the mockup ring and the Picked button take a light amber tint instead of a strong one or a solid fill ("please make the yellow more subtle"). Its colours are now frosted glass rather than the chat card's (CDXC:SessionChat 2026-11-02 DECISION in theme.rs). Only the tile stays beside the tag chip and title, since a page spreads its questions between mockups.
//! User, about the yellow "?" tile at the left of every question heading: "remove this yellow thing here please so i can tell what i answered and what i didn't answer". A question shows the green check as soon as it has an answer (a pick made, text typed, or a restored draft). After the page is sent, an answered question keeps the green check and one left blank keeps the plain tile. User (2026-10-19): "can we make this match the look of other icons we just worked on please?", so that tile is the chat's shared one (the SessionChat 2026-10-18 DECISION on `SINGLE_LINE_CARD` in apps/desktop/src/app/native_chat/cards.rs: 28px neutral tile, question-bubble glyph, a 12px green check badge), superseding the tinted green and muted squares. Then, of the empty slot an unanswered question kept: "fix this not showing an icon here, should show one with this color question mark #D2A024", so a question still waiting shows the chat's waiting tile (the checklist glyph with a #D2A024 "?" badge, Q305) until it has an answer, superseding the empty slot from "remove this yellow thing here please"; the green check still tells an answered question from a waiting one. User (2026-11-11): "let's change these to the same #F472B6 color that we use to represent questions everywhere", then "All four": that "?" badge is the questions pink #F472B6 in both themes (the ink stays #161616), superseding #D2A024, as in the chat (`ask_color` in apps/desktop/src/app/native_chat/ask_card.rs). Since 2026-12-15 (Q1627) there is no tile: a small green check before the title marks an answered question (the DECISION on KIT_SCRIPT `question`).
//! User picked from the looks page: a question's tag is a filled chip ("make it show like eyebrow"), and a choice keeps its radio or checkbox with the letter as a muted keycap on the right; the in-chat form (apps/desktop/src/app/native_chat/question_form.rs, the phone's QuestionForm.tsx) matches. User (2026-10-19): "please move the Q294 to be right aligned same row as the question", so the chip sits at the right end of the title's first line and a long title wraps beside it, superseding the chip above the title.
//! User: Ctrl+Enter (Cmd+Enter on macOS) presses the page's send button from anywhere on it, a note box included; the in-chat form does the same.
//! User: a reader picks an option right at its mockup (a Pick button by the mockup's title that picks that choice in its question, shown picked on both and cleared from either), and (first version) wrote a note under each mockup, keyed to that question and choice.
//! User 2026-10-30: no note box under each option in pages, for every page and for customers. The kit no longer makes the box (its collect, restore, lock and CSS are gone); the Pick button, each question's own "Note (optional)" box and the form's closing notes box stay. Answers to pages sent earlier with a `"<question> · <choice> (note)"` key still show in the answers card (packages/gx-chat-core/src/transcript/page_answers.rs reads them), but the kit sends no new ones. Superseded for rows on 2026-11-20 (Q4235): every row of a list has a Note again (`bindRows`, KIT_SCRIPT); pictures still have none.
//! User: "question cards in the html having different width is an absolute NO GO … all take up the width as they should": every question card fills the column, even when a page's own CSS centres it with auto margins (which shrink a grid item to its content).
//! User: the picked mockup's outline must never be cut off and needs more padding so it is not tight on the design: a tagged option gets 15px of room and a 2px ring inside its own box (1px border plus a 1px inset line since 2026-12-15) (content-box, so a fixed-width mockup keeps its width), because an outline drawn outside the box is clipped by a scrolling wrapper such as an `overflow-x:auto` frame.
//! User: every question page offers "Other / none of these" with a note box, consistently, instead of each agent hand-rolling it, and the reader may leave a question unanswered. An agent marks the one it recommends with a Recommended mark, and since 2026-11-28 that choice opens picked (below). Mockups can use the full width of the page between or above the questions, and the Answered note is as wide as the question cards.
//!
//! CDXC:SessionChat 2026-12-08 DECISION:
//! User, of a page with four options squeezed into one row: "next live page don't squeeze 4 like this in 1 row! not good ... use 2 options in 1 row max". A `.gx-options` row holds at most two cards side by side (each column is at least half the row), so three or four options wrap onto a second row; narrow windows still stack them one per row.
//!
//! CDXC:SessionChat 2026-11-26 DECISION:
//! The coordinator's setup interview: the user asked for questions "prefilled with a recommendation so it can be sent as is", then picked "Prefilled" over "blank means Recommended" and "Three menus per kind of work: agent, model, effort" over a list of ready combos. So a `<gx-choice picked>` (a `<gx-pick picked>`, or `data-picked` on a `data-pick` row) opens already picked when the page has no saved draft; the reader can clear it like any pick, and sending without a click sends it. A `<gx-question type="menus">` holds named `<select>` menus (usually in a `.gx-menus` row of `<label>`s): each opens on its `selected` option, its answer is `{ "<menu name>": "<value>" }`, and an `<option data-when="agent=claude,codex">` shows only while that menu of the same question has one of those values (`agent=Cursor; model=Opus 5.5` needs both; a menu whose pick got hidden moves to a visible option with the same value, else its visible `data-default` option, else its first). The user then asked for the picker as "proper controls in Ghostex's style ... not plain selects", so `<select data-look="tiles">` draws its options as logo tiles in a wrapping grid (`data-logo` names the logo's class, `data-note` adds a small line) and `data-look="seg"` as wrapping segmented buttons, the pick marked in pick ink; the hidden select stays what the answer reads. Supersedes "No choice is ever preselected" of 2026-10-30 for these marks only: an unmarked page still opens blank.
//!
//! CDXC:SessionChat 2026-11-28 DECISION:
//! User: pages "with all recommended options pre-selected so I can go through it". A question with no `picked` choice opens with its `recommended` choice picked (every recommended one for `multiple`, the first for pick one), the same for a row (`recommended` / `data-recommended`) and a card with a `.gx-ribbon`, which become recommended choices; a question with `picked` choices opens on those instead, and `preselect="false"` on a `<gx-question>` keeps it blank. A saved draft still wins, so a recommendation the reader cleared stays cleared. The chat's ```questions form does the same (`FormQuestion::preselected`, packages/gx-visual/src/questions.rs). Supersedes "an unmarked page still opens blank" for recommended choices.
//!
//! CDXC:SessionChat 2026-11-02 DECISION:
//! User: "make the 'recommended' tag more subtle, not like a pill, and not all caps." The recommended choice in a question and the recommended variant's `.gx-ribbon` both show the same quiet mark: a small muted "Recommended" in sentence case after a faint star in the pick colour (`--gx-pick`, neutral ink since 2026-11-04, theme.rs), with no pill, fill or border. The chat's own question card (apps/desktop/src/app/native_chat/ask_card.rs `recommended_mark`, the phone's askCard.tsx `RecommendedMark`) shows the same mark. The ribbon is the first line inside its card since 2026-12-15 (the DECISION on KIT_STYLE), no longer centred above it.
//!
//! CDXC:SessionChat 2026-10-24 DECISION:
//! User, after an agent's page showed its variants A, B, C but listed the question's choices C, B, A (recommended first): "some agent gave me the options flipped in the selection area below!! ... the order of the options above, has to match their order below!" The kit enforces it instead of trusting every agent: before lettering, a question's choices are sorted into the order their `data-question` / `data-choice` mockups appear in the document (matched by the choice's value or label; a bare letter cannot rank because letters come from the order). Choices no mockup names keep their relative order after the matched ones, "Other / none of these" stays last, and a question with no mockups is left as written. server/src/ghostex_cli/visual_guide.md teaches the same rule.
//!
//! CDXC:SessionChat 2026-10-11 SEE-ALSO:
//! The answers card folds the `"<key> (note)"` entries (and the `"<key> · <choice> (note)"` ones older pages sent) into their question's row (packages/gx-chat-core/src/transcript/page_answers.rs); server/src/ghostex_cli/visual_guide.md teaches agents this markup. Change them together.

/// The chat composer's reference pill artwork (packages/gx-chat-core/visual/reference-visual.json),
/// which the desktop, web and phone composers draw their pills from.
const REFERENCE_VISUAL_JSON: &str =
    include_str!("../../../packages/gx-chat-core/visual/reference-visual.json");

/// The composer's Boost pill look for the kit's boxes: its colour as `--gx-ref-boost` and its icon
/// in `#gx-ref-visual`, which `KIT_SCRIPT` reads (`REF_VISUAL`). Written into every page's built-in
/// block just before the kit (builtin.rs `push_block`).
///
/// CDXC:Boosts 2026-12-09 DECISION:
/// User, of a Live page's "Reply about this page" box that showed `[Live page](boost:live-page)` as text: "why we don't show the tag for the boost here and instead show raw text? pls fix". The kit's note and reply boxes draw a Boost as the chat composer's Boost pill, inline, with the composer's own icon and colour taken from `reference-visual.json` rather than a copy; like an image pill it is one unit the caret steps over and Backspace takes out whole, and the text the agent gets keeps `[label](boost:id)`. The page is the same on the desktop, the web build and the phone, so this one gxserver change covers all three.
///
/// CDXC:Boosts 2026-12-10 DECISION:
/// User, of a Live page note box that showed `[Coordinators V2 Architecture Prototype](S1u:P2alb:G9j3q)` as text: "please make this show as a tag not as just plain text (in live page). also same for skills and slash commands please which i can mention there in the text areas of live page". The same boxes draw an agent mention (`[title](<Global Ref>)`) and a skill or slash command (`[/name](…/SKILL.md)`, `[/name](…/commands/name.md)`), which the box's `+`, `/` and `$` menus insert, as the composer's session and skill pills, with the composer's skill icon and the composer's colours (lightened by `darkWhiteMix` on a dark page, as the composer does); the text the agent gets is unchanged.
pub(super) static KIT_REFERENCE_VISUAL: std::sync::LazyLock<String> = std::sync::LazyLock::new(
    || {
        let visual: serde_json::Value =
            serde_json::from_str(REFERENCE_VISUAL_JSON).expect("shared reference artwork");
        let icon_of = |name: &str| {
            let icon = visual["icons"][name].as_str().unwrap_or_default();
            icon[icon.find("<svg").unwrap_or(icon.len())..]
                .replace("stroke='black'", "stroke='currentColor' aria-hidden='true'")
        };
        let color = visual["colors"]["boost"].as_str().unwrap_or("currentColor");
        let mix = visual["darkWhiteMix"].as_f64().unwrap_or(0.0);
        let mut vars = format!("--gx-ref-boost:{color}");
        for kind in ["session", "skill"] {
            let light = visual["colors"][kind].as_str().unwrap_or("currentColor");
            let dark = lighten_hex(light, mix).unwrap_or_else(|| light.to_string());
            vars.push_str(&format!(
                ";--gx-ref-{kind}:{light};--gx-ref-{kind}-dark:{dark}"
            ));
        }
        let data =
            serde_json::json!({ "boostIcon": icon_of("boost"), "skillIcon": icon_of("skill") })
                .to_string()
                .replace("</", "<\\/");
        format!(
            "<style id=\"gx-ref-style\">:root{{{vars}}}</style><script type=\"application/json\" id=\"gx-ref-visual\">{data}</script>"
        )
    },
);

/// `#rrggbb` mixed toward white by `amount` (0 to 1), as the composer lightens a pill on a dark theme.
fn lighten_hex(hex: &str, amount: f64) -> Option<String> {
    let digits = hex.strip_prefix('#').filter(|digits| digits.len() == 6)?;
    let channel = |at: usize| u8::from_str_radix(&digits[at..at + 2], 16).ok();
    let mixed = |value: u8| (f64::from(value) + (255.0 - f64::from(value)) * amount).round() as u8;
    Some(format!(
        "#{:02x}{:02x}{:02x}",
        mixed(channel(0)?),
        mixed(channel(2)?),
        mixed(channel(4)?)
    ))
}

/// The kit's look. It comes before the page's own styles, and its heading and paragraph defaults
/// have no specificity (`:where`), so a page's own CSS always wins.
///
/// CDXC:SessionChat 2026-10-29 DECISION:
/// User, after typing a long note under a picked variant made its box (and the variant's whole section) grow sideways to the width of the wide band: "i dont like how writing a lot here makes this text area expand in width even tho there's spaces for it to be able to wrap the text. please let's not do this, we should just wrap when text in a line gets long (this is in inline htmls)". Every kit text box keeps the width it has when empty, wraps, and grows only in height. The boxes are `width:0;min-width:100%` instead of `width:100%`: a percentage width inside a content-sized parent (the variant section under `<gx-wide>` is `fit-content`) counts as the text's own width when the parent is measured, so `field-sizing:content` made the parent as wide as the text, while a zero width with a percentage minimum adds nothing to that measure and then fills the parent.
///
/// CDXC:SessionChat 2026-11-02 SEE-ALSO:
/// The question card's text tokens (`--gx-fg`, `--gx-control`) are still the chat card's (apps/desktop/src/app/native_chat/appearance.rs `foreground`, `card_muted`, `control_primary`; the phone's copy is apps/mobile/app/src/chat/native/transcript/theme.ts), so change those together. Its surfaces (`--gx-card`, `--gx-footer`, `--gx-option`, `--gx-card-border`, `--gx-option-border`) are the page's frosted glass instead (theme.rs, CDXC:SessionChat 2026-11-02 DECISION) and no longer follow the chat card.
///
/// CDXC:SessionChat 2026-11-04 DECISION:
/// User, of the solid black "Send answers ⌘ Enter" tooltip over a question page's send bar: "please make tooltips inside the inline htmls glassy and not black bg like this". The kit's one tooltip bubble (`#gx-tip`, every `data-gx-tip` on a page and in the floating window's picture viewer) is the page's neutral glass, the material the app's own tooltips take under window glass: a translucent fill (`--gx-tip-bg`, 66% of #171717 in dark, 78% white in light, a little denser than the cards so it stays readable over a busy wallpaper), a 20px blur like the app's tooltip Menu blur, the cards' neutral edge, a 10px radius like the choices, a soft shadow (`--gx-tip-shadow`), and key caps drawn as ink washes on that glass. Supersedes the opaque #0a0a0a / #fcfcfc bubble.
///
/// CDXC:Tooltips 2026-12-06 DECISION:
/// User, of the Send button's "Send answers [Ctrl][Enter] Pick [Ctrl][Alt][Shift][Enter]" bubble, where "Send answers" wrapped onto two lines: "bro this is very bad tooltip. put those on 2 lines please". A tooltip that names more than one action with keys shows one row per action, its label on the left without wrapping and its key caps on the right (`.gx-tip-row`, built in `showTip`), the same mini menu as the app's own tooltips (`Tooltip::row` in gpui-component's tooltip.rs). Supersedes the muted second label and caps that followed the first on one line. Since 2026-12-18 the Send button shows no Pick row (Q1885, "the hotkeys shown there should be for the one related to sending to agent"; CDXC:LivePages in kit/setup.js `stepKeys`); the rows stay for other tooltips.
/// CDXC:SessionChat 2026-12-15 DECISION:
/// User approved the calmer look on "Live pages: the final result" (Q1610 "Approve the look"): the eyebrow is a plain small muted line instead of an uppercase pill, the title is 28px, the lede 16px and facts are outlined chips; Recommended is the first line inside its card (its neighbours keep that line empty so titles line up) instead of floating above it; a picked card has one thin ink outline inside its box (no outer halo) and a filled Picked button; an option's trade-offs are `+`/`−` lines (`.gx-pc`) and its `.gx-stats` one quiet line under a hairline. The backdrop, glass, theme switch and every page's markup stay as they were, and pages already published take the look when they open (builtin.rs swaps the block). Supersedes the outer ring and the floating ribbon of the 2026-10-11 and 2026-11-02 decisions above.
///
/// CDXC:LivePages 2026-12-28 DECISION:
/// User, of the question cards: "The layout of them is good, but I think the design of these needs a little bit of a change". From pages of working cards they first took a frosted card with a bright rim, a title in a band and a raised piece that slides, and of the built one said "yo kind of regret the colors a bit now like can we make it less 3d maybe? and the bg more like the old one, and the actual top shouldn't have the rail, should be more like the old one". Of three flat cards (Q3368) they picked "A box for every answer": the glass, title and boxes the card always had, with three new things. One flat piece with a thin line slides to the picked answer; round marks fill with a check; and a star in the text's colour marks what is recommended, at the end of an answer and beside the Pick button of a drawn option. Once sent, the picks keep that neutral piece and the other answers fade. The question cards in the chat and the cards from the Inbox take the same look. Supersedes, for these cards, the green picks of a sent page and the word Recommended.
/// SEE-ALSO: apps/desktop/src/app/native_chat/ask_card.rs and floating_card.rs; apps/mobile/app/src/chat/native/cards/askCard.tsx.
pub(super) const KIT_STYLE: &str = concat!(
    r#"<style id="ghostex-kit">
gx-page,gx-questions{display:grid;grid-template-columns:minmax(var(--gx-gutter),1fr) minmax(0,var(--gx-text-width)) minmax(var(--gx-gutter),1fr);row-gap:20px;align-content:start;padding:56px 0 88px;font-size:15px;line-height:1.65;color:var(--gx-text);overflow-wrap:break-word}
gx-page{display:grid}
gx-page>*,gx-questions>*{grid-column:2;min-width:0}
/* The seen-only footer (SEEN_FOOTER) inside a page's own layout takes the page's width, not gutters of its own. */
gx-page gx-questions[data-gx-seen]{grid-template-columns:0 minmax(0,1fr) 0;padding:36px 0 0}
gx-page>gx-wide,gx-questions>gx-wide{grid-column:1/-1;justify-self:center;box-sizing:border-box;width:min(100% - 2*var(--gx-gutter),var(--gx-wide-width));display:flex;flex-direction:column;align-items:center;gap:20px}
gx-page>gx-wide[size=full],gx-questions>gx-wide[size=full]{width:100%}
/* Live pages without gx-page or gx-questions get the same 720px column on body automatically (Q633). */
html:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen]))){display:grid;grid-template-columns:minmax(var(--gx-gutter),1fr) minmax(0,var(--gx-text-width)) minmax(var(--gx-gutter),1fr);row-gap:20px;align-content:start;margin:0;max-width:none;padding:56px 0 88px;font-size:15px;line-height:1.65;color:var(--gx-text);overflow-wrap:break-word}
html:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen])))>*{grid-column:2;min-width:0}
:where(html:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen])))>*){max-width:100%;box-sizing:border-box}
html:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen]))) gx-questions[data-gx-seen]{grid-template-columns:0 minmax(0,1fr) 0;padding:36px 0 0}
html:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen])))>.gx-outside-bar,html:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen])))>#gx-layout-notice{grid-column:1/-1}
html:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen])))>gx-wide{grid-column:1/-1;justify-self:center;box-sizing:border-box;width:min(100% - 2*var(--gx-gutter),var(--gx-wide-width));display:flex;flex-direction:column;align-items:center;gap:20px}
html:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen])))>gx-wide[size=full]{width:100%}
html:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen])))>:has(>gx-wide){grid-column:1/-1;display:grid;grid-template-columns:minmax(var(--gx-gutter),1fr) minmax(0,var(--gx-text-width)) minmax(var(--gx-gutter),1fr);row-gap:20px;align-content:start;width:100%;max-width:none;margin-left:0;margin-right:0;padding-left:0;padding-right:0}
html:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen])))>:has(>gx-wide)>*{grid-column:2;min-width:0}
html:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen])))>:has(>gx-wide)>gx-wide{grid-column:1/-1;justify-self:center;box-sizing:border-box;width:min(100% - 2*var(--gx-gutter),var(--gx-wide-width));display:flex;flex-direction:column;align-items:center;gap:20px}
html:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen])))>:has(>gx-wide)>gx-wide[size=full]{width:100%}
:where(html:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen])))>main){display:grid;grid-template-columns:minmax(0,1fr);row-gap:20px;align-content:start}
:where(html:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen])))>main>*){min-width:0}
gx-wide>*{width:fit-content;max-width:100%;min-width:min(100%,var(--gx-text-width));box-sizing:border-box}
/* A switch or button straight in the band keeps its own width and starts where the page's text does. */
gx-wide>:is(.gx-seg,.gx-button){min-width:0;align-self:flex-start;margin-left:max(0px,(100% - var(--gx-text-width))/2)}
gx-wide>p,gx-wide>*>p,gx-wide figcaption{max-width:var(--gx-text-width)}
gx-wide,gx-choice{display:block;min-width:0}
gx-page>gx-wide,gx-questions>gx-wide,html:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen])))>gx-wide,html:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen])))>:has(>gx-wide)>gx-wide{display:flex}
:where(gx-page,gx-questions) :where(h1,h2,h3,h4,p,figure){margin:0}
:where(html:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen]))),html:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen])))>main,html:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen])))>:has(>gx-wide),html:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen])))>header,html:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen])))>main>header,html:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen])))>:has(>gx-wide)>header,html:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen])))>:not(.gx-card,.gx-callout,.gx-frame,.gx-figure,figure,nav,aside)>header:has(h1,.gx-theme-switch))>:where(h1,h2,h3,h4,p,figure){margin:0}
:where(html:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen])))) :where(.gx-card,.gx-callout,.gx-figure,gx-wide) :where(h1,h2,h3,h4,p,figure){margin:0}
:where(gx-page,gx-questions,html:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen])))) :where(h1,h2,h3,h4){color:var(--gx-fg)}
:where(gx-page,gx-questions,html:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen])))) :where(h1){font-size:28px;line-height:1.2;font-weight:650;letter-spacing:-.018em}
:where(gx-page,gx-questions,html:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen])))) :where(h2){margin-top:28px;font-size:20px;line-height:1.3;font-weight:620;letter-spacing:-.01em}
:where(gx-page,gx-questions,html:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen])))) :where(h3){margin-top:6px;font-size:17px;line-height:1.35;font-weight:600;letter-spacing:-.005em}
:where(gx-page,gx-questions,html:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen])))) :where(h4){font-size:15px;line-height:1.4;font-weight:600}
:where(gx-page,gx-questions,html:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen])))) :where(a){color:var(--gx-accent);text-underline-offset:2px}
:where(gx-page,gx-questions,html:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen])))) :where(code){font-size:.87em;padding:.1em .4em;border-radius:6px;background:var(--gx-surface);color:var(--gx-fg)}
:where(gx-page,gx-questions,html:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen])))) :where(pre){margin:0;padding:14px 16px;overflow-x:auto;border-radius:12px;background:var(--gx-code-bg);color:var(--gx-fg);font:13px/1.6 var(--font-mono)}
:where(gx-page,gx-questions,html:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen])))) :where(pre code){padding:0;background:none;font-size:inherit}
:where(gx-page,gx-questions,html:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen])))) :where(ul,ol){margin:0;padding-left:22px}
:where(gx-page,gx-questions,html:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen])))) :where(li+li){margin-top:4px}
:where(gx-page,gx-questions,html:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen])))) :where(table){border-collapse:collapse;width:100%;font-size:14px}
:where(gx-page,gx-questions,html:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen])))) :where(th){text-align:left;font-weight:600;font-size:12px;letter-spacing:.04em;text-transform:uppercase;color:var(--gx-muted);border-bottom:1px solid var(--gx-line-strong);padding:8px 10px}
:where(gx-page,gx-questions,html:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen])))) :where(td){border-bottom:1px solid var(--gx-line);padding:10px;vertical-align:top}
:where(gx-page>header,gx-questions>header,html:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen])))>header,html:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen])))>main>header,html:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen])))>:has(>gx-wide)>header,html:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen])))>:not(.gx-card,.gx-callout,.gx-frame,.gx-figure,figure,nav,aside)>header:has(h1,.gx-theme-switch)){display:grid;grid-template-columns:minmax(0,1fr) auto;column-gap:16px;row-gap:12px;align-items:start;margin-bottom:12px}
:where(gx-page>header>*,gx-questions>header>*,html:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen])))>header>*,html:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen])))>main>header>*,html:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen])))>:has(>gx-wide)>header>*,html:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen])))>:not(.gx-card,.gx-callout,.gx-frame,.gx-figure,figure,nav,aside)>header:has(h1,.gx-theme-switch)>*){grid-column:1}
.gx-eyebrow{display:inline-flex;align-items:center;gap:7px;width:max-content;max-width:100%;box-sizing:border-box;font:500 13px/1.4 var(--font-sans);color:var(--gx-muted)}
.gx-lede{font-size:16px;line-height:1.6;color:var(--gx-muted)}
.gx-muted{color:var(--gx-muted)}
.gx-callout{padding:14px 18px;border-radius:12px;background:color-mix(in srgb,var(--gx-tone,var(--gx-accent)) 10%,var(--gx-bg));color:var(--gx-text)}
.gx-callout[data-tone=warn]{--gx-tone:var(--gx-warn)}.gx-callout[data-tone=good]{--gx-tone:var(--gx-good)}.gx-callout[data-tone=bad]{--gx-tone:var(--gx-bad)}
.gx-callout :where(b,strong),.gx-card :where(b,strong){color:var(--gx-fg)}
.gx-card{padding:18px 20px;border-radius:16px;background:var(--gx-card);border:1px solid var(--gx-card-border);box-shadow:var(--gx-glass-shadow);-webkit-backdrop-filter:blur(22px) saturate(1.15);backdrop-filter:blur(22px) saturate(1.15)}
.gx-grid{display:grid;gap:14px;grid-template-columns:repeat(auto-fit,minmax(min(100%,var(--gx-grid-min,240px)),1fr))}
.gx-options{display:grid;gap:14px;align-items:stretch;grid-template-columns:repeat(auto-fit,minmax(max(min(100%,var(--gx-option-min,250px)),calc(50% - 7px)),1fr))}
gx-wide>.gx-options{width:100%}
.gx-options>*{min-width:0;margin:0}
.gx-options>[data-question][data-choice]:not([data-gx-solo]){display:flex;flex-direction:column;gap:10px}
.gx-ribbon,.gx-rec{display:inline-flex;flex:none;align-items:center;gap:4px;font:500 12px/18px var(--font-sans);letter-spacing:0;text-transform:none;color:var(--gx-muted);white-space:nowrap}
.gx-ribbon::before,.gx-rec::before{content:"\2605";font-size:10px;color:color-mix(in srgb,var(--gx-pick) 75%,transparent)}
/* A card with no Pick button (`attachPick`, KIT_SCRIPT, gives the others a star) says Recommended on its first line; its neighbours in the row keep the same line empty, so every title starts at the same height. */
.gx-ribbon{order:-1;align-self:flex-start;line-height:16px}
.gx-options:has(>*:not([data-gx-solo])>.gx-ribbon:not(.gx-starred))>[data-question][data-choice]:not([data-gx-solo]):not(:has(>.gx-ribbon:not(.gx-starred)))::before{content:"";display:block;height:16px;order:-1}
.gx-chips{display:flex;flex-wrap:wrap;gap:6px}
.gx-chip{display:inline-flex;flex:none;align-items:center;gap:6px;padding:2px 10px;border-radius:999px;border:1px solid var(--gx-line-strong);background:transparent;color:var(--gx-text);font-size:12px;line-height:1.5;white-space:nowrap}
.gx-chip b,.gx-stat b{color:var(--gx-fg);font-weight:650}
.gx-stats{display:grid;gap:6px;grid-template-columns:repeat(auto-fit,minmax(min(100%,var(--gx-stat-min,96px)),1fr))}
.gx-stat{min-width:0;padding:7px 10px 6px;border-radius:10px;border:1px solid var(--gx-line);background:var(--gx-surface)}
.gx-stat small{display:block;font-size:10px;font-weight:650;letter-spacing:.1em;text-transform:uppercase;color:var(--gx-muted)}
.gx-stat b{display:block;font-size:15px;line-height:1.35;text-wrap:balance;font-variant-numeric:tabular-nums}
/* In an option card the numbers it is judged by are one quiet line under a hairline, not boxed tiles. */
:is(.gx-options,[data-question][data-choice]:not([data-gx-solo])) .gx-stats{display:flex;flex-wrap:wrap;gap:2px 14px;margin-top:auto;padding-top:9px;border-top:1px solid var(--gx-line)}
:is(.gx-options,[data-question][data-choice]:not([data-gx-solo])) .gx-stat{display:inline-flex;align-items:baseline;gap:5px;padding:0;border:0;border-radius:0;background:none}
:is(.gx-options,[data-question][data-choice]:not([data-gx-solo])) .gx-stat small{display:inline;font-size:12.5px;font-weight:400;letter-spacing:0;text-transform:none}
:is(.gx-options,[data-question][data-choice]:not([data-gx-solo])) .gx-stat b{display:inline;font-size:12.5px;line-height:1.5;font-weight:600}
/* An option's trade-offs: one short line each, + for what it gains and − for what it costs. */
.gx-pc{list-style:none;margin:0;padding:0;display:grid;gap:3px;font-size:14px}
.gx-pc>li{display:flex;gap:8px;margin:0}
.gx-pc>li::before{flex:none;width:10px;color:var(--gx-muted)}
.gx-pc>.gx-pro::before{content:"+"}
.gx-pc>.gx-con::before{content:"\2212"}
/* A working example (`<gx-example>`, kit/example.js): the example on glass, with a bar of its named screens and Restart under it, when the page's script answers them. */
gx-example{display:flex;flex-direction:column;min-width:0;border:1px solid var(--gx-card-border);border-radius:16px;background:var(--gx-card);box-shadow:var(--gx-glass-shadow);-webkit-backdrop-filter:blur(22px) saturate(1.15);backdrop-filter:blur(22px) saturate(1.15)}
:where(gx-example>:not(.gx-example-bar)){padding:16px}
.gx-example-bar{display:flex;flex-wrap:wrap;align-items:center;gap:8px;margin-top:auto;padding:8px 10px 8px 14px;border-top:1px solid var(--gx-line);border-radius:0 0 15px 15px;background:color-mix(in srgb,var(--gx-fg) 3%,transparent)}
.gx-example-label{flex:none;font-size:12.5px;color:var(--gx-muted)}
.gx-example-bar>.gx-seg{flex-wrap:wrap;max-width:100%}
.gx-example-bar>.gx-example-restart{margin-left:auto;height:28px;background:transparent;border-color:transparent;color:var(--gx-muted)}
.gx-example-bar>.gx-example-restart:hover{color:var(--gx-fg);background:color-mix(in srgb,var(--gx-fg) 6%,transparent)}
.gx-figure{display:flex;flex-direction:column;gap:10px}
.gx-figure>img{display:block;box-sizing:border-box;max-width:100%;height:auto;border-radius:12px;border:1px solid var(--gx-line)}
.gx-figure figcaption{font-size:13px;line-height:1.5;color:var(--gx-muted)}
.gx-frame{max-width:100%;overflow-x:auto;padding-bottom:4px}
/* A mockup narrower than its frame sits in the middle; one that is wider starts at the left edge and scrolls. */
:where(.gx-frame:not([style*=grid],[style*=flex])>:only-child){margin-inline:auto}
.gx-seg{display:inline-flex;flex:none;gap:2px;padding:2px;border-radius:10px;background:var(--gx-surface);border:1px solid var(--gx-line)}
.gx-seg>button{font:500 12.5px/1 var(--font-sans);padding:7px 11px;border:0;border-radius:8px;background:transparent;color:var(--gx-muted);cursor:pointer}
.gx-seg>button:hover{color:var(--gx-fg)}
.gx-seg>button[aria-pressed=true],.gx-seg>button[aria-selected=true]{background:var(--gx-raised);color:var(--gx-fg);box-shadow:0 0 0 1px var(--gx-line-strong)}
.gx-button{display:inline-flex;align-items:center;gap:6px;height:32px;box-sizing:border-box;padding:0 13px;border-radius:9px;border:1px solid var(--gx-line-strong);background:var(--gx-raised);color:var(--gx-fg);font:500 13px/1 var(--font-sans);cursor:pointer}
.gx-button:hover{background:color-mix(in srgb,var(--gx-fg) 6%,var(--gx-raised))}
.gx-button.gx-primary{background:var(--gx-control);border-color:var(--gx-control);color:var(--gx-bg)}
.gx-theme-switch{grid-column:2!important;grid-row:1;justify-self:end;align-self:start}
gx-page>.gx-theme-switch,gx-questions>.gx-theme-switch{grid-column:2!important;grid-row:auto}
body>.gx-theme-switch{position:absolute;top:12px;right:12px}
html[data-gx-theme-menu] .gx-theme-switch{display:none!important}
html:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen])))>.gx-theme-switch{position:static;grid-column:2!important;grid-row:auto}
@media (max-width:560px){:where(gx-page>header,gx-questions>header,html:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen])))>header,html:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen])))>main>header,html:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen])))>:has(>gx-wide)>header,html:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen])))>:not(.gx-card,.gx-callout,.gx-frame,.gx-figure,figure,nav,aside)>header:has(h1,.gx-theme-switch)){grid-template-columns:minmax(0,1fr)}.gx-theme-switch{grid-column:1!important;grid-row:auto;justify-self:start}}
gx-tabs{display:flex;flex-direction:column;gap:14px;min-width:0}
gx-tabs>.gx-seg{align-self:flex-start}
@media screen{gx-tabs>[data-tab][hidden]{display:none!important}}
/* A question's links keep the text's colour with a faint dotted underline that firms up under the pointer, like the chat's (CDXC:SessionChat 2026-11-04, packages/gx-chat-core/src/questions/form_links.rs). */
.gx-q-title a,.gx-q-desc a{color:inherit;text-decoration:underline dotted;text-decoration-thickness:1px;text-decoration-color:color-mix(in srgb,currentColor 30%,transparent);text-underline-offset:3px;transition:text-decoration-color .18s ease-out}
.gx-q-title a:hover,.gx-q-desc a:hover{text-decoration-color:currentColor}
.gx-rec{margin-left:8px;vertical-align:top;margin-top:1px}
/* A menus question (`type="menus"`, see the SessionChat 2026-11-26 DECISION on KIT_SCRIPT `question`): its named menus side by side, wrapping on a phone. */
.gx-menus{display:flex;flex-wrap:wrap;gap:10px;margin:10px 0 0}
.gx-menus>label{display:flex;flex-direction:column;gap:4px;flex:1 1 150px;min-width:0;font-size:12px;font-weight:600;letter-spacing:.02em;color:var(--gx-muted)}
.gx-menu{display:flex;flex-direction:column;gap:6px;min-width:0;margin:12px 0 0}
.gx-menu-label{font-size:12px;font-weight:600;letter-spacing:.02em;color:var(--gx-muted)}
gx-question select[hidden]{display:none}
/* A menu drawn as buttons (`<select data-look="tiles|seg">`): logo tiles in a wrapping grid, or segmented buttons that wrap; the pick is marked in pick ink. A menu with one choice left reads as text. */
.gx-tiles{display:grid;grid-template-columns:repeat(auto-fill,minmax(min(100%,132px),1fr));gap:8px}
.gx-tiles>button{display:flex;align-items:center;gap:10px;min-width:0;padding:10px 12px;border-radius:12px;background:var(--gx-option);border:1px solid var(--gx-option-border);color:var(--gx-fg);font:550 13px/1.25 var(--font-sans);text-align:left;cursor:pointer;transition:border-color .15s,box-shadow .15s}
.gx-tiles>button>span{min-width:0;overflow-wrap:anywhere}
.gx-tiles>button small{display:block;margin-top:2px;font-size:11.5px;font-weight:400;color:var(--gx-muted)}
.gx-tiles>button:hover{border-color:var(--gx-line-strong)}
.gx-tiles>button[aria-pressed=true]{border-color:var(--gx-pick);box-shadow:inset 0 0 0 1px var(--gx-pick)}
.gx-seg.gx-seg-wrap{display:flex;flex-wrap:wrap;max-width:100%;box-sizing:border-box}
.gx-seg.gx-seg-wrap>button[aria-pressed=true]{background:var(--gx-option);color:var(--gx-fg);box-shadow:inset 0 0 0 1.5px var(--gx-pick)}
.gx-tiles>button[hidden],.gx-seg>button[hidden],.gx-tiles[hidden],.gx-seg[hidden],.gx-menu-only[hidden]{display:none}
.gx-tiles>button:disabled,.gx-seg>button:disabled{cursor:default}
.gx-menu-only{font-size:13px;color:var(--gx-muted)}
.gx-logo{flex:none;display:inline-block;width:20px;height:20px;background:var(--c,var(--gx-fg));-webkit-mask:center/contain no-repeat;mask:center/contain no-repeat}
gx-question select{display:block;width:100%;min-width:0;box-sizing:border-box;height:34px;font:inherit;font-size:13.5px;font-weight:500;letter-spacing:0;color:var(--gx-fg);background:var(--gx-option);border:1px solid var(--gx-option-border);border-radius:9px;padding:0 10px}
gx-question select:focus{outline:none;border-color:var(--gx-q-muted)}
gx-question select:disabled{opacity:1;cursor:default}
textarea.gx-src{display:none!important}
.gx-box{position:relative;overflow-wrap:anywhere;white-space:pre-wrap;cursor:text;-webkit-user-modify:read-write-plaintext-only}
.gx-box[contenteditable=false]{-webkit-user-modify:read-only;cursor:default}
.gx-box.gx-empty::before{content:attr(data-placeholder);position:absolute;left:11px;top:9px;right:11px;color:var(--gx-q-muted);pointer-events:none;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.gx-ref{display:inline;padding:0 0 0 1px;border-radius:4px;font-weight:500;color:#8cb59e;white-space:nowrap;cursor:pointer;-webkit-user-modify:read-only}
html[data-gx-theme=light] .gx-ref{color:#5f9878}
.gx-ref svg{display:inline-block;width:1em;height:1em;margin:0 3px 0 0;vertical-align:-.15em}
.gx-ref:hover,.gx-ref.gx-on{background:color-mix(in srgb,currentColor 14%,transparent)}
.gx-ref.gx-ref-boost,html[data-gx-theme=light] .gx-ref.gx-ref-boost{color:var(--gx-ref-boost);cursor:default}
.gx-ref.gx-ref-session{color:var(--gx-ref-session-dark);cursor:default}
html[data-gx-theme=light] .gx-ref.gx-ref-session{color:var(--gx-ref-session)}
.gx-ref.gx-ref-skill{color:var(--gx-ref-skill-dark);cursor:default}
html[data-gx-theme=light] .gx-ref.gx-ref-skill{color:var(--gx-ref-skill)}
#gx-peek{position:fixed;left:0;top:0;z-index:2147483646;margin:0;inset:auto;display:flex;flex-direction:column;gap:6px;box-sizing:border-box;width:max-content;max-width:min(340px,calc(100vw - 16px));padding:6px;border-radius:12px;border:1px solid var(--gx-tip-border);background:var(--gx-tip-bg);color:var(--gx-tip-fg);-webkit-backdrop-filter:blur(20px) saturate(1.15);backdrop-filter:blur(20px) saturate(1.15);box-shadow:var(--gx-tip-shadow);font:500 12.5px/1.4 Inter,var(--font-sans);opacity:0;visibility:hidden;transition:opacity .12s ease,visibility 0s linear .12s}
#gx-peek.gx-peek-on{opacity:1;visibility:visible;transition:opacity .12s ease}
#gx-peek img{display:block;max-width:100%;max-height:220px;min-width:48px;min-height:32px;border-radius:8px;object-fit:contain;cursor:zoom-in}
#gx-peek .gx-peek-wait{display:flex;align-items:center;justify-content:center;width:200px;height:120px;border-radius:8px;color:color-mix(in srgb,var(--gx-tip-fg) 60%,transparent);background:color-mix(in srgb,var(--gx-tip-fg) 6%,transparent)}
#gx-peek .gx-peek-row{display:flex;align-items:center;gap:8px;min-width:0;padding:0 2px 0 4px}
#gx-peek .gx-peek-label{flex:none}
#gx-peek .gx-peek-path{flex:1;min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;direction:rtl;text-align:left;color:color-mix(in srgb,var(--gx-tip-fg) 58%,transparent);font-weight:400}
#gx-peek .gx-pill-x{flex:none;width:auto;height:22px;padding:0 7px;gap:3px;border-radius:6px;color:color-mix(in srgb,var(--gx-tip-fg) 78%,transparent);font:500 12px/1 Inter,var(--font-sans)}
#gx-peek .gx-pill-x:hover{background:color-mix(in srgb,var(--gx-tip-fg) 12%,transparent);color:var(--gx-tip-fg)}
.gx-thumb.gx-on{border-color:var(--gx-fg);box-shadow:0 0 0 1px var(--gx-fg)}
.gx-pills{display:flex;flex-wrap:wrap;gap:4px 10px;margin:6px 0 0}
.gx-pills[hidden]{display:none}
.gx-pill-x{display:inline-flex;align-items:center;justify-content:center;width:16px;height:16px;padding:0;border:0;border-radius:4px;background:none;color:var(--gx-muted);font:inherit;line-height:1;cursor:pointer}
.gx-pill-x:hover{background:color-mix(in srgb,var(--gx-fg) 10%,transparent);color:var(--gx-fg)}
.gx-paste{margin:4px 0 0;font-size:12.5px;color:var(--gx-muted)}
.gx-paste[hidden]{display:none}
.gx-paste.gx-error{color:var(--destructive)}
.gx-thumbs{gap:8px;margin-top:8px}
.gx-thumb{position:relative;display:block;flex:none;width:64px;height:64px;box-sizing:border-box;border-radius:9px;overflow:hidden;border:1px solid var(--gx-card-border);background:var(--gx-option)}
.gx-thumb>img{display:block;width:100%;height:100%;object-fit:cover}
.gx-thumb>.gx-pill-x{position:absolute;top:3px;right:3px;width:18px;height:18px;border-radius:50%;background:rgba(0,0,0,.62);color:#fff;font-size:13px}
.gx-thumb>.gx-pill-x:hover{background:rgba(0,0,0,.82);color:#fff}
.gx-send-count{flex:none;font-size:12.5px;color:var(--gx-muted);white-space:nowrap}
.gx-send-count:empty{display:none}
.gx-send-count.gx-all{color:var(--success)}
/* A title too long for its narrow card beside the Picked button (wider than Pick, and shown from the start since recommended choices open picked, 2026-11-28) breaks inside a word rather than pushing the button past the card's edge; a title that fits lays out as before. */
.gx-has-pick{display:flex;align-items:center;gap:8px;overflow-wrap:anywhere}
.gx-pick{display:inline-flex;flex:none;align-items:center;gap:4px;margin-left:auto;padding:2px 10px;vertical-align:middle;border:1px solid var(--gx-line-strong);border-radius:999px;background:transparent;color:var(--gx-text);font:500 12px/1.5 var(--font-sans);cursor:pointer}
.gx-pick:hover:not(:disabled):not([aria-pressed=true]){background:var(--gx-surface);color:var(--gx-fg)}
.gx-pick:focus-visible{outline:none;box-shadow:0 0 0 3px color-mix(in srgb,var(--ring) 35%,transparent)}
.gx-pick:disabled{cursor:default}
.gx-pick:disabled:not([aria-pressed=true]){opacity:.5}
.gx-has-pick.gx-eyebrow-pick{display:flex;width:auto;overflow-wrap:normal}
.gx-option-head{display:flex;align-items:center;justify-content:space-between;gap:10px;margin-bottom:8px;font-weight:600}
/* A question page's one bar sits in a row at the top, or flat on a phone's bottom edge (`data-gx-bar`, CDXC:SessionChat 2026-12-23 DECISION in kit/send_bar.js; its rules are BAR_STYLE below). What is here is the seen footer's bar, which stays in place at the page's end. */
.gx-send{display:flex;align-items:center;gap:8px 10px;flex-wrap:wrap;margin-top:4px;padding:10px 14px;border:1px solid var(--gx-card-border);border-radius:16px;background:var(--gx-footer);box-shadow:var(--gx-glass-shadow);-webkit-backdrop-filter:blur(22px) saturate(1.15);backdrop-filter:blur(22px) saturate(1.15)}
.gx-send-button{display:inline-flex;align-items:center;gap:6px;margin-left:auto;max-width:100%;height:28px;box-sizing:border-box;padding:0 11px;font:inherit;font-size:13px;font-weight:500;border-radius:8px;border:1px solid var(--gx-control);background:var(--gx-control);color:var(--gx-bg);cursor:pointer}
.gx-send-button>svg{width:14px;height:14px;flex:none}
.gx-send-button:hover:not(:disabled){opacity:.9}
.gx-send-button:disabled{opacity:.5;cursor:default}
.gx-ask-changes{display:inline-flex;align-items:center;gap:6px;margin-left:auto;max-width:100%;height:28px;box-sizing:border-box;padding:0 11px;font:inherit;font-size:13px;font-weight:500;border-radius:8px;border:1px solid transparent;background:color-mix(in srgb,var(--gx-fg) 9%,transparent);color:var(--gx-text);cursor:pointer;white-space:nowrap;flex:none}
.gx-ask-changes:hover:not(:disabled){background:color-mix(in srgb,var(--gx-fg) 14%,transparent)}
.gx-ask-changes:disabled{opacity:.5;cursor:default}
.gx-box[aria-readonly=true].gx-empty{opacity:.5;cursor:default}
.gx-send-button,.gx-ask-changes{position:relative}
/* The page's own box, where no app draws its chat box under the page: the button in the corner is away while it is open (`data-gx-asking`, kit/setup.js) and fades both ways. */
.gx-change-drawer{position:fixed;z-index:42;left:max(16px,var(--gx-view-left,0px));right:max(16px,var(--gx-view-right,0px));bottom:calc(var(--gx-bar-bottom,0px) + var(--gx-keyboard,0px) + max(20px,env(safe-area-inset-bottom,0px)));max-width:var(--gx-text-width);max-height:calc(100vh - 62px - var(--gx-bar-bottom,0px) - var(--gx-keyboard,0px));margin:0 auto;box-sizing:border-box;display:flex;flex-direction:column;gap:6px;padding:8px;border:1px solid var(--gx-line-strong);border-radius:18px;background:color-mix(in srgb,var(--gx-fg) 5%,var(--gx-bg));box-shadow:0 10px 32px rgba(5,5,5,.32);color:var(--gx-fg);font:13px/1.45 var(--font-sans);transition:opacity .18s ease,transform .18s ease}
html[data-gx-theme=light] .gx-change-drawer{background:#fff;box-shadow:0 10px 32px rgba(5,5,5,.16)}
.gx-change-drawer:focus-within{border-color:color-mix(in srgb,var(--gx-fg) 30%,transparent)}
/* It shows at once and only hides late: an invisible box cannot take the keyboard. */
.gx-change-drawer[hidden]{opacity:0;visibility:hidden;transform:translateY(10px);transition:opacity .18s ease,transform .18s ease,visibility 0s .18s}
/* Write notes drawer: desktop wears the reply box look; phone wears a compact 3-line floating text box above the Send bar (CDXC:LivePages 2026-12-30). */
.gx-notes-drawer{position:fixed;z-index:42;left:max(16px,var(--gx-view-left,0px));right:max(16px,var(--gx-view-right,0px));bottom:max(20px,env(safe-area-inset-bottom,0px));max-width:var(--gx-text-width);max-height:calc(100vh - 70px);margin:0 auto;box-sizing:border-box;display:flex;flex-direction:column;gap:6px;padding:8px;border:1px solid var(--gx-line-strong);border-radius:18px;background:color-mix(in srgb,var(--gx-fg) 5%,var(--gx-bg));box-shadow:0 10px 32px rgba(5,5,5,.32);color:var(--gx-fg);font:13px/1.45 var(--font-sans);transition:opacity .18s ease,transform .18s ease}
/* Without room beside the button in the corner it stands above it. */
@media (max-width:1000px){html[data-gx-float] .gx-notes-drawer{bottom:calc(var(--gx-float-low) + var(--gx-float-tall,34px) + 10px);max-height:calc(100vh - 124px)}}
html[data-gx-theme=light] .gx-notes-drawer{background:#fff;box-shadow:0 10px 32px rgba(5,5,5,.16)}
.gx-notes-drawer:focus-within{border-color:color-mix(in srgb,var(--gx-fg) 30%,transparent)}
.gx-notes-drawer[hidden]{opacity:0;visibility:hidden;transform:translateY(10px);transition:opacity .18s ease,transform .18s ease,visibility 0s .18s}
.gx-notes-drawer .gx-notes-input.gx-box{width:100%;min-height:56px;max-height:38vh;margin:0;padding:6px 8px;border:0;border-radius:0;background:none;box-shadow:none;color:var(--gx-fg);font:14px/1.5 var(--font-sans);overflow-y:auto;resize:none;outline:none}
.gx-notes-drawer .gx-notes-input.gx-box.gx-empty::before{top:6px;left:8px;right:8px}
.gx-notes-x{display:none}
.gx-notes-foot{display:flex;align-items:center;gap:6px}
.gx-notes-hint{flex:1;min-width:0;font-size:12px;color:var(--gx-muted);overflow-wrap:anywhere;padding:0 4px}
.gx-notes-hint.gx-error{color:var(--destructive)}
.gx-notes-close,.gx-notes-attach,.gx-notes-mic,.gx-notes-done{display:inline-flex;align-items:center;justify-content:center;width:30px;height:30px;box-sizing:border-box;padding:0;border:0;border-radius:15px;cursor:pointer;flex:none}
.gx-notes-close,.gx-notes-attach,.gx-notes-mic{background:color-mix(in srgb,var(--gx-fg) 8%,transparent);color:var(--gx-muted)}
.gx-notes-close:hover:not(:disabled),.gx-notes-attach:hover:not(:disabled),.gx-notes-mic:hover:not(:disabled){background:color-mix(in srgb,var(--gx-fg) 14%,transparent);color:var(--gx-fg)}
.gx-notes-mic.gx-mic-on,.gx-notes-mic.gx-mic-on:hover:not(:disabled){color:var(--destructive);background:color-mix(in srgb,var(--destructive) 14%,transparent)}
.gx-notes-mic.gx-mic-busy svg{animation:gx-mic-spin 1s linear infinite}
.gx-notes-done{background:var(--gx-control);color:var(--gx-bg)}
.gx-notes-done:hover:not(:disabled){opacity:.9}
.gx-notes-foot button svg{width:15px;height:15px;pointer-events:none}
.gx-notes-foot button:focus-visible,.gx-notes-x:focus-visible{outline:2px solid var(--gx-muted);outline-offset:1px}
.gx-notes-foot button[hidden]{display:none}
html[data-gx-bar=bottom] .gx-notes-drawer{left:calc(var(--gx-view-left,0px) + 12px);right:calc(var(--gx-view-right,0px) + 12px);bottom:calc(var(--gx-bar-bottom,57px) + var(--gx-keyboard,0px) + 8px);padding:6px;border-radius:14px;gap:0}
html[data-gx-bar=bottom] .gx-notes-drawer .gx-notes-input.gx-box{min-height:76px;max-height:76px;padding:6px 34px 6px 8px;font:15px/21px var(--font-sans);overflow-y:auto}
html[data-gx-bar=bottom] .gx-notes-drawer .gx-notes-input.gx-box.gx-empty::before{top:6px;left:8px;right:34px}
html[data-gx-bar=bottom] .gx-notes-x{display:inline-flex;align-items:center;justify-content:center;position:absolute;top:6px;right:6px;width:28px;height:28px;padding:0;border:0;border-radius:14px;background:color-mix(in srgb,var(--gx-fg) 9%,transparent);color:var(--gx-muted);cursor:pointer;z-index:1}
html[data-gx-bar=bottom] .gx-notes-x:hover{background:color-mix(in srgb,var(--gx-fg) 15%,transparent);color:var(--gx-fg)}
html[data-gx-bar=bottom] .gx-notes-x svg{width:14px;height:14px;pointer-events:none}
html[data-gx-bar=bottom] .gx-notes-foot{display:none}
html[data-gx-bar=bottom][data-gx-tight] .gx-notes-drawer{bottom:calc(var(--gx-bar-bottom,46px) + var(--gx-keyboard,0px) + 4px);padding:4px}
html[data-gx-bar=bottom][data-gx-tight] .gx-notes-drawer .gx-notes-input.gx-box{min-height:44px;max-height:calc(100vh - var(--gx-bar-bottom,46px) - var(--gx-keyboard,0px) - 20px)}
.gx-change-input{width:100%;min-height:52px;box-sizing:border-box;resize:none;field-sizing:content;max-height:40vh;padding:6px 8px;border:0;background:none;color:var(--gx-fg);font:14px/1.5 var(--font-sans);outline:none}
.gx-change-foot{display:flex;align-items:center;gap:8px}
.gx-change-hint{flex:1;min-width:0;color:var(--gx-muted);overflow-wrap:anywhere}
.gx-change-hint.gx-error{color:var(--destructive)}
.gx-change-cancel,.gx-change-send{display:inline-flex;align-items:center;justify-content:center;width:30px;height:30px;box-sizing:border-box;padding:0;border:0;border-radius:15px;cursor:pointer;flex:none}
.gx-change-cancel{background:none;color:var(--gx-muted)}
.gx-change-cancel:hover:not(:disabled){background:color-mix(in srgb,var(--gx-fg) 10%,transparent);color:var(--gx-fg)}
.gx-change-send{background:var(--gx-control);color:var(--gx-bg)}
.gx-change-send:hover:not(:disabled){opacity:.9}
.gx-change-send:disabled,.gx-change-cancel:disabled{opacity:.5;cursor:default}
.gx-change-cancel:focus-visible,.gx-change-send:focus-visible{outline:2px solid var(--gx-muted);outline-offset:1px}
/* On a phone it stands in for the whole bar. */
html[data-gx-bar=bottom] .gx-change-drawer{bottom:calc(var(--gx-keyboard,0px) + max(8px,env(safe-area-inset-bottom,0px)))}
html[data-gx-bar=bottom] body>.gx-send{transition:opacity .18s ease}
html[data-gx-bar=bottom][data-gx-asking] body>.gx-send{opacity:0;visibility:hidden;transition:opacity .18s ease,visibility 0s .18s}
html[data-gx-bar=bottom] :is(.gx-change-cancel,.gx-change-send){width:40px;height:40px;border-radius:20px}
html[data-gx-tight] .gx-change-drawer{bottom:calc(var(--gx-keyboard,0px) + 3px);max-height:calc(100vh - var(--gx-keyboard,0px) - 6px);gap:4px;padding:4px 8px}
html[data-gx-tight] .gx-change-input{flex:1 1 24px;min-height:24px;padding:2px 8px}
/* A flex row, so everything in it sits on one centre line instead of on the text baseline. */
.gx-send-status{display:flex;align-items:center;flex:1 1 auto;min-width:0;font-size:12.5px;color:var(--gx-muted)}
.gx-send-status.gx-error{color:var(--destructive)}
button.gx-review-info{position:absolute;top:calc(max(6px,env(safe-area-inset-top)) + var(--gx-bar-top,0px));right:max(8px,env(safe-area-inset-right));z-index:10;width:36px;height:36px;display:grid;place-items:center;padding:0;border:0;border-radius:50%;background:transparent;color:var(--gx-muted);cursor:help}
button.gx-review-info:hover,button.gx-review-info:focus-visible{background:var(--gx-option);color:var(--gx-fg)}
button.gx-review-info:focus-visible{outline:2px solid currentColor}
@media(pointer:coarse){button.gx-review-info{width:44px;height:44px}}
html body:has(>button.gx-review-info)>.gx-outside-bar{margin-right:calc(52px + env(safe-area-inset-right));max-width:min(480px,calc(100% - 52px - 2*var(--gx-controls-inset,18px) - env(safe-area-inset-right)))}
body:has(>button.gx-review-info)>:is(#gx-replaced,#gx-layout-notice){margin-top:calc(56px + env(safe-area-inset-top))}
#gx-tip{position:fixed;left:0;top:0;z-index:2147483647;margin:0;inset:auto;display:flex;align-items:center;gap:16px;box-sizing:border-box;max-width:min(360px,calc(100vw - 16px));padding:8px 11px;border-radius:10px;border:1px solid var(--gx-tip-border);background:var(--gx-tip-bg);color:var(--gx-tip-fg);-webkit-backdrop-filter:blur(20px) saturate(1.15);backdrop-filter:blur(20px) saturate(1.15);font:500 12.5px/1.4 Inter,var(--font-sans);letter-spacing:0;text-align:left;white-space:normal;box-shadow:var(--gx-tip-shadow);pointer-events:none;opacity:0;visibility:hidden;transition:opacity .12s ease,visibility 0s linear .12s}
#gx-tip.gx-tip-on{opacity:1;visibility:visible;transition:opacity .12s ease}
#gx-tip .gx-tip-label{min-width:0}
#gx-tip .gx-tip-keys{display:flex;flex:none;align-items:center;gap:3px}
/* More than one action with keys (`data-gx-tip-more`; the Send button no longer uses it, Q1885): one row per action, its keys on the right, like the app's own tooltip rows (`Tooltip::row`). */
#gx-tip.gx-tip-rows{flex-direction:column;align-items:stretch;gap:0;padding:3px 4px}
#gx-tip .gx-tip-row{display:flex;align-items:center;justify-content:space-between;gap:16px;padding:4px 7px;white-space:nowrap}
#gx-tip .gx-tip-row+.gx-tip-row{border-top:1px solid color-mix(in srgb,var(--gx-tip-fg) 6%,transparent)}
#gx-tip .gx-tip-row+.gx-tip-row .gx-tip-label{color:color-mix(in srgb,var(--gx-tip-fg) 68%,transparent)}
/* The question the app's question keys have in focus (`step` in KIT_SCRIPT). */
gx-question.gx-step-on,.gx-notes.gx-step-on,.gx-send-button.gx-step-on{outline:2px solid color-mix(in srgb,var(--gx-fg) 42%,transparent);outline-offset:3px}
#gx-tip kbd{min-width:17px;box-sizing:border-box;padding:0 4px;border-radius:5px;border:1px solid color-mix(in srgb,var(--gx-tip-fg) 16%,transparent);background:color-mix(in srgb,var(--gx-tip-fg) 9%,transparent);color:color-mix(in srgb,var(--gx-tip-fg) 86%,transparent);font:600 11px/16px Inter,var(--font-sans);text-align:center}
/* Dictate: a microphone in each note and text box where the page's host can dictate (CDXC:Dictate 2026-11-16 in apps/desktop/src/app/window/visual_page_modal/page_dictation.rs). */
.gx-field{position:relative;margin:8px 0 0}
.gx-field>.gx-note,.gx-field>.gx-text{margin-top:0}
.gx-field>.gx-box{padding-right:38px}
.gx-field.gx-dictates>.gx-box{padding-right:66px}
.gx-field.gx-dictates>.gx-box.gx-empty::before,.gx-field:is(:focus-within,.gx-attaching)>.gx-box.gx-empty::before{right:38px}
.gx-field.gx-dictates:is(:focus-within,.gx-attaching)>.gx-box.gx-empty::before{right:66px}
/* Attach, left of the microphone: only in the box being edited (the Clipboard 2026-12-24 DECISION on KIT_SCRIPT). The text keeps its width either way, so nothing rewraps as the button comes and goes. */
.gx-field:not(:focus-within,.gx-attaching)>.gx-attach{display:none}
.gx-mic,.gx-attach{position:absolute;top:8px;right:7px;display:inline-flex;align-items:center;justify-content:center;width:24px;height:24px;padding:0;border:0;border-radius:6px;background:none;color:var(--gx-muted);cursor:pointer}
.gx-dictates>.gx-attach{right:35px}
.gx-mic svg,.gx-attach svg{width:16px;height:16px;pointer-events:none}
@media (hover:hover){.gx-mic:hover:not(:disabled),.gx-attach:hover:not(:disabled){background:color-mix(in srgb,var(--gx-fg) 10%,transparent);color:var(--gx-fg)}}
.gx-mic:focus-visible,.gx-attach:focus-visible{outline:none;box-shadow:0 0 0 2px color-mix(in srgb,var(--ring) 45%,transparent)}
.gx-mic:disabled,.gx-attach:disabled{opacity:.4;cursor:default}
.gx-mic[hidden],.gx-attach[hidden]{display:none}
.gx-mic.gx-mic-on,.gx-mic.gx-mic-on:hover:not(:disabled){color:var(--destructive);background:color-mix(in srgb,var(--destructive) 14%,transparent)}
.gx-mic.gx-mic-busy svg{animation:gx-mic-spin 1s linear infinite}
.gx-dict-restore{margin:0 0 0 6px;padding:0 6px;border:0;border-radius:5px;background:color-mix(in srgb,var(--gx-fg) 8%,transparent);color:var(--gx-fg);font:inherit;font-weight:600;cursor:pointer}
.gx-dict-restore:hover{background:color-mix(in srgb,var(--gx-fg) 14%,transparent)}
@keyframes gx-mic-spin{to{transform:rotate(360deg)}}
/* Picks on rows (CDXC:SessionChat 2026-11-20 DECISION on KIT_SCRIPT `bindRows`): a checkbox (a radio for pick one) leading every row, the row's own content beside it, a Note on every row, long rows folded. */
gx-pick{display:block}
.gx-row:not(tr){display:grid;grid-template-columns:auto minmax(0,1fr);column-gap:12px;align-items:start;padding:12px 10px;border-radius:12px;border:1px solid transparent;list-style:none}
.gx-row{cursor:pointer;outline:none;transition:background-color .15s,border-color .15s}
.gx-row:not(tr)+.gx-row:not(tr){margin-top:2px}
.gx-row:not(tr):hover:not(.gx-row-off){background:color-mix(in srgb,var(--gx-fg) 3%,transparent)}
.gx-row:not(tr)[aria-checked=true]{background:color-mix(in srgb,var(--gx-pick) 7%,transparent);border-color:color-mix(in srgb,var(--gx-pick) 35%,transparent)}
tr.gx-row[aria-checked=true]>td{background:color-mix(in srgb,var(--gx-pick) 7%,transparent)}
.gx-row:focus-visible,.gx-row-group:focus-visible{box-shadow:0 0 0 2px color-mix(in srgb,var(--ring) 55%,transparent)}
.gx-row.gx-row-off{cursor:default}
.gx-row-cell{width:18px;padding-right:0}
.gx-row-ctl{display:grid;place-items:center;width:18px;height:18px;margin-top:2px;box-sizing:border-box;border-radius:5px;border:1.5px solid color-mix(in srgb,var(--gx-muted) 75%,transparent);color:var(--gx-bg);font:700 12px/1 var(--font-sans)}
.gx-row[role=radio] .gx-row-ctl{border-radius:50%}
.gx-row[aria-checked=true] .gx-row-ctl,.gx-row-ctl.gx-all{background:var(--gx-pick);border-color:var(--gx-pick)}
.gx-row[role=checkbox][aria-checked=true] .gx-row-ctl::before,.gx-row-ctl.gx-all::before{content:"\2713"}
.gx-row[role=radio][aria-checked=true] .gx-row-ctl{background:radial-gradient(circle,var(--gx-pick) 0 4px,transparent 4.5px)}
.gx-row-ctl.gx-some{border-color:var(--gx-pick)}
.gx-row-ctl.gx-some::before{content:"";width:8px;height:2px;border-radius:2px;background:var(--gx-pick)}
.gx-row-main{min-width:0;color:var(--gx-text);font-size:14px;line-height:1.55}
.gx-row-main>*{margin-top:0;margin-bottom:0}
.gx-row-main>*+*{margin-top:8px}
.gx-row-title{display:flex;flex-wrap:wrap;align-items:flex-start;gap:4px 10px;margin:0;color:var(--gx-fg);font-size:15px;line-height:22px;font-weight:600;letter-spacing:0;text-transform:none}
.gx-row-label{flex:1 1 200px;min-width:0}
.gx-row-label code{font-size:12px;margin-right:2px;padding:0;background:none;color:var(--gx-muted)}
.gx-row-side{display:flex;flex:none;align-items:center;gap:8px;margin-left:auto;font-weight:400}
.gx-options>.gx-row .gx-row-label{flex-basis:140px}
.gx-row-note-btn{flex:none;height:24px;padding:0 8px;border-radius:7px;border:1px solid transparent;background:none;color:var(--gx-muted);font:400 12px/22px var(--font-sans);cursor:pointer;white-space:nowrap}
.gx-row:hover .gx-row-note-btn,.gx-row:focus-within .gx-row-note-btn,.gx-row-note-btn.gx-has{border-color:var(--gx-line-strong)}
.gx-row-note-btn.gx-has{color:var(--gx-fg)}
.gx-row-note-btn[hidden]{display:none}
@media (hover:none){.gx-row-note-btn{border-color:var(--gx-line-strong)}}
.gx-row-note>.gx-note,.gx-row-note .gx-field{margin-top:0}
.gx-row-note[hidden],.gx-row-note-tr[hidden]{display:none!important}
/* Printed, a folded or filtered row shows (kit/print.css). */
@media screen{.gx-folded,.gx-row-filtered{display:none!important}}
.gx-row-scroll{max-width:100%;overflow-x:auto}
.gx-more{display:inline-block;max-width:100%;box-sizing:border-box;padding:4px 11px;border-radius:13px;border:1px solid var(--gx-line-strong);background:var(--gx-surface);color:var(--gx-fg);font:500 12px/16px var(--font-sans);text-align:left;cursor:pointer}
.gx-more>span{color:var(--gx-muted);font-weight:400}
.gx-row-group{display:flex;align-items:center;gap:10px;margin:12px 0 2px;padding:6px 10px;border-radius:8px;color:var(--gx-muted);font:650 11.5px/1.4 var(--font-sans);letter-spacing:.07em;text-transform:uppercase;outline:none}
.gx-row-group[role=checkbox]{cursor:pointer}
.gx-row-group[role=checkbox]:hover{background:var(--gx-surface)}
.gx-row-glabel{flex:1;min-width:0}
.gx-row-group>small{flex:none;font-size:12px;font-weight:400;letter-spacing:0;text-transform:none;font-variant-numeric:tabular-nums;white-space:nowrap}
.gx-row-tools{display:flex;flex-wrap:wrap;align-items:center;gap:8px}
.gx-row-tools[hidden],.gx-row-tool[hidden]{display:none}
.gx-row-filter{flex:1 1 170px;min-width:0;height:30px;box-sizing:border-box;padding:0 10px;border-radius:8px;border:1px solid var(--gx-line-strong);background:var(--gx-surface);color:var(--gx-fg);font:inherit;font-size:13px}
.gx-row-filter:focus{outline:none;border-color:var(--ring)}
.gx-row-filter::placeholder{color:var(--gx-muted)}
.gx-row-tool{flex:none;height:30px;padding:0 11px;border-radius:8px;border:1px solid var(--gx-line-strong);background:transparent;color:var(--gx-text);font:500 12.5px/1 var(--font-sans);cursor:pointer;white-space:nowrap}
.gx-row-tool:hover{background:var(--gx-surface);color:var(--gx-fg)}
.gx-row-tool[aria-pressed=true]{background:color-mix(in srgb,var(--gx-pick) 12%,transparent);border-color:color-mix(in srgb,var(--gx-pick) 50%,transparent);color:var(--gx-fg)}
.gx-options>.gx-row:not(tr){padding:14px 12px;border:1px solid var(--gx-card-border);background:var(--gx-card);box-shadow:var(--gx-glass-shadow);-webkit-backdrop-filter:blur(22px) saturate(1.15);backdrop-filter:blur(22px) saturate(1.15)}
.gx-options>.gx-row:not(tr)[aria-checked=true]{border-color:color-mix(in srgb,var(--gx-pick) 70%,transparent);box-shadow:0 0 0 4px color-mix(in srgb,var(--gx-pick) 10%,transparent),var(--gx-glass-shadow)}
/* The question card under picks shows what was picked, not the list again. */
gx-question.gx-q-tied>.gx-choices{display:none}
/* Compact mention menu (`*` Boosts, `+` agents, `/` or `$` skills) in any editable box on a Live page. */
#gx-mention{position:fixed;left:0;top:0;z-index:2147483647;margin:0;inset:auto;display:none;flex-direction:column;gap:2px;box-sizing:border-box;width:min(320px,calc(100vw - 16px));max-height:224px;overflow-y:auto;padding:4px;border-radius:10px;border:1px solid var(--gx-tip-border);background:var(--gx-tip-bg);color:var(--gx-tip-fg);-webkit-backdrop-filter:blur(20px) saturate(1.15);backdrop-filter:blur(20px) saturate(1.15);box-shadow:var(--gx-tip-shadow);font:400 12.5px/1.35 Inter,var(--font-sans);letter-spacing:0;text-align:left}
#gx-mention.gx-m-on{display:flex}
#gx-mention .gx-m-head{padding:5px 8px 3px;font-size:10.5px;font-weight:600;letter-spacing:.04em;text-transform:uppercase;color:color-mix(in srgb,var(--gx-tip-fg) 52%,transparent)}
#gx-mention .gx-m-row{display:flex;align-items:center;gap:7px;width:100%;box-sizing:border-box;padding:6px 8px;border:0;border-radius:6px;background:transparent;color:var(--gx-tip-fg);font:inherit;text-align:left;cursor:pointer}
#gx-mention .gx-m-row:hover,#gx-mention .gx-m-row.gx-m-sel{background:color-mix(in srgb,var(--gx-tip-fg) 10%,transparent)}
#gx-mention .gx-m-ico{flex:none;width:14px;height:14px;display:inline-flex;align-items:center;justify-content:center;color:color-mix(in srgb,var(--gx-tip-fg) 68%,transparent)}
#gx-mention .gx-m-ico svg{width:14px;height:14px;display:block}
#gx-mention .gx-m-ico i{width:14px;height:14px;background:var(--c,currentColor);-webkit-mask:var(--m) center/contain no-repeat;mask:var(--m) center/contain no-repeat}
#gx-mention .gx-m-ico.gx-m-boost{color:#d8a344}
html[data-gx-theme=light] #gx-mention .gx-m-ico.gx-m-boost{color:#a96c00}
#gx-mention .gx-m-ico.gx-m-main{color:#e2b93b}
html[data-gx-theme=light] #gx-mention .gx-m-ico.gx-m-main{color:#b08415}
#gx-mention .gx-m-lbl{flex:none;max-width:60%;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;font-weight:500}
#gx-mention .gx-m-det{flex:1;min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;color:color-mix(in srgb,var(--gx-tip-fg) 56%,transparent);font-size:12px}
#gx-mention .gx-m-det.gx-m-work{color:#f5a524}
#gx-mention .gx-m-empty{padding:6px 8px;color:color-mix(in srgb,var(--gx-tip-fg) 56%,transparent);font-size:12px}
/* BAR_STYLE: the bar of a page that waits for the reader, with questions or without, where the page draws it (kit/send_bar.js). `top`: a 42px row with the count, the page starts under it. `bottom`: flat on a phone's bottom edge, the page ends above it. `window`: the window draws it, so here it only keeps the real buttons for the keyboard and screen readers. */
html[data-gx-bar=top]{--gx-bar-top:42px;scroll-padding-top:54px}
html[data-gx-bar=bottom]{scroll-padding-bottom:calc(var(--gx-bar-bottom,57px) + 12px)}
html[data-gx-bar=top] body{border-top:42px solid transparent}
html[data-gx-bar=bottom] body{border-bottom:calc(var(--gx-bar-bottom,57px) + var(--gx-keyboard-room,0px)) solid transparent}
html[data-gx-bar] body>.gx-send{position:fixed;left:0;right:0;z-index:40;box-sizing:border-box;flex-wrap:nowrap;gap:6px;margin:0;border:0;border-radius:0;box-shadow:none;-webkit-backdrop-filter:none;backdrop-filter:none;background:var(--background);font:500 12px/1.3 var(--font-sans);color:var(--gx-text)}
html[data-gx-bar=top] body>.gx-send{top:0;height:42px;padding:0 10px;justify-content:flex-start;border-bottom:1px solid transparent}
html[data-gx-bar=top][data-gx-bar-empty]{--gx-bar-over:0px;scroll-padding-top:12px}
html[data-gx-bar=top][data-gx-bar-empty] body>.gx-send{visibility:hidden}
html[data-gx-bar=top][data-gx-scrolled] body>.gx-send{border-bottom-color:var(--gx-line)}
html[data-gx-bar=bottom] body>.gx-send{bottom:var(--gx-keyboard,0px);left:var(--gx-view-left,0px);right:var(--gx-view-right,0px);padding:8px max(16px,env(safe-area-inset-right,0px)) max(8px,env(safe-area-inset-bottom,0px)) max(16px,env(safe-area-inset-left,0px));border-top:1px solid var(--gx-line)}
html[data-gx-bar=bottom][data-gx-keyboard] body>.gx-send{padding-bottom:8px}
html[data-gx-bar=window] body>:is(.gx-send,.gx-window-keys){position:fixed;left:0;top:0;right:auto;width:1px;height:1px;padding:0;overflow:hidden;opacity:0;clip-path:inset(50%);pointer-events:none}
html[data-gx-bar] body>.gx-send>*{flex:none}
body>.gx-send>.gx-send-count,body>.gx-send>.gx-send-status{padding:0 2px 0 4px;font-size:12.5px;font-weight:400;font-variant-numeric:tabular-nums;white-space:nowrap}
body>.gx-send>.gx-send-status{display:none}
body>.gx-send.gx-said>.gx-send-count{display:none}
body>.gx-send.gx-said>.gx-send-status:not(:empty){display:block}
body>.gx-send>:is(.gx-ask-changes,.gx-write-notes,.gx-send-button,.gx-bar-more){height:26px;margin:0;padding:0 11px;border:0;border-radius:13px;font:500 12px/26px var(--font-sans);white-space:nowrap}
body>.gx-send>:is(.gx-ask-changes,.gx-write-notes,.gx-bar-more){background:color-mix(in srgb,var(--gx-fg) 10%,transparent);color:var(--gx-text)}
body>.gx-send>:is(.gx-ask-changes,.gx-write-notes,.gx-bar-more):hover:not(:disabled){background:color-mix(in srgb,var(--gx-fg) 16%,transparent)}
html[data-gx-theme=light] body>.gx-send>:is(.gx-ask-changes,.gx-write-notes,.gx-bar-more){background:rgba(0,0,0,.07)}
html[data-gx-theme=light] body>.gx-send>:is(.gx-ask-changes,.gx-write-notes,.gx-bar-more):hover:not(:disabled){background:rgba(0,0,0,.12)}
body>.gx-send>:is(.gx-ask-changes,.gx-write-notes,.gx-bar-more,.gx-send-button):focus-visible,.gx-float>:focus-visible{outline:2px solid var(--gx-muted);outline-offset:1px}
body>.gx-send>.gx-bar-more{display:none;width:26px;padding:0;align-items:center;justify-content:center;cursor:pointer}
body>.gx-send.gx-has-more>.gx-bar-more{display:inline-flex}
html[data-gx-bar=bottom] body>.gx-send>:is(.gx-ask-changes,.gx-write-notes){display:none!important}
/* The split button in the page's corner: one smooth pill with an inset 1px divider line. Solid, since the page scrolls under it. */
.gx-split{display:inline-flex;align-items:center;height:34px;border-radius:17px;background:var(--gx-control);color:var(--gx-bg);overflow:hidden;flex:none;box-shadow:0 5px 16px rgba(5,5,5,.28)}
.gx-split[hidden]{display:none!important}
.gx-split>.gx-send-button{height:100%;margin:0;padding:0 18px;border:0;border-radius:0;background:transparent;color:inherit;font:500 13.5px/34px var(--font-sans);white-space:nowrap}
.gx-split.gx-split-has-menu>.gx-send-button{padding:0 12px 0 17px}
.gx-split>.gx-send-button:hover:not(:disabled),.gx-split>.gx-split-toggle:hover:not(:disabled),.gx-split>.gx-split-toggle[aria-expanded=true]{background:color-mix(in srgb,var(--gx-bg) 10%,transparent);opacity:1}
.gx-split-line{width:1px;height:16px;flex:none;border-radius:1px;background:color-mix(in srgb,var(--gx-bg) 18%,transparent)}
.gx-split-toggle{display:inline-flex;align-items:center;justify-content:center;height:100%;padding:0 11px 0 9px;border:0;border-radius:0;background:transparent;color:inherit;cursor:pointer;flex:none}
.gx-split-toggle>svg{width:14px;height:14px;opacity:.85;pointer-events:none}
.gx-split-toggle:disabled{opacity:.5;cursor:default}
.gx-split>:focus-visible{outline:2px solid var(--gx-muted);outline-offset:-2px}
.gx-split-line[hidden],.gx-split-toggle[hidden]{display:none!important}
/* The count at the left edge, the ⋯ button and Send at the right end (or in the middle on a phone held on its side, `sideways` in kit/send_bar.js). */
html[data-gx-bar=bottom] body>.gx-send{display:grid;grid-template-columns:minmax(min-content,1fr) repeat(2,auto);gap:0}
html[data-gx-bar=bottom][data-gx-sideways] body>.gx-send{grid-template-columns:minmax(min-content,1fr) repeat(2,auto) minmax(0,1fr)}
html[data-gx-bar=bottom] body>.gx-send>*{grid-row:1;margin-right:8px}
html[data-gx-bar=bottom] body>.gx-send>:is(.gx-send-count,.gx-send-status){grid-column:1;justify-self:start;font-size:13px}
html[data-gx-bar=bottom] body>.gx-send>.gx-send-status{padding:0;line-height:13px;white-space:normal}
html[data-gx-bar=bottom] body>.gx-send>.gx-bar-more{grid-column:2}
html[data-gx-bar=bottom] body>.gx-send>.gx-send-button{grid-column:3;margin-right:0}
html[data-gx-bar=bottom] body>.gx-send>:is(.gx-send-button,.gx-bar-more){height:40px;padding:0 16px;border-radius:12px;font-size:14px;line-height:40px}
html[data-gx-bar=bottom] body>.gx-send>.gx-bar-more{width:40px;padding:0}
html[data-gx-bar=bottom][data-gx-tight] body>.gx-send{padding-top:3px;padding-bottom:3px}
html[data-gx-bar=bottom][data-gx-tight] body>.gx-send>:is(.gx-send-button,.gx-bar-more){height:30px;line-height:30px}
/* The seam between the window's row and the page, once something scrolled under it. */
.gx-bar-line{display:none}
html[data-gx-bar=window][data-gx-scrolled] .gx-bar-line{display:block;position:fixed;top:0;left:0;right:0;z-index:40;height:1px;background:var(--gx-line);pointer-events:none}
/* What opens from the bar: right under it, or right above it on a phone. What opens from the button in the corner stands right above that. */
.gx-bar-panels{position:fixed;z-index:43;top:4px;right:8px;width:min(400px,calc(100% - 16px));display:flex;flex-direction:column;align-items:flex-end;gap:6px;pointer-events:none;font:13px/1.45 var(--font-sans)}
.gx-bar-panels>*{pointer-events:auto;box-sizing:border-box;width:100%;border:1px solid var(--gx-line-strong);border-radius:14px;background:color-mix(in srgb,var(--gx-fg) 5%,var(--gx-bg));box-shadow:var(--gx-glass-shadow);-webkit-backdrop-filter:none;backdrop-filter:none;color:var(--gx-text)}
.gx-bar-panels>[hidden]{display:none}
html[data-gx-bar=top] .gx-bar-panels{top:46px;left:auto;right:10px;align-items:flex-end}
html[data-gx-bar=bottom] .gx-bar-panels{top:auto;left:var(--gx-view-left,0px);right:var(--gx-view-right,0px);bottom:calc(var(--gx-bar-bottom,57px) + var(--gx-keyboard,0px) + 8px);width:min(720px,calc(100% - var(--gx-view-left,0px) - var(--gx-view-right,0px) - 28px));margin:0 auto;align-items:flex-end}
html .gx-bar-panels.gx-corner-panels{top:auto;left:auto;right:var(--gx-float-side);bottom:calc(var(--gx-float-low) + var(--gx-float-tall,34px) + 8px);width:min(400px,calc(100% - 2*var(--gx-float-side)))}
.gx-corner-panels>*{max-height:calc(100vh - var(--gx-float-room) - 8px);overflow-y:auto}
/* No room for both: what opened lies over the bar until it closes. */
html[data-gx-bar=bottom][data-gx-tight] .gx-bar-panels{bottom:calc(var(--gx-keyboard,0px) + 3px)}
.gx-bar-note{padding:10px 14px;overflow-wrap:anywhere}
.gx-bar-note.gx-error{border-color:color-mix(in srgb,var(--destructive) 45%,transparent);color:var(--gx-fg)}
.gx-bar-panels>.gx-bar-menu{width:272px;padding:6px;display:flex;flex-direction:column;gap:2px}
html[data-gx-bar=bottom] .gx-bar-panels>.gx-bar-menu{width:224px}
.gx-bar-panels>.gx-bar-menu[hidden]{display:none}
.gx-bar-menu button{display:flex;align-items:flex-start;gap:9px;padding:8px 10px;border:0;border-radius:8px;background:none;color:var(--gx-fg);font:500 13px/1.35 var(--font-sans);text-align:left;cursor:pointer}
.gx-bar-menu button>svg{width:15px;height:15px;margin-top:1px;flex:none;color:var(--gx-muted)}
.gx-bar-menu .gx-menu-body{display:flex;flex-direction:column;gap:2px;min-width:0}
.gx-bar-menu .gx-menu-sub{font-size:11.5px;font-weight:400;line-height:1.35;color:var(--gx-muted)}
.gx-bar-menu button:hover,.gx-bar-menu button:focus-visible{outline:none;background:color-mix(in srgb,var(--gx-fg) 10%,transparent)}
.gx-bar-menu button:disabled{opacity:.5;cursor:default}
html[data-gx-bar=bottom] .gx-bar-menu button{align-items:center;padding:12px 14px;font-size:15px}
html[data-gx-bar=bottom] .gx-bar-menu button>svg{width:17px;height:17px;margin-top:0}
html[data-gx-bar=bottom] .gx-bar-menu .gx-menu-sub{display:none}
/* Send on a computer: in the page's bottom right corner, as far from the one edge as from the other (kit/send_bar.js). The page ends with an empty strip as tall as it, with the same air above and below. */
html{--gx-float-low:max(16px,env(safe-area-inset-bottom,0px));--gx-float-side:max(16px,env(safe-area-inset-right,0px));--gx-float-room:calc(var(--gx-float-tall,34px) + var(--gx-float-low) + 16px)}
.gx-float{position:fixed;z-index:39;right:var(--gx-float-side);bottom:var(--gx-float-low);display:flex;max-width:calc(100% - 2*var(--gx-float-side));transition:opacity .18s ease,transform .18s ease}
html[data-gx-asking] .gx-float{opacity:0;visibility:hidden;transform:translateY(6px);transition:opacity .18s ease,transform .18s ease,visibility 0s .18s}
/* The app's box takes its room from the page at once, so the button goes at once too instead of jumping up while it fades. */
html[data-gx-asking=app] .gx-float{transition:none}
/* What the page's own box covers can be scrolled clear of it. */
html[data-gx-asking=page][data-gx-float=""] body:not(#gx-0){border-bottom-width:170px}
@media (prefers-reduced-motion:reduce){html .gx-float,html .gx-change-drawer,html .gx-notes-drawer,html[data-gx-bar=bottom] body>.gx-send{transition:none!important}}
.gx-float[hidden],.gx-float>[hidden],body>.gx-send>[hidden]{display:none!important}
.gx-float>:is(.gx-ask-changes,.gx-write-notes){display:none}
.gx-float>.gx-ask-changes{height:34px;margin:0;padding:0 16px;border:0;border-radius:17px;font:500 13.5px/34px var(--font-sans);white-space:nowrap;box-shadow:0 5px 16px rgba(5,5,5,.28)}
html[data-gx-bar=bottom] body>.gx-send>.gx-send-button{min-width:82px;justify-content:center}
/* Alone, where Catch up has Seen in its own row. */
.gx-float.gx-float-ask>.gx-ask-changes{display:block;background:color-mix(in srgb,var(--gx-fg) 14%,var(--gx-bg));color:var(--gx-fg)}
.gx-float>.gx-ask-changes:hover:not(:disabled){background:color-mix(in srgb,var(--gx-fg) 20%,var(--gx-bg))}
.gx-float>.gx-ask-changes:disabled{opacity:1;color:var(--gx-muted)}
html[data-gx-float]{scroll-padding-bottom:calc(var(--gx-float-room) - 12px)}
html[data-gx-float=""] body{border-bottom:var(--gx-float-room) solid transparent}
/* Part of it is the padding the page ends with anyway. */
html[data-gx-float=""] body:has(>gx-page){border-bottom-width:calc(var(--gx-float-room) - 28px)}
html[data-gx-float=inside][data-gx-bar] body gx-questions{padding-bottom:calc(var(--gx-float-room) + var(--gx-float-under,0px))!important}
/* The row stands in for part of the page's own top padding, so the page starts where it did. */
html[data-gx-bar=top] :is(gx-page,body>gx-questions){padding-top:14px}
html[data-gx-bar=top]:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen]))){padding-top:14px}
html[data-gx-bar] :is(gx-page,body>gx-questions){padding-bottom:28px}
html[data-gx-thumbnail] :is(.gx-send,.gx-bar-panels,.gx-bar-line,.gx-float,.gx-change-drawer,.gx-notes-drawer){display:none!important}
html[data-gx-thumbnail] body{border-top:0!important;border-bottom:0!important}
/* Outside answerer chips and per-person read-only preview (CDXC:Sharing 2026-11-24).
   CDXC:Sharing 2026-12-26 WHY: the names scroll away with the page's top; pinned, they covered the letters at the questions (people.css), which are there to be clicked. While someone's answers are open they stay, for Back. */
.gx-outside-bar{position:absolute;top:calc(14px + var(--gx-bar-top,0px));right:18px;z-index:25;display:flex;flex-wrap:wrap;align-items:center;justify-content:flex-end;gap:6px;max-width:min(480px,calc(100vw - 36px))}
html[data-gx-controls=right] .gx-outside-bar{left:auto;right:var(--gx-controls-inset,18px);justify-content:flex-end;max-width:min(480px,calc(100% - 2*var(--gx-controls-inset,18px)))}
html[data-gx-controls=left] .gx-outside-bar{left:var(--gx-controls-inset,18px);right:auto;justify-content:flex-start;max-width:min(480px,calc(100% - 2*var(--gx-controls-inset,18px)))}
.gx-outside-bar:has(.gx-outside-viewing){position:fixed}
@media (max-width:1500px){.gx-outside-bar{position:static;top:calc(8px + var(--gx-bar-top,0px));left:auto;right:auto;margin:10px var(--gx-gutter,16px) -6px auto;width:fit-content;max-width:calc(100% - 2*var(--gx-gutter,16px))}html[data-gx-controls=right] .gx-outside-bar{left:auto;right:auto;margin:10px var(--gx-controls-inset,var(--gx-gutter,16px)) -6px auto;justify-content:flex-end;max-width:calc(100% - 2*var(--gx-controls-inset,var(--gx-gutter,16px)))}.gx-outside-bar:has(.gx-outside-viewing){position:sticky}html[data-gx-controls=left] .gx-outside-bar{left:auto;right:auto;margin:10px auto -6px var(--gx-controls-inset,var(--gx-gutter,16px));justify-content:flex-start;max-width:calc(100% - 2*var(--gx-controls-inset,var(--gx-gutter,16px)))}}
.gx-outside-chip,.gx-outside-viewing,.gx-outside-back{display:inline-flex;align-items:center;gap:6px;height:30px;box-sizing:border-box;padding:0 11px;border-radius:999px;font:500 12.5px/1 var(--font-sans);white-space:nowrap;-webkit-backdrop-filter:blur(20px) saturate(1.15);backdrop-filter:blur(20px) saturate(1.15);box-shadow:var(--gx-tip-shadow)}
.gx-outside-chip{border:1px solid var(--gx-who-color);background:var(--gx-tip-bg);color:var(--gx-tip-fg);cursor:pointer;transition:border-color .15s,background-color .15s,transform .12s}
.gx-outside-chip:hover{background:color-mix(in srgb,var(--gx-who-color) 14%,var(--gx-tip-bg))}
.gx-outside-chip:focus-visible,.gx-outside-back:focus-visible{outline:none;box-shadow:0 0 0 3px color-mix(in srgb,var(--gx-who-color,var(--gx-fg)) 35%,transparent),var(--gx-tip-shadow)}
.gx-outside-viewing{border:1px solid var(--gx-who-color);background:color-mix(in srgb,var(--gx-who-color) 14%,var(--gx-tip-bg));color:var(--gx-who-color)}
.gx-outside-viewing svg,.gx-outside-back svg{width:13px;height:13px;flex:none}
.gx-outside-back{border:1px solid var(--gx-control);background:var(--gx-control);color:var(--gx-bg);font-weight:600;cursor:pointer;padding:0 12px}
.gx-outside-back:hover{opacity:.9}
.gx-outside-banner{display:flex;align-items:center;gap:10px;padding:10px 14px;border-radius:12px;font:500 13px/1.45 var(--font-sans);color:var(--gx-who-color);background:color-mix(in srgb,var(--gx-who-color) 10%,var(--gx-card));border:1px solid color-mix(in srgb,var(--gx-who-color) 34%,transparent);-webkit-backdrop-filter:blur(18px);backdrop-filter:blur(18px)}
.gx-outside-banner svg{width:15px;height:15px;flex:none}
.gx-outside-banner span{flex:1;min-width:0}
[data-gx-preview-hidden]{display:none!important}
"#,
    include_str!("kit/question_card.css"),
    include_str!("kit/send_one.css"),
    include_str!("kit/people.css"),
    include_str!("kit/section_numbers.css"),
    include_str!("kit/question_list.css"),
    include_str!("kit/clear_picks.css"),
    include_str!("kit/print.css"),
    "</style>",
);

/// The kit's behaviour: turns the first `<gx-questions>` into a working form once the page has
/// loaded, after `PAGE_API` (theme.rs) has its answered state.
///
/// CDXC:Clipboard 2026-11-02 DECISION:
/// User: "i also want to be able to paste images into the notes of questions in inline html or the inline questions you send please. when i paste an image now nothing happens. pls fix. (it can just show like this like we show it in chat: [Image #1](…/2026-11-02_Ghostex_06-18-47@2x.png)". An image pasted into a note or text box is saved on the computer through the page's own `/image` route (images.rs, beside the chat's pasted images) and written into the box as `[Image #N](path)`, the reference a chat message carries, so the answers carry it and the agent can open the file. The numbers count across every box of the page, which all go in one answers message. A textarea cannot draw a pill inside its text, so each box lists its images under it as pills (the chat's image icon and colour, the path in the tooltip, × removes the reference). The in-chat form does the same with the composer's own pills (apps/desktop/src/app/native_chat/form_attachments.rs).
///
/// CDXC:Clipboard 2026-11-11 DECISION:
/// User, of a question page whose note box showed `[Image #1](/Users/…/ghostex/i/1794352947512.png)` as text with an "Image #1 ×" chip under it: "why can't see the image? and why doesn't show as inline image #1 pill like we show in the chat composer?" A page's note and text boxes draw each pasted picture as the composer's pill, inline where it was pasted: the image icon and "Image #N" in the composer's green, one unit the caret steps over and Backspace or Delete takes out whole. Hovering the pill shows the picture above it in the tooltip's glass, with its path and Remove; clicking it opens the page's picture viewer (the floating window's, the phone sheet's), or keeps that preview open where the page has no viewer. What the agent gets is unchanged: the box's text with `[Image #N](path)` in it, kept in the kit's own textarea (hidden), which every answer, draft and check still reads and writes. A reopened or answered page draws the pills again from that text and reads the pictures through `GET /visual/<id>/image` (images.rs). The "Anything else?" box keeps its thumbnails under the text as well, as the composer keeps its tiles. Supersedes the pills listed under the box in the 2026-11-02 DECISION above. The in-chat form already drew the composer's pills (apps/desktop/src/app/native_chat/form_attachments.rs).
///
/// CDXC:Clipboard 2026-12-24 DECISION:
/// User: "also we need button to attach on pc and phone in live page text field that i'm currently editing (next to the voice icon we already show". The box being edited shows a paperclip left of the microphone (in its place where the host can't dictate); the other boxes don't. It opens the computer's or phone's own picker for pictures, and each one picked goes in at the caret exactly as a pasted one does. The page does this itself with a file input, so every host gets it from gxserver without an app update; on Android it is also the way in for a picture the keyboard can't hand to the page (a WebView before the phone's `RNCWebView` patch takes none).
///
/// CDXC:SessionChat 2026-11-04 DECISION:
/// User, of a question page's send bar: "please always at the end of the inline html pages we must have a text area where i can write text and paste images there (should show thumbnails) so i can write more". Every `<gx-questions>` page ends, just above its send bar, with an "Anything else?" box the kit adds by itself (`.gx-notes`), unless the page's own last question is already a text question of that kind ("Anything else?", "Additional notes", "Notes", "Comments"). Its text arrives last in the answers under "Additional notes", the key the chat's inline forms use for their notes box (packages/gx-visual/src/questions.rs `NOTES_KEY`, numbered the same way when a question already answers under it), and an empty box sends nothing. Pasted images go through the same `/image` route and `[Image #N](path)` references as the question notes, so they reach the agent the same way; in this box they show as removable thumbnails rather than pills. A thumbnail is drawn from the pasted file itself; a small copy of each is kept with the page's draft (`thumbs`, up to about 24 KB in all, a small part of the draft), so a reopened page still shows them; any image without one shows as a pill.
///
/// CDXC:SessionChat 2026-12-01 WHY:
/// The kit's note and text boxes are `contenteditable` boxes drawn over hidden textareas, so a page's own key handler that skips `input` and `textarea` still takes the reader's keys there. A page with an embedded slide or deck sample that steps on the arrow keys ("GITEX animated deck: plan", reported on Windows) stopped Left and Right from moving the caret in the "Other" note. Each box stops its key events from bubbling past itself, so the page's window and document handlers never see what the reader types; the kit's mention menu still sees them first (it listens while capturing), and Escape and Ctrl or Cmd+Enter (send) still bubble to the kit and the window.
pub(super) const KIT_SCRIPT: &str = concat!(
    r#"<script>(function(){
var OTHER="Other",LEGACY_OTHER="Other / none of these",SKIPPED="skipped",NOTES="Additional notes",OWN_NOTES=/^(anything else|any other|additional notes|other notes|notes|comments?)\b/i;
function isOther(v){return v===OTHER||v===LEGACY_OTHER;}
var IMAGE_ICON='<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M15 8h.01"/><path d="M6 3h12a3 3 0 0 1 3 3v12a3 3 0 0 1-3 3H6a3 3 0 0 1-3-3V6a3 3 0 0 1 3-3z"/><path d="m3 16 5-5c.928-.893 2.072-.893 3 0l5 5"/><path d="m14 14 1-1c.928-.893 2.072-.893 3 0l3 3"/></svg>';
var CLIP_ICON='<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M15 7l-6.5 6.5a1.5 1.5 0 0 0 3 3l6.5 -6.5a3 3 0 0 0 -6 -6l-6.5 6.5a4.5 4.5 0 0 0 9 9l6.5 -6.5"/></svg>';
var AGENT_ICON='<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M7 8h10a3 3 0 0 1 3 3v6a3 3 0 0 1 -3 3h-10a3 3 0 0 1 -3 -3v-6a3 3 0 0 1 3 -3M12 8v-4M2 13v2M22 13v2M9 13v2M15 13v2"/></svg>';
var REF_VISUAL=(function(){try{return JSON.parse(document.getElementById("gx-ref-visual").textContent);}catch(x){return{boostIcon:""};}})();
function el(tag,cls,text){var e=document.createElement(tag);if(cls)e.className=cls;if(text!=null)e.textContent=text;return e;}
/* CDXC:SessionChat 2026-11-04 DECISION: a question's title links what it asks about: a Markdown link to a web address ([#407](https://github.com/o/r/pull/407)) or a bare http(s) address is a link (opened in a new window, PAGE_BOOTSTRAP), drawn in the text's colour with a dotted underline (.gx-q-title a); the rest stays text. The chat's form does the same (packages/gx-chat-core/src/questions/form_links.rs). */
function linked(node,text){
  var re=/\[([^\]\n]+)\]\(<?(https?:\/\/[^\s<>()]+(?:\([^\s<>()]*\)[^\s<>()]*)*)>?\)|(https?:\/\/[^\s<>]+)/gi,at=0,m;
  while((m=re.exec(text))){
    var url=m[2]||m[3],label=m[1],end=m.index+m[0].length;
    if(!label){var bare=url;for(;;){var t=bare.replace(/[.,:;!?"'*_~]+$/,"");if(/\)$/.test(t)&&(t.match(/\)/g)||[]).length>(t.match(/\(/g)||[]).length)t=t.slice(0,-1);if(t===bare)break;bare=t;}
      if(bare.length<=bare.indexOf("//")+2){continue;}end=m.index+bare.length;url=label=bare;}
    node.append(text.slice(at,m.index));var a=el("a",null,label);a.href=url;node.append(a);at=end;re.lastIndex=end;
  }
  node.append(text.slice(at));
}
/* The same for the words of a question's description: its text outside links and code. */
function linkText(root){
  var walk=document.createTreeWalker(root,NodeFilter.SHOW_TEXT),found=[],t;
  while((t=walk.nextNode()))if(/https?:\/\//i.test(t.nodeValue)&&!t.parentNode.closest("a,code,pre,script,style,textarea,svg"))found.push(t);
  found.forEach(function(t){var f=document.createElement("span");linked(f,t.nodeValue);t.replaceWith.apply(t,Array.prototype.slice.call(f.childNodes));});
}
function kids(node){return Array.prototype.slice.call(node.childNodes);}
/* Note and text boxes: see the Clipboard 2026-11-11 DECISION on KIT_SCRIPT. The kit's textarea
   stays the box's value (hidden, `.gx-src`); the box the reader types in (`.gx-box`) draws that
   value with each `[Image #N](path)` as a pill and writes every edit back into it. */
var ZW=/\u200b/g,base=location.pathname.replace(/\/+$/,"");
/* Every pill in `text`: `[Image #N](path)` (kind "image"), the composer's Boost `[label](boost:id)` (kind "boost", see the Boosts 2026-12-09 DECISION on `KIT_REFERENCE_VISUAL`), an agent mention `[title](S…:P…:G…)` (kind "session") and a skill or slash command `[/name](….md)` (kind "skill", see the Boosts 2026-12-10 DECISION there). */
function refs(text){
  var re=/\[(Image #\d+)\]\(((?:\\.|[^)\\\r\n])*)\)|\[((?:\\.|[^\]\\\r\n])+)\]\((boost:[a-z0-9-]+)\)|\[((?:\\.|[^\]\\\r\n])+)\]\((S\d[a-z0-9]*:P\d[a-z0-9]*:G\d[a-z0-9]*)\)|\[([\/$][^\]\\\s]+)\]\((<(?:\\.|[^>\\\r\n])*\.[mM][dD]>|(?:\\.|[^)\\\s])*\.[mM][dD])\)/g,out=[],m;
  while((m=re.exec(text))){
    var kind=m[1]?"image":m[4]?"boost":m[6]?"session":"skill",label=m[1]||m[3]||m[5]||m[7];
    out.push({kind:kind,label:kind==="image"?label:label.replace(/\\(.)/g,"$1"),path:m[2]!=null?m[2]:m[4]||m[6]||m[8],source:m[0],start:m.index,end:re.lastIndex});
  }
  return out;
}
function imageRefs(text){return refs(text).filter(function(r){return r.kind==="image";});}
function fire(area){area.dispatchEvent(new Event("input",{bubbles:true}));}
function isRef(n){return !!n&&n.nodeType===1&&n.hasAttribute("data-ref");}
function isTail(n){return !!n&&n.nodeType===1&&n.tagName==="BR"&&!n.nextSibling;}
/* The box's text, or with `stop` the text and where (node, offset) falls in it. */
function boxText(ed,stop,offset){
  var out="",at=-1;
  (function walk(n){
    for(var i=0;i<n.childNodes.length;i++){
      if(n===stop&&i===offset&&at<0)at=out.length;
      var c=n.childNodes[i];
      if(c.nodeType===3){if(c===stop&&at<0)at=out.length+c.nodeValue.slice(0,offset).replace(ZW,"").length;out+=c.nodeValue.replace(ZW,"");}
      else if(isRef(c)){if(stop&&c.contains(stop)&&at<0)at=out.length+c.getAttribute("data-ref").length;out+=c.getAttribute("data-ref");}
      else if(c.nodeType===1&&c.tagName==="BR"){if(!(n===ed&&isTail(c)))out+="\n";}
      else if(c.nodeType===1){if(/^(DIV|P)$/.test(c.tagName)&&out&&!/\n$/.test(out))out+="\n";walk(c);}
    }
    if(n===stop&&offset>=n.childNodes.length&&at<0)at=out.length;
  })(ed);
  return stop?{text:out,at:at<0?out.length:at}:out;
}
function caretIn(ed){var sel=getSelection(),r=sel&&sel.rangeCount?sel.getRangeAt(0):null;if(!r||!ed.contains(r.startContainer))return null;return{start:boxText(ed,r.startContainer,r.startOffset).at,end:boxText(ed,r.endContainer,r.endOffset).at};}
/* Puts the caret at `pos` of the box's text, or selects from there to `end`. */
function setCaret(ed,pos,end){
  var from=pos,sel=getSelection(),r=document.createRange(),kids=ed.childNodes,placed=false;if(!sel)return;
  for(var i=0;i<kids.length&&!placed;i++){var c=kids[i];
    if(c.nodeType===3){var s=c.nodeValue,real=s.replace(ZW,"").length;
      if(pos<=real){var k=0,j=0;while(j<s.length&&(k<pos||s.charAt(j)==="\u200b")){if(s.charAt(j)!=="\u200b")k++;j++;}r.setStart(c,j);placed=true;}else pos-=real;}
    else if(isRef(c)){var n=c.getAttribute("data-ref").length;if(pos<n){r.setStartAfter(c);placed=true;}else pos-=n;}
    else if(c.tagName==="BR"&&!isTail(c)){if(pos<1){r.setStartBefore(c);placed=true;}else pos-=1;}
  }
  if(!placed){r.selectNodeContents(ed);if(isTail(ed.lastChild))r.setEndBefore(ed.lastChild);}
  r.collapse(!placed?false:true);
  if(end>from){setCaret(ed,end);if(sel.rangeCount)r.setEnd(sel.focusNode,sel.focusOffset);}
  sel.removeAllRanges();sel.addRange(r);
}
function refPill(ref){
  var image=ref.kind==="image",p=el("span","gx-ref"+(image?"":" gx-ref-tag gx-ref-"+ref.kind));p.contentEditable="false";p.setAttribute("data-ref",ref.source);p.setAttribute("data-path",ref.path);p.setAttribute("data-label",ref.label);p.setAttribute("role","img");
  p.setAttribute("aria-label",ref.kind==="boost"?"Boost: "+ref.label:ref.kind==="session"?"Agent: "+ref.label:ref.kind==="skill"?"Skill: "+ref.label:ref.label);
  p.innerHTML=ref.kind==="boost"?REF_VISUAL.boostIcon:ref.kind==="session"?AGENT_ICON:ref.kind==="skill"?(REF_VISUAL.skillIcon||""):IMAGE_ICON;p.append(ref.label);return p;
}
/* Whether an input method is still writing a word in the box (Japanese, Chinese, most Android keyboards): its text is not in the textarea yet, and any change to the box would end the word. A box that takes no more input has none. `run` waits for it to be finished. */
function composing(ed){return ed.__gxWas!=null&&!ed.__gxArea.readOnly;}
function whenWritten(area,run){var ed=area.__gxBox;if(ed&&composing(ed))(ed.__gxNext=ed.__gxNext||[]).push(run);else run();}
function endWord(ed){var next=ed.__gxNext||[];ed.__gxWas=ed.__gxNext=null;next.forEach(function(run){setTimeout(function(){whenWritten(ed.__gxArea,run);},0);});}
/* Draws the box from its textarea. CDXC:LivePages 2026-12-29 WHY: the page draws all its boxes again on every update ("Send this one", then each look at how the agent gets on), and new text nodes put the caret at the start of the box and empty its undo history. So a box that shows its text already is left alone, and one whose text did change under the reader keeps their caret. Every pill has text on both sides (a zero-width space where there is none), so the caret can stand before and after it. */
function renderBox(area){
  var ed=area.__gxBox;if(!ed)return;var v=area.value,at=0;
  if(area.readOnly)endWord(ed);
  if(composing(ed)||(boxText(ed)===v&&!stale(ed,v))){boxState(area);return;}
  var caret=document.activeElement===ed?caretIn(ed):null,top=ed.scrollTop;ed.textContent="";
  refs(v).forEach(function(r){if(r.start>at)ed.append(v.slice(at,r.start));ed.append(refPill(r));at=r.end;});
  if(at<v.length)ed.append(v.slice(at));
  Array.prototype.forEach.call(ed.querySelectorAll(".gx-ref"),function(p){if(!p.previousSibling||p.previousSibling.nodeType!==3)p.before("\u200b");if(!p.nextSibling||p.nextSibling.nodeType!==3)p.after("\u200b");});
  if(/\n$/.test(v))ed.append(document.createElement("br"));
  boxState(area);
  if(caret){setCaret(ed,caret.start,caret.end);ed.scrollTop=top;}
}
function boxState(area){
  var ed=area.__gxBox;[area.__gxMic,area.__gxAttach].forEach(function(b){if(b)b.hidden=area.readOnly||area.hidden;});ed.classList.toggle("gx-empty",!area.value);ed.hidden=area.hidden;ed.setAttribute("data-placeholder",area.placeholder||"");ed.setAttribute("aria-readonly",area.readOnly?"true":"false");
  var mode=area.readOnly?"false":"plaintext-only";if(ed.getAttribute("contenteditable")!==mode)try{ed.contentEditable=mode;}catch(x){ed.contentEditable="true";}
}
/* Whether the box's nodes are not what its text draws: a reference typed or pasted as text, a line break the browser made an element of, a pill without its caret anchors. */
function stale(ed,v){
  if(refs(v).length!==ed.querySelectorAll(".gx-ref").length)return true;
  if(/\n$/.test(v)!==isTail(ed.lastChild))return true;
  for(var c=ed.firstChild;c;c=c.nextSibling){
    if(c.nodeType===1&&!isRef(c)&&!isTail(c))return true;
    if(isRef(c)&&(!c.previousSibling||c.previousSibling.nodeType!==3||!c.nextSibling||c.nextSibling.nodeType!==3))return true;
  }
  return false;
}
function syncBox(area,e){
  var ed=area.__gxBox;if(e&&e.isComposing)return;var v=boxText(ed);
  if(v!==area.value){if(ed.__gxWas!=null)ed.__gxWas=v;area.value=v;area.__gxQuiet=true;try{fire(area);}finally{area.__gxQuiet=false;}}
  if(stale(ed,v))renderBox(area);else boxState(area);
}
/* The open word is done. A textarea that changed meanwhile was filled by the page (the card was sent on another device): that text shows now. */
function written(ed){var area=ed.__gxArea,was=ed.__gxWas;endWord(ed);if(area.readOnly||was!=null&&was!==area.value)renderBox(area);else syncBox(area);}
/* Before the reader changes the box on purpose (picks a mention, removes a picture): what they wrote so far counts, and the change shows at once. */
function finishWord(ed){if(ed&&ed.__gxWas!=null)written(ed);}
/* Takes reference `pill` out of its box's text (with one space beside it when `spaced`), and leaves the caret where it was. */
function removeRef(area,pill,spaced){
  var ed=area.__gxBox;finishWord(ed);var i=Array.prototype.indexOf.call(ed.childNodes,pill);if(i<0)return;
  var s=boxText(ed,ed,i).at,e=s+pill.getAttribute("data-ref").length,v=area.value;if(v.slice(s,e)!==pill.getAttribute("data-ref"))return;
  if(spaced){if(s>0&&v.charAt(s-1)===" ")s--;else if(v.charAt(e)===" ")e++;}
  var focused=document.activeElement===ed;area.value=v.slice(0,s)+v.slice(e);fire(area);if(focused)setCaret(ed,s);
}
/* The pill beside a collapsed caret, on the side `back` names, past the zero-width anchors. */
function refBeside(ed,back){
  var sel=getSelection(),r=sel&&sel.rangeCount?sel.getRangeAt(0):null;if(!r||!r.collapsed||!ed.contains(r.startContainer))return null;
  var n=r.startContainer,o=r.startOffset,side;
  if(n.nodeType===3){var s=n.nodeValue;if(back?s.slice(0,o).replace(ZW,""):s.slice(o).replace(ZW,""))return null;side=back?n.previousSibling:n.nextSibling;}
  else side=back?n.childNodes[o-1]:n.childNodes[o];
  while(side&&side.nodeType===3&&!side.nodeValue.replace(ZW,""))side=back?side.previousSibling:side.nextSibling;
  return isRef(side)?side:null;
}
function richBox(area){
  if(area.__gxBox)return;
  var ed=el("div",area.className+" gx-box");area.classList.add("gx-src");
  ed.setAttribute("role","textbox");ed.setAttribute("aria-multiline","true");ed.spellcheck=true;
  ["aria-label","aria-labelledby"].forEach(function(a){var v=area.getAttribute(a);if(v)ed.setAttribute(a,v);});
  ed.__gxArea=area;area.__gxBox=ed;area.after(ed);
  area.focus=function(){ed.focus();setCaret(ed,area.value.length);};
  ed.addEventListener("input",function(e){syncBox(area,e);});
  ed.addEventListener("compositionstart",function(){ed.__gxWas=area.value;});
  ed.addEventListener("compositionend",function(){written(ed);});
  /* A browser that never says the word ended: leaving the box ends it. */
  ed.addEventListener("blur",function(){finishWord(ed);});
  ["keyup","keypress"].forEach(function(type){ed.addEventListener(type,function(e){if(e.key!=="Escape")e.stopPropagation();});});
  ed.addEventListener("keydown",function(e){
    /* The box keeps its keys from the page's own key handlers (see the SessionChat 2026-12-01 WHY on KIT_SCRIPT); Escape and Ctrl or Cmd+Enter (without Shift/Alt) still reach the kit and the window. */
    if(e.key!=="Escape"&&!(e.key==="Enter"&&(e.ctrlKey||e.metaKey)&&!e.shiftKey&&!e.altKey))e.stopPropagation();
    if(area.readOnly||e.isComposing)return;
    /* Enter writes a line break into the text itself, so what the browser makes of it never decides the value. */
    if(e.key==="Enter"&&!e.ctrlKey&&!e.metaKey&&!e.altKey){
      e.preventDefault();var c=caretIn(ed);if(!c)return;var v=area.value;area.value=v.slice(0,c.start)+"\n"+v.slice(c.end);fire(area);setCaret(ed,c.start+1);return;}
    /* Backspace or Delete beside a pill takes the whole reference out, as in the composer. */
    if((e.key==="Backspace"||e.key==="Delete")&&!e.altKey&&!e.ctrlKey&&!e.metaKey){var p=refBeside(ed,e.key==="Backspace");if(p){e.preventDefault();removeRef(area,p,false);}}
  });
  renderBox(area);
}
/* The picture behind a reference: the pasted file itself while the page is open, else read from the computer through the page's own `/image` route (images.rs), else the small copy kept with the draft. */
var shots={},shown={},small={};
function imageFor(path){
  if(shots[path])return shots[path];
  var p=fetch(base+"/image?path="+encodeURIComponent(path)).then(function(r){if(!r.ok)throw new Error("unreadable");return r.blob();}).then(function(b){if(!/^image\//.test(b.type))throw new Error("not an image");return shown[path]=URL.createObjectURL(b);})
    .catch(function(error){delete shots[path];if(small[path])return shown[path]=small[path];throw error;});
  return shots[path]=p;
}
function knownImage(path,file){var url=URL.createObjectURL(file);shown[path]=url;shots[path]=Promise.resolve(url);}
/* The pill's preview: hovering a pill shows the picture above it in the tooltip's glass, with the file's path and, while the box can change, Remove; a click opens the page's picture viewer (the floating window's, the phone sheet's), else keeps the preview open. */
var peek=null,peekFor=null,peekPinned=false,peekTimer=0,peekHide=0;
function placePeek(){
  if(!peek||!peekFor||!peekFor.isConnected)return;
  var r=peekFor.getBoundingClientRect(),w=peek.offsetWidth,h=peek.offsetHeight,vw=document.documentElement.clientWidth||innerWidth,vh=innerHeight,m=8,gap=6;
  var x=Math.min(Math.max(r.left,m),Math.max(m,vw-w-m)),y=r.top-gap-h;if(y<m)y=Math.min(r.bottom+gap,Math.max(m,vh-h-m));
  peek.style.left=Math.round(x)+"px";peek.style.top=Math.round(y)+"px";
}
function hidePeek(){
  clearTimeout(peekTimer);clearTimeout(peekHide);peekPinned=false;
  if(peekFor)peekFor.classList.remove("gx-on");peekFor=null;
  Array.prototype.forEach.call(document.querySelectorAll(".gx-thumb.gx-on"),function(t){t.classList.remove("gx-on");});
  if(peek)peek.classList.remove("gx-peek-on");
}
function showPeek(pill,pinned){
  clearTimeout(peekTimer);clearTimeout(peekHide);hideTip();
  var box=pill.closest(".gx-box"),area=box&&box.__gxArea,path=pill.getAttribute("data-path"),label=pill.getAttribute("data-label");if(!area)return;
  if(peekFor!==pill)hidePeek();
  if(!peek){peek=el("div");peek.id="gx-peek";peek.setAttribute("role","dialog");if(peek.showPopover)peek.setAttribute("popover","manual");
    peek.addEventListener("pointerenter",function(){clearTimeout(peekHide);});
    peek.addEventListener("pointerleave",function(e){if(!peekPinned&&e.pointerType!=="touch")peekHide=setTimeout(hidePeek,200);});}
  if(!peek.isConnected)document.body.append(peek);
  if(peek.showPopover&&!peek.matches(":popover-open"))try{peek.showPopover();}catch(x){}
  peekPinned=peekPinned||!!pinned;
  if(peekFor===pill){if(pinned)openViewer();return;}
  peekFor=pill;pill.classList.add("gx-on");peek.setAttribute("aria-label",label);
  Array.prototype.forEach.call(document.querySelectorAll(".gx-thumb"),function(t){if(t.getAttribute("data-path")===path&&area.__gxThumbs&&t.parentNode===area.__gxPills)t.classList.add("gx-on");});
  peek.textContent="";var wait=el("div","gx-peek-wait",shown[path]?"":"Loading…"),row=el("div","gx-peek-row"),where=el("span","gx-peek-path","‎"+path+"‎");
  row.append(el("span","gx-peek-label",label),where);
  if(!area.readOnly){var x=el("button","gx-pill-x","× Remove");x.type="button";x.setAttribute("aria-label","Remove "+label);x.addEventListener("click",function(){hidePeek();removeRef(area,pill,true);});row.append(x);}
  peek.append(wait,row);placePeek();
  requestAnimationFrame(function(){if(peekFor===pill)peek.classList.add("gx-peek-on");});
  imageFor(path).then(function(src){
    if(peekFor!==pill)return;var img=el("img");img.alt=label;
    img.onload=function(){if(peekFor!==pill)return;wait.replaceWith(img);placePeek();if(peekPinned)openViewer();};
    img.onerror=function(){if(peekFor===pill)wait.textContent="This picture can’t be shown here.";};img.src=src;
  },function(){if(peekFor===pill)wait.textContent="This picture can’t be shown here.";});
  function openViewer(){
    var img=peek.querySelector("img");if(!img||!img.complete)return;
    /* The window's picture viewer takes a click on a picture (and cancels it); with no viewer the preview stays open. */
    if(!img.dispatchEvent(new MouseEvent("click",{bubbles:true,cancelable:true,button:0})))hidePeek();
  }
}
document.addEventListener("pointerover",function(e){
  if(e.pointerType==="touch")return;var pill=e.target&&e.target.closest&&e.target.closest(".gx-ref:not(.gx-ref-tag)");
  if(pill===peekFor||(pill==null&&peek&&peek.contains(e.target))){clearTimeout(peekHide);return;}
  if(pill){clearTimeout(peekTimer);peekTimer=setTimeout(function(){showPeek(pill,false);},350);}
},true);
document.addEventListener("pointerout",function(e){
  var pill=e.target&&e.target.closest&&e.target.closest(".gx-ref:not(.gx-ref-tag)");if(!pill)return;
  if(e.relatedTarget&&(pill.contains(e.relatedTarget)||(peek&&peek.contains(e.relatedTarget))))return;
  clearTimeout(peekTimer);if(pill===peekFor&&!peekPinned)peekHide=setTimeout(hidePeek,200);
},true);
document.addEventListener("click",function(e){var pill=e.target&&e.target.closest&&e.target.closest(".gx-ref:not(.gx-ref-tag)");if(!pill)return;e.preventDefault();showPeek(pill,true);},true);
document.addEventListener("pointerdown",function(e){if(!peekFor)return;var t=e.target;if(t&&t.closest&&(t.closest(".gx-ref")||(peek&&peek.contains(t))))return;hidePeek();},true);
document.addEventListener("keydown",function(e){if(e.key==="Escape"&&peekFor){e.preventDefault();hidePeek();}},true);
["scroll","wheel","resize"].forEach(function(name){addEventListener(name,function(e){if(peekFor&&!(peek&&e.target&&e.target.nodeType===1&&peek.contains(e.target)))hidePeek();},true);});
/* Capture a second tap before the shared tooltip dismisses on pointerdown. */
var dismissReviewTip=false;
if(window.__gxReadOnly)addEventListener("pointerdown",function(e){
  dismissReviewTip=e.pointerType==="touch"&&tipFor&&tipFor.classList.contains("gx-review-info")&&tipFor.contains(e.target);
},true);
/* Tooltips: any element with `data-gx-tip` (and optional `data-gx-tip-keys`, key caps split by spaces; `data-gx-tip-more` and `data-gx-tip-more-keys` add a second action on a row of its own) gets the app's tooltip bubble on hover or keyboard focus, never the browser's own `title` box. One bubble in the top layer, placed above its control (below when there is no room) and kept inside the window; found through shadow roots too, so the floating window's picture viewer uses it. */
var tip=null,tipFor=null,tipNext=null,tipTimer=0;
function tipTarget(e){var path=e.composedPath?e.composedPath():[e.target];for(var i=0;i<path.length;i++){var n=path[i];if(n&&n.nodeType===1&&n.hasAttribute("data-gx-tip"))return n;}return null;}
/* `data-gx-tip-chat` is the chat the label names; it gets its chip there. */
function tipLabel(text,chat){
  var at=chat&&window.ghostex&&ghostex.__chatChip?text.indexOf(chat):-1,label=el("span","gx-tip-label",at<0?text:text.slice(0,at));
  if(at>=0)label.append(ghostex.__chatChip(chat),text.slice(at+chat.length));
  return label;
}
function showTip(target){
  var label=target.getAttribute("data-gx-tip"),keys=(target.getAttribute("data-gx-tip-keys")||"").trim();if(!label&&!keys||target.disabled||!document.body)return;
  /* The window draws the bar and its tooltips itself (kit/send_bar.js). */
  if(target.closest(".gx-send")&&document.documentElement.getAttribute("data-gx-bar")==="window")return;
  var more=target.getAttribute("data-gx-tip-more"),moreKeys=(target.getAttribute("data-gx-tip-more-keys")||"").trim();
  /* CDXC:Tooltips 2026-12-13 DECISION: "doesn't have an action next to the hotkey" — name both actions in a two-row tooltip. Keep the 2026-12-12 shortcut-only rule for a single visible button label. */
  if(!(more&&moreKeys)&&target.matches("button,[role=button]")){
    if(target.innerText&&target.innerText.trim()===label.trim()&&target.scrollWidth<=target.clientWidth)label="";
  }
  var rows=label||keys?[[label,keys]]:[];
  if(more&&moreKeys)rows.push([more,moreKeys]);
  if(!rows.length){hideTip();return;}
  if(!tip){tip=document.createElement("div");tip.id="gx-tip";tip.setAttribute("role","tooltip");if(tip.showPopover)tip.setAttribute("popover","manual");}
  if(!tip.isConnected)document.body.append(tip);
  tip.textContent="";tip.classList.toggle("gx-tip-rows",rows.length>1);
  rows.forEach(function(row){var line=rows.length>1?el("div","gx-tip-row"):tip;if(row[0])line.append(tipLabel(row[0],target.getAttribute("data-gx-tip-chat")));
    if(row[1]){var caps=el("span","gx-tip-keys");row[1].split(/\s+/).forEach(function(k){caps.append(el("kbd",null,k));});line.append(caps);}
    if(line!==tip)tip.append(line);});
  if(tip.showPopover&&!tip.matches(":popover-open"))try{tip.showPopover();}catch(x){}
  placeTip(target);
  if(tipFor&&tipFor!==target)tipFor.removeAttribute("aria-describedby");
  tipFor=target;target.setAttribute("aria-describedby","gx-tip");
  requestAnimationFrame(function(){if(tipFor===target)tip.classList.add("gx-tip-on");});
}
function placeTip(target){
  var r=target.getBoundingClientRect(),w=tip.offsetWidth,h=tip.offsetHeight,vw=document.documentElement.clientWidth||innerWidth,vh=innerHeight,m=8,gap=6;
  var x=Math.min(Math.max(r.left+r.width/2-w/2,m),Math.max(m,vw-w-m)),y=r.top-gap-h;
  if(y<m)y=Math.min(r.bottom+gap,Math.max(m,vh-h-m));
  tip.style.left=Math.round(x)+"px";tip.style.top=Math.round(y)+"px";
}
function hideTip(){clearTimeout(tipTimer);tipNext=null;if(tipFor){tipFor.removeAttribute("aria-describedby");tipFor=null;}if(tip)tip.classList.remove("gx-tip-on");}
/* Followed on every move, not only `pointerover`: Chromium skips the boundary events when the pointer jumps onto a control in another shadow root (the picture viewer's buttons). */
function hover(e){
  if(e.pointerType==="touch")return;var t=tipTarget(e);if(t===tipFor||(t&&t===tipNext))return;hideTip();
  if(t){tipNext=t;tipTimer=setTimeout(function(){tipNext=null;showTip(t);},350);}
}
document.addEventListener("pointerover",hover,true);
document.addEventListener("pointermove",hover,true);
document.addEventListener("pointerout",function(e){if(!e.relatedTarget)hideTip();},true);
document.addEventListener("focusin",function(e){var t=tipTarget(e);if(t&&t.matches(":focus-visible"))showTip(t);},true);
document.addEventListener("focusout",function(e){if(e.target===tipFor||tipTarget(e)===tipFor)hideTip();},true);
["pointerdown","scroll","resize","wheel"].forEach(function(name){addEventListener(name,hideTip,true);});
document.addEventListener("keydown",function(e){if(e.key==="Escape")hideTip();},true);
/* A control whose tip text changes while it shows (the picture viewer's Copy) redraws it. */
window.__ghostexTips={refresh:function(target){if(target&&target===tipFor)showTip(target);}};

function labelText(node){var c=node.cloneNode(true);c.querySelectorAll("small").forEach(function(s){s.remove();});return c.textContent.replace(/\s+/g," ").trim();}
/* CDXC:LivePages 2026-12-30 DECISION:
   User, seeing a star and "Picked" on a Merge-it page ("Again, I see a picker here, even though there's nothing to pick. It just says 'merge,' so why do you show me a picker on this one?"): a question that is only a yes/change verdict (Merge it?, Build it?, Seen, single-choice acknowledgement) never shows Pick, Picked, a star or an option frame at a picture, however the agent wrote the page (one picture, several pictures on the same choice, a tie on "change", or ties on both "approve" and "change"). Exactly one yes choice plus one or more no/change choices (or a single choice alone) counts as a verdict, so competing options like "Ship A / Ship B / Wait" or "Update the header / Change the footer" keep Pick buttons. */
var LETTERED=/^(?:(?:option|variant|choice|design|idea|proposal)\s+)?([A-Za-z])(?:[.):]|\s+[\u2013\u2014-])(?:\s+|$)(.*)$/i;
var VERDICT_YES=/^(?:(?:yes|yep|yeah|sure|ok|okay|lgtm|ready|seen|got\s+it|understood|noted|done|looks?\s+(?:good|right)|good\s+to\s+go|approve\w*|accept\w*|merge|ship|land|build|repair|fix|apply|go\s+ahead|proceed|continue|do\s+it|start\s+it|make\s+it|add\s+it|create\s+it|push\s+it|commit\s+it|open\s+it|send|publish|post|deploy|release|enable|turn\s+on|install|update|upgrade|run\s+it|delete\s+it|remove\s+it|close\s+it|reopen)(?:\b|$)|keep(?:\s+(?:it|this|them|the\s+(?:fix|change|changes|new\b)))?$)/i;
var VERDICT_NO=/^(?:(?:no|nope|not\s+(?:yet|now|quite|ready|right|good)|wait|hold|pause|defer|later|skip|leave|keep\s+(?:(?:it|this)\s+)?as\s+is|keep\s+(?:the\s+)?(?:current|existing|today|old|previous|original)|do\s+nothing|do\s+not|don['\u2019]?t|cancel|stop|abort|decline|reject|revert|undo|roll\s*back|back\s+(?:it\s+)?out|changes|needs?\s+(?:changes?|work|fixes?)|(?:ask|request)\s+(?:for\s+)?changes?|something['\u2019]?s\s+off|discuss|check\s+first|test\s+first|try\s+first)(?:\b|$)|(?:change|edit|revise|tweak|adjust|redo)(?:\s+(?:it|this|something|anything|a\s+bit|a\s+few\s+things))?(?:\s+first)?$)/i;
function plainChoice(label){var t=(label||"").replace(/\s+/g," ").trim(),m=t.match(LETTERED);return m&&m[2]?m[2].trim():t;}
function isVerdictLabels(labels,multiple){
  if(multiple||!labels.length||labels.length>4)return false;
  if(labels.length===1)return true;
  var yes=0,no=0;
  for(var i=0;i<labels.length;i++){
    var t=plainChoice(labels[i]);
    if(!t)return false;
    var y=VERDICT_YES.test(t),n=VERDICT_NO.test(t);
    if(!y&&!n)return false;
    if(n)no++;else yes++;
  }
  return yes===1&&no>=1;
}
function isVerdict(q){return isVerdictLabels(q.choices.map(function(c){return c.label;}),q.multiple);}
/* The choices of a question that has mockups tied to it, in the order those mockups appear on the page, so the list below always reads like the variants above it. A mockup matches a choice by its value or label (a bare letter is only known once the choices are lettered, so it cannot rank); choices no mockup names keep their order after the matched ones. A single non-row card tied to one choice or any card tied to a verdict question is ignored (bindOptions attaches no Pick button to it). */
function inVariantOrder(els,key,tag,multiple){
  if(isVerdictLabels(els.map(labelText),multiple))return els;
  var wanted=[],rows=0,cards=[];
  Array.prototype.forEach.call(document.querySelectorAll("[data-question][data-choice],"+ROW_SEL),function(node){
    if(node.closest("gx-question"))return;
    if(node.matches(ROW_SEL)){if(node.parentElement&&node.parentElement.closest(ROW_SEL))return;var a=rowAsks(node);if(a&&(a===key||(tag&&a===tag))){wanted.push([rowValue(node),rowLabel(node)]);rows++;}return;}
    var asked=(node.getAttribute("data-question")||"").trim();
    if(asked===key||(tag&&asked===tag)){var c=(node.getAttribute("data-choice")||"").trim();wanted.push([c]);if(c&&cards.indexOf(c)<0)cards.push(c);}
  });
  if(!wanted.length||(!rows&&cards.length<2))return els;
  var matched=0,ranked=els.map(function(ce,i){
    var label=labelText(ce),value=(ce.getAttribute("value")||"").trim()||label,rank=Infinity;
    for(var w=0;w<wanted.length;w++)if(wanted[w].indexOf(value)>=0||wanted[w].indexOf(label)>=0){rank=w;matched++;break;}
    return{ce:ce,i:i,rank:rank};
  });
  if(!rows&&matched<2)return els;
  ranked.sort(function(a,b){return a.rank===b.rank?a.i-b.i:a.rank<b.rank?-1:1;});
  return ranked.map(function(r){return r.ce;});
}
/* The mark of a recommended answer or design. */
function star(){var s=el("span","gx-star");s.setAttribute("role","img");s.setAttribute("aria-label","Recommended");s.setAttribute("data-gx-tip","Recommended");s.innerHTML='<svg viewBox="0 0 12 12" aria-hidden="true"><path fill="currentColor" d="M6 .6l1.62 3.42 3.75.46-2.77 2.57.72 3.71L6 8.94l-3.32 1.82.72-3.71L.63 4.48l3.75-.46z"/></svg>';return s;}
/* The soft piece belongs to the picked answer (kit/question_card.css), so it is right at any width and on paper with no script. A new pick only plays it once from where the last one shows it, also halfway through a slide. */
function pieceAt(b){var r=b.getBoundingClientRect(),s=getComputedStyle(b,"::before");return r.height?{top:r.top+(parseFloat(s.top)||0),bottom:r.bottom-(parseFloat(s.bottom)||0)}:null;}
function slide(from,to,at){
  if(from.__gxSlide)from.__gxSlide.cancel();
  if(!to.animate||matchMedia("(prefers-reduced-motion:reduce)").matches)return;
  var r=to.getBoundingClientRect();
  from.animate([{opacity:0},{opacity:0}],{duration:160,pseudoElement:"::before"});
  to.__gxSlide=to.animate([{top:at.top-r.top+"px",bottom:r.bottom-at.bottom+"px",opacity:1},{top:"0px",bottom:"0px",opacity:1}],{duration:300,easing:"cubic-bezier(.2,.8,.2,1)",pseudoElement:"::before"});
}
function question(qe,index,used,changed){
  var title=(qe.getAttribute("title")||"").trim(),key=(qe.getAttribute("name")||"").trim()||title||"Question "+(index+1);
  for(var n=2;used[key];n++)key=key.replace(/ \(\d+\)$/,"")+" ("+n+")";
  used[key]=true;
  var multiple=qe.hasAttribute("multiple"),kind=(qe.getAttribute("type")||"").toLowerCase(),text=kind==="text",menus=kind==="menus";
  var titleId="gx-q-"+index,head=el("div","gx-q-head"),heading=el("div","gx-q-heading"),tag=qe.getAttribute("tag");
  qe.removeAttribute("title");
  head.append(heading);
  var titleEl=el("div","gx-q-title");linked(titleEl,title);titleEl.id=titleId;heading.append(titleEl);
  if(tag)heading.append(el("span","gx-q-tag",tag));
  /* CDXC:SessionChat 2026-12-15 DECISION: User, asked whether the calmer look's removal of the question tile wins over the 2026-10-18/19 tile and its green check ("so i can tell what i answered and what i didn't answer"), picked "Small check when answered" (Q1627): no tile; a small green check before the title marks a question with an answer (`gx-has-answer`, or `gx-answered` once sent), and a question left blank shows none. Supersedes the tile of the 2026-10-11 decision in this file's header. */
  var has=function(){return false;};
  function live(){qe.classList.toggle("gx-has-answer",has());}
  function notify(){live();changed();}
  function answered(given){if(given)qe.classList.add("gx-answered");else qe.classList.add("gx-unanswered");}
  var choiceEls=[],desc=el("div","gx-q-desc");
  kids(qe).forEach(function(node){if(node.nodeName==="GX-CHOICE")choiceEls.push(node);else desc.append(node);});
  choiceEls=inVariantOrder(choiceEls,key,(tag||"").trim(),multiple);
  qe.textContent="";qe.append(head);
  linkText(desc);if(desc.textContent.trim()||desc.querySelector("img,svg,canvas,table,select"))qe.append(desc);
  if(menus){
    var sels=Array.prototype.slice.call(desc.querySelectorAll("select[name]")),mnote=el("textarea","gx-note");mnote.rows=1;mnote.placeholder="Note (optional)";mnote.setAttribute("aria-label","Note");mnote.addEventListener("input",notify);
    /* An option with `data-when="agent=claude,codex"` shows only while that menu of this question has one of those values (`a=x; b=y` needs both); a menu whose pick got hidden moves to a visible option with the same value, else its visible `data-default` option, else its first visible one. The same value may repeat under different conditions (an effort per model), so a value is always set on a visible option. */
    var byName=function(n){return sels.filter(function(s){return s.name===n;})[0];};
    var fit=function(){sels.forEach(function(s){
      Array.prototype.forEach.call(s.options,function(o){var w=o.getAttribute("data-when");if(!w)return;var ok=w.split(";").every(function(part){var i=part.indexOf("=");if(i<0)return true;var dep=byName(part.slice(0,i).trim());return !dep||part.slice(i+1).split(",").map(function(v){return v.trim();}).indexOf(dep.value)>=0;});o.hidden=!ok;o.disabled=!ok;});
      var cur=s.options[s.selectedIndex];if(cur&&!cur.disabled)return;
      var shown=Array.prototype.filter.call(s.options,function(o){return !o.disabled;}),pick=(cur&&shown.filter(function(o){return o.value===cur.value;})[0])||shown.filter(function(o){return o.hasAttribute("data-default");})[0]||shown[0];if(pick)pick.selected=true;});if(paint)paint();};
    /* Menus drawn as buttons; the hidden select stays what the answer reads. */
    var looks=[];
    sels.forEach(function(s){var look=s.getAttribute("data-look");if(look!=="tiles"&&look!=="seg")return;
      var box=el("div",look==="tiles"?"gx-tiles":"gx-seg gx-seg-wrap"),only=el("div","gx-menu-only");box.setAttribute("role","radiogroup");if(s.getAttribute("aria-label"))box.setAttribute("aria-label",s.getAttribute("aria-label"));
      s.hidden=true;s.after(box,only);
      var btns=Array.prototype.map.call(s.options,function(o){var b=el("button");b.type="button";b.setAttribute("role","radio");
        var logo=o.getAttribute("data-logo");if(logo)b.append(el("i","gx-logo "+logo));
        var t=el("span",null,o.textContent),n=o.getAttribute("data-note");if(n)t.append(el("small",null,n));b.append(t);
        b.addEventListener("click",function(){if(b.disabled||o.disabled)return;o.selected=true;fit();notify();});box.append(b);return b;});
      looks.push({s:s,box:box,only:only,btns:btns});});
    var paint=function(){looks.forEach(function(l){var shown=[];Array.prototype.forEach.call(l.s.options,function(o,i){var b=l.btns[i],on=o.selected&&!o.disabled;b.hidden=o.disabled;b.setAttribute("aria-checked",on?"true":"false");b.setAttribute("aria-pressed",on?"true":"false");if(!o.disabled)shown.push(o);});
      var one=shown.length===1;l.box.hidden=one;l.only.hidden=!one;l.only.textContent=one?shown[0].textContent:"";});};
    var press=function(off){looks.forEach(function(l){l.btns.forEach(function(b){b.disabled=off;});});};
    var setv=function(s,v){var same=Array.prototype.filter.call(s.options,function(o){return o.value===v;}),o=same.filter(function(o){return !o.disabled;})[0]||same[0];if(o)o.selected=true;};
    sels.forEach(function(s){s.addEventListener("change",function(){fit();notify();});});
    has=function(){return sels.some(function(s){return !!s.value;})||!!mnote.value.trim();};
    fit();qe.append(mnote);
    var menusQ={menus:true,el:qe,title:title,key:key,tag:(tag||"").trim(),choices:[],
      collect:function(out){var v={};sels.forEach(function(s){v[s.name]=s.value;});out[key]=sels.length?v:SKIPPED;var w=mnote.value.trim();if(w)out[key+" (note)"]=w;},
      restore:function(answers){var v=answers[key];if(v&&typeof v==="object"&&!Array.isArray(v))sels.forEach(function(s){if(typeof v[s.name]==="string"){setv(s,v[s.name]);fit();}});mnote.value=typeof answers[key+" (note)"]==="string"?answers[key+" (note)"]:"";live();},
      prefill:function(){sels.forEach(function(s){var d=Array.prototype.filter.call(s.options,function(o){return o.defaultSelected;})[0];if(d)d.selected=true;});fit();live();},
      lock:function(keepEmpty){if(!keepEmpty)answered(has());press(true);sels.forEach(function(s){s.disabled=true;});mnote.readOnly=true;if(!keepEmpty&&!mnote.value)mnote.hidden=true;},
      lockPreview:function(){qe.classList.remove("gx-answered","gx-unanswered");answered(has());qe.classList.add("gx-outside-preview");press(true);sels.forEach(function(s){s.disabled=true;});mnote.readOnly=true;mnote.hidden=!mnote.value.trim();},
      unlock:function(){qe.classList.remove("gx-answered","gx-unanswered","gx-outside-preview");press(false);sels.forEach(function(s){s.disabled=false;});mnote.readOnly=false;mnote.hidden=false;live();}};
    live();return menusQ;
  }
  if(text){
    var area=el("textarea","gx-text");area.placeholder=qe.getAttribute("placeholder")||"Your answer (optional)";area.setAttribute("aria-labelledby",titleId);
    has=function(){return !!area.value.trim();};area.addEventListener("input",notify);qe.append(area);
    return{text:true,words:true,el:qe,title:title,key:key,tag:(tag||"").trim(),choices:[],collect:function(out){out[key]=area.value.trim()||SKIPPED;},
      restore:function(answers){area.value=(typeof answers[key]==="string"&&answers[key]!==SKIPPED)?answers[key]:"";live();},
      prefill:function(){},
      lock:function(keepEmpty){if(!keepEmpty)answered(!!area.value.trim());area.readOnly=true;if(!keepEmpty&&!area.value)area.hidden=true;},
      lockPreview:function(){qe.classList.remove("gx-answered","gx-unanswered");answered(!!area.value.trim());qe.classList.add("gx-outside-preview");area.readOnly=true;area.hidden=!area.value.trim();},
      unlock:function(){qe.classList.remove("gx-answered","gx-unanswered","gx-outside-preview");area.readOnly=false;area.hidden=false;live();}};
  }
  var list=el("div","gx-choices"),choices=[],legacyOther=false;
  list.setAttribute("role",multiple?"group":"radiogroup");list.setAttribute("aria-labelledby",titleId);
  var note=el("textarea","gx-note");note.rows=1;
  function syncNotePlaceholder(){var hint=choices.some(function(c){return c.on();})?"Add a note (optional)":"Or type your own answer";if(note.placeholder!==hint){note.placeholder=hint;note.setAttribute("aria-label",hint);if(note.__gxBox)boxState(note);}}
  syncNotePlaceholder();
  note.addEventListener("input",function(){legacyOther=false;notify();});
  function choice(nodes,value,recommended,label,picked){
    var button=el("button","gx-choice"),body=el("span","gx-choice-body"),index=choices.length,letter=index<26?String.fromCharCode(97+index):String(index+1);
    button.type="button";button.setAttribute("role",multiple?"checkbox":"radio");button.setAttribute("aria-checked","false");

    nodes.forEach(function(node){body.append(node);});
    button.append(el("span","gx-mark"),body);if(recommended)button.append(star());button.append(el("span","gx-letter",letter));list.append(button);
    var c={button:button,value:value,label:label,letter:letter,recommended:!!recommended,picked:!!picked,on:function(){return button.getAttribute("aria-checked")==="true";},set:function(v){button.setAttribute("aria-checked",v?"true":"false");syncNotePlaceholder();}};
    /* A pick toggles; one of N replaces the pick. */
    button.addEventListener("click",function(){legacyOther=false;var on=!c.on(),left=on&&!multiple?choices.filter(function(o){return o.on();})[0]:null,at=left&&pieceAt(left.button);if(on)choices.forEach(function(o){if(!multiple||o.exclusive||c.exclusive)o.set(false);});c.set(on);if(at)slide(left.button,button,at);notify();});
    choices.push(c);return c;
  }
  choiceEls.forEach(function(ce){var label=labelText(ce);choice(kids(ce),(ce.getAttribute("value")||"").trim()||label,ce.hasAttribute("recommended"),label,ce.hasAttribute("picked"));});
  has=function(){return choices.some(function(c){return c.on();})||!!note.value.trim()||legacyOther;};
  qe.append(list,note);
  return{el:qe,title:title,key:key,tag:(tag||"").trim(),multiple:multiple,isChoice:true,choices:choices,collect:function(out){var on=choices.filter(function(c){return c.on();}).map(function(c){return c.value;});
      var written=note.value.trim();out[key]=on.length?(multiple?on:on[0]):(written||legacyOther)?(multiple?[OTHER]:OTHER):SKIPPED;if(written)out[key+" (note)"]=written;},
    restore:function(answers){var v=answers[key],picked=Array.isArray(v)?v:v==null?[]:[v];
      choices.forEach(function(c){c.set(picked.indexOf(c.value)>=0);});
      note.value=typeof answers[key+" (note)"]==="string"?answers[key+" (note)"]:"";
      legacyOther=!choices.some(function(c){return c.on();})&&!note.value.trim()&&picked.some(isOther);
      if(note.__gxBox)boxState(note);live();},
    prefill:function(){legacyOther=false;var marked=choices.some(function(c){return c.picked;}),blank=(qe.getAttribute("preselect")||"").trim().toLowerCase()==="false",first=true;
      choices.forEach(function(c){var on=(marked?c.picked:c.recommended&&!blank)&&(multiple||first);if(on)first=false;c.set(on);});live();},
    lock:function(keepEmpty){if(!keepEmpty)answered(has());choices.forEach(function(c){c.button.disabled=true;});note.readOnly=true;if(!keepEmpty&&!note.value)note.hidden=true;},
    lockPreview:function(){qe.classList.remove("gx-answered","gx-unanswered");answered(has());qe.classList.add("gx-outside-preview");choices.forEach(function(c){c.button.disabled=true;});note.readOnly=true;note.hidden=!note.value.trim();},
    unlock:function(){qe.classList.remove("gx-answered","gx-unanswered","gx-outside-preview");choices.forEach(function(c){c.button.disabled=false;});note.readOnly=false;note.hidden=false;live();}};
}
/* CDXC:LivePages 2026-12-13 DECISION:
   The user wants the whole option card, including the heading, to pick and unpick. Use the
   native click so a touch scroll stays a scroll. The button remains the keyboard target. */
function bindCardPick(node,pick,choose){
  node.addEventListener("click",function(e){
    if(e.defaultPrevented||pick.disabled||e.target.closest(CARD_SEL)!==node)return;
    for(var t=e.target;t!==node;t=t.parentElement){
      if(t.matches(ROW_SEL+",gx-question,.gx-row,.gx-row-note,.gx-field,.gx-more,a,button,input,textarea,select,label,summary,[contenteditable],[tabindex],[onclick]"))return;
      if(t.matches("[role=button],[role=link],[role=checkbox],[role=radio],[role=switch],[role=slider],[role=tab],[role=option],[role^=menuitem]"))return;
      if(t.matches("img,picture,svg,video,[data-gx-player],audio,canvas,iframe,pre,code,table,figure,.gx-frame,gx-tabs,details"))return;
    }
    var s=window.getSelection();if(s&&!s.isCollapsed&&s.containsNode(node,true))return;
    choose();
  });
}
/* CDXC:LivePages 2026-12-17 DECISION:
   User: "please move the "pick" button to be aligned vertically on the right to the eyebrow for each of the cards (not below the eyebrow text". A short plain line right before the card's heading (its eyebrow, such as "1 · High") carries the Pick button at its right end; a card without one keeps the button on its heading's row. */
function cardEyebrow(h){
  var e=h.previousElementSibling;
  if(!e||e.matches("h1,h2,h3,h4,h5,h6,.gx-ribbon,img,picture,svg,video,figure,pre,table,ul,ol,details,.gx-frame")||e.querySelector("a,button,input,img,svg,video,br,.gx-pick"))return null;
  var t=e.textContent.replace(/\s+/g," ").trim();
  return t&&t.length<=80&&e.closest(CARD_SEL)===h.closest(CARD_SEL)?e:null;
}
/* The Pick button of one variant: at the right end of its heading's row (or a small head the kit adds when the variant has no heading), it clicks that choice, and shows it picked, here and in the question. `node` carries the picked ring. */
function attachPick(node,heading,c,q){
  var pick=el("button","gx-pick");pick.type="button";
  var row=heading&&cardEyebrow(heading)||heading;
  if(row){row.classList.add("gx-has-pick");if(row!==heading)row.classList.add("gx-eyebrow-pick");row.append(pick);}
  else{var head=el("div","gx-option-head");head.append(el("span","gx-option-label",c.label),pick);node.insertBefore(head,node.firstChild);}
  /* The star beside the button says it; a ribbon with words of its own stays. */
  var said=Array.prototype.filter.call(node.querySelectorAll(".gx-ribbon"),function(r){return !/^\W*recommended\W*$/i.test(r.textContent);});
  if((c.recommended||cardRecommended(node))&&!said.length){pick.before(star());node.querySelectorAll(".gx-ribbon").forEach(function(r){r.classList.add("gx-starred");});}
  function choose(){if(!node.closest('[disabled],[aria-disabled="true"]'))c.button.click();}
  pick.addEventListener("click",choose);
  if(node.matches(CARD_SEL))bindCardPick(node,pick,choose);
  return{q:q,c:c,node:node,
    sync:function(){var on=c.on();node.classList.toggle("gx-picked",on);pick.setAttribute("aria-pressed",on?"true":"false");pick.textContent=on?"Picked":"Pick";pick.setAttribute("data-gx-tip",on?"Click again to clear":"Pick \u201c"+c.label+"\u201d");pick.disabled=c.button.disabled;}};
}
/* A mockup tied to a choice (`data-question` + `data-choice`): a Pick button by its title that
   clicks that choice. It has no note box (User 2026-10-30).
   CDXC:LivePages 2026-12-29 DECISION:
   User, on "Add Antigravity on connected computers" where one screenshot was tied to "Merge it" so only that picture showed a star and "Picked" ("there's no picks here, just merge it, but i see pick it i dont get it"): when only one of a question's choices has a tied drawing, or the question is only a yes/change verdict (Merge it?, Build it?, Seen), attach no star, no Pick/Picked button and no option card frame so pages already sent look right too, and report the needless ties in `badTies` so `ghostex visual check` tells agents not to write them. */
function bindOptions(questions,orphans,badTies){
  var matched=[],byQ=[];
  cardNodes().forEach(function(node){
    var asked=(node.getAttribute("data-question")||"").trim(),wanted=(node.getAttribute("data-choice")||"").trim();
    var q=questions.filter(function(x){return asksFor(asked,x)&&x.choices.length;})[0];
    var c=q&&q.choices.filter(function(x){return x.value===wanted||x.label===wanted||x.letter===wanted.toLowerCase();})[0];
    if(!c){
      if(window.console)console.warn("ghostex: no choice \""+wanted+"\" in question \""+asked+"\"");
      orphans.push({question:asked,choice:wanted,label:cardLabel(node),found:!!q,tag:q?q.tag:"",title:q?q.title:"",choices:q?q.choices.map(function(x){return x.value;}):[]});
      return;
    }
    matched.push({node:node,q:q,c:c});
    var entry=byQ.filter(function(x){return x.q===q;})[0];
    if(!entry){entry={q:q,choices:[]};byQ.push(entry);}
    if(entry.choices.indexOf(c)<0)entry.choices.push(c);
  });
  var multi=byQ.filter(function(x){return x.choices.length>=2&&!isVerdict(x.q);}).map(function(x){return x.q;});
  var found=[],flagged=[];
  matched.forEach(function(m){
    if(multi.indexOf(m.q)<0){
      m.node.setAttribute("data-gx-solo","");
      if(badTies&&flagged.indexOf(m.q)<0){flagged.push(m.q);badTies.push({question:m.q.key,tag:m.q.tag,title:m.q.title,verdict:isVerdict(m.q)});}
      return;
    }
    found.push(attachPick(m.node,cardHeading(m.node),m.c,m.q));
  });
  return found;
}
/* CDXC:SessionChat 2026-10-30 DECISION:
   User, on a question page whose variants were not tied to its choices: "PLEASE for inline htmls we must show the pick button on the top right so i can pick one easily instead of having to pick below". An agent can forget `data-question` / `data-choice`, so the kit ties the variants itself when a question has none: a heading above the question (after the previous question, so only the mockups it asks about) that starts with a choice's letter ("A. Same layout") or reads as its label gets that choice's Pick button, exactly like a tied variant. A heading that already has a Pick, matches nothing or matches two choices (or a choice another heading also matches) stays untouched: a wrong Pick is worse than none. A question under mockups that still gets no Pick is listed in `window.__ghostexKit.untied`, which `ghostex show` and `ghostex visual check` (server/src/ghostex_cli/visual_page_check/) tell the author about.
   2026-11-15: "under mockups" means at least two mockup-sized blocks (160×80px or more, counted innermost) above the question, or a heading lettered like a choice. Any svg, logo or single card used to count, so list pages with icons got the warning and their authors worked around it (CSS-masked logos, questions moved into row cards). */
/* CDXC:LivePages 2026-12-29 DECISION:
   User ("Repair both cases", Q3565, #3208; and "Add Antigravity on connected computers"): `ghostex visual build` writes `data-plain` on plain `<gx-question>` choices it lettered itself so the one-picture `combined` rule leaves them alone; `data-gx-no-pick` on a figure or wrapper (such as before-and-after pairs or a report section's own pictures) keeps context pictures out of `inner`; and pictures of finished work above one verdict question about all of them ("Merge it?" / "Change something", Yes / No, "Build it?", "Repair it?" / "Leave it", "Seen") pass without any Pick button. Real designs to choose between without a Pick button stay refused. */
var MOCKUP_MIN_WIDTH=160,MOCKUP_MIN_HEIGHT=80;
var MOCKUP="gx-wide,.gx-frame,.gx-figure,figure,img,svg,iframe,canvas,video,[class*=mock i],[class*=variant i],[class*=screen i],[class*=device i]";
var NO_PICK="[data-gx-no-pick]";
var BA_BEFORE=/^(?:before|today|current|old|previously)(?:\b|$)/i;
var BA_AFTER=/^(?:after|new|fixed|repaired|updated|now|with\s+the\s+(?:fix|repair|change))(?:\b|$)/i;
function norm(text){return(text||"").toLowerCase().replace(/[^\p{L}\p{N}]+/gu," ").trim();}
function blockLabel(n,before,qe){
  var fig=n.matches("figure,.gx-figure")?n:n.closest("figure,.gx-figure");
  var cap=fig&&fig.querySelector("figcaption");
  if(cap){var t=cap.textContent.replace(/\s+/g," ").trim();if(t)return t;}
  var p=n;
  while(p&&p!==document.body){
    for(var s=p.previousElementSibling;s;s=s.previousElementSibling){
      if(s===before||s===qe)return "";
      if(/^H[2-6]$/.test(s.tagName))return s.textContent.replace(/\s+/g," ").trim();
      if(s.matches(MOCKUP)||s.querySelector(MOCKUP))return "";
    }
    p=p.parentElement;
  }
  return "";
}
function isBeforeAfterPair(inner,before,qe,real){
  if(inner.length!==2)return false;
  var b=0,a=0;
  for(var i=0;i<inner.length;i++){
    var t=blockLabel(inner[i],before,qe),nt=norm(t);
    if(!nt||real.some(function(c){return norm(c.label)===nt||norm(c.value)===nt;}))return false;
    if(BA_BEFORE.test(t))b++;else if(BA_AFTER.test(t))a++;else return false;
  }
  return b===1&&a===1;
}
function autoTie(questions,explicit){
  var tied=explicit.map(function(o){return o.q;}),options=[],report={auto:[],untied:[]},prev=null;
  var heads=Array.prototype.filter.call(document.querySelectorAll("h2,h3,h4,h5,h6"),function(h){
    return !h.closest("gx-question,gx-page>header,gx-questions>header,.gx-theme-switch,[data-question][data-choice],gx-pick,[data-pick],[data-pick-group]")&&!h.classList.contains("gx-has-pick")&&!h.querySelector(".gx-pick");
  });
  questions.forEach(function(q){
    var qe=q.el,before=prev;prev=qe;
    var real=q.choices;
    if(!real.length||tied.indexOf(q)>=0||isVerdict(q))return;
    function above(n){return(!before||(before.compareDocumentPosition(n)&Node.DOCUMENT_POSITION_FOLLOWING))&&(qe.compareDocumentPosition(n)&Node.DOCUMENT_POSITION_PRECEDING)&&!n.contains(qe);}
    var hits=[],letteredChoices=[];
    heads.filter(above).forEach(function(h){
      var text=(h.textContent||"").replace(/\s+/g," ").trim(),m=text.match(LETTERED),rest=norm(m?m[2]:text),letter=m?m[1].toLowerCase():"";
      var byLabel=rest?real.filter(function(c){return norm(c.label)===rest||norm(c.value)===rest;}):[];
      var byLetter=letter?real.filter(function(c){return c.letter===letter;}):[];
      if(m&&byLetter.length&&letteredChoices.indexOf(byLetter[0])<0)letteredChoices.push(byLetter[0]);
      if(byLabel.length>1||(byLabel.length===1&&byLetter.length&&byLetter[0]!==byLabel[0]))return;
      var c=byLabel[0]||byLetter[0];
      if(c)hits.push({h:h,c:c,text:text});
    });
    var good=hits.filter(function(x){return hits.filter(function(y){return y.c===x.c;}).length===1;});
    var distinctGood=[];good.forEach(function(x){if(distinctGood.indexOf(x.c)<0)distinctGood.push(x.c);});
    if(distinctGood.length>=2){
      good.forEach(function(x){options.push(attachPick(x.h,x.h,x.c,q));report.auto.push({question:q.key,heading:x.text,choice:x.c.letter});});
      return;
    }
    /* Variants to pick from: at least two mockup-sized blocks above the question (counted innermost, so a band holding two frames counts as two). An icon, a logo, one picture, context pictures marked `data-gx-no-pick` (or an unmarked before-and-after pair), or pictures of finished work above one verdict question ("Merge it?", "Build it?", Yes/No, "Repair it?", "Seen") are not choices between variants. */
    var shown=Array.prototype.filter.call(document.querySelectorAll(MOCKUP),function(n){if(n.closest("gx-question,.gx-send,.gx-bar-panels,.gx-float,.gx-notes-drawer,.gx-change-drawer,.gx-seg,.gx-theme-switch,#gx-tip,gx-pick,[data-pick]")||!above(n))return false;var r=n.getBoundingClientRect();return r.width>=MOCKUP_MIN_WIDTH&&r.height>=MOCKUP_MIN_HEIGHT;});
    var inner=shown.filter(function(n){return !shown.some(function(o){return o!==n&&n.contains(o);})&&!n.closest(NO_PICK)&&!(n.matches("gx-wide,.gx-figure,figure")&&n.querySelector(NO_PICK));});
    /* 2026-12-06 (Q641): choices lettered like variants ("A. Tabs", "Option B") under one combined picture are variants too, drawn together with no card to pick each from. Choices lettered only by `ghostex visual build` (`data-plain`) and verdict questions are not variants. */
    /* The kit runs before pictures load, so a picture still loading counts as one here (an `<img>` that is not complete has no size yet). */
    var pictures=inner.length||Array.prototype.filter.call(document.querySelectorAll("img"),function(n){return !n.complete&&above(n)&&!n.closest("gx-question,gx-pick,[data-pick],"+NO_PICK);}).length;
    var lettered=letteredChoices.length>=2||(letteredChoices.length>=1&&pictures>=1);
    var ba=isBeforeAfterPair(inner,before,qe,real);
    var combined=!lettered&&!qe.hasAttribute("data-plain")&&inner.length<2&&pictures>=1&&real.filter(function(c){var m=(c.label||"").replace(/\s+/g," ").trim().match(LETTERED);return !!m&&m[1].toLowerCase()===c.letter;}).length>=2;
    var under=lettered||(!ba&&inner.length>=2)||combined;
    if(under)report.untied.push({question:q.key,tag:q.tag,title:q.title,combined:combined});
  });
  return{options:options,report:report};
}
/* CDXC:SessionChat 2026-11-20 DECISION:
   Picks on rows. User, after a page listed feature requests as rows and asked about them in a question far below that listed them again: "why not add pick buttons on the rows themselves always?? I want ALWAYS to add the pick buttons there on the same row instead of having to scroll down to pick from there". Then, from the design pages: design A (Q4230), a checkbox at the start of every row (a radio for pick one) with the whole row as the button, groups with a checkbox, a filter, Picked only and Pick recommended from eight rows, a bar at the bottom of the screen, the keys; "do it for single choice also"; "stop showing the duplicate selections area at the bottom when it's not necessary, cuz we now pick on the graphic/row/choice ... but we should keep the notes area I can write/voice in" (a question whose every choice has its row or picture shows only what was picked, Other and its note box); a Note with the microphone on every row of every list (Q4235, which lifts the 2026-10-30 "no note box under each option" for rows only; pictures keep it); "we need to allow writing any markdown as part of those choices" (a `gx-pick` holds Markdown, prepare.rs renders it; `data-pick` goes on any element); long rows fold (Q4245): a row over about 16 lines shows whole blocks up to about ten and hides the rest whole behind a Show more that says what it hides.
   A row is a `gx-pick` with a `value` or any element with `data-pick`; its question is its own `question` / `data-question` or the nearest `data-question` around it. Its label is its first heading (the first element), else its text. */
var ROW_SEL="gx-pick,[data-pick]",FOLD_FROM=340,FOLD_SHOW=210,FOLD_HIDE_MIN=100;
function rowNodes(){return Array.prototype.filter.call(document.querySelectorAll(ROW_SEL),function(n){return !n.closest("gx-question")&&!(n.parentElement&&n.parentElement.closest(ROW_SEL));});}
function rowAsks(n){var a=n.getAttribute("question")||n.getAttribute("data-question");if(a)return a.trim();var p=n.parentElement&&n.parentElement.closest("[data-question]");return p?(p.getAttribute("data-question")||"").trim():"";}
function rowHeading(n){var f=n.firstElementChild;return f&&/^H[1-6]$/.test(f.tagName)?f:null;}
function rowLabel(n){var h=rowHeading(n);if(h)return h.textContent.replace(/\s+/g," ").trim();var t=n.textContent.replace(/\s+/g," ").trim();return t.length>80?t.slice(0,79)+"…":t;}
function rowValue(n){var v=(n.tagName==="GX-PICK"?n.getAttribute("value"):n.getAttribute("data-pick"))||"";return v.trim()||rowLabel(n);}
function rowRecommended(n){return n.hasAttribute("recommended")||n.hasAttribute("data-recommended");}
function asksFor(asked,q){return !!asked&&(asked===q.key||asked===q.title||(!!q.tag&&asked===q.tag));}
/* Before the questions are built: each row becomes a choice of its question unless the question already lists it, so the agent writes the items once. */
function addRowChoices(root){
  var rows=rowNodes();if(!rows.length)return;
  Array.prototype.forEach.call(root.querySelectorAll("gx-question"),function(qe){
    var title=(qe.getAttribute("title")||"").trim(),q={key:(qe.getAttribute("name")||"").trim()||title,title:title,tag:(qe.getAttribute("tag")||"").trim()};
    if((qe.getAttribute("type")||"").toLowerCase()==="text")return;
    var have=Array.prototype.filter.call(qe.children,function(c){return c.nodeName==="GX-CHOICE";});
    rows.forEach(function(n){
      if(!asksFor(rowAsks(n),q))return;
      var v=rowValue(n),l=rowLabel(n);
      var had=have.filter(function(c){var cl=labelText(c),cv=(c.getAttribute("value")||"").trim()||cl;return cv===v||cl===l||cl===v;})[0];if(had){if(n.hasAttribute("picked")||n.hasAttribute("data-picked"))had.setAttribute("picked","");return;}
      var c=document.createElement("gx-choice");c.setAttribute("value",v);if(rowRecommended(n))c.setAttribute("recommended","");if(n.hasAttribute("picked")||n.hasAttribute("data-picked"))c.setAttribute("picked","");c.textContent=l;qe.append(c);have.push(c);
    });
  });
}
/* CDXC:SessionChat 2026-11-26 DECISION:
   User, on a page whose two option cards (tied with `data-question` / `data-choice`, one marked Recommended) sat above a `gx-question` that listed no `gx-choice`, so the reader saw the cards with no Pick button and a question offering only "Other / none of these": "You sent me this question with 2 choices but without the ability to pick :( please fix this so it never happens again". So a question with no choices of its own takes them from the cards tied to it (value `data-choice`, label the card's heading, Recommended when the card has a `.gx-ribbon` or `recommended`), the same way rows become choices, and every card then gets its Pick button. `ghostex visual check` (server/src/ghostex_cli/visual_page_check/pick_findings.rs `card_findings`) still refuses such a page, as it refuses a question left with only "Other", a tied card naming a question or choice that does not exist, and an option card (a `.gx-options` child or a card with a `.gx-ribbon`) with no Pick, each with the markup that fixes it: older Ghostex versions make no choices from cards, and a card that looks pickable must be. */
var CARD_SEL="[data-question][data-choice]";
function cardNodes(){return Array.prototype.filter.call(document.querySelectorAll(CARD_SEL),function(n){return !n.closest("gx-question")&&!n.matches(ROW_SEL);});}
function cardHeading(n){
  if(/^H[1-6]$/.test(n.tagName))return n;
  var owner=n.closest(CARD_SEL);
  return Array.prototype.find.call(n.querySelectorAll("h1,h2,h3,h4,h5,h6"),function(h){return h.closest(CARD_SEL)===owner;});
}
function cardLabel(n){var h=cardHeading(n),t="";if(h){var c=h.cloneNode(true);c.querySelectorAll("small,.gx-ribbon,.gx-star,.gx-pick").forEach(function(s){s.remove();});t=c.textContent.replace(/\s+/g," ").trim();}return t||(n.getAttribute("data-choice")||"").trim();}
function cardRecommended(n){return n.hasAttribute("recommended")||n.hasAttribute("data-recommended")||!!n.querySelector(".gx-ribbon");}
/* Before the questions are built: a choice question that lists no choice and no row takes one choice per card tied to it, in the cards' order. */
function addCardChoices(root){
  var made=[],cards=cardNodes();if(!cards.length)return made;
  Array.prototype.forEach.call(root.querySelectorAll("gx-question"),function(qe){
    var kind=(qe.getAttribute("type")||"").toLowerCase();if(kind==="text"||kind==="menus")return;
    if(Array.prototype.some.call(qe.children,function(c){return c.nodeName==="GX-CHOICE";}))return;
    var title=(qe.getAttribute("title")||"").trim(),q={key:(qe.getAttribute("name")||"").trim()||title,title:title,tag:(qe.getAttribute("tag")||"").trim()};
    var seen={},list=[];
    cards.forEach(function(n){
      if(!asksFor((n.getAttribute("data-question")||"").trim(),q))return;
      var v=(n.getAttribute("data-choice")||"").trim();if(!v||seen[v])return;seen[v]=true;
      var c=document.createElement("gx-choice"),label=cardLabel(n),rec=cardRecommended(n);
      c.setAttribute("value",v);if(rec)c.setAttribute("recommended","");if(n.hasAttribute("picked")||n.hasAttribute("data-picked"))c.setAttribute("picked","");
      c.textContent=label;qe.append(c);list.push({value:v,label:label,recommended:rec});
    });
    if(list.length)made.push({question:q.key,tag:q.tag,title:q.title,choices:list});
  });
  return made;
}
/* After the Picks are attached: option cards that look pickable with no Pick button and no tie (a tied card that found no choice is an orphan, reported on its own). A card looks pickable when it holds a `.gx-ribbon` (a ribbon inside a heading marks the heading's card), and so does every card of a `.gx-options` row that has a ribbon or a heading lettered like a choice ("A. Tabs"); a row comparing Today with a proposal is not a choice and is left alone. */
function looseCards(root){
  var cands=[];
  function add(n){if(n&&cands.indexOf(n)<0)cands.push(n);}
  function lettered(n){var h=cardHeading(n);return !!h&&LETTERED.test(labelText(h));}
  Array.prototype.forEach.call(root.querySelectorAll(".gx-options"),function(row){
    var kids=Array.prototype.slice.call(row.children);
    if(row.querySelector(".gx-ribbon")||kids.some(lettered))kids.forEach(add);
  });
  Array.prototype.forEach.call(root.querySelectorAll(".gx-ribbon"),function(r){var p=r.parentElement;add(p&&/^H[1-6]$/.test(p.tagName)&&p.parentElement?p.parentElement:p);});
  return cands.filter(function(n){
    if(n.closest("gx-question")||n.matches(CARD_SEL+","+ROW_SEL+",.gx-row,.gx-has-pick,.gx-options")||n.querySelector(".gx-pick,.gx-row,"+CARD_SEL+","+ROW_SEL))return false;
    return true;
  }).map(function(n){var t=cardLabel(n)||n.textContent.replace(/\s+/g," ").replace(/^Recommended\s*/,"").trim();return{label:t.length>60?t.slice(0,59)+"…":t,ribbon:!!n.querySelector(".gx-ribbon")};});
}
function idToken(text){var m=(text||"").match(/^\s*(#\d+|[A-Za-z][A-Za-z0-9]*-\d+)\b/);return m?m[1]:"";}
/* What Show more hides, in words: "a list, a quote and 2 paragraphs". */
function foldSummary(nodes){
  var names={P:["a paragraph","paragraphs"],UL:["a list","lists"],OL:["a list","lists"],BLOCKQUOTE:["a quote","quotes"],PRE:["a code block","code blocks"],TABLE:["a table","tables"],FIGURE:["a picture","pictures"],IMG:["a picture","pictures"],FRAME:["a mockup","mockups"],H:["a heading","headings"],X:["a block","blocks"]},n={},order=[];
  nodes.forEach(function(k){var t=k.tagName;if(/^H[1-6]$/.test(t))t="H";else if(t==="OL")t="UL";else if(k.classList.contains("gx-row-scroll"))t="TABLE";else if(k.classList.contains("gx-frame"))t="FRAME";else if(!names[t])t=k.querySelector("img,svg,picture")?"FIGURE":"X";if(!n[t]){n[t]=0;order.push(t);}n[t]++;});
  var parts=order.map(function(t){return n[t]===1?names[t][0]:n[t]+" "+names[t][1];});
  return parts.length>1?parts.slice(0,-1).join(", ")+" and "+parts[parts.length-1]:parts[0]||"";
}
/* One row: the control, the row's own content beside it, its Note, its fold. */
function attachRow(n,c,q,changed){
  var tr=n.tagName==="TR",ctl=el("span","gx-row-ctl"),side=el("span","gx-row-side"),noteBtn=el("button","gx-row-note-btn","Note"),noteWrap=el("div","gx-row-note"),note=el("textarea","gx-note"),noteRow=null,main=null,title=null;
  n.classList.add("gx-row");n.setAttribute("role",q.multiple?"checkbox":"radio");n.setAttribute("aria-checked","false");n.tabIndex=-1;ctl.setAttribute("aria-hidden","true");
  if(c.recommended)side.append(el("span","gx-rec","Recommended"));
  noteBtn.type="button";noteBtn.tabIndex=-1;side.append(noteBtn);
  var short=idToken(c.label)||c.label;note.rows=1;note.placeholder="Note on "+short+" (optional)";note.setAttribute("aria-label","Note on "+c.label);noteWrap.append(note);noteWrap.hidden=true;
  if(tr){
    var cell=el("td","gx-row-cell");cell.append(ctl);n.insertBefore(cell,n.firstChild);(n.lastElementChild||cell).append(side);
    noteRow=el("tr","gx-row-note-tr");var td=el("td");td.colSpan=n.children.length;td.append(noteWrap);noteRow.append(td);n.after(noteRow);noteRow.hidden=true;
  }else{
    title=rowHeading(n);main=el("div","gx-row-main");kids(n).forEach(function(k){main.append(k);});n.append(ctl,main);
    var label=el("span","gx-row-label");
    if(title){kids(title).forEach(function(k){label.append(k);});}else{title=el("div");main.insertBefore(title,main.firstChild);}
    title.classList.add("gx-row-title");title.append(label,side);main.append(noteWrap);
    /* A wide table in a row scrolls sideways in its own box instead of squeezing the row (code blocks already scroll). */
    Array.prototype.forEach.call(main.querySelectorAll("table"),function(t){if(t.closest(".gx-frame,.gx-row-scroll"))return;var s=el("div","gx-row-scroll");t.before(s);s.append(t);});
  }
  var o={q:q,c:c,node:n,note:note,value:c.value,open:false,long:false,more:null,shown:false};
  o.openNote=function(){if(c.button.disabled)return;o.shown=true;o.sync();var box=note.__gxBox||note;box.focus();};
  o.sync=function(){
    var on=c.on(),off=c.button.disabled,has=!!note.value.trim();
    n.setAttribute("aria-checked",on?"true":"false");n.classList.toggle("gx-row-off",off);if(off)n.setAttribute("aria-disabled","true");else n.removeAttribute("aria-disabled");
    noteBtn.textContent=has?"Note ✓":"Note";noteBtn.classList.toggle("gx-has",has);noteBtn.hidden=off;
    noteWrap.hidden=!(has||(o.shown&&!off));if(noteRow)noteRow.hidden=noteWrap.hidden;
  };
  noteBtn.addEventListener("click",function(e){e.stopPropagation();o.openNote();});
  note.addEventListener("input",function(){changed();});
  noteWrap.addEventListener("keydown",function(e){if(e.key==="Escape"&&!e.defaultPrevented){e.preventDefault();if(!note.value.trim())o.shown=false;o.sync();n.focus();}});
  /* A click on the control, the title or plain text picks; a link, picture, code, table, mockup or control does its own thing, and selecting text never picks. */
  n.addEventListener("click",function(e){
    if(c.button.disabled)return;var t=e.target;
    if(t.closest(".gx-row-note,.gx-row-note-tr,.gx-row-note-btn,.gx-more,a,button,input,textarea,select,label,summary,[contenteditable]"))return;
    if(!t.closest(".gx-row-title,.gx-row-ctl,.gx-row-cell")&&t.closest("img,svg,video,audio,canvas,iframe,pre,code,table,figure,.gx-frame,gx-tabs,details"))return;
    var s=window.getSelection&&getSelection();if(s&&!s.isCollapsed&&n.contains(s.anchorNode))return;
    c.button.click();n.focus({preventScroll:true});
  });
  /* The fold: only a row over FOLD_FROM folds, showing whole blocks up to FOLD_SHOW and hiding the rest whole, and only when at least FOLD_HIDE_MIN would hide. Rows side by side never fold. */
  o.refold=function(){
    if(!main||(n.parentElement&&n.parentElement.classList.contains("gx-options")))return;
    var blocks=Array.prototype.filter.call(main.children,function(k){return k!==title&&k!==noteWrap&&!k.classList.contains("gx-more");});
    blocks.forEach(function(k){k.classList.remove("gx-folded");});if(o.more){o.more.remove();o.more=null;}
    if(!blocks.length||!main.getClientRects().length)return;
    var top=blocks[0].getBoundingClientRect().top,total=blocks[blocks.length-1].getBoundingClientRect().bottom-top,cut=-1;
    o.long=total>=FOLD_FROM;if(!o.long)return;
    if(!o.open){for(var i=1;i<blocks.length;i++)if(blocks[i].getBoundingClientRect().bottom-top>FOLD_SHOW){cut=i;break;}
      if(cut<0||total-(blocks[cut].getBoundingClientRect().top-top)<FOLD_HIDE_MIN){o.long=false;return;}}
    var hidden=o.open?[]:blocks.slice(cut);hidden.forEach(function(k){k.classList.add("gx-folded");});
    var more=el("button","gx-more");more.type="button";
    if(o.open)more.textContent="Show less";else more.append("Show more",el("span",null," · "+foldSummary(hidden)));
    more.addEventListener("click",function(e){e.stopPropagation();o.open=!o.open;o.refold();if(o.list)o.list.sync();});
    (o.open?blocks[blocks.length-1]:blocks[cut-1]).after(more);o.more=more;
  };
  o.folded=function(){return o.long&&!o.open;};
  n.__gxRow=o;return o;
}
/* Rows tied to their questions. */
function bindRows(questions,changed){
  var found=[];
  rowNodes().forEach(function(n){
    var asked=rowAsks(n),q=questions.filter(function(x){return asksFor(asked,x)&&x.choices.length;})[0];if(!q)return;
    var v=rowValue(n),l=rowLabel(n);
    var c=q.choices.filter(function(x){return x.value===v;})[0]||q.choices.filter(function(x){return x.label===l||x.label===v;})[0];
    if(!c){if(window.console)console.warn("ghostex: no choice \""+v+"\" in question \""+asked+"\"");return;}
    found.push(attachRow(n,c,q,changed));
  });
  return found;
}
/* A question that lists again, as its choices, items the page shows above it (three or more ids such as FB-30 or #412), with no rows tied: reported for `ghostex visual check` to refuse. The kit adds nothing to such a page: wrapping rows it only guessed at would break the page's own layout of them, and the question still works. */
function repeatedLists(questions,tiedQs){
  var report=[],prev=null;
  questions.forEach(function(q){
    var qe=q.el,before=prev;prev=qe;if(tiedQs.indexOf(q)>=0)return;
    var real=q.choices;if(real.length<3)return;
    function above(nd){return(!before||(before.compareDocumentPosition(nd)&Node.DOCUMENT_POSITION_FOLLOWING))&&(qe.compareDocumentPosition(nd)&Node.DOCUMENT_POSITION_PRECEDING)&&!nd.contains(qe);}
    var tokens=real.map(function(c){return idToken(c.label)||idToken(c.value);}),texts=[],walk=document.createTreeWalker(document.body,NodeFilter.SHOW_TEXT),t;
    while((t=walk.nextNode())){var p=t.parentElement;if(!p||!t.data.trim()||p.closest("gx-question,script,style,textarea,.gx-tally,.gx-rowbar")||!above(t))continue;texts.push(t);}
    function hits(tok){var re=new RegExp("(^|[^A-Za-z0-9-])"+tok.replace(/[.*+?^${}()|[\]\\]/g,"\\$&")+"(?![A-Za-z0-9-])");return texts.filter(function(x){return re.test(x.data);});}
    var named=[];
    real.forEach(function(c,i){var tok=tokens[i];if(tok&&hits(tok).length)named.push(tok);});
    if(named.length>=3)report.push({question:q.key,tag:q.tag,title:q.title,items:named});
  });
  return report;
}
/* The rows of one question as a list: group checkboxes, the tools (filter, Picked only, Pick recommended from eight rows; Open all when a row folds), the keys' stops, and what the bottom bar says. */
function rowList(q,rows,changed){
  var L={q:q,rows:rows,groups:[]};rows.forEach(function(o){o.list=L;});
  rows.forEach(function(o){var g=o.node.parentElement&&o.node.parentElement.closest("[data-pick-group]");if(!g)return;var G=L.groups.filter(function(x){return x.el===g;})[0];if(!G){G={el:g,rows:[]};L.groups.push(G);}G.rows.push(o);});
  L.groups.forEach(function(G){
    var head=Array.prototype.filter.call(G.el.querySelectorAll("h1,h2,h3,h4,h5,h6"),function(x){return !x.closest(".gx-row");})[0];
    if(!head){var name=(G.el.getAttribute("data-pick-group")||"").trim();if(!name)return;head=el("div",null,name);G.el.insertBefore(head,G.el.firstChild);}
    var lab=el("span","gx-row-glabel");kids(head).forEach(function(k){lab.append(k);});head.classList.add("gx-row-group");G.count=el("small");
    if(q.multiple){G.ctl=el("span","gx-row-ctl");G.ctl.setAttribute("aria-hidden","true");head.append(G.ctl);head.setAttribute("role","checkbox");head.tabIndex=-1;head.__gxList=L;
      head.addEventListener("click",function(){if(G.rows.some(function(o){return o.c.button.disabled;}))return;var full=G.rows.every(function(o){return o.c.on();});G.rows.forEach(function(o){if(o.c.on()===full)o.c.button.click();});});}
    head.append(lab,G.count);G.head=head;
  });
  var tools=el("div","gx-row-tools"),filter=null,only=null,recs=null,term="",onlyOn=false;
  function tool(text,toggle){var b=el("button","gx-row-tool",text);b.type="button";if(toggle)b.setAttribute("aria-pressed","false");tools.append(b);return b;}
  if(rows.length>=8){
    filter=el("input","gx-row-filter");filter.type="search";filter.placeholder="Filter "+rows.length+" items";filter.setAttribute("aria-label","Filter the items");tools.append(filter);
    filter.addEventListener("input",function(){term=filter.value.trim().toLowerCase();L.sync();});
    only=tool("Picked only",true);only.addEventListener("click",function(){onlyOn=!onlyOn;only.setAttribute("aria-pressed",onlyOn?"true":"false");L.sync();});
    if(q.multiple&&rows.some(function(o){return o.c.recommended;})){recs=tool("Pick recommended");recs.addEventListener("click",function(){rows.forEach(function(o){if(o.c.recommended&&!o.c.on()&&!o.c.button.disabled)o.c.button.click();});});}
  }
  var openAll=tool("Open all");openAll.hidden=true;
  openAll.addEventListener("click",function(){var fold=!rows.some(function(o){return o.folded();});rows.forEach(function(o){if(o.long||o.open){o.open=!fold;o.refold();}});L.sync();});
  /* The tools go just above the rows: before the element that holds them all (or its table). */
  var first=rows[0].node,anc=first.parentElement;while(anc&&!rows.every(function(o){return anc.contains(o.node);}))anc=anc.parentElement;
  var spot=!anc||/^(GX-QUESTIONS|GX-PAGE|BODY)$/.test(anc.tagName)?first:anc;spot=spot.closest("table")||spot;
  if(spot.parentElement&&spot.parentElement.closest("[data-pick-group]")&&spot===first)spot=spot.parentElement.closest("[data-pick-group]");
  spot.before(tools);L.filter=filter;
  L.stops=function(){var s=[];L.groups.forEach(function(G){if(G.ctl&&!G.head.classList.contains("gx-row-filtered"))s.push(G.head);});rows.forEach(function(o){if(!o.node.classList.contains("gx-row-filtered"))s.push(o.node);});
    s.sort(function(a,b){return a.compareDocumentPosition(b)&Node.DOCUMENT_POSITION_FOLLOWING?-1:1;});return s;};
  L.range=function(){var top=Infinity,bottom=-Infinity;rows.forEach(function(o){if(o.node.classList.contains("gx-row-filtered"))return;var r=o.node.getBoundingClientRect();if(!r.height)return;top=Math.min(top,r.top);bottom=Math.max(bottom,r.bottom);});var t=tools.getBoundingClientRect();if(t.height)top=Math.min(top,t.top);return{top:top,bottom:bottom};};
  L.sync=function(){
    rows.forEach(function(o){var hide=(onlyOn&&!o.c.on())||(!!term&&o.node.textContent.toLowerCase().indexOf(term)<0);o.node.classList.toggle("gx-row-filtered",hide);});
    L.groups.forEach(function(G){if(!G.head)return;var on=G.rows.filter(function(o){return o.c.on();}).length;G.count.textContent=q.multiple?on+" of "+G.rows.length:on?"Picked here":"";
      if(G.ctl){G.ctl.className="gx-row-ctl"+(on===G.rows.length?" gx-all":on?" gx-some":"");G.head.setAttribute("aria-checked",on===G.rows.length?"true":on?"mixed":"false");}
      G.head.classList.toggle("gx-row-filtered",G.rows.every(function(o){return o.node.classList.contains("gx-row-filtered");}));});
    var locked=rows.some(function(o){return o.c.button.disabled;});if(recs)recs.hidden=locked;
    var anyLong=rows.some(function(o){return o.long;});openAll.hidden=!anyLong;openAll.textContent=rows.some(function(o){return o.folded();})?"Open all":"Fold long rows";
    tools.hidden=!filter&&!anyLong;
    var s=L.stops();if(s.length&&!s.some(function(x){return x.tabIndex===0;}))s[0].tabIndex=0;
  };
  rows.forEach(function(o){o.node.__gxList=L;});
  return L;
}
function esc(t){return String(t).replace(/[&<>"]/g,function(ch){return{"&":"&amp;","<":"&lt;",">":"&gt;","\"":"&quot;"}[ch];});}
/* A question whose every choice has its row or picture shows what was picked as chips (a click goes back to it, × clears it) and its custom-answer / note box, not its choices again. A question with any choice that has neither keeps its list, in sync with the rows. */
function tidyCards(questions,ties){
  var cards=[];
  questions.forEach(function(q){
    var real=q.choices,mine=ties.filter(function(t){return t.q===q;});
    if(!real.length||!real.every(function(c){return mine.some(function(t){return t.c===c;});}))return;
    var qe=q.el,list=qe.querySelector(".gx-choices");
    // Not "gx-picked": attachPick puts that class on a picked mockup card, and this bar's flex layout squashed the card.
    var bar=el("div","gx-pickbar"),chips=el("span","gx-picked-chips"),rowsOf=mine.some(function(t){return t.node.classList.contains("gx-row");});
    bar.append(el("span","gx-picked-label",rowsOf?"Picked above":"Picked"),chips);
    list.before(bar);qe.classList.add("gx-q-tied");
    function nodeOf(c){var t=mine.filter(function(t){return t.c===c;})[0];return t&&t.node;}
    function show(node){if(!node)return;node.scrollIntoView({block:"center",behavior:"smooth"});if(node.classList.contains("gx-row"))node.focus({preventScroll:true});}
    cards.push({sync:function(){
      var locked=real.some(function(c){return c.button.disabled;}),on=real.filter(function(c){return c.on();});chips.textContent="";
      if(!on.length){var none=el("span","gx-picked-none");if(locked)none.textContent="Nothing picked";else{none.append("Nothing yet. ");var go=el("button",null,rowsOf?"Pick on the rows above":"Pick on the designs above");go.type="button";go.addEventListener("click",function(){show(nodeOf(real[0]));});none.append(go);}chips.append(none);}
      on.forEach(function(c){var chip=el("span","gx-picked-chip"),tok=idToken(c.label),text=tok&&c.label.indexOf(tok)===0?tok:c.label,go=el("button","gx-picked-go",text);go.type="button";go.title=c.label;go.addEventListener("click",function(){show(nodeOf(c));});chip.append(go);
        if(!locked){var x=el("button",null,"×");x.type="button";x.setAttribute("aria-label","Clear "+c.label);x.addEventListener("click",function(){c.button.click();});chip.append(x);}chips.append(chip);});
    }});
  });
  return cards;
}
"#,
    include_str!("kit/send_bar.js"),
    include_str!("kit/steady.js"),
    include_str!("kit/card_page.js"),
    include_str!("kit/send_one.js"),
    include_str!("kit/people.js"),
    include_str!("kit/question_list.js"),
    include_str!("kit/clear_picks.js"),
    include_str!("kit/setup.js"),
    r#"/* The page's theme: the attribute PAGE_BOOTSTRAP set (Ghostex's theme, else the system's). A page that paints its own background in the other theme decides instead ("follow paint"), so the kit's cards always match what the page shows; the reader's Dark / Light switch, which a v2 page gets, wins over both. */
var html=document.documentElement,picked=false,themeSwitch=null;
function lum(color){var m=(color||"").match(/[\d.]+/g);if(!m||m.length<3||(m.length>3&&+m[3]<0.5))return null;return(0.2126*m[0]+0.7152*m[1]+0.0722*m[2])/255;}
function followPaint(){
  if(picked||!document.body)return;
  /* A v2 page's own page colour is not shown (theme.rs, CDXC:SessionChat 2026-12-04), but it still says which theme the page was written for: `data-gx-read-paint` lifts that rule for this synchronous read only. */
  var l=null,lift=!html.hasAttribute("data-gx-read-paint");try{if(lift)html.setAttribute("data-gx-read-paint","");l=lum(getComputedStyle(document.body).backgroundColor);if(l==null)l=lum(getComputedStyle(html).backgroundColor);}finally{if(lift)html.removeAttribute("data-gx-read-paint");}if(l==null)return;
  var want=l>0.5?"light":"dark";
  if(html.getAttribute("data-gx-theme")!==want){html.setAttribute("data-gx-theme",want);html.setAttribute("data-gx-theme-from","page");}
  /* A page that paints its own theme can't be flipped, so it gets no switch. */
  if(html.getAttribute("data-gx-theme-from")==="page"&&themeSwitch){themeSwitch.remove();themeSwitch=null;}
  markSwitch();
}
function markSwitch(){if(!themeSwitch)return;var t=html.getAttribute("data-gx-theme");Array.prototype.forEach.call(themeSwitch.children,function(b){b.setAttribute("aria-pressed",b.getAttribute("data-gx-set-theme")===t?"true":"false");});}
function isV2(){var m=document.querySelector('meta[name="ghostex-page" i]');return!!m&&(m.getAttribute("content")||"").trim().toLowerCase()==="v2";}
/* CDXC:SessionChat 2026-12-06 DECISION: user (Q643): "move the light/dark buttons to be inside the 3 dots (more options) in the top right of the live page". A viewer whose ⋯ menu holds Dark and Light loads the page with `?gx-theme-menu=1` (serve.rs `THEME_MENU_QUERY`, `data-gx-theme-menu`), and the page then draws no switch; the menu reads and sets the theme through `window.__ghostexTheme`. A browser, an older app or an older phone does not ask, so it keeps the switch beside the title. */
function themeSwitchable(){return isV2()&&html.getAttribute("data-gx-theme-from")!=="page";}
window.__ghostexTheme={state:function(){return{theme:html.getAttribute("data-gx-theme")==="light"?"light":"dark",switchable:themeSwitchable()};},set:function(name){if((name!=="dark"&&name!=="light")||!themeSwitchable())return false;picked=true;html.setAttribute("data-gx-theme",name);html.setAttribute("data-gx-theme-from","reader");markSwitch();return true;}};
function addThemeSwitch(){
  if(!isV2()||html.hasAttribute("data-gx-theme-menu")||html.getAttribute("data-gx-theme-from")==="page"||document.querySelector(".gx-theme-switch"))return;
  var sw=el("div","gx-seg gx-theme-switch");sw.setAttribute("role","group");sw.setAttribute("aria-label","Theme");
  ["Dark","Light"].forEach(function(name){var b=el("button",null,name);b.type="button";b.setAttribute("data-gx-set-theme",name.toLowerCase());b.addEventListener("click",function(){window.__ghostexTheme.set(name.toLowerCase());});sw.append(b);});
  /* Beside the page's title: in the container's header, else at the top of the container, else the page's top right corner. */
  var slot=document.querySelector("[data-gx-theme-switch]"),container=document.querySelector("gx-page,gx-questions:not([data-gx-seen])"),header=container&&Array.prototype.filter.call(container.children,function(c){return c.tagName==="HEADER";})[0];
  if(!container&&!html.hasAttribute("data-gx-app")&&document.body){
    container=document.body;
    header=Array.prototype.filter.call(document.body.children,function(c){return c.tagName==="HEADER";})[0];
    if(!header){
      var wrap=Array.prototype.filter.call(document.body.children,function(c){return c.tagName==="MAIN"||!!c.querySelector(":scope>gx-wide");})[0];
      if(!wrap){
        var content=Array.prototype.filter.call(document.body.children,function(c){return !/^(SCRIPT|STYLE|TEMPLATE|LINK|META|NOSCRIPT|GX-QUESTIONS)$/.test(c.tagName)&&!/^gx-/.test(c.id)&&!c.classList.contains("gx-outside-bar")&&!c.classList.contains("gx-tally")&&!c.classList.contains("gx-tally-room")&&!c.classList.contains("gx-rowbar");});
        if(content.length===1&&!content[0].matches(".gx-card,.gx-callout,.gx-frame,.gx-figure,figure,nav,aside"))wrap=content[0];
      }
      if(wrap)header=Array.prototype.filter.call(wrap.children,function(c){return c.tagName==="HEADER";})[0];
    }
  }
  if(slot)slot.append(sw);else if(header)header.append(sw);else if(container)container.insertBefore(sw,container.firstChild);else document.body.append(sw);
  themeSwitch=sw;markSwitch();
}
/* A `gx-tabs` element with one child per tab (`data-tab="Label"`): the kit adds the tab bar and shows the first, or the one marked `data-tab-default`. */
function setupTabs(){
  Array.prototype.forEach.call(document.querySelectorAll("gx-tabs"),function(tabs){
    var panes=Array.prototype.filter.call(tabs.children,function(c){return c.hasAttribute("data-tab");});
    /* One tab has nothing to switch to. */
    if(panes.length<2)return;
    var bar=el("div","gx-seg");bar.setAttribute("role","tablist");
    function show(i){panes.forEach(function(p,j){p.hidden=j!==i;bar.children[j].setAttribute("aria-selected",j===i?"true":"false");});}
    panes.forEach(function(p,i){var b=el("button",null,p.getAttribute("data-tab"));b.type="button";b.setAttribute("role","tab");b.addEventListener("click",function(){show(i);});bar.append(b);});
    tabs.insertBefore(bar,tabs.firstChild);
    var start=0;panes.forEach(function(p,i){if(p.hasAttribute("data-tab-default"))start=i;});show(start);
  });
}
"#,
    include_str!("kit/mentions.js"),
    include_str!("kit/example.js"),
    include_str!("kit/section_numbers.js"),
    r#"/* SEEN_FOOTER: a page that asks nothing, published to wait until the reader has looked at it (`awaitsSeen`, server/src/visual_pages/publish.rs), ends with a reply box and has the bar every page has (kit/send_bar.js), with Seen where a question page says Send; it says Send too once the reader types a reply, and sends `{"seen": true, "reply": …}` as the answers.
   CDXC:LivePages 2026-12-27 DECISION: User, of a page without questions, which ended with a wide bar of its own: "i dont like the the experience when the page has this button at the bottom is different than live page that has submit at the bottom pls makje them same / and please show ask for changes in same spot also / and top bar needs to be same between the 2 u know?" So both kinds of page are set up by the same code (`setup`) and share one bar: never give either a bar, a button size or a place of its own. Supersedes the part of the SessionChat 2026-11-11 DECISION (publish.rs) by which the reader scrolls to the end to press it; the reply box stays there.
   CDXC:Coordinators 2026-12-23 DECISION: User, on the Catch up page, picked "One Reply and one Read for a Live page": a Catch up whose own bar has both opens the page with `gx-bar=1`, and the page leaves out its reply box and Seen (`bare`, kit/setup.js) but keeps Ask for changes, which that bar does not have. An older app opens it without, so its page keeps them. */
function seenFooter(){var r=document.createElement("gx-questions");r.setAttribute("data-gx-seen","");(document.querySelector("gx-page")||document.body).append(r);setup(r);}
/* CDXC:SessionChat 2026-12-12 DECISION:
   User: disable unavailable inputs and explain why from an info icon at the top right instead of a permanent read-only message. */
function readOnlyInfo(){
  var b=el("button","gx-review-info");b.type="button";
  b.setAttribute("aria-label","Why answers are disabled");
  b.setAttribute("data-gx-tip",window.__gxReadOnlyWhy);
  b.innerHTML='<svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><circle cx="12" cy="12" r="9"/><path d="M12 8h.01M11 12h1v4h1"/></svg>';
  b.addEventListener("click",function(){if(dismissReviewTip)hideTip();else showTip(b);dismissReviewTip=false;});
  document.body.prepend(b);
}
/* A page whose question setup throws keeps its Send button but can't send: say so on the page, on load and on every press, instead of a button that does nothing. */
function setupFailed(root,err){
  if(window.console)console.error("Ghostex page setup failed",err);
  var msg="Can't send from this page: it hit an error ("+(err&&err.message||String(err))+"). Nothing was sent. Type your answers in the chat instead.";
  if(root.__gxRow){root.__gxRow.say("Can't send here",null,msg,true);document.querySelectorAll(".gx-send-button").forEach(function(b){b.addEventListener("click",function(){root.__gxRow.say("Can't send here",null,msg,true);});});return;}
  var status=root.querySelector(".gx-send-status");
  if(!status){var bar=el("div","gx-send");status=el("span","gx-send-status");bar.append(status);root.append(bar);}
  var show=function(){status.classList.add("gx-error");status.textContent=msg;};show();
  document.querySelectorAll(".gx-send-button").forEach(function(b){b.addEventListener("click",function(){show();status.scrollIntoView({block:"nearest"});});});
}
function init(){followPaint();addThemeSwitch();setupTabs();if(window.__gxReadOnly)readOnlyInfo();var root=document.querySelector("gx-questions");if(root){try{setup(root);}catch(e){setupFailed(root,e);}}else if(window.ghostex&&ghostex.awaitsSeen){try{seenFooter();}catch(e){setupFailed(document.querySelector("gx-questions"),e);}}setupExamples();drawSectionNumbers();setupMentions();}
if(document.readyState==="loading")document.addEventListener("DOMContentLoaded",init);else init();
addEventListener("load",followPaint);
})();</script>"#,
);

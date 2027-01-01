//! Settings > General (the page id is still `experience`): the Language row, "How often do you use
//! agents in the terminal?" (`agents_in_terminal` in the settings catalog has the user's words),
//! Text and size, When your computer starts, and in its Power User Flags the window, text and panel
//! rows (CDXC:Settings 2026-12-28 in the settings catalog's layout.rs). The font, size and window
//! rows are drawn by the Interface view (theme/general_page.rs).
//! Leaving Daily asks first, on the row itself, because idle chats that run in a terminal then
//! become native chats.
//!
//! CDXC:Experience 2026-12-27 DECISION:
//! User, on what happens to old terminal chats: "show line in chat transcript saying what happened.
//! we need to confirm with user when toggles this setting that this will happen". And on the row:
//! "this is too big, i want it to be 1 row pls if possible and smaller for the 3 buttons".
use super::super::super::super::native_modal_kit::*;
use super::super::super::catalog::{SettingOption, module, settings_catalog};
use super::super::super::fields::{
    RowCardTone, reset_key, row_card, segmented_field, select_field, settings_section,
    with_row_card,
};
use super::super::super::page::PageBlock;
use super::super::super::palette::SettingsPalette;
use super::super::super::store::SettingsStore;
use super::{GeneralCx, GeneralTab};
use ghostex_settings_catalog::agents_in_terminal::{self, Answer};
use gpui::{AnyElement, Context, Entity, Window};
use serde_json::json;

const SECTION: &str = "experience";

pub(super) fn sections(
    page: &mut GeneralTab,
    g: &GeneralCx,
    window: &mut Window,
    cx: &mut Context<GeneralTab>,
) -> Vec<PageBlock> {
    let mut blocks = Vec::new();
    if g.search.subsection_visible(SECTION) {
        let mut rows = Vec::new();
        rows.extend(language_row(page, g, window, cx));
        rows.extend(time_format_row(g, cx));
        rows.extend(agents_in_terminal_row(page, g, cx));
        blocks.extend(
            settings_section(&g.p, "", None, None, rows)
                .map(|section| PageBlock::section(SECTION, section)),
        );
    }
    let look = page.look_rows.clone().map(|look| {
        look.update(cx, |look, cx| {
            look.general_page_blocks(g.p, g.values.clone(), &g.search, window, cx)
        })
    });
    let (text_size, rare) = look.map_or((None, Vec::new()), |look| (look.text_size, look.rare));
    blocks.extend(text_size);
    blocks.extend(super::computer_startup::computer_startup_section(
        page, g, cx,
    ));
    blocks.extend(rare);
    blocks
}

fn agents_in_terminal_row(
    page: &mut GeneralTab,
    g: &GeneralCx,
    cx: &mut Context<GeneralTab>,
) -> Option<AnyElement> {
    const KEY: &str = agents_in_terminal::KEY;
    if !g.visible(SECTION, KEY) {
        return None;
    }
    let saved = agents_in_terminal::answer(Some(&g.values.string(KEY)));
    let asked = page
        .leaving_agents_in_terminal
        .filter(|_| saved == Answer::Daily);
    let shown = asked.unwrap_or(saved);
    let options: Vec<SettingOption> = Answer::ALL
        .into_iter()
        .map(|answer| SettingOption {
            label: answer.label().to_string(),
            value: answer.id().to_string(),
        })
        .collect();
    let mut spec = g
        .spec(
            KEY,
            agents_in_terminal::QUESTION,
            "Daily shows everything about agents that run in a terminal. Rarely and Sometimes hide it. Terminals themselves always stay.",
        )
        .icon("titlebar/terminal-2.svg");
    if shown == Answer::Sometimes {
        spec = spec.hint(tr_text(agents_in_terminal::SOMETIMES_NOTE));
    }
    let row = segmented_field(
        &g.p,
        KEY,
        spec,
        None,
        &options,
        Some(shown.id()),
        None,
        move |page: &mut GeneralTab, next, _window, cx| {
            let Some(next) = Answer::from_id(&next) else {
                return;
            };
            if saved == Answer::Daily && next != Answer::Daily {
                page.leaving_agents_in_terminal = Some(next);
                cx.notify();
            } else {
                page.leaving_agents_in_terminal = None;
                super::save(page, KEY, json!(next.id()), cx);
            }
        },
        cx,
    );
    let card = asked.map(|answer| {
        row_card(
            "agents-in-terminal-confirm",
            RowCardTone::Warning,
            "Terminal chats become native",
        )
        .body("Chats with Claude, Codex and others that run in a terminal switch to native chats once they are idle. They keep the whole conversation. Terminals you opened stay as they are.")
        .action(NoticeAction::primary(
            "Switch my chats",
            bind_press(cx, move |page: &mut GeneralTab, _window, cx| {
                page.leaving_agents_in_terminal = None;
                super::save(page, KEY, json!(answer.id()), cx);
            }),
        ))
        .action(NoticeAction::secondary(
            "Cancel",
            bind_press(cx, |page: &mut GeneralTab, _window, cx| {
                page.leaving_agents_in_terminal = None;
                cx.notify();
            }),
        ))
        .render(&g.p)
    });
    Some(with_row_card(row, card))
}

/// The Language row: the language of Ghostex's own words, saved at once (it is not one of the
/// switches the preview tries).
///
/// CDXC:Languages 2026-12-03 DECISION:
/// The user picked "A. A Language row in Settings" (Q5830, "settings only"): "First row of Settings > Experience [General since 2026-12-27], and in its search", no prompt that offers the system's language; and "English until you pick one" (Q5831), so the row starts on English whatever the computer's language is. Each language is listed in its own name.
fn language_row(
    page: &mut GeneralTab,
    g: &GeneralCx,
    window: &mut Window,
    cx: &mut Context<GeneralTab>,
) -> Option<AnyElement> {
    const KEY: &str = ghostex_i18n::SETTING_KEY;
    if !g.visible(SECTION, KEY) {
        return None;
    }
    let options = settings_catalog().options(module::SETTINGS, "LANGUAGE_OPTIONS");
    let allowed: Vec<String> = options.iter().map(|option| option.value.clone()).collect();
    let store = page.store.clone();
    let (hint, card) = language_file_status(&g.p, &store, cx);
    let mut spec = g
        .spec(
            KEY,
            "Language",
            "The language of Ghostex's own menus and settings. Chats and what agents write stay as they are.",
        )
        .icon("modals/settings/world.svg");
    if let Some(hint) = hint {
        spec = spec.hint(hint);
    }
    let row = select_field(
        page,
        &g.p,
        KEY,
        spec,
        Some(reset_key::<GeneralTab>(KEY)),
        &options,
        &g.values.choice(KEY, &allowed),
        None,
        |page: &mut GeneralTab, next, _window, cx| super::save(page, KEY, json!(next), cx),
        window,
        cx,
    );
    Some(with_row_card(row, card))
}

/// The Time format row: each choice is the same time written that way (CDXC:TimeFormat 2026-12-31 in
/// packages/i18n/src/clock.rs).
fn time_format_row(g: &GeneralCx, cx: &mut Context<GeneralTab>) -> Option<AnyElement> {
    const KEY: &str = ghostex_i18n::clock::SETTING_KEY;
    if !g.visible(SECTION, KEY) {
        return None;
    }
    let options = settings_catalog().options(module::SETTINGS, "TIME_FORMAT_OPTIONS");
    let allowed: Vec<String> = options.iter().map(|option| option.value.clone()).collect();
    Some(segmented_field(
        &g.p,
        KEY,
        g.spec(
            KEY,
            "Time format",
            "How Ghostex and your agents write the time of day, on all your computers and your phone.",
        )
        .icon("titlebar/clock.svg"),
        Some(reset_key::<GeneralTab>(KEY)),
        &options,
        Some(g.values.choice(KEY, &allowed).as_str()),
        None,
        |page: &mut GeneralTab, next, _window, cx| super::save(page, KEY, json!(next), cx),
        cx,
    ))
}

/// The Language row's file status (gx_store/language_files.rs): the row's hint while the file
/// downloads, an error card inside the row with Try again after it failed.
///
/// CDXC:Languages 2026-12-03 DECISION:
/// The user picked "Language row while downloading: status line": "Downloading Deutsch (220 KB)…"
/// while it downloads, and "Couldn't download Deutsch, so Ghostex stays in English." with a "Try
/// again" button when it failed (offline, or the file did not check out). Since 2026-12-09 the
/// failure is the row's error card, as every error about one setting is (CDXC:Settings 2026-12-09
/// in fields/row_card.rs), with the same words and button. Since 2026-12-10 the body also says why
/// it failed and the raw error sits behind Details (CDXC:Languages 2026-12-10 in
/// packages/gx-protocol/src/download_failure.rs).
fn language_file_status(
    p: &SettingsPalette,
    store: &Entity<SettingsStore>,
    cx: &mut Context<GeneralTab>,
) -> (Option<String>, Option<AnyElement>) {
    use crate::app::gx_store::language_files::{self, LanguageFileStatus};
    let Some(status) = language_files::status() else {
        return (None, None);
    };
    let text = language_files::status_text(&status);
    match &status {
        LanguageFileStatus::Downloading { .. } => (Some(text), None),
        LanguageFileStatus::Failed { error, .. } => {
            let card = row_card(
                "general-language-file-error",
                RowCardTone::Error,
                "Language download failed",
            )
            .body(text)
            .action(NoticeAction::primary(
                "Try again",
                bind_press(cx, |_page: &mut GeneralTab, _window, cx| {
                    language_files::try_again();
                    cx.notify();
                }),
            ))
            .folded_detail(
                store,
                "general-language-file-error",
                Some(error.clone()),
                cx,
            )
            .render(p);
            (None, Some(card))
        }
    }
}

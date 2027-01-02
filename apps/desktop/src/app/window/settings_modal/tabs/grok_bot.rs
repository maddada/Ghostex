//! Settings › Grok Bot: the Grok Bot Integration built-in extension's page. At the top, the switch that
//! turns the extension on or off (`grokBotHidden`); while it is off, that is all the page shows.
//! While it is on and Grok Bot isn't connected, the setup checklist of Q4206 = A: four steps,
//! each ticked off as Ghostex sees it happen (the desktop app found, the bot's first
//! `ghostex grokbot brief`, the webhook connected, the user's yes to "Did the test note show up?"),
//! every one with its fix in plain words. Once connected: notes sent, Send a test note, Change,
//! Copy instructions and Disconnect. Under it, Send to Grok Bot (`grokBotSends`): which notes go.
//!
//! Everything goes through `/api/grokbot` (server/src/grokbot/api.rs), the same calls
//! `ghostex grokbot` makes: the key typed or pasted here goes to gxserver once, which keeps it in
//! its owner-only file; no answer ever carries it back, and this page never shows it again.
//!
//! CDXC:GrokBot 2026-11-19 DECISION:
//! User, after setting it up from the terminal: "the instructions here are good and worked but please add a user experience for this that helps the user go through it without even opening terminal should hold the users hand fully. also we should tell the agent to create the web hook right away from 1st message." Q4206 = A (a checklist that keeps every step in view and ticks each off by itself, so the user can switch to Grok Bot and back), with: "don't put this under integrations put this as a new page in settings below integrations make it an enabled by default extension but allow people to disable this extension with a button at the top of the settings page". The webhook form shows at once rather than after step 2, so someone whose bot already exists isn't held until it runs `brief` again; the test question shows only right after connecting here (or after a No), so a connection made from the terminal opens on the Connected view.
//! SEE-ALSO: packages/settings-catalog/src/pages/grok_bot.rs (the rows Settings search finds), packages/settings-catalog/src/data/official_extensions.rs (the extension), server/src/grokbot/instructions.md (the bot makes the "Ghostex reports" routine in its first reply).
use super::super::super::native_modal_kit::*;
use super::super::catalog::{module, settings_catalog};
use super::super::fields::{
    ButtonVariant, FieldStates, ListItemStatus, Off, RowCardTone, RowSpec, SettingsPage, Wait,
    card_inset, explained, heading_standing, hold_link, keep_answer, last_answer, reset_key,
    row_card, say_unread, segmented_field, setting_row, settings_button, settings_list_item,
    settings_note_row, settings_section, settings_section_unread, settings_text_input, skeleton,
    skeleton_item, switch_control, unread_line, waiting_bar, with_row_card,
};
use super::super::model::SettingsTabId;
use super::super::page::{PageBlock, settings_page};
use super::super::palette::SettingsPalette;
use super::super::rail::{rail_pages, render_no_matches};
use super::super::store::{
    SettingsStore, post_store_message, store_copy_to_clipboard, store_gxserver_rpc,
};
use gpui::{
    AnyElement, AnyView, App, AppContext as _, Context, Entity, IntoElement, ParentElement as _,
    Render, SharedString, Styled as _, Task, Window, div, px,
};
use gpui_component::input::InputState;
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};
use std::time::Duration;

const ENDPOINT: &str = "/api/grokbot";
/// This page's name for [`keep_answer`].
const PAGE: &str = "grokBot";
/// How many rows the last answer brought, for their skeletons (`SettingsStore::skeleton_rows`):
/// the Connected view's, or the checklist's.
const CONNECTED_ROWS: &str = "grokBot/connected";
const STEP_ROWS: &str = "grokBot/steps";
/// The checklist's rows before the bot was heard of.
const ALL_STEP_ROWS: usize = 6;
/// `.settings-page-width grid gap-6 px-5 py-5`: 20px above the first section on top of its own 12px.
const PAGE_TOP_PADDING: f32 = 20.0;
const READ_TIMEOUT: Duration = Duration::from_secs(15);
/// Connect and test wait for Grok Bot's answer (up to 20 seconds) inside the call.
const SEND_TIMEOUT: Duration = Duration::from_secs(45);
/// How often the checklist looks again while it waits for something to happen in Grok Bot.
const REFRESH_EVERY: Duration = Duration::from_secs(3);
const SWITCH_KEY: &str = "grokBotHidden";
/// Which notes go to Grok Bot (CDXC:GrokBot 2026-11-26 in server/src/grokbot/filter.rs).
const SENDS_KEY: &str = "grokBotSends";
/// The line of a list row's detail (fields/row.rs).
const DETAIL_LINE: f32 = 18.2;
const DOWNLOAD_URL: &str = "https://x.ai/bot";
/// The published Ghostex bot, ready to add to Grok Bot.
const TEMPLATE_URL: &str = "https://grok-bot.directory/bots/ghostex";

pub(crate) fn grok_bot_tab_view(
    store: &Entity<SettingsStore>,
    window: &mut Window,
    cx: &mut App,
) -> AnyView {
    cx.new(|cx| GrokBotTab::new(store.clone(), window, cx))
        .into()
}

/// What `/api/grokbot` `setup` answered.
#[derive(Clone, Default)]
struct Setup {
    connected: bool,
    url: String,
    sent: u64,
    last_sent_at: Option<i64>,
    last_error: Option<String>,
    /// `running`, `found`, `missing` or `unknown` (not a Mac).
    app: String,
    app_confirmed: bool,
    brief_seen: bool,
    test_arrived: Option<bool>,
    /// The likely answer, before the real one: what it says is drawn as a skeleton.
    coming: bool,
}

impl Setup {
    fn from_answer(answer: &Value) -> Self {
        Self {
            connected: answer["connected"] == true,
            url: text(answer, "url"),
            sent: answer["sent"].as_u64().unwrap_or_default(),
            last_sent_at: answer["lastSentAt"].as_i64(),
            last_error: answer["lastError"].as_str().map(str::to_string),
            app: text(answer, "app"),
            app_confirmed: answer["appConfirmedAt"].as_i64().is_some(),
            brief_seen: answer["briefSeenAt"].as_i64().is_some(),
            test_arrived: answer["testArrived"].as_bool(),
            coming: false,
        }
    }

    /// What the page may open with the next time: never the address, nor a problem's words, which
    /// can name it.
    fn to_keep(&self) -> Self {
        Self {
            url: String::new(),
            last_error: self.last_error.as_ref().map(|_| String::new()),
            ..self.clone()
        }
    }

    fn app_done(&self) -> bool {
        self.app == "running" || self.app == "found" || self.app_confirmed
    }
}

/// A message under a step: plain (`false`) or the error colour (`true`).
type Note = Option<(bool, String)>;

pub(crate) struct GrokBotTab {
    store: Entity<SettingsStore>,
    fields: FieldStates,
    /// What the last visit knew ([`Setup::to_keep`]) until this one's first read answered; `None`
    /// on the first visit.
    setup: Option<Setup>,
    /// `setup` is this visit's own answer: until then it is only drawn, and its buttons wait.
    fresh: bool,
    wait: Wait,
    read_error: Option<String>,
    url: Entity<InputState>,
    key: Entity<InputState>,
    /// A call to Grok Bot is running (connect, test, disconnect).
    busy: bool,
    connect_note: Note,
    test_note: Note,
    /// Connected from this page just now: ask "Did the test note show up?" before the Connected
    /// view.
    asking_test: bool,
    /// The Connected view's Change opened the webhook form again.
    changing: bool,
    copied: bool,
    /// A `setup` read is on its way; the refresh skips its tick rather than stack another.
    reading: bool,
    /// The section a link or a search result opened the page at, while it isn't drawn yet.
    linked: Option<String>,
    _refresh: Option<Task<()>>,
}

impl SettingsPage for GrokBotTab {
    fn settings_store(&self) -> &Entity<SettingsStore> {
        &self.store
    }

    fn field_states(&mut self) -> &mut FieldStates {
        &mut self.fields
    }
}

impl super::HoldsUnsavedInput for GrokBotTab {
    /// A key or address typed and not connected yet.
    fn holds_unsaved_input(&self, cx: &App) -> bool {
        !self.key.read(cx).value().trim().is_empty()
            || (!self.url.read(cx).value().trim().is_empty() && self.form_open())
    }
}

fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// "3 min ago" for a time in milliseconds since 1970.
fn ago(at_ms: i64) -> String {
    let now = web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or(at_ms);
    let seconds = ((now - at_ms) / 1000).max(0);
    match seconds {
        0..=59 => ghostex_i18n::tr("just now").to_string(),
        60..=3599 => {
            ghostex_i18n::tr_args("{count} min ago", &[("count", &(seconds / 60).to_string())])
        }
        3600..=86_399 => {
            ghostex_i18n::tr_args("{count} h ago", &[("count", &(seconds / 3600).to_string())])
        }
        _ => match seconds / 86_400 {
            1 => ghostex_i18n::tr("1 day ago").to_string(),
            count => ghostex_i18n::tr_args("{count} days ago", &[("count", &count.to_string())]),
        },
    }
}

/// The address without its secret-looking tail: host and path start, and the last four
/// characters (`api2.cursor.sh/automations/webhook/…k3f9`).
fn short_url(url: &str) -> String {
    // Broadcast mode shows only the site: the address is how a note reaches the bot
    // (CDXC:ScreenshotMode 2026-12-16 in app/screenshot_mode.rs).
    let site_only;
    let url = if crate::app::screenshot_mode::screenshot_mode_on() {
        let after_scheme = url.find("://").map(|index| index + 3).unwrap_or(0);
        let site_end = url[after_scheme..]
            .find(['/', '?', '#'])
            .map(|index| after_scheme + index)
            .unwrap_or(url.len());
        site_only = format!("{}/••••••••", &url[..site_end]);
        site_only.as_str()
    } else {
        url
    };
    let bare = url
        .trim_start_matches("https://")
        .trim_start_matches("http://");
    let chars: Vec<char> = bare.chars().collect();
    if chars.len() <= 44 {
        return bare.to_string();
    }
    let head: String = chars[..36].iter().collect();
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("{head}…{tail}")
}

/// What to do when Grok Bot turned the test note down, by the `failure` kind gxserver names.
fn failure_fix(kind: &str, message: &str) -> String {
    match kind {
        "keyRefused" => "Grok Bot refused the key. In the routine, click key again, paste it here and connect again.".to_string(),
        "notFound" => "Grok Bot doesn't know that address: the routine or its webhook was deleted or made again. Ask the bot to make the Ghostex reports routine, then paste its new POST to and key.".to_string(),
        "unreachable" => "Ghostex can't reach Grok Bot. Check this computer is online, then try again.".to_string(),
        "notStarted" => "Grok Bot didn't run the routine. Check Ghostex reports isn't paused in Grok Bot, then try again.".to_string(),
        _ => message.to_string(),
    }
}

/// What's wrong with the two fields before anything is sent, in plain words.
fn check_fields(url: &str, key: &str) -> Result<(), String> {
    let looks_like_address =
        |value: &str| value.starts_with("https://") || value.starts_with("http://");
    if url.is_empty() {
        return Err("Paste the routine's POST to address.".to_string());
    }
    if !looks_like_address(url) {
        return Err(if url.contains(' ') || url.contains('.') {
            "The address must start with https://. In the routine, click POST to and paste it again.".to_string()
        } else {
            "This looks like the key, not the address. In the routine, click POST to and paste that here.".to_string()
        });
    }
    if key.is_empty() {
        return Err("Paste the routine's key.".to_string());
    }
    if looks_like_address(key) {
        return Err(
            "This is the address, not the key. In the routine, click key and paste that here."
                .to_string(),
        );
    }
    Ok(())
}

impl GrokBotTab {
    fn new(store: Entity<SettingsStore>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        let url = cx.new(|cx| InputState::new(window, cx).placeholder("https://… (POST to)"));
        let key = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder(crate::app::window::native_modal_kit::tr_text("Key"))
        });
        let refresh = cx.spawn(async move |page, cx| {
            loop {
                cx.background_executor().timer(REFRESH_EVERY).await;
                let alive = page.update(cx, |page, cx| {
                    // Not while the extension is off (the page shows only its switch) or while
                    // the last read hasn't answered.
                    if page.store.read(cx).active_tab() == SettingsTabId::GrokBot
                        && page.enabled(cx)
                        && !page.reading
                        && page.waiting()
                    {
                        page.read(cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        });
        let mut tab = Self {
            store,
            fields: FieldStates::default(),
            setup: last_answer(PAGE, None, "setup"),
            fresh: false,
            wait: Wait::begin(cx),
            read_error: None,
            url,
            key,
            busy: false,
            connect_note: None,
            test_note: None,
            asking_test: false,
            changing: false,
            copied: false,
            reading: false,
            linked: None,
            _refresh: Some(refresh),
        };
        tab.read(cx);
        tab
    }

    fn enabled(&self, cx: &App) -> bool {
        self.store
            .read(cx)
            .built_in_extension_on(ghostex_settings_catalog::built_in_extensions::GROK_BOT)
    }

    fn set_setup(&mut self, answer: &Value) {
        let setup = Setup::from_answer(answer);
        keep_answer(PAGE, None, "setup", setup.to_keep());
        self.setup = Some(setup);
        self.fresh = true;
    }

    /// The setup part is as high as it stays: it is known, or won't come.
    fn knows_its_height(&self) -> bool {
        self.setup.is_some() || self.read_error.is_some()
    }

    /// A press would act on what isn't known yet, or into a call that is running.
    fn holds_presses(&self, cx: &App) -> Off {
        (self.wait)
            .off(self.fresh, self.read_error.is_some(), cx)
            .or(self.busy)
    }

    /// Something on the checklist can still tick off by itself (the app, the bot's first brief).
    fn waiting(&self) -> bool {
        !self.busy
            && self
                .setup
                .as_ref()
                .is_some_and(|setup| !setup.connected && (!setup.app_done() || !setup.brief_seen))
    }

    /// The webhook form is showing: not connected yet, or Change was pressed.
    fn form_open(&self) -> bool {
        self.changing || self.setup.as_ref().is_some_and(|setup| !setup.connected)
    }

    fn call(
        &mut self,
        params: Value,
        timeout: Duration,
        reply: impl FnOnce(&mut Self, Result<Value, String>, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let page = cx.entity().downgrade();
        store_gxserver_rpc(
            &self.store,
            ENDPOINT,
            params,
            timeout,
            move |result, cx| {
                let _ = page.update(cx, |page, cx| {
                    reply(page, result, cx);
                    cx.notify();
                });
            },
            cx,
        );
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        self.reading = true;
        self.call(
            json!({ "op": "setup" }),
            READ_TIMEOUT,
            |page, result, _cx| match result {
                Ok(answer) => {
                    page.reading = false;
                    page.read_error = None;
                    page.set_setup(&answer);
                }
                Err(error) => {
                    page.reading = false;
                    page.read_error = Some(error);
                }
            },
            cx,
        );
    }

    fn set_enabled(&mut self, on: bool, cx: &mut Context<Self>) {
        self.store.update(cx, |store, cx| {
            store.update_setting(SWITCH_KEY, json!(!on), cx)
        });
        self.read(cx);
    }

    fn copy_instructions(&mut self, cx: &mut Context<Self>) {
        self.call(
            json!({ "op": "instructions" }),
            READ_TIMEOUT,
            |page, result, cx| match result {
                Ok(answer) => {
                    store_copy_to_clipboard(&page.store, text(&answer, "text"), cx);
                    page.copied = true;
                    cx.spawn(async move |page, cx| {
                        cx.background_executor().timer(Duration::from_secs(2)).await;
                        let _ = page.update(cx, |page, cx| {
                            page.copied = false;
                            cx.notify();
                        });
                    })
                    .detach();
                }
                Err(error) => page.read_error = Some(error),
            },
            cx,
        );
    }

    fn open_url(&self, url: &str, cx: &mut App) {
        post_store_message(
            &self.store,
            json!({ "type": "openExternalUrl", "url": url }),
            cx,
        );
    }

    fn open_grok_bot(&mut self, cx: &mut Context<Self>) {
        self.call(
            json!({ "op": "openApp" }),
            READ_TIMEOUT,
            |page, result, _cx| {
                if let Err(error) = result {
                    page.read_error = Some(error);
                }
            },
            cx,
        );
    }

    fn confirm_app(&mut self, cx: &mut Context<Self>) {
        self.call(
            json!({ "op": "confirmApp" }),
            READ_TIMEOUT,
            |page, _result, cx| page.read(cx),
            cx,
        );
    }

    /// Fills `field` from the clipboard (read off the UI thread).
    fn paste_into(
        &mut self,
        field: Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let read = cx.read_from_clipboard_async();
        let window_handle = window.window_handle();
        cx.spawn(async move |_page, cx| {
            let Ok(Some(item)) = read.await else {
                return;
            };
            let Some(text) = item.text() else {
                return;
            };
            let text = text.trim().to_string();
            let _ = window_handle.update(cx, |_, window, cx| {
                field.update(cx, |input, cx| input.set_value(text, window, cx));
            });
        })
        .detach();
    }

    fn connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let url = self.url.read(cx).value().trim().to_string();
        let key = self.key.read(cx).value().trim().to_string();
        if let Err(problem) = check_fields(&url, &key) {
            self.connect_note = Some((true, problem));
            cx.notify();
            return;
        }
        self.busy = true;
        self.connect_note = Some((false, "Connecting and sending the test note…".to_string()));
        let (url_field, key_field) = (self.url.clone(), self.key.clone());
        let window_handle = window.window_handle();
        self.call(
            json!({ "op": "connect", "url": url, "key": key }),
            SEND_TIMEOUT,
            move |page, result, cx| {
                page.busy = false;
                match result {
                    Ok(answer) => {
                        // The key leaves the field as soon as gxserver has it.
                        let _ = window_handle.update(cx, |_, window, cx| {
                            key_field.update(cx, |input, cx| input.set_value("", window, cx));
                            url_field.update(cx, |input, cx| input.set_value("", window, cx));
                        });
                        page.set_setup(&answer);
                        page.changing = false;
                        page.asking_test = true;
                        page.connect_note = None;
                        page.test_note = (answer["tested"] == false).then(|| {
                            (
                                true,
                                failure_fix(
                                    answer["failure"].as_str().unwrap_or_default(),
                                    answer["message"].as_str().unwrap_or_default(),
                                ),
                            )
                        });
                        page.read(cx);
                    }
                    Err(error) => page.connect_note = Some((true, error)),
                }
            },
            cx,
        );
        cx.notify();
    }

    fn send_test(&mut self, cx: &mut Context<Self>) {
        self.busy = true;
        self.test_note = Some((false, "Sending the test note…".to_string()));
        self.call(
            json!({ "op": "test" }),
            SEND_TIMEOUT,
            |page, result, cx| {
                page.busy = false;
                page.test_note = Some(match result {
                    Ok(answer) if answer["sent"] == true => (
                        false,
                        "Grok Bot took it. Look for it in the Ghostex bot's chat.".to_string(),
                    ),
                    Ok(answer) => (
                        true,
                        failure_fix(
                            answer["failure"].as_str().unwrap_or_default(),
                            answer["message"].as_str().unwrap_or_default(),
                        ),
                    ),
                    Err(error) => (true, error),
                });
                page.read(cx);
            },
            cx,
        );
        cx.notify();
    }

    fn answer_test(&mut self, arrived: bool, cx: &mut Context<Self>) {
        if arrived {
            self.asking_test = false;
            self.test_note = None;
        }
        self.call(
            json!({ "op": "confirmTest", "arrived": arrived }),
            READ_TIMEOUT,
            |page, _result, cx| page.read(cx),
            cx,
        );
        cx.notify();
    }

    fn disconnect(&mut self, cx: &mut Context<Self>) {
        self.busy = true;
        self.call(
            json!({ "op": "disconnect" }),
            READ_TIMEOUT,
            |page, result, cx| {
                page.busy = false;
                page.asking_test = false;
                page.changing = false;
                page.test_note = None;
                if let Err(error) = result {
                    page.read_error = Some(error);
                }
                page.read(cx);
            },
            cx,
        );
        cx.notify();
    }

    fn note_line(p: &SettingsPalette, note: &Note) -> Option<AnyElement> {
        note.as_ref().map(|(bad, words)| {
            div()
                .text_size(px(12.5))
                .text_color(hsla(if *bad { p.destructive } else { p.muted }))
                .child(crate::app::screenshot_mode::masked_string(
                    ghostex_i18n::tr_sent(words),
                ))
                .into_any_element()
        })
    }

    fn detail(words: impl Into<SharedString>) -> Option<AnyElement> {
        Some(
            div()
                .child(crate::app::window::native_modal_kit::tr_text(words))
                .into_any_element(),
        )
    }

    fn switch_row(&mut self, p: &SettingsPalette, on: bool, cx: &mut Context<Self>) -> AnyElement {
        // The page's own words: the catalog row is "Turn off Grok Bot Integration" (the key is
        // `…Hidden`), which reads backwards beside a switch that is on when the extension is.
        let title = "Grok Bot Integration".to_string();
        let subtitle = "Control your agents from a \"Ghostex\" bot in Grok Bot on your phone, and get their notes there.".to_string();
        let control = switch_control(
            p,
            "grok-bot-switch",
            title.clone(),
            on,
            false,
            None,
            |page: &mut Self, next, _window, cx| page.set_enabled(next, cx),
            cx,
        )
        .into_any_element();
        setting_row(
            p,
            SWITCH_KEY,
            RowSpec::new(title).description(subtitle),
            None,
            control,
            cx,
        )
    }

    /// Send to Grok Bot: Asks only, Asks and blockers (the default) or Everything, with what the
    /// chosen one sends in its description, as Settings > Shared Chats's choices say theirs.
    fn sends_row(&mut self, p: &SettingsPalette, cx: &mut Context<Self>) -> AnyElement {
        let values = self.store.read(cx).values();
        let options = settings_catalog().options(module::SETTINGS, "GROK_BOT_SENDS_OPTIONS");
        let allowed: Vec<String> = options.iter().map(|option| option.value.clone()).collect();
        let value = values.choice(SENDS_KEY, &allowed);
        let what = match value.as_str() {
            "asks" => {
                "Only questions and approvals that need your answer. Blockers and finished work stay in Ghostex: the agent's chat, Needs you and the Work panel."
            }
            "everything" => {
                "Every note, finished work included: one line when an agent finishes a task."
            }
            _ => {
                "Questions, approvals and blockers only you can clear. Finished work stays in Ghostex: the agent's chat, Needs you and the Work panel."
            }
        };
        let spec = RowSpec::new("Send to Grok Bot")
            .description(format!(
                "{} {}",
                ghostex_i18n::tr(what),
                ghostex_i18n::tr("Notes sent within a minute of each other arrive as one summary.")
            ))
            .keyed(&values, SENDS_KEY)
            .marker_after_label();
        segmented_field(
            p,
            SENDS_KEY,
            spec,
            Some(reset_key::<Self>(SENDS_KEY)),
            &options,
            Some(value.as_str()),
            None,
            |page: &mut Self, next, _window, cx| {
                page.store.update(cx, |store, cx| {
                    store.update_setting(SENDS_KEY, json!(next), cx)
                });
            },
            cx,
        )
    }

    /// The webhook form: POST to and key, each with Paste, and Connect.
    fn webhook_form(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let label = |words: &'static str| {
            div()
                .text_size(px(12.0))
                .text_color(hsla(p.muted))
                .child(crate::app::window::native_modal_kit::tr_text(words))
        };
        let field = |page: &mut Self,
                     input: Entity<InputState>,
                     id: &'static str,
                     window: &mut Window,
                     cx: &mut Context<Self>| {
            let target = input.clone();
            h_flex()
                .w_full()
                .gap(px(8.0))
                .items_center()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(settings_text_input(p, &input, None, false, window, cx)),
                )
                .child(settings_button(
                    p,
                    id,
                    "Paste",
                    None,
                    ButtonVariant::Outline,
                    page.busy,
                    None,
                    move |page: &mut Self, window, cx| page.paste_into(target.clone(), window, cx),
                    cx,
                ))
        };
        let url_row = field(self, self.url.clone(), "grok-bot-paste-url", window, cx);
        let key_row = field(self, self.key.clone(), "grok-bot-paste-key", window, cx);
        let mut buttons = h_flex().gap(px(8.0)).child(settings_button(
            p,
            "grok-bot-connect",
            "Connect and send a test note",
            None,
            ButtonVariant::Default,
            self.holds_presses(cx),
            None,
            |page: &mut Self, window, cx| page.connect(window, cx),
            cx,
        ));
        if self.changing {
            buttons = buttons.child(settings_button(
                p,
                "grok-bot-change-cancel",
                "Cancel",
                None,
                ButtonVariant::Outline,
                self.busy,
                None,
                |page: &mut Self, _window, cx| {
                    page.changing = false;
                    page.connect_note = None;
                    cx.notify();
                },
                cx,
            ));
        }
        v_flex()
            .w_full()
            .gap(px(6.0))
            .child(label("POST to"))
            .child(url_row)
            .child(label("key"))
            .child(key_row)
            .child(
                div()
                    .text_size(px(12.5))
                    .text_color(hsla(p.muted))
                    .child(ghostex_i18n::tr("Click POST to and paste it in the first box, then key in the second (the header field works too). Ghostex keeps the key in a private file and never shows it again.")),
            )
            .child(div().h(px(4.0)))
            .child(buttons)
            .children(Self::note_line(p, &self.connect_note))
            .into_any_element()
    }

    /// The checklist: one row a step, the next step's detail under it.
    fn checklist(
        &mut self,
        p: &SettingsPalette,
        setup: &Setup,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows = Vec::new();
        let busy = self.holds_presses(cx);

        // 1. The desktop app.
        let (status, detail, controls) = match setup.app.as_str() {
            "running" => (ListItemStatus::Success, "Running on this computer".to_string(), None),
            "found" => (
                ListItemStatus::Warning,
                "Installed but not running. Open it, sign in and leave it running: the bot reaches this computer through it.".to_string(),
                Some(settings_button(p, "grok-bot-open-app", "Open Grok Bot", None, ButtonVariant::Outline, busy, None, |page: &mut Self, _window, cx| page.open_grok_bot(cx), cx)),
            ),
            _ if setup.app_confirmed => (ListItemStatus::Success, "Installed".to_string(), None),
            "missing" => (
                ListItemStatus::Neutral,
                "Not found on this computer. Download it, sign in and leave it running; Ghostex looks again by itself.".to_string(),
                Some(settings_button(p, "grok-bot-download", "Download Grok Bot", None, ButtonVariant::Outline, false, None, |page: &mut Self, _window, cx| page.open_url(DOWNLOAD_URL, cx), cx)),
            ),
            _ => (
                ListItemStatus::Neutral,
                "Download it, sign in and leave it running, then say it's installed.".to_string(),
                Some(
                    h_flex()
                        .gap(px(8.0))
                        .child(settings_button(p, "grok-bot-download", "Download", None, ButtonVariant::Outline, false, None, |page: &mut Self, _window, cx| page.open_url(DOWNLOAD_URL, cx), cx))
                        .child(settings_button(p, "grok-bot-app-installed", "It's installed", None, ButtonVariant::Outline, busy, None, |page: &mut Self, _window, cx| page.confirm_app(cx), cx))
                        .into_any_element(),
                ),
            ),
        };
        let coming = |width: f32| Some(waiting_bar(p, width, DETAIL_LINE).into_any_element());
        let (detail, controls) = if setup.coming {
            let controls = controls.map(|controls| skeleton(p, controls).into_any_element());
            (coming(440.0), controls)
        } else {
            (Self::detail(detail), controls)
        };
        rows.push(settings_list_item(
            p,
            Some(status),
            None,
            "1. Grok Bot desktop app",
            detail,
            controls,
        ));

        // 2. The bot.
        let copy_label = if self.copied {
            "Copied"
        } else {
            "Copy instructions"
        };
        if setup.brief_seen {
            rows.push(settings_list_item(
                p,
                Some(ListItemStatus::Success),
                None,
                "2. Add the Ghostex bot",
                if setup.coming {
                    coming(170.0)
                } else {
                    Self::detail("The bot reached this computer")
                },
                None,
            ));
        } else {
            // CDXC:GrokBot 2026-11-19 DECISION: User: "Please add the link to the Ghostex Grok Bot template into the page", then "actually this is even better link" (grok-bot.directory). Adding the published Ghostex bot is step 2's main way; Copy instructions stays for building your own.
            let mut buttons = h_flex().flex_wrap().gap(px(8.0)).child(settings_button(
                p,
                "grok-bot-add-template",
                "Add the Ghostex bot to Grok Bot",
                Some("modals/settings/external-link.svg"),
                ButtonVariant::Default,
                false,
                None,
                |page: &mut Self, _window, cx| page.open_url(TEMPLATE_URL, cx),
                cx,
            ));
            if setup.app == "running" || setup.app == "found" {
                buttons = buttons.child(settings_button(
                    p,
                    "grok-bot-open-app-2",
                    "Open Grok Bot",
                    None,
                    ButtonVariant::Outline,
                    busy,
                    None,
                    |page: &mut Self, _window, cx| page.open_grok_bot(cx),
                    cx,
                ));
            }
            let own = h_flex()
                .flex_wrap()
                .gap(px(8.0))
                .items_center()
                .child(
                    div()
                        .flex_1()
                        .flex_basis(px(150.0))
                        .min_w_0()
                        .text_size(px(12.5))
                        .text_color(hsla(p.muted))
                        .child(ghostex_i18n::tr("Building your own instead? Make a new bot named Ghostex and paste these instructions.")),
                )
                .child(settings_button(
                    p,
                    "grok-bot-copy-instructions",
                    copy_label,
                    Some("modals/settings/copy.svg"),
                    ButtonVariant::Outline,
                    false,
                    None,
                    |page: &mut Self, _window, cx| page.copy_instructions(cx),
                    cx,
                ));
            rows.push(settings_list_item(
                p,
                Some(ListItemStatus::Neutral),
                None,
                "2. Add the Ghostex bot",
                if setup.coming {
                    coming(170.0)
                } else {
                    Self::detail("Waiting for the bot's first command…")
                },
                None,
            ));
            rows.push(card_inset(
                v_flex()
                    .w_full()
                    .gap(px(8.0))
                    .child(div().text_size(px(13.0)).child(ghostex_i18n::tr("Add the ready-made Ghostex bot to Grok Bot, then send it any message: it makes its Ghostex reports routine and asks to run ghostex grokbot brief on this computer. Choose Allow once.")))
                    .child(buttons)
                    .child(own)
                    .child(div().text_size(px(12.5)).text_color(hsla(p.muted)).child(ghostex_i18n::tr("Nothing happening? In Grok Bot, Settings > Computer > Execution on this computer must be Ask every time (not Never allow)."))),
            ));
        }

        // 3. The webhook.
        rows.push(settings_list_item(
            p,
            Some(ListItemStatus::Neutral),
            None,
            "3. Paste the webhook",
            Self::detail(
                "In Grok Bot, open Routines > Ghostex reports and copy each field under Webhook",
            ),
            None,
        ));
        rows.push(card_inset(self.webhook_form(p, window, cx)));

        // 4. The test note, once connected.
        rows.push(settings_list_item(
            p,
            Some(ListItemStatus::Neutral),
            None,
            explained(
                p,
                "grok-bot-test-note",
                "4. Check the test note",
                "Ghostex sends the bot a test note when it connects.",
            ),
            None,
            None,
        ));
        rows
    }

    /// Right after connecting here (or after a No): did the test note arrive?
    fn test_question(&mut self, p: &SettingsPalette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let busy = self.holds_presses(cx);
        let mut rows = vec![
            settings_list_item(
                p,
                Some(ListItemStatus::Success),
                None,
                "1. Grok Bot desktop app",
                Self::detail("Done"),
                None,
            ),
            settings_list_item(
                p,
                Some(ListItemStatus::Success),
                None,
                "2. Add the Ghostex bot",
                Self::detail("Done"),
                None,
            ),
            settings_list_item(
                p,
                Some(ListItemStatus::Success),
                None,
                "3. Paste the webhook",
                Self::detail("Connected; the key is saved"),
                None,
            ),
        ];
        let said_no = self
            .setup
            .as_ref()
            .is_some_and(|setup| setup.test_arrived == Some(false));
        let failed = self.test_note.as_ref().is_some_and(|(bad, _)| *bad);
        if said_no || failed {
            // The fix is a warning card inside step 4's row, with its buttons.
            let row = settings_list_item(
                p,
                Some(ListItemStatus::Warning),
                None,
                explained(
                    p,
                    "grok-bot-test-note",
                    "4. Check the test note",
                    "Ghostex sends the bot a test note when it connects.",
                ),
                None,
                None,
            );
            let (title, body) = if failed {
                (
                    "Test note didn't go through",
                    self.test_note
                        .as_ref()
                        .map(|(_, words)| words.clone())
                        .unwrap_or_default(),
                )
            } else {
                (
                    "Test note didn't show up",
                    "Check that Ghostex reports isn't paused in Grok Bot and that you're looking at the Ghostex bot's chat, then send it again.".to_string(),
                )
            };
            // A resend's progress ("Sending the test note…", "Grok Bot took it…").
            let progress = self
                .test_note
                .as_ref()
                .filter(|(bad, _)| !*bad)
                .map(|(_, words)| words.clone());
            let card = row_card("grok-bot-test-note", RowCardTone::Warning, title)
                .body(body)
                .detail(progress)
                .action(NoticeAction::primary(
                    "Yes, it's there",
                    bind_press(cx, |page: &mut Self, _window, cx| {
                        if !page.holds_presses(cx).locked() {
                            page.answer_test(true, cx);
                        }
                    }),
                ))
                .action(
                    NoticeAction::secondary(
                        "Send it again",
                        bind_press(cx, |page: &mut Self, _window, cx| {
                            if !page.holds_presses(cx).locked() {
                                page.send_test(cx);
                            }
                        }),
                    )
                    .busy(self.busy),
                )
                .render(p);
            rows.push(with_row_card(row, Some(card)));
        } else {
            rows.push(settings_list_item(
                p,
                Some(ListItemStatus::Neutral),
                None,
                "4. Check the test note",
                Self::detail("Did \"Ghostex is connected\" show up in the Ghostex bot's chat?"),
                None,
            ));
            let body = v_flex()
                .w_full()
                .gap(px(8.0))
                .children(Self::note_line(p, &self.test_note));
            let buttons = h_flex()
                .gap(px(8.0))
                .child(settings_button(
                    p,
                    "grok-bot-test-yes",
                    "Yes, it's there",
                    None,
                    ButtonVariant::Default,
                    busy,
                    None,
                    |page: &mut Self, _window, cx| page.answer_test(true, cx),
                    cx,
                ))
                .child(settings_button(
                    p,
                    "grok-bot-test-no",
                    "No",
                    None,
                    ButtonVariant::Outline,
                    busy,
                    None,
                    |page: &mut Self, _window, cx| page.answer_test(false, cx),
                    cx,
                ));
            rows.push(card_inset(body.child(buttons)));
        }
        // Never a dead end: a wrong address or key is fixed here too, or the connection dropped.
        rows.push(settings_list_item(
            p,
            None,
            None,
            explained(
                p,
                "grok-bot-wrong-key",
                "Wrong address or key?",
                "Paste the routine's POST to and key again, or disconnect and start over.",
            ),
            None,
            (!self.changing).then(|| {
                h_flex()
                    .gap(px(8.0))
                    .child(settings_button(
                        p,
                        "grok-bot-test-change",
                        "Change",
                        None,
                        ButtonVariant::Outline,
                        busy,
                        None,
                        |page: &mut Self, _window, cx| {
                            page.changing = true;
                            page.connect_note = None;
                            cx.notify();
                        },
                        cx,
                    ))
                    .child(settings_button(
                        p,
                        "grok-bot-test-disconnect",
                        "Disconnect",
                        None,
                        ButtonVariant::Destructive,
                        busy,
                        None,
                        |page: &mut Self, _window, cx| page.disconnect(cx),
                        cx,
                    ))
                    .into_any_element()
            }),
        ));
        rows
    }

    /// Connected: notes sent, the webhook, the instructions and Disconnect.
    fn connected_rows(
        &mut self,
        p: &SettingsPalette,
        setup: &Setup,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let busy = self.holds_presses(cx);
        let mut rows = Vec::new();
        let sent = match setup.last_sent_at {
            Some(at) => {
                if setup.sent == 1 {
                    ghostex_i18n::tr_args("1 note sent · last one {ago}", &[("ago", &ago(at))])
                } else {
                    ghostex_i18n::tr_args(
                        "{count} notes sent · last one {ago}",
                        &[("count", &setup.sent.to_string()), ("ago", &ago(at))],
                    )
                }
            }
            None => ghostex_i18n::tr("No note sent yet").to_string(),
        };
        let (status, detail) = match &setup.last_error {
            // From the last visit, which keeps only that there was one.
            Some(error) if error.is_empty() => (ListItemStatus::Warning, sent),
            Some(error) => (
                ListItemStatus::Warning,
                // The problem's text may name an address or a key.
                crate::app::screenshot_mode::masked_string(format!(
                    "{sent} · {}",
                    ghostex_i18n::tr_args("Last problem: {error}", &[("error", error)])
                )),
            ),
            None => (ListItemStatus::Success, sent),
        };
        rows.push(settings_list_item(
            p,
            Some(status),
            None,
            "Connected",
            Some(
                v_flex()
                    .gap(px(4.0))
                    .child(detail)
                    .children(Self::note_line(p, &self.test_note))
                    .into_any_element(),
            ),
            Some(settings_button(
                p,
                "grok-bot-send-test",
                "Send a test note",
                None,
                ButtonVariant::Outline,
                busy,
                None,
                |page: &mut Self, _window, cx| page.send_test(cx),
                cx,
            )),
        ));
        rows.push(settings_list_item(
            p,
            None,
            None,
            "Webhook",
            if setup.url.is_empty() {
                Some(waiting_bar(p, 260.0, DETAIL_LINE).into_any_element())
            } else {
                Self::detail(ghostex_i18n::tr_args(
                    "{short_url} · key saved",
                    &[("short_url", &short_url(&setup.url))],
                ))
            },
            (!self.changing).then(|| {
                settings_button(
                    p,
                    "grok-bot-change",
                    "Change",
                    None,
                    ButtonVariant::Outline,
                    busy,
                    None,
                    |page: &mut Self, _window, cx| {
                        page.changing = true;
                        page.connect_note = None;
                        cx.notify();
                    },
                    cx,
                )
            }),
        ));
        if self.changing {
            rows.push(card_inset(self.webhook_form(p, window, cx)));
        }
        let copy_label = if self.copied { "Copied" } else { "Copy" };
        rows.push(settings_list_item(
            p,
            None,
            None,
            explained(
                p,
                "grok-bot-instructions",
                "Bot instructions",
                "Paste these into the Ghostex bot again when a Ghostex update changes them.",
            ),
            None,
            Some(settings_button(
                p,
                "grok-bot-copy",
                copy_label,
                Some("modals/settings/copy.svg"),
                ButtonVariant::Outline,
                false,
                None,
                |page: &mut Self, _window, cx| page.copy_instructions(cx),
                cx,
            )),
        ));
        rows.push(settings_list_item(
            p,
            None,
            None,
            "Disconnect",
            Self::detail("Forgets the address and key. In Grok Bot, also delete the routine and set Execution on this computer to Never allow."),
            Some(settings_button(p, "grok-bot-disconnect", "Disconnect", None, ButtonVariant::Destructive, busy, None, |page: &mut Self, _window, cx| page.disconnect(cx), cx)),
        ));
        rows
    }
}

/// The setup part while it is still to come.
impl GrokBotTab {
    /// Keeps how many rows the part has, for the next visit's skeletons.
    fn remember_rows(&self, connected: usize, steps: usize, cx: &mut Context<Self>) {
        self.store.update(cx, |store, cx| {
            store.remember_rows(CONNECTED_ROWS, connected, cx);
            store.remember_rows(STEP_ROWS, steps, cx);
        });
    }

    /// The rows that stood there the last time, and else a new computer's checklist: what is the same
    /// for every answer stands already, the rest is a skeleton. Also says whether they are the
    /// Connected view's.
    fn coming_rows(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (bool, Vec<AnyElement>) {
        let store = self.store.read(cx);
        let known = usize::from(store.set_up_here(SettingsTabId::GrokBot));
        let connected = store.skeleton_rows(CONNECTED_ROWS, known) > 0;
        let all_steps = store.skeleton_rows(STEP_ROWS, ALL_STEP_ROWS) >= ALL_STEP_ROWS;
        let mut likely = Setup::from_answer(&json!({ "connected": connected, "app": "missing" }));
        likely.brief_seen = !all_steps;
        likely.coming = true;
        if !connected {
            return (false, self.checklist(p, &likely, window, cx));
        }
        let mut rows = self.connected_rows(p, &likely, window, cx).into_iter();
        // Only the answer says that it is connected, and what was sent.
        let state = rows
            .next()
            .map(|row| skeleton_item(p, 0, true, true, row).into_any_element());
        (true, state.into_iter().chain(rows).collect())
    }
}

impl Render for GrokBotTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (p, search, matching) = {
            let store = self.store.read(cx);
            let matching: Vec<SettingsTabId> = if store.is_searching() {
                rail_pages(store).into_iter().map(|page| page.tab).collect()
            } else {
                Vec::new()
            };
            (
                store.palette(),
                store.tab_search(SettingsTabId::GrokBot),
                matching,
            )
        };
        let on = self.enabled(cx);
        if let Some(error) = self.read_error.clone().filter(|_| on) {
            let line = unread_line(
                &p,
                "grok-bot-unread",
                &error,
                self.reading,
                |page: &mut Self, _window, cx| {
                    page.read(cx);
                    cx.notify();
                },
                cx,
            );
            say_unread(line, cx);
        }
        let mut blocks = Vec::new();
        // Off, the switch is the whole page, so it shows even when a search doesn't match it.
        if !on || search.row_visible("switch", SWITCH_KEY) {
            let switch = self.switch_row(&p, on, cx);
            let mut rows = vec![switch];
            if !on {
                rows.push(settings_note_row(&p, "Off: Ghostex sends nothing to Grok Bot and doesn't tell agents about it. This pauses notes only: the bot can still run ghostex commands on this computer through the Grok Bot desktop app until you set Execution on this computer to Never allow in Grok Bot (Settings > Computer)."));
            }
            if let Some(section) = settings_section(&p, "", None, None, rows) {
                let mut block = PageBlock::section("switch", section);
                block.margin_top += PAGE_TOP_PADDING;
                blocks.push(block);
            }
        }
        if on {
            let setup = self.setup.clone();
            let known = self.knows_its_height();
            let tracker = (self.store).update(cx, |store, _| store.tracker(SettingsTabId::GrokBot));
            hold_link(&tracker, &mut self.linked, known);
            let mut rows = Vec::new();
            let mut title = "Set up";
            let mut about: Option<SharedString> = None;
            let mut beside = None;
            const ABOUT: &str =
                "Control your agents from Grok Bot on your phone, and get their notes there.";
            let step_line = |step: usize| {
                let step = step.to_string();
                let words = [("n", step.as_str()), ("total", "4")];
                heading_standing(&p, ghostex_i18n::tr_args("Step {n} of {total}", &words))
            };
            match &setup {
                None => {
                    let connected;
                    (connected, rows) = self.coming_rows(&p, window, cx);
                    if connected {
                        title = "Connection";
                    } else if !p.narrow {
                        about = Some(ABOUT.into());
                        // Which step it is comes with the answer.
                        beside = Some(waiting_bar(&p, 70.0, 18.85).into_any_element());
                    }
                }
                Some(setup)
                    if setup.connected
                        && (self.asking_test || setup.test_arrived == Some(false)) =>
                {
                    beside = Some(step_line(4));
                    rows = self.test_question(&p, cx);
                    if self.changing {
                        rows.push(card_inset(self.webhook_form(&p, window, cx)));
                    }
                }
                Some(setup) if setup.connected => {
                    title = "Connection";
                    rows = self.connected_rows(&p, setup, window, cx);
                    self.remember_rows(rows.len(), 0, cx);
                }
                Some(setup) => {
                    let step = if !setup.app_done() {
                        1
                    } else if !setup.brief_seen {
                        2
                    } else {
                        3
                    };
                    about = Some(ABOUT.into());
                    beside = Some(step_line(step));
                    rows = self.checklist(&p, setup, window, cx);
                    self.remember_rows(0, rows.len(), cx);
                }
            }
            let section_id = if title == "Connection" {
                "connection"
            } else {
                "setup"
            };
            // The checklist and the Connected view are one area in two states: a search that
            // finds any of their rows shows the one this page draws now, so a match never opens
            // an empty page. While the extension is off its `settingKeys` keep them out of search.
            let shown = search.row_visible("connection", "grokBotConnection")
                || [
                    "grokBotDesktopApp",
                    "grokBotMakeBot",
                    "grokBotWebhook",
                    "grokBotTestNote",
                ]
                .iter()
                .any(|key| search.row_visible("setup", key));
            if shown
                && let Some(section) = settings_section_unread(&p, title, about, beside, None, rows)
            {
                blocks.push(PageBlock::section(section_id, section));
            }
            if search.row_visible("notes", SENDS_KEY) {
                let rows = vec![self.sends_row(&p, cx)];
                if let Some(section) = settings_section(&p, "Notes", None, None, rows) {
                    blocks.push(PageBlock::section("notes", section));
                }
            }
        }
        if search.tab.is_searching && !search.tab.has_visible() {
            let store = self.store.clone();
            blocks.push(PageBlock::plain(render_no_matches(
                &p,
                SettingsTabId::GrokBot,
                &matching,
                move |tab, _window, cx| store.update(cx, |store, cx| store.set_active_tab(tab, cx)),
            )));
        }
        settings_page(&self.store, SettingsTabId::GrokBot, &p, blocks, cx)
    }
}

#[cfg(all(test, feature = "modal-demo-snapshot"))]
mod tests {
    use super::super::sync::tests::{Host, settings};
    use super::*;
    use gpui::TestAppContext;
    use std::cell::RefCell;
    use std::rc::Rc;

    const ADDRESS: &str = "https://api2.example.com/automations/webhook/made-up-k3f9";

    fn open(store: &Entity<SettingsStore>, cx: &mut TestAppContext) -> Entity<GrokBotTab> {
        let store = store.clone();
        let window = cx.add_window(move |window, cx| GrokBotTab::new(store, window, cx));
        window.root(cx).unwrap()
    }

    fn answer(host: &Rc<RefCell<Host>>, result: Result<Value, String>, cx: &mut TestAppContext) {
        let (path, reply) = host.borrow_mut().asked.remove(0);
        assert_eq!(path, ENDPOINT);
        cx.update(|cx| reply(result, cx));
    }

    fn connected() -> Value {
        json!({
            "connected": true, "url": ADDRESS, "sent": 14, "app": "running",
            "lastError": format!("The call to Grok Bot failed ({ADDRESS})."),
        })
    }

    #[gpui::test]
    fn opened_again_it_stands_and_waits_for_its_own_answer(cx: &mut TestAppContext) {
        cx.update(gpui_component::init);
        let (store, host) = settings(cx);
        let first = open(&store, cx);
        first.read_with(cx, |page, cx| {
            assert!(!page.knows_its_height() && page.holds_presses(cx).locked());
        });
        answer(&host, Ok(connected()), cx);
        first.read_with(cx, |page, cx| {
            assert_eq!(page.setup.as_ref().unwrap().url, ADDRESS);
            assert!(page.knows_its_height() && !page.holds_presses(cx).locked());
        });

        let again = open(&store, cx);
        again.read_with(cx, |page, cx| {
            let setup = page.setup.as_ref().unwrap();
            assert_eq!((setup.connected, setup.sent), (true, 14));
            // The address and what may name it are not kept.
            assert_eq!(setup.url, "");
            assert_eq!(setup.last_error.as_deref(), Some(""));
            assert!(page.knows_its_height() && page.holds_presses(cx).locked());
        });
        answer(&host, Err("no answer".to_string()), cx);
        again.read_with(cx, |page, cx| {
            assert!(page.setup.is_some() && page.holds_presses(cx).locked());
        });
        again.update(cx, |page, cx| page.read(cx));
        answer(
            &host,
            Ok(json!({ "connected": false, "app": "missing" })),
            cx,
        );
        again.read_with(cx, |page, cx| {
            assert!(!page.setup.as_ref().unwrap().connected && !page.holds_presses(cx).locked());
        });
    }

    #[gpui::test]
    fn a_first_read_that_fails_does_not_hide_the_rest(cx: &mut TestAppContext) {
        cx.update(gpui_component::init);
        let (store, host) = settings(cx);
        let page = open(&store, cx);
        answer(&host, Err("no answer".to_string()), cx);
        page.read_with(cx, |page, _| {
            assert!(page.knows_its_height() && page.setup.is_none());
        });
        let likely = cx.add_window(|_, _| gpui::Empty);
        let rows = |cx: &mut TestAppContext| {
            likely
                .update(cx, |_, window, cx| {
                    page.update(cx, |page, cx| {
                        let p = page.store.read(cx).palette();
                        let (connected, rows) = page.coming_rows(&p, window, cx);
                        (connected, rows.len())
                    })
                })
                .unwrap()
        };
        // A new computer's checklist, and then what stood there the last time.
        assert_eq!(rows(cx), (false, ALL_STEP_ROWS));
        page.update(cx, |page, cx| page.remember_rows(4, 0, cx));
        assert_eq!(rows(cx), (true, 4));
    }
}

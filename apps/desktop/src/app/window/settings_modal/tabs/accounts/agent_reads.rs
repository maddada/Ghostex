//! What Ghostex reads, the first section of Settings › Accounts: the plain explanation of the
//! Claude and Codex sign-ins Ghostex reads, with its one OK, and the Read chats from outside
//! Ghostex switch (CDXC:AgentDataAccess 2026-11-29 DECISION in server/src/agent_data_access.rs).
//! Both settings sync to every computer even with Settings › Sync off
//! (packages/gx-core/src/settings_sync/settings_keys.rs), so the section looks the same on every
//! computer and on the phone (apps/mobile/app/src/accounts/AgentReadsSection.tsx).
use super::super::super::super::native_modal_kit::hsla;
use super::super::super::fields::{
    SizedButtonSize, SizedButtonVariant, settings_list_item_wrapped, settings_section,
    settings_sized_button, switch_control, toggle_from_row,
};
use super::super::super::palette::SettingsPalette;
use super::super::super::search::TabSearch;
use super::AccountsTab;
use super::widgets::account_logo;
use gpui::{
    AnyElement, Context, HighlightStyle, IntoElement, ParentElement as _, SharedString,
    Styled as _, StyledText, div, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};

pub(super) const SECTION: &str = "agentReads";
const SIGN_INS_OK: &str = "agentSignInsOk";
const OUTSIDE_CHATS: &str = "readChatsOutsideGhostex";

const READS_LINE: &str = "Ghostex reads the sign-ins Claude Code and Codex already keep on this computer: their sign-in files, the copies Claude Swap and Codex Swap save and, on a Mac, the Keychain items they keep.";
const CLAUDE_LINE: &str = "Shows your usage and limits, claims free limit resets for you and opens your Claude cloud sessions.";
const CODEX_LINE: &str =
    "Shows your usage and limits, and lets voice use your ChatGPT sign-in when you pick it.";
const ONLY_READS_LINE: &str = "Ghostex only reads them. It never renews or changes a sign-in, sends it only to Anthropic or OpenAI, and never copies it to your other computers.";
const OUTSIDE_CHATS_LINE: &str = "Search by Prompt, Import Sessions, session search and the Last 30 days chart also read the chats you had with your agents outside Ghostex. Off: they only read chats started in Ghostex. Applies to all your computers.";

/// Who said OK and when, from the synced `agentSignInsOk` (`{}` until someone does).
fn ok_line(ok: &Value) -> Option<String> {
    let at = ok.get("at").and_then(Value::as_str)?;
    let day = chrono::DateTime::parse_from_rfc3339(at)
        .map(|at| {
            at.with_timezone(&chrono::Local)
                .format("%-d %b")
                .to_string()
        })
        .unwrap_or_default();
    let computer = ok
        .get("computer")
        .and_then(Value::as_str)
        .filter(|name| !name.is_empty());
    Some(match (computer, day.is_empty()) {
        (Some(computer), false) => format!("You said OK on {computer} on {day}."),
        (Some(computer), true) => format!("You said OK on {computer}."),
        (None, false) => format!("You said OK on {day}."),
        (None, true) => "You said OK.".to_string(),
    })
}

impl AccountsTab {
    /// The What Ghostex reads section, `None` while a search hides both of its rows.
    pub(super) fn render_agent_reads_section(
        &mut self,
        p: &SettingsPalette,
        search: &TabSearch,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (ok, outside_chats) = {
            let store = self.store.read(cx);
            (store.value(SIGN_INS_OK), store.bool(OUTSIDE_CHATS))
        };
        let mut rows: Vec<AnyElement> = Vec::new();
        if search.row_visible(SECTION, SIGN_INS_OK) {
            rows.push(self.sign_ins_row(p, &ok, search.section(SECTION).is_searching, cx));
        }
        if search.row_visible(SECTION, OUTSIDE_CHATS) {
            rows.push(self.outside_chats_row(p, outside_chats, cx));
        }
        settings_section(p, "What Ghostex reads", None, None, rows)
            .map(IntoElement::into_any_element)
    }

    /// The sign-ins explanation. Before the OK it is open with Got it; after it, one line with
    /// Show, which opens it again (a search that finds it shows it open).
    fn sign_ins_row(
        &mut self,
        p: &SettingsPalette,
        ok: &Value,
        searching: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let said_ok = ok_line(ok);
        let title = "Your Claude and Codex sign-ins";
        if let Some(said_ok) = said_ok
            .as_ref()
            .filter(|_| !self.sign_ins_open && !searching)
        {
            let show = settings_sized_button(
                p,
                "agent-reads-show",
                "Show",
                None,
                Some("modals/settings/chevron-down.svg"),
                SizedButtonVariant::Ghost,
                SizedButtonSize::Sm,
                false,
                None,
                |page: &mut Self, _window, cx| {
                    page.sign_ins_open = true;
                    cx.notify();
                },
                cx,
            );
            return settings_list_item_wrapped(
                p,
                title,
                div()
                    .child(format!("{said_ok} It counts on all your computers."))
                    .into_any_element(),
                Some(show),
            );
        }
        let muted = hsla(p.muted);
        let provider_line = |provider: &str, name: &str, line: &str| {
            h_flex()
                .items_start()
                .gap(px(8.0))
                .child(div().mt(px(2.0)).child(account_logo(p, provider, 14.0)))
                .child({
                    // One wrapping line: the name in the foreground, what it is used for muted.
                    let lead = format!("{name} · ");
                    let text = SharedString::from(format!("{lead}{line}"));
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(StyledText::new(text).with_highlights([(
                            0..lead.len(),
                            HighlightStyle {
                                color: Some(hsla(p.foreground)),
                                ..Default::default()
                            },
                        )]))
                })
        };
        let foot = match said_ok {
            None => {
                let got_it = settings_sized_button(
                    p,
                    "agent-reads-got-it",
                    "Got it",
                    None,
                    None,
                    SizedButtonVariant::Outline,
                    SizedButtonSize::Sm,
                    false,
                    None,
                    |page: &mut Self, _window, cx| {
                        let ok = json!({
                            "computer": crate::host_name::local_computer_name(),
                            "at": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
                        });
                        page.sign_ins_open = false;
                        let store = page.store.clone();
                        store.update(cx, |store, cx| store.update_setting(SIGN_INS_OK, ok, cx));
                    },
                    cx,
                );
                h_flex()
                    .gap(px(10.0))
                    .items_center()
                    .flex_wrap()
                    .child(got_it)
                    .child(div().child("One OK counts on all your computers."))
            }
            Some(said_ok) => {
                let hide = settings_sized_button(
                    p,
                    "agent-reads-hide",
                    "Hide",
                    None,
                    Some("modals/settings/chevron-up.svg"),
                    SizedButtonVariant::Ghost,
                    SizedButtonSize::Sm,
                    false,
                    None,
                    |page: &mut Self, _window, cx| {
                        page.sign_ins_open = false;
                        cx.notify();
                    },
                    cx,
                );
                h_flex()
                    .gap(px(10.0))
                    .items_center()
                    .flex_wrap()
                    .child(hide)
                    .child(div().child(format!("{said_ok} It counts on all your computers.")))
            }
        };
        let detail = v_flex()
            .gap(px(8.0))
            .child(div().child(READS_LINE))
            .child(provider_line("claude", "Claude", CLAUDE_LINE))
            .child(provider_line("codex", "Codex", CODEX_LINE))
            .child(div().child(ONLY_READS_LINE))
            .child(foot.mt(px(4.0)).text_color(muted))
            .into_any_element();
        settings_list_item_wrapped(p, title, detail, None)
    }

    /// Read chats from outside Ghostex: the whole row toggles it.
    fn outside_chats_row(
        &mut self,
        p: &SettingsPalette,
        on: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let title = "Read chats from outside Ghostex";
        let switch = switch_control(
            p,
            "readChatsOutsideGhostex-switch",
            title,
            on,
            false,
            None,
            |page: &mut Self, next, _window, cx| {
                let store = page.store.clone();
                store.update(cx, |store, cx| {
                    store.update_setting(OUTSIDE_CHATS, json!(next), cx)
                });
            },
            cx,
        );
        let (switch, press) = switch.into_row_parts();
        toggle_from_row(
            p,
            "readChatsOutsideGhostex-row",
            settings_list_item_wrapped(
                p,
                title,
                div().child(OUTSIDE_CHATS_LINE).into_any_element(),
                Some(switch.into_any_element()),
            ),
            press,
        )
    }
}

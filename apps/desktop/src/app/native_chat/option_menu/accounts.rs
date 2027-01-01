/*!
The Switch Account panel: More actions > Switch Account, and the Switch account
button on sign-in and usage-limit notices. A port of `SessionAccountsPanel`
(packages/core-ui/accounts/session-panel.tsx, styled by `.gx-account-submenu` in
accounts.css) drawn from the core's `accountPanel` projection
(packages/gx-chat-core/src/menus/native_accounts.rs), which already
carries the shared copy and Hide emails masking.

The panel is laid out as a list of blocks so the popup window can be sized to the
same heights the renderer draws, the way the context panel is.
*/

use super::super::{
    appearance::{ChatAppearance, ChatButtonFills, ChatFilledButton as _},
    new_session_welcome::brand_logo_color,
};
use super::window::ChatOptionMenuPanel;
use crate::app::native_chat::cursor::ChatCursor as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Bounds, Context, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, StatefulInteractiveElement as _, Styled as _, TextRun, Window,
    WindowTextSystem, div, px, relative, rgb, svg,
};
use serde_json::{Value, json};

/// `.gx-account-submenu`: `min(420px, 100vw - 24px)`.
pub(in crate::app::native_chat) const ACCOUNT_PANEL_WIDTH: f32 = 420.0;
/// Inside the menu's own 6px, so content sits 14px in like `.gx-account-submenu .gx-account-panel`.
const PADDING: f32 = 8.0;
/// The menu's padding and border around the panel row.
const MENU_CHROME: f32 = 6.0 * 2.0 + 2.0;

/// A labelled button's side padding, and the waiting box's button that ends the wait.
const BUTTON_PADDING: f32 = 10.0;
const STOP_RECOVERY: &str = "Stop automatic recovery";

const PARAGRAPH: (f32, f32) = (11.0, 17.6);
const STRONG: (f32, f32) = (12.0, 19.2);

enum Action {
    /// Close the whole menu and run the command.
    Close(Value),
    /// Run the command and keep the panel open.
    Keep(Value),
    /// Drop the local Customize state and clear the session override.
    UseDefaults,
}

enum Block {
    Gap(f32),
    Header {
        busy: bool,
    },
    Alert(String),
    Text {
        text: String,
        strong: bool,
        dim: bool,
    },
    Recovery {
        reason: String,
        /// Why no account can take the session and when it continues (the limit card's words).
        detail: Option<String>,
        next: Option<String>,
        /// "Continue with Opus 5.5 on ST" and its `agentAccounts` request.
        action: Option<(String, Value)>,
        /// "Sign in …", "Turn on …", "Use … for this session" and the chat command each sends.
        fixes: Vec<(String, Value)>,
        busy: bool,
    },
    Current {
        identity: Value,
        name: String,
        email: Option<String>,
        /// The "Active" tag beside the name.
        active: Option<String>,
        /// The button at the end of the row for a problem Settings can fix.
        action: Option<String>,
        account_id: Option<String>,
        /// What is wrong with it, or that its usage is unavailable.
        message: Option<String>,
        /// Its limits as compact columns, three to a line.
        usage: Vec<UsageColumn>,
    },
    Heading(String),
    Account {
        row: Value,
        busy: bool,
    },
    Divider,
    PolicyHeading {
        customize: bool,
    },
    Toggle {
        label: &'static str,
        checked: bool,
        disabled: bool,
        next: Value,
    },
    Legend {
        dim: bool,
    },
    Segmented {
        policy: Value,
        disabled: bool,
    },
    Label {
        dim: bool,
    },
    Select {
        policy: Value,
        priorities: Value,
        label: String,
        disabled: bool,
    },
    Button {
        id: &'static str,
        label: &'static str,
        icon: Option<&'static str>,
        disabled: bool,
        action: Action,
    },
}

/// One compact usage column: label and percent over a thin bar, the reset in its tooltip.
#[derive(Debug, PartialEq)]
struct UsageColumn {
    name: String,
    value: String,
    percent: f32,
    tooltip: String,
}

/// Columns per line in a usage row.
const USAGE_COLUMNS: usize = 3;
/// A usage line: the 14px label line, 4px, the 3px bar.
const USAGE_LINE: f32 = 21.0;
const USAGE_LINE_GAP: f32 = 6.0;

fn usage_columns(windows: &Value) -> Vec<UsageColumn> {
    windows
        .as_array()
        .into_iter()
        .flatten()
        .map(|window| UsageColumn {
            name: text(window, "name"),
            value: text(window, "value"),
            percent: window["percent"].as_f64().unwrap_or(0.0) as f32,
            tooltip: format!("{} \u{b7} {}", text(window, "label"), text(window, "reset")),
        })
        .collect()
}

fn usage_height(columns: usize) -> f32 {
    let lines = columns.div_ceil(USAGE_COLUMNS) as f32;
    lines * USAGE_LINE + (lines - 1.0).max(0.0) * USAGE_LINE_GAP
}

/// An account's box around its name line, then its message (`message` tall, it wraps) and its usage.
fn account_box_height(message: Option<f32>, usage: usize) -> f32 {
    let message = message.map_or(0.0, |height| ACCOUNT_GAP + height);
    let usage = if usage > 0 {
        ACCOUNT_GAP + usage_height(usage)
    } else {
        0.0
    };
    ACCOUNT_PADDING_Y * 2.0 + 2.0 + ACCOUNT_NAME_LINE + message + usage
}

/// An account's box: its inner space, the gap between its lines, and the gap between two boxes.
///
/// CDXC:AgentProviders 2026-12-27 DECISION: User, of the accounts in this panel: "very hard
/// differentiate 1 acc from the other wish each one had an outline around it so it's clear please
/// (square with bit rounded corners fitting the rest of the app". Every account is a box with the
/// waiting box's outline, corners and side padding, on the edges the headings have, so all logos
/// and names line up ("please make sure we align 1 with 2 here", the same day). The active
/// account's outline is stronger and its box lightly filled.
/// SEE-ALSO: apps/mobile/app/src/chat/native/composer/AccountsPanel.tsx (the phone's panel).
const ACCOUNT_PADDING_X: f32 = 12.0;
const ACCOUNT_PADDING_Y: f32 = 9.0;
const ACCOUNT_GAP: f32 = 5.0;
const ACCOUNT_NAME_LINE: f32 = 20.0;
const ACCOUNT_SPACING: f32 = 8.0;

/// How far a text button's hover fill reaches past the edge its words end on.
const HOVER_REACH: f32 = 8.0;

fn text(value: &Value, key: &str) -> String {
    value[key].as_str().unwrap_or_default().to_owned()
}

/// Settings > Accounts, on `account`'s sign-in when it names one
/// (CDXC:AgentProviders 2026-10-31 on `open_gpui_settings_accounts_reconnect`).
fn reconnect_command(account: Option<&str>) -> Value {
    match account {
        Some(account) => json!({"type":"openAccountsSettings","reconnectAccountId":account}),
        None => json!({"type":"openAccountsSettings"}),
    }
}

fn policy_command(policy: Value) -> Value {
    json!({"type":"accounts","request":{"operation":"sessionPolicy","policy":policy}})
}

fn with(policy: &Value, key: &str, value: Value) -> Value {
    let mut next = policy.clone();
    next[key] = value;
    next
}

/// CDXC:AgentProviders 2026-11-06 DECISION:
/// User, of the chat's Accounts & limits panel in a Claude session showing Cursor under Other usage:
/// "why tf are you showing \"other usage\" here please don't! im in a claude session show only claude in
/// acc switcher". The panel lists only the session agent's own accounts; usage-only accounts
/// (Cursor, Gemini, Copilot) stay in the sidebar meters and Settings > Accounts.
fn blocks(panel: &Value, customize: bool) -> Vec<Block> {
    use Block::*;
    let mut out = Vec::new();
    if panel["kind"] == "noAccounts" {
        out.push(Text {
            text: "Current CLI login".into(),
            strong: true,
            dim: false,
        });
        out.push(Gap(7.0));
        out.push(Text {
            text: "Add your account to see usage and reset times in Ghostex, even if you only use one account.".into(),
            strong: false,
            dim: false,
        });
        out.push(Gap(7.0));
        out.push(Button {
            id: "account-add",
            label: "Add account",
            icon: None,
            disabled: false,
            action: Action::Close(json!({"type":"openAccountsSettings","there":true})),
        });
        return out;
    }
    let busy = panel["busy"] == true;
    out.push(Header { busy });
    out.push(Gap(8.0));
    if let Some(error) = panel["error"].as_str() {
        out.push(Alert(error.to_owned()));
        out.push(Gap(12.0));
    }
    if let Some(message) = panel["message"].as_str() {
        out.push(Text {
            text: message.to_owned(),
            strong: false,
            dim: false,
        });
        return out;
    }
    let session = &panel["session"];
    if !session.is_object() {
        return out;
    }
    if session["recovery"].is_object() {
        let recovery = &session["recovery"];
        out.push(Recovery {
            reason: text(recovery, "reason"),
            detail: recovery["detail"].as_str().map(str::to_owned),
            next: recovery["next"].as_str().map(str::to_owned),
            action: recovery["action"]["label"]
                .as_str()
                .map(|label| (label.to_owned(), recovery["action"]["request"].clone())),
            fixes: recovery["fixes"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|fix| Some((fix["label"].as_str()?.to_owned(), fix["command"].clone())))
                .collect(),
            busy,
        });
        out.push(Gap(8.0));
    }
    // CDXC:AgentProviders 2026-10-28 DECISION: User: "this menu is too huge please make it
    // smaller". Each account is a name line over one row of compact 5h / 7d / Fable columns (resets
    // in their tooltips) instead of a full-width bar per limit.
    // CDXC:AgentProviders 2026-10-31 DECISION: User marked up the panel: the current account says
    // it is active and shows its error on that row (`current_account_problem` in the core), and the
    // Context row and the "Switching resumes the same conversation" sentence go.
    let problem = &session["problem"];
    let usage = usage_columns(&session["usage"]);
    out.push(Current {
        identity: session["current"].clone(),
        name: text(session, "name"),
        email: session["email"].as_str().map(str::to_owned),
        active: session["activeLabel"].as_str().map(str::to_owned),
        action: problem["action"].as_str().map(str::to_owned),
        account_id: session["accountId"].as_str().map(str::to_owned),
        message: problem["message"].as_str().map(str::to_owned).or_else(|| {
            (usage.is_empty() && problem.is_null())
                .then(|| "Usage is unavailable for this login.".to_owned())
        }),
        usage,
    });
    out.push(Gap(12.0));
    out.push(Heading(text(session, "switchHeading")));
    out.push(Gap(6.0));
    for (index, row) in session["others"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
    {
        if index > 0 {
            out.push(Gap(ACCOUNT_SPACING));
        }
        out.push(Account {
            row: row.clone(),
            busy,
        });
    }
    out.push(Gap(12.0));
    out.push(Divider);
    out.push(Gap(8.0));
    let policy_state = &session["policy"];
    let custom = policy_state["custom"] == true;
    out.push(PolicyHeading {
        customize: !customize && !custom,
    });
    out.push(Gap(2.0));
    out.push(Text {
        text: text(policy_state, "summary"),
        strong: false,
        dim: false,
    });
    if customize || custom {
        let policy = &policy_state["value"];
        let enabled = policy["enabled"] == true;
        let dim = busy || !enabled;
        out.push(Gap(14.0));
        out.push(Toggle {
            label: "Continue automatically",
            checked: enabled,
            disabled: busy,
            next: with(policy, "enabled", json!(!enabled)),
        });
        out.push(Gap(18.0));
        out.push(Legend { dim });
        out.push(Gap(9.0));
        out.push(Segmented {
            policy: policy.clone(),
            disabled: dim,
        });
        out.push(Gap(7.0));
        out.push(Text {
            text: text(policy_state, "atLimitDescription"),
            strong: false,
            dim,
        });
        if policy["atLimit"] == "switch" {
            out.push(Gap(15.0));
            out.push(Label { dim });
            out.push(Gap(7.0));
            out.push(Select {
                policy: policy.clone(),
                priorities: policy_state["priorities"].clone(),
                label: text(policy_state, "priorityLabel"),
                disabled: dim,
            });
            out.push(Gap(15.0));
        } else {
            out.push(Gap(14.0));
        }
        let retry = policy["retryErrors"] == true;
        out.push(Toggle {
            label: "Recover from temporary errors",
            checked: retry,
            disabled: dim,
            next: with(policy, "retryErrors", json!(!retry)),
        });
        out.push(Gap(14.0));
        out.push(Text {
            text: text(policy_state, "retryDescription"),
            strong: false,
            dim,
        });
        out.push(Gap(15.0));
        out.push(Button {
            id: "account-policy-reset",
            label: "Use session defaults",
            icon: Some("titlebar/arrow-back-up.svg"),
            disabled: busy,
            action: Action::UseDefaults,
        });
    }
    out
}

struct Measure {
    system: WindowTextSystem,
    font: gpui::Font,
    scale: f32,
}

impl Measure {
    /// The height of the message in an account's box `width` wide.
    fn account_message(&self, message: Option<&str>, width: f32) -> anyhow::Result<Option<f32>> {
        message
            .map(|message| self.lines(message, PARAGRAPH, width - ACCOUNT_PADDING_X * 2.0 - 2.0))
            .transpose()
    }

    /// `text` on one line.
    fn width(&self, text: &str, size: f32) -> anyhow::Result<f32> {
        let run = TextRun {
            len: text.len(),
            font: self.font.clone(),
            ..Default::default()
        };
        let line =
            self.system
                .shape_line(text.to_owned().into(), px(size * self.scale), &[run], None);
        Ok(f32::from(line.width) / self.scale)
    }

    fn lines(&self, text: &str, (size, line): (f32, f32), width: f32) -> anyhow::Result<f32> {
        if text.is_empty() {
            return Ok(line);
        }
        let run = TextRun {
            len: text.len(),
            font: self.font.clone(),
            ..Default::default()
        };
        let lines = self.system.shape_text(
            text.to_owned().into(),
            px(size * self.scale),
            &[run],
            Some(px(width.max(1.0) * self.scale)),
            None,
        )?;
        Ok(lines
            .iter()
            .map(|wrapped| f32::from(wrapped.size(px(line * self.scale)).height) / self.scale)
            .sum::<f32>()
            .max(line))
    }
}

impl Block {
    fn height(&self, width: f32, measure: &Measure) -> anyhow::Result<f32> {
        use Block::*;
        Ok(match self {
            Gap(height) => *height,
            Header { .. } | Button { .. } => 28.0,
            PolicyHeading { .. } => 24.0,
            Alert(message) => 26.0 + measure.lines(message, STRONG, width - 26.0)?,
            Text { text, strong, .. } => {
                measure.lines(text, if *strong { STRONG } else { PARAGRAPH }, width)?
            }
            Recovery {
                reason,
                detail,
                next,
                action,
                fixes,
                ..
            } => {
                // "Continue with … on …" and Stop share a line while both fit (`flex_wrap`).
                let stacked = match action {
                    Some((label, _)) => {
                        measure.width(label, 12.0)?
                            + measure.width(STOP_RECOVERY, 12.0)?
                            + BUTTON_PADDING * 4.0
                            + 8.0
                            > width - 26.0
                    }
                    None => false,
                };
                let next = match next {
                    Some(next) => 12.0 + measure.lines(next, PARAGRAPH, width - 26.0)?,
                    None => 0.0,
                };
                let detail = match detail {
                    Some(detail) => 4.0 + measure.lines(detail, PARAGRAPH, width - 26.0)?,
                    None => 0.0,
                };
                26.0 + measure.lines(reason, STRONG, width - 26.0)?
                    + detail
                    + next
                    + 12.0
                    + 28.0
                    + if stacked { 36.0 } else { 0.0 }
                    + 36.0 * fixes.len() as f32
            }
            Current { message, usage, .. } => {
                let message = message.as_deref().map(ghostex_i18n::tr);
                let message = measure.account_message(message, width)?;
                account_box_height(message, usage.len())
            }
            Heading(_) => 16.0,
            Account { row, .. } => {
                let use_own_login = row["useOwnLogin"] == true;
                let subtitle = row["usageError"].as_str().or_else(|| {
                    use_own_login
                        .then(|| row["detail"].as_str().map(ghostex_i18n::tr))
                        .flatten()
                });
                let usage = match subtitle {
                    Some(_) => 0,
                    None => row["usage"].as_array().map_or(0, Vec::len),
                };
                account_box_height(measure.account_message(subtitle, width)?, usage)
            }
            Divider => 1.0,
            Toggle { .. } => 20.0,
            Legend { .. } => 16.0,
            Label { .. } => 18.0,
            Segmented { .. } | Select { .. } => 32.0,
        })
    }
}

/// The panel row's height for a menu window `width` wide (both unscaled).
pub(super) fn height(
    panel: &Value,
    width: f32,
    customize: bool,
    appearance: &ChatAppearance,
    cx: &App,
) -> anyhow::Result<f32> {
    let measure = Measure {
        system: WindowTextSystem::new(cx.text_system().clone()),
        font: gpui::font(appearance.font.clone()),
        scale: appearance.scale,
    };
    let inner = width - MENU_CHROME - PADDING * 2.0;
    let mut total = PADDING * 2.0;
    for block in blocks(panel, customize) {
        total += block.height(inner, &measure)?;
    }
    Ok(total)
}

struct Colors {
    foreground: Hsla,
    muted: Hsla,
    border: Hsla,
    /// The active account's outline.
    active_border: Hsla,
    hover: Hsla,
    track: Hsla,
    fill: Hsla,
    switch_off: Hsla,
    thumb: Hsla,
    light: bool,
    /// The panel's labelled buttons (CDXC:AppModal 2026-10-14 on `neutral_button_fills`).
    button: ChatButtonFills,
    segment_track: Hsla,
    segment_text: Hsla,
    segment_pressed: Hsla,
    segment_pressed_text: Hsla,
}

impl Colors {
    fn new(appearance: &ChatAppearance) -> Self {
        let light = appearance.light;
        let foreground: Hsla = rgb(if light { 0x292929 } else { 0xfcfcfc }).into();
        let background = appearance.menu_surface();
        // The menu is frosted under window glass, so its segmented track and pressed segment
        // take the modal kit's rail washes instead of solid fills.
        let rail = crate::app::window::native_modal_kit::raised_rail_colors(
            light,
            crate::app::helpers::window_glass_active(),
        );
        Self {
            foreground,
            muted: appearance.muted,
            border: gpui::rgba(if light { 0x0000001f } else { 0xffffff1f }).into(),
            active_border: foreground.opacity(0.45),
            hover: foreground.opacity(0.05),
            // The React chat's `--gx-account-meter-*` on light chat (chat.css until 2026-09-25);
            // accounts.css defaults on dark.
            track: if light {
                foreground.opacity(0.12)
            } else {
                rgb(0x363636).into()
            },
            fill: if light {
                rgb(0x7a7a7a).into()
            } else {
                rgb(0xb9b9b9).into()
            },
            switch_off: if light {
                gpui::Hsla::from(rgb(0x000000)).opacity(0.144)
            } else {
                gpui::Hsla::from(rgb(0xffffff)).opacity(0.135)
            },
            thumb: background,
            light,
            button: appearance.neutral_button_fills(),
            segment_track: rail.track.into(),
            segment_text: rail.text.into(),
            segment_pressed: rail.pressed.into(),
            segment_pressed_text: rail.active_text.into(),
        }
    }
}

/// The provider logo in front of an account's name line.
fn logo(value: &Value, appearance: &ChatAppearance) -> AnyElement {
    let provider = value["provider"].as_str().unwrap_or("claude");
    // Cursor's agent logo is keyed by its CLI.
    let icon = if provider == "cursor" {
        "cursor-cli"
    } else {
        provider
    };
    svg()
        .path(format!("agent-icons/{icon}.svg"))
        .flex_shrink_0()
        .size(px(16.0 * appearance.scale))
        .text_color(brand_logo_color(provider, appearance))
        .into_any_element()
}

/// The account's name line: logo, bold name, and the muted email after it.
fn name_line(
    account: Option<&Value>,
    name: String,
    active: Option<String>,
    email: Option<String>,
    appearance: &ChatAppearance,
    colors: &Colors,
) -> gpui::Div {
    let s = appearance.scale;
    div()
        .flex()
        .items_center()
        .gap(px(8.0 * s))
        .h(px(ACCOUNT_NAME_LINE * s))
        .min_w_0()
        .when_some(account, |this, account| {
            this.child(logo(account, appearance))
        })
        .child(
            div()
                .flex_shrink(1.0)
                .min_w_0()
                .text_size(px(12.0 * s))
                .line_height(px(18.0 * s))
                .font_weight(FontWeight::BOLD)
                .truncate()
                .child(name),
        )
        .when_some(active, |this, active| {
            this.child(
                div()
                    .flex_shrink_0()
                    .h(px(16.0 * s))
                    .px(px(5.0 * s))
                    .flex()
                    .items_center()
                    .rounded(px(4.0 * s))
                    .border_1()
                    .border_color(colors.border)
                    .text_size(px(11.0 * s))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(colors.muted)
                    .child(active),
            )
        })
        .when_some(email, |this, email| {
            this.child(
                // It gives way before the name does.
                div()
                    .flex_shrink(1000.0)
                    .min_w_0()
                    .text_size(px(11.0 * s))
                    .line_height(px(18.0 * s))
                    .text_color(colors.muted)
                    .truncate()
                    .child(email),
            )
        })
}

/// An account's box, holding its name line; `account_box_height` tall.
fn account_box(
    id: impl Into<gpui::ElementId>,
    active: bool,
    name: gpui::Div,
    message: Option<String>,
    usage: Option<AnyElement>,
    colors: &Colors,
    s: f32,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .flex_col()
        .gap(px(ACCOUNT_GAP * s))
        .px(px(ACCOUNT_PADDING_X * s))
        .py(px(ACCOUNT_PADDING_Y * s))
        .rounded(px(8.0 * s))
        .border_1()
        .border_color(if active {
            colors.active_border
        } else {
            colors.border
        })
        .when(active, |this| this.bg(colors.hover))
        .child(name)
        .when_some(message, |this, message| {
            this.child(
                div()
                    .text_size(px(PARAGRAPH.0 * s))
                    .line_height(px(PARAGRAPH.1 * s))
                    .text_color(colors.muted)
                    .child(message),
            )
        })
        .children(usage)
}

/// A thin meter bar `percent` full.
fn bar(percent: f32, colors: &Colors, s: f32) -> gpui::Div {
    div()
        .h(px(3.0 * s))
        .w_full()
        .rounded(px(2.0 * s))
        .overflow_hidden()
        .bg(colors.track)
        .child(
            div()
                .h_full()
                .w(relative((percent / 100.0).clamp(0.0, 1.0)))
                .rounded(px(2.0 * s))
                .bg(colors.fill),
        )
}

/// The compact usage row: up to three columns a line, each a label and percent over a bar.
fn usage_row(
    id: impl Into<gpui::ElementId>,
    columns: Vec<UsageColumn>,
    colors: &Colors,
    s: f32,
) -> AnyElement {
    let mut lines = Vec::new();
    let mut columns = columns.into_iter().enumerate().peekable();
    while columns.peek().is_some() {
        let mut line = div().flex().gap(px(16.0 * s));
        let mut count = 0;
        for (index, column) in columns.by_ref().take(USAGE_COLUMNS) {
            count += 1;
            let tooltip = column.tooltip;
            line = line.child(
                div()
                    .id(("account-usage", index))
                    .flex_1()
                    .flex_basis(px(0.0))
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(4.0 * s))
                    .tooltip(move |window, cx| {
                        crate::app::screenshot_mode::tooltip(tooltip.clone()).build(window, cx)
                    })
                    .child(
                        div()
                            .h(px(14.0 * s))
                            .flex()
                            .justify_between()
                            .gap(px(6.0 * s))
                            .text_size(px(11.0 * s))
                            .line_height(px(14.0 * s))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(colors.muted)
                                    .child(column.name),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(column.value),
                            ),
                    )
                    .child(bar(column.percent, colors, s)),
            );
        }
        // A short last line keeps its columns as wide as the full lines above.
        for _ in count..USAGE_COLUMNS {
            line = line.child(div().flex_1().flex_basis(px(0.0)));
        }
        lines.push(line);
    }
    div()
        .id(id.into())
        .flex()
        .flex_col()
        .gap(px(USAGE_LINE_GAP * s))
        .children(lines)
        .into_any_element()
}

fn icon(path: &'static str, size: f32, color: Hsla) -> gpui::Svg {
    svg()
        .path(path)
        .flex_shrink_0()
        .size(px(size))
        .text_color(color)
}

impl ChatOptionMenuPanel {
    fn account_action(&mut self, action: &Action, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            Action::Close(command) => {
                let command = command.clone();
                self.menu
                    .update(cx, |menu, cx| menu.close(Some(command), cx));
            }
            Action::Keep(command) => {
                let command = command.clone();
                self.menu.update(cx, |menu, cx| menu.dispatch(command, cx));
            }
            Action::UseDefaults => {
                self.accounts_customize = false;
                self.menu.update(cx, |menu, cx| {
                    menu.dispatch(policy_command(Value::Null), cx)
                });
                self.refit_accounts(window, cx);
            }
        }
    }

    /// Resizes the panel window after its content changed height (new data, Customize).
    pub(super) fn refit_accounts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = self.rows.first().map(|row| row["accounts"].clone()) else {
            return;
        };
        let appearance = self.menu.read(cx).appearance.clone();
        let width = window.bounds().size.width.as_f32() / appearance.scale;
        let height = match height(&panel, width, self.accounts_customize, &appearance, cx) {
            Ok(height) => height,
            Err(error) => {
                let chat = self.menu.read(cx).chat.clone();
                cx.defer(move |cx| {
                    let _ = chat.update(cx, |chat, cx| {
                        chat.error = Some(error.to_string());
                        cx.notify();
                    });
                });
                return;
            }
        };
        let available = self.menu.read(cx).source_bounds;
        let desired = px((height + MENU_CHROME) * appearance.scale);
        // A panel above its trigger keeps its bottom edge as its content grows or shrinks, and
        // the room above the trigger caps it (`refit_panel_height`).
        let depth = self.depth;
        if self.menu.read(cx).panel_hangs_above(depth, window.bounds()) {
            let row = json!({"accounts": panel, "customize": self.accounts_customize});
            self.heights = vec![height];
            self.menu.update(cx, |menu, cx| {
                menu.refit_panel_height(depth, desired, vec![row], cx)
            });
            cx.notify();
            return;
        }
        let room = available.bottom() - window.bounds().top() - px(12.0 * appearance.scale);
        if desired > room && window.bounds().size.height < desired {
            // Like the React popover's collision handling: re-place the taller panel so it
            // shifts up instead of hiding the new controls below the fold.
            let row = json!({"accounts": panel, "customize": self.accounts_customize});
            let depth = self.depth;
            self.menu
                .update(cx, |menu, cx| menu.reopen(depth, vec![row], cx));
            return;
        }
        self.heights = vec![height];
        window.resize(gpui::size(window.bounds().size.width, desired.min(room)));
        cx.notify();
    }

    /// CDXC:PlatformSupport 2026-11-29 WHY: the select's rect is kept in window coordinates and
    /// placed on screen at the click, because a window that only moved is not drawn again
    /// (gpui's `Window::moved`), so a screen rect measured while painting can be where the window
    /// used to be.
    fn open_priority_select(
        &mut self,
        policy: &Value,
        priorities: &Value,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let rows: Vec<Value> = priorities
            .as_array()
            .into_iter()
            .flatten()
            .map(|option| {
                json!({
                    "label": option["label"],
                    "checked": option["value"] == policy["priority"],
                    "keepOpen": true,
                    "command": policy_command(with(policy, "priority", option["value"].clone())),
                })
            })
            .collect();
        let rect = self.select_bounds.get();
        let anchor = Bounds::new(window.bounds().origin + rect.origin, rect.size);
        let scale = self.menu.read(cx).appearance.scale;
        let depth = self.depth + 1;
        self.menu.update(cx, |menu, cx| {
            menu.open_dropdown(
                rows,
                anchor,
                f32::from(anchor.size.width) / scale,
                depth,
                cx,
            )
        });
    }

    pub(super) fn render_accounts(&self, panel: &Value, cx: &Context<Self>) -> AnyElement {
        let appearance = self.menu.read(cx).appearance.clone();
        let s = appearance.scale;
        let colors = Colors::new(&appearance);
        let mut content = div()
            .id("account-panel")
            .flex_shrink_0()
            .flex()
            .flex_col()
            .p(px(PADDING * s))
            .text_size(px(12.0 * s))
            .text_color(colors.foreground);
        for (index, block) in blocks(panel, self.accounts_customize)
            .into_iter()
            .enumerate()
        {
            content = content.child(self.render_block(index, block, &appearance, &colors, cx));
        }
        content.into_any_element()
    }

    fn button(
        &self,
        id: impl Into<gpui::ElementId>,
        label: impl Into<gpui::SharedString>,
        icon_path: Option<&'static str>,
        disabled: bool,
        action: Action,
        colors: &Colors,
        s: f32,
        cx: &Context<Self>,
    ) -> AnyElement {
        let label: gpui::SharedString = label.into();
        div()
            .flex()
            .child(
                div()
                    .id(id.into())
                    .role(gpui::Role::Button)
                    .aria_label(label.clone())
                    .max_w_full()
                    .h(px(28.0 * s))
                    .px(px(BUTTON_PADDING * s))
                    .flex()
                    .items_center()
                    .gap(px(6.0 * s))
                    .rounded(px(8.0 * s))
                    .text_size(px(12.0 * s))
                    .text_color(colors.foreground)
                    .chat_filled(colors.button, !disabled)
                    .when(disabled, |this| this.opacity(0.5))
                    .when(!disabled, |this| {
                        this.chat_cursor_pointer().on_click(cx.listener(
                            move |this, _, window, cx| this.account_action(&action, window, cx),
                        ))
                    })
                    .when_some(icon_path, |this, path| {
                        this.child(icon(path, 14.0 * s, colors.foreground))
                    })
                    .child(div().min_w_0().truncate().child(label)),
            )
            .into_any_element()
    }

    fn switch(&self, checked: bool, colors: &Colors, s: f32) -> AnyElement {
        use crate::app::window::native_modal_kit::{SwitchOff, SwitchShape, draw_switch};
        draw_switch(
            SwitchShape::REGULAR.scaled(s),
            SwitchOff {
                track: colors.switch_off.into(),
                edge: None,
                thumb: colors.thumb.into(),
            },
            colors.light,
            checked,
            false,
        )
        .into_any_element()
    }

    fn render_block(
        &self,
        index: usize,
        block: Block,
        appearance: &ChatAppearance,
        colors: &Colors,
        cx: &Context<Self>,
    ) -> AnyElement {
        let s = appearance.scale;
        let paragraph = |text: String, dim: bool| {
            div()
                .text_size(px(PARAGRAPH.0 * s))
                .line_height(px(PARAGRAPH.1 * s))
                .text_color(colors.muted)
                .when(dim, |this| this.opacity(0.45))
                .child(text)
        };
        let strong = |text: String| {
            div()
                .text_size(px(STRONG.0 * s))
                .line_height(px(STRONG.1 * s))
                .font_weight(FontWeight::BOLD)
                .child(text)
        };
        match block {
            Block::Gap(height) => div().flex_shrink_0().h(px(height * s)).into_any_element(),
            Block::Header { busy } => {
                let icon_button = |id: &'static str,
                                   path: &'static str,
                                   label: &'static str,
                                   disabled: bool,
                                   action: Action| {
                    div()
                        .id(id)
                        .role(gpui::Role::Button)
                        .aria_label(label)
                        .size(px(28.0 * s))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(6.0 * s))
                        .when(disabled, |this| this.opacity(0.5))
                        .when(!disabled, |this| {
                            this.chat_cursor_pointer()
                                .hover(|style| style.bg(colors.hover))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.account_action(&action, window, cx)
                                }))
                        })
                        .tooltip(move |window, cx| {
                            crate::app::screenshot_mode::tooltip(label).build(window, cx)
                        })
                        .child(icon(path, 15.0 * s, colors.foreground))
                };
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(28.0 * s))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(14.0 * s))
                            .line_height(px(20.0 * s))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Accounts & limits"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_shrink_0()
                            .mr(px(-6.5 * s))
                            .gap(px(8.0 * s))
                            .child(icon_button(
                                "account-refresh",
                                "titlebar/refresh.svg",
                                "Refresh accounts and usage",
                                busy,
                                Action::Keep(json!({"type":"accounts","request":{"operation":"session","refresh":true}})),
                            ))
                            .child(icon_button(
                                "account-settings",
                                "titlebar/settings.svg",
                                "Manage accounts in Settings",
                                false,
                                Action::Close(json!({"type":"openAccountsSettings"})),
                            )),
                    )
                    .into_any_element()
            }
            Block::Alert(message) => div()
                .id("account-error")
                .role(gpui::Role::Alert)
                .p(px(12.0 * s))
                .border_1()
                .border_color(colors.border)
                .rounded(px(8.0 * s))
                .text_size(px(STRONG.0 * s))
                .line_height(px(STRONG.1 * s))
                .child(message)
                .into_any_element(),
            Block::Text {
                text, strong: true, ..
            } => strong(text).into_any_element(),
            Block::Text { text, dim, .. } => paragraph(text, dim).into_any_element(),
            // CDXC:AgentProviders 2026-09-12 DECISION: Give the recovery message and Stop automatic recovery button clear spacing, and keep that button rounded.
            // CDXC:AgentProviders 2026-11-13 DECISION: User picked "one sentence" (Q2977 A): while
            // every account is full the box says what the limit card says, the title over the
            // sentence naming why, and offers the card's "Continue with … on …" beside Stop.
            Block::Recovery {
                reason,
                detail,
                next,
                action,
                fixes,
                busy,
            } => div()
                .id("account-recovery")
                .role(gpui::Role::Status)
                .flex()
                .flex_col()
                .gap(px(12.0 * s))
                .p(px(12.0 * s))
                .border_1()
                .border_color(colors.border)
                .rounded(px(8.0 * s))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.0 * s))
                        .child(strong(reason))
                        .when_some(detail, |this, detail| this.child(paragraph(detail, false))),
                )
                .when_some(next, |this, next| this.child(paragraph(next, false)))
                // CDXC:AgentProviders 2026-11-22 DECISION in server/src/accounts/limit_wait.rs:
                // a fix for each account the sentence names (Sign in, Turn on, Use it for this
                // session), one to a line so the box's height stays known.
                .children(
                    fixes
                        .into_iter()
                        .enumerate()
                        .map(|(index, (label, command))| {
                            div()
                                .flex()
                                .child(self.button(
                                    gpui::SharedString::from(format!(
                                        "account-recovery-fix-{index}"
                                    )),
                                    label,
                                    None,
                                    busy,
                                    Action::Close(command),
                                    colors,
                                    s,
                                    cx,
                                ))
                                .into_any_element()
                        }),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(8.0 * s))
                        .when_some(action, |this, (label, request)| {
                            this.child(self.button(
                                "account-continue-with-model",
                                label,
                                None,
                                busy,
                                Action::Close(json!({"type":"accounts","request":request})),
                                colors,
                                s,
                                cx,
                            ))
                        })
                        .child(self.button(
                            "account-stop-recovery",
                            STOP_RECOVERY,
                            None,
                            busy,
                            Action::Keep(
                                json!({"type":"accounts","request":{"operation":"stopRecovery"}}),
                            ),
                            colors,
                            s,
                            cx,
                        )),
                )
                .into_any_element(),
            Block::Current {
                identity: account,
                name,
                email,
                active,
                action,
                account_id,
                message,
                usage,
            } => {
                let is_active = active.is_some();
                let name = if name == "Removed account" {
                    ghostex_i18n::tr(&name).to_owned()
                } else {
                    name
                };
                let message = message.map(|m| ghostex_i18n::tr(&m).to_owned());
                let line = name_line(
                    account.is_object().then_some(&account),
                    name,
                    active,
                    email,
                    appearance,
                    colors,
                )
                .when_some(action, |this, action| {
                    let open_settings = Action::Close(reconnect_command(
                        account_id.as_deref().filter(|_| action == "Reconnect"),
                    ));
                    this.child(div().flex_1()).child(
                        div()
                            .id("account-current-action")
                            .role(gpui::Role::Button)
                            .aria_label(action.clone())
                            .flex_shrink_0()
                            .h_full()
                            .mr(px(-HOVER_REACH * s))
                            .px(px(HOVER_REACH * s))
                            .flex()
                            .items_center()
                            .rounded(px(6.0 * s))
                            .whitespace_nowrap()
                            .chat_cursor_pointer()
                            .hover(|style| style.bg(colors.hover))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.account_action(&open_settings, window, cx)
                            }))
                            .child(action),
                    )
                });
                let usage = (!usage.is_empty())
                    .then(|| usage_row(("account-usage-row", index), usage, colors, s));
                account_box(
                    "account-current",
                    is_active,
                    line,
                    message,
                    usage,
                    colors,
                    s,
                )
                .into_any_element()
            }
            Block::Heading(heading) => div()
                .h(px(16.0 * s))
                .text_size(px(11.0 * s))
                .line_height(px(16.0 * s))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(colors.muted)
                .child(heading)
                .into_any_element(),
            Block::Account { row, busy } => {
                let use_own_login = row["useOwnLogin"] == true;
                let ready = row["ready"] == true;
                let action = if use_own_login {
                    Action::Close(
                        json!({"type":"accounts","request":{"operation":"select","useOwnLogin":true}}),
                    )
                } else if ready {
                    Action::Close(
                        json!({"type":"accounts","request":{"operation":"select","accountId":row["id"]}}),
                    )
                } else {
                    Action::Close(reconnect_command(row["id"].as_str()))
                };
                let usage = usage_columns(&row["usage"]);
                let subtitle = row["usageError"]
                    .as_str()
                    .or_else(|| {
                        use_own_login
                            .then(|| row["detail"].as_str().map(ghostex_i18n::tr))
                            .flatten()
                    })
                    .map(str::to_owned);
                let row_name = text(&row, "name");
                let row_name = if use_own_login {
                    ghostex_i18n::tr(&row_name).to_owned()
                } else {
                    row_name
                };
                let row_action = text(&row, "action");
                let row_action = if use_own_login {
                    ghostex_i18n::tr(&row_action).to_owned()
                } else {
                    row_action
                };
                let action_label = div()
                    .flex_shrink_0()
                    .pl(px(8.0 * s))
                    .whitespace_nowrap()
                    .child(row_action.clone())
                    .into_any_element();
                let line = name_line(
                    Some(&row),
                    row_name.clone(),
                    None,
                    row["email"].as_str().map(str::to_owned),
                    appearance,
                    colors,
                )
                .child(div().flex_1())
                .child(action_label);
                let usage = (subtitle.is_none() && !usage.is_empty())
                    .then(|| usage_row(("account-usage-row", index), usage, colors, s));
                account_box(
                    ("account-row", index),
                    false,
                    line,
                    subtitle,
                    usage,
                    colors,
                    s,
                )
                .role(gpui::Role::Button)
                .aria_label(format!("{row_name} {row_action}"))
                .when(busy, |this| this.opacity(0.45))
                .when(!busy, |this| {
                    this.chat_cursor_pointer()
                        .hover(|style| style.bg(colors.hover))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.account_action(&action, window, cx)
                        }))
                })
                .when(!ready, |this| {
                    this.tooltip(|window, cx| {
                        crate::app::screenshot_mode::tooltip("Reconnect this account in Settings")
                            .build(window, cx)
                    })
                })
                .into_any_element()
            }
            Block::Divider => div().h(px(1.0)).bg(colors.border).into_any_element(),
            Block::PolicyHeading { customize } => div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0 * s))
                .h(px(24.0 * s))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(px(13.0 * s))
                        .line_height(px(20.0 * s))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Keep going at a limit"),
                )
                .when(customize, |this| {
                    this.child(
                        div()
                            .id("account-customize")
                            .role(gpui::Role::Button)
                            .aria_label("Customize this session")
                            .h(px(24.0 * s))
                            .flex_shrink_0()
                            .mr(px(-HOVER_REACH * s))
                            .px(px(HOVER_REACH * s))
                            .flex()
                            .items_center()
                            .gap(px(6.0 * s))
                            .rounded(px(8.0 * s))
                            .text_color(colors.muted)
                            .chat_cursor_pointer()
                            .hover(|style| style.bg(colors.hover))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.accounts_customize = true;
                                this.refit_accounts(window, cx);
                            }))
                            .child(icon(
                                "titlebar/adjustments-horizontal.svg",
                                14.0 * s,
                                colors.muted,
                            ))
                            .child("Customize"),
                    )
                })
                .into_any_element(),
            Block::Toggle {
                label,
                checked,
                disabled,
                next,
            } => div()
                .id(("account-toggle", index))
                .role(gpui::Role::Switch)
                .aria_label(label)
                .aria_toggled(if checked {
                    gpui::Toggled::True
                } else {
                    gpui::Toggled::False
                })
                .h(px(20.0 * s))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.0 * s))
                .when(disabled, |this| this.opacity(0.45))
                .when(!disabled, |this| {
                    let command = policy_command(next);
                    this.chat_cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let command = command.clone();
                            this.menu.update(cx, |menu, cx| menu.dispatch(command, cx));
                        }))
                })
                .child(label)
                .child(self.switch(checked, colors, s))
                .into_any_element(),
            Block::Legend { dim } => div()
                .h(px(16.0 * s))
                .text_size(px(11.0 * s))
                .line_height(px(16.0 * s))
                .text_color(colors.muted)
                .when(dim, |this| this.opacity(0.45))
                .child("When the session's account runs out")
                .into_any_element(),
            Block::Segmented { policy, disabled } => {
                let wait = policy["atLimit"] != "switch";
                let segment = |value: &'static str, label: &'static str, pressed: bool| {
                    let command = policy_command(with(&policy, "atLimit", json!(value)));
                    div()
                        .id(("account-at-limit", if value == "wait" { 0usize } else { 1 }))
                        .role(gpui::Role::RadioButton)
                        .aria_label(label)
                        .flex_1()
                        .flex_basis(px(0.0))
                        .min_w_0()
                        .h_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(5.0 * s))
                        .text_size(px(12.0 * s))
                        .whitespace_nowrap()
                        .text_color(if pressed {
                            colors.segment_pressed_text
                        } else {
                            colors.segment_text
                        })
                        .when(pressed, |this| this.bg(colors.segment_pressed).shadow_sm())
                        .when(!pressed && !disabled, |this| {
                            this.chat_cursor_pointer()
                                .hover(|style| style.text_color(colors.segment_pressed_text))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let command = command.clone();
                                    this.menu.update(cx, |menu, cx| menu.dispatch(command, cx));
                                }))
                        })
                        .child(label)
                };
                div()
                    .id("account-at-limit-group")
                    .role(gpui::Role::RadioGroup)
                    .h(px(32.0 * s))
                    .flex()
                    .gap(px(3.0 * s))
                    .p(px(3.0 * s))
                    .rounded(px(8.0 * s))
                    .border_1()
                    .border_color(colors.border)
                    .bg(colors.segment_track)
                    .when(disabled, |this| this.opacity(0.45))
                    .child(segment("wait", "Wait for reset", wait))
                    .child(segment("switch", "Use another account", !wait))
                    .into_any_element()
            }
            Block::Label { dim } => div()
                .h(px(18.0 * s))
                .line_height(px(18.0 * s))
                .when(dim, |this| this.opacity(0.45))
                .child("Account preference")
                .into_any_element(),
            Block::Select {
                policy,
                priorities,
                label,
                disabled,
            } => {
                let bounds = self.select_bounds.clone();
                div()
                    .id("account-priority")
                    .role(gpui::Role::ComboBox)
                    .aria_label("This session account preference")
                    .relative()
                    .h(px(32.0 * s))
                    .px(px(10.0 * s))
                    .flex()
                    .items_center()
                    .justify_between()
                    .rounded(px(8.0 * s))
                    .border_1()
                    .border_color(colors.border)
                    .when(disabled, |this| this.opacity(0.45))
                    .when(!disabled, |this| {
                        this.chat_cursor_pointer()
                            .hover(|style| style.bg(colors.hover))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_priority_select(&policy, &priorities, window, cx)
                            }))
                    })
                    .child(label)
                    .child(icon("titlebar/chevron-down.svg", 14.0 * s, colors.muted))
                    .child(
                        gpui::canvas(
                            move |rect: Bounds<Pixels>, _, _| bounds.set(rect),
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full(),
                    )
                    .into_any_element()
            }
            Block::Button {
                id,
                label,
                icon: icon_path,
                disabled,
                action,
            } => self.button(id, label, icon_path, disabled, action, colors, s, cx),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(name: &str, percent: f64, reset: &str) -> Value {
        json!({
            "label": format!("{name}: {percent}%"),
            "name": name,
            "value": format!("{percent}%"),
            "percent": percent,
            "reset": reset,
            "resetIn": null,
        })
    }

    fn panel() -> Value {
        let usage = json!([
            window("5h", 16.0, "Resets 2h 36m"),
            window("7d", 40.0, "Resets 5d 4h"),
            window("Fable", 0.0, "Resets 5d 4h"),
        ]);
        json!({
            "kind": "panel",
            "busy": false,
            "session": {
                "current": {"provider": "claude", "figures": ["40%", "16%"]},
                "name": "ST",
                "email": "s•••m@•••••.•••",
                "activeLabel": "Active",
                "problem": null,
                "usage": usage,
                "switchHeading": "Switch account",
                "others": [
                    {"provider": "claude", "name": "SP", "email": "y•••a@•••••.•••", "usage": usage, "ready": true, "action": "Use account →"},
                    {"provider": "claude", "name": "MS", "usageError": "Usage unavailable", "usage": [], "ready": true, "action": "Use account →"},
                ],
                "policy": {"summary": "Session defaults · Switch when eligible", "custom": false},
            },
        })
    }

    #[test]
    fn current_usage_is_one_row_of_columns_with_resets_in_tooltips() {
        let blocks = blocks(&panel(), false);
        let usage: Vec<&Vec<UsageColumn>> = blocks
            .iter()
            .filter_map(|block| match block {
                Block::Current { usage, .. } => Some(usage),
                _ => None,
            })
            .collect();
        assert_eq!(usage.len(), 1);
        let columns: Vec<(&str, &str, &str)> = usage[0]
            .iter()
            .map(|column| {
                (
                    column.name.as_str(),
                    column.value.as_str(),
                    column.tooltip.as_str(),
                )
            })
            .collect();
        assert_eq!(
            columns,
            [
                ("5h", "16%", "5h: 16% · Resets 2h 36m"),
                ("7d", "40%", "7d: 40% · Resets 5d 4h"),
                ("Fable", "0%", "Fable: 0% · Resets 5d 4h"),
            ]
        );
        assert!(matches!(
            &blocks[2],
            Block::Current { active: Some(active), action: None, .. } if active == "Active"
        ));
        // The panel's note is gone, so nothing but the policy summary is text in a healthy panel.
        let texts: Vec<&str> = blocks
            .iter()
            .filter_map(|block| match block {
                Block::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(texts, ["Session defaults · Switch when eligible"]);
    }

    #[test]
    fn an_expired_login_shows_its_words_and_action_on_the_current_row() {
        let mut panel = panel();
        panel["session"]["usage"] = json!([]);
        panel["session"]["problem"] = json!({
            "message": "The saved login expired. Reconnect this account.",
            "action": "Reconnect",
        });
        let blocks = blocks(&panel, false);
        assert!(matches!(
            &blocks[2],
            // Its own words replace "Usage is unavailable for this login."
            Block::Current { action: Some(action), message: Some(message), .. }
                if action == "Reconnect"
                    && message == "The saved login expired. Reconnect this account."
        ));
        let texts: Vec<&str> = blocks
            .iter()
            .filter_map(|block| match block {
                Block::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(texts, ["Session defaults · Switch when eligible"]);
    }

    #[test]
    fn usage_rows_wrap_three_columns_a_line() {
        assert_eq!(usage_height(3), USAGE_LINE);
        assert_eq!(usage_height(4), USAGE_LINE * 2.0 + USAGE_LINE_GAP);
    }

    #[test]
    fn an_account_box_holds_its_name_message_and_usage() {
        let empty = ACCOUNT_PADDING_Y * 2.0 + 2.0 + ACCOUNT_NAME_LINE;
        assert_eq!(account_box_height(None, 0), empty);
        assert_eq!(
            account_box_height(None, 3),
            empty + ACCOUNT_GAP + USAGE_LINE
        );
        // A message wraps, so the box is as tall as its measured lines.
        assert_eq!(
            account_box_height(Some(PARAGRAPH.1 * 2.0), 3),
            empty + ACCOUNT_GAP + PARAGRAPH.1 * 2.0 + ACCOUNT_GAP + USAGE_LINE
        );
    }
}

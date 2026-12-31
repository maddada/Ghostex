//! One Updates card: the logo, name and what it is, one status word (Failed with a red dot), the
//! installed and newest versions, a line on what the update does or why it failed, and the footer
//! with the "Auto-update" switch and the card's one action.
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::{
    ButtonSize, ButtonVariant, ROW_PADDING_X, full_value_tooltip, settings_button_sized,
    settings_icon, short_version, small_switch_control,
};
use super::super::super::palette::SettingsPalette;
use super::super::agents::logos::{agent_logo, muted_fill};
use super::super::extensions::cards::CARD_MIN_HEIGHT;
use super::UpdatesTab;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    Animation, AnimationExt as _, AnyElement, ClipboardItem, Context, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Transformation, div, img, px, radians,
};
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};
use std::time::Duration;

fn text<'a>(item: &'a Value, key: &str) -> Option<&'a str> {
    item[key].as_str().filter(|text| !text.is_empty())
}

/// The item's logo: an agent's brand logo (Claude Swap and Codex Swap use Claude's and Codex's),
/// the app icon for Ghostex, else a Settings glyph.
pub(super) fn item_icon(p: &SettingsPalette, item: &Value, size: f32) -> AnyElement {
    let icon = text(item, "icon").unwrap_or_default();
    let brand = match icon {
        "claude-swap" => "claude",
        "codex-swap" => "codex",
        other => other,
    };
    if let Some(logo) = agent_logo(brand, size, p) {
        return logo;
    }
    if icon == "ghostex" {
        return img("app-icon.png")
            .size(px(size + 2.0))
            .flex_shrink_0()
            .into_any_element();
    }
    let glyph = match icon {
        "machine" => "modals/settings/device-desktop.svg",
        "trycua" => "modals/settings/device-desktop.svg",
        "spaceo" => "modals/settings/device-laptop.svg",
        "code" => "titlebar/brand-vscode.svg",
        "cef" => "modals/settings/browser.svg",
        "collab" => ghostex_gx_core::protocol::collab_icon::COLLAB_ICON_PATH,
        "easyConnect" => "modals/settings/plug-connected.svg",
        "extension" => "modals/settings/puzzle.svg",
        "node" => "modals/settings/brand-nodejs.svg",
        "uv" => "modals/settings/brand-python.svg",
        "gh" => "modals/settings/brand-github.svg",
        "glab" => "modals/settings/brand-gitlab.svg",
        "hex" => "modals/settings/microphone.svg",
        "geminiApi" => "agent-icons/gemini.svg",
        _ => "modals/settings/tools.svg",
    };
    settings_icon(glyph, size, p.foreground)
        .flex_shrink_0()
        .into_any_element()
}

/// The cards' logo tile: the item's logo on Settings' muted fill.
fn logo_tile(p: &SettingsPalette, item: &Value, tile: f32, logo: f32) -> AnyElement {
    div()
        .flex_shrink_0()
        .size(px(tile))
        .rounded(px(tile * 0.27))
        .bg(hsla(muted_fill(p)))
        .flex()
        .items_center()
        .justify_center()
        .child(item_icon(p, item, logo))
        .into_any_element()
}

/// The pills' shared shape: logo, then name, at one height and padding.
fn pill_base(p: &SettingsPalette, item: &Value, id: String) -> gpui::Stateful<gpui::Div> {
    h_flex()
        .id(SharedString::from(id))
        .flex_shrink_0()
        .items_center()
        .gap(px(6.0))
        .h(px(PILL_HEIGHT))
        .pl(px(8.0))
        .pr(px(11.0))
        .rounded_full()
        .text_size(px(12.0))
        .line_height(px(16.0))
        .child(item_icon(p, item, 13.0))
}

/// A small turning loader (an install or update that runs).
pub(crate) fn spinner(p: &SettingsPalette, id: &str, size: f32) -> AnyElement {
    settings_icon("modals/settings/loader-2.svg", size, p.muted)
        .flex_shrink_0()
        .with_animation(
            SharedString::from(format!("{id}-spin")),
            Animation::new(Duration::from_millis(1000))
                .repeat()
                .with_max_fps(crate::app::helpers::INDICATOR_MAX_FPS),
            |icon, delta| {
                icon.with_transformation(Transformation::rotate(radians(
                    delta * std::f32::consts::TAU,
                )))
            },
        )
        .into_any_element()
}

/// The pills' height.
pub(super) const PILL_HEIGHT: f32 = 28.0;

/// The version a pill or card shows, and the whole value when that was shortened (its tooltip).
/// A build id or hash is never shown whole (`long_value.rs`).
pub(super) fn shown_version(version: &str) -> (Option<String>, Option<String>) {
    let short = short_version(version);
    let full = (short.as_deref() != Some(version)).then(|| version.to_string());
    (short, full)
}

/// One Up to date pill: logo, name, and the version in the muted tone; a version too long to show
/// (a build id) is cut to its number, or left out, and is whole on hover.
pub(super) fn up_to_date_pill(p: &SettingsPalette, item: &Value) -> AnyElement {
    let name = text(item, "name").unwrap_or_default().to_string();
    let (version, full) = text(item, "installed")
        .map(shown_version)
        .unwrap_or((None, None));
    let pill = pill_base(
        p,
        item,
        format!("updates-pill-{}", text(item, "id").unwrap_or_default()),
    )
    .bg(hsla(muted_fill(p)))
    .child(
        div()
            .whitespace_nowrap()
            .font_weight(FontWeight::MEDIUM)
            .text_color(hsla(p.foreground_alpha(0.88)))
            .child(name.clone()),
    )
    .children(version.map(|version| {
        div()
            .whitespace_nowrap()
            .text_color(hsla(p.muted))
            .child(version)
    }));
    match full {
        Some(full) => full_value_tooltip(pill, format!("{name} {full}")).into_any_element(),
        None => pill.into_any_element(),
    }
}

/// One Not installed pill: logo and name. The pill is the button: hover shows it can be pressed,
/// a click installs it on its computer, and while that runs it shows a spinner, then moves to
/// where its new state belongs.
///
/// CDXC:Updates 2026-11-09 DECISION:
/// User: "please don't show Install next to each pill for something I can install in the update
/// page I dont like that". No "Install" word; the tooltip says "Install <name>".
pub(super) fn install_pill(
    p: &SettingsPalette,
    item: &Value,
    cx: &mut Context<UpdatesTab>,
) -> AnyElement {
    let id = text(item, "id").unwrap_or_default().to_string();
    let name = text(item, "name").unwrap_or_default().to_string();
    let installing = super::installing(item);
    let pill = pill_base(p, item, format!("updates-install-{id}"))
        .border_1()
        .border_color(hsla(p.hairline))
        .child(
            div()
                .whitespace_nowrap()
                .font_weight(FontWeight::MEDIUM)
                .text_color(hsla(p.foreground_alpha(0.78)))
                .child(name.clone()),
        );
    if installing {
        let step = ghostex_i18n::tr_sent(text(item, "progress").unwrap_or("Installing…"));
        return full_value_tooltip(
            pill.child(spinner(p, &format!("updates-installing-{id}"), 12.0)),
            format!("{name}: {step}"),
        )
        .into_any_element();
    }
    let hover = p.foreground_alpha(0.08);
    let mut tooltip = ghostex_i18n::tr_args("Install {name}", &[("name", &name)]);
    if let Some(note) = text(item, "note") {
        tooltip = format!("{tooltip}\n{}", ghostex_i18n::tr(note));
    }
    full_value_tooltip(
        pill.cursor_pointer()
            .hover(move |this| this.bg(hsla(hover))),
        tooltip,
    )
    .on_click(cx.listener(move |tab, _, _, cx| tab.install(&id, cx)))
    .into_any_element()
}

/// A row under the pills (Checking, or a version Ghostex can't read), laid out like a card's title.
pub(super) fn up_to_date_row(
    p: &SettingsPalette,
    item: &Value,
    detail: String,
    control: Option<AnyElement>,
) -> AnyElement {
    h_flex()
        .w_full()
        .min_w_0()
        .items_center()
        .gap(px(12.0))
        .px(px(ROW_PADDING_X))
        .py(px(12.0))
        .child(logo_tile(p, item, 30.0, 16.0))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(14.0))
                        .line_height(px(19.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(hsla(p.foreground))
                        .child(text(item, "name").unwrap_or_default().to_string()),
                )
                .child(
                    div()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(12.0))
                        .line_height(px(16.0))
                        .text_color(hsla(p.muted))
                        .child(crate::app::window::native_modal_kit::tr_text(detail)),
                ),
        )
        .children(control)
        .into_any_element()
}

/// A Linux Ghostex card's update (server/src/app_update/linux_install.rs): the command that updates
/// it (shown with Copy command, and Run in terminal when that computer's gxserver offers it; Ghostex
/// never runs it itself), the release page, and whether it is this computer or another one.
struct LinuxUpdate {
    command: Option<String>,
    /// The id Run in terminal sends (server/src/shown_commands/); `None` from an older gxserver.
    run_in_terminal: Option<String>,
    release_url: String,
    appimage: bool,
    here: bool,
    /// The saved remote machine's id for another computer's card.
    machine_id: Option<String>,
    computer: String,
    /// Update asks for that computer's sudo password in a popup (`passwordUpdate`,
    /// server/src/agent_cli/password_prompt.rs).
    password: bool,
    failed: bool,
}

impl LinuxUpdate {
    fn of(item: &Value) -> Option<Self> {
        let plan = item["linuxUpdate"].as_object()?;
        if !matches!(item["state"].as_str(), Some("available" | "failed")) {
            return None;
        }
        Some(Self {
            command: plan
                .get("command")
                .and_then(Value::as_str)
                .filter(|command| !command.trim().is_empty())
                .map(str::to_string),
            run_in_terminal: plan
                .get("runInTerminal")
                .and_then(Value::as_str)
                .filter(|id| !id.is_empty())
                .map(str::to_string),
            release_url: plan
                .get("releaseUrl")
                .and_then(Value::as_str)
                .unwrap_or(super::this_version::RELEASES_URL)
                .to_string(),
            appimage: plan.get("kind").and_then(Value::as_str) == Some("appimage"),
            here: item["computer"]
                .as_str()
                .is_none_or(|computer| computer == "local"),
            machine_id: text(item, "computer")
                .filter(|computer| *computer != "local")
                .map(str::to_string),
            computer: text(item, "computerName")
                .or(text(item, "name"))
                .unwrap_or(ghostex_i18n::tr("that computer"))
                .to_string(),
            password: item["passwordUpdate"] == true,
            failed: item["state"] == "failed",
        })
    }

    /// The card's line: what Update does, or what to do instead.
    fn line(&self) -> String {
        use ghostex_i18n::{tr, tr_args};
        let run_in_terminal = self.run_in_terminal.is_some();
        let computer: &[(&str, &str)] = &[("computer", &self.computer)];
        // Each text stands in its own call: extract-strings.mjs finds a `{computer}` only there.
        match (&self.command, self.appimage, self.here) {
            _ if self.password && self.here => {
                tr("It needs your password. Update asks for it first.").to_string()
            }
            _ if self.password => tr_args(
                "It needs the password on {computer}. Update asks for it first.",
                computer,
            ),
            (Some(_), _, true) if run_in_terminal => tr(
                "It needs your password. Run in terminal types it in for you, so you only press Enter. Any agent can check it first.",
            )
            .to_string(),
            (Some(_), _, false) if run_in_terminal => tr_args(
                "It needs the password on {computer}. Run in terminal types it in, so you only press Enter.",
                computer,
            ),
            (Some(_), _, true) => {
                tr("It needs your password, so run it in a terminal. Any agent can check it first.")
                    .to_string()
            }
            (Some(_), _, false) => tr_args(
                "It needs a password on {computer}, so run it in a terminal there.",
                computer,
            ),
            (None, true, true) => {
                tr("Update downloads the new version and restarts Ghostex.").to_string()
            }
            (None, true, false) => tr_args(
                "Open Ghostex on {computer} and use its update button.",
                computer,
            ),
            (None, false, _) => tr("Download the new version from the release page.").to_string(),
        }
    }

    /// Update runs here only for the AppImage, which downloads and swaps itself.
    fn appimage_here(&self) -> bool {
        self.here && self.appimage
    }
}

/// What an item is and how it was installed ("Agent · installer"), in the app's language: gxserver
/// sends it in English (packages/i18n/src/sent.rs).
fn kind_line(detail: &str) -> String {
    let parts: Vec<String> = detail.split(" · ").map(ghostex_i18n::tr_sent).collect();
    parts.join(" · ")
}

/// The status word beside the name; `None` for a plain update (its button says it).
fn status_word(item: &Value) -> Option<&'static str> {
    match item["state"].as_str() {
        Some("failed") => Some("Failed"),
        Some("needsYou") => Some("Needs you"),
        Some("updating") => Some("Updating"),
        Some("available") if item["major"] == true => Some("Major"),
        _ => None,
    }
}

impl UpdatesTab {
    pub(super) fn card(
        &self,
        p: &SettingsPalette,
        item: &Value,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = text(item, "id").unwrap_or_default().to_string();
        let state = text(item, "state").unwrap_or_default();
        let name = text(item, "name").unwrap_or_default().to_string();
        let failed = state == "failed";
        let updating = state == "updating";

        let title = h_flex()
            .w_full()
            .min_w_0()
            .items_center()
            .gap(px(10.0))
            .child(logo_tile(p, item, 30.0, 16.0))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(14.0))
                            .line_height(px(19.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(hsla(p.foreground))
                            .child(name.clone()),
                    )
                    .children(text(item, "detail").map(|detail| {
                        div()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(12.0))
                            .line_height(px(16.0))
                            .text_color(hsla(p.muted))
                            .child(kind_line(detail))
                    })),
            )
            .children(status_word(item).map(ghostex_i18n::tr).map(|word| {
                h_flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap(px(5.0))
                    .when(failed, |this| {
                        this.child(div().size(px(6.0)).rounded_full().bg(hsla(p.destructive)))
                    })
                    .text_size(px(12.0))
                    .line_height(px(16.0))
                    .text_color(hsla(p.muted))
                    .child(word)
            }));

        // A build id or hash shows as its version number, or not at all (`long_value.rs`).
        let installed_full = text(item, "installed");
        let latest_full = text(item, "latest");
        let installed_short = installed_full.and_then(short_version);
        let latest_short = latest_full.and_then(short_version);
        let shortened =
            installed_short.as_deref() != installed_full || latest_short.as_deref() != latest_full;
        // The whole values, on hover, when either was shortened.
        let full_versions = shortened.then(|| match (installed_full, latest_full) {
            (Some(installed), Some(latest)) if installed != latest => {
                format!("{installed} → {latest}")
            }
            (Some(version), _) | (None, Some(version)) => version.to_string(),
            (None, None) => String::new(),
        });
        let installed = installed_short.as_deref();
        let latest = latest_short.as_deref();
        let latest = if installed_full != latest_full && installed == latest {
            // Two builds of one version: still an update, say so without the ids.
            None
        } else {
            latest
        };
        let version = match (installed, latest, text(item, "summary")) {
            (_, _, Some(summary)) if latest.is_none() => Some(
                h_flex()
                    .gap(px(4.0))
                    .text_color(hsla(p.muted))
                    .children(installed.map(|installed| format!("{installed} ·")))
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_color(hsla(p.foreground))
                            .child(ghostex_i18n::tr_sent(summary)),
                    )
                    .into_any_element(),
            ),
            (Some(installed), Some(latest), _) if installed != latest => Some(
                h_flex()
                    .gap(px(5.0))
                    .text_color(hsla(p.muted))
                    .child(installed.to_string())
                    .child("→")
                    .child(
                        div()
                            .text_color(hsla(p.foreground))
                            .font_weight(FontWeight::MEDIUM)
                            .child(latest.to_string()),
                    )
                    .into_any_element(),
            ),
            (Some(installed), _, _) | (None, Some(installed), _) => Some(
                div()
                    .text_color(hsla(p.muted))
                    .child(installed.to_string())
                    .into_any_element(),
            ),
            _ => None,
        };

        let linux = LinuxUpdate::of(item);
        let switch = super::switch::SwitchOffer::of(item).filter(|_| !updating);
        if let Some(offer) = switch
            .as_ref()
            .filter(|_| self.confirm_switch.as_deref() == Some(id.as_str()))
        {
            return v_flex()
                .w_full()
                .min_w_0()
                .min_h(px(CARD_MIN_HEIGHT))
                .pt(px(12.0))
                .px(px(12.0))
                .pb(px(10.0))
                .gap(px(10.0))
                .rounded(px(MODAL_RADIUS_SECTION))
                .border_1()
                .border_color(hsla(p.hairline))
                .bg(hsla(p.raised))
                .child(title)
                .child(self.switch_confirmation(p, &id, offer, cx))
                .into_any_element();
        }
        let line = if updating {
            let step = text(item, "progress").unwrap_or("Updating…");
            Some(ghostex_i18n::tr_sent(step))
        } else if let Some(linux) = linux
            .as_ref()
            .filter(|linux| !(linux.password && linux.failed))
        {
            Some(linux.line())
        } else {
            text(item, "error")
                .or(text(item, "note"))
                .map(ghostex_i18n::tr_sent)
        };

        let action: Option<AnyElement> = if let Some(linux) = linux.as_ref().filter(|_| !updating) {
            self.linux_actions(p, &id, linux, cx)
        } else if updating {
            Some(
                h_flex()
                    .items_center()
                    .gap(px(6.0))
                    .text_size(px(12.0))
                    .text_color(hsla(p.muted))
                    .child(spinner(p, &format!("updates-updating-{id}"), 13.0))
                    .child(ghostex_i18n::tr("Updating"))
                    .into_any_element(),
            )
        } else if state == "needsYou" {
            let review = item.clone();
            Some(settings_button_sized(
                p,
                SharedString::from(format!("updates-review-{id}")),
                "Review…",
                None,
                ButtonVariant::Default,
                ButtonSize::Xs,
                false,
                None,
                move |tab: &mut Self, _window, cx| tab.review(&review, cx),
                cx,
            ))
        } else {
            let install = id.clone();
            let can_update = item["canUpdate"] == true;
            // The card's line already says why, unless it shows a failure there; only a gxserver
            // older than its `note`s leaves an update it can't run unexplained.
            let blocked = match text(item, "note") {
                Some(note) => text(item, "error").map(|_| note),
                None => Some(
                    "Ghostex on this machine is too old to run this update. Update Ghostex on it, then try again.",
                ),
            };
            let update = settings_button_sized(
                p,
                SharedString::from(format!("updates-update-{id}")),
                if failed { "Retry" } else { "Update" },
                None,
                ButtonVariant::Default,
                ButtonSize::Xs,
                !can_update,
                blocked.map(|reason| SharedString::from(ghostex_i18n::tr_sent(reason))),
                move |tab: &mut Self, _window, cx| tab.install(&install, cx),
                cx,
            );
            // Dismiss clears the failure here and in the top bar's Updates list (its red button)
            // until this item's next update (titlebar/updates_menu_rows.rs).
            Some(if failed {
                let (dismiss, error) = (
                    id.clone(),
                    text(item, "error").unwrap_or_default().to_string(),
                );
                h_flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(settings_button_sized(
                        p,
                        SharedString::from(format!("updates-dismiss-{id}")),
                        "Dismiss",
                        None,
                        ButtonVariant::Outline,
                        ButtonSize::Xs,
                        false,
                        None,
                        move |tab: &mut Self, _window, cx| tab.dismiss(&dismiss, &error, cx),
                        cx,
                    ))
                    .child(update)
                    .into_any_element()
            } else {
                update
            })
        };

        let auto = (item["canAuto"] == true).then(|| {
            let toggle = id.clone();
            let checked = self.auto(item);
            let tooltip = matches!(item["kind"].as_str(), Some("app" | "machine")).then(|| {
                SharedString::from(ghostex_i18n::tr(if item["endsSessions"] == true {
                    "Installs Ghostex updates while you're away, nothing is working, and no terminal is open. Idle agents end, your chats stay."
                } else {
                    "Installs Ghostex updates while you're away and no agent is working."
                }))
            });
            let auto_switch = small_switch_control(
                p,
                SharedString::from(format!("updates-auto-{id}")),
                ghostex_i18n::tr_args("Update {name} automatically", &[("name", &name)]),
                checked,
                false,
                tooltip,
                move |tab: &mut Self, enabled, _window, cx| tab.set_auto(&toggle, enabled, cx),
                cx,
            );
            let (auto_switch, auto_press) = auto_switch.into_row_parts();
            h_flex()
                .id(SharedString::from(format!("updates-auto-row-{id}")))
                .min_w_0()
                .items_center()
                .gap(px(6.0))
                .when_some(auto_press, |row, press| {
                    row.switch_row_press(switch_row_wash(p.foreground), false, press)
                })
                .child(auto_switch)
                .child(
                    div()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(12.0))
                        .text_color(hsla(p.muted))
                        .child(ghostex_i18n::tr("Auto-update")),
                )
        });

        v_flex()
            .w_full()
            .min_w_0()
            .min_h(px(CARD_MIN_HEIGHT))
            .pt(px(12.0))
            .px(px(12.0))
            .pb(px(10.0))
            .gap(px(8.0))
            .rounded(px(MODAL_RADIUS_SECTION))
            .border_1()
            .border_color(hsla(p.hairline))
            .bg(hsla(p.raised))
            .child(title)
            .children(version.map(|version| {
                let row = div()
                    .id(SharedString::from(format!("updates-version-{id}")))
                    .min_w_0()
                    .font_family(MODAL_MONO_FONT)
                    .text_size(px(12.0))
                    .line_height(px(16.0))
                    .child(version);
                match full_versions.clone() {
                    Some(full) => full_value_tooltip(row, full).into_any_element(),
                    None => row.into_any_element(),
                }
            }))
            .children(line.map(|line| {
                div()
                    .min_w_0()
                    // What to do about an update Ghostex can't run is read in full.
                    .when(item["canUpdate"] == true || updating, |line| {
                        line.line_clamp(2).text_ellipsis()
                    })
                    .text_size(px(12.0))
                    .line_height(px(16.5))
                    .text_color(hsla(p.foreground_alpha(0.7)))
                    .child(ghostex_i18n::tr_sent(&line))
            }))
            .children(
                linux
                    .as_ref()
                    .and_then(|linux| linux.command.clone())
                    .map(|command| {
                        self.keep_command_lines(div(), cx)
                            .id(SharedString::from(format!("updates-linux-command-{id}")))
                            .min_w_0()
                            .px(px(8.0))
                            .py(px(6.0))
                            .rounded(px(6.0))
                            .border_1()
                            .border_color(hsla(p.hairline))
                            .bg(hsla(p.surface))
                            .font_family(MODAL_MONO_FONT)
                            .text_size(px(12.0))
                            .line_height(px(super::still::COMMAND_LINE))
                            .text_color(hsla(p.foreground))
                            .child(command)
                    }),
            )
            // Its own row: the footer has no room for a third button.
            .children(
                switch
                    .as_ref()
                    .map(|_| h_flex().w_full().child(self.switch_button(p, &id, cx))),
            )
            .child(
                h_flex()
                    .mt_auto()
                    .w_full()
                    .min_h(px(26.0))
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(match linux.as_ref() {
                        Some(linux) => div().min_w_0().child(release_link(
                            p,
                            &id,
                            linux.release_url.clone(),
                            cx,
                        )),
                        None => div().min_w_0().children(auto),
                    })
                    .children(action),
            )
            .into_any_element()
    }
}

/// The release page, as a plain link at the card's footer.
fn release_link(
    p: &SettingsPalette,
    id: &str,
    url: String,
    cx: &mut Context<UpdatesTab>,
) -> AnyElement {
    let hover = p.foreground;
    div()
        .id(SharedString::from(format!("updates-release-page-{id}")))
        .cursor_pointer()
        .underline()
        .text_size(px(12.0))
        .text_color(hsla(p.muted))
        .hover(move |this| this.text_color(hsla(hover)))
        .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&url)))
        .child(ghostex_i18n::tr("Release page"))
        .into_any_element()
}

impl UpdatesTab {
    /// A Linux Ghostex card's buttons: Copy command when there is one, and Run in terminal when its
    /// gxserver offers it (a Main Hub terminal on that computer with the command typed in); Update
    /// only for this computer's AppImage, which opens its own download-and-swap dialog.
    fn linux_actions(
        &self,
        p: &SettingsPalette,
        id: &str,
        linux: &LinuxUpdate,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let mut buttons: Vec<AnyElement> = Vec::new();
        if let Some(command) = linux.command.clone() {
            let copied = self.linux_command_copied.as_deref() == Some(id);
            let copied_id = id.to_string();
            buttons.push(settings_button_sized(
                p,
                SharedString::from(format!("updates-linux-copy-{id}")),
                if copied { "Copied" } else { "Copy command" },
                None,
                if linux.run_in_terminal.is_some() || linux.password {
                    ButtonVariant::Outline
                } else {
                    ButtonVariant::Default
                },
                ButtonSize::Xs,
                false,
                None,
                move |tab: &mut Self, _window, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(command.clone()));
                    tab.linux_command_copied = Some(copied_id.clone());
                    cx.notify();
                },
                cx,
            ));
        }
        if linux.password {
            // Update itself asks for the password, so Run in terminal would be the same action twice.
            let install = id.to_string();
            buttons.push(settings_button_sized(
                p,
                SharedString::from(format!("updates-update-{id}")),
                if linux.failed { "Retry" } else { "Update" },
                None,
                ButtonVariant::Default,
                ButtonSize::Xs,
                false,
                None,
                move |tab: &mut Self, _window, cx| tab.install(&install, cx),
                cx,
            ));
        } else if let Some(command_id) = linux
            .run_in_terminal
            .clone()
            .filter(|_| linux.command.is_some())
        {
            let machine_id = (!linux.here).then(|| linux.machine_id.clone()).flatten();
            buttons.push(settings_button_sized(
                p,
                SharedString::from(format!("updates-linux-run-{id}")),
                "Run in terminal",
                None,
                ButtonVariant::Default,
                ButtonSize::Xs,
                false,
                None,
                move |tab: &mut Self, _window, cx| {
                    tab.post(
                        json!({
                            "type": "openShownCommandTerminal",
                            "commandId": command_id,
                            "machineId": machine_id,
                        }),
                        cx,
                    );
                },
                cx,
            ));
        }
        if linux.appimage_here() {
            buttons.push(settings_button_sized(
                p,
                SharedString::from(format!("updates-update-{id}")),
                "Update",
                None,
                ButtonVariant::Default,
                ButtonSize::Xs,
                false,
                None,
                |tab: &mut Self, _window, cx| {
                    tab.post(json!({ "type": "openLinuxAppImageUpdate" }), cx);
                },
                cx,
            ));
        }
        (!buttons.is_empty()).then(|| {
            h_flex()
                .items_center()
                .gap(px(6.0))
                .children(buttons)
                .into_any_element()
        })
    }
}

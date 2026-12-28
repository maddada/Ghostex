//! The System, Notifications and Advanced groups of General: Auto Sleep, Power, Sounds, Sleeping
//! Sessions and Experimental.
use super::super::super::super::native_modal_kit::hsla;
use super::super::super::catalog::SettingOption;
use super::super::super::fields::{
    Chip, PageAction, RowSpec, SoundFieldMode, action_buttons_field, chips_field, reset_key,
    select_field, setting_row, settings_section, sound_field, toggle_color_field,
    toggle_field_with,
};
use super::super::super::page::PageBlock;
use super::super::super::palette::SettingsPalette;
use super::super::super::store::post_store_message;
use super::{GeneralCx, GeneralTab, save};
use ghostex_settings_catalog::NOTIFICATION_SOUND_VOLUME_KEY;
use gpui::{
    AnyElement, Context, IntoElement as _, ParentElement as _, Styled as _, Window, div, px,
};
use serde_json::{Map, Value, json};
use std::rc::Rc;

fn auto_sleep_section(
    page: &mut GeneralTab,
    g: &GeneralCx,
    window: &mut Window,
    cx: &mut Context<GeneralTab>,
) -> Option<PageBlock> {
    if !g.search.subsection_visible("autoSleep") {
        return None;
    }
    let s = "autoSleep";
    let options = g.options("AUTO_SLEEP_IDLE_MINUTE_OPTIONS");
    let mut rows: Vec<AnyElement> = Vec::new();
    // CDXC:Settings 2026-10-29 DECISION (cleanup Q17): one Views auto sleep after row sets the four
    // per-view times, which stay under Show Advanced; Mixed shows while they differ.
    const VIEW_KEYS: [&str; 4] = [
        "autoSleepCodeEditorIdleMinutes",
        "autoSleepGitEditorIdleMinutes",
        "autoSleepProjectEditorIdleMinutes",
        "autoSleepBrowserIdleMinutes",
    ];
    if g.visible(s, "autoSleepViews") {
        let values: Vec<String> = VIEW_KEYS
            .iter()
            .map(|key| g.values.number_string(key))
            .collect();
        let mut view_options = options.clone();
        let value = if values.iter().all(|value| *value == values[0]) {
            values[0].clone()
        } else {
            view_options.push(SettingOption {
                label: "Mixed".to_string(),
                value: "mixed".to_string(),
            });
            "mixed".to_string()
        };
        let spec = g
            .spec(
                "autoSleepViews",
                "Views auto sleep after",
                "When inactive VS Code, Git, Project and Browser panes sleep, or Off, which also keeps them awake when more than three views are open. Sets the four per-view times, Browser sleeps after on Settings > Browser among them.",
            )
            .modified(VIEW_KEYS.iter().any(|key| g.values.is_modified(key)));
        let reset: PageAction<GeneralTab> = Rc::new(|page: &mut GeneralTab, _window, cx| {
            let store = page.store.clone();
            store.update(cx, |store, cx| {
                for key in VIEW_KEYS {
                    store.reset_setting(key, cx);
                }
            });
        });
        rows.push(select_field(
            page,
            &g.p,
            "autoSleepViews",
            spec,
            Some(reset),
            &view_options,
            &value,
            None,
            |page: &mut GeneralTab, next, _window, cx| {
                let Ok(minutes) = next.parse::<f64>() else {
                    return;
                };
                let mut patch = Map::new();
                for key in VIEW_KEYS {
                    patch.insert(key.to_string(), json!(minutes as i64));
                }
                let store = page.store.clone();
                store.update(cx, |store, cx| {
                    store.apply_patch(patch, "settings:control", cx)
                });
            },
            window,
            cx,
        ));
    }
    for (key, label, description) in [
        (
            "autoSleepCodeEditorIdleMinutes",
            "VS Code sleeps after",
            "Choose when inactive VS Code panes sleep, or turn Auto Sleep off. Off also keeps Code awake when more than three views are open.",
        ),
        (
            "autoSleepGitEditorIdleMinutes",
            "Git sleeps after",
            "Choose when inactive Git panes sleep, or turn Auto Sleep off.",
        ),
        (
            "autoSleepProjectEditorIdleMinutes",
            "Project sleeps after",
            "Choose when inactive Project panes sleep, or turn Auto Sleep off. Off also keeps Files and other project views awake when more than three views are open.",
        ),
        (
            "autoSleepAgentIdleMinutes",
            "Terminal-based agents sleep after",
            "Choose when idle Terminal-based agent chats sleep, or turn Auto Sleep off. Native chats don't use this: Ghostex stops their idle agents by itself and starts them again when you send a message.",
        ),
    ] {
        rows.extend(page.number_select(
            g,
            s,
            key,
            label,
            description,
            options.clone(),
            false,
            window,
            cx,
        ));
        // Browser sleeps after is on Settings > Browser since 2026-11-26 (browser.rs); Views auto
        // sleep after above still sets it with the other three.
        if key == "autoSleepProjectEditorIdleMinutes" {
            rows.extend(page.toggle(
                g,
                s,
                "keepViewsLoaded",
                "Keep views loaded",
                "Keep the side panel views you open loaded when you switch projects or workspaces, without the three-view limit or the previous project's time limit. Auto Sleep and Sleep still apply. Uses more memory.",
                false,
                cx,
            ));
            // CDXC:Settings 2026-11-11 DECISION in model.rs (`RailTier`, Q2511): moved here from Sidebar & Sessions; it is a sleep timer for the project you left.
            rows.extend(page.slider(
                g,
                s,
                "projectSwitchKeepAliveMinutes",
                "Keep the last project running for (minutes)",
                "After you switch to another project or Space, keep the terminals, chats, and view that were open in the previous project running for this many minutes so switching back is instant. 0 releases them right away. Keep views loaded (Auto Sleep) keeps every side panel view until its Auto Sleep time instead.",
                (
                    g.number("MIN_PROJECT_SWITCH_KEEP_ALIVE_MINUTES"),
                    g.number("MAX_PROJECT_SWITCH_KEEP_ALIVE_MINUTES"),
                    1.0,
                ),
                false,
                window,
                cx,
            ));
        }
    }
    if g.values.f64("autoSleepAgentIdleMinutes") > 0.0 {
        rows.extend(page.toggle(
            g,
            s,
            "autoSleepRequireAgentResumeCommand",
            "Only sleep Terminal-based agents that can be resumed",
            "Only auto-sleep Terminal-based agent chats Ghostex can wake with a resume command.",
            true,
            cx,
        ));
        rows.extend(page.toggle(
            g,
            s,
            "autoSleepFavoriteAgentSessions",
            "Sleep favourite Terminal-based chats too",
            "Allow favorite Terminal-based agent chats to auto-sleep.",
            true,
            cx,
        ));
    }
    settings_section(
        &g.p,
        g.section_title("autoSleep", "Auto Sleep"),
        None,
        None,
        rows,
    )
    .map(|section| PageBlock::section("autoSleep", section))
}

fn power_section(
    page: &mut GeneralTab,
    g: &GeneralCx,
    window: &mut Window,
    cx: &mut Context<GeneralTab>,
) -> Option<PageBlock> {
    if !g.search.subsection_visible("power") {
        return None;
    }
    let s = "power";
    let mut rows: Vec<AnyElement> = Vec::new();
    // CDXC:KeepAwake 2026-12-08 DECISION: Keep Awake left Experimental (Q829). Keep awake for
    // working sessions, Let the display sleep and Keep Awake lasts show as everyday Power rows on
    // macOS; the finer-grained triggers and menu toggle stay under Power User Flags.
    // Since 2026-12-19 Keep awake for working sessions comes under Always keep this computer awake
    // and shows where it adds something to it (store.rs `hidden_keep_awake_keys`).
    rows.extend(page.toggle(
        g,
        s,
        "keepAwakeAlways",
        "Always keep this computer awake",
        "It does not go to sleep by itself while Ghostex is open, even with no session running, so your phone and other computers can always reach it. The screen still turns off and locks as usual, and closing a laptop's lid still puts it to sleep.",
        false,
        cx,
    ));
    rows.extend(page.toggle(
        g,
        s,
        "keepAwakeWhileWorkingSessions",
        "Keep awake for working sessions",
        "Keep the computer awake while sessions are working and for 20 minutes after.",
        true,
        cx,
    ));
    rows.extend(page.toggle(
        g,
        s,
        "keepAwakeScreenUnlocked",
        "Keep the screen from locking",
        "The screen stays on and does not lock by itself while Ghostex is open, so anyone who walks up to this computer can use it. You can still lock it yourself.",
        false,
        cx,
    ));
    rows.extend(page.toggle(
        g,
        s,
        "keepAwakeAllowDisplaySleep",
        "Let the display sleep while Keep Awake is on",
        "Keep the computer awake but allow the display to turn off.",
        false,
        cx,
    ));
    rows.extend(page.number_select(
        g,
        s,
        "keepAwakeDefaultDurationMinutes",
        "Keep Awake lasts",
        "Choose the duration Keep Awake uses by default.",
        g.options("KEEP_AWAKE_DURATION_OPTIONS"),
        false,
        window,
        cx,
    ));
    rows.extend(page.toggle(
        g,
        s,
        "hideKeepAwakeTitlebarControl",
        "Hide Keep Awake from the sidebar menu",
        "Hide the Keep Awake entry from the sidebar menu.",
        false,
        cx,
    ));
    rows.extend(page.toggle(g, s, "keepAwakePreventLidSleep", "Prevent lid-close sleep", "Optional. When Keep Awake is on, Ghostex can install a small privileged helper once so closing the lid stays awake only for that active keep-awake session. Keep Awake itself remains off until you enable it.", false, cx));
    rows.extend(page.toggle(g, s, "keepAwakeRemoteDisplay", "Keep Remote screen available with the lid closed", "With Prevent lid-close sleep and Remote screen on, Keep Awake asks macOS to keep a display awake. This uses more battery and can delay automatic locking.", false, cx));
    const ACTIVATION: [(&str, &str); 2] = [
        ("keepAwakeActivateOnLaunch", "On launch"),
        ("keepAwakeActivateOnExternalDisplay", "External display"),
    ];
    let activation_chips = ACTIVATION
        .iter()
        .filter(|(key, _)| g.chip_visible(s, key))
        .count();
    if activation_chips > 0
        && (g.any_visible(s, &["keepAwakeActivation"])
            || !g.search.is_searching()
            || ACTIVATION.iter().any(|(key, _)| g.visible(s, key)))
    {
        let chips: Vec<Chip> = ACTIVATION
            .iter()
            .filter(|(key, _)| g.chip_visible(s, key))
            .map(|(key, label)| Chip {
                id: key,
                label,
                on: g.values.bool(key),
            })
            .collect();
        let spec = g
            .spec(
                "keepAwakeActivation",
                "Turn on automatically",
                "When Keep Awake turns itself on: when Ghostex launches or when an external display is connected.",
            )
            .modified(ACTIVATION.iter().any(|(key, _)| g.values.is_modified(key)));
        let reset: PageAction<GeneralTab> = Rc::new(|page: &mut GeneralTab, _window, cx| {
            let store = page.store.clone();
            store.update(cx, |store, cx| {
                for (key, _) in ACTIVATION {
                    store.reset_setting(key, cx);
                }
            });
        });
        rows.push(chips_field(
            &g.p,
            g.pass_id("keepAwakeActivation", "keepAwakeActivationFlags"),
            spec,
            Some(reset),
            chips,
            |page: &mut GeneralTab, key, on, _window, cx| save(page, key, json!(on), cx),
            cx,
        ));
    }
    const DEACTIVATION: [(&str, &str); 2] = [
        ("keepAwakeDeactivateOnLowPowerMode", "Low Power Mode"),
        ("keepAwakeDeactivateOnUserSwitch", "User switch"),
    ];
    const BATTERY: &str = "keepAwakeBatteryThresholdPercent";
    let threshold = g.values.f64(BATTERY);
    let battery_chip = g.chip_visible(s, BATTERY);
    let deactivation_chips = DEACTIVATION
        .iter()
        .filter(|(key, _)| g.chip_visible(s, key))
        .count()
        + usize::from(battery_chip);
    if deactivation_chips > 0
        && (g.any_visible(s, &["keepAwakeDeactivation"])
            || !g.search.is_searching()
            || g.visible(s, BATTERY)
            || DEACTIVATION.iter().any(|(key, _)| g.visible(s, key)))
    {
        let mut chips: Vec<Chip> = DEACTIVATION
            .iter()
            .filter(|(key, _)| g.chip_visible(s, key))
            .map(|(key, label)| Chip {
                id: key,
                label,
                on: g.values.bool(key),
            })
            .collect();
        if battery_chip {
            chips.push(Chip {
                id: BATTERY,
                label: "Low battery",
                on: threshold > 0.0,
            });
        }
        let spec = g
            .spec(
                "keepAwakeDeactivation",
                "Turn off automatically",
                "When Keep Awake turns itself off: in Low Power Mode, when this user session is no longer active, or below a battery level.",
            )
            .modified(
                DEACTIVATION.iter().any(|(key, _)| g.values.is_modified(key))
                    || g.values.is_modified(BATTERY),
            );
        let reset: PageAction<GeneralTab> = Rc::new(|page: &mut GeneralTab, _window, cx| {
            let store = page.store.clone();
            store.update(cx, |store, cx| {
                for (key, _) in DEACTIVATION {
                    store.reset_setting(key, cx);
                }
                store.reset_setting(BATTERY, cx);
            });
        });
        rows.push(chips_field(
            &g.p,
            g.pass_id("keepAwakeDeactivation", "keepAwakeDeactivationFlags"),
            spec,
            Some(reset),
            chips,
            |page: &mut GeneralTab, key, on, _window, cx| {
                if key == BATTERY {
                    save(page, key, json!(if on { 20 } else { 0 }), cx)
                } else {
                    save(page, key, json!(on), cx)
                }
            },
            cx,
        ));
    }
    let battery: Vec<SettingOption> = std::iter::once(SettingOption {
        label: "Off".to_string(),
        value: "0".to_string(),
    })
    .chain((0..17).map(|index| {
        let percent = 10 + index * 5;
        SettingOption {
            label: format!("{percent}%"),
            value: percent.to_string(),
        }
    }))
    .collect();
    if threshold > 0.0 {
        let levels: Vec<SettingOption> = battery
            .into_iter()
            .filter(|option| option.value != "0")
            .collect();
        rows.extend(page.number_select(
            g,
            s,
            BATTERY,
            "Battery level",
            "Stop preventing sleep below this battery level.",
            levels,
            true,
            window,
            cx,
        ));
    }
    settings_section(&g.p, g.section_title("power", "Power"), None, None, rows)
        .map(|section| PageBlock::section("power", section))
}

fn post(page: &mut GeneralTab, kind: &str, cx: &mut Context<GeneralTab>) {
    let store = page.store.clone();
    post_store_message(&store, json!({ "type": kind }), cx);
}

fn sounds_section(
    page: &mut GeneralTab,
    g: &GeneralCx,
    window: &mut Window,
    cx: &mut Context<GeneralTab>,
) -> Option<PageBlock> {
    if !g.search.subsection_visible("sounds") {
        return None;
    }
    let s = "sounds";
    let p = g.p;
    let mut rows: Vec<AnyElement> = Vec::new();
    // CDXC:Settings 2026-10-29 DECISION (cleanup Q18): Show notification on terminal bell moved here from Terminal.
    rows.extend(page.toggle(
        g,
        s,
        "showNotificationOnTerminalBell",
        "Show notification on terminal bell",
        "Treat terminal bell events as session attention.",
        false,
        cx,
    ));
    // CDXC:Settings 2026-09-09 DECISION: the notification toggle leads Sounds, the two sound pickers sit together under it.
    if g.visible(s, "showMacOSAttentionNotifications") {
        let spec = g.spec(
            "showMacOSAttentionNotifications",
            "System notification when a session needs you",
            "Show a system notification when a session needs attention.",
        );
        rows.push(toggle_field_with(
            &p,
            "showMacOSAttentionNotifications",
            spec,
            g.values.bool("showMacOSAttentionNotifications"),
            Some(reset_key::<GeneralTab>("showMacOSAttentionNotifications")),
            |page: &mut GeneralTab, checked, _window, cx| {
                save(page, "showMacOSAttentionNotifications", json!(checked), cx);
                if checked {
                    post(page, "requestMacOSNotificationPermission", cx);
                }
            },
            cx,
        ));
    }
    rows.extend(page.toggle(
        g,
        s,
        "showAppIconUnreadBadge",
        "Unread count on app icon",
        "Show the unread notification count on the app icon in the Dock or taskbar.",
        false,
        cx,
    ));
    // CDXC:Notifications 2026-11-06 WHY: Alert me for sits under the notification switch: it
    // decides which attentions get the finished sound and the system notification
    // (packages/gx-core/src/attention.rs `AttentionAlerts`).
    if g.visible(s, "attentionAlertsFor") {
        let spec = g.spec(
            "attentionAlertsFor",
            "Alert me for",
            "A red dot (an approval, a stuck or blocked session) always alerts. All plays the sound and shows the system notification whenever an agent finishes, and for a coordinator only once none of its workers is still working; Needs you only does that only when it asks you something, waits for approval, or ends with Blocked or Needs you. Workers follow the Workers setting instead. The bell keeps a row either way.",
        );
        rows.extend(page.segmented(
            g,
            s,
            "attentionAlertsFor",
            spec,
            Some(reset_key::<GeneralTab>("attentionAlertsFor")),
            g.options("ATTENTION_ALERTS_FOR_OPTIONS"),
            cx,
        ));
    }
    // CDXC:Notifications 2026-11-14 DECISION: User (Q3247 on the worker-notifications page): one
    // Workers choice under Alert me for, Off by default, brings a coordinator's workers' news back
    // as rows (Silent) or alerts (Sound); gxserver applies it (server/src/worker_alerts.rs).
    if g.visible(s, "workerNotifications") {
        let spec = g.spec(
            "workerNotifications",
            "Workers",
            "How a coordinator's workers reach you. A worker shows only a yellow dot while it works, and its built-in questions go to the coordinator that started it first; one still waiting after a minute moves into that coordinator's Inbox. Off: when workers finish, can't take a message, stop moving or hit an error, only their coordinator is told, with no bell alerts. Silent: those also show in the bell, without the sound or system notification. Sound: they alert like any other agent. Any worker question sent to your coordinator's Inbox (Blocked, Pings, Live pages, or a built-in question still waiting after a minute), plus approvals, every account out of usage and a sign-in that stopped working, always reach you via the coordinator.",
        );
        rows.extend(page.segmented(
            g,
            s,
            "workerNotifications",
            spec,
            Some(reset_key::<GeneralTab>("workerNotifications")),
            g.options("WORKER_NOTIFICATIONS_OPTIONS"),
            cx,
        ));
    }
    // CDXC:Notifications 2026-12-06 DECISION (W281, Q713-Q716 in server/src/client_presence.rs):
    // on by default; gxserver holds phone push notifications while active in Ghostex on this or
    // any connected computer and resumes after 2 minutes away.
    rows.extend(page.toggle(
        g,
        s,
        "quietPhoneWhileActive",
        "Quiet the phone while I'm at a computer",
        "Pause phone push notifications while you are typing, clicking or focusing Ghostex on this or any connected computer. Phone pushes resume after 2 minutes away. Approval requests, alerts to check an action was you, and the Lock Screen Live Activity still go through.",
        false,
        cx,
    ));
    // CDXC:Notifications 2026-11-01 DECISION: User (Q929): "keep the color and the switch in same row in settings. only show color picker if toggled on."
    if g.visible(s, "showFinishedWorkBorder") || g.visible(s, "finishedWorkBorderColor") {
        let spec = g
            .spec(
                "showFinishedWorkBorder",
                "Finished-work border",
                "Outline a session's pane in a colour when its agent finishes work or needs you, until you look at it. The sidebar dot, sounds and notifications stay either way.",
            )
            .modified(
                g.values.is_modified("showFinishedWorkBorder")
                    || g.values.is_modified("finishedWorkBorderColor"),
            );
        let color = g.values.string("finishedWorkBorderColor");
        rows.push(toggle_color_field(
            page,
            &p,
            "showFinishedWorkBorder",
            "finishedWorkBorderColor",
            spec,
            g.values.bool("showFinishedWorkBorder"),
            &color,
            window,
            cx,
        ));
    }
    if g.visible(s, "resetExpirySystemNotifications") {
        let spec = g.spec(
            "resetExpirySystemNotifications",
            "Warn before a banked usage reset expires",
            "Show a system notification when a banked Claude or Codex usage reset expires within 3 days and again within 24 hours. The red notification in the bell stays either way.",
        );
        rows.push(toggle_field_with(
            &p,
            "resetExpirySystemNotifications",
            spec,
            g.values.bool("resetExpirySystemNotifications"),
            Some(reset_key::<GeneralTab>("resetExpirySystemNotifications")),
            |page: &mut GeneralTab, checked, _window, cx| {
                save(page, "resetExpirySystemNotifications", json!(checked), cx);
                if checked {
                    post(page, "requestMacOSNotificationPermission", cx);
                }
            },
            cx,
        ));
    }
    if g.visible(s, "completionSound") {
        let spec = g.spec(
            "completionSound",
            "Agent finished sound",
            "The sound when an agent finishes a task, or Off.",
        );
        let value = g.values.string("completionSound");
        rows.push(sound_field(
            page,
            &p,
            "completionSound",
            spec,
            Some(reset_key::<GeneralTab>("completionSound")),
            SoundFieldMode::AllowOff,
            None,
            &value,
            window,
            cx,
        ));
    }
    if g.visible(s, "needsYouSound") {
        let spec = g.spec(
            "needsYouSound",
            "Agent needs you sound",
            "The sound when an agent asks a question, waits for approval, or needs you, or Off. Same as finished plays Agent finished sound.",
        );
        let value = g.values.string("needsYouSound");
        let finished = g.values.string("completionSound");
        rows.push(sound_field(
            page,
            &p,
            "needsYouSound",
            spec,
            Some(reset_key::<GeneralTab>("needsYouSound")),
            SoundFieldMode::FollowFinishedOrOff,
            Some(&finished),
            &value,
            window,
            cx,
        ));
    }
    if g.visible(s, "actionCompletionSound") {
        let spec = g.spec(
            "actionCompletionSound",
            "Command finished sound",
            "The sound when a command run from the Commands pane finishes.",
        );
        let value = g.values.string("actionCompletionSound");
        rows.push(sound_field(
            page,
            &p,
            "actionCompletionSound",
            spec,
            Some(reset_key::<GeneralTab>("actionCompletionSound")),
            SoundFieldMode::Required,
            None,
            &value,
            window,
            cx,
        ));
    }
    let below_the_sounds = rows.len();
    rows.extend(page.slider(
        g,
        s,
        NOTIFICATION_SOUND_VOLUME_KEY,
        "Sound volume",
        "How loud Ghostex plays its sounds, in percent: 0 is silent, 100 is full volume. It covers the agent finished, agent needs you, command finished, not-moving and copy sounds.",
        (
            g.number("MIN_NOTIFICATION_SOUND_VOLUME_PERCENT"),
            g.number("MAX_NOTIFICATION_SOUND_VOLUME_PERCENT"),
            g.number("NOTIFICATION_SOUND_VOLUME_PERCENT_STEP"),
        ),
        false,
        window,
        cx,
    ));
    rows.extend(page.toggle(
        g,
        s,
        "copySound",
        "Copy sound",
        "Play a short sound when copying to the clipboard, including text from the chat composer.",
        false,
        cx,
    ));
    // CDXC:Notifications 2026-05-11-01:14: the test runs the real completion alert path.
    if g.visible(s, "attentionNotificationActions") {
        let spec = RowSpec::new("Test alerts")
            .description("Play the agent finished sound and show the notification as they are set now, or open the system's notification settings for Ghostex.");
        let test: PageAction<GeneralTab> =
            Rc::new(|page: &mut GeneralTab, _window, cx| post(page, "testAgentTaskCompletion", cx));
        let settings: PageAction<GeneralTab> = Rc::new(|page: &mut GeneralTab, _window, cx| {
            post(page, "openMacOSNotificationSettings", cx)
        });
        rows.push(action_buttons_field(
            &p,
            "attentionNotificationActions",
            spec,
            vec![
                ("Play a test alert", test),
                ("System notification settings", settings),
            ],
            cx,
        ));
    }
    if !rows.is_empty()
        && let Some(row) = sounds_download_row(page, &p, cx)
    {
        rows.insert(below_the_sounds, row);
    }
    settings_section(
        &p,
        g.section_title("notifications", "Sounds"),
        None,
        None,
        rows,
    )
    .map(|section| PageBlock::section("notifications", section))
}

/// The sounds nobody picked are not in the app (packages/first-use/parts.json): how their download
/// goes after someone played one, with Try again when it failed (`gpui_sounds_download_message`).
fn sounds_download_row(
    page: &GeneralTab,
    p: &SettingsPalette,
    cx: &mut Context<GeneralTab>,
) -> Option<AnyElement> {
    let download = page.store.read(cx).host_payload("soundsDownload")?;
    let title = download.get("title")?.as_str()?.to_string();
    let description = download
        .get("description")
        .and_then(Value::as_str)
        .map(str::to_string);
    if download.get("failed").and_then(Value::as_bool) != Some(true) {
        let done = div()
            .text_size(px(13.0))
            .text_color(hsla(p.muted))
            .child(description.unwrap_or_default())
            .into_any_element();
        return Some(setting_row(
            p,
            "soundsDownload",
            RowSpec::new(title),
            None,
            done,
            cx,
        ));
    }
    let sound = download.get("sound").cloned().unwrap_or_default();
    let again: PageAction<GeneralTab> = Rc::new(move |page: &mut GeneralTab, _window, cx| {
        let store = page.store.clone();
        let volume = store.read(cx).f64(NOTIFICATION_SOUND_VOLUME_KEY);
        post_store_message(
            &store,
            json!({ "sound": sound, "type": "playCompletionSoundPreview", "volume": volume }),
            cx,
        );
    });
    let spec = RowSpec::new(title).hint(description.unwrap_or_default());
    Some(action_buttons_field(
        p,
        "soundsDownload",
        spec,
        vec![("Try again", again)],
        cx,
    ))
}

/// What selecting a sleeping session does, on the Sessions page. Its two Dim switches are on the
/// Sidebar page since CDXC:Settings 2026-12-08 (sidebar_look/page.rs).
pub(super) fn sleeping_sessions_section(
    page: &mut GeneralTab,
    g: &GeneralCx,
    cx: &mut Context<GeneralTab>,
) -> Option<PageBlock> {
    if !g.search.subsection_visible("sleepingSessions") {
        return None;
    }
    let mut rows: Vec<AnyElement> = Vec::new();
    rows.extend(page.bool_choice(
        g,
        "sleepingSessions",
        "wakeSleepingSessionsOnSelect",
        "Selecting a sleeping session",
        "Wakes it: a sleeping session wakes as soon as you select it. Shows Resume: it opens with a Resume button instead, so switching sessions does not wake it by accident.",
        [("Wakes it", true), ("Shows Resume", false)],
        false,
        cx,
    ));
    settings_section(
        &g.p,
        g.section_title("sleepingSessions", "Sleeping Sessions"),
        None,
        None,
        rows,
    )
    .map(|section| PageBlock::section("sleepingSessions", section))
}

/// The Power & Sleep page (the old System group: CDXC:Settings 2026-10-29 in model.rs).
pub(super) fn power_sleep_sections(
    page: &mut GeneralTab,
    g: &GeneralCx,
    window: &mut Window,
    cx: &mut Context<GeneralTab>,
) -> Vec<PageBlock> {
    [
        super::computer_startup::computer_startup_section(page, g, cx),
        super::memory_guard::memory_guard_section(page, g, cx),
        auto_sleep_section(page, g, window, cx),
        power_section(page, g, window, cx),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// The Notifications page.
pub(super) fn notifications_sections(
    page: &mut GeneralTab,
    g: &GeneralCx,
    window: &mut Window,
    cx: &mut Context<GeneralTab>,
) -> Vec<PageBlock> {
    [
        sounds_section(page, g, window, cx),
        super::muted::muted_section(page, g, cx),
    ]
    .into_iter()
    .flatten()
    .collect()
}

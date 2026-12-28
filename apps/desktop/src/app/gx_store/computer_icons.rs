//! Every computer's icon as this app knows it: what each computer's gxserver says was picked for it
//! (server/src/computer_icon.rs), and the mark the sidebar draws for it (CDXC:RemoteMachines
//! 2026-11-12 in gx-core computer_icons.rs).
//!
//! This computer's is read when the app starts, a connected computer's each time its client starts,
//! and either is set from Settings > Devices. A computer that is away is drawn with the icon this app
//! last read there, kept on its saved machine (`remoteMachines[].icon`).
//!
//! CDXC:RemoteMachines 2026-11-14 WHY:
//! A gxserver older than the system logos (its answer has no `logo`) refuses a logo pick. The pick is then kept on this app's saved machine instead, and for such a computer that local pick wins over what it answers, so the user still sees the logo they chose; once that computer runs a newer Ghostex its own answer is the truth again.
//!
//! CDXC:RemoteMachines 2026-11-16 FIX:
//! User: the icon picked for "m7-arch" (Arch Linux, Omarchy) "keeps going back to the penguin icon". Three faults made a pick last only while the app kept that computer's answer in memory: (1) the copy kept on the saved machine was never written, because the settings save lets only `settings:remoteMachines` and `sidebar:remoteMachineOrder` change the machine list and this file saved as `settings:computerIcon` (remote_conn/settings_and_install_probe.rs), so a computer that was away, not read yet, or too old to keep its pick fell back to its system's logo, the penguin for a Linux computer whose distribution wasn't known yet; (2) a read that failed (a tunnel still coming up, a server restarting) was never tried again in that run, so the fallback stayed; (3) a pick kept here for a computer too old to keep it was dropped by that computer's first answer once it updated. The saved machine now keeps the pick (`icon`), whether it was kept here (`iconKeptHere`) and the logo last read there (`logo`); a failed read is tried again a few times; a pick kept here is handed to that computer once it can keep it.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use serde_json::{Value, json};

use crate::GhostexGpuiApp;
use crate::app::window::native_modal_kit::ComputerGlyph;
use ghostex_gx_core::LOCAL_MACHINE_ID;

/// The settings save source of a computer's icon kept on its saved machine, one of the few that may
/// change `remoteMachines` (remote_conn/settings_and_install_probe.rs).
pub(crate) const COMPUTER_ICON_SETTINGS_SOURCE: &str = "settings:computerIcon";

/// What one computer's gxserver answered.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ComputerIconFacts {
    /// The picked icon's id, `None` when none was picked.
    pub(crate) icon: Option<String>,
    /// `laptop` or `desktop`, `None` when that computer cannot tell (or runs an older Ghostex).
    pub(crate) kind: Option<String>,
    /// `macos`, `windows` or `linux`.
    pub(crate) platform: Option<String>,
    /// The logo it wears unpicked (`apple`, `windows`, a Linux distribution's, `linux`); `None`
    /// from a gxserver older than the logos.
    pub(crate) logo: Option<String>,
    /// The short name picked for it (CDXC:RemoteMachines 2026-12-05 in gx-core
    /// computer_short_names.rs); `None` when none is, or from a gxserver older than short names.
    pub(crate) short_name: Option<String>,
    /// The letters on its icon (CDXC:RemoteMachines 2026-12-24 in gx-core computer_letters.rs).
    pub(crate) letters: Option<String>,
    /// Its gxserver can keep letters: its answer names them, `null` when none are set.
    pub(crate) keeps_letters: bool,
    /// The id its sessions' refs start with; `None` from a gxserver that doesn't say it here.
    pub(crate) server_id: Option<String>,
}

impl ComputerIconFacts {
    fn from_answer(answer: &Value) -> Self {
        let text = |key: &str| {
            answer
                .get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(str::to_string)
        };
        Self {
            icon: text("icon"),
            kind: text("kind"),
            platform: text("platform"),
            logo: text("logo"),
            short_name: text("shortName"),
            letters: text("letters"),
            keeps_letters: answer.get("letters").is_some(),
            server_id: text("serverId"),
        }
    }

    /// Its gxserver knows the logo icons, so its pick is the truth.
    fn knows_logos(&self) -> bool {
        self.logo.is_some()
    }
}

/// A computer's mark in the sidebar: its icon with its letters and its full name for the tooltip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ComputerMark {
    pub(crate) icon: ComputerGlyph,
    pub(crate) name: String,
}

fn facts() -> &'static Mutex<HashMap<String, ComputerIconFacts>> {
    static FACTS: OnceLock<Mutex<HashMap<String, ComputerIconFacts>>> = OnceLock::new();
    FACTS.get_or_init(Default::default)
}

/// What that computer's gxserver last answered, when it has.
pub(crate) fn computer_icon_facts(machine_id: &str) -> Option<ComputerIconFacts> {
    facts().lock().ok()?.get(machine_id).cloned()
}

fn store_facts(machine_id: &str, next: ComputerIconFacts) {
    if let Ok(mut facts) = facts().lock() {
        facts.insert(machine_id.to_string(), next);
    }
}

/// What this app keeps of a computer's icon on its saved machine (`remoteMachines[]`), to draw
/// while it is away or not read yet.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct SavedComputerIcon {
    /// The icon last read there, or picked here.
    icon: Option<String>,
    /// `icon` was picked here while that computer's Ghostex couldn't keep it.
    kept_here: bool,
    /// The logo that computer last said it wears unpicked.
    logo: Option<String>,
    /// The short name that computer last said was picked for it (`computerShortName`).
    short_name: Option<String>,
    /// The letters last read there, or set here (`computerLetters`).
    letters: Option<String>,
    /// `letters` were set here while that computer's Ghostex couldn't keep them
    /// (`lettersKeptHere`).
    letters_kept_here: bool,
    /// Its gxserver's id (`computerServerId`), so a worker that ran there keeps this icon while
    /// the computer is away.
    server_id: Option<String>,
}

impl SavedComputerIcon {
    /// Takes the letters that computer answered. An older Ghostex there says nothing of letters,
    /// so the ones kept here stay; letters kept here also stay until that computer has some.
    fn take_letters(&mut self, facts: &ComputerIconFacts) {
        if facts.keeps_letters && (facts.letters.is_some() || !self.letters_kept_here) {
            self.letters = facts.letters.clone();
            self.letters_kept_here = false;
        }
    }

    /// The letters to hand to that computer, which can keep them now and has none.
    fn letters_to_hand_over(&self, facts: &ComputerIconFacts) -> Option<String> {
        (facts.keeps_letters && facts.letters.is_none() && self.letters_kept_here)
            .then(|| self.letters.clone())
            .flatten()
    }

    /// Writes these fields on a saved machine and leaves its others alone.
    fn write_to(&self, machine: &mut serde_json::Map<String, Value>) {
        let mut set = |key: &str, value: Option<Value>| match value {
            Some(value) => {
                machine.insert(key.to_string(), value);
            }
            None => {
                machine.remove(key);
            }
        };
        let text = |value: &Option<String>| value.as_ref().map(|value| json!(value));
        set("icon", text(&self.icon));
        set("iconKeptHere", self.kept_here.then_some(Value::Bool(true)));
        set("logo", text(&self.logo));
        set("computerShortName", text(&self.short_name));
        set("computerLetters", text(&self.letters));
        set(
            "lettersKeptHere",
            self.letters_kept_here.then_some(Value::Bool(true)),
        );
        set("computerServerId", text(&self.server_id));
    }
}

fn saved_machine<'a>(
    settings: &'a serde_json::Map<String, Value>,
    machine_id: &str,
) -> Option<&'a Value> {
    settings
        .get("remoteMachines")
        .and_then(Value::as_array)?
        .iter()
        .find(|machine| machine.get("id").and_then(Value::as_str) == Some(machine_id))
}

/// The saved machine whose gxserver last said it is `server_id`.
pub(crate) fn saved_machine_of_server(server_id: &str) -> Option<String> {
    let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
    settings
        .object()
        .get("remoteMachines")
        .and_then(Value::as_array)?
        .iter()
        .find(|machine| machine.get("computerServerId").and_then(Value::as_str) == Some(server_id))?
        .get("id")
        .and_then(Value::as_str)
        .map(str::to_string)
}

/// The saved computer that is on in the sidebar and whose gxserver last said it is `server_id`:
/// by what its saved entry keeps, else by the id it first registered with (one saved before
/// entries kept it).
pub(super) fn saved_machine_shown(server_id: &str) -> Option<String> {
    let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
    let machines = settings
        .object()
        .get("remoteMachines")
        .and_then(Value::as_array)?;
    let text =
        |machine: &Value, key: &str| machine.get(key).and_then(Value::as_str).map(str::to_string);
    machines
        .iter()
        .filter(|machine| machine.get("disabled").and_then(Value::as_bool) != Some(true))
        .find(|machine| {
            text(machine, "computerServerId")
                .or_else(|| {
                    crate::app::owner_security::re_added::first_server_id(&text(machine, "id")?)
                })
                .as_deref()
                == Some(server_id)
        })
        .and_then(crate::app::helpers::gpui_remote_machine_id_from_value)
}

fn saved_computer_icon(
    settings: &serde_json::Map<String, Value>,
    machine_id: &str,
) -> SavedComputerIcon {
    saved_machine(settings, machine_id)
        .map(saved_icon_of)
        .unwrap_or_default()
}

fn saved_icon_of(machine: &Value) -> SavedComputerIcon {
    let text = |key: &str| machine.get(key).and_then(Value::as_str).map(str::to_string);
    SavedComputerIcon {
        icon: text("icon"),
        kept_here: machine.get("iconKeptHere") == Some(&Value::Bool(true)),
        logo: text("logo"),
        short_name: text("computerShortName"),
        letters: text("computerLetters"),
        letters_kept_here: machine.get("lettersKeptHere") == Some(&Value::Bool(true)),
        server_id: text("computerServerId"),
    }
}

/// The letters on that computer's icon: what its gxserver last answered, else (away, not read yet,
/// or too old to keep them) what its saved machine keeps.
fn computer_letters(machine_id: &str, settings: &serde_json::Map<String, Value>) -> Option<String> {
    let mut saved = if machine_id == LOCAL_MACHINE_ID {
        SavedComputerIcon::default()
    } else {
        saved_computer_icon(settings, machine_id)
    };
    if let Some(facts) = computer_icon_facts(machine_id) {
        saved.take_letters(&facts);
    }
    saved.letters
}

/// The short name picked for that computer: what its gxserver last answered, else (for a computer
/// that is away or not read yet) what its saved machine keeps.
pub(crate) fn computer_picked_short_name(machine_id: &str) -> Option<String> {
    if let Some(facts) = computer_icon_facts(machine_id) {
        return facts.short_name;
    }
    if machine_id == LOCAL_MACHINE_ID {
        return None;
    }
    let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
    saved_computer_icon(settings.object(), machine_id).short_name
}

/// How often the computers' icons are read again, so an icon or letters changed from another device
/// show here without a restart.
const READ_AGAIN_AFTER: std::time::Duration = std::time::Duration::from_secs(5 * 60);

/// How long to wait before reading a computer's icon again after a read failed, by attempt; after
/// the last it is read again when its client next starts.
const READ_RETRY_DELAYS: [std::time::Duration; 5] = [
    std::time::Duration::from_secs(3),
    std::time::Duration::from_secs(10),
    std::time::Duration::from_secs(30),
    std::time::Duration::from_secs(60),
    std::time::Duration::from_secs(120),
];

fn read_failures() -> &'static Mutex<HashMap<String, usize>> {
    static FAILURES: OnceLock<Mutex<HashMap<String, usize>>> = OnceLock::new();
    FAILURES.get_or_init(Default::default)
}

/// Counts a failed read of that computer's icon and says how long to wait before the next, `None`
/// once the retries are spent.
fn note_read_failure(machine_id: &str) -> Option<std::time::Duration> {
    let mut failures = read_failures().lock().ok()?;
    let count = failures.entry(machine_id.to_string()).or_default();
    *count += 1;
    READ_RETRY_DELAYS.get(*count - 1).copied()
}

/// Its client started again (remote_clients.rs): its reads get their retries back.
pub(super) fn forget_computer_icon_read_failures(machine_id: &str) {
    if let Ok(mut failures) = read_failures().lock() {
        failures.remove(machine_id);
    }
}

impl GhostexGpuiApp {
    /// That computer's picked icon (`None` for its default) and the drawing it wears unpicked: what
    /// its gxserver answered, else (an older gxserver, or one not read yet) the pick kept on its
    /// saved machine.
    fn computer_icon_choice(
        machine_id: &str,
        settings: &serde_json::Map<String, Value>,
        systems: &HashMap<String, &'static str>,
    ) -> (Option<String>, &'static str) {
        let local = machine_id == LOCAL_MACHINE_ID;
        let facts = computer_icon_facts(machine_id);
        let saved = if local {
            SavedComputerIcon::default()
        } else {
            saved_computer_icon(settings, machine_id)
        };
        let picked = match &facts {
            // A pick kept here wins until that computer has taken it (`note_computer_icon`).
            Some(facts) if facts.knows_logos() && facts.icon.is_none() && saved.kept_here => {
                saved.icon.clone()
            }
            Some(facts) if facts.knows_logos() => facts.icon.clone(),
            Some(facts) => saved.icon.clone().or_else(|| facts.icon.clone()),
            None => saved.icon.clone(),
        };
        let logo = facts
            .as_ref()
            .and_then(|facts| facts.logo.clone())
            .or(saved.logo)
            .or_else(|| {
                local
                    .then(crate::host_name::system_logo)
                    .flatten()
                    .map(str::to_string)
            });
        let kind = facts.as_ref().and_then(|facts| facts.kind.clone());
        let system = facts
            .as_ref()
            .and_then(|facts| facts.platform.clone())
            .or_else(|| systems.get(machine_id).map(|system| system.to_string()));
        let default = ghostex_gx_core::computer_icons::computer_icon_asset(
            None,
            logo.as_deref(),
            kind.as_deref(),
            system.as_deref(),
        );
        (picked, default)
    }

    /// Every computer tab's mark, by machine id; empty with only this computer, which draws none.
    pub(super) fn gx_store_computer_marks(
        &self,
        tabs: &[ghostex_gx_core::MachineTabInput],
    ) -> HashMap<String, ComputerMark> {
        if tabs.len() <= 1 {
            return HashMap::new();
        }
        let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
        let systems = self.remote_machine_systems();
        tabs.iter()
            .map(|tab| {
                let name = if tab.machine_id == LOCAL_MACHINE_ID {
                    crate::host_name::local_computer_name()
                } else {
                    tab.label.clone()
                };
                let icon = Self::computer_glyph(&tab.machine_id, settings.object(), &systems);
                (tab.machine_id.clone(), ComputerMark { icon, name })
            })
            .collect()
    }

    /// The icon a computer wears: the one picked for it, else its system's logo, with its letters.
    fn computer_glyph(
        machine_id: &str,
        settings: &serde_json::Map<String, Value>,
        systems: &HashMap<String, &'static str>,
    ) -> ComputerGlyph {
        let (picked, default) = Self::computer_icon_choice(machine_id, settings, systems);
        let asset = picked
            .as_deref()
            .and_then(ghostex_gx_core::computer_icons::computer_icon)
            .map_or(default, |icon| icon.asset);
        ComputerGlyph::new(asset, computer_letters(machine_id, settings).as_deref())
    }

    /// The mark of the computer a Browser page loads from, whatever the sidebar lists: `None` is
    /// this computer (its real name), a Cloud Box wears the cloud, any other computer its mark.
    ///
    /// CDXC:Browser 2026-11-15 DECISION:
    /// User: "please just show the icon of the machine here, don't show this text. tooltip should
    /// say the machine's name". The address bar's route control draws this and nothing else.
    pub(crate) fn browser_source_mark(&self, machine_id: Option<&str>) -> ComputerMark {
        let machine_id = machine_id.unwrap_or(LOCAL_MACHINE_ID);
        if machine_id == LOCAL_MACHINE_ID {
            let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
            let systems = self.remote_machine_systems();
            return ComputerMark {
                icon: Self::computer_glyph(machine_id, settings.object(), &systems),
                name: crate::host_name::local_computer_name(),
            };
        }
        if let Some(box_id) =
            ghostex_gx_core::protocol::cloud_box::cloud_box_id_from_machine_id(machine_id)
        {
            let name = self
                .gx_store
                .core
                .cloud_boxes()
                .iter()
                .find(|cloud_box| cloud_box.box_id == box_id)
                .map(|cloud_box| cloud_box.name.trim().to_string())
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| "Cloud Box".to_string());
            return ComputerMark {
                icon: ComputerGlyph::bare("titlebar/computers/cloud.svg"),
                name,
            };
        }
        let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
        let systems = self.remote_machine_systems();
        ComputerMark {
            icon: Self::computer_glyph(machine_id, settings.object(), &systems),
            name: crate::app::helpers::gpui_remote_machine_name_from_settings(machine_id)
                .unwrap_or_else(|| "Remote computer".to_string()),
        }
    }

    /// Reads the icon of this computer and of every connected computer not read since its client
    /// started.
    pub(super) fn gx_store_ask_computer_icons(&mut self, cx: &mut gpui::Context<Self>) {
        let now = std::time::Instant::now();
        let read_at = *self.gx_store.remote.icons_read_at.get_or_insert(now);
        if now.duration_since(read_at) >= READ_AGAIN_AFTER {
            self.gx_store.remote.icons_read_at = Some(now);
            self.gx_store.remote.icons_asked.clear();
        }
        let wanted: Vec<String> = std::iter::once(LOCAL_MACHINE_ID.to_string())
            .chain(self.remote_gxserver_connections.keys().cloned())
            .filter(|machine_id| !self.gx_store.remote.icons_asked.contains(machine_id))
            .collect();
        for machine_id in wanted {
            let remote = if machine_id == LOCAL_MACHINE_ID {
                None
            } else {
                match self.gpui_remote_gxserver_request_target(&machine_id) {
                    Some(target) => Some(target),
                    None => continue,
                }
            };
            self.gx_store.remote.icons_asked.insert(machine_id.clone());
            cx.spawn(async move |this, cx| {
                let answer = super::rpc::gx_rpc(remote, "/api/computerIcon", json!({})).await;
                // A computer whose Ghostex predates the icon answers nothing; it keeps the icon
                // last read there, else its system's mark.
                let next = answer
                    .as_ref()
                    .map(ComputerIconFacts::from_answer)
                    .unwrap_or_default();
                if answer.is_ok() {
                    forget_computer_icon_read_failures(&machine_id);
                    let _ = this.update(cx, |this, cx| {
                        let picked_here = next.knows_logos();
                        let changed = computer_icon_facts(&machine_id).as_ref() != Some(&next);
                        this.note_computer_icon(&machine_id, next, picked_here, cx);
                        if changed {
                            this.publish_computer_icons(cx);
                        }
                    });
                    return;
                }
                // A read that failed (a tunnel still coming up, a server restarting) is tried
                // again a few times; until then the computer wears what its saved machine keeps.
                let Some(delay) = note_read_failure(&machine_id) else {
                    return;
                };
                cx.background_executor().timer(delay).await;
                let _ = this.update(cx, |this, cx| {
                    this.gx_store.remote.icons_asked.remove(&machine_id);
                    this.gx_store_ask_computer_icons(cx);
                });
            })
            .detach();
        }
    }

    /// Takes a computer's answer: keeps it, saves a remote one's pick and logo on its saved machine
    /// so they are drawn while that computer is away, and redraws. `authoritative` is false for an
    /// older gxserver's answer to a read, whose pick only fills a saved machine that keeps none.
    fn note_computer_icon(
        &mut self,
        machine_id: &str,
        next: ComputerIconFacts,
        authoritative: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let knows_logos = next.knows_logos();
        let answered_icon = next.icon.clone();
        let answered_logo = next.logo.clone();
        store_facts(machine_id, next);
        if machine_id == LOCAL_MACHINE_ID {
            // The chat's where pill draws this computer's own icon (native_chat/where_pill.rs),
            // even with no other computer, when the sidebar draws no marks.
            let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
            crate::app::gx_chat::session_directory::set_this_computer_icon(Self::computer_glyph(
                machine_id,
                settings.object(),
                &HashMap::new(),
            ));
        }
        if machine_id != LOCAL_MACHINE_ID {
            let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
            let saved = saved_computer_icon(settings.object(), machine_id);
            let logo = answered_logo.or(saved.logo.clone());
            if let Some(letters) =
                computer_icon_facts(machine_id).and_then(|facts| saved.letters_to_hand_over(&facts))
            {
                self.hand_kept_computer_pick(
                    machine_id.to_string(),
                    "/api/setComputerLetters",
                    json!({ "letters": letters }),
                    cx,
                );
            }
            if knows_logos && answered_icon.is_none() && saved.kept_here && saved.icon.is_some() {
                // That computer can keep the pick made here while it couldn't: hand it over.
                self.save_remote_computer_icon(
                    machine_id,
                    saved.icon.as_deref(),
                    true,
                    logo.as_deref(),
                    cx,
                );
                self.hand_kept_computer_pick(
                    machine_id.to_string(),
                    "/api/setComputerIcon",
                    json!({ "icon": saved.icon }),
                    cx,
                );
            } else if authoritative || saved.icon.is_none() {
                self.save_remote_computer_icon(
                    machine_id,
                    answered_icon.as_deref(),
                    false,
                    logo.as_deref(),
                    cx,
                );
            } else {
                self.save_remote_computer_icon(
                    machine_id,
                    saved.icon.as_deref(),
                    saved.kept_here,
                    logo.as_deref(),
                    cx,
                );
            }
        }
        self.gx_store_sync_remote_clients(true, cx);
        cx.notify();
    }

    /// Saves the pick kept here on that computer, quietly: if it still can't keep it, the pick
    /// stays kept here.
    fn hand_kept_computer_pick(
        &mut self,
        machine_id: String,
        endpoint: &'static str,
        pick: Value,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(remote) = self.gpui_remote_gxserver_request_target(&machine_id) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let answer = super::rpc::gx_rpc(Some(remote), endpoint, pick).await;
            if let Ok(answer) = answer {
                let facts = ComputerIconFacts::from_answer(&answer);
                let _ = this.update(cx, |this, cx| {
                    this.note_computer_icon(&machine_id, facts, true, cx);
                    this.publish_computer_icons(cx);
                });
            }
        })
        .detach();
    }

    /// Writes `icon` (picked here when `kept_here`) and `logo` on that saved machine when they
    /// differ from what is there.
    fn save_remote_computer_icon(
        &mut self,
        machine_id: &str,
        icon: Option<&str>,
        kept_here: bool,
        logo: Option<&str>,
        cx: &mut gpui::Context<Self>,
    ) {
        let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
        let kept_here = kept_here && icon.is_some();
        let mut next = saved_computer_icon(settings.object(), machine_id);
        next.icon = icon.map(str::to_string);
        next.kept_here = kept_here;
        next.logo = logo.map(str::to_string);
        // The short name and the letters ride along: what that computer last answered, else what
        // is kept.
        if let Some(facts) = computer_icon_facts(machine_id) {
            next.short_name = facts.short_name.clone();
            if facts.server_id.is_some() {
                next.server_id = facts.server_id.clone();
            }
            next.take_letters(&facts);
        }
        self.write_saved_computer_icon(machine_id, next, cx);
    }

    /// Writes `next` on that saved machine when it differs from what is there.
    fn write_saved_computer_icon(
        &mut self,
        machine_id: &str,
        next: SavedComputerIcon,
        cx: &mut gpui::Context<Self>,
    ) {
        let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
        let Some(machines) = settings
            .object()
            .get("remoteMachines")
            .and_then(Value::as_array)
        else {
            return;
        };
        let mut machines = machines.clone();
        let Some(machine) = machines
            .iter_mut()
            .find(|machine| machine.get("id").and_then(Value::as_str) == Some(machine_id))
        else {
            return;
        };
        if saved_icon_of(machine) == next {
            return;
        }
        if let Some(fields) = machine.as_object_mut() {
            next.write_to(fields);
        }
        self.handle_gpui_app_modal_update_settings_patch_message(
            &json!({
                "type": "updateSettingsPatch",
                "patch": { "remoteMachines": machines },
                "source": COMPUTER_ICON_SETTINGS_SOURCE,
            }),
            cx,
        );
    }

    /// Settings > Devices picked `icon` (an id, or empty to go back to the default) for that
    /// computer: it is saved there, by that computer's gxserver.
    pub(crate) fn set_computer_icon(
        &mut self,
        machine_id: String,
        icon: String,
        cx: &mut gpui::Context<Self>,
    ) {
        let remote = if machine_id == LOCAL_MACHINE_ID {
            None
        } else {
            match self.gpui_remote_gxserver_request_target(&machine_id) {
                Some(target) => Some(target),
                None => {
                    self.dispatch_gpui_workspace_action_toast(
                        "error",
                        "Icon not changed",
                        "Connect to that computer first, then pick its icon again.",
                        cx,
                    );
                    return;
                }
            }
        };
        cx.spawn(async move |this, cx| {
            let answer =
                super::rpc::gx_rpc(remote, "/api/setComputerIcon", json!({ "icon": &icon })).await;
            let _ = this.update(cx, |this, cx| match answer {
                Ok(answer) => {
                    let facts = ComputerIconFacts::from_answer(&answer);
                    if machine_id != LOCAL_MACHINE_ID {
                        // That computer kept this pick (or the default), so no pick kept here
                        // is handed back over it.
                        let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
                        let logo = facts
                            .logo
                            .clone()
                            .or(saved_computer_icon(settings.object(), &machine_id).logo);
                        this.save_remote_computer_icon(
                            &machine_id,
                            facts.icon.as_deref(),
                            false,
                            logo.as_deref(),
                            cx,
                        );
                    }
                    this.note_computer_icon(&machine_id, facts, true, cx);
                    this.publish_computer_icons(cx);
                }
                // An older Ghostex there refuses the logos (or keeps no icon at all): the pick is
                // kept on this app's saved computer, which wins for such a computer.
                Err(_) if machine_id != LOCAL_MACHINE_ID => {
                    let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
                    let logo = computer_icon_facts(&machine_id)
                        .and_then(|facts| facts.logo)
                        .or(saved_computer_icon(settings.object(), &machine_id).logo);
                    this.save_remote_computer_icon(
                        &machine_id,
                        Some(icon.as_str()).filter(|icon| !icon.is_empty()),
                        true,
                        logo.as_deref(),
                        cx,
                    );
                    this.gx_store_sync_remote_clients(true, cx);
                    this.publish_computer_icons(cx);
                    this.dispatch_gpui_workspace_action_toast(
                        "info",
                        "Icon kept on this device",
                        "That computer runs an older Ghostex that can't keep this icon. Update Ghostex there so every device shows it.",
                        cx,
                    );
                }
                Err(_) => this.dispatch_gpui_workspace_action_toast(
                    "error",
                    "Icon not changed",
                    "This computer's Ghostex server is older than the app. Restart Ghostex, then try again.",
                    cx,
                ),
            });
        })
        .detach();
    }

    /// Settings > Devices set `short_name` (empty to go back to the default) for that computer: it
    /// is saved there, by that computer's gxserver (`/api/setComputerShortName`), so every device
    /// reads the same one (CDXC:RemoteMachines 2026-12-05 in gx-core computer_short_names.rs).
    pub(crate) fn set_computer_short_name(
        &mut self,
        machine_id: String,
        short_name: String,
        cx: &mut gpui::Context<Self>,
    ) {
        let short_name =
            ghostex_gx_core::computer_short_names::clean_computer_short_name(&short_name);
        let remote = if machine_id == LOCAL_MACHINE_ID {
            None
        } else {
            match self.gpui_remote_gxserver_request_target(&machine_id) {
                Some(target) => Some(target),
                None => {
                    self.dispatch_gpui_workspace_action_toast(
                        "error",
                        "Name not saved",
                        "Connect to that computer first, then set its short name again.",
                        cx,
                    );
                    return;
                }
            }
        };
        cx.spawn(async move |this, cx| {
            let answer = super::rpc::gx_rpc(
                remote,
                "/api/setComputerShortName",
                json!({ "shortName": &short_name }),
            )
            .await;
            let _ = this.update(cx, |this, cx| match answer {
                Ok(answer) => {
                    let facts = ComputerIconFacts::from_answer(&answer);
                    let authoritative = facts.knows_logos();
                    this.note_computer_icon(&machine_id, facts, authoritative, cx);
                    this.publish_computer_icons(cx);
                }
                Err(_) => this.dispatch_gpui_workspace_action_toast(
                    "error",
                    "Name not saved",
                    "That computer could not be reached or runs an older Ghostex. Update Ghostex there, then try again.",
                    cx,
                ),
            });
        })
        .detach();
    }

    /// Settings > Devices set `letters` (empty for none) on that computer's icon: they are saved
    /// there, by that computer's gxserver, so every device shows them. An older Ghostex there can't
    /// keep them, so they stay on this app's saved computer until it is updated.
    pub(crate) fn set_computer_letters(
        &mut self,
        machine_id: String,
        letters: String,
        cx: &mut gpui::Context<Self>,
    ) {
        let letters = ghostex_gx_core::computer_letters::clean_computer_letters(&letters);
        let remote = if machine_id == LOCAL_MACHINE_ID {
            None
        } else {
            match self.gpui_remote_gxserver_request_target(&machine_id) {
                Some(target) => Some(target),
                None => {
                    self.dispatch_gpui_workspace_action_toast(
                        "error",
                        "Letters not saved",
                        "Connect to that computer first, then set its letters again.",
                        cx,
                    );
                    self.publish_computer_icons(cx);
                    return;
                }
            }
        };
        cx.spawn(async move |this, cx| {
            let answer = super::rpc::gx_rpc(
                remote,
                "/api/setComputerLetters",
                json!({ "letters": &letters }),
            )
            .await;
            let _ = this.update(cx, |this, cx| {
                match answer {
                    Ok(answer) => {
                        let facts = ComputerIconFacts::from_answer(&answer);
                        this.keep_computer_letters(&machine_id, facts.letters.clone(), false, cx);
                        this.note_computer_icon(&machine_id, facts, true, cx);
                    }
                    Err(_)
                        if machine_id != LOCAL_MACHINE_ID
                            && !computer_icon_facts(&machine_id)
                                .is_some_and(|facts| facts.keeps_letters) =>
                    {
                        let set = !letters.is_empty();
                        this.keep_computer_letters(
                            &machine_id,
                            set.then(|| letters.clone()),
                            set,
                            cx,
                        );
                        this.gx_store_sync_remote_clients(true, cx);
                        if set {
                            this.dispatch_gpui_workspace_action_toast(
                                "info",
                                "Letters kept on this device",
                                "That computer runs an older Ghostex that can't keep letters. Update Ghostex there so every device shows them.",
                                cx,
                            );
                        }
                    }
                    Err(_) => this.dispatch_gpui_workspace_action_toast(
                        "error",
                        "Letters not saved",
                        if machine_id == LOCAL_MACHINE_ID {
                            "This computer's Ghostex server is older than the app. Restart Ghostex, then try again."
                        } else {
                            "That computer could not be reached. Try again when it is connected."
                        },
                        cx,
                    ),
                }
                this.publish_computer_icons(cx);
            });
        })
        .detach();
    }

    /// Keeps `letters` on that saved machine, set here while it couldn't keep them when
    /// `kept_here`.
    fn keep_computer_letters(
        &mut self,
        machine_id: &str,
        letters: Option<String>,
        kept_here: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
        let mut next = saved_computer_icon(settings.object(), machine_id);
        next.letters = letters;
        next.letters_kept_here = kept_here;
        self.write_saved_computer_icon(machine_id, next, cx);
    }

    /// `computerIcon` from Settings > Devices: `op` `read` (send every computer's pick), `set`
    /// (`machineId`, `icon`, empty for the default) or `setShortName` (`machineId`, `shortName`,
    /// empty for the default) or `setLetters` (`machineId`, `letters`, empty for none). A read also
    /// asks every computer again, so what another device changed shows.
    pub(crate) fn handle_computer_icon_command(
        &mut self,
        command: &serde_json::Map<String, Value>,
        cx: &mut gpui::Context<Self>,
    ) {
        if command.get("op").and_then(Value::as_str) == Some("set")
            && let Some(machine_id) = command.get("machineId").and_then(Value::as_str)
        {
            let icon = command
                .get("icon")
                .and_then(Value::as_str)
                .unwrap_or_default();
            self.set_computer_icon(machine_id.to_string(), icon.to_string(), cx);
            return;
        }
        if command.get("op").and_then(Value::as_str) == Some("setShortName")
            && let Some(machine_id) = command.get("machineId").and_then(Value::as_str)
        {
            let short_name = command
                .get("shortName")
                .and_then(Value::as_str)
                .unwrap_or_default();
            self.set_computer_short_name(machine_id.to_string(), short_name.to_string(), cx);
            return;
        }
        if command.get("op").and_then(Value::as_str) == Some("setLetters")
            && let Some(machine_id) = command.get("machineId").and_then(Value::as_str)
        {
            let letters = command
                .get("letters")
                .and_then(Value::as_str)
                .unwrap_or_default();
            self.set_computer_letters(machine_id.to_string(), letters.to_string(), cx);
            return;
        }
        self.publish_computer_icons(cx);
        self.gx_store.remote.icons_asked.clear();
        self.gx_store_ask_computer_icons(cx);
    }

    /// Hands an open Settings window the icon picked for every computer and the one each wears
    /// unpicked (its system's logo), for Settings > Devices's pickers and computer tiles.
    pub(crate) fn publish_computer_icons(&mut self, cx: &mut gpui::Context<Self>) {
        let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
        let systems = self.remote_machine_systems();
        let mut machine_ids: Vec<String> = vec![LOCAL_MACHINE_ID.to_string()];
        machine_ids.extend(
            settings
                .object()
                .get("remoteMachines")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|machine| machine.get("id").and_then(Value::as_str))
                .map(str::to_string),
        );
        if let Ok(facts) = facts().lock() {
            machine_ids.extend(facts.keys().cloned());
        }
        machine_ids.sort();
        machine_ids.dedup();
        let mut picked = serde_json::Map::new();
        let mut defaults = serde_json::Map::new();
        let mut short_names = serde_json::Map::new();
        let mut default_short_names = serde_json::Map::new();
        let mut letters = serde_json::Map::new();
        let mut same_icons = Vec::new();
        for machine_id in machine_ids {
            let (icon, default) =
                Self::computer_icon_choice(&machine_id, settings.object(), &systems);
            picked.insert(machine_id.clone(), json!(icon));
            let name = if machine_id == LOCAL_MACHINE_ID {
                Some(crate::host_name::local_computer_name())
            } else {
                crate::app::helpers::gpui_remote_machine_name_from_settings(&machine_id)
            };
            let glyph = Self::computer_glyph(&machine_id, settings.object(), &systems);
            letters.insert(machine_id.clone(), json!(glyph.letters));
            if let Some(name) = name {
                same_icons.push(ghostex_gx_core::computer_letters::ComputerLettersInput {
                    id: machine_id.clone(),
                    name: name.clone(),
                    icon: glyph.asset.to_string(),
                    letters: glyph.letters.to_string(),
                });
                default_short_names.insert(
                    machine_id.clone(),
                    json!(
                        ghostex_gx_core::computer_short_names::default_computer_short_name(&name)
                    ),
                );
            }
            short_names.insert(
                machine_id.clone(),
                json!(computer_picked_short_name(&machine_id)),
            );
            defaults.insert(machine_id, json!(default));
        }
        let default_local = defaults
            .get(LOCAL_MACHINE_ID)
            .cloned()
            .unwrap_or_else(|| json!("titlebar/computers/device-desktop.svg"));
        self.dispatch_open_gpui_app_modal_message(
            json!({
                "type": "computerIcons",
                "picked": picked,
                "defaultAssets": defaults,
                "shortNames": short_names,
                "letters": letters,
                "suggestedLetters":
                    ghostex_gx_core::computer_letters::letters_for_same_icons(&same_icons),
                "defaultShortNames": default_short_names,
                "localDefaultAsset": default_local,
                "connected": self.remote_gxserver_connections.keys().collect::<Vec<_>>(),
            }),
            cx,
        );
    }

    /// The mark of the computer a sidebar row runs on, while more than one computer is in the
    /// sidebar: its icon's drawing and the computer's full name.
    pub(crate) fn sidebar_computer_mark(&self, session_id: &str) -> Option<(ComputerGlyph, &str)> {
        if self.gx_store.remote.marks.is_empty() {
            return None;
        }
        let key = ghostex_gx_core::SessionKey::parse_sidebar_session_id(session_id)?;
        self.sidebar_machine_mark(&key.machine)
    }

    /// The icon of the computer a chat is on, for a place that shows no computer's name. Its letters
    /// are drawn only when another computer wears the same icon.
    ///
    /// CDXC:HeyGhostex 2026-12-24 DECISION: User, of Hey Ghostex's list of chats: "please dont show the machine name on the right side of session just the icon of each machine is enough. also why we show M7 on my arch machine.. it's only 1 arch machine no ned for this".
    pub(crate) fn computer_mark_told_apart(&self, session_id: &str) -> Option<ComputerGlyph> {
        let (icon, _) = self.sidebar_computer_mark(session_id)?;
        let marks = self.gx_store.remote.marks.values();
        let same = marks.filter(|mark| mark.icon.asset == icon.asset).count();
        Some(if same > 1 {
            icon
        } else {
            ComputerGlyph::bare(icon.asset)
        })
    }

    /// The same mark of `machine` itself.
    pub(crate) fn sidebar_machine_mark(
        &self,
        machine: &ghostex_gx_core::MachineId,
    ) -> Option<(ComputerGlyph, &str)> {
        let mark = self
            .gx_store
            .remote
            .marks
            .get(machine.remote_id().unwrap_or(LOCAL_MACHINE_ID))?;
        Some((mark.icon, mark.name.as_str()))
    }

    /// The icon a notification from that computer ends its title with: the sidebar's rule
    /// (native_sidebar/computer_mark.rs), so every computer's, this one's included, while more than
    /// one is in the sidebar, and none with only this computer. A remote computer without a mark
    /// keeps the plain computer icon.
    pub(crate) fn notification_computer_icon(
        &self,
        machine: &ghostex_gx_core::MachineId,
    ) -> Option<ComputerGlyph> {
        let marks = &self.gx_store.remote.marks;
        match marks.get(machine.remote_id().unwrap_or(LOCAL_MACHINE_ID)) {
            Some(mark) => Some(mark.icon),
            None => (!machine.is_local()).then_some(ComputerGlyph::PLAIN),
        }
    }

    /// The icon a computer tile in the sidebar's top row draws.
    pub(crate) fn sidebar_machine_icon_asset(&self, machine_id: &str) -> Option<ComputerGlyph> {
        self.gx_store
            .remote
            .marks
            .get(machine_id)
            .map(|mark| mark.icon)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(answer: Value) -> ComputerIconFacts {
        ComputerIconFacts::from_answer(&answer)
    }

    fn kept(letters: &str) -> SavedComputerIcon {
        SavedComputerIcon {
            letters: Some(letters.to_string()),
            letters_kept_here: true,
            ..Default::default()
        }
    }

    #[test]
    fn a_computers_own_letters_replace_the_ones_last_read_there() {
        let mut saved = SavedComputerIcon {
            letters: Some("14".into()),
            ..Default::default()
        };
        saved.take_letters(&facts(json!({ "letters": "16" })));
        assert_eq!(saved.letters.as_deref(), Some("16"));
        // Cleared from another device.
        saved.take_letters(&facts(json!({ "letters": null })));
        assert_eq!(saved.letters, None);
    }

    #[test]
    fn an_older_ghostex_never_erases_letters_kept_here() {
        let old = facts(json!({ "icon": "apple", "logo": "apple", "shortName": null }));
        assert!(!old.keeps_letters);
        let mut saved = kept("14");
        saved.take_letters(&old);
        assert_eq!(saved, kept("14"));
        assert_eq!(saved.letters_to_hand_over(&old), None);
    }

    #[test]
    fn letters_kept_here_go_to_the_computer_once_it_can_keep_them() {
        let updated = facts(json!({ "letters": null }));
        let mut saved = kept("14");
        assert_eq!(saved.letters_to_hand_over(&updated).as_deref(), Some("14"));
        saved.take_letters(&updated);
        assert_eq!(saved, kept("14"));
        // Letters someone set there in the meantime win.
        let set = facts(json!({ "letters": "M4" }));
        assert_eq!(saved.letters_to_hand_over(&set), None);
        saved.take_letters(&set);
        assert_eq!(saved.letters.as_deref(), Some("M4"));
        assert!(!saved.letters_kept_here);
    }

    #[test]
    fn saved_letters_survive_the_settings_and_leave_other_fields_alone() {
        let machine = json!({
            "id": "remote-1", "name": "Mac16", "sshHost": "mac16", "sshPort": 2222,
        });
        let mut written = machine.clone();
        let saved = SavedComputerIcon {
            server_id: Some("S2q".to_string()),
            ..kept("16")
        };
        saved.write_to(written.as_object_mut().expect("an object"));
        let normalized =
            ghostex_gx_core::normalize_remote_machine_settings(Some(&json!([written])));
        let read = normalized[0].clone();
        assert_eq!(saved_icon_of(&read), saved);
        assert_eq!(read["sshHost"], "mac16");
        SavedComputerIcon::default().write_to(written.as_object_mut().expect("an object"));
        assert_eq!(written, machine);
    }
}

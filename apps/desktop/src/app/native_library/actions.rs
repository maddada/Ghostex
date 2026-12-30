//! What a file on the page offers: opening it, its chat, its name, a copy in Downloads, its path,
//! its folder, and deleting it.

use std::rc::Rc;
use std::time::Duration;

use base64::Engine as _;
use ghostex_gx_core::{MachineId, SessionKey};
use ghostex_i18n::{tr, tr_args, tr_sent};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Bounds, Context, FontWeight, InteractiveElement as _, IntoElement as _,
    ParentElement as _, Pixels, Point, Styled as _, Window, div, point, px, size,
};
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};

use super::groups::Item;
use super::model::{LibraryPage, REMOVED, say};
use crate::GhostexGpuiApp;
use crate::app::gx_store::gx_rpc_with_timeout;
use crate::app::native_sidebar::menus::SidebarMenuOpener;
use crate::app::sound_player::{SoundLoad, SoundSource};
use crate::app::window::native_modal_kit::{
    ModalButtonTone, ModalPalette, hsla, modal_action_button, modal_text_input,
};

/// A rename or a delete on a slow computer.
const TIMEOUT: Duration = Duration::from_secs(30);

/// The question in front of the page.
pub(super) struct Dialog {
    /// Tells this dialog apart from one opened later for the same file.
    id: u64,
    pub(super) asks: Asks,
    pub(super) item: Rc<Item>,
    /// Why it did not work.
    error: Option<String>,
    busy: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Asks {
    Rename,
    Delete,
}

impl LibraryPage {
    /// A press on a file: with Media Gen on its details, else the file itself.
    pub(super) fn press(
        &mut self,
        group: usize,
        at: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(item) = self.groups.get(group).and_then(|group| group.item(at)) else {
            return;
        };
        let media = self.media.clone().filter(|_| self.asked.media);
        // CDXC:MediaGen 2026-12-30 DECISION:
        // User (Q3954): "When it told me you can add an image to edit, it wasn't working. When I
        // click on an image, it didn't add it as the image to edit." When Media Gen is in Edit
        // mode waiting for a picture, clicking any local picture in the list picks it directly.
        if let Some(media) = &media
            && media.read(cx).wants_edit_picture(cx)
            && super::here::is_picture(&item)
            && !item.gone
            && self.machine_of(&item).is_empty()
        {
            let path = item.path.clone();
            let thumb = self.pictures.of(&item);
            media.update(cx, |media, cx| {
                media.use_picture_to_edit(&path, thumb, window, cx)
            });
            return;
        }
        match (media, item.media_id.clone()) {
            (Some(media), Some(id)) => media.update(cx, |media, cx| media.select(id, cx)),
            _ => self.open(&item, window, cx),
        }
    }

    /// The file the list shows for what Media Gen made as `media`.
    pub(super) fn picked_item(&self, media: &str) -> Option<Rc<Item>> {
        self.known()
            .find(|item| item.media_id.as_deref() == Some(media))
    }

    /// The files of the list that are here, in its order.
    pub(super) fn known(&self) -> impl Iterator<Item = Rc<Item>> + '_ {
        self.groups
            .iter()
            .flat_map(|group| (0..group.count()).filter_map(|at| group.item(at)))
    }

    pub(super) fn machine_of(&self, item: &Item) -> String {
        (self.computers.get(item.on)).map_or_else(String::new, |computer| computer.id.clone())
    }

    /// Runs `run` once neither the page nor the app is being updated.
    pub(super) fn with_app(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
        run: impl FnOnce(&mut GhostexGpuiApp, &mut Window, &mut Context<GhostexGpuiApp>) + 'static,
    ) {
        let app = self.app.clone();
        window.defer(cx, move |window, cx| {
            let _ = app.update(cx, |app, cx| run(app, window, cx));
        });
    }

    pub(super) fn open(&mut self, item: &Rc<Item>, window: &mut Window, cx: &mut Context<Self>) {
        let machine = self.machine_of(item);
        if let Some(id) = &item.page_id
            && let Some(base) = self.computers[item.on].answer["visualBase"].as_str()
        {
            let address = format!("{base}{id}");
            self.with_app(window, cx, move |app, _, cx| {
                app.open_found_page(&machine, address, cx);
            });
            return;
        }
        if item.gone {
            self.with_app(window, cx, |app, _, cx| {
                app.dispatch_gpui_workspace_action_toast(
                    "warning",
                    tr("Could not open the file"),
                    tr("It was moved or deleted."),
                    cx,
                );
            });
            return;
        }
        self.open_file(item, machine, window, cx);
    }

    pub(super) fn show_menu(
        &mut self,
        item: &Rc<Item>,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let row = |label: &str, icon: &str, op: &str| {
            json!({
                "label": label,
                "iconPath": format!("titlebar/{icon}.svg"),
                "command": { "type": "libraryMenu", "op": op },
            })
        };
        let separator = || json!({ "separator": true });
        let mut rows = vec![json!({
            "label": crate::app::screenshot_mode::masked_string(item.name.clone()),
            "heading": true,
        })];
        if !item.gone || item.page_id.is_some() {
            rows.push(row(tr("Open"), "folder-open", "open"));
        }
        if item.session_id.is_some() && item.project_id.is_some() {
            rows.push(row(tr("Go to its chat"), "message", "chat"));
        }
        if !item.gone {
            rows.push(separator());
            if item.is_in_folder() {
                rows.push(row(tr("Rename..."), "pencil", "rename"));
            }
            rows.push(row(tr("Download"), "download", "download"));
            let other = Some(self.computer_name(item.on)).filter(|name| !name.is_empty());
            let copy = ghostex_gx_core::copy_path::copy_path_button(other);
            rows.push(row(&copy, "copy", "copy"));
            #[cfg(not(ghostex_web))]
            if item.on == 0 {
                let words = crate::app::path_links::REVEAL_LABEL;
                rows.push(row(words, "external-link", "reveal"));
            }
        }
        rows.push(separator());
        if item.is_in_folder() || item.media_id.is_some() {
            let mut delete = row(tr("Delete..."), "trash", "delete");
            delete["danger"] = json!(true);
            delete["disabled"] = json!(item.gone);
            rows.push(delete);
        } else {
            let removed = self.asked.kind == Some(REMOVED);
            rows.push(if removed {
                let mut back = row(tr("Put back in list"), "x", "putBack");
                back["iconPath"] = json!("modals/settings/arrow-back-up.svg");
                back
            } else {
                let mut out = row(tr("Remove from list"), "x", "takeOut");
                out["detail"] = json!(tr("The file stays"));
                out
            });
        }
        self.menu_for = Some(item.clone());
        let region = self
            .bounds
            .unwrap_or_else(|| Bounds::new(point(px(0.0), px(0.0)), window.viewport_size()));
        let mut opener = SidebarMenuOpener::below(Bounds::new(position, size(px(0.0), px(0.0))));
        opener.gap = 0.0;
        GhostexGpuiApp::show_native_menu_in_region(&Value::Array(rows), opener, region, window, cx);
        cx.notify();
    }

    fn run_menu(&mut self, op: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.menu_for.take() else {
            return;
        };
        match op {
            "open" => self.open(&item, window, cx),
            "chat" => self.go_to_chat(&item, window, cx),
            "rename" => self.ask_rename(item, window, cx),
            "download" => self.download(&item, window, cx),
            "copy" => crate::app::helpers::gpui_copy_path_to_clipboard(
                item.path.clone(),
                Some(self.computer_name(item.on)).filter(|name| !name.is_empty()),
                cx,
            ),
            "reveal" => self.reveal(item.path.clone(), window, cx),
            "delete" => self.open_dialog(Asks::Delete, item),
            "takeOut" => self.set_listed(&item, false, cx),
            "putBack" => self.set_listed(&item, true, cx),
            _ => {}
        }
        cx.notify();
    }

    fn go_to_chat(&mut self, item: &Item, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(project_id), Some(session_id)) =
            (item.project_id.clone(), item.session_id.clone())
        else {
            return;
        };
        let machine = self.machine_of(item);
        let session = SessionKey {
            machine: if machine.is_empty() {
                MachineId::Local
            } else {
                MachineId::Remote(machine)
            },
            project_id,
            session_id,
        };
        self.with_app(window, cx, move |app, _, cx| {
            app.open_inbox_chat(&session, None, cx);
        });
    }

    fn open_dialog(&mut self, asks: Asks, item: Rc<Item>) {
        self.last_dialog += 1;
        self.dialog = Some(Dialog {
            id: self.last_dialog,
            asks,
            item,
            error: None,
            busy: false,
        });
    }

    fn ask_rename(&mut self, item: Rc<Item>, window: &mut Window, cx: &mut Context<Self>) {
        let name = item.name.clone();
        self.rename.update(cx, |input, cx| {
            input.set_value(name, window, cx);
            input.focus(window, cx);
        });
        self.open_dialog(Asks::Rename, item);
    }

    pub(super) fn close_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dialog = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub(super) fn confirm_dialog(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = self.dialog.as_ref().filter(|dialog| !dialog.busy) else {
            return;
        };
        let key = (dialog.item.on, dialog.item.id);
        // A rename or delete for this file is still on its way.
        if self.changing.contains(&key) {
            return;
        }
        let id = dialog.id;
        let asks = dialog.asks;
        let item = dialog.item.clone();
        let (endpoint, params) = match asks {
            Asks::Rename => {
                let name = self.rename.read(cx).value().trim().to_string();
                if name.is_empty() || name == item.name {
                    self.dialog = None;
                    cx.notify();
                    return;
                }
                (
                    "/api/renameLibraryItem",
                    json!({ "id": item.id, "name": name }),
                )
            }
            Asks::Delete => ("/api/deleteLibraryItems", json!({ "ids": [item.id] })),
        };
        if let Some(dialog) = self.dialog.as_mut() {
            dialog.busy = true;
            dialog.error = None;
        }
        self.changing.insert(key);
        let machine = self.machine_of(&item);
        cx.spawn(async move |this, cx| {
            let answer = say(&this, &machine, endpoint, params, TIMEOUT, cx).await;
            let _ = this.update(cx, |page, cx| {
                page.changing.remove(&key);
                // Another question may stand there by now, even for the same file.
                let waits = |dialog: &&mut Dialog| dialog.id == id && dialog.busy;
                match refusal(answer) {
                    Some(error) => {
                        if let Some(dialog) = page.dialog.as_mut().filter(waits) {
                            dialog.busy = false;
                            dialog.error = Some(error);
                        }
                        // The file isn't what the list says.
                        page.look_anew(cx);
                    }
                    None => {
                        if page.dialog.as_mut().filter(waits).is_some() {
                            page.dialog = None;
                        }
                        page.changed(&item, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Lists it no more, or again; the file stays where it is.
    fn set_listed(&mut self, item: &Rc<Item>, listed: bool, cx: &mut Context<Self>) {
        let (machine, item) = (self.machine_of(item), item.clone());
        cx.spawn(async move |this, cx| {
            let (endpoint, params) = if listed {
                ("/api/putBackLibraryItems", json!({ "ids": [item.id] }))
            } else {
                (
                    "/api/deleteLibraryItems",
                    json!({ "ids": [item.id], "keepFiles": true }),
                )
            };
            let answer = say(&this, &machine, endpoint, params, TIMEOUT, cx).await;
            let _ = this.update(cx, |page, cx| match refusal(answer) {
                Some(error) => {
                    let _ = page.app.update(cx, |app, cx| {
                        app.dispatch_gpui_workspace_action_toast(
                            "error",
                            tr("Couldn't change the Library"),
                            &error,
                            cx,
                        );
                    });
                    page.look_anew(cx);
                }
                None => {
                    page.changed(&item, cx);
                    if !listed {
                        page.offer_undo(item, cx);
                    }
                }
            });
        })
        .detach();
    }

    fn offer_undo(&self, item: Rc<Item>, cx: &mut Context<Self>) {
        let (page, machine) = (cx.weak_entity(), self.machine_of(&item));
        let _ = self.app.update(cx, |app, cx| {
            app.show_undo_notice(
                tr("Removed from list").to_string(),
                Some(tr("The file stays where it is.").to_string()),
                move |app, cx| {
                    let shown = page.update(cx, |page, cx| page.set_listed(&item, true, cx));
                    if shown.is_err() {
                        put_back(app, &machine, item.id, cx);
                    }
                },
                cx,
            );
        });
    }

    /// After a file changed its name or went.
    fn changed(&mut self, item: &Item, cx: &mut Context<Self>) {
        if item.media_id.is_some()
            && let Some(media) = self.media.clone()
        {
            media.update(cx, |media, cx| media.reload(cx));
        }
        self.look_anew(cx);
    }

    pub(super) fn render_dialog(
        &self,
        p: &ModalPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let dialog = self.dialog.as_ref()?;
        let item = &dialog.item;
        let name = crate::app::screenshot_mode::masked_string(item.name.clone());
        let delete = dialog.asks == Asks::Delete;
        let title = if delete {
            tr_args("Delete {name}?", &[("name", &name)])
        } else {
            tr("Rename the file").to_string()
        };
        let (yes, tone) = if delete {
            (tr("Delete"), ModalButtonTone::Danger)
        } else {
            (tr("Rename"), ModalButtonTone::Primary)
        };
        let lines = if delete {
            self.what_a_delete_does(item)
        } else {
            what_a_rename_does(item)
        };
        let card = v_flex()
            .id("library-dialog")
            .occlude()
            .w(px(420.0))
            .max_w_full()
            .p(px(20.0))
            .gap(px(12.0))
            .rounded(px(14.0))
            .border_1()
            .border_color(hsla(p.hairline))
            .bg(hsla(p.solid_surface))
            .shadow_lg()
            .child(
                div()
                    .text_size(px(15.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(p.foreground))
                    .child(title),
            )
            .when(!delete, |card| {
                card.child(modal_text_input(p, &self.rename, dialog.busy, window, cx))
            })
            .children(lines.into_iter().map(|line| {
                div()
                    .text_size(px(13.0))
                    .line_height(px(18.0))
                    .text_color(hsla(p.muted))
                    .child(line)
            }))
            .children(dialog.error.clone().map(|error| {
                div()
                    .text_size(px(13.0))
                    .text_color(hsla(p.destructive))
                    .child(error)
            }))
            .child(
                h_flex()
                    .w_full()
                    .gap(px(8.0))
                    .child(modal_action_button(
                        p,
                        "library-dialog-no",
                        tr("Cancel"),
                        None,
                        ModalButtonTone::Neutral,
                        false,
                        |page: &mut Self, window, cx| page.close_dialog(window, cx),
                        cx,
                    ))
                    .child(modal_action_button(
                        p,
                        "library-dialog-yes",
                        yes,
                        None,
                        tone,
                        dialog.busy,
                        |page: &mut Self, _, cx| page.confirm_dialog(cx),
                        cx,
                    )),
            );
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .p(px(16.0))
                .bg(gpui::black().opacity(0.4))
                .child(card)
                .into_any_element(),
        )
    }

    fn what_a_delete_does(&self, item: &Item) -> Vec<String> {
        let mut lines = vec![match self.computer_name(item.on) {
            "" => tr("The file goes to the Trash.").to_string(),
            name => tr_args(
                "The file goes to the Trash of {computer}.",
                &[("computer", name)],
            ),
        }];
        if item.media_id.is_some() {
            lines.push(tr("It leaves Media Gen too.").to_string());
        }
        if item.page_id.is_some() {
            lines.push(tr("The page itself and your answers stay under Live pages.").to_string());
        } else if item.origin.is_some() && item.media_id.is_none() {
            lines.push(tr("The file it was copied from stays where it is.").to_string());
        }
        lines
    }

    /// Where a sound is played from: the file itself on this computer, else a copy that comes when
    /// Play is pressed.
    pub(super) fn sound_source(&self, item: &Rc<Item>, cx: &mut Context<Self>) -> SoundSource {
        let machine = self.machine_of(item);
        let key = format!("library\n{machine}\n{}", item.path);
        #[cfg(not(ghostex_web))]
        if machine.is_empty() {
            let file = crate::app::sound_player::SoundData::File((&item.path).into());
            return SoundSource::new(key, item.name.clone(), SoundLoad::Ready(file));
        }
        let (page, item_there) = (cx.weak_entity(), item.clone());
        let load = SoundLoad::Fetch(Rc::new(move |cx| {
            let machine = machine.clone();
            let item = item_there.clone();
            page.update(cx, |page, cx| page.fetch_sound(machine, &item, cx))
                .unwrap_or_else(|_| {
                    gpui::Task::ready(Err(crate::app::sound_player::SoundFailure::Unreachable))
                })
        }));
        SoundSource::new(key, item.name.clone(), load)
    }

    /// The project a call about the file goes through: its own, or any its computer still has.
    pub(super) fn project_for(
        &self,
        machine: &str,
        item: &Item,
        cx: &gpui::App,
    ) -> Option<Project> {
        let machine = if machine.is_empty() {
            MachineId::Local
        } else {
            MachineId::Remote(machine.to_string())
        };
        let app = self.app.upgrade()?;
        let loaded = app.read(cx).gx_store.core.presentation().loaded(&machine)?;
        let own = item.project_id.as_deref();
        let project = own.and_then(|id| loaded.project(id)).or_else(|| {
            loaded
                .projects()
                .iter()
                .find(|project| project.path.is_some())
        })?;
        Some(Project {
            id: project.project_id.clone(),
            #[cfg(not(ghostex_web))]
            path: project.path.clone().unwrap_or_default().into(),
        })
    }
}

pub(super) struct Project {
    pub(super) id: String,
    #[cfg(not(ghostex_web))]
    pub(super) path: std::path::PathBuf,
}

fn what_a_rename_does(item: &Item) -> Vec<String> {
    // Written straight into the folder by its agent, so its chat names this very file.
    let named_there = item.origin.is_none() && item.session_id.is_some() && item.media_id.is_none();
    (named_there && item.source != "page")
        .then(|| tr("Its chat knows it by the old name and won't show it any more.").to_string())
        .into_iter()
        .collect()
}

/// Undo, pressed after the page was closed.
fn put_back(app: &GhostexGpuiApp, machine: &str, id: i64, cx: &mut Context<GhostexGpuiApp>) {
    let remote = app.gpui_remote_gxserver_request_target(machine);
    // Never this computer in the place of one that is away.
    let is_away = remote.is_none() && !machine.is_empty();
    let params = json!({ "ids": [id] });
    cx.spawn(async move |app, cx| {
        let answer = if is_away {
            Err(None)
        } else {
            gx_rpc_with_timeout(remote, "/api/putBackLibraryItems", params, TIMEOUT)
                .await
                .map_err(Some)
        };
        let Some(error) = refusal(answer) else {
            return;
        };
        let _ = app.update(cx, |app, cx| {
            let title = tr("Couldn't change the Library");
            app.dispatch_gpui_workspace_action_toast("error", title, &error, cx);
        });
    })
    .detach();
}

/// Why a rename or a delete did not work, in words for the user.
fn refusal(answer: Result<Value, Option<crate::app::gx_store::GxRpcError>>) -> Option<String> {
    match answer {
        Ok(answer) => (answer["problems"].as_object())
            .and_then(|problems| problems.values().next())
            .map(|problem| match problem.as_str() {
                Some(why) => tr_sent(why),
                None => tr("That did not work.").to_string(),
            }),
        Err(Some(error)) if !error.unanswered => Some(tr_sent(&error.message)),
        Err(_) => Some(tr("That computer can't be reached now.").to_string()),
    }
}

/// The picture a computer answers with (`/api/readSessionChatImage`).
#[cfg_attr(ghostex_web, allow(dead_code))]
pub(super) fn picture(answer: &Value) -> Option<gpui::Image> {
    let media = answer["mediaType"].as_str()?;
    let format = gpui::ImageFormat::from_mime_type(media)
        .or_else(|| (media == "image/x-icon").then_some(gpui::ImageFormat::Ico))?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(answer["base64Data"].as_str()?)
        .ok()?;
    Some(gpui::Image::from_bytes(format, bytes))
}

impl GhostexGpuiApp {
    /// A row of the Library's menu (native_sidebar/actions.rs).
    pub(crate) fn run_library_menu_command(
        &mut self,
        command: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(page), Some(op)) = (self.library_takeover.clone(), command["op"].as_str()) else {
            return;
        };
        let op = op.to_string();
        // The page asks this app for things, so not while it is being updated.
        window.defer(cx, move |window, cx| {
            page.update(cx, |page, cx| page.run_menu(&op, window, cx));
        });
    }
}

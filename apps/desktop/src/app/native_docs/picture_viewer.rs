//! The full-window picture viewer outside a chat: the chat's image preview, over the whole main
//! window. Files opens its picture in it, and `open_picture_gallery` takes any list of pictures,
//! from this computer or another one, with the small ones at the bottom.
//!
//! CDXC:Docs 2026-10-24 SEE-ALSO:
//! The chat's viewer (apps/desktop/src/app/native_chat/image_viewer/) belongs to a chat pane and reads its pictures through the session, so Files draws the same viewer here on the same stage (`PictureStage` in its pan.rs): the picture opens centred, the wheel or a pinch zooms, dragging moves it, and Escape, the close button or a click anywhere closes it. Its copy buttons are the chat's Copy path and Copy image. A change to how the chat's viewer looks belongs in both.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

use futures::FutureExt as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, AppContext as _, Context, FocusHandle, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, Pixels, Render, Size, StatefulInteractiveElement as _, Styled as _,
    StyledImage as _, Task, WeakEntity, Window, WindowBounds, WindowOptions, div, img, point, px,
    svg,
};
use gpui_component::Root;

use crate::GhostexGpuiApp;
use crate::app::native_chat::appearance::ChatAppearance;
use crate::app::native_chat::image_viewer::gallery::{Gallery, small_of};
use crate::app::native_chat::image_viewer::pan::PictureStage;

/// A picture of the list the viewer goes through.
pub(crate) struct GalleryPicture {
    /// The file's full path, for Copy path.
    pub(crate) path: String,
    /// The other computer the picture is on, by its name.
    pub(crate) computer: Option<String>,
    /// Its download, `None` where none is offered.
    pub(crate) download: Option<super::download::DocsDownload>,
    /// What stands for it in the row at the bottom. `None`: the viewer reads the picture and
    /// shrinks it itself once it comes into sight.
    pub(crate) small: Option<gpui::ImageSource>,
}

/// Reads the picture at that place in the list, wherever it is. Asked for the shown one and the one
/// on each side; an error is a sentence for the user. A picture it has at hand (the task is ready
/// at once) stays the caller's to free, any other is the viewer's.
pub(crate) type PictureReader =
    Rc<dyn Fn(usize, &mut App) -> Task<Result<Arc<gpui::Image>, String>>>;

enum Loaded {
    Reading(#[expect(dead_code, reason = "dropping it ends the reading")] Task<()>),
    Ready {
        picture: Arc<gpui::Image>,
        natural: Option<Size<Pixels>>,
        /// Read for this viewer, which then frees what was decoded to draw it.
        own: bool,
    },
    Failed(String),
}

impl Loaded {
    fn new(read: Result<Arc<gpui::Image>, String>, own: bool) -> Self {
        match read {
            Ok(picture) => Self::Ready {
                natural: super::picture_zoom::natural_size(&picture),
                picture,
                own,
            },
            Err(error) => Self::Failed(error),
        }
    }
}

enum Small {
    Reading(#[expect(dead_code, reason = "dropping it ends the reading")] Task<()>),
    Done(Option<gpui::ImageSource>),
}

/// How many small pictures are read at the same time.
const SMALLS_AT_ONCE: usize = 4;
/// Past this many, those out of sight are let go.
const SMALLS_KEPT: usize = 300;

pub(crate) struct DocsPictureViewer {
    app: WeakEntity<GhostexGpuiApp>,
    pictures: Rc<Vec<GalleryPicture>>,
    index: usize,
    read: PictureReader,
    /// The shown picture and the one on each side.
    loaded: BTreeMap<usize, Loaded>,
    /// The small ones the list came without, read as they come into sight.
    smalls: Rc<RefCell<BTreeMap<usize, Small>>>,
    gallery: Gallery,
    stage: PictureStage,
    completed: Option<&'static str>,
    focus: FocusHandle,
}

impl super::picture_zoom::DocsPictureHost for GhostexGpuiApp {
    fn docs_active_picture(&self) -> Option<(String, Arc<gpui::Image>)> {
        let document = self.native_docs.active_document()?;
        if document.kind != super::state::DocsFileKind::Image || document.svg_source {
            return None;
        }
        Some((document.path.to_string(), document.image.clone()?))
    }

    fn docs_picture_view(
        &mut self,
        path: &str,
    ) -> Option<&mut super::picture_zoom::DocsPictureView> {
        self.native_docs
            .document_mut(path)
            .map(|document| &mut document.picture)
    }

    fn docs_open_picture_viewer(&mut self, path: &str, cx: &mut Context<Self>) {
        self.native_docs_open_picture_viewer(path, cx);
    }
}

impl GhostexGpuiApp {
    /// Opens `path`'s picture in the full-window viewer, to go through its folder's pictures.
    ///
    /// CDXC:Docs 2026-12-30 DECISION:
    /// User: "in the big preview wish i got the thumbnails at the bottom always in ghostex everywhere", so a picture opened from Files goes through the pictures of its folder, in the tree's order. A folder with thousands must open just as fast: the picture is there already, the list is the tree's, and only the small pictures in sight are read (`read_smalls`). A folder the tree has not listed yet fills in once it is.
    pub(crate) fn native_docs_open_picture_viewer(&mut self, path: &str, cx: &mut Context<Self>) {
        let Some(picture) = self
            .native_docs
            .document(path)
            .and_then(|document| document.image.clone())
        else {
            return;
        };
        let beside = self.native_docs_pictures_beside(path);
        // A file outside the project stands alone, on another computer for its chat only.
        let lists = beside.is_none() && !Self::native_docs_is_outside_file(path);
        let list = beside.unwrap_or_else(|| vec![path.to_string()]);
        let (pictures, index, read) = self.native_docs_picture_list(path, picture.clone(), list);
        self.open_picture_gallery(pictures, index, read, cx);
        if !lists {
            return;
        }
        let opened = path.to_string();
        self.native_docs_list_pictures_beside(path, cx, move |this, list, cx| {
            if !list.contains(&opened) {
                return;
            }
            let (pictures, index, read) = this.native_docs_picture_list(&opened, picture, list);
            let Some(viewer) = this.native_docs.picture_viewer else {
                return;
            };
            let _ = viewer.update(cx, |root, _, cx| {
                if let Ok(viewer) = root.view().clone().downcast::<DocsPictureViewer>() {
                    viewer.update(cx, |viewer, cx| {
                        // Another picture may have been opened by now.
                        if viewer.current().path == pictures[index].path {
                            viewer.take_list(pictures, index, read, cx);
                        }
                    });
                }
            });
        });
    }

    /// `list` as the viewer takes it, the place of `opened` in it, and how one is read.
    fn native_docs_picture_list(
        &self,
        opened: &str,
        picture: Arc<gpui::Image>,
        list: Vec<String>,
    ) -> (Vec<GalleryPicture>, usize, PictureReader) {
        let index = list.iter().position(|path| path == opened).unwrap_or(0);
        let other = self
            .native_docs_remote_target()
            .map(|(reference, _)| reference);
        let computer = other.as_ref().and_then(|reference| {
            self.coordinator_remote_computer_name(&ghostex_gx_core::MachineId::Remote(
                reference.remote_machine_id.clone(),
            ))
        });
        let pictures = list
            .iter()
            .map(|path| {
                let file = std::path::Path::new(path);
                GalleryPicture {
                    path: match &self.native_docs.project {
                        Some(project) if !file.is_absolute() => {
                            project.absolute_path(file).to_string_lossy().into_owned()
                        }
                        _ => path.clone(),
                    },
                    computer: computer.clone(),
                    download: self.native_docs_download_from(path, other.as_ref()),
                    small: None,
                }
            })
            .collect();
        let scope = self.manage_docs_resource_scope();
        let read: PictureReader = Rc::new(move |at, cx| {
            if at == index {
                return Task::ready(Ok(picture.clone()));
            }
            let (scope, path) = (scope.clone(), list[at].clone());
            cx.background_executor().spawn(async move {
                scope
                    .and_then(|scope| {
                        crate::app::helpers::manage_docs_resources::read_manage_docs_resource(
                            &scope, &path,
                        )
                    })
                    .map(|bytes| {
                        let format = super::documents::docs_image_format(&path);
                        Arc::new(gpui::Image::from_bytes(format, bytes))
                    })
                    .ok_or_else(|| "This image couldn't be read.".to_string())
            })
        });
        (pictures, index, read)
    }

    /// Opens a list of pictures large, over the whole window, at `index`.
    pub(crate) fn open_picture_gallery(
        &mut self,
        pictures: Vec<GalleryPicture>,
        index: usize,
        read: PictureReader,
        cx: &mut Context<Self>,
    ) {
        if pictures.is_empty() {
            return;
        }
        let index = index.min(pictures.len() - 1);
        let Some(main) = self.main_window_handle else {
            return;
        };
        self.native_docs_close_picture_viewer(cx);
        let parent = self.parent_ns_view;
        let glass = crate::app::helpers::window_glass_active();
        let app = cx.weak_entity();
        cx.defer(move |cx| {
            let result = main
                .update(cx, |_, window, cx| {
                    let origin = window.bounds().origin
                        + point(
                            px(0.0),
                            (window.bounds().size.height - window.viewport_size().height)
                                .max(px(0.0)),
                        );
                    (
                        gpui::Bounds::new(origin, window.viewport_size()),
                        crate::app::window::popup_frame::PopupOwner::of(window, cx),
                    )
                })
                .and_then(|(bounds, owner)| {
                    let display_id = owner.display_for(bounds, cx);
                    let app = app.clone();
                    let take_focus = crate::app::window_activation::may_take_keyboard(cx);
                    cx.open_window(
                        WindowOptions {
                            kind: crate::app::window::popup_frame::child_window_kind(),
                            window_decorations:
                                crate::app::window::popup_frame::child_window_decorations(),
                            #[cfg(target_os = "linux")]
                            x11_parent: Some(main),
                            window_bounds: Some(WindowBounds::Windowed(bounds)),
                            display_id,
                            app_id: crate::gpui_platform_window_app_id(),
                            icon: crate::gpui_platform_window_icon(),
                            focus: take_focus,
                            show: true,
                            is_resizable: false,
                            is_minimizable: false,
                            is_movable: false,
                            titlebar: None,
                            window_background: if glass {
                                gpui::WindowBackgroundAppearance::Blurred
                            } else {
                                gpui::WindowBackgroundAppearance::Transparent
                            },
                            ..Default::default()
                        },
                        move |window, cx| {
                            crate::app::window::popup_frame::strip_gpui_popup_window_frame(window);
                            if glass {
                                crate::app::helpers::apply_frosted_menu_blur(window);
                            }
                            crate::app::window::attach_gpui_app_modal_window_to_main_window(
                                window, parent,
                            );
                            #[cfg(target_os = "windows")]
                            crate::app::window::own_gpui_popup_window(window, parent);
                            let view = cx.new(|cx| {
                                let focus = cx.focus_handle();
                                focus.focus(window, cx);
                                crate::app::window_activation::activate_window_if_frontmost(
                                    window,
                                    cx,
                                    "picture viewer",
                                );
                                cx.on_release(|this: &mut DocsPictureViewer, cx| {
                                    let loaded = std::mem::take(&mut this.loaded);
                                    this.release(loaded.into_values(), cx);
                                    let smalls = std::mem::take(&mut *this.smalls.borrow_mut());
                                    DocsPictureViewer::release_smalls(smalls.into_values(), cx);
                                })
                                .detach();
                                let mut viewer = DocsPictureViewer {
                                    app,
                                    pictures: Rc::new(pictures),
                                    index,
                                    read,
                                    loaded: BTreeMap::new(),
                                    smalls: Rc::default(),
                                    gallery: Gallery::default(),
                                    stage: PictureStage::default(),
                                    completed: None,
                                    focus,
                                };
                                viewer.load(cx);
                                viewer
                            });
                            cx.new(|cx| {
                                Root::new(view, window, cx)
                                    .bordered(false)
                                    .bg(gpui::transparent_black())
                            })
                        },
                    )
                });
            if let Ok(handle) = result {
                let _ = app.update(cx, |app, _| app.native_docs.picture_viewer = Some(handle));
            }
        });
    }

    pub(crate) fn native_docs_close_picture_viewer(&mut self, cx: &mut Context<Self>) {
        let Some(handle) = self.native_docs.picture_viewer.take() else {
            return;
        };
        let main = self.main_window_handle;
        cx.defer(move |cx| {
            let was_frontmost = crate::app::window_activation::may_take_keyboard(cx);
            let _ = handle.update(cx, |_, window, _| window.remove_window());
            if let Some(main) = main {
                let _ = main.update(cx, |_, window, _| {
                    crate::app::window_activation::activate_window_if_allowed(
                        window,
                        was_frontmost,
                        "picture viewer closed",
                    );
                });
            }
        });
    }
}

impl DocsPictureViewer {
    fn current(&self) -> &GalleryPicture {
        &self.pictures[self.index]
    }

    /// Reads the shown picture and the one on each side, and lets the others go.
    fn load(&mut self, cx: &mut Context<Self>) {
        let first = self.index.saturating_sub(1);
        let last = (self.index + 1).min(self.pictures.len() - 1);
        let (near, gone): (BTreeMap<_, _>, BTreeMap<_, _>) = std::mem::take(&mut self.loaded)
            .into_iter()
            .partition(|(at, _)| (first..=last).contains(at));
        self.loaded = near;
        self.release(gone.into_values(), cx);
        for at in [self.index, last, first] {
            if self.loaded.contains_key(&at) {
                continue;
            }
            let mut reading = (self.read)(at, cx);
            let loaded = match (&mut reading).now_or_never() {
                Some(read) => Loaded::new(read, false),
                None => Loaded::Reading(cx.spawn(async move |this, cx| {
                    let read = reading.await;
                    let _ = this.update(cx, |this, cx| {
                        this.loaded.insert(at, Loaded::new(read, true));
                        cx.notify();
                    });
                })),
            };
            self.loaded.insert(at, loaded);
        }
    }

    /// Frees what was decoded to draw these.
    fn release(&self, gone: impl Iterator<Item = Loaded>, cx: &mut App) {
        for loaded in gone {
            if let Loaded::Ready {
                picture, own: true, ..
            } = loaded
            {
                cx.defer(move |cx| picture.remove_asset(cx));
            }
        }
    }

    fn release_smalls(gone: impl Iterator<Item = Small>, cx: &mut App) {
        for small in gone {
            match small {
                Small::Done(Some(gpui::ImageSource::Render(small))) => {
                    cx.defer(move |cx| cx.drop_image(small, None));
                }
                Small::Done(Some(small)) => cx.defer(move |cx| small.remove_asset(cx)),
                _ => {}
            }
        }
    }

    /// Reads the small pictures `in_sight` that the list came without, a few at a time: each one
    /// that is done draws the viewer again, which asks for the next.
    fn read_smalls(&mut self, in_sight: &[usize], cx: &mut Context<Self>) {
        let smalls = self.smalls.clone();
        let mut smalls = smalls.borrow_mut();
        if smalls.len() > SMALLS_KEPT {
            let (near, gone): (BTreeMap<_, _>, BTreeMap<_, _>) = std::mem::take(&mut *smalls)
                .into_iter()
                .partition(|(at, _)| in_sight.contains(at));
            *smalls = near;
            Self::release_smalls(gone.into_values(), cx);
        }
        let reading = |small: &&Small| matches!(small, Small::Reading(_));
        let mut free = SMALLS_AT_ONCE.saturating_sub(smalls.values().filter(reading).count());
        for &at in in_sight {
            if free == 0 {
                return;
            }
            if self.pictures[at].small.is_some() || smalls.contains_key(&at) {
                continue;
            }
            free -= 1;
            let picture = match self.loaded.get(&at) {
                Some(Loaded::Ready { picture, .. }) => Task::ready(Ok(picture.clone())),
                _ => (self.read)(at, cx),
            };
            let task = cx.spawn(async move |this, cx| {
                let small = match picture.await {
                    Ok(picture) if picture.format == gpui::ImageFormat::Svg => Some(picture.into()),
                    Ok(picture) => cx
                        .background_executor()
                        .spawn(async move { small_of(&picture) })
                        .await
                        .map(|small| Arc::new(small).into()),
                    Err(_) => None,
                };
                let _ = this.update(cx, |this, cx| {
                    this.smalls.borrow_mut().insert(at, Small::Done(small));
                    cx.notify();
                });
            });
            smalls.insert(at, Small::Reading(task));
        }
    }

    /// The whole list, once it is known, for a viewer that opened on one picture alone.
    fn take_list(
        &mut self,
        pictures: Vec<GalleryPicture>,
        index: usize,
        read: PictureReader,
        cx: &mut Context<Self>,
    ) {
        if self.pictures.len() > 1 || index >= pictures.len() {
            return;
        }
        let shown = self.loaded.remove(&self.index);
        self.pictures = Rc::new(pictures);
        self.index = index;
        self.read = read;
        self.loaded.extend(shown.map(|shown| (index, shown)));
        self.load(cx);
        cx.notify();
    }

    /// Shows another picture of the list.
    fn go(&mut self, index: usize, cx: &mut Context<Self>) {
        if index >= self.pictures.len() || index == self.index {
            return;
        }
        self.index = index;
        self.completed = None;
        self.stage.reset();
        self.load(cx);
        cx.notify();
    }

    fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        if let Some(to) = self.index.checked_add_signed(delta) {
            self.go(to, cx);
        }
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        let _ = self
            .app
            .update(cx, |app, cx| app.native_docs_close_picture_viewer(cx));
    }

    fn action_button(
        &self,
        id: &'static str,
        // Asked when the tooltip opens: Download says Cancel Download while it runs.
        label: impl Fn() -> gpui::SharedString + 'static,
        icon: &'static str,
        done: bool,
        p: &ChatAppearance,
        cx: &Context<Self>,
        action: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> gpui::AnyElement {
        div()
            .id(id)
            .size(px(28.0))
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(|style| style.bg(p.input))
            .tooltip(move |window, cx| {
                crate::app::screenshot_mode::tooltip(label()).build(window, cx)
            })
            .child(
                svg()
                    .path(if done { "titlebar/check.svg" } else { icon })
                    .size(px(15.0))
                    .text_color(crate::app::helpers::titlebar_popup_menu_foreground()),
            )
            .on_click(cx.listener(move |this, _, _, cx| action(this, cx)))
            .into_any_element()
    }
}

impl Render for DocsPictureViewer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = ChatAppearance::current(&serde_json::Value::Null);
        use crate::app::window::window_name::{file_name, name_window};
        name_window(window, file_name(&self.current().path), cx);
        if window.focused(cx).is_none() {
            self.focus.focus(window, cx);
        }
        let viewport = window.viewport_size();
        // The sidebar tooltip bubble's fill: these float over the picture (CDXC:Tooltips 2026-10-25
        // on `in_window_bubble`).
        let surface = crate::app::native_sidebar::link_chips::in_window_bubble(
            crate::app::helpers::window_glass_active(),
        )
        .fill;
        let (picture, natural, note) = match self.loaded.get(&self.index) {
            Some(Loaded::Ready {
                picture, natural, ..
            }) => (Some(picture.clone()), *natural, None),
            Some(Loaded::Failed(error)) => (None, None, Some(error.clone())),
            _ => (None, None, Some(ghostex_i18n::tr("Loading…").to_string())),
        };
        let (index, count) = (self.index, self.pictures.len());
        self.stage.among(index, count);
        let body = self.stage.draw(
            viewport,
            natural,
            |size| {
                let Some(picture) = picture else {
                    let note = div()
                        .max_w_full()
                        .px(px(12.0))
                        .py(px(6.0))
                        .rounded(px(crate::app::window::native_modal_kit::UI_RADIUS_PANEL))
                        .bg(surface)
                        .text_size(px(13.0))
                        .text_color(crate::app::helpers::titlebar_popup_menu_foreground())
                        .children(note);
                    return div()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(note)
                        .into_any_element();
                };
                div()
                    .id("docs-picture-viewer-picture")
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .child(
                        img(picture)
                            .w(size.width)
                            .h(size.height)
                            .object_fit(gpui::ObjectFit::Contain),
                    )
                    .into_any_element()
            },
            |this: &mut Self| &mut this.stage,
            Self::go,
            |this, cx| this.close(cx),
            cx,
        );
        let (pictures, smalls) = (self.pictures.clone(), self.smalls.clone());
        let in_sight = Rc::new(RefCell::new(Vec::new()));
        let asked = in_sight.clone();
        let gallery = self.gallery.draw(
            index,
            count,
            viewport,
            &p,
            move |at, _| {
                asked.borrow_mut().push(at);
                let small = match (&pictures[at].small, smalls.borrow().get(&at)) {
                    (Some(small), _) | (None, Some(Small::Done(Some(small)))) => small.clone(),
                    _ => return None,
                };
                Some(img(small))
            },
            |this: &mut Self| &mut this.gallery,
            Self::go,
            cx,
        );
        self.read_smalls(&in_sight.take(), cx);
        let surface_hover =
            surface.blend(crate::app::helpers::titlebar_popup_menu_foreground().opacity(0.1));
        let completed = self.completed;
        let copy_path: gpui::SharedString =
            ghostex_gx_core::copy_path::copy_path_button(self.current().computer.as_deref()).into();
        // The X takes the top-left corner on macOS and the toolbar the whole right one
        // (CDXC:AppModal 2026-11-10 in window/round_close_button.rs).
        let close_on_left = crate::app::window::round_close_button::close_buttons_on_left();
        let toolbar = div()
            .absolute()
            .top(px(12.0))
            .right(px(if close_on_left { 12.0 } else { 56.0 }))
            .flex()
            .items_center()
            .rounded(px(crate::app::window::native_modal_kit::UI_RADIUS_PANEL))
            .border_1()
            .border_color(p.control_border)
            .bg(surface)
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(self.action_button(
                "docs-picture-copy-path",
                move || copy_path.clone(),
                "titlebar/link.svg",
                completed == Some("Path copied"),
                &p,
                cx,
                |this, cx| {
                    crate::app::helpers::gpui_copy_path_to_clipboard(
                        this.current().path.clone(),
                        this.current().computer.as_deref(),
                        cx,
                    );
                    this.completed = Some("Path copied");
                    cx.notify();
                },
            ))
            .children(self.current().download.clone().map(|file| {
                let running = GhostexGpuiApp::is_downloading(&file);
                let asked = file.clone();
                self.action_button(
                    "docs-picture-download",
                    move || {
                        let running = GhostexGpuiApp::is_downloading(&asked);
                        let label = if running {
                            "Cancel Download"
                        } else {
                            "Download"
                        };
                        ghostex_i18n::tr(label).into()
                    },
                    "titlebar/download.svg",
                    completed == Some("Downloading") && !running,
                    &p,
                    cx,
                    move |this, cx| {
                        // The second press cancels, so nothing was saved.
                        let cancels = GhostexGpuiApp::is_downloading(&file);
                        let file = file.clone();
                        let _ = this
                            .app
                            .update(cx, |app, cx| app.native_docs_start_download(file, cx));
                        this.completed = (!cancels).then_some("Downloading");
                        cx.notify();
                    },
                )
            }))
            .child(self.action_button(
                "docs-picture-copy",
                || "Copy image".into(),
                "titlebar/copy.svg",
                completed == Some("Image copied"),
                &p,
                cx,
                |this, cx| {
                    let Some(Loaded::Ready { picture, .. }) = this.loaded.get(&this.index) else {
                        return;
                    };
                    // The tick only for a copy that landed; a failed one says so itself.
                    this.completed =
                        crate::app::helpers::gpui_copy_picture_to_clipboard(picture, cx)
                            .then_some("Image copied");
                    cx.notify();
                },
            ));
        let close = div()
            .absolute()
            .top(px(12.0))
            .map(|close| {
                if close_on_left {
                    close.left(px(12.0))
                } else {
                    close.right(px(12.0))
                }
            })
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .id("docs-picture-viewer-close")
                    .size(px(32.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(surface)
                    .when(p.light, |this| this.border_1().border_color(p.border))
                    .cursor_pointer()
                    .hover(move |style| style.bg(surface_hover))
                    .child(
                        svg()
                            .path("titlebar/x.svg")
                            .size(px(18.0))
                            .text_color(crate::app::helpers::titlebar_popup_menu_foreground()),
                    )
                    .tooltip(|window, cx| {
                        crate::app::screenshot_mode::tooltip("Close (or click anywhere)")
                            .build(window, cx)
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
            );
        // CDXC:Theming 2026-11-20 (decision in helpers/chrome_palette.rs): under glass the
        // backdrop is a veil of the view's own background (the chat's work area colour) at 60%,
        // as `glass_veil` in helpers/window_glass.rs, not black at 45%.
        let dim = if crate::app::helpers::window_glass_active() {
            p.background.opacity(0.6)
        } else {
            gpui::black().opacity(0.7)
        };
        div()
            .size_full()
            .relative()
            .track_focus(&self.focus)
            .font_family(p.font.clone())
            .flex()
            .flex_col()
            .bg(dim)
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| this.close(cx)),
            )
            .capture_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                let handled = match event.keystroke.key.as_str() {
                    "escape" => {
                        this.close(cx);
                        true
                    }
                    "left" | "up" | "right" | "down" => {
                        let back = matches!(event.keystroke.key.as_str(), "left" | "up");
                        this.step(if back { -1 } else { 1 }, cx);
                        true
                    }
                    "enter" | "space" => {
                        this.stage.step();
                        cx.notify();
                        true
                    }
                    _ => false,
                };
                if handled {
                    cx.stop_propagation();
                    window.prevent_default();
                }
            }))
            .child(body)
            .children(gallery)
            .child(toolbar)
            .child(close)
    }
}

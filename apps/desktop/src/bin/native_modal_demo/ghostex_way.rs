//! "How Ghostex works" preview. Run with `GHOSTEX_NATIVE_MODAL_DEMO=ghostex-way` and
//! `GHOSTEX_NATIVE_MODAL_DEMO_THEME=dark|light`. The app draws the round X in a window of its own
//! (window/modal_window_frame.rs); the preview draws the same button inside the corner with the
//! same rule: it shows while the pointer is in the card's top 80px or on the X (state `hover`
//! shows it without the pointer, for a screenshot), fading in and out as the app's does. With no
//! state (or `animate`) it opens with its entrance and the chat box types once; `still` holds its first
//! line with no motion, `scroll-<points>` also starts that far down.
use super::ghostex_way_modal::*;
use super::native_modal_kit::*;
use super::round_close_button::{close_buttons_on_left, refresh_close_button_side};
use gpui::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, MouseMoveEvent,
    ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use std::rc::Rc;

// CDXC:Onboarding 2026-12-12 DECISION:
// The user disliked the clear rim and the X ignoring Close buttons on the right. The preview
// has only one window. Keep the entire X in its top band instead of adding a transparent gutter
// around all four sides to fit the half outside the real modal.
const CLOSE_INSET: f32 = 8.0;

struct GhostexWayDemo {
    palette: ModalPalette,
    content: Entity<GpuiGhostexWayModalWindow>,
    force_shown: bool,
    pointer_near_top: bool,
    fade: ModalCornerCloseFade,
}

impl GhostexWayDemo {
    fn pointer_moved(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        let near = (0.0..=MODAL_CORNER_CLOSE_REVEAL_HEIGHT).contains(&f32::from(event.position.y));
        if near != self.pointer_near_top {
            self.pointer_near_top = near;
            cx.notify();
        }
    }
}

impl Render for GhostexWayDemo {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let shown = self.force_shown || self.pointer_near_top;
        // The app's X window fades the same way (window/modal_window_frame.rs); `hover` shows it
        // at once, for a screenshot.
        self.fade.set(shown, cx.reduce_motion() || self.force_shown);
        let opacity = self.fade.opacity(window);
        let close = modal_corner_close_button(
            &p,
            "ghostex-way-demo-close",
            ModalCornerCloseFade::reveal(opacity),
            |_: &mut Self, _, cx| {
                eprintln!("ghostex-way: close");
                cx.quit();
            },
            cx,
        )
        .absolute()
        .top(px(CLOSE_INSET))
        .size(px(MODAL_CORNER_CLOSE_SIZE))
        .opacity(opacity);
        let close = if close_buttons_on_left() {
            close.left(px(CLOSE_INSET))
        } else {
            close.right(px(CLOSE_INSET))
        };
        div()
            .id("ghostex-way-demo")
            .relative()
            .size_full()
            .on_mouse_move(cx.listener(Self::pointer_moved))
            .on_hover(cx.listener(|this, hovered, _, cx| {
                if !hovered && this.pointer_near_top {
                    this.pointer_near_top = false;
                    cx.notify();
                }
            }))
            .child(self.content.clone())
            .child(close)
    }
}

pub(super) fn open(demo: &super::DemoEnv, cx: &mut App) {
    // Unlike the app, the demo has no settings observer. Read the active profile once, without
    // migrating, repairing or saving it. GHOSTEX_HOME also permits an isolated preview profile.
    let path = ghostex_paths::GhostexPaths::resolve().sidebar_settings_file();
    if let Ok(bytes) = std::fs::read(path)
        && let Ok(settings) = serde_json::from_slice(&bytes)
    {
        refresh_close_button_side(&settings);
    }
    let host: GhostexWayHost = Rc::new(|command, cx: &mut App| match command {
        GhostexWayCommand::Close => {
            eprintln!("ghostex-way: close");
            cx.quit();
        }
    });
    let palette = demo.palette;
    let force_shown = demo.state == "hover";
    // `scroll-<points>`: starts that far down, still.
    let scroll = demo
        .state
        .strip_prefix("scroll-")
        .and_then(|points| points.parse::<f32>().ok());
    let animate = (demo.state.is_empty() || demo.state == "animate") && !cx.reduce_motion();
    let _ = super::open_modal_window(
        GHOSTEX_WAY_MODAL_WIDTH,
        GHOSTEX_WAY_MODAL_HEIGHT,
        move |window, cx| {
            let content = cx.new(|cx| {
                let background = cx.background_executor().clone();
                let picture_background = background.clone();
                let mut view = GpuiGhostexWayModalWindow::new(
                    palette,
                    host,
                    animate,
                    move |id| {
                        background.spawn(async move {
                            // Use cached theme artwork without contacting the running app.
                            let art = ghostex_settings_catalog::artwork_by_id(id)?;
                            let store = std::env::var_os("GHOSTEX_COMPONENT_STORE_DIR")
                                .map(std::path::PathBuf::from)
                                .unwrap_or_else(|| {
                                    ghostex_paths::GhostexPaths::resolve()
                                        .data_dir
                                        .join("components")
                                });
                            std::fs::read(
                                store
                                    .join("theme-art")
                                    .join(ghostex_settings_catalog::artwork_file_name(art)),
                            )
                            .ok()
                        })
                    },
                    move |name| {
                        picture_background.spawn(async move {
                            let asset = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                                .join("../../server/assets/ghostex-way")
                                .join(format!("{name}.webp"));
                            std::fs::read(asset).ok()
                        })
                    },
                    window,
                    cx,
                );
                if let Some(y) = scroll {
                    view.preview_scroll_to(y, cx);
                }
                view
            });
            cx.new(|_| GhostexWayDemo {
                palette,
                content,
                force_shown,
                pointer_near_top: false,
                fade: ModalCornerCloseFade::default(),
            })
        },
        cx,
    );
}

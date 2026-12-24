//! Find in an island's page: a row above it with the Browser's own find bar (app/page_find_bar.rs).

use std::rc::Rc;

use gpui::{AnyElement, App, Context, Window};

use super::page_pane::PagePane;
use crate::app::page_find_bar::PageFindCommand;

impl PagePane {
    /// Takes a find key. The next and the previous match open the bar when nothing is looked for.
    pub(super) fn find(&mut self, command: Option<PageFindCommand>, cx: &mut Context<Self>) {
        let Some(page) = self.page().cloned() else {
            return;
        };
        let moved = match command {
            Some(PageFindCommand::Next) => self.find.navigate(true, Some(&page), cx),
            Some(PageFindCommand::Previous) => self.find.navigate(false, Some(&page), cx),
            Some(PageFindCommand::Close) | None => false,
        };
        if !moved {
            self.find.open();
        }
        cx.notify();
    }

    /// What Chromium counted for what is looked for.
    pub(super) fn found(&mut self, count: i32, at: i32, done: bool, cx: &mut Context<Self>) {
        if self.find.take_result(count, at, done) {
            cx.notify();
        }
    }

    pub(super) fn find_focused(&self, window: &Window, cx: &App) -> bool {
        self.find.input_focused(window, cx)
    }

    fn run_find_command(
        &mut self,
        command: PageFindCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if command == PageFindCommand::Close {
            let page = self.page().cloned();
            self.find.close_to_page(page.as_ref(), window, cx);
            cx.notify();
        } else {
            self.find(Some(command), cx);
        }
    }

    pub(super) fn render_find(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.find.sync(
            |this: &mut Self| &mut this.find,
            |this: &Self| this.page().cloned(),
            true,
            window,
            cx,
        );
        let run = Rc::new(
            |this: &mut Self, command, window: &mut Window, cx: &mut Context<Self>| {
                this.run_find_command(command, window, cx);
            },
        );
        self.find.render("island-page-find", None, run, cx)
    }
}

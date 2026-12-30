//! Opening a page or document of Ghostex in the browser or another app, and closing it here.
//!
//! CDXC:Browser 2026-12-27 DECISION:
//! User: "please when the user clicks on the button "open in external" by default we should just close it in ghostex and open it externally / we should add setting to keep it open but under power user flags basically". So every button and menu row that opens outside what is already open here closes it here afterwards, the way its x does; the setting is `keepPageOpenWhenOpenedOutside`, off by default. What was not open here (a link's menu, a card in a chat, a row of the Inbox) closes nothing.
//!
//! CDXC:Browser 2026-12-27 WHY:
//! It closes only once the outside app took it and nothing typed here would be lost. A Live page's answers and a drawing are saved first, so the browser shows them too; text in another site's form cannot be handed over, so that page stays and says why. A page that does not answer stays as well.
//! SEE-ALSO: cef/shell/page_keep_awake.rs (what was edited), apps/desktop/views/manage/embed.tsx (a drawing's save).

use std::time::{Duration, Instant};

use futures::FutureExt as _;
use gpui::{AsyncApp, Context, Entity, WeakEntity, Window};

use crate::GhostexGpuiApp;
use crate::app::element::CefSurface;
use crate::app::window::visual_page_modal::GpuiVisualPageModalWindow;

/// How long a page has to save what was just typed before it opens outside.
const SAVE_WAIT: Duration = Duration::from_secs(3);
const ANSWER_WAIT: Duration = Duration::from_secs(2);

/// What closing the page would lose: `clean`, `unsent`, `saving` (it is being kept elsewhere), or
/// `frame` (clean as far as it can see, with another site's frame in it).
const UNSENT_INPUT_QUESTION: &str = r#"(() => {
  try {
    const live = window.ghostex;
    if (live && typeof live.__pending === 'function') {
      if (typeof live.__flush === 'function') live.__flush();
      return live.__pending() ? 'saving' : 'clean';
    }
    if (window[Symbol.for('ghostex.savingWork')]) return 'saving';
    // VS Code keeps its text in editors of its own and marks an unsaved file's tab.
    if (document.querySelector('.monaco-workbench')) {
      return document.querySelector('.monaco-workbench .tab.dirty') ? 'unsent' : 'clean';
    }
    const search = (field) => field.closest('search, [role=search]')
      || ['searchbox', 'combobox'].includes(field.getAttribute('role'))
      || field.name === 'q'
      || /^(search|find|filter)\b/i.test(field.getAttribute('placeholder') || field.getAttribute('aria-label') || '');
    const windows = [window];
    let closed = false;
    for (let at = 0; at < windows.length; at += 1) {
      for (const frame of windows[at].document.querySelectorAll('iframe')) {
        try {
          if (frame.contentWindow && frame.contentWindow.document) windows.push(frame.contentWindow);
        } catch (_) { closed = true; }
      }
      for (const known of windows[at][Symbol.for('ghostex.editedFields')] || []) {
        const field = known.deref();
        if (!field || !field.isConnected || search(field)) continue;
        if (field.tagName === 'SELECT' || ['checkbox', 'radio', 'file'].includes(field.type)) return 'unsent';
        const text = field.isContentEditable ? field.textContent : field.value;
        if (typeof text === 'string' && text.trim() !== '') return 'unsent';
      }
    }
    return closed ? 'frame' : 'clean';
  } catch (_) {
    return 'unsent';
  }
})()"#;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Input {
    Clean,
    Saving,
    /// Typed and not sent, or the page did not say.
    Unsent,
}

/// What came of closing it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Closed {
    /// It is closed, or something else is in its place by now.
    Done,
    /// Something typed since is not saved.
    Unsaved,
}

type Close = dyn FnOnce(&mut GhostexGpuiApp, &mut Window, &mut Context<GhostexGpuiApp>) -> Closed;

/// Something open in Ghostex on its way outside.
pub(crate) struct Leaving {
    /// The page it runs in; `None` when it has none, or it sleeps.
    pub(crate) page: Option<WeakEntity<CefSurface>>,
    /// Opens it and says whether that worked. Runs off the main thread.
    pub(crate) open: Box<dyn FnOnce() -> Result<(), String> + Send>,
    /// Closes it the way its x does; `None` when it is not open here.
    pub(crate) close: Option<Box<Close>>,
}

impl Leaving {
    /// A web page, to the default browser.
    pub(crate) fn web(
        url: String,
        page: Option<&Entity<CefSurface>>,
        close: impl FnOnce(&mut GhostexGpuiApp, &mut Window, &mut Context<GhostexGpuiApp>) -> Closed
        + 'static,
    ) -> Self {
        Self {
            page: page.map(Entity::downgrade),
            open: Box::new(move || {
                crate::app::helpers::gpui_open_external_http_url_confirmed(&url)
            }),
            close: Some(Box::new(close)),
        }
    }
}

async fn ask(page: &WeakEntity<CefSurface>, cx: &mut AsyncApp) -> Input {
    let Some(page) = page.upgrade() else {
        return Input::Clean;
    };
    let asked = page.update(cx, |page, _| {
        page.evaluate_page_script(UNSENT_INPUT_QUESTION)
    });
    let Some(mut asked) = asked else {
        return Input::Unsent;
    };
    let timeout = cx.background_executor().timer(ANSWER_WAIT);
    let answer = futures::select! {
        answer = (&mut asked.settled).fuse() => answer.ok().flatten(),
        _ = timeout.fuse() => None,
    };
    match answer.as_deref() {
        Some("clean") => Input::Clean,
        Some("saving") => Input::Saving,
        Some("frame") if !page.update(cx, |page, _| page.typed_in_frame()) => Input::Clean,
        _ => Input::Unsent,
    }
}

/// Lets the page save first, so what opens outside has it.
async fn let_page_save(page: &WeakEntity<CefSurface>, cx: &mut AsyncApp) {
    let until = Instant::now() + SAVE_WAIT;
    while ask(page, cx).await == Input::Saving && Instant::now() < until {
        cx.background_executor()
            .timer(Duration::from_millis(100))
            .await;
    }
}

impl GhostexGpuiApp {
    /// Opens it outside, then closes it here.
    pub(crate) fn open_outside(&mut self, leaving: Leaving, cx: &mut Context<Self>) {
        let Leaving { page, open, close } = leaving;
        cx.spawn(async move |this, cx| {
            if let Some(page) = &page {
                let_page_save(page, cx).await;
            }
            let opened = cx.background_executor().spawn(async move { open() }).await;
            if let Err(why) = opened {
                let why = match close {
                    Some(_) => format!("{why} It is still open here."),
                    None => why,
                };
                let _ = this.update(cx, |this, cx| {
                    this.say_of_opening("error", "Couldn't open it outside Ghostex", &why, cx);
                });
                return;
            }
            let Some(close) = close else {
                return;
            };
            if crate::shared_settings::shared_sidebar_settings_snapshot()
                .keep_page_open_when_opened_outside()
            {
                return;
            }
            let input = match &page {
                Some(page) => ask(page, cx).await,
                None => Input::Clean,
            };
            let _ = this.update(cx, |this, cx| {
                if input != Input::Clean {
                    this.say_page_stays_open(cx);
                    return;
                }
                this.defer_in_main_window(cx, |this, window, cx| {
                    if close(this, window, cx) == Closed::Unsaved {
                        this.say_page_stays_open(cx);
                    }
                });
            });
        })
        .detach();
    }

    /// `text` in the band of the Live page `page_id`, just opened in its window or beside Gx Air.
    /// There it opens only once the main window is free (`gx_air_show_page_beside`), so this waits
    /// its turn behind it.
    pub(crate) fn say_on_open_page(
        &mut self,
        page_id: String,
        text: String,
        cx: &mut Context<Self>,
    ) {
        self.defer_in_main_window(cx, move |app, _, cx| {
            let modal = app.native_app_modal.as_ref().and_then(|modal| {
                let view = modal.view.clone();
                view.downcast::<GpuiVisualPageModalWindow>().ok()
            });
            let page = (modal.into_iter().chain(app.gx_air_page_view()))
                .find(|page| page.read(cx).page_id() == Some(page_id.as_str()));
            if let Some(page) = page {
                page.update(cx, |page, cx| page.show_notice(text, cx));
            }
        });
    }

    fn say_of_opening(&mut self, level: &str, title: &str, text: &str, cx: &mut Context<Self>) {
        let page = self.native_app_modal.as_ref().and_then(|modal| {
            let view = modal.view.clone();
            view.downcast::<GpuiVisualPageModalWindow>().ok()
        });
        match page {
            Some(page) => page.update(cx, |page, cx| {
                page.show_notice(format!("{title}. {text}"), cx)
            }),
            None => self.dispatch_gpui_app_modal_toast(level, title, text, cx),
        }
    }

    fn say_page_stays_open(&mut self, cx: &mut Context<Self>) {
        self.say_of_opening(
            "info",
            "Still open in Ghostex too",
            "It opened outside. What you typed here may not be sent or saved yet, so this one stays open.",
            cx,
        );
    }
}

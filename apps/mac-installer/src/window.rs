//! The small window with the progress bar, and the cards for questions and failures.
use ghostex_mac_installer::messages::{self, Message};
use objc2::{rc::Retained, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAlert, NSAlertFirstButtonReturn, NSApplication, NSBackingStoreType, NSColor, NSFont,
    NSFontWeightSemibold, NSImageView, NSProgressIndicator, NSTextField, NSWindow,
    NSWindowStyleMask, NSWindowTitleVisibility,
};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};

const WIDTH: f64 = 440.0;
const HEIGHT: f64 = 132.0;
const MARGIN: f64 = 24.0;
const ICON: f64 = 72.0;

pub struct ProgressWindow {
    pub window: Retained<NSWindow>,
    bar: Retained<NSProgressIndicator>,
}

fn frame(x: f64, y: f64, width: f64, height: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(width, height))
}

impl ProgressWindow {
    pub fn show(version: &str, total: u64, mtm: MainThreadMarker) -> Self {
        let (title, subtitle) = messages::installing(version);
        let style = NSWindowStyleMask::Titled
            | NSWindowStyleMask::Closable
            | NSWindowStyleMask::FullSizeContentView;
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                frame(0.0, 0.0, WIDTH, HEIGHT),
                style,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        // AppKit would release the window a second time when it closes.
        unsafe { window.setReleasedWhenClosed(false) };
        window.setTitle(&NSString::from_str(&title));
        window.setTitleVisibility(NSWindowTitleVisibility::Hidden);
        window.setTitlebarAppearsTransparent(true);
        window.setMovableByWindowBackground(true);

        let text_x = MARGIN + ICON + 18.0;
        let text_width = WIDTH - text_x - MARGIN;

        let heading = NSTextField::labelWithString(&NSString::from_str(&title), mtm);
        heading.setFont(Some(&NSFont::systemFontOfSize_weight(15.0, unsafe {
            NSFontWeightSemibold
        })));
        heading.setFrame(frame(text_x, 70.0, text_width, 20.0));

        let note = NSTextField::labelWithString(&NSString::from_str(&subtitle), mtm);
        note.setFont(Some(&NSFont::systemFontOfSize(13.0)));
        note.setTextColor(Some(&NSColor::secondaryLabelColor()));
        note.setFrame(frame(text_x, 50.0, text_width, 18.0));

        let bar = NSProgressIndicator::new(mtm);
        bar.setFrame(frame(text_x, 24.0, text_width, 20.0));
        bar.setIndeterminate(false);
        bar.setMinValue(0.0);
        bar.setMaxValue(total as f64);

        if let Some(content) = window.contentView() {
            if let Some(icon) = NSApplication::sharedApplication(mtm).applicationIconImage() {
                let image = NSImageView::imageViewWithImage(&icon, mtm);
                image.setFrame(frame(MARGIN, (HEIGHT - ICON) / 2.0 - 4.0, ICON, ICON));
                content.addSubview(&image);
            }
            content.addSubview(&heading);
            content.addSubview(&note);
            content.addSubview(&bar);
        }
        window.center();
        window.makeKeyAndOrderFront(None);
        Self { window, bar }
    }

    pub fn set_done(&self, done: u64) {
        self.bar.setDoubleValue(done as f64);
    }
}

/// Shows a card and returns which button was pressed, counted from 0.
pub fn ask(message: &Message, mtm: MainThreadMarker) -> usize {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(&message.title));
    alert.setInformativeText(&NSString::from_str(&message.body));
    for button in &message.buttons {
        alert.addButtonWithTitle(&NSString::from_str(button));
    }
    usize::try_from(alert.runModal() - NSAlertFirstButtonReturn).unwrap_or(0)
}

/// Shows a card whose second button opens the raw reason.
pub fn tell(message: &Message, reason: &str, mtm: MainThreadMarker) {
    while ask(message, mtm) == 1 {
        ask(&messages::details(reason), mtm);
    }
}

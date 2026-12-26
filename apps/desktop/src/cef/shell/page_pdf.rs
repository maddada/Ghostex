//! Printing the page a browser is showing to a PDF file, for a Live page's Export as PDF
//! (`app/visual_page_pdf.rs`).

use super::*;
use cef::{
    ImplPdfPrintCallback, PdfPrintCallback, PdfPrintMarginType, PdfPrintSettings,
    WrapPdfPrintCallback, wrap_pdf_print_callback,
};
use futures::channel::oneshot;

/// A4, in inches.
const PAPER: (f64, f64) = (8.27, 11.69);

wrap_pdf_print_callback! {
    struct PagePdfPrinted {
        answer: Arc<Mutex<Option<oneshot::Sender<bool>>>>,
    }

    impl PdfPrintCallback {
        fn on_pdf_print_finished(&self, _path: Option<&CefString>, ok: c_int) {
            let answer = (self.answer.lock())
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .take();
            if let Some(answer) = answer {
                let _ = answer.send(ok != 0);
            }
        }
    }
}

impl CefBrowser {
    /// Prints the page as it is now to `path`, with its colours. Answers whether the file was
    /// written; the answer is cancelled when the browser closes first.
    ///
    /// The paper has no margin of its own: the page's print rules give it one, painted in the page's
    /// colour (server/src/visual_pages/kit/print.css).
    pub fn print_page_to_pdf(&self, path: &std::path::Path) -> Option<oneshot::Receiver<bool>> {
        let browser = self.browser.borrow().clone();
        let host = browser.host()?;
        let (sender, printed) = oneshot::channel();
        let mut callback = PagePdfPrinted::new(Arc::new(Mutex::new(Some(sender))));
        let settings = PdfPrintSettings {
            print_background: 1,
            paper_width: PAPER.0,
            paper_height: PAPER.1,
            prefer_css_page_size: 1,
            margin_type: PdfPrintMarginType::NONE,
            generate_tagged_pdf: 1,
            generate_document_outline: 1,
            ..Default::default()
        };
        host.print_to_pdf(
            Some(&CefString::from(path.to_string_lossy().as_ref())),
            Some(&settings),
            Some(&mut callback),
        );
        Some(printed)
    }
}

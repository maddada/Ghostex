//! Newline-delimited JSON on stdout, flushed per line so gxserver sees progress as it happens.

use std::io::{self, Write as _};

use ghostex_gx_protocol::storage_component::{HelperLine, HelperResult, ScanProgress};
use serde::Serialize;

pub struct Output {
    stdout: io::Stdout,
}

impl Output {
    pub fn new() -> Self {
        Self {
            stdout: io::stdout(),
        }
    }

    pub fn raw<T: Serialize>(&mut self, value: &T) {
        let mut lock = self.stdout.lock();
        // A closed stdout means gxserver stopped listening; there is no one left to tell.
        if serde_json::to_writer(&mut lock, value).is_ok() {
            let _ = writeln!(lock);
            let _ = lock.flush();
        }
    }

    pub fn progress(&mut self, progress: ScanProgress) {
        self.raw(&HelperLine::Progress(progress));
    }

    pub fn result(&mut self, result: HelperResult) {
        self.raw(&HelperLine::Result(result));
    }

    pub fn error(&mut self, message: String) {
        self.raw(&HelperLine::Error { message });
    }
}

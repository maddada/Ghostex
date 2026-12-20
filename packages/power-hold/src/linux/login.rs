//! systemd's sleep lock (`systemd-inhibit --list`), which refuses any request to sleep. It is a
//! file descriptor, so the kernel ends it with the process.

use zbus::blocking::connection::Builder;
use zbus::zvariant::OwnedFd;

use super::BUS_TIMEOUT;
use crate::{APP_NAME, AWAKE_REASON};

pub(super) struct SleepLock {
    _lock: OwnedFd,
}

impl SleepLock {
    pub(super) fn take() -> Result<Self, String> {
        let take = || -> zbus::Result<OwnedFd> {
            Builder::system()?
                .method_timeout(BUS_TIMEOUT)
                .build()?
                .call_method(
                    Some("org.freedesktop.login1"),
                    "/org/freedesktop/login1",
                    Some("org.freedesktop.login1.Manager"),
                    "Inhibit",
                    &("sleep", APP_NAME, AWAKE_REASON, "block"),
                )?
                .body()
                .deserialize()
        };
        take()
            .map(|lock| Self { _lock: lock })
            .map_err(|error| format!("systemd refused the sleep lock: {error}"))
    }
}

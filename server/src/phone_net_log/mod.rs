//! Connection timings a paired phone hands in, and this computer's own timings of the same
//! connections, for `ghostex phone-log`.

mod http;
pub(crate) mod report;
mod store;
mod timings;

pub(crate) use http::{handle_phone_net_log_http, BODY_LIMIT_BYTES, ENDPOINT};
pub(crate) use store::{read_all, read_folder};
pub(crate) use timings::{endpoint_confirmed, endpoint_printed, PhoneLinkTimings};

/// Listed by `ghostex server endpoint`: this computer keeps its phones' connection timings, and
/// times a socket opened with `netLink=<id>` under that id. A phone sends neither to a computer
/// without it.
pub(crate) const CAPABILITY: &str = "phoneNetLog";

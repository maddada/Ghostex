//! Why a component download failed, so the setting it belongs to can say so (the Language row,
//! the Extensions page). The reason's words and the wire codes are
//! `ghostex_gx_protocol::download_failure`.

use std::fmt;

pub(crate) use ghostex_gx_protocol::download_failure::DownloadFailureReason;
use ghostex_gx_protocol::download_failure::DOWNLOAD_FAILURE_DETAILS_MARK;

/// A failed download: the kind, and the raw error (what the log and Details show).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DownloadError {
    pub(crate) reason: DownloadFailureReason,
    pub(crate) message: String,
}

impl DownloadError {
    pub(crate) fn new(reason: DownloadFailureReason, message: impl Into<String>) -> Self {
        Self {
            reason,
            message: message.into(),
        }
    }

    pub(crate) fn other(message: impl Into<String>) -> Self {
        Self::new(DownloadFailureReason::Other, message)
    }

    /// `Couldn't download <what>.` plus the reason's sentence, then the raw error after
    /// [`DOWNLOAD_FAILURE_DETAILS_MARK`], for an answer that carries only one message.
    pub(crate) fn plain_with_details(&self, what: &str) -> String {
        format!(
            "Couldn't download {what}. {}{DOWNLOAD_FAILURE_DETAILS_MARK}{}",
            self.reason.sentence(),
            self.message
        )
    }
}

impl fmt::Display for DownloadError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl From<DownloadError> for String {
    fn from(error: DownloadError) -> Self {
        error.message
    }
}

/// The reason a request failed before or while it was answered.
pub(crate) fn reason_for_request(error: &ureq::Error) -> DownloadFailureReason {
    use std::io::ErrorKind;
    match error {
        ureq::Error::StatusCode(401 | 403 | 407 | 451) => DownloadFailureReason::Blocked,
        ureq::Error::StatusCode(_) => DownloadFailureReason::Server,
        ureq::Error::Tls(_) | ureq::Error::Rustls(_) => DownloadFailureReason::Blocked,
        error if crate::http_agent::never_connected(error) => DownloadFailureReason::Offline,
        ureq::Error::Io(io)
            if matches!(io.kind(), ErrorKind::NetworkDown | ErrorKind::UnexpectedEof) =>
        {
            DownloadFailureReason::Offline
        }
        ureq::Error::Io(io)
            if matches!(
                io.kind(),
                ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted
            ) =>
        {
            DownloadFailureReason::Blocked
        }
        ureq::Error::Timeout(_) | ureq::Error::BodyStalled | ureq::Error::Io(_) => {
            DownloadFailureReason::Server
        }
        _ => DownloadFailureReason::Other,
    }
}

/// The reason a download failed while streaming the response body after the server answered:
/// a connection drop, reset or stall mid-file is `Server` ("the server answered with an error, or
/// the download stopped part way"), never `Offline` or `Blocked`.
pub(crate) fn reason_for_body_read(_error: &std::io::Error) -> DownloadFailureReason {
    DownloadFailureReason::Server
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Error as IoError, ErrorKind, Read as _, Write as _};
    use std::net::TcpListener;
    use std::time::Duration;

    #[test]
    fn reason_for_request_covers_offline_blocked_and_server_cases() {
        assert_eq!(
            reason_for_request(&ureq::Error::StatusCode(404)),
            DownloadFailureReason::Server
        );
        assert_eq!(
            reason_for_request(&ureq::Error::StatusCode(500)),
            DownloadFailureReason::Server
        );
        assert_eq!(
            reason_for_request(&ureq::Error::StatusCode(403)),
            DownloadFailureReason::Blocked
        );
        assert_eq!(
            reason_for_request(&ureq::Error::HostNotFound),
            DownloadFailureReason::Offline
        );
        assert_eq!(
            reason_for_request(&ureq::Error::ConnectProxyFailed("dead".into())),
            DownloadFailureReason::Offline
        );
        assert_eq!(
            reason_for_request(&ureq::Error::Io(IoError::from(ErrorKind::NetworkDown))),
            DownloadFailureReason::Offline
        );
        assert_eq!(
            reason_for_request(&ureq::Error::Io(IoError::other(
                "failed to lookup address information: Temporary failure in name resolution",
            ))),
            DownloadFailureReason::Offline
        );
        assert_eq!(
            reason_for_request(&ureq::Error::Io(IoError::from(ErrorKind::UnexpectedEof))),
            DownloadFailureReason::Offline
        );
        assert_eq!(
            reason_for_request(&ureq::Error::BodyStalled),
            DownloadFailureReason::Server
        );
    }

    #[test]
    fn reason_for_request_and_body_read_against_local_server() {
        let closed = TcpListener::bind("127.0.0.1:0").expect("bind closed probe");
        let closed_port = closed.local_addr().expect("closed addr").port();
        drop(closed);

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind local test server");
        let port = listener.local_addr().expect("server addr").port();

        let server = std::thread::spawn(move || {
            for _ in 0..7 {
                let Ok((mut stream, _)) = listener.accept() else {
                    break;
                };
                let mut req = [0_u8; 2048];
                let Ok(read) = stream.read(&mut req) else {
                    continue;
                };
                let head = String::from_utf8_lossy(&req[..read]);
                let path = head
                    .lines()
                    .next()
                    .and_then(|line| line.split_whitespace().nth(1))
                    .unwrap_or("/");
                match path {
                    "/404" => {
                        let _ = stream.write_all(
                            b"HTTP/1.1 404 Not Found\r\nContent-Length: 9\r\n\r\nnot found",
                        );
                    }
                    "/403" => {
                        let _ = stream.write_all(
                            b"HTTP/1.1 403 Forbidden\r\nContent-Length: 9\r\n\r\nforbidden",
                        );
                    }
                    "/500" => {
                        let _ = stream.write_all(
                            b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 4\r\n\r\nboom",
                        );
                    }
                    "/fin-before" => {}
                    "/fin-mid" => {
                        let _ = stream
                            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 10000\r\n\r\npartial");
                    }
                    "/rst-mid" => {
                        let _ = stream
                            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 10000\r\n\r\npartial");
                        let _ = stream.flush();
                        std::thread::sleep(Duration::from_millis(30));
                        #[cfg(unix)]
                        {
                            use std::os::unix::io::AsRawFd as _;
                            let linger = libc::linger {
                                l_onoff: 1,
                                l_linger: 0,
                            };
                            unsafe {
                                libc::setsockopt(
                                    stream.as_raw_fd(),
                                    libc::SOL_SOCKET,
                                    libc::SO_LINGER,
                                    (&linger as *const libc::linger).cast(),
                                    std::mem::size_of::<libc::linger>() as libc::socklen_t,
                                );
                            }
                        }
                    }
                    "/stall-mid" => {
                        let _ = stream
                            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 10000\r\n\r\npartial");
                        let _ = stream.flush();
                        std::thread::sleep(Duration::from_secs(2));
                    }
                    _ => {}
                }
            }
        });

        let client = crate::http_agent::agent();
        let refused = client
            .get(&format!("http://127.0.0.1:{closed_port}/part"))
            .call()
            .expect_err("refused should fail");
        assert_eq!(reason_for_request(&refused), DownloadFailureReason::Offline);

        for (path, expected) in [
            ("/404", DownloadFailureReason::Server),
            ("/403", DownloadFailureReason::Blocked),
            ("/500", DownloadFailureReason::Server),
            ("/fin-before", DownloadFailureReason::Offline),
        ] {
            let err = client
                .get(&format!("http://127.0.0.1:{port}{path}"))
                .call()
                .expect_err("expected request error");
            assert_eq!(reason_for_request(&err), expected, "path {path}: {err}");
        }

        for path in ["/fin-mid", "/rst-mid", "/stall-mid"] {
            let response = client
                .get(&format!("http://127.0.0.1:{port}{path}"))
                .config()
                .timeout_recv_body(Some(Duration::from_millis(300)))
                .build()
                .call()
                .expect("headers should arrive");
            let mut body = Vec::new();
            let err = response
                .into_body()
                .into_reader()
                .read_to_end(&mut body)
                .expect_err("mid-file cut should fail body read");
            assert_eq!(
                reason_for_body_read(&err),
                DownloadFailureReason::Server,
                "path {path}: {err}"
            );
        }

        let _ = server.join();
    }
}

//! Why a provider made nothing, and whether it may have to be paid for all the same.

use ureq::Timeout;

/// A provider that was asked and gave nothing back that could be kept.
///
/// Any plain error becomes one that may be paid for (`?` on a `String`): a job that took too long, an
/// answer that broke off or a file that couldn't be fetched may well be charged. Only where nothing
/// can have been made is it [`Failure::unpaid`], so a place nobody thought of counts too much, not
/// too little.
#[derive(Debug)]
pub struct Failure {
    pub why: String,
    pub maybe_paid: bool,
}

impl Failure {
    pub fn unpaid(why: impl Into<String>) -> Self {
        Self {
            why: why.into(),
            maybe_paid: false,
        }
    }

    /// The provider answered with an error status. Its own trouble (500, 502, 504) says nothing about
    /// the job; a no to the request and "too busy" do.
    pub fn refused(status: u16, why: String) -> Self {
        Self {
            why,
            maybe_paid: !matches!(status, 400..=407 | 409..=499 | 503),
        }
    }

    /// The request that starts the job failed. It never arrived only when there was no connection.
    pub fn unanswered(error: &ureq::Error, why: String) -> Self {
        let never_sent = match error {
            ureq::Error::HostNotFound
            | ureq::Error::ConnectionFailed
            | ureq::Error::BadUri(_)
            | ureq::Error::Timeout(Timeout::Resolve | Timeout::Connect) => true,
            ureq::Error::Io(error) => error.kind() == std::io::ErrorKind::ConnectionRefused,
            _ => false,
        };
        Self {
            why,
            maybe_paid: !never_sent,
        }
    }
}

impl From<String> for Failure {
    fn from(why: String) -> Self {
        Self {
            why,
            maybe_paid: true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The rule: not certain that nothing was made means it counts as paid.
    #[test]
    fn only_a_job_that_certainly_never_ran_is_unpaid() {
        let refused = |status| Failure::refused(status, String::new()).maybe_paid;
        for status in [400, 401, 402, 403, 404, 422, 429, 503] {
            assert!(!refused(status), "{status}");
        }
        for status in [302, 408, 500, 502, 504, 524] {
            assert!(refused(status), "{status}");
        }
        let unanswered = |error| Failure::unanswered(&error, String::new()).maybe_paid;
        let io = |kind| ureq::Error::Io(std::io::Error::from(kind));
        assert!(!unanswered(ureq::Error::HostNotFound));
        assert!(!unanswered(ureq::Error::Timeout(Timeout::Connect)));
        assert!(!unanswered(io(std::io::ErrorKind::ConnectionRefused)));
        assert!(unanswered(ureq::Error::Timeout(Timeout::Global)));
        assert!(unanswered(io(std::io::ErrorKind::ConnectionReset)));
        assert!(Failure::from("The answer broke off.".to_string()).maybe_paid);
    }
}

//! `#[crate::one_copy]` on a large `async fn`: gxserver carries its code once.
//!
//! CDXC:Release 2026-12-26 WHY:
//! The compiler writes the whole body of an `async fn` out again in every part of the crate that
//! awaits it, and in each caller that holds its future, `#[inline(never)]` or not. In 14.2.0 that
//! was 741 functions and 5 MB, `answer_session_chat_prompt` alone 300 KB. The attribute turns the
//! function into a plain one that returns its future boxed, which has one copy; `route_http` does
//! the same by hand (`server/route_http/dispatch.rs`). It costs one allocation a call, so it is for
//! work a request or a job does once, never for something a loop awaits. To find the next ones,
//! list the `{closure#0}` symbols a release build without `strip` has more than once.

pub(crate) use async_recursion::async_recursion as one_copy;

//! Dedicated request contexts for browsing through a remote computer.
use anyhow::{Context as _, Result};
use cef::rc::Rc as _;
use cef::{
    CefString, ImplCookieManager as _, ImplDictionaryValue as _, ImplPreferenceManager as _,
    ImplRequestContext as _, ImplRequestContextHandler, ImplValue as _, RequestContext,
    RequestContextHandler, WrapRequestContextHandler, wrap_request_context_handler,
};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    path::{Path, PathBuf},
    rc::Rc,
};

/// The start of a remote computer's Browser profile id (`remote-<computer>-<browser profile>`,
/// `remote_browser_profile`).
const REMOTE_PROFILE_PREFIX: &str = "remote-";
const CLEAR_PENDING_SUFFIX: &str = ".clear-pending";

struct RemoteContext {
    context: RequestContext,
    status: Rc<Cell<u8>>,
    /// The tunnel port the context's proxy points at now.
    port: Rc<Cell<u16>>,
}
thread_local! {
    static REMOTE_CONTEXTS: RefCell<HashMap<String, RemoteContext>> = RefCell::new(HashMap::new());
}

wrap_request_context_handler! {
    struct RemoteContextHandler { port: Rc<Cell<u16>>, status: Rc<Cell<u8>>, }
    impl RequestContextHandler {
        fn on_request_context_initialized(&self, context: Option<&mut RequestContext>) {
            self.status.set(if context.is_some_and(|context| configure_proxy(context, self.port.get()).is_ok()) { 1 } else { 2 });
        }
    }
}

/// CDXC:Browser 2026-09-05 WHY:
/// Set the proxy only after CEF initializes the request context, and admit no page loads until it succeeds.
/// Chromium's implicit localhost bypass is disabled only in this dedicated context; app UI traffic retains its local context.
///
/// CDXC:Browser 2026-09-18 WHY:
/// The error out-param must point at a writable `cef_string_t`. `CefString::default()` marshals
/// through cef-rs as a NULL `cef_string_t*`, and CEF 148's SetPreference then returns false before
/// touching the proxy at all (proven by an in-process A/B harness; the stored preference stayed at
/// its default with a NULL slot and held the socks5 config with a backed slot). A default-constructed
/// error also made CEF discard every real failure message.
fn configure_proxy(context: &RequestContext, port: u16) -> Result<()> {
    let mut proxy = cef::dictionary_value_create().context("create remote proxy settings")?;
    proxy.set_string(
        Some(&CefString::from("mode")),
        Some(&CefString::from("fixed_servers")),
    );
    proxy.set_string(
        Some(&CefString::from("server")),
        Some(&CefString::from(
            format!("socks5://127.0.0.1:{port}").as_str(),
        )),
    );
    proxy.set_string(
        Some(&CefString::from("bypass_list")),
        Some(&CefString::from("<-loopback>")),
    );
    let mut value = cef::value_create().context("create remote proxy value")?;
    value.set_dictionary(Some(&mut proxy));
    let mut error_buf: cef::sys::_cef_string_utf16_t = unsafe { std::mem::zeroed() };
    let mut error = CefString::from(&mut error_buf as *mut cef::sys::_cef_string_utf16_t);
    let set = context.set_preference(
        Some(&CefString::from("proxy")),
        Some(&mut value),
        Some(&mut error),
    ) != 0;
    let failure = error.to_string();
    unsafe { cef::sys::cef_string_utf16_clear(&mut error_buf) };
    anyhow::ensure!(
        set,
        "Could not configure the remote browser proxy: {failure}"
    );
    Ok(())
}

/// The Browser profile id of `browser_profile` (a `BrowserProfileId`'s number) on the remote
/// computer whose machine-id hash starts with `machine_identity` (16 hex digits).
pub(crate) fn remote_browser_profile(machine_identity: &str, browser_profile: u64) -> String {
    format!("{REMOTE_PROFILE_PREFIX}{machine_identity}-{browser_profile}")
}

/// CDXC:Browser 2026-12-16 DECISION:
/// User (Q1736, picked "A. Save sign-ins per computer" over sharing this computer's main
/// sign-ins): a remote computer's Browser keeps its sign-ins on this computer, one saved cookie
/// jar per computer and Browser profile (`<root cache>/remote-<computer>-<profile>`, a direct child
/// like the workspace profiles, see CDXC:Browser 2026-10-10 in workspace_browser.rs). Before this
/// the jar lived only in memory and its id held the tunnel's port, which is new on every
/// reconnect, so GitHub signed out after every app restart and every dropped link (the link to one
/// Windows computer dropped 494 times in a morning). The id no longer names the port: a new tunnel
/// points the saved jar's proxy at its port (`configure_proxy`).
fn remote_profile_cache_dir(profile: &str) -> Result<Option<PathBuf>> {
    let Some(segment) = super::cef_profile_cache_segment(profile)
        .filter(|segment| segment.starts_with(REMOTE_PROFILE_PREFIX))
    else {
        return Ok(None);
    };
    Ok(Some(super::cef_root_cache_path()?.join(segment)))
}

/// CDXC:CefRuntime 2026-09-23 WHY:
/// A restored remote tab prepares its proxy before browser creation reaches the deferred-init gate. Creating its request-context handler then aborts CEF with API version -1; context preparation must request the runtime and wait for initialization too.
pub(crate) fn prepare_remote_browser_context(profile: &str, port: u16) -> Result<bool> {
    if !super::context_initialized() {
        if super::init_permanently_failed() {
            anyhow::bail!("CEF runtime failed to initialize");
        }
        super::request_runtime();
        return Ok(false);
    }
    let existing = REMOTE_CONTEXTS.with(|contexts| {
        contexts.borrow().get(profile).map(|entry| {
            (
                entry.context.clone(),
                entry.status.clone(),
                entry.port.clone(),
            )
        })
    });
    if let Some((context, status, current_port)) = existing {
        anyhow::ensure!(
            status.get() != 2,
            "Could not configure the remote browser proxy"
        );
        if status.get() != 1 {
            // Still initializing: the handler reads the newest port when it fires.
            current_port.set(port);
            return Ok(false);
        }
        if current_port.get() != port {
            configure_proxy(&context, port)?;
            current_port.set(port);
        }
        return Ok(true);
    }
    let status = Rc::new(Cell::new(0));
    let current_port = Rc::new(Cell::new(port));
    let mut handler = RemoteContextHandler::new(current_port.clone(), status.clone());
    let settings = match remote_profile_cache_dir(profile)? {
        Some(dir) => {
            finish_pending_clear(&dir)?;
            std::fs::create_dir_all(&dir).context("Could not create the remote browser profile")?;
            cef::RequestContextSettings {
                cache_path: CefString::from(dir.to_string_lossy().as_ref()),
                persist_session_cookies: 1,
                ..Default::default()
            }
        }
        // An extension view's page on a remote computer keeps its memory-only context.
        None => cef::RequestContextSettings::default(),
    };
    let context = cef::request_context_create_context(Some(&settings), Some(&mut handler))
        .context("Could not create the remote browser context")?;
    let ready = status.get() == 1;
    REMOTE_CONTEXTS.with(|contexts| {
        contexts.borrow_mut().insert(
            profile.to_string(),
            RemoteContext {
                context,
                status,
                port: current_port,
            },
        )
    });
    Ok(ready)
}

fn clear_pending_marker(dir: &Path) -> PathBuf {
    dir.with_extension("clear-pending")
}

/// A delete asked for while the jar was open finishes before Chromium opens the folder again.
fn finish_pending_clear(dir: &Path) -> Result<()> {
    let marker = clear_pending_marker(dir);
    if !marker.exists() {
        return Ok(());
    }
    match std::fs::remove_dir_all(dir) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error).context("Could not clear the remote browser profile"),
    }
    let _ = std::fs::remove_file(&marker);
    Ok(())
}

/// Deletes the saved sign-ins of Browser profile `browser_profile` on every remote computer, as
/// that profile is deleted (`clear_memory_browser_profile` does this computer's). An open jar is
/// emptied now and its folder goes at the next start, before Chromium opens it.
pub(crate) fn clear_remote_browser_profile_jars(browser_profile: u64) {
    let suffix = format!("-{browser_profile}");
    let is_profile_jar = |name: &str| {
        name.strip_prefix(REMOTE_PROFILE_PREFIX)
            .and_then(|rest| rest.strip_suffix(suffix.as_str()))
            .is_some_and(|identity| {
                identity.len() == 16 && identity.bytes().all(|byte| byte.is_ascii_hexdigit())
            })
    };
    let open: Vec<(String, RequestContext)> = REMOTE_CONTEXTS.with(|contexts| {
        let mut contexts = contexts.borrow_mut();
        let names: Vec<String> = contexts
            .keys()
            .filter(|name| is_profile_jar(name))
            .cloned()
            .collect();
        names
            .into_iter()
            .filter_map(|name| {
                let entry = contexts.remove(&name)?;
                (entry.status.get() == 1).then_some((name, entry.context))
            })
            .collect()
    });
    for (_, context) in &open {
        if let Some(cookies) = context.cookie_manager(None) {
            cookies.delete_cookies(None, None, None);
            cookies.flush_store(None);
        }
        context.clear_http_auth_credentials(None);
        context.clear_http_cache(None);
        context.close_all_connections(None);
    }
    let Ok(root) = super::cef_root_cache_path() else {
        return;
    };
    let Ok(entries) = std::fs::read_dir(&root) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !is_profile_jar(&name)
            || !std::fs::symlink_metadata(entry.path()).is_ok_and(|meta| meta.is_dir())
        {
            continue;
        }
        if open.iter().any(|(open_name, _)| *open_name == name) {
            let _ = std::fs::write(clear_pending_marker(&entry.path()), b"");
        } else {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// Finishes the deletes `clear_remote_browser_profile_jars` left for the next start. Must run
/// before `cef::initialize` opens any profile under `root_cache_path`.
pub(super) fn drain_pending_remote_profile_clears(root_cache_path: &Path) {
    let Ok(entries) = std::fs::read_dir(root_cache_path) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(profile) = name.strip_suffix(CLEAR_PENDING_SUFFIX) else {
            continue;
        };
        if !profile.starts_with(REMOTE_PROFILE_PREFIX)
            || super::cef_profile_cache_segment(profile).is_none()
        {
            continue;
        }
        let _ = finish_pending_clear(&root_cache_path.join(profile));
    }
}

pub(super) fn flush_remote_browser_cookies() {
    REMOTE_CONTEXTS.with(|contexts| {
        for entry in contexts.borrow().values() {
            if entry.status.get() == 1 {
                super::flush_persistent_cookies(&entry.context);
            }
        }
    });
}

pub(crate) fn remote_browser_request_context(profile: &str) -> Result<RequestContext> {
    REMOTE_CONTEXTS.with(|contexts| {
        let contexts = contexts.borrow();
        let entry = contexts
            .get(profile)
            .context("Remote browser network is not prepared")?;
        anyhow::ensure!(
            entry.status.get() == 1,
            "Remote browser network is not ready"
        );
        Ok(entry.context.clone())
    })
}

pub(super) fn clear_remote_browser_contexts() {
    REMOTE_CONTEXTS.with(|contexts| contexts.borrow_mut().clear());
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProjectWorkareaBridgeFunctionId {
    ProjectBeadsRequest,
    ProjectBoardRequest,
    ProjectBoardImageRequest,
    ManageFilesRequest,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ProjectWorkareaBridgeFunctionSpec {
    #[allow(dead_code)]
    pub(crate) id: ProjectWorkareaBridgeFunctionId,
    pub(crate) js_function_name: &'static str,
    pub(crate) process_message_name: &'static str,
}

pub(crate) const SIDEBAR_PROJECT_CONTEXT_JS_NAMESPACE: &str = "ghostexGpui";
pub(crate) const PROJECT_WORKAREA_BRIDGE_INSTALL_MESSAGE_NAME: &str =
    "ghostex.gpui.projectWorkarea.installBridge";
const PROJECT_WORKAREA_PROJECT_BEADS_REQUEST_PROCESS_MESSAGE_NAME: &str =
    "ghostex.gpui.projectWorkarea.projectBeadsRequest";
const PROJECT_WORKAREA_PROJECT_BOARD_REQUEST_PROCESS_MESSAGE_NAME: &str =
    "ghostex.gpui.projectWorkarea.projectBoardRequest";
const PROJECT_WORKAREA_PROJECT_BOARD_IMAGE_REQUEST_PROCESS_MESSAGE_NAME: &str =
    "ghostex.gpui.projectWorkarea.projectBoardImageRequest";
const PROJECT_WORKAREA_MANAGE_FILES_REQUEST_PROCESS_MESSAGE_NAME: &str =
    "ghostex.gpui.projectWorkarea.manageFilesRequest";
const PROJECT_WORKAREA_PROJECT_BEADS_REQUEST_JS_FUNCTION: &str = "postProjectBeadsRequest";
const PROJECT_WORKAREA_PROJECT_BOARD_REQUEST_JS_FUNCTION: &str = "postProjectBoardRequest";
const PROJECT_WORKAREA_PROJECT_BOARD_IMAGE_REQUEST_JS_FUNCTION: &str =
    "postProjectBoardImageRequest";
const PROJECT_WORKAREA_MANAGE_FILES_REQUEST_JS_FUNCTION: &str = "postManageFilesRequest";
pub(crate) const PROJECT_WORKAREA_BRIDGE_PAYLOAD_MAX_CHARS: usize = 3 * 1024 * 1024;
/*
CDXC:Docs 2026-08-07:
The Manage Docs synthetic resource origin and its JS field live in this shared
manifest so the browser process (cef/shell.rs) and the helper renderer install
the same `manageDocsResourceBaseUrl`. When the helper drifted and dropped the
install-message argument, the field stayed unset and every relative image,
stylesheet, and script in the Docs HTML viewer resolved against the bundled
manage.html file URL instead of the docs folder.
*/
pub(crate) const PROJECT_WORKAREA_MANAGE_DOCS_RESOURCE_BASE_URL: &str =
    "https://ghostex-docs.invalid/";
pub(crate) const PROJECT_WORKAREA_MANAGE_DOCS_RESOURCE_BASE_URL_JS_FIELD: &str =
    "manageDocsResourceBaseUrl";
pub(crate) const EXTENSION_BRIDGE_INSTALL_MESSAGE_NAME: &str =
    "ghostex.gpui.extension.installBridge";
pub(crate) const EXTENSION_BRIDGE_PROCESS_MESSAGE_NAME: &str = "ghostex.gpui.extension.message";
pub(crate) const EXTENSION_BRIDGE_PAYLOAD_MAX_CHARS: usize = 4 * 1024 * 1024;
pub(crate) const WEBKIT_EXTENSION_HOST_MESSAGE_HANDLER_JS_OBJECT: &str = "ghostexExtensionHost";
pub(crate) const WEBKIT_JS_OBJECT: &str = "webkit";
pub(crate) const WEBKIT_MESSAGE_HANDLERS_JS_OBJECT: &str = "messageHandlers";
pub(crate) const WEBKIT_POST_MESSAGE_JS_FUNCTION: &str = "postMessage";

/*
CDXC:Extensions 2026-08-28:
An extension surface spec pins the one origin+path prefix a given extension's
CEF surface is allowed to be, and whether that surface gets the extension
bridge. `new` builds the first-party case: gxserver's static `/ext/{id}/`
bundle or the extension's own loopback command server, both of which are
extension-shipped code and do get the bridge. `new_remote` builds a
`server.url` extension's surface: a third-party HTTPS origin nobody in this
process serves or verifies, so `bridge_enabled` is false and the browser never
sends the install message, never installs `ghostexExtensionHost` or
`window.ghostex`, drops inbound bridge messages, and refuses to dispatch
outbound context to the page. The origin still pins the surface so a remote
page cannot navigate itself into a bridged origin and inherit the bridge.
*/
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExtensionBridgeSurfaceSpec {
    pub id: String,
    pub origin: String,
    pub path_prefix: String,
    pub bridge_enabled: bool,
    /// When `Some`, pins navigation to `matches_url` and limits all network subrequests to
    /// `matches_url`, `<origin>/api/ext/v1/`, `data:`, `blob:`, and these approved `https://`
    /// origins (Q1862 locked box for sidebar extensions).
    pub sandbox_allowed_hosts: Option<Vec<String>>,
}

impl ExtensionBridgeSurfaceSpec {
    pub fn new(id: String, origin: String, path_prefix: String) -> Result<Self, String> {
        let id = validated_extension_bridge_id(id)?;
        let origin = origin.trim_end_matches('/').to_string();
        if !is_loopback_http_origin(&origin) {
            return Err("extension bridge origin must be loopback HTTP".to_string());
        }
        if !path_prefix.starts_with('/')
            || path_prefix.contains('?')
            || path_prefix.contains('#')
            || path_prefix.split('/').any(|segment| segment == "..")
        {
            return Err("extension bridge path prefix is invalid".to_string());
        }
        Ok(Self {
            id,
            origin,
            path_prefix,
            bridge_enabled: true,
            sandbox_allowed_hosts: None,
        })
    }

    pub fn with_sandbox_allowed_hosts(mut self, hosts: Vec<String>) -> Self {
        let clean = hosts
            .into_iter()
            .filter_map(|host| strict_https_origin(&host))
            .collect();
        self.sandbox_allowed_hosts = Some(clean);
        self
    }

    pub fn new_remote(id: String, origin: String) -> Result<Self, String> {
        let id = validated_extension_bridge_id(id)?;
        let origin = origin.trim_end_matches('/').to_string();
        if !is_remote_https_origin(&origin) {
            return Err("extension remote surface origin must be HTTPS".to_string());
        }
        Ok(Self {
            id,
            origin,
            // The user navigates inside the remote site, so every path under
            // the pinned origin belongs to this surface.
            path_prefix: "/".to_string(),
            bridge_enabled: false,
            sandbox_allowed_hosts: None,
        })
    }

    /// Whether a subresource/fetch/WebSocket request to `url` is permitted under this surface's
    /// locked box (`sandbox_allowed_hosts`). Non-sandboxed surfaces return `true`.
    pub fn allows_subrequest_url(&self, url: &str) -> bool {
        let Some(allowed_hosts) = self.sandbox_allowed_hosts.as_ref() else {
            return true;
        };
        if self.matches_url(url) {
            return true;
        }
        let lower = url.to_ascii_lowercase();
        if lower.starts_with("data:") {
            return true;
        }
        // Only blob URLs minted by this surface's own origin (`blob:<origin>/<uuid>`).
        if let Some(blob_inner) = strip_ascii_prefix_ignore_case(url, "blob:") {
            if let (Ok(expected), Ok(inner)) =
                (url::Url::parse(&self.origin), url::Url::parse(blob_inner))
                && same_parsed_origin(&expected, &inner)
            {
                return true;
            }
            return false;
        }
        if has_forbidden_path_encoding(url) {
            return false;
        }
        let Ok(parsed) = url::Url::parse(url) else {
            return false;
        };
        if !parsed.username().is_empty() || parsed.password().is_some() {
            return false;
        }
        // Only the scoped `/api/ext/v1/` API on gxserver's own origin; never `/api/settings`,
        // `/api/approveApprovalRequest`, `/api/securityStatus`, or another extension's `/ext/`.
        if let Ok(expected) = url::Url::parse(&self.origin)
            && same_parsed_origin(&expected, &parsed)
            && parsed.path().starts_with("/api/ext/v1/")
        {
            return true;
        }
        let Some(origin) = normalized_https_or_wss_origin(&parsed) else {
            return false;
        };
        allowed_hosts
            .iter()
            .any(|allowed| allowed.eq_ignore_ascii_case(&origin))
    }

    pub fn matches_url(&self, url: &str) -> bool {
        if has_forbidden_path_encoding(url) {
            return false;
        }
        let (Ok(expected), Ok(parsed)) = (url::Url::parse(&self.origin), url::Url::parse(url))
        else {
            return false;
        };
        if !parsed.username().is_empty() || parsed.password().is_some() {
            return false;
        }
        if !same_parsed_origin(&expected, &parsed) {
            return false;
        }
        let path = parsed.path();
        path.starts_with(&self.path_prefix)
            && (self.path_prefix.ends_with('/')
                || path.len() == self.path_prefix.len()
                || path.as_bytes().get(self.path_prefix.len()) == Some(&b'/'))
    }
}

fn strip_ascii_prefix_ignore_case<'a>(value: &'a str, prefix: &str) -> Option<&'a str> {
    let head = value.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| &value[prefix.len()..])
}

fn has_forbidden_path_encoding(url: &str) -> bool {
    let base = url.split(['?', '#']).next().unwrap_or(url);
    if base.contains(['\\', '\0']) {
        return true;
    }
    let lower = base.to_ascii_lowercase();
    if lower.contains("%2e")
        || lower.contains("%5c")
        || lower.contains("%2f")
        || lower.contains("%00")
    {
        return true;
    }
    // Check path segments of the raw URL (before `url::Url` normalizes `..` away).
    if let Some((_, after_scheme)) = base.split_once("://")
        && let Some((_, path)) = after_scheme.split_once('/')
        && path.split('/').any(|segment| segment == "..")
    {
        return true;
    }
    false
}

fn same_parsed_origin(expected: &url::Url, candidate: &url::Url) -> bool {
    expected.scheme().eq_ignore_ascii_case(candidate.scheme())
        && expected.host_str().is_some()
        && expected
            .host_str()
            .zip(candidate.host_str())
            .is_some_and(|(a, b)| a.eq_ignore_ascii_case(b))
        && expected.port_or_known_default() == candidate.port_or_known_default()
}

/// Strictly validates a canonical `https://<host>[:<port>]` origin for `sandbox_allowed_hosts`:
/// no wildcards, no userinfo, no path/query/fragment, valid host and port.
fn strict_https_origin(origin: &str) -> Option<String> {
    if origin.contains(['*', '\\', ' ', '\t', '\n', '\r', ';', '"', '\'']) {
        return None;
    }
    let parsed = url::Url::parse(origin).ok()?;
    if parsed.scheme() != "https"
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
        || !matches!(parsed.path(), "" | "/")
    {
        return None;
    }
    let host = parsed.host_str()?;
    if host.is_empty() || host.contains('*') {
        return None;
    }
    let canonical = match parsed.port() {
        Some(port) => format!("https://{host}:{port}"),
        None => format!("https://{host}"),
    };
    (canonical.eq_ignore_ascii_case(origin)).then_some(canonical)
}

fn validated_extension_bridge_id(id: String) -> Result<String, String> {
    if id.is_empty()
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
    {
        return Err("extension bridge id must be kebab-case".to_string());
    }
    Ok(id)
}

pub(crate) fn is_loopback_http_origin(origin: &str) -> bool {
    let Some(port) = origin.strip_prefix("http://127.0.0.1:") else {
        return false;
    };
    port.parse::<u16>().is_ok_and(|port| port != 0)
}

fn is_remote_https_origin(origin: &str) -> bool {
    let Some(authority) = origin.strip_prefix("https://") else {
        return false;
    };
    !authority.is_empty()
        && !authority.contains(['/', '?', '#', '@', '\\', ' ', '\t', '\n', '\r', '"', '\''])
}

fn normalized_https_or_wss_origin(parsed: &url::Url) -> Option<String> {
    if !matches!(parsed.scheme(), "https" | "wss") {
        return None;
    }
    let host = parsed.host_str()?;
    Some(match parsed.port() {
        Some(port) => format!("https://{host}:{port}"),
        None => format!("https://{host}"),
    })
}

pub(crate) const EXTENSION_BRIDGE_RUNTIME_SHIM: &str = r#"
(() => {
  if (window.ghostex && window.ghostex.__bridgeVersion === 1) return;
  const host = window.webkit?.messageHandlers?.ghostexExtensionHost;
  if (!host || typeof host.postMessage !== 'function') return;
  let sequence = 0;
  const pending = new Map();
  const contextListeners = new Set();
  const call = (method, params = {}, onChunk) => new Promise((resolve, reject) => {
    const requestId = `${Date.now().toString(36)}-${(++sequence).toString(36)}`;
    pending.set(requestId, { resolve, reject, onChunk });
    if (host.postMessage(JSON.stringify({ requestId, method, params })) === false) {
      pending.delete(requestId);
      reject(Object.assign(new Error('Ghostex rejected the extension call'), { code: 'operationFailed' }));
    }
  });
  // A page asks for what the user hasn't allowed: one word for it, whether the extension API or
  // the app refuses.
  const act = (method, params) => call(method, params).catch((error) => {
    if (error?.code === 'permissionDenied') error.code = 'forbidden';
    throw error;
  });
  // A full-height sidebar page wears the sidebar's colours and text size (extensions/page_look.rs).
  const applyLook = (look) => {
    const root = document.documentElement;
    if (!look || !root) return;
    root.dataset.theme = look.theme;
    for (const [name, value] of Object.entries(look.values)) root.style.setProperty(`--ghostex-${name}`, value);
  };
  Object.defineProperty(window, '__ghostexExtensionBridgeReceive', {
    configurable: false,
    enumerable: false,
    value(raw) {
      const message = typeof raw === 'string' ? JSON.parse(raw) : raw;
      if (message?.event === 'contextChanged') {
        for (const listener of contextListeners) listener(message.value);
        return;
      }
      if (message?.event === 'lookChanged') {
        applyLook(message.value);
        return;
      }
      if (message?.event === 'sidebarPing') {
        call('sidebar.pong', { id: message.id }).catch(() => {});
        return;
      }
      const request = pending.get(message?.requestId);
      if (!request) return;
      if (message.chunk !== undefined) {
        request.onChunk?.(message.chunk);
        return;
      }
      pending.delete(message.requestId);
      if (message.ok) request.resolve(message.result);
      else request.reject(Object.assign(new Error(message.error?.message || 'Ghostex extension call failed'), message.error));
    },
  });
  const api = {
    __bridgeVersion: 1,
    context: () => call('context'),
    onContextChange(callback) {
      contextListeners.add(callback);
      return () => contextListeners.delete(callback);
    },
    cli: (verb, args = []) => call('cli', { verb, args }),
    exec(command, options = {}) {
      const { stream, ...params } = options;
      return call('exec', { command, ...params }, typeof stream === 'function' ? stream : undefined);
    },
    settings: {
      get: () => call('settings.get'),
      set: (values) => call('settings.set', { values }),
    },
    storage: {
      get: (key) => call('storage.get', { key }),
      set: (key, value) => call('storage.set', { key, value }),
    },
    ui: {
      toast: (message) => call('ui.toast', { message }),
      close: () => call('ui.close'),
      setBadge: (lines) => call('ui.setBadge', { lines }),
    },
    sidebar: {
      get: () => ext('GET', 'panel', { query: place() }),
      set: (document, revision) => ext('PUT', 'panel', { query: place(), body: { document, ...(revision === undefined ? {} : { baseRevision: revision }) } }),
      patch: (patch, revision) => ext('PATCH', 'panel', { query: place(), body: { ...patch, ...(revision === undefined ? {} : { baseRevision: revision }) } }),
      onAction: (callback) => listen('action', callback),
    },
    projects: () => ext('GET', 'projects').then((answer) => answer.projects),
    sessions: (project) => ext('GET', 'sessions', { query: project ? { project } : {} }).then((answer) => answer.sessions),
    spaces: async () => {
      const [answer, ctx] = await Promise.all([ext('GET', 'spaces'), call('context').catch(() => null)]);
      return {
        enabled: answer.enabled,
        activeSpaceId: answer.activeSpaceId ?? ctx?.activeSpaceId ?? null,
        spaces: answer.spaces,
      };
    },
    inbox: () => ext('GET', 'inbox').then(({ count, projects }) => ({ count, projects })),
    usage: () => ext('GET', 'usage').then((answer) => answer.meters),
    openSession: (session) => act('sessions.open', { session }),
    openProject: (project) => act('projects.open', { project }),
    openSpace: (spaceId) => act('spaces.open', { spaceId }),
    openInbox: () => act('ui.openInbox'),
    startSession: (options = {}) => act('agents.start', options),
    pinSession: (session, pinned) => ext('POST', 'sessions/pin', { body: { session, pinned: Boolean(pinned) } }),
    renameSession: (session, title) => ext('POST', 'sessions/rename', { body: { session, title } }),
    parkSession: (session, parked) => ext('POST', 'sessions/park', { body: { session, parked: Boolean(parked) } }),
    ready: () => call('sidebar.ready'),
    on: (name, callback) => listen(name, callback),
  };
  /*
  A sidebar extension's web block (app/extensions/web_blocks.rs): the page is served from
  gxserver's own origin, so it calls the extension API (/api/ext/v1) itself with the token
  `page.session` gives it, which carries its extension's scope and permissions.
  */
  let session = null;
  const pageSession = () => {
    session ??= call('page.session').catch((error) => {
      session = null;
      throw error;
    });
    return session;
  };
  const place = () => {
    const search = new URLSearchParams(location.search);
    const query = { surface: search.get('surface') || 'sidebar' };
    if (search.get('session')) query.session = search.get('session');
    return query;
  };
  // A token gxserver revoked (the extension was turned off or updated) answers 401: ask once for a
  // new one, which gxserver gives only while the extension is on.
  const ext = async (method, route, options = {}, retried = false) => {
    const { query = {}, body } = options;
    const { token, api } = await pageSession();
    const url = new URL(api + route, location.origin);
    for (const [key, value] of Object.entries(query)) url.searchParams.set(key, value);
    const response = await fetch(url, {
      method,
      headers: { Authorization: `Bearer ${token}`, ...(body === undefined ? {} : { 'Content-Type': 'application/json' }) },
      body: body === undefined ? undefined : JSON.stringify(body),
    });
    if (response.status === 401 && !retried) {
      session = null;
      return ext(method, route, options, true);
    }
    const answer = await response.json().catch(() => ({}));
    if (!response.ok || answer.ok === false) {
      throw Object.assign(new Error(answer.message || 'Ghostex refused the extension call'), { code: answer.error || 'operationFailed' });
    }
    return answer;
  };
  // `on(name)`: sessions, projects, panel (it changed, or a checklist was edited) and action (a
  // tap on one of its `extension` actions).
  const EVENT_NAMES = {
    sessionsChanged: 'sessions',
    projectsChanged: 'projects',
    spacesChanged: 'spaces',
    inboxChanged: 'inbox',
    usageChanged: 'usage',
    panelChanged: 'panel',
    checklistEdited: 'panel',
    panelAction: 'action',
  };
  const listeners = new Map();
  let streaming = false;
  const stream = async () => {
    if (streaming) return;
    streaming = true;
    for (;;) {
      try {
        const { token, api } = await pageSession();
        const response = await fetch(new URL(api + 'events', location.origin), { headers: { Authorization: `Bearer ${token}` } });
        if (response.status === 401) session = null;
        if (!response.ok || !response.body) throw new Error('events');
        const reader = response.body.getReader();
        const decoder = new TextDecoder();
        let buffer = '';
        for (;;) {
          const { value, done } = await reader.read();
          if (done) break;
          buffer += decoder.decode(value, { stream: true });
          let end;
          while ((end = buffer.indexOf('\n\n')) >= 0) {
            const chunk = buffer.slice(0, end);
            buffer = buffer.slice(end + 2);
            const data = chunk.split('\n').filter((line) => line.startsWith('data:')).map((line) => line.slice(5).trim()).join('\n');
            if (!data) continue;
            let event;
            try { event = JSON.parse(data); } catch { continue; }
            const name = EVENT_NAMES[event?.type];
            for (const callback of (name && listeners.get(name)) || []) {
              try { callback(event); } catch (error) { console.error(error); }
            }
          }
        }
      } catch {}
      await new Promise((resolve) => setTimeout(resolve, 3000));
    }
  };
  const listen = (name, callback) => {
    if (!listeners.has(name)) listeners.set(name, new Set());
    listeners.get(name).add(callback);
    stream();
    return () => listeners.get(name)?.delete(callback);
  };
  Object.defineProperty(window, 'ghostex', { configurable: false, enumerable: true, value: Object.freeze(api) });
  // An Escape the page leaves alone (not handled with preventDefault) closes a modal or popup the
  // way Escape closes Ghostex's own; Ghostex ignores it in a view or panel (extensions/rpc.rs).
  window.addEventListener('keydown', (event) => {
    if (event.key !== 'Escape' || event.defaultPrevented || event.isComposing) return;
    call('ui.escape').catch(() => {});
  });
  const search = new URLSearchParams(location.search);
  if (search.get('surface') === 'sidebar' && !search.has('block')) call('page.look').then(applyLook).catch(() => {});
  // The bridge arrives when the page has loaded, after its own scripts ran: a page that needs it
  // at start waits for this event when `window.ghostex` is not there yet.
  window.dispatchEvent(new Event('ghostexready'));
})();
"#;

pub(crate) fn extension_bridge_context_changed_message(
    context: serde_json::Value,
) -> serde_json::Value {
    serde_json::json!({
        "event": "contextChanged",
        "value": context,
    })
}

/*
CDXC:CefRuntime 2026-06-29-14:45:
GPUI CEF bridge names, payload budgets, and allowed project-workarea and extension surfaces live in this Rust manifest so the macOS browser process and helper renderer consume one ownership point. Keep handlers surface-specific; this manifest is an allowlist, not a generic IPC bus.
*/
pub(crate) const PROJECT_WORKAREA_BRIDGE_FUNCTION_SPECS: [ProjectWorkareaBridgeFunctionSpec; 4] = [
    ProjectWorkareaBridgeFunctionSpec {
        id: ProjectWorkareaBridgeFunctionId::ProjectBeadsRequest,
        js_function_name: PROJECT_WORKAREA_PROJECT_BEADS_REQUEST_JS_FUNCTION,
        process_message_name: PROJECT_WORKAREA_PROJECT_BEADS_REQUEST_PROCESS_MESSAGE_NAME,
    },
    ProjectWorkareaBridgeFunctionSpec {
        id: ProjectWorkareaBridgeFunctionId::ProjectBoardRequest,
        js_function_name: PROJECT_WORKAREA_PROJECT_BOARD_REQUEST_JS_FUNCTION,
        process_message_name: PROJECT_WORKAREA_PROJECT_BOARD_REQUEST_PROCESS_MESSAGE_NAME,
    },
    ProjectWorkareaBridgeFunctionSpec {
        id: ProjectWorkareaBridgeFunctionId::ProjectBoardImageRequest,
        js_function_name: PROJECT_WORKAREA_PROJECT_BOARD_IMAGE_REQUEST_JS_FUNCTION,
        process_message_name: PROJECT_WORKAREA_PROJECT_BOARD_IMAGE_REQUEST_PROCESS_MESSAGE_NAME,
    },
    ProjectWorkareaBridgeFunctionSpec {
        id: ProjectWorkareaBridgeFunctionId::ManageFilesRequest,
        js_function_name: PROJECT_WORKAREA_MANAGE_FILES_REQUEST_JS_FUNCTION,
        process_message_name: PROJECT_WORKAREA_MANAGE_FILES_REQUEST_PROCESS_MESSAGE_NAME,
    },
];

pub(crate) fn project_workarea_bridge_function_spec_for_js_function(
    function_name: &str,
) -> Option<&'static ProjectWorkareaBridgeFunctionSpec> {
    PROJECT_WORKAREA_BRIDGE_FUNCTION_SPECS
        .iter()
        .find(|spec| spec.js_function_name == function_name)
}

pub(crate) fn project_workarea_bridge_function_spec_for_process_message(
    process_message_name: &str,
) -> Option<&'static ProjectWorkareaBridgeFunctionSpec> {
    PROJECT_WORKAREA_BRIDGE_FUNCTION_SPECS
        .iter()
        .find(|spec| spec.process_message_name == process_message_name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sandbox_subrequest_allowlist_pins_own_files_scoped_api_and_approved_hosts() {
        let surface = ExtensionBridgeSurfaceSpec::new(
            "harbor".to_string(),
            "http://127.0.0.1:58744".to_string(),
            "/ext/harbor/".to_string(),
        )
        .unwrap()
        .with_sandbox_allowed_hosts(vec![
            "https://api.example.com".to_string(),
            "https://*.wildcard.example.com".to_string(),
            "https://bad.example.com/path".to_string(),
            "https://user@bad.example.com".to_string(),
        ]);

        assert!(surface.allows_subrequest_url("http://127.0.0.1:58744/ext/harbor/sidebar.html"));
        assert!(surface.allows_subrequest_url("http://127.0.0.1:58744/ext/harbor/app.js"));
        assert!(surface.allows_subrequest_url("http://127.0.0.1:58744/api/ext/v1/sessions"));
        assert!(surface.allows_subrequest_url("http://127.0.0.1:58744/api/ext/v1/events"));
        assert!(surface.allows_subrequest_url("data:image/png;base64,AAAA"));
        assert!(surface.allows_subrequest_url("blob:http://127.0.0.1:58744/abc"));
        assert!(surface.allows_subrequest_url("https://api.example.com/v1/data"));
        assert!(surface.allows_subrequest_url("wss://api.example.com/stream"));

        // Refused: internal gxserver APIs, traversal, other extensions, foreign blob, userinfo,
        // wildcards, unapproved sites, plain HTTP, file://.
        assert!(!surface.allows_subrequest_url("http://127.0.0.1:58744/api/securityStatus"));
        assert!(
            !surface.allows_subrequest_url("http://127.0.0.1:58744/api/approveApprovalRequest")
        );
        assert!(
            !surface.allows_subrequest_url(
                "http://127.0.0.1:58744/ext/harbor/../../api/securityStatus"
            )
        );
        assert!(
            !surface
                .allows_subrequest_url("http://127.0.0.1:58744/ext/harbor/%2e%2e/other/index.html")
        );
        assert!(
            !surface
                .allows_subrequest_url("http://127.0.0.1:58744/api/ext/v1/../../securityStatus")
        );
        assert!(!surface.allows_subrequest_url("http://127.0.0.1:58744/ext/other/index.html"));
        assert!(!surface.allows_subrequest_url("blob:https://evil.example.com/abc"));
        assert!(!surface.allows_subrequest_url("https://user@api.example.com/v1/data"));
        assert!(!surface.allows_subrequest_url("https://sub.wildcard.example.com/steal"));
        assert!(!surface.allows_subrequest_url("https://bad.example.com/path"));
        assert!(!surface.allows_subrequest_url("https://evil.example.com/steal"));
        assert!(!surface.allows_subrequest_url("https://api.example.com.evil.com/steal"));
        assert!(!surface.allows_subrequest_url("http://api.example.com/v1/data"));
        assert!(!surface.allows_subrequest_url("file:///etc/passwd"));
    }
}

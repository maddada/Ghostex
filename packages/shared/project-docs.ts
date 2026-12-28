export const PROJECT_DOCS_GXSERVER_ENDPOINT = '/api/runProjectDocsAction';
export const PROJECT_DOCS_RESOURCE_ACTION = 'readResource' as const;

export type ProjectDocsFileEntry = {
  depth: number;
  /** True for directories that must not be traversed, such as directory symlinks. */
  childrenLoaded?: boolean;
  /**
   * CDXC:Docs 2026-08-10:
   * The same entry named the way the Docs tree names it, so anything that puts
   * a path in front of a human — Copy Path, feedback pasted into a terminal —
   * reads as `<mount name>/...` instead of the reserved routing segment. Only
   * mounted entries carry it; the project's own files route by display name
   * already. Absent for hosts that predate it — fall back to `path`.
   */
  displayPath?: string;
  kind: 'directory' | 'file';
  modifiedAt?: string;
  name: string;
  path: string;
  size?: number;
};

export type ProjectDocsGitBaselineReason =
  | 'binary'
  | 'error'
  | 'git-unavailable'
  | 'ignored'
  | 'not-file'
  | 'not-repo'
  | 'too-large';

export type ProjectDocsGitBaseline = {
  available: boolean;
  baseText?: string | null;
  headOid?: string | null;
  maxBytesExceeded?: boolean;
  reason?: ProjectDocsGitBaselineReason;
  tracked: boolean;
};

export type ProjectDocsFilePreview = {
  content?: string;
  /**
   * CDXC:Docs 2026-08-09:
   * `path` is the routing address a request must send back; `displayPath` is
   * the same file named the way the Docs tree names it, so a file under a
   * mounted Docs directory reads as `<mount name>/...` instead of the reserved
   * routing segment. Absent for hosts that predate it — fall back to `path`.
   */
  displayPath?: string;
  error?: string;
  gitBaseline?: ProjectDocsGitBaseline;
  kind: 'text' | 'unsupported';
  modifiedAt?: string;
  name: string;
  path: string;
  size?: number;
};

export type ProjectDocsRequest = {
  action:
    | 'addToSessionContext'
    | 'copyFullPath'
    | 'list'
    | 'read'
    | 'gitBaseline'
    | 'stat'
    | 'save'
    | 'rename'
    | 'delete'
    | 'duplicate'
    | 'createFolder'
    | 'move'
    | 'revealInFinder'
    | 'openInCodeView'
    | 'openDocsFoldersSettings'
    | 'openDocsFile'
    | 'annotationSendTarget'
    | 'sendAnnotationFeedback'
    | 'sendPageAnnotation'
    | 'annotateLoad'
    | 'annotateState'
    | 'annotateNotes'
    | 'annotateToggle'
    | 'copyPageAnnotation'
    | 'scrollPosition'
    | 'navigateDocsHistory';
  content?: string;
  /** `scrollPosition` / `openDocsFile` / `navigateDocsHistory`: rendered HTML document scroll offsets. */
  scrollX?: number;
  scrollY?: number;
  /** `navigateDocsHistory`: which way to step in the Files view's per-pane history. */
  direction?: 'back' | 'forward';
  /** `annotateState`: what Annotate's header buttons in Files show for this HTML file. */
  annotateState?: ProjectDocsAnnotateState;
  /** `annotateNotes`: Annotate's notes on this HTML file, as Agentation keeps them. */
  notes?: unknown[];
  /** `sendPageAnnotation`: Annotate's Send markdown from an HTML file, and its screenshots (PNG data URLs) by annotation id. */
  markdown?: string;
  screenshots?: { id: string; png: string }[];
  directoryOnly?: boolean;
  deferGitBaseline?: boolean;
  force?: boolean;
  revision?: string;
  newPath?: string;
  path?: string;
  projectEditorId: string;
  projectId: string;
  requestId: string;
};

export type ProjectDocsResponse = {
  action: ProjectDocsRequest['action'];
  entries?: ProjectDocsFileEntry[];
  error?: string;
  file?: ProjectDocsFilePreview;
  gitBaseline?: ProjectDocsGitBaseline;
  deferredGitBaseline?: boolean;
  progressive?: boolean;
  scannedEntries?: number;
  scope?: string;
  revision?: string;
  unchanged?: boolean;
  path?: string;
  requestId: string;
  rootName?: string;
  /**
   * CDXC:Docs 2026-09-15 DECISION:
   * User: annotation feedback goes to the session last clicked in the sidebar for the active project, into its chat composer or its agent CLI depending on which is showing, and only when the CLI's input box is detected as available; otherwise it is copied to the clipboard with a toast and the copy sound.
   * `annotationSendTarget` answers with the current target (absent when feedback would be copied); `sendAnnotationFeedback` answers with where the text actually went.
   */
  annotationTarget?: ProjectDocsAnnotationSendTarget | null;
  annotationDelivery?: ProjectDocsAnnotationDelivery;
  /** `annotateLoad`: how Annotate starts in this HTML file. */
  annotate?: ProjectDocsAnnotateLoad;
};

/** What the Files header shows for Annotate in an HTML file (Agentation's state, reported by the file). */
export type ProjectDocsAnnotateState = {
  active: boolean;
  frozen: boolean;
  layout: boolean;
  marksVisible: boolean;
  notes: number;
  canCopy: boolean;
  canSend: boolean;
  canClear: boolean;
  sendState: 'idle' | 'sending' | 'sent' | 'failed';
};

/** How Annotate starts when an HTML file loads in Files: on or off, Ghostex's theme, the saved settings and the file's saved notes. */
export type ProjectDocsAnnotateLoad = {
  on: boolean;
  theme: 'dark' | 'light';
  /** Ghostex's bundled Agentation fork, handed over by the desktop binary so manage.html does not ship a second copy. */
  bundle?: string;
  settings?: Record<string, unknown>;
  notes?: unknown[];
  /** The Annotate hotkey, which the page listens for itself while it has the keyboard. */
  hotkey?: ProjectDocsAnnotateHotkey | null;
  /** Initial scroll position to restore when navigating back or forward to this HTML file. */
  scroll?: { x: number; y: number } | null;
  /** Back/Forward hotkeys for the Files view, listened for inside the HTML page on Windows/Linux. */
  navHotkeys?: {
    back?: ProjectDocsAnnotateHotkey | null;
    forward?: ProjectDocsAnnotateHotkey | null;
  } | null;
};

/** A chord as a page's `keydown` reads it: `code` for letters and digits (Option changes `key`), else `key`. */
export type ProjectDocsAnnotateHotkey = {
  key: string;
  code: string;
  ctrl: boolean;
  alt: boolean;
  shift: boolean;
  meta: boolean;
};

export type ProjectDocsAnnotationSendTarget = {
  /** Agent name shown to the user ("Claude", "Codex"). */
  agentLabel: string;
  /** Sidebar title of the session. */
  sessionTitle: string;
  /** Which surface the session currently shows. */
  surface: 'chat' | 'terminal';
};

export type ProjectDocsAnnotationDelivery = 'chat' | 'terminal' | 'clipboard';

export type ProjectDocsResourceRequest = {
  action: typeof PROJECT_DOCS_RESOURCE_ACTION;
  additionalDocsFolders: string;
  path: string;
  projectId: string;
  requestId: string;
};

export type ProjectDocsResourceResponse = {
  action: typeof PROJECT_DOCS_RESOURCE_ACTION;
  dataBase64?: string;
  error?: string;
  requestId: string;
};

export type ProjectDocsResourceTransport = (
  endpoint: typeof PROJECT_DOCS_GXSERVER_ENDPOINT,
  request: ProjectDocsResourceRequest
) => Promise<unknown>;

export type ProjectMarkdownSaveTransport = (
  endpoint: typeof PROJECT_DOCS_GXSERVER_ENDPOINT,
  request: Record<string, unknown>
) => Promise<unknown>;

export type SaveProjectMarkdownDocumentParams = {
  content: string;
  path: string;
  projectId: string;
};

export type ProjectDocsHostTransport = {
  eventName: string;
  eventTarget: EventTarget;
  postMessage: (request: ProjectDocsRequest) => void;
  timeoutMs: number;
};

export function createProjectDocsRequestId(prefix = 'docs'): string {
  return `${prefix}-${globalThis.crypto.randomUUID()}`;
}

function isProjectDocsResponseRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

export function decodeProjectDocsResourceResponse(value: unknown, requestId: string): Uint8Array {
  if (
    !isProjectDocsResponseRecord(value) ||
    value.action !== PROJECT_DOCS_RESOURCE_ACTION ||
    value.requestId !== requestId
  ) {
    throw new Error('The Files service returned an invalid resource response.');
  }
  if (typeof value.error === 'string' && value.error.length > 0) {
    throw new Error(value.error);
  }
  if (typeof value.dataBase64 !== 'string') {
    throw new Error('The Files service returned an invalid resource response.');
  }
  const decoded = globalThis.atob(value.dataBase64);
  return Uint8Array.from(decoded, (character) => character.charCodeAt(0));
}

export async function readProjectDocsResource(
  request: Omit<ProjectDocsResourceRequest, 'action' | 'requestId'>,
  transport: ProjectDocsResourceTransport
): Promise<Uint8Array> {
  const requestId = createProjectDocsRequestId('docs-resource');
  const response = await transport(PROJECT_DOCS_GXSERVER_ENDPOINT, {
    ...request,
    action: PROJECT_DOCS_RESOURCE_ACTION,
    requestId,
  });
  return decodeProjectDocsResourceResponse(response, requestId);
}

function checkedProjectDocsResponse(value: unknown, requestId: string): Record<string, unknown> {
  if (!isProjectDocsResponseRecord(value) || value.requestId !== requestId) {
    throw new Error('The Files service returned an invalid response.');
  }
  if (typeof value.error === 'string' && value.error.length > 0) {
    throw new Error(value.error);
  }
  return value;
}

export async function listProjectMarkdownDocumentPaths(
  projectId: string,
  transport: ProjectMarkdownSaveTransport
): Promise<readonly string[]> {
  const requestId = createProjectDocsRequestId('list-message-markdown');
  const response = checkedProjectDocsResponse(
    await transport(PROJECT_DOCS_GXSERVER_ENDPOINT, {
      action: 'list',
      projectId,
      requestId,
    }),
    requestId
  );
  if (!Array.isArray(response.entries)) {
    throw new Error('The Files service did not return the project file list.');
  }
  return response.entries.flatMap((entry) => {
    if (!isProjectDocsResponseRecord(entry) || entry.kind !== 'file' || typeof entry.path !== 'string') {
      return [];
    }
    return entry.path.toLowerCase().endsWith('.md') ? [entry.path] : [];
  });
}

/**
 * Saves one Markdown document through the project's existing Docs boundary,
 * then asks the same owning gxserver for its absolute machine path. The client
 * never derives an absolute path from project metadata, which keeps remote and
 * local sessions on the same filesystem authority.
 */
export async function saveProjectMarkdownDocument(
  params: SaveProjectMarkdownDocumentParams,
  transport: ProjectMarkdownSaveTransport
): Promise<{ path: string }> {
  const saveRequestId = createProjectDocsRequestId('save-message-markdown');
  const saved = checkedProjectDocsResponse(
    await transport(PROJECT_DOCS_GXSERVER_ENDPOINT, {
      action: 'save',
      content: params.content,
      path: params.path,
      projectId: params.projectId,
      requestId: saveRequestId,
    }),
    saveRequestId
  );
  if (!isProjectDocsResponseRecord(saved.file)) {
    throw new Error('The Files service did not return the saved Markdown file.');
  }

  const pathRequestId = createProjectDocsRequestId('saved-message-path');
  const resolved = checkedProjectDocsResponse(
    await transport(PROJECT_DOCS_GXSERVER_ENDPOINT, {
      action: 'copyFullPath',
      path: params.path,
      projectId: params.projectId,
      requestId: pathRequestId,
    }),
    pathRequestId
  );
  if (typeof resolved.fullPath !== 'string' || resolved.fullPath.length === 0) {
    throw new Error('The Files service did not return the saved Markdown path.');
  }
  return { path: resolved.fullPath };
}

/*
 * CDXC:Docs 2026-08-06:
 * The Docs page owns one request/response contract independent of its host.
 * GPUI supplies the CEF event bridge today; a web client can use the exported
 * gxserver endpoint and the same request/response types without importing the
 * native Manage page or duplicating its timeout/correlation behavior.
 */
export function requestProjectDocsFromHost(
  request: Omit<ProjectDocsRequest, 'requestId'>,
  transport: ProjectDocsHostTransport
): Promise<ProjectDocsResponse> {
  const requestId = createProjectDocsRequestId();
  const message: ProjectDocsRequest = { ...request, requestId };
  return new Promise((resolve, reject) => {
    const timeout = window.setTimeout(() => {
      transport.eventTarget.removeEventListener(transport.eventName, handleResponse);
      reject(new Error('Files request timed out.'));
    }, transport.timeoutMs);
    function handleResponse(event: Event) {
      const response = (event as CustomEvent<ProjectDocsResponse>).detail;
      if (response?.requestId !== requestId || response.action !== message.action) {
        return;
      }
      window.clearTimeout(timeout);
      transport.eventTarget.removeEventListener(transport.eventName, handleResponse);
      resolve(response);
    }
    transport.eventTarget.addEventListener(transport.eventName, handleResponse);
    transport.postMessage(message);
  });
}

/**
 * The old `chat-bar` placement was retired on 2026-12-09: gxserver reads it as `popup` in old
 * manifests and saved state. Chat actions and slots come from script extensions instead.
 */
export const GHOSTEX_EXTENSION_PLACEMENTS = ['view', 'popup', 'modal'] as const;

export type GhostexExtensionPlacement = (typeof GHOSTEX_EXTENSION_PLACEMENTS)[number];

/**
 * `projects.read`, `sessions.read`, `sessions.open` and `agents.start` are the scoped permissions of
 * sidebar extensions (CDXC:Extensions 2026-11-14 in server/src/extensions/types.rs): they reach only
 * `/api/ext/v1` and the panel actions clients run.
 */
export const GHOSTEX_EXTENSION_PERMISSIONS = [
  'exec',
  'cli',
  'ssh',
  'network',
  'clipboard',
  'projects.read',
  'sessions.read',
  'spaces.read',
  'inbox.read',
  'sessions.open',
  'sessions.manage',
  'usage.read',
  'agents.start',
  'agents.message',
  'sessions.message',
  'coordinators.message',
  'agents.note',
  'views.open',
  /** Script extensions: the draft rides on clicks. */
  'composer.read',
  /** Script extensions: replace or insert the draft. */
  'composer.write',
  /** Script extensions: one answer from the user's Background model. */
  'ai.quick',
  /** Script extensions: a session's title and last reply, and the `reply.done` / `message.sent` events. */
  'chat.read',
] as const;

export type GhostexExtensionPermission = (typeof GHOSTEX_EXTENSION_PERMISSIONS)[number];

export type GhostexExtensionTerminalPlacement = 'splitRight' | 'tab';

export type GhostexExtensionPreferenceType = 'textfield' | 'password' | 'checkbox' | 'dropdown' | 'file' | 'directory';

export type GhostexExtensionPreferenceValue = string | boolean | number;

export interface GhostexExtensionPreferenceOption {
  title: string;
  value: string;
}

export interface GhostexExtensionPreference {
  name: string;
  title: string;
  description: string;
  type: GhostexExtensionPreferenceType;
  required?: boolean;
  default?: GhostexExtensionPreferenceValue;
  placeholder?: string;
  data?: GhostexExtensionPreferenceOption[];
}

export interface GhostexExtensionSize {
  width: number;
  height: number;
}

export interface GhostexExtensionReadiness {
  httpGet: string;
  timeoutSeconds?: number;
}

export interface GhostexExtensionPlatformInstall {
  url: string;
  sha256: string;
}

export type GhostexExtensionPlatformInstalls = Record<string, GhostexExtensionPlatformInstall>;

export interface GhostexExtensionStaticServer {
  static: string;
}

export interface GhostexExtensionCommandServer {
  command: string;
  cwd?: string;
  readiness: GhostexExtensionReadiness;
  install?: GhostexExtensionPlatformInstalls;
}

/**
 * A fixed remote page gxserver neither starts nor serves. It is ready as soon
 * as the extension is installed, and the desktop app opens it without the
 * extension bridge because the origin is not first-party.
 */
export interface GhostexExtensionUrlServer {
  url: string;
}

export type GhostexExtensionServer =
  | GhostexExtensionStaticServer
  | GhostexExtensionCommandServer
  | GhostexExtensionUrlServer;

export interface GhostexExtensionTerminal {
  command: string;
  cwd?: string;
  requires?: string[];
}

interface GhostexExtensionManifestBase {
  $schema?: string;
  name: string;
  title: string;
  description: string;
  version: string;
  author: string;
  icon: string;
  categories: string[];
  preferences?: GhostexExtensionPreference[];
  permissions?: GhostexExtensionPermission[];
  /** HTTPS origins a custom sidebar page may reach (Q1862: only websites it lists). */
  allowedHosts?: string[];
  /**
   * `project`: launched from the work area header only. `app`: may also be pinned on the
   * sidebar's rail. Absent: `app` for sidebar extensions, `project` for every other kind.
   */
  scope?: GhostexExtensionScope;
}

export type GhostexExtensionScope = 'project' | 'app';

export interface GhostexWebExtensionManifest extends GhostexExtensionManifestBase {
  placements: GhostexExtensionPlacement[];
  defaultPlacement: GhostexExtensionPlacement;
  server: GhostexExtensionServer;
  modal?: GhostexExtensionSize;
  popup?: GhostexExtensionSize;
  kind?: never;
  terminal?: never;
}

export interface GhostexTerminalExtensionManifest extends GhostexExtensionManifestBase {
  kind: 'terminal-pane';
  terminal: GhostexExtensionTerminal;
  placements?: never;
  defaultPlacement?: never;
  server?: never;
  modal?: never;
  popup?: never;
}

export type GhostexSidebarSectionPlace = 'projectsTop' | 'projectsBottom';

export interface GhostexExtensionSidebar {
  /** Its own sidebar mode: a top-row button that swaps the whole list, like Bots. */
  mode?: { title: string; icon?: string };
  /** Blocks of the sidebar panel shown inside the Projects list. */
  sections?: { block: string; where: GhostexSidebarSectionPlace }[];
  /** The first panel document, a JSON file in the extension. */
  panel?: string;
  /** Full-height custom sidebar HTML page in the extension folder. */
  page?: string;
}

export interface GhostexExtensionSidePanel {
  title: string;
  icon?: string;
  /** One document for the computer (`global`, the default) or one per session. */
  scope?: 'global' | 'session';
  panel?: string;
}

/** Sidebar content drawn by Ghostex from a panel document (see `GhostexPanelDocument`). */
export interface GhostexSidebarExtensionManifest extends GhostexExtensionManifestBase {
  kind: 'sidebar';
  sidebar?: GhostexExtensionSidebar;
  sidePanel?: GhostexExtensionSidePanel;
  /** Optional: a command server for outside data and custom actions, or static files. */
  server?: GhostexExtensionStaticServer | GhostexExtensionCommandServer;
  placements?: never;
  defaultPlacement?: never;
  terminal?: never;
  modal?: never;
  popup?: never;
}

export interface GhostexExtensionActionContribution {
  id: string;
  title: string;
  /** A Lucide icon name. */
  icon?: string;
  /** A desktop shortcut such as `mod+e`. */
  key?: string;
  /** Shown only while the draft has text. */
  needsDraft?: boolean;
}

export interface GhostexExtensionSlotContribution {
  id: string;
  title: string;
  /** Points, 24 to 320 (40 when absent). */
  height?: number;
}

/**
 * JavaScript gxserver runs in QuickJS (server/src/extensions/script/): actions in the chat box and
 * HTML slots above it (`chatExtensions` below).
 */
export interface GhostexScriptExtensionManifest extends GhostexExtensionManifestBase {
  kind: 'script';
  /** The entry file, relative to the folder (`.js` or `.cjs`). */
  main: string;
  contributes: {
    actions?: GhostexExtensionActionContribution[];
    slots?: GhostexExtensionSlotContribution[];
  };
  placements?: never;
  defaultPlacement?: never;
  server?: never;
  terminal?: never;
  modal?: never;
  popup?: never;
}

export type GhostexExtensionManifest =
  | GhostexWebExtensionManifest
  | GhostexTerminalExtensionManifest
  | GhostexSidebarExtensionManifest
  | GhostexScriptExtensionManifest;

// ---- chat extensions (packages/gx-protocol/src/chat_extension.rs) -----------------------------------

/** The `chatExtensionsChanged` event's type; the event carries the whole `chatExtensions` map. */
export const GHOSTEX_CHAT_EXTENSIONS_CHANGED_EVENT_TYPE = 'chatExtensionsChanged';

export interface GhostexChatExtensionAction {
  id: string;
  title: string;
  icon?: string;
  key?: string;
  needsDraft: boolean;
}

export interface GhostexChatExtensionSlot {
  id: string;
  title: string;
  height: number;
  /** Bumped whenever the slot's HTML changes; reload the page when it moves. */
  revision: number;
  /** `/api/ext/v1/chat/slot?extension=…&session=…&slot=…&revision=…&token=…`, relative to gxserver. */
  path: string;
}

export interface GhostexChatExtensionEntry {
  title: string;
  icon?: string;
  actions: GhostexChatExtensionAction[];
  /** By session ref `<projectId>:<sessionId>`. */
  slots: Record<string, GhostexChatExtensionSlot[]>;
}

/** The presentation snapshot's optional `chatExtensions` field, by extension id. */
export type GhostexChatExtensions = Record<string, GhostexChatExtensionEntry>;

export interface GhostexChatExtensionDraft {
  text: string;
  /** UTF-16 code units. */
  caret: number;
  revision: number;
}

/** `POST /api/ext/v1/chat/action` (or the `/api/chatExtensionAction` RPC). */
export interface GhostexChatExtensionActionRequest {
  extension: string;
  action: string;
  session: string;
  draft: GhostexChatExtensionDraft;
}

/** `POST /api/ext/v1/chat/slotMessage` (or the `/api/chatExtensionSlotMessage` RPC). */
export interface GhostexChatExtensionSlotMessageRequest {
  extension: string;
  slot: string;
  session: string;
  data: unknown;
  draft: GhostexChatExtensionDraft;
}

export type GhostexChatExtensionEffect =
  | { type: 'replaceDraft'; text: string; revision: number }
  | { type: 'insertDraft'; text: string }
  | { type: 'toast'; text: string; undo: boolean };

export interface GhostexChatExtensionResponse {
  ok: boolean;
  effects: GhostexChatExtensionEffect[];
  message?: string;
}

// ---- sidebar and side panel panels (packages/gx-protocol/src/extension_panel.rs) ----------------

export type GhostexPanelAction =
  | { openProject: string }
  | { focusSession: string }
  | { newAgent: { project: string; draft?: string; agent?: string } }
  /** Open a draft by default. submit needs coordinators.message and a click on the displayed message. */
  | { messageCoordinator: { project: string; draft: string; submit?: boolean } }
  | { openUrl: string }
  | { openView: string }
  | { extension: string | { name: string; data?: unknown } };

export interface GhostexPanelMenuItem {
  title: string;
  icon?: string;
  action: GhostexPanelAction;
}

export interface GhostexPanelRow {
  id?: string;
  icon?: string;
  dot?: 'green' | 'yellow' | 'red' | 'blue' | 'gray';
  title?: string;
  subtitle?: string;
  trailing?: string;
  badge?: string;
  /** A project path or id; Ghostex fills in its name, status and menu. */
  project?: string;
  /** A session ref `<projectId>:<sessionId>`. */
  session?: string;
  action?: GhostexPanelAction;
  menu?: GhostexPanelMenuItem[];
}

export interface GhostexPanelChecklistItem {
  id: string;
  text: string;
  done: boolean;
  action?: GhostexPanelAction;
  menu?: GhostexPanelMenuItem[];
}

interface GhostexPanelBlockBase {
  id: string;
  tab?: string;
  title?: string;
}

export type GhostexPanelBlock = GhostexPanelBlockBase &
  (
    | { type: 'rows'; items: GhostexPanelRow[] }
    | { type: 'checklist'; editable?: boolean; items: GhostexPanelChecklistItem[] }
    | {
        type: 'map';
        root?: { title: string; subtitle?: string; icon?: string };
        groups: { title: string; subtitle?: string; icon?: string; items: GhostexPanelRow[] }[];
      }
    | { type: 'progress'; value: number; max?: number; label?: string }
    | { type: 'text'; text: string }
    | {
        type: 'buttons';
        items: {
          id?: string;
          title: string;
          icon?: string;
          style?: 'primary' | 'default';
          action: GhostexPanelAction;
        }[];
      }
    | { type: 'empty'; subtitle?: string; icon?: string; action?: GhostexPanelAction }
    /** A small page of the extension's own (an .html file in its folder), 40 to 480 points tall (120 when absent). */
    | { type: 'web'; path: string; height?: number }
  );

/**
 * The mark on the extension's mode button. With `count` it is a number (0 draws nothing, past 99 it
 * reads 99+), without one a dot. `tone` is `attention` (blue) when absent; `urgent` is red. It shows
 * only while the extension's server runs, and a new run starts without one.
 */
export interface GhostexPanelBadge {
  count?: number;
  tone?: 'attention' | 'urgent';
}

export interface GhostexPanelDocument {
  schema: 1;
  title?: string;
  tabs?: { id: string; title: string; icon?: string }[];
  /** A sidebar panel only, of an extension with a `sidebar.mode`. `null` in a PATCH removes it. */
  badge?: GhostexPanelBadge;
  blocks: GhostexPanelBlock[];
}

/** One sidebar extension in the presentation snapshot's optional `extensionPanels` field. */
export interface GhostexExtensionPanelEntry {
  title: string;
  icon?: string;
  grantedPermissions: GhostexExtensionPermission[];
  allowedHosts?: string[];
  sidebar?: {
    mode?: { title: string; icon?: string };
    sections: { block: string; where: GhostexSidebarSectionPlace }[];
    page?: string;
    revision: number;
    document: GhostexPanelDocument;
  };
  sidePanel?: {
    title: string;
    icon?: string;
    scope: 'global' | 'session';
    revision: number;
    document: GhostexPanelDocument;
    sessions?: Record<string, { revision: number; document: GhostexPanelDocument }>;
  };
  /** Where the extension's `web` blocks load from (`http://127.0.0.1:<port>/ext/<id>/`). */
  pageBase?: string;
}

export type GhostexExtensionPanels = Record<string, GhostexExtensionPanelEntry>;

/** What an extension hears on `GET /api/ext/v1/events` (server-sent events, `event:` = `type`). */
export type GhostexExtensionApiEvent =
  | { type: 'ready'; extension: string }
  | {
      type: 'panelChanged';
      surface: 'sidebar' | 'sidePanel';
      session?: string;
      revision: number;
      by: 'extension' | 'user';
    }
  | {
      type: 'checklistEdited';
      surface: 'sidebar' | 'sidePanel';
      session?: string;
      blockId: string;
      revision: number;
      edit:
        | { op: 'check'; itemId: string; done: boolean }
        | { op: 'add'; text: string; itemId: string | null }
        | { op: 'rename'; itemId: string; text: string }
        | { op: 'delete'; itemId: string };
    }
  | {
      type: 'panelAction';
      surface: 'sidebar' | 'sidePanel';
      session?: string;
      blockId: string;
      itemId?: string;
      name: string;
      data?: unknown;
    }
  | { type: 'projectsChanged'; projectIds: string[] }
  | { type: 'sessionsChanged'; sessions: string[] }
  | { type: 'lagged'; missed: number };

export interface GhostexExtensionStoreEntry {
  enabled: boolean;
  pinned: boolean;
  placement?: GhostexExtensionPlacement;
  terminalPlacement: GhostexExtensionTerminalPlacement;
  preferences: Record<string, GhostexExtensionPreferenceValue>;
  storage: Record<string, unknown>;
  version: string;
  grantedPermissions: GhostexExtensionPermission[];
  /** Why Ghostex switched a script extension off (its code kept failing); cleared when turned back on. */
  disabledReason?: string;
}

export type GhostexExtensionStatePatch = Partial<
  Pick<
    GhostexExtensionStoreEntry,
    'enabled' | 'pinned' | 'placement' | 'terminalPlacement' | 'preferences' | 'storage' | 'grantedPermissions'
  >
>;

export interface GhostexInstalledExtension {
  id: string;
  manifest: GhostexExtensionManifest;
  state: GhostexExtensionStoreEntry;
  runtime: GhostexExtensionRuntimeStatus;
  badge?: GhostexExtensionBadge;
}

export type GhostexExtensionRuntimeState = 'stopped' | 'starting' | 'ready' | 'failed';

export interface GhostexExtensionRuntimeStatus {
  state: GhostexExtensionRuntimeState;
  url?: string;
  pid?: number;
  error?: string;
}

export interface GhostexExtensionBadge {
  lines: string[];
}

export interface GhostexExtensionLaunchContext {
  sessionId?: string;
  projectPath?: string;
  projectName?: string;
  worktree?: boolean;
  worktreeBranch?: string;
}

export type GhostexExtensionCatalogEntry = GhostexExtensionManifest & {
  readme: string;
  changelog: string;
  screenshots: string[];
  zip: string;
  sha256: string;
};

export interface GhostexExtensionCatalog {
  schemaVersion: number;
  publishedAt: string;
  extensions: GhostexExtensionCatalogEntry[];
}

export interface GhostexListExtensionsRequest {
  type: 'listExtensions';
}

export interface GhostexInstallExtensionRequest {
  type: 'installExtension';
  id?: string;
  localPath?: string;
  url?: string;
  sha256?: string;
}

export interface GhostexUninstallExtensionRequest {
  type: 'uninstallExtension';
  id: string;
}

export interface GhostexSetExtensionStateRequest {
  type: 'setExtensionState';
  id: string;
  patch: GhostexExtensionStatePatch;
}

export interface GhostexStartExtensionRequest {
  type: 'startExtension';
  id: string;
  context?: GhostexExtensionLaunchContext;
}

export interface GhostexStopExtensionRequest {
  type: 'stopExtension';
  id: string;
}

export interface GhostexExtensionStatusRequest {
  type: 'extensionStatus';
  id: string;
}

export interface GhostexSetExtensionBadgeRequest {
  type: 'setExtensionBadge';
  id: string;
  lines: string[];
}

export type GhostexExtensionSidebarRequest =
  | GhostexListExtensionsRequest
  | GhostexInstallExtensionRequest
  | GhostexUninstallExtensionRequest
  | GhostexSetExtensionStateRequest
  | GhostexStartExtensionRequest
  | GhostexStopExtensionRequest
  | GhostexExtensionStatusRequest
  | GhostexSetExtensionBadgeRequest;

export interface GhostexListExtensionsResult {
  extensions: GhostexInstalledExtension[];
}

export interface GhostexExtensionsCatalogResult {
  catalog: GhostexExtensionCatalog;
  source: 'remote' | 'cache';
  url: string;
}

export interface GhostexInstallExtensionResult {
  extension: GhostexInstalledExtension;
}

export interface GhostexUninstallExtensionResult {
  id: string;
  uninstalled: true;
}

export interface GhostexSetExtensionStateResult {
  extension: GhostexInstalledExtension;
}

export interface GhostexExtensionRuntimeResult {
  status: GhostexExtensionRuntimeStatus;
}

export interface GhostexSetExtensionBadgeResult {
  id: string;
  badge: GhostexExtensionBadge;
}

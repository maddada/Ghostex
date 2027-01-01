export type GhostexExtensionPlacement = 'view' | 'popup' | 'modal';

export interface GhostexSessionDetails {
  /** Session reference (`<projectId>:<sessionId>`), matching `sessions()`. */
  session?: string;
  title?: string;
  alias?: string;
  sessionId?: string;
  routingId?: string;
  kind?: string;
  status?: string;
  activity?: string;
  agent?: string;
  agentSessionId?: string;
  terminalTitle?: string;
  detail?: string;
  persistence?: string;
  remoteMachine?: string;
  project?: string;
  projectPath?: string;
  worktree?: string;
  worktreeBranch?: string;
  parentProject?: string;
  lastActive?: string;
}

/**
 * A page that fills the sidebar gets only what the user allowed: `activeSession` with
 * `sessions.read`, `activeSpaceId` with `spaces.read`, `project` with `projects.read`, all of this
 * computer. `startSession` and `worktree` are always empty there.
 */
export interface GhostexExtensionContext {
  activeSession?: GhostexSessionDetails;
  activeSpaceId?: string | null;
  startSession?: GhostexSessionDetails;
  project: { name: string; path?: string };
  worktree: { isWorktree: boolean; branch?: string };
  placement: GhostexExtensionPlacement;
}

export interface GhostexCliResult {
  exitCode: number;
  stdout: string;
  stderr: string;
}

export interface GhostexExecChunk {
  stream: 'stdout' | 'stderr';
  text: string;
}

export interface GhostexExecOptions {
  cwd?: string;
  stream?: (chunk: GhostexExecChunk) => void;
}

export interface GhostexExecResult extends GhostexCliResult {}

export interface GhostexBridgeError extends Error {
  /** `forbidden`: a sidebar page's call the user hasn't allowed; `permissionDenied` is the same for `cli` and `exec`. */
  code: 'invalidRequest' | 'notFound' | 'forbidden' | 'permissionDenied' | 'operationFailed';
  permission?:
    | 'exec'
    | 'cli'
    | 'ssh'
    | 'network'
    | 'clipboard'
    | 'projects.read'
    | 'sessions.read'
    | 'spaces.read'
    | 'inbox.read'
    | 'sessions.open'
    | 'sessions.manage'
    | 'usage.read'
    | 'agents.start'
    | 'agents.message'
    | 'sessions.message'
    | 'coordinators.message'
    | 'agents.note'
    | 'views.open'
    | 'composer.read'
    | 'composer.write'
    | 'ai.quick'
    | 'chat.read';
}

export interface GhostexExtensionApi {
  readonly __bridgeVersion: 1;
  context(): Promise<GhostexExtensionContext>;
  onContextChange(callback: (context: GhostexExtensionContext) => void): () => void;
  cli(verb: string, args?: string[]): Promise<GhostexCliResult>;
  exec(command: string, options?: GhostexExecOptions): Promise<GhostexExecResult>;
  settings: {
    get(): Promise<Record<string, string | number | boolean>>;
    set(values: Record<string, string | number | boolean>): Promise<Record<string, string | number | boolean>>;
  };
  storage: {
    get<T = unknown>(key: string): Promise<T | null>;
    set<T = unknown>(key: string, value: T): Promise<Record<string, unknown>>;
  };
  ui: {
    toast(message: string): Promise<void>;
    close(): Promise<void>;
    setBadge(lines: string[]): Promise<void>;
  };
  /**
   * A sidebar extension's `web` block only (Ghostex 11.8 and newer): its own panel, read and written
   * through the extension API (`/api/ext/v1`) with the extension's permissions. Elsewhere these reject.
   * A document's `badge` marks the extension's button at the top of the sidebar: `{ count: 3 }`, `{}` for a
   * dot, with `tone: 'attention' | 'urgent'`; `patch({ badge: null })` removes it.
   */
  sidebar: {
    get(): Promise<{ revision: number; document: unknown }>;
    set(document: unknown, revision?: number): Promise<{ revision: number; document: unknown }>;
    patch(patch: unknown, revision?: number): Promise<{ revision: number; document: unknown }>;
    /** A tap on one of the panel's `extension` actions. */
    onAction(callback: (event: { name: string; blockId: string; itemId?: string; data?: unknown }) => void): () => void;
  };
  /** This computer's projects (needs `projects.read`). */
  projects(): Promise<
    Array<{
      projectId: string;
      title: string;
      path: string;
      isPinned: boolean;
      isFavorite: boolean;
      isBot: boolean;
    }>
  >;
  /** This computer's sessions, of one project when given (needs `sessions.read`). */
  sessions(project?: string): Promise<
    Array<{
      session: string;
      projectId: string;
      sessionId: string;
      title: string;
      agent: string;
      activity: string;
      lifecycleState?: string;
      /** A running session holds a question card only the user can answer. An app's request for permission is `awaitingApproval`. */
      awaitingAnswer?: boolean;
      /** How many questions wait on the user: asks, question forms and pages. Independent of `awaitingAnswer`. */
      pendingQuestionCount?: number;
      /** The session asks for the user's permission: a permission prompt, an approval, an app's request, or a step Autopilot held. */
      awaitingApproval?: boolean;
      lastActiveAt: string;
      isPinned?: boolean;
      isParked?: boolean;
      /** The session it was forked from, when it is a fork. */
      forkedFrom?: string | null;
      /** `coordinator`, `thread` (a coordinator's thread) or `session` (every other one). Ghostex 11.8 and newer. */
      role?: 'coordinator' | 'thread' | 'session';
      /** A thread's coordinator, `<projectId>:<sessionId>`. */
      coordinator?: string | null;
    }>
  >;
  /** This computer's Spaces (needs `spaces.read`). */
  spaces(): Promise<{
    enabled: boolean;
    activeSpaceId: string | null;
    spaces: Array<{
      id: string;
      name: string;
      icon?: string | null;
      color?: string | null;
      projectIds: string[];
      muted: boolean;
    }>;
  }>;
  /** Inbox counts per project and total (needs `inbox.read`). */
  inbox(): Promise<{
    count: number;
    projects: Array<{ projectId: string; pings: number; finished: number; snoozed: number }>;
  }>;
  /** Provider usage meters (needs `usage.read`). */
  usage(): Promise<
    Array<{
      id: string;
      provider: string;
      label: string;
      status: string;
      primaryPercent?: number | null;
      primaryResetsAt?: string | null;
      secondaryPercent?: number | null;
      secondaryResetsAt?: string | null;
      stale: boolean;
    }>
  >;
  /** Opens/focuses a session in Ghostex (needs `sessions.open`). */
  openSession(session: string): Promise<void>;
  /** Opens a project in Ghostex (needs `sessions.open`). */
  openProject(project: string): Promise<void>;
  /** Switches the active Space (needs `spaces.read`). */
  openSpace(spaceId: string): Promise<void>;
  /** Opens the Inbox view in Ghostex (needs `inbox.read`). */
  openInbox(): Promise<void>;
  /** Starts a new chat in a project (needs `agents.start`). */
  startSession(options: { project: string; agent?: string; draft?: string }): Promise<void>;
  /** Pins or unpins a session (needs `sessions.manage`). */
  pinSession(session: string, pinned: boolean): Promise<void>;
  /** Renames a session (needs `sessions.manage`). */
  renameSession(session: string, title: string): Promise<void>;
  /** Parks or unparks a session (needs `sessions.manage`). */
  parkSession(session: string, parked: boolean): Promise<void>;
  /** Signals immediately that a custom sidebar page has rendered and is ready. */
  ready(): Promise<void>;
  /** `sessions`, `projects`, `spaces`, `inbox`, `usage` changed (with matching read permissions), the `panel` changed, or an `action` was tapped. */
  on(
    name: 'sessions' | 'projects' | 'spaces' | 'inbox' | 'usage' | 'panel' | 'action',
    callback: (event: Record<string, unknown>) => void
  ): () => void;
}

declare global {
  interface Window {
    /**
     * In a native extension page Ghostex adds this once the page has loaded, after the page's own
     * scripts ran, and then fires `ghostexready` on `window`: a page that needs it at start waits for
     * that event when it is not there yet.
     */
    readonly ghostex: GhostexExtensionApi;
  }
}

export {};

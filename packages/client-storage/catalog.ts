import { arrayCodec, enumCodec, objectCodec, stringListCodec, textCodec } from './codecs';
import { KiB, MiB } from './budgets';
import type { StorageCodec, StoreDefinition, StorageBackend, StoragePolicy } from './types';

const day = 86_400_000;
function define<T>(
  id: string,
  owner: string,
  source: string,
  key: string,
  codec: StorageCodec<T>,
  options: Partial<Omit<StoreDefinition<T>, 'id' | 'owner' | 'source' | 'key' | 'codec'>> = {}
): StoreDefinition<T> {
  return Object.freeze({
    id,
    owner,
    source,
    key,
    codec,
    version: 1,
    backend: 'local',
    policy: 'preference',
    collection: false,
    external: false,
    maxEntryBytes: 64 * KiB,
    maxBytes: 128 * KiB,
    maxEntries: 1,
    maxAgeMs: null,
    ...options,
  });
}
const collection = { collection: true, maxEntries: 2_000 };
const disk = { ...collection, backend: 'indexeddb' as StorageBackend, maxEntryBytes: 2 * MiB, maxBytes: 16 * MiB };
const protectedDisk = { ...disk, policy: 'protected' as StoragePolicy, maxEntries: 50_000, maxBytes: 32 * MiB };
const cache = { ...disk, policy: 'cache' as StoragePolicy, maxAgeMs: 30 * day };
const binary = enumCodec(['1', '0']);
const boolean = enumCodec(['true', 'false']);
const core = 'packages/core-ui/';
const chat = core + 'chat/';
const desktop = 'apps/desktop/';

/**
 * CDXC:Settings 2026-09-15 DECISION:
 * User: all browser storage must go through one system so storage cannot silently fill up and we can identify what owns the space.
 * Every namespace declares its owner, schema, budget and retention here; protected user work has no automatic eviction.
 */
export const storageCatalog = Object.freeze({
  migrationReceipts: define(
    'migrationReceipts',
    'Legacy migration receipts',
    'packages/client-storage/migration.ts',
    'ghostex.storage.imported.',
    enumCodec(['1']),
    { ...protectedDisk, maxEntryBytes: KiB, maxBytes: 64 * KiB, maxEntries: 500 }
  ),
  exportOptions: define(
    'exportOptions',
    'Transcript export',
    desktop + 'src/app/export_transcript_modal_lifecycle.rs',
    'ghostex.exportTranscript.includeOptions',
    objectCodec
  ),
  exportMode: define(
    'exportMode',
    'Transcript export',
    desktop + 'src/app/export_transcript_modal_lifecycle.rs',
    'ghostex.exportTranscript.mode',
    enumCodec(['export', 'handoff'])
  ),
  hiddenItems: define(
    'hiddenItems',
    'Sidebar visibility',
    'packages/gx-core/src/sidebar_ui/persist.rs',
    'ghostex.sidebar.hidden-items.v1',
    objectCodec
  ),
  collections: define(
    'collections',
    'Project collections',
    'apps/desktop/src/app/gx_store/project_docs.rs',
    'ghostex.sidebar.projectCollections.v1',
    objectCodec,
    { maxEntryBytes: 256 * KiB, maxBytes: 256 * KiB }
  ),
  launcher: define(
    'launcher',
    'Agent launcher',
    'apps/desktop/src/app/gx_store/primary_launcher.rs',
    'ghostex-sidebar-project-terminal-launcher',
    textCodec
  ),
  launcherChoices: define(
    'launcherChoices',
    'Agent launcher',
    'apps/desktop/src/app/gx_store/primary_launcher.rs',
    'ghostex.sidebar.agentLauncherChoices.v1',
    objectCodec
  ),
  remoteLastContact: define(
    'remoteLastContact',
    'When each computer last answered',
    'apps/desktop/src/app/gx_store/remote_last_contact.rs',
    'ghostex.remoteLastContact.v1',
    objectCodec
  ),
  inboxAnswers: define(
    'inboxAnswers',
    'Answers given in the Inbox on their way to their chats',
    'apps/desktop/src/app/gx_store/inbox/on_record.rs',
    'ghostex.inboxAnswers.v1',
    arrayCodec,
    { maxEntryBytes: 256 * KiB, maxBytes: 256 * KiB }
  ),
  accountOwner: define(
    'accountOwner',
    'Account setup identity',
    'packages/client-storage-native/src/storage_catalog.rs',
    'ghostex.accountSetupOwner',
    textCodec,
    { policy: 'protected' }
  ),
  machineTab: define(
    'machineTab',
    'Selected machine',
    'packages/gx-core/src/sidebar_ui/persist.rs',
    'ghostex-sidebar-selected-machine-tab',
    textCodec,
    { ...collection }
  ),
  collapse: define(
    'collapse',
    'Sidebar disclosure',
    'packages/gx-core/src/sidebar_ui/persist.rs',
    'ghostex-sidebar-ui-collapse-state',
    objectCodec,
    { ...collection, maxBytes: 256 * KiB }
  ),
  codeWrap: define(
    'codeWrap',
    'Chat code wrapping',
    'packages/client-storage-native/src/storage_catalog.rs',
    'ghostex.sessionChat.codeWrap',
    binary
  ),
  verbose: define(
    'verbose',
    'Chat verbose preference',
    'packages/gx-chat-core/src/composer/storage.rs',
    'ghostex.sessionChat.verbose.',
    binary,
    disk
  ),
  summary: define(
    'summary',
    'Chat summary preference',
    'packages/gx-chat-core/src/composer/storage.rs',
    'ghostex.sessionChat.summary.',
    binary,
    disk
  ),
  simple: define(
    'simple',
    'Chat Normal or Detailed view',
    'packages/gx-chat-core/src/composer/storage.rs',
    'ghostex.sessionChat.simple.',
    binary,
    disk
  ),
  quietView: define(
    'quietView',
    'Chat Quiet View choice',
    'packages/gx-chat-core/src/composer/storage.rs',
    'ghostex.sessionChat.quietView.',
    binary,
    disk
  ),
  viewSync: define(
    'viewSync',
    'When each chat view choice was made, kept with the computer',
    'packages/gx-chat-core/src/transcript/view_sync.rs',
    'ghostex.sessionChat.viewSync.',
    textCodec,
    disk
  ),
  tasksCollapsed: define(
    'tasksCollapsed',
    'Chat task panel',
    'packages/gx-chat-core/src/extras/panels.rs',
    'ghostex.chat.agentTasks.collapsed',
    binary
  ),
  threadsCollapsed: define(
    'threadsCollapsed',
    'Chat coordinator threads panel',
    'packages/gx-chat-core/src/extras/coordinator_threads.rs',
    'ghostex.chat.coordinatorThreads.collapsed',
    binary
  ),
  sessionDetailsCollapsed: define(
    'sessionDetailsCollapsed',
    'Session details panel folds',
    'packages/gx-chat-core/src/extras/session_details/state.rs',
    'ghostex.chat.sessionDetails.collapsed',
    textCodec
  ),
  terminalExpanded: define(
    'terminalExpanded',
    'Chat terminal output',
    'retired React chat (deleted 2026-09-25)',
    'ghostex.sessionChat.terminalToolExpanded',
    boolean
  ),
  claudeContext: define(
    'claudeContext',
    'Claude context display',
    'packages/gx-chat-core/src/menus/context/preferences.rs',
    'ghostex.chat.context-details.v1',
    objectCodec
  ),
  codexContext: define(
    'codexContext',
    'Codex context display',
    'packages/gx-chat-core/src/menus/context/preferences.rs',
    'ghostex.chat.context-details.codex.v1',
    objectCodec
  ),
  cursorContext: define(
    'cursorContext',
    'Cursor context display',
    'packages/gx-chat-core/src/menus/context/preferences.rs',
    'ghostex.chat.context-details.cursor.v1',
    objectCodec
  ),
  hermesContext: define(
    'hermesContext',
    'Hermes context display',
    'packages/gx-chat-core/src/menus/context/preferences.rs',
    'ghostex.chat.context-details.hermes.v1',
    objectCodec
  ),
  piContext: define(
    'piContext',
    'Pi context display',
    'packages/gx-chat-core/src/menus/context/preferences.rs',
    'ghostex.chat.context-details.pi.v1',
    objectCodec
  ),
  basicContext: define(
    'basicContext',
    'Other agents context display',
    'packages/gx-chat-core/src/menus/context/preferences.rs',
    'ghostex.chat.context-details.basic.v1',
    objectCodec
  ),
  notices: define(
    'notices',
    'Dismissed chat notices',
    'packages/gx-chat-core/src/questions/drafts.rs',
    'ghostex.sessionChat.noticeDismissed.',
    textCodec,
    disk
  ),
  sessionOptions: define(
    'sessionOptions',
    'Session model options',
    'packages/gx-chat-core/src/menus/option_storage.rs',
    'ghostex.sessionChat.options.',
    objectCodec,
    cache
  ),
  modelFavorites: define(
    'modelFavorites',
    'Starred models in the chat model picker',
    'packages/gx-chat-core/src/menus/picker/favorites.rs',
    'ghostex.model-favorites',
    stringListCodec
  ),
  modelOutbox: define(
    'modelOutbox',
    'Pending model selections',
    'packages/gx-chat-core/src/menus/picker/selection.rs',
    'ghostex.model-selection-outbox.',
    objectCodec,
    protectedDisk
  ),
  retiredQuestions: define(
    'retiredQuestions',
    'Answered question receipts',
    'packages/gx-chat-core/src/questions/drafts.rs',
    'ghostex:async-questions:',
    stringListCodec,
    protectedDisk
  ),
  questionDrafts: define(
    'questionDrafts',
    'Unsent question answers',
    'packages/gx-chat-core/src/questions/drafts.rs',
    'ghostex.sessionChat.questionDraft.',
    objectCodec,
    protectedDisk
  ),
  interactions: define(
    'interactions',
    'Chat display state',
    chat + 'session-chat-interaction-state.tsx',
    'ghostex.session-chat.interactions.v1:',
    objectCodec,
    { ...cache, maxEntries: 100 }
  ),
  composerSelection: define(
    'composerSelection',
    'Parked composer selection',
    'retired React chat (deleted 2026-09-25)',
    'ghostex.sessionChat.composerSelection.',
    objectCodec,
    protectedDisk
  ),
  chatClient: define(
    'chatClient',
    'Chat client identity',
    desktop + 'src/app/gx_chat/storage.rs',
    'ghostex.sessionChat.clientId',
    textCodec,
    { policy: 'protected' }
  ),
  statusLineDefault: define(
    'statusLineDefault',
    'Chat status line default moved',
    desktop + 'src/app/gx_chat/boot.rs',
    'ghostex.chat.statusLineDefault.v1',
    textCodec,
    { policy: 'protected' }
  ),
  unsend: define(
    'unsend',
    'Messages waiting out their Unsend',
    'packages/gx-chat-core/src/composer/unsend.rs',
    'ghostex.sessionChat.unsend.',
    arrayCodec,
    protectedDisk
  ),
  returnedPrompts: define(
    'returnedPrompts',
    'Returned prompt receipts',
    'packages/gx-chat-core/src/composer/storage.rs',
    'ghostex.sessionChat.returnedPrompts.applied',
    stringListCodec,
    { policy: 'protected' }
  ),
  sentHistory: define(
    'sentHistory',
    'Sent prompt history',
    desktop + 'src/app/gx_chat/storage.rs',
    'ghostex.sessionChat.sent.',
    objectCodec,
    { ...cache, maxEntries: 50, maxAgeMs: null, retainedAt: (raw) => Date.parse(JSON.parse(raw).createdAt) }
  ),
  deliveryReceipts: define(
    'deliveryReceipts',
    'Prompt delivery receipts',
    desktop + 'src/app/gx_chat/storage.rs',
    'ghostex.sessionChat.delivered.',
    stringListCodec,
    protectedDisk
  ),
  sessionSentLog: define(
    'sessionSentLog',
    "A chat's sent messages for Up-arrow recall",
    desktop + 'src/app/gx_chat/host_records.rs',
    'ghostex.sessionChat.sentLog.',
    stringListCodec,
    protectedDisk
  ),
  drafts: define(
    'drafts',
    'Unsent chat drafts',
    desktop + 'src/app/gx_chat/storage.rs',
    'ghostex.sessionChat.draft.',
    textCodec,
    protectedDisk
  ),
  recovery: define(
    'recovery',
    'Draft recovery checkpoints',
    desktop + 'src/app/gx_chat/storage.rs',
    'ghostex.sessionChat.recovery.',
    textCodec,
    protectedDisk
  ),
  recoveryDismissed: define(
    'recoveryDismissed',
    'Draft dismissal receipts',
    desktop + 'src/app/gx_chat/storage.rs',
    'ghostex.sessionChat.recoveryDismissed.',
    arrayCodec,
    protectedDisk
  ),
  draftOutbox: define(
    'draftOutbox',
    'Pending draft revisions',
    desktop + 'src/app/gx_chat/storage.rs',
    'ghostex.sessionChat.outbox.',
    objectCodec,
    protectedDisk
  ),
  chatSnapshots: define(
    'chatSnapshots',
    'Recent conversation cache',
    desktop + 'src/app/gx_chat/retained.rs',
    'ghostex.sessionChat.snapshot.',
    objectCodec,
    {
      ...cache,
      maxEntries: 200,
      maxBytes: 32 * MiB,
      maxAgeMs: 7 * day,
      retainedAt: (raw) => Number(JSON.parse(raw).savedAt),
    }
  ),
  workspaceGroups: define(
    'workspaceGroups',
    'Workspace session groups',
    desktop + 'src/app/gx_store/workspace_groups.rs',
    'ghostex-gpui-workspace-session-groups',
    objectCodec,
    { maxEntryBytes: 256 * KiB, maxBytes: 256 * KiB }
  ),
  projectLastSession: define(
    'projectLastSession',
    'Last session per project',
    'packages/gx-core/src/project_activation.rs',
    'ghostex.gpui.project-last-session.v1:',
    textCodec,
    disk
  ),
  closeAfterDone: define(
    'closeAfterDone',
    'Close after done',
    desktop + 'src/app/gx_store/terminal_lifecycle/close_after_done.rs',
    'ghostex-gpui-close-after-done-session-ids',
    stringListCodec
  ),
  remoteOrder: define(
    'remoteOrder',
    'Remote project ordering',
    'packages/client-storage-native/src/storage_catalog.rs',
    'ghostex-gpui-remote-group-order',
    objectCodec
  ),
  remoteRecents: define(
    'remoteRecents',
    'Remote recent projects',
    desktop + 'src/app/gx_store/remote_recent_projects.rs',
    'ghostex-gpui-remote-recent-projects',
    arrayCodec
  ),
  remotePresentations: define(
    'remotePresentations',
    'Remote presentation cache',
    desktop + 'src/app/gx_store/remote_last_seen.rs',
    'ghostex-gpui-remote-last-seen-presentations',
    objectCodec,
    { ...cache, maxEntryBytes: 8 * MiB, maxBytes: 24 * MiB, maxEntries: 32 }
  ),
  nativeSettings: define(
    'nativeSettings',
    'Legacy native settings cache',
    desktop + 'src/shared_settings/service.rs',
    'ghostex-native-settings',
    objectCodec,
    { policy: 'cache', maxAgeMs: null }
  ),
  boardView: define(
    'boardView',
    'Board view preferences',
    'packages/client-storage-native/src/storage_catalog.rs',
    'ghostex-project-board-view',
    objectCodec
  ),
  boardCards: define(
    'boardCards',
    'Board card preferences',
    'packages/client-storage-native/src/storage_catalog.rs',
    'ghostexProjectBoardCardView.v1',
    objectCodec
  ),
  botFeed: define(
    'botFeed',
    'Bot automations feed',
    desktop + 'src/app/native_bot_feed/storage.rs',
    'ghostex.botFeed.v1',
    objectCodec,
    { maxEntryBytes: 256 * KiB, maxBytes: 256 * KiB }
  ),
  settingsOpenForms: define(
    'settingsOpenForms',
    'Settings open dialogs and drafts',
    desktop + 'src/app/window/settings_modal/restore.rs',
    'ghostex.settingsModal.openForms.v1',
    objectCodec
  ),
  docsSide: define(
    'docsSide',
    'Docs sidebar position',
    'packages/client-storage-native/src/storage_catalog.rs',
    'ghostex.manage.sidebarSide',
    enumCodec(['left', 'right'])
  ),
  docsPinned: define(
    'docsPinned',
    'Docs sidebar pin',
    desktop + 'src/app/native_docs/storage.rs',
    'ghostex.manage.sidebarPinned',
    boolean
  ),
  docsFormatting: define(
    'docsFormatting',
    'Docs formatting bar',
    desktop + 'src/app/native_docs/storage.rs',
    'ghostex.manage.formattingBarCollapsed',
    boolean
  ),
  docsWordWrap: define(
    'docsWordWrap',
    'Files view line wrap',
    desktop + 'src/app/native_docs/storage.rs',
    'ghostex.manage.wordWrap',
    boolean
  ),
  docsIndex: define(
    'docsIndex',
    'Docs directory cache',
    'packages/client-storage-native/src/storage_catalog.rs',
    'ghostex-docs-index-v1:',
    objectCodec,
    { ...cache, backend: 'session', maxAgeMs: null, maxEntryBytes: 512 * KiB, maxBytes: MiB, maxEntries: 2 }
  ),
  docsOpenFiles: define(
    'docsOpenFiles',
    'Open documents',
    desktop + 'src/app/native_docs/storage.rs',
    'ghostex.manage.openFiles.',
    stringListCodec,
    disk
  ),
  docsDrafts: define(
    'docsDrafts',
    'Unsaved documents',
    desktop + 'src/app/native_docs/storage.rs',
    'ghostex.manage.drafts.',
    objectCodec,
    { ...protectedDisk, maxEntryBytes: 8 * MiB }
  ),
  docsActiveFile: define(
    'docsActiveFile',
    'Selected document',
    desktop + 'src/app/native_docs/storage.rs',
    'ghostex.manage.activeFile.',
    textCodec,
    disk
  ),
  canvasLastDrawing: define(
    'canvasLastDrawing',
    'The drawing Canvas had open last',
    desktop + 'src/app/canvas/mod.rs',
    'ghostex.canvas.lastDrawing.',
    textCodec,
    disk
  ),
  docsAnnotatedFiles: define(
    'docsAnnotatedFiles',
    'HTML files with Annotate on',
    desktop + 'src/app/native_docs/annotate_storage.rs',
    'ghostex.manage.annotatedFiles.',
    stringListCodec,
    disk
  ),
  docsAnnotateNotes: define(
    'docsAnnotateNotes',
    'Annotate notes on HTML files',
    desktop + 'src/app/native_docs/annotate_storage.rs',
    'ghostex.manage.annotateNotes.',
    objectCodec,
    { ...protectedDisk, maxEntryBytes: 8 * MiB, maxBytes: 64 * MiB, maxEntries: 2_000 }
  ),
  docsAnnotateSettings: define(
    'docsAnnotateSettings',
    'Annotate settings in Files',
    desktop + 'src/app/native_docs/annotate_storage.rs',
    'ghostex.manage.annotateSettings',
    objectCodec
  ),
  visualPageKeptDrafts: define(
    'visualPageKeptDrafts',
    "Live page notes not saved on the page's computer yet",
    desktop + 'src/app/window/visual_page_modal/kept_draft.rs',
    'ghostex.visualPage.keptDraft.',
    objectCodec,
    { ...protectedDisk, maxEntryBytes: 4 * MiB, maxBytes: 32 * MiB, maxEntries: 500, maxAgeMs: 30 * day }
  ),
  reopenOpenReading: define(
    'reopenOpenReading',
    'Live page or Inbox card open in front when Ghostex closed, to reopen at the same spot on next start',
    desktop + 'src/app/reopen_open_reading.rs',
    'ghostex.reopenOpenReading',
    objectCodec,
    { maxEntryBytes: 256 * KiB, maxBytes: 256 * KiB, maxEntries: 4, maxAgeMs: 7 * day }
  ),
  pendingActions: define(
    'pendingActions',
    'Actions on their way to Ghostex (Live page Send and Archive)',
    desktop + 'src/app/pending_actions.rs',
    'ghostex.pendingActions.',
    objectCodec,
    { ...protectedDisk, maxEntryBytes: 4 * MiB, maxBytes: 32 * MiB, maxEntries: 200, maxAgeMs: 30 * day }
  ),
  remoteScreenSound: define(
    'remoteScreenSound',
    'Remote screen sound (on or off, and volume)',
    desktop + 'src/app/window/remote_screen/native_sound_control.rs',
    'ghostex.remoteScreen.sound',
    textCodec
  ),
  commitAgent: define(
    'commitAgent',
    'Commit prompt agent',
    desktop + 'src/app/native_changes_host.rs',
    'ghostex.promptAgent.gitCommit',
    textCodec
  ),
  renameAgent: define(
    'renameAgent',
    'Rename prompt agent',
    desktop + 'src/app/rename_session_modal_lifecycle.rs',
    'ghostex.promptAgent.renameSession',
    textCodec
  ),
  feedbackGithubUser: define(
    'feedbackGithubUser',
    'Feedback GitHub username',
    desktop + 'src/app/window/feedback_modal/state.rs',
    'ghostex.feedback.githubUsername',
    textCodec
  ),
  keepAwake: define(
    'keepAwake',
    'Keep Awake runtime',
    desktop + 'src/app/gx_store/sidebar_ui_storage.rs',
    'ghostex.titlebar.keepAwakeRuntime',
    objectCodec
  ),
  modelCatalog: define(
    'modelCatalog',
    'Agent model catalog',
    'packages/gx-chat-core/src/menus/picker/settle.rs',
    'ghostex.agentModelCatalog.v1',
    objectCodec,
    { ...cache, collection: false, maxEntries: 1 }
  ),
  /**
   * CDXC:Browser 2026-09-16 DECISION:
   * User: Agentation's own storage keys are registered as owned stores and the development guard forwards and meters those writes instead of throwing, so Annotate in the Browser toolbar works on Storybook and on Ghostex's own development pages.
   * Agentation writes these keys itself inside React effects, and the guard's throw unmounted the whole tool before its toolbar appeared.
   * The session-backed singleton is listed before the `agentation-` collection because key lookup takes the first owner.
   * SEE-ALSO: packages/client-storage/adapters/browser.ts, apps/desktop/src/app/helpers/browser.rs.
   */
  agentationToolbar: define(
    'agentationToolbar',
    'Agentation toolbar state',
    desktop + 'src/app/helpers/browser.rs',
    'feedback-toolbar-',
    textCodec,
    { ...collection, external: true, maxEntries: 8, maxEntryBytes: 4 * KiB, maxBytes: 16 * KiB }
  ),
  agentationAnnotations: define(
    'agentationAnnotations',
    'Agentation annotations',
    desktop + 'src/app/helpers/browser.rs',
    'feedback-annotations-',
    textCodec,
    {
      ...collection,
      external: true,
      policy: 'protected',
      maxEntries: 500,
      maxEntryBytes: 64 * KiB,
      maxBytes: 512 * KiB,
    }
  ),
  agentationHidden: define(
    'agentationHidden',
    'Agentation toolbar hidden',
    desktop + 'src/app/helpers/browser.rs',
    'agentation-session-toolbar-hidden',
    enumCodec(['1']),
    { backend: 'session', external: true, maxEntryBytes: KiB, maxBytes: KiB }
  ),
  agentationModes: define(
    'agentationModes',
    'Agentation page modes',
    desktop + 'src/app/helpers/browser.rs',
    'agentation-',
    textCodec,
    { ...collection, external: true, maxEntries: 500, maxEntryBytes: 64 * KiB, maxBytes: 256 * KiB }
  ),
  workGroupBy: define(
    'workGroupBy',
    'Work list grouping',
    desktop + 'views/work/grouping.ts',
    'ghostex.work.groupBy',
    enumCodec(['none', 'status', 'repo', 'project', 'assignee', 'type', 'pullRequest', 'updated'])
  ),
  usageLastAnswer: define(
    'usageLastAnswer',
    "Usage's last figures per computer",
    desktop + 'src/app/window/usage_window/saved.rs',
    'ghostex.usage.lastAnswer.',
    objectCodec,
    { ...cache, maxEntries: 64 }
  ),
} as const);

export type StoreId = keyof typeof storageCatalog;
export const definitions: readonly StoreDefinition[] = Object.values(storageCatalog);
export function owns(definition: StoreDefinition, key: string): boolean {
  return definition.collection ? key.startsWith(definition.key) : key === definition.key;
}
export function definitionForKey(key: string): StoreDefinition | undefined {
  return definitions.find((definition) => owns(definition, key));
}

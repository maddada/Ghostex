/** React for the lab's phone: components mount, run their effects and update as on a phone, and nothing is drawn. */
import { join } from 'node:path';

const PACKAGE = join(process.env.NETLAB_RENDERER!, 'node_modules/react-reconciler');

export function makeRenderer(load: (name: string) => any, failures: string[]): (element: unknown) => void {
  const Reconciler = load(join(PACKAGE, 'index.js'));
  const { DefaultEventPriority } = load(join(PACKAGE, 'constants.js'));
  const nothing = () => undefined;
  const no = () => false;
  const none = () => null;
  let priority = 0;
  const remove = (parent: any, child: any) => parent.children.splice(parent.children.indexOf(child), 1);
  const insert = (parent: any, child: any, before?: any) => {
    if (parent.children.includes(child)) remove(parent, child);
    parent.children.splice(before === undefined ? parent.children.length : parent.children.indexOf(before), 0, child);
  };
  const append = (parent: any, child: any) => insert(parent, child);
  /** A view's methods (measure, focus, scrollToEnd …) are there and do nothing. */
  const view = () =>
    new Proxy({} as any, {
      get: (target, key) =>
        key in target ? target[key] : key === 'then' || typeof key === 'symbol' ? undefined : nothing,
    });
  const { createContainer, updateContainer } = Reconciler({
    rendererPackageName: 'netlab',
    rendererVersion: '1',
    extraDevToolsConfig: null,
    isPrimaryRenderer: true,
    warnsIfNotActing: false,
    supportsMutation: true,
    supportsPersistence: false,
    supportsHydration: false,
    supportsResources: false,
    supportsSingletons: false,
    supportsTestSelectors: false,
    supportsMicrotasks: true,
    scheduleMicrotask: queueMicrotask,
    scheduleTimeout: setTimeout,
    cancelTimeout: clearTimeout,
    noTimeout: -1,
    getRootHostContext: () => ({}),
    getChildHostContext: (context: unknown) => context,
    getPublicInstance: (one: any) => one.view,
    prepareForCommit: none,
    resetAfterCommit: nothing,
    preparePortalMount: nothing,
    createInstance: (type: string, props: any) => ({ type, props, children: [], view: view() }),
    createTextInstance: (text: string) => ({ text, view: null }),
    appendInitialChild: append,
    appendChild: append,
    appendChildToContainer: append,
    insertBefore: insert,
    insertInContainerBefore: insert,
    removeChild: remove,
    removeChildFromContainer: remove,
    clearContainer: (root: any) => {
      root.children = [];
    },
    finalizeInitialChildren: no,
    shouldSetTextContent: no,
    resetTextContent: nothing,
    commitMount: nothing,
    commitTextUpdate: (one: any, _before: string, text: string) => {
      one.text = text;
    },
    commitUpdate: (one: any, _type: string, _before: any, props: any) => {
      one.props = props;
    },
    hideInstance: nothing,
    hideTextInstance: nothing,
    unhideInstance: nothing,
    unhideTextInstance: nothing,
    setCurrentUpdatePriority: (next: number) => {
      priority = next;
    },
    getCurrentUpdatePriority: () => priority,
    resolveUpdatePriority: () => priority || DefaultEventPriority,
    resolveEventType: none,
    resolveEventTimeStamp: () => -1.1,
    shouldAttemptEagerTransition: no,
    trackSchedulerEvent: nothing,
    requestPostPaintCallback: nothing,
    detachDeletedInstance: nothing,
    getInstanceFromNode: none,
    getInstanceFromScope: none,
    prepareScopeUpdate: nothing,
    beforeActiveInstanceBlur: nothing,
    afterActiveInstanceBlur: nothing,
    maySuspendCommit: no,
    maySuspendCommitOnUpdate: no,
    maySuspendCommitInSyncRender: no,
    preloadInstance: () => true,
    getSuspendedCommitReason: none,
    startSuspendingCommit: none,
    suspendInstance: nothing,
    waitForCommitToBeReady: none,
    suspendOnActiveViewTransition: nothing,
    NotPendingTransition: null,
    HostTransitionContext: load('react').createContext(null),
    resetFormInstance: nothing,
    bindToConsole: (method: string, args: unknown[]) => (console as any)[method].bind(console, ...args),
    createViewTransitionInstance: none,
    createFragmentInstance: none,
    updateFragmentInstanceFiber: nothing,
    commitNewChildToFragmentInstance: nothing,
    deleteChildFromFragmentInstance: nothing,
  });
  const report = (kind: string) => (error: any, info: any) => {
    const where = (info?.componentStack ?? '').split('\n').slice(0, 6).join('\n');
    failures.push(`${kind}: ${error?.stack ?? error}\n${where}`);
  };
  const root = createContainer(
    { children: [] },
    1,
    null,
    false,
    null,
    '',
    report('uncaught'),
    report('caught'),
    report('recovered'),
    nothing,
    null
  );
  return (element) => updateContainer(element, root, null, null);
}

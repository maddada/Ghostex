/**
 * Lets a checkout's real phone app run under bun: its own screens, stores and connection code, with stand-ins for
 * React Native, Expo and the packages that only draw. The stand-ins that draw come from the app's own list
 * (apps/mobile/app/test/setup.ts); what connecting and chatting really use is here, in storage.ts and in native.ts.
 */
import { readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';

import { makeAnimated } from './animated';
import { own as bun, timersRun } from './environment';
import { makeNavigation } from './navigation';
import { GhostexNative, setNativeFunction } from './native';
import { makeRenderer } from './renderer';
import { trace } from './requests';
import {
  AsyncStorage,
  Directory,
  EncodingType,
  File,
  FileMode,
  nativeFileSystem,
  Paths,
  SecureStore,
  UploadType,
} from './storage';

const APP = process.env.NETLAB_APP!;
const PAGE = process.env.NETLAB_CHAT_CORE!;

type Exports = Record<string, unknown>;
const modules = new Map<string, () => Exports>();
const loaded = new Map<string, Exports>();
const g = globalThis as any;

/** The app's own list calls bun's test mocks; those only exist in a test run, so they are collected here. */
g.__netlabTest = { mock: { module: (name: string, make: () => Exports) => modules.set(name, make) } };
g.__DEV__ = false;
process.env.EXPO_OS = 'android';
process.env.NODE_ENV = 'production';

/** React Native's WebSocket: headers come as a third argument, and Android's adds the origin (WebSocketModule.kt). */
const sockets = new Set<{ close(): void }>();
let hungUp = false;
/** Every socket of the app is closed with a goodbye, and it gets no new one: nobody is left on this phone. */
export function hangUp(): void {
  hungUp = true;
  for (const socket of sockets) socket.close();
}
g.WebSocket = class extends bun.WebSocket {
  constructor(url: string, protocols?: string | string[], options?: { headers?: Record<string, string> }) {
    // Port 9 takes nobody.
    super(hungUp ? 'ws://127.0.0.1:9/' : url, {
      ...(protocols !== undefined && { protocols }),
      headers: { origin: new bun.URL(url).origin.replace(/^ws/, 'http'), ...options?.headers },
    } as unknown as string[]);
    // For whoever reads phone.log: when a socket was asked for and was there, its first three messages and every large one.
    const { pathname, searchParams } = new bun.URL(url);
    const name = `socket ${searchParams.get('stream') ?? pathname.split('/').at(-1)}`;
    sockets.add(this);
    this.addEventListener('close', () => sockets.delete(this));
    const asked = performance.now();
    const after = () => `after ${Math.round(performance.now() - asked)} ms`;
    let count = 0;
    trace(`${name} opens${searchParams.has('listPosition') ? ', with the list it has' : ''}`);
    this.addEventListener('open', () => trace(`${name} is open ${after()}`));
    this.addEventListener('message', ({ data }) => {
      const size = typeof data === 'string' ? data.length : data.byteLength;
      if (++count <= 3 || size > 20_000) trace(`${name} message ${count} ${after()}: ${size} bytes`);
    });
    this.addEventListener('close', () => trace(`${name} ended ${after()}`));
    // Which chat is followed, up to how many rows, and when it no longer is.
    const real = this.send.bind(this);
    this.send = (data) => {
      const { type, sessionId, limit } =
        typeof data === 'string' && /"(un)?subscribe/.test(data) ? JSON.parse(data) : {};
      if (type !== undefined) trace(`${name} sends ${type} for ${sessionId}${limit ? `, limit ${limit}` : ''}`);
      real(data);
    };
  }
};

/** For whoever reads phone.log: what moves a message between the chat box and the conversation; `returned` hears of text that came back unsent. */
export function traceChatBox(host: any, returned: (text: string) => void): void {
  const box = host.composer;
  for (const name of ['submitted', 'failed', 'received']) {
    const real = box?.[name];
    if (typeof real !== 'function') continue;
    box[name] = (...args: unknown[]) => {
      trace(`chat box: ${name} ${JSON.stringify(args).slice(0, 300)}`);
      if (name === 'failed') returned(String(args[0]));
      return real.apply(box, args);
    };
  }
}

// ---------------------------------------------------------------- the app in front or behind

type StateListener = (state: string) => void;
const stateListeners = new Set<StateListener>();
const AppState = {
  currentState: 'active',
  isAvailable: true,
  addEventListener(event: string, listener: StateListener) {
    if (event !== 'change') return { remove() {} };
    stateListeners.add(listener);
    return { remove: () => void stateListeners.delete(listener) };
  },
};
/**
 * What React Native says to the script's first question. It calls the app "background" until its own part is ready, and
 * on Android that is mostly later than the script's first lines: in 9 of 12 starts of the app of December 2026 on an
 * emulator. So the first answer is "background" and later ones are true; NETLAB_START=active is the other kind of start.
 */
let asked = false;
function stateAtStart(): string {
  const first = !asked;
  asked = true;
  return first && process.env.NETLAB_START !== 'active' ? 'background' : AppState.currentState;
}
export function setAppState(state: 'active' | 'background'): void {
  AppState.currentState = state;
  timersRun(state === 'active');
  for (const listener of [...stateListeners]) listener(state);
}

// ---------------------------------------------------------------- the chat core's hidden page

const pages = new Map<number, Worker>();
let nextTag = 2;

setNativeFunction('postToWebView', (tag: number, script: string) => pages.get(tag)?.postMessage(script));

function webView(React: any) {
  return function WebView(props: any) {
    const latest = React.useRef(props);
    latest.current = props;
    const uri = props.source?.uri as string | undefined;
    React.useEffect(() => {
      if (uri === undefined || !uri.endsWith('.html')) return undefined;
      const tag = nextTag++;
      const worker = new Worker(join(process.env.NETLAB_RENDERER!, 'phone/page.ts'), {
        env: { ...process.env, NETLAB_PAGE: uri },
      } as WorkerOptions);
      pages.set(tag, worker);
      worker.onmessage = ({ data }) => {
        if (data === 'loaded') latest.current.onLoadEnd?.({ nativeEvent: { target: tag } });
        else latest.current.onMessage?.({ nativeEvent: { data } });
      };
      worker.onerror = (error) =>
        latest.current.onError?.({ nativeEvent: { description: String(error.message), code: -1 } });
      return () => {
        pages.delete(tag);
        worker.terminate();
      };
    }, [uri]);
    return null;
  };
}

// ---------------------------------------------------------------- the packages themselves

const noop = () => undefined;
const subscription = () => ({ remove: noop });

function nameModules({ reactNative: drawn, stub }: { reactNative: Exports; stub: any }): void {
  const React = g.require('react');
  const turbo: Exports = {
    AppState: { getConstants: () => ({ initialAppState: stateAtStart() }) },
    ExpoModulesCore: { installModules: noop },
  };
  /** Whatever else the app takes from a package does nothing here. */
  const names = importedNames();
  const open = (own: Exports, name: string): Exports => ({
    ...Object.fromEntries([...(names.get(name) ?? [])].map((one) => [one, stub])),
    ...own,
  });
  const afterDrawing = (run?: any) => {
    const timer = setTimeout(() => (typeof run === 'function' ? run() : run?.gen?.()), 0);
    return { cancel: () => clearTimeout(timer), done: noop, then: (next: any) => Promise.resolve().then(next) };
  };
  const reactNative: Exports = {
    ...drawn,
    AppState,
    Animated: makeAnimated({
      ...(drawn.Animated as object),
      Image: drawn.Image,
      ScrollView: drawn.ScrollView,
      FlatList: drawn.FlatList,
    }),
    AppRegistry: { registerComponent: noop, registerHeadlessTask: noop },
    InteractionManager: { runAfterInteractions: afterDrawing },
    Linking: {
      openURL: async () => true,
      getInitialURL: async () => null,
      addEventListener: subscription,
      canOpenURL: async () => true,
      openSettings: async () => undefined,
    },
    NativeModules: {
      NativeUnimoduleProxy: { modulesConstants: {} },
      I18nManager: { localeIdentifier: 'en_US' },
      SourceCode: { scriptURL: '' },
    },
    TurboModuleRegistry: {
      get: (name: string) => turbo[name] ?? null,
      getEnforcing: (name: string) => turbo[name] ?? stub,
    },
    BackHandler: { addEventListener: subscription, exitApp: noop },
    PixelRatio: {
      get: () => 3,
      getFontScale: () => 1,
      roundToNearestPixel: (value: number) => value,
      getPixelSizeForLayoutSize: (value: number) => value * 3,
    },
    NativeEventEmitter: class {
      addListener = subscription;
      removeAllListeners = noop;
    },
    DeviceEventEmitter: { addListener: subscription, emit: noop, removeAllListeners: noop },
    I18nManager: {
      isRTL: false,
      allowRTL: noop,
      forceRTL: noop,
      getConstants: () => ({ isRTL: false, localeIdentifier: 'en_US' }),
    },
    Platform: {
      ...(drawn.Platform as object),
      constants: { reactNativeVersion: { major: 0, minor: 88, patch: 2 }, Release: '17', Model: 'net lab' },
      isPad: false,
      isTV: false,
    },
    TextInput: Object.assign((props: object) => React.createElement('TextInput', props), {
      State: {
        currentlyFocusedInput: () => null,
        currentlyFocusedField: () => null,
        focusTextInput: noop,
        blurTextInput: noop,
      },
    }),
    Keyboard: {
      addListener: subscription,
      dismiss: noop,
      isVisible: () => false,
      metrics: () => undefined,
      scheduleLayoutAnimation: noop,
      removeAllListeners: noop,
    },
    AccessibilityInfo: {
      addEventListener: subscription,
      announceForAccessibility: noop,
      announceForAccessibilityWithOptions: noop,
      setAccessibilityFocus: noop,
      sendAccessibilityEvent: noop,
      ...Object.fromEntries(
        [
          'isReduceMotionEnabled',
          'isReduceTransparencyEnabled',
          'isScreenReaderEnabled',
          'isBoldTextEnabled',
          'isGrayscaleEnabled',
          'isInvertColorsEnabled',
          'prefersCrossFadeTransitions',
        ].map((name) => [name, async () => false])
      ),
      getRecommendedTimeoutMillis: async (ms: number) => ms,
    },
    Share: { share: async () => ({ action: 'dismissedAction' }) },
    PermissionsAndroid: {
      PERMISSIONS: {},
      RESULTS: {},
      check: async () => false,
      request: async () => 'denied',
      requestMultiple: async () => ({}),
    },
    PanResponder: { create: () => ({ panHandlers: {} }) },
    findNodeHandle: () => null,
    processColor: (color: unknown) => color,
    unstable_batchedUpdates: (run: () => void) => run(),
  };
  const nativeModule = (name: string) => (name === 'GhostexNative' ? GhostexNative : null);
  class NativeModule {
    addListener = subscription;
    removeAllListeners = noop;
  }
  g.expo = {
    modules: { GhostexNative, ExpoSecureStore: SecureStore, FileSystem: nativeFileSystem },
    NativeModule,
    EventEmitter: NativeModule,
    SharedObject: class {},
    SharedRef: class {},
  };
  const page = {
    name: 'chat-core',
    type: 'html',
    hash: 'netlab',
    uri: `file://${PAGE}`,
    localUri: `file://${PAGE}`,
    downloaded: true,
  };
  class Asset {
    constructor(own: object = page) {
      Object.assign(this, page, own);
    }
    static fromModule = () => new Asset();
    static loadAsync = async () => [new Asset()];
    downloadAsync = async () => this;
  }
  const { native, stack } = makeNavigation(React);
  const WebView = webView(React);
  const own: Record<string, Exports> = {
    'react-native': reactNative,
    'react-native-webview': { WebView, default: WebView },
    '@react-native-async-storage/async-storage': { default: AsyncStorage },
    '@react-navigation/native': native,
    '@react-navigation/native-stack': stack,
    '@react-navigation/elements': {
      useHeaderHeight: () => 56,
      HeaderButton: () => null,
      HeaderBackButton: () => null,
      HeaderTitle: () => null,
    },
    'expo-secure-store': SecureStore,
    'expo-file-system': { Directory, File, FileMode, Paths, UploadType, EncodingType },
    'expo-asset': { Asset },
    expo: {
      NativeModule,
      requireNativeModule: (name: string) => nativeModule(name) ?? stub,
      requireOptionalNativeModule: nativeModule,
      requireNativeView: () => () => null,
      registerRootComponent: (App: unknown) => makeRenderer(g.require, failures)(React.createElement(App)),
    },
    'expo-constants': {
      default: {
        expoConfig: { version: '15.1.0', extra: {} },
        manifest: null,
        executionEnvironment: 'standalone',
        deviceName: 'net lab',
        nativeAppVersion: '15.1.0',
      },
      ExecutionEnvironment: { StoreClient: 'storeClient', Standalone: 'standalone', Bare: 'bare' },
    },
    'expo-application': {
      nativeApplicationVersion: '15.1.0',
      nativeBuildVersion: '1',
      applicationId: 'dev.ghostex.lab',
      getInstallationTimeAsync: async () => new Date(0),
    },
    'expo-updates': {
      manifest: {},
      localAssets: {},
      isEnabled: false,
      isEmbeddedLaunch: true,
      channel: null,
      updateId: null,
      runtimeVersion: null,
      createdAt: null,
      useUpdates: () => ({
        isUpdateAvailable: false,
        isUpdatePending: false,
        isChecking: false,
        isDownloading: false,
        currentlyRunning: {},
      }),
      checkForUpdateAsync: async () => ({ isAvailable: false }),
      readLogEntriesAsync: async () => [],
    },
    'expo-notifications': {
      getPermissionsAsync: async () => ({ granted: false, status: 'undetermined', canAskAgain: false }),
      addNotificationResponseReceivedListener: subscription,
      addNotificationReceivedListener: subscription,
      getLastNotificationResponse: () => null,
      getLastNotificationResponseAsync: async () => null,
      setNotificationHandler: noop,
    },
    'expo-task-manager': {
      defineTask: noop,
      isTaskRegisteredAsync: async () => false,
      unregisterTaskAsync: async () => undefined,
      isTaskDefined: () => false,
    },
    'expo-clipboard': {
      getStringAsync: async () => '',
      setStringAsync: async () => true,
      hasStringAsync: async () => false,
      addClipboardListener: subscription,
    },
    'expo-font': { isLoaded: () => true, loadAsync: async () => undefined, useFonts: () => [true, null] },
    'expo-haptics': {
      impactAsync: async () => undefined,
      selectionAsync: async () => undefined,
      notificationAsync: async () => undefined,
    },
    'expo-status-bar': { StatusBar: Object.assign(() => null, { setVerticalBarBehaviorIOS: noop, setStyle: noop }) },
  };
  const drawing = new Map([...modules].map(([name, make]) => [name, make()]));
  for (const name of new Set([...names.keys(), ...drawing.keys(), ...Object.keys(own)])) {
    if (own[name] === undefined && !drawing.has(name)) continue;
    const exports = open({ ...drawing.get(name), ...own[name] }, name);
    modules.set(name, () => exports);
  }
}

/** Every name the app's sources import from each package. */
function importedNames(): Map<string, Set<string>> {
  const names = new Map<string, Set<string>>();
  const folders = ['src', 'modules'].flatMap((folder) =>
    readdirSync(join(APP, folder), { recursive: true, withFileTypes: true })
      .filter(
        (entry) =>
          entry.isFile() && /(?<!\.test)\.tsx?$/u.test(entry.name) && !entry.parentPath.includes('node_modules')
      )
      .map((entry) => join(entry.parentPath, entry.name))
  );
  for (const file of [join(APP, 'App.tsx'), join(APP, 'index.ts'), ...folders]) {
    const source = readFileSync(file, 'utf8');
    const add = (name: string, one: string) => names.set(name, (names.get(name) ?? new Set()).add(one));
    for (const [, list, name] of source.matchAll(
      /(?:import|export)\s+(?:\w+\s*,\s*)?\{([^}]*)\}\s*from\s*'([^'.][^']*)'/gu
    )) {
      for (const one of list!.split(',')) {
        const imported = /^\s*(?!type\s)(\w+)/u.exec(one.replace(/\/\/.*$/gmu, ''))?.[1];
        if (imported !== undefined) add(name!, imported);
      }
    }
    for (const [, space, name] of source.matchAll(/import\s+\*\s+as\s+(\w+)\s+from\s*'([^'.][^']*)'/gu)) {
      for (const [, one] of source.matchAll(new RegExp(`\\b${space}\\.(\\w+)`, 'gu'))) add(name!, one!);
    }
  }
  return names;
}

/** Errors of screens; a run with one is not a result. */
export const failures: string[] = [];

/** Loads the stand-ins; the app itself comes with `startApp`. */
export async function loadApp(): Promise<void> {
  // The lab's own and bun's; what the app leaves unhandled, Hermes' Promise says (phone/environment.ts).
  process.on('unhandledRejection', (error) => console.error('Unhandled:', error));
  g.require = (name: string) => require(name.startsWith('/') ? name : Bun.resolveSync(name, APP));
  Object.defineProperty(g.navigator, 'product', { value: 'ReactNative', configurable: true });
  const react = join(APP, 'node_modules/react');
  Bun.plugin({
    name: 'the phone',
    setup(build) {
      build.onLoad({ filter: /\/test\/setup\.ts$/ }, ({ path }) => ({
        // Its Promise is Hermes' too, but phone/environment.ts has put one there already, and a second would be a stranger to it.
        contents: readFileSync(path, 'utf8')
          .replace(/^import '\.\/appPromise';$/m, '')
          .replace("require('bun:test')", 'globalThis.__netlabTest')
          .replace('Bun.plugin(', '(() => undefined)('),
        loader: 'ts',
      }));
      // Metro gives pictures, fonts, sounds and the chat page to the app as numbers.
      build.onLoad({ filter: /\.(webp|png|jpe?g|gif|ttf|otf|mp3|m4a|wav|md|html)$/ }, () => ({
        exports: { default: 1 },
        loader: 'object',
      }));
      build.onResolve({ filter: /chat-core\.html$/ }, () => ({ path: PAGE }));
      // One React for the app and for the renderer.
      build.onResolve({ filter: /^react$/ }, () => ({ path: join(react, 'index.js') }));
      build.onResolve({ filter: /^react\/(jsx-runtime|jsx-dev-runtime|compiler-runtime)$/ }, ({ path }) => ({
        path: join(react, `${path.slice(6)}.js`),
      }));
    },
  });
  nameModules((await import(join(APP, 'test/setup.ts'))) as { reactNative: Exports; stub: any });
  Bun.plugin({
    name: 'the phone’s packages',
    setup(build) {
      for (const [name, make] of modules) {
        build.module(name, () => {
          const exports = loaded.get(name) ?? make();
          loaded.set(name, exports);
          return { exports, loader: 'object' };
        });
      }
    },
  });
}

/** The packages answered here; the app's bundle leaves them out (bundle.ts). */
export const packages = (): string[] => [...modules.keys()];

/** Runs the app's start file, and gives the lab the few parts it watches. */
export const startApp = () => import(process.env.NETLAB_BUNDLE!);

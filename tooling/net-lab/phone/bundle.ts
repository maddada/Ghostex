/**
 * The three scripts of the lab's phone. `app.js` is the phone app as one script, as Metro ships it, so a start in the lab
 * doesn't pay for compiling 1,500 files; the packages the lab stands in for stay outside, phone/app.ts answers them.
 * `system.js` is what React Native and Expo put into `globalThis` before it, and `phone.js` the lab's own part.
 */
import { existsSync, readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { extname, join } from 'node:path';

import type { BunPlugin } from 'bun';

import { loadApp, packages } from './app';

/** What the lab watches and steers of the app (phone/watch.ts), beside the app's own start file. */
const HANDLES: Record<string, string> = {
  useInventoryStore: 'src/inventory/store',
  useMachinesStore: 'src/machines/store',
  'useTerminalStore, attachSessionKey': 'src/terminal/sessions',
  'acquireRustChatHost, rustChatKey': 'src/chat/rust/host',
  // Older apps don't export all of it.
  '* as chatHosts': 'src/chat/rust/host',
  '* as machineLink': 'src/chat/rust/machine-link',
  wasmCoreBridge: 'src/chat/rust/wasm-core/bridge',
  readPaintedChat: 'src/chat/rust/paintedChat',
  '* as credentials': 'src/machines/credentials',
  '* as route': 'src/machines/easyConnectRoute',
  saveEasyConnectAddresses: 'src/machines/easyConnectDial',
  'saveRegistered, loadRegistered': 'src/machines/easyConnectLinkKeyState',
  deviceKeyPublic: 'src/machines/deviceKey',
  useConnectionHealth: 'src/machines/connectionHealth',
  setUnsendOn: 'src/settingsSync/unsend',
  uploadSessionChatLocalFile: 'src/chat/session-chat-helpers',
  pairingEpoch: 'src/machines/pairingEpoch',
  pairEasyConnect: 'src/machines/pairing',
  readPairingCode: 'src/machines/pairingCodes',
  'GhostexNative as native': 'modules/ghostex-native/src',
};

const app = process.env.NETLAB_APP!;
/** What only newer apps have. */
const newer = Object.fromEntries(
  Object.entries({
    '* as besideAhead': 'src/chat/rust/besideAhead',
    '* as personWaits': 'src/app/personWaits',
  }).filter(([, file]) => existsSync(join(app, `${file}.ts`)))
);
const LAB = process.env.NETLAB_RENDERER!;
const out = process.argv[2]!;
const load = createRequire(join(app, 'node_modules/babel-preset-expo/index.js'));
const babel = load('@babel/core');

/**
 * Hermes runs an async function as a generator under its own `spawnAsync` (phone/environment.ts), and bun would run it
 * with its own Promise, whose steps come in another order. React Native's own files are Flow and go through its preset.
 */
const asHermesRunsIt: BunPlugin = {
  name: 'async functions as Hermes runs them',
  setup(build) {
    const { default: remap } = load('@babel/helper-remap-async-to-generator');
    const asyncFunctions = ({ types }: any) => ({
      visitor: {
        Function(path: any) {
          if (path.node.async && !path.node.generator)
            remap(path, { wrapAsync: types.identifier('__hermesAsync') }, true, true);
        },
      },
    });
    const plugins = [asyncFunctions, load('@babel/plugin-transform-async-generator-functions').default];
    // All but the two entries, which are no files.
    build.onLoad({ filter: /(?<!\/netlab-(?:entry|system))\.[cm]?[jt]sx?$/ }, ({ path }) => {
      const source = readFileSync(path, 'utf8');
      const kind = extname(path).replace(/^\.[cm]?/u, '');
      const loader = (kind === 'js' ? 'jsx' : kind) as 'jsx' | 'ts' | 'tsx';
      const isReactNative = /\/node_modules\/react-native\/.*\.js$/u.test(path);
      if (!isReactNative && !/\basync\b/u.test(source)) return { contents: source, loader };
      const { code } = babel.transformSync(source, {
        filename: path,
        babelrc: false,
        configFile: false,
        compact: false,
        ...(isReactNative
          ? {
              presets: [
                [
                  load('@react-native/babel-preset'),
                  {
                    unstable_transformProfile: 'hermes-stable',
                    disableImportExportTransform: true,
                    enableBabelRuntime: false,
                  },
                ],
              ],
            }
          : {
              plugins,
              parserOpts: {
                allowAwaitOutsideFunction: true,
                plugins: loader === 'jsx' ? ['jsx'] : loader === 'tsx' ? ['typescript', 'jsx'] : ['typescript'],
              },
            }),
      });
      return { contents: code, loader };
    });
  },
};

async function script(name: string, entry: string, more: Partial<Bun.BuildConfig> = {}): Promise<void> {
  const result = await Bun.build({
    entrypoints: [entry],
    outdir: out,
    naming: name,
    target: 'bun',
    format: 'esm',
    sourcemap: 'linked',
    define: { __DEV__: 'false', 'process.env.EXPO_OS': '"android"', 'process.env.NODE_ENV': '"production"' },
    ...more,
    plugins: [...(more.plugins ?? []), asHermesRunsIt],
  });
  if (!result.success) throw new AggregateError(result.logs, `net-lab: ${name} did not bundle`);
}

await loadApp();
{
  const entry = join(app, 'netlab-entry.ts');
  await script('app.js', entry, {
    files: {
      [entry]: [
        `export * as start from './index';`,
        ...Object.entries({ ...HANDLES, ...newer }).map(
          ([names, file]) => `export ${names.startsWith('*') ? names : `{ ${names} }`} from './${file}';`
        ),
      ].join('\n'),
    },
    external: ['react', 'react/jsx-runtime', 'react/compiler-runtime', ...packages()],
    plugins: [
      {
        name: 'pictures, fonts and sounds are numbers in Metro',
        setup(build) {
          // By name only: one of them is not in the repository, and the chat page is built.
          build.onResolve({ filter: /\.(webp|png|jpe?g|gif|ttf|otf|mp3|m4a|wav|md|html)$/ }, ({ path }) => ({
            path,
            namespace: 'asset',
          }));
          build.onLoad({ filter: /.*/, namespace: 'asset' }, () => ({ contents: 'export default 1', loader: 'js' }));
        },
      },
    ],
  });
}
{
  const entry = join(app, 'netlab-system.ts');
  const reactNative = join(app, 'node_modules/react-native');
  const winter = join(app, 'node_modules/expo/src/winter');
  await script('system.js', entry, {
    files: {
      [entry]: [
        `export { AbortController } from '${reactNative}/src/private/webapis/dom/abort-api/AbortController';`,
        `export { AbortSignal_public as AbortSignal } from '${reactNative}/src/private/webapis/dom/abort-api/AbortSignal';`,
        `export { setImmediate, clearImmediate } from '${reactNative}/Libraries/Core/Timers/immediateShim';`,
        `export { Headers, Request, Response } from 'whatwg-fetch';`,
        `export { URL, URLSearchParams } from '${winter}/url';`,
        `export { DOMException } from '${winter}/DOMException';`,
        `export { fetch } from '${winter}/fetch/fetch';`,
      ].join('\n'),
    },
    plugins: [
      {
        name: 'the native half of Expo’s fetch',
        setup(build) {
          build.onLoad({ filter: /\/winter\/fetch\/ExpoFetchModule\.ts$/ }, () => ({
            contents: 'export const ExpoFetchModule = globalThis.__netlabFetch;',
            loader: 'js',
          }));
          // `blob()` of an answer; the app asks for text and bytes only.
          build.onLoad({ filter: /\/winter\/fetch\/createBlob\.ts$/ }, () => ({
            contents:
              'export const isReactNativeBlobGlobal = () => false; export const createReactNativeBlobAsync = undefined;',
            loader: 'js',
          }));
        },
      },
    ],
  });
}
await script('phone.js', join(LAB, 'phone/main.ts'));

/**
 * The phone app as one script, as Metro ships it, so a start in the lab doesn't pay for compiling 1,500 files. The
 * packages the lab stands in for stay outside; phone/app.ts answers them.
 */
import { join } from 'node:path';

import { loadApp, packages } from './app';

/** What the lab watches and steers of the app (phone/watch.ts), beside the app's own start file. */
const HANDLES: Record<string, string> = {
  useInventoryStore: 'src/inventory/store',
  useMachinesStore: 'src/machines/store',
  'useTerminalStore, attachSessionKey': 'src/terminal/sessions',
  'acquireRustChatHost, rustChatKey': 'src/chat/rust/host',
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
  'GhostexNative as native': 'modules/ghostex-native/src',
};

const app = process.env.NETLAB_APP!;
await loadApp();
{
  const entry = join(app, 'netlab-entry.ts');
  const result = await Bun.build({
    entrypoints: [entry],
    files: {
      [entry]: [
        `export * as start from './index';`,
        ...Object.entries(HANDLES).map(([names, file]) => `export ${names.startsWith('*') ? names : `{ ${names} }`} from './${file}';`),
      ].join('\n'),
    },
    outdir: process.argv[2]!,
    naming: 'app.js',
    target: 'bun',
    format: 'esm',
    sourcemap: 'linked',
    external: ['react', 'react/jsx-runtime', 'react/compiler-runtime', ...packages()],
    define: { __DEV__: 'false', 'process.env.EXPO_OS': '"android"', 'process.env.NODE_ENV': '"production"' },
    plugins: [
      {
        name: 'pictures, fonts and sounds are numbers in Metro',
        setup(build) {
          // By name only: one of them is not in the repository, and the chat page is built.
          build.onResolve({ filter: /\.(webp|png|jpe?g|gif|ttf|otf|mp3|m4a|wav|md|html)$/ }, ({ path }) => ({ path, namespace: 'asset' }));
          build.onLoad({ filter: /.*/, namespace: 'asset' }, () => ({ contents: 'export default 1', loader: 'js' }));
        },
      },
    ],
  });
  if (!result.success) throw new AggregateError(result.logs, 'net-lab: the phone app did not bundle');
}
process.exit(0);

/** The hidden WebView of the chat core: the built page's own script in a worker, so it runs beside the app's script. */
import { readFileSync } from 'node:fs';

declare const self: any;
const html = readFileSync(decodeURI(process.env.NETLAB_PAGE!.replace('file://', '')), 'utf8');
self.window = self;
self.document = { addEventListener: () => undefined };
self.ReactNativeWebView = { postMessage: (text: string) => self.postMessage(text) };
const run = (script: string) => (0, eval)(script);
self.onmessage = ({ data }: { data: string }) => run(data);
const listen = self.addEventListener.bind(self);
// The page also listens for react-native-webview's own messages; what arrives here are scripts.
self.addEventListener = (name: string, listener: unknown) => (name === 'message' ? undefined : listen(name, listener));
for (const [, script] of html.matchAll(/<script>([\s\S]*?)<\/script>/gu)) run(script!);
self.postMessage('loaded');

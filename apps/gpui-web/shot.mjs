#!/usr/bin/env node
// Drives the page in headless Chrome over the DevTools protocol (no dependencies): waits in real time so the gxserver WebSocket can deliver, prints the page's console, and saves a screenshot.
// usage: node shot.mjs <out.png> [--wait ms] [--timeout ms] [--size WxH] [--url url] [--click [Control+]x,y]... [--wheel x,y,deltaY] [--type text] [--insert text] [--key Enter] [--shot mid.png]
import { spawn, spawnSync } from 'node:child_process';
import { existsSync, lstatSync, mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { homedir, tmpdir } from 'node:os';
import { basename, dirname, join } from 'node:path';

const args = process.argv.slice(2);
const out = args.shift();
const option = (name, fallback) => {
  const index = args.indexOf(name);
  return index === -1 ? fallback : args[index + 1];
};
const steps = [];
for (let i = 0; i < args.length; i += 2) {
  if (['--click', '--rightclick', '--type', '--insert', '--key', '--pause', '--move', '--eval', '--print', '--pasteimage', '--wheel', '--shot'].includes(args[i])) {
    steps.push([args[i].slice(2), args[i + 1]]);
  }
}
const wait = Number(option('--wait', 4000));
const [width, height] = option('--size', '1280x800').split('x').map(Number);
const url = option('--url', 'http://localhost:4174/');

// Prefer Playwright's chrome-headless-shell (no Dock icon, no macOS MacAppCodeSignClone 2 GB copy,
// and keeps working under memory pressure), then Chrome for Testing, then system Chrome.
function sortedPlaywrightBuilds(cache, prefix) {
  if (!existsSync(cache)) return [];
  const pattern = new RegExp(`^${prefix}-(\\d+)$`);
  return readdirSync(cache)
    .map((name) => {
      const match = pattern.exec(name);
      return match ? { name, rev: Number(match[1]) } : null;
    })
    .filter(Boolean)
    .sort((a, b) => b.rev - a.rev)
    .map((entry) => entry.name);
}

function chromeBinary() {
  if (process.env.SHOT_CHROME) return process.env.SHOT_CHROME;
  if (process.platform === 'win32') {
    const cache = join(process.env.LOCALAPPDATA ?? join(homedir(), 'AppData/Local'), 'ms-playwright');
    for (const build of sortedPlaywrightBuilds(cache, 'chromium_headless_shell')) {
      for (const rel of ['chrome-headless-shell-win64/chrome-headless-shell.exe', 'chrome-win/headless_shell.exe']) {
        const candidate = join(cache, build, rel);
        if (existsSync(candidate)) return candidate;
      }
    }
    for (const build of sortedPlaywrightBuilds(cache, 'chromium')) {
      for (const directory of ['chrome-win64', 'chrome-win']) {
        const candidate = join(cache, build, directory, 'chrome.exe');
        if (existsSync(candidate)) return candidate;
      }
    }
    for (const root of [process.env.PROGRAMFILES, process.env['PROGRAMFILES(X86)'], process.env.LOCALAPPDATA].filter(Boolean)) {
      const candidate = join(root, 'Google/Chrome/Application/chrome.exe');
      if (existsSync(candidate)) return candidate;
    }
    throw new Error('Install Chrome or Playwright Chromium to run GPUI web screenshots.');
  }
  if (process.platform === 'linux') {
    const cache = join(process.env.XDG_CACHE_HOME ?? join(homedir(), '.cache'), 'ms-playwright');
    for (const build of sortedPlaywrightBuilds(cache, 'chromium_headless_shell')) {
      for (const rel of ['chrome-headless-shell-linux64/chrome-headless-shell', 'chrome-linux/headless_shell']) {
        const candidate = join(cache, build, rel);
        if (existsSync(candidate)) return candidate;
      }
    }
    for (const build of sortedPlaywrightBuilds(cache, 'chromium')) {
      for (const rel of ['chrome-linux/chrome', 'chrome-linux64/chrome']) {
        const candidate = join(cache, build, rel);
        if (existsSync(candidate)) return candidate;
      }
    }
    for (const candidate of ['/usr/bin/chromium', '/usr/bin/chromium-browser', '/usr/bin/google-chrome', '/usr/bin/google-chrome-stable']) {
      if (existsSync(candidate)) return candidate;
    }
    throw new Error('Install Chromium, Google Chrome, or Playwright Chromium to run GPUI web screenshots.');
  }
  const cache = join(homedir(), 'Library/Caches/ms-playwright');
  for (const build of sortedPlaywrightBuilds(cache, 'chromium_headless_shell')) {
    for (const rel of [
      'chrome-headless-shell-mac-arm64/chrome-headless-shell',
      'chrome-headless-shell-mac-x64/chrome-headless-shell',
    ]) {
      const candidate = join(cache, build, rel);
      if (existsSync(candidate)) return candidate;
    }
  }
  for (const build of sortedPlaywrightBuilds(cache, 'chromium')) {
    for (const rel of [
      'chrome-mac-arm64/Google Chrome for Testing.app/Contents/MacOS/Google Chrome for Testing',
      'chrome-mac-x64/Google Chrome for Testing.app/Contents/MacOS/Google Chrome for Testing',
    ]) {
      const candidate = join(cache, build, rel);
      if (existsSync(candidate)) return candidate;
    }
  }
  return '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome';
}

// The Vulkan loader driven by `--use-angle=vulkan` would otherwise load every installed driver and open the graphics card. Chrome ships its SwiftShader driver's manifest beside the real binary; the system ones in /usr/bin can be launcher scripts, with the files in /usr/lib/chromium or /opt/google/chrome.
function softwareVulkanEnv(binary) {
  if (process.platform !== 'linux') return process.env;
  const installed = basename(binary).startsWith('google-chrome') ? '/opt/google/chrome' : join('/usr/lib', basename(binary));
  const manifest = [dirname(realpathSync(binary)), installed]
    .map((directory) => join(directory, 'vk_swiftshader_icd.json'))
    .find((candidate) => existsSync(candidate));
  return manifest ? { ...process.env, VK_DRIVER_FILES: manifest, VK_ICD_FILENAMES: manifest } : process.env;
}

// Safely remove abandoned gpui-web-shot-* temp profiles older than 24 h from earlier crashed runs.
function pruneStaleProfiles() {
  const cutoff = Date.now() - 24 * 60 * 60 * 1000;
  try {
    const root = tmpdir();
    for (const name of readdirSync(root)) {
      if (!name.startsWith('gpui-web-shot-')) continue;
      const full = join(root, name);
      try {
        const stat = lstatSync(full);
        if (stat.isDirectory() && stat.mtimeMs < cutoff) {
          rmSync(full, { recursive: true, force: true });
        }
      } catch {}
    }
  } catch {}
}

pruneStaleProfiles();

// CDXC:WebGpui 2026-09-24 WHY: A random port in 9300-9799 could land on Ghostex's own CEF DevTools port (9333-9343); Chrome then failed to bind and this script drove the user's live app instead, loading a Storybook story into the Add Project modal. Chrome picks a free port and reports it in its own profile, so only the Chrome we spawned is reachable.
const binary = chromeBinary();
const isHeadlessShell = basename(binary).toLowerCase().includes('headless');
const profileDir = mkdtempSync(join(tmpdir(), 'gpui-web-shot-'));
// On Linux Chrome draws with the CPU, so it takes a test slot (this waits, before the watchdog starts) and runs at low priority within the slot's limits, which `take` prints. agent-run.sh execs it: this child is Chrome itself.
let limits = [];
if (process.platform === 'linux') {
  const slot = spawnSync(join(import.meta.dirname, '../../tooling/test-slot'), ['take', 'browser', '--pid', String(process.pid)], {
    stdio: ['ignore', 'pipe', 'inherit'],
    encoding: 'utf8',
  });
  if (slot.status !== 0) throw new Error(`No test slot for Chrome: ${slot.error?.message ?? `test-slot ended with ${slot.status ?? slot.signal}`}`);
  limits = slot.stdout.split(/\s+/).filter(Boolean);
}
const [program, ...programArgs] =
  process.platform === 'linux' ? [join(import.meta.dirname, '../../tooling/agent-run.sh'), ...limits, binary] : [binary];
const chrome = spawn(
  program,
  [
    ...programArgs,
    ...(isHeadlessShell ? ['--headless'] : ['--headless=new']),
    // Without these Chrome asks the macOS keychain for its "Chrome Safe Storage" key; where a sandbox blocks the keychain macOS shows a "Keychain Not Found" popup.
    '--use-mock-keychain',
    '--password-store=basic',
    // Prevent macOS Chrome from APFS-cloning its ~2 GB app bundle into /var/folders/.../X.
    ...(process.platform === 'darwin' && !isHeadlessShell ? ['--disable-features=MacAppCodeSignClone'] : []),
    // CDXC:WebGpui 2026-12-05 WHY: Menus, the model picker and dialogs are further canvases, which gpui_web can only open on WebGPU (on WebGL2 they fail with "Window didn't open"). On Linux, headless Chrome with only --enable-unsafe-webgpu draws WebGPU canvases that screenshot black, so WebGPU and the compositor both run on Chrome's bundled SwiftShader Vulkan, with only that driver visible (softwareVulkanEnv): no GPU needed or used. Dropping any of the --enable-features=Vulkan, --use-angle=vulkan or --use-vulkan flags brings the black screenshots back.
    '--enable-unsafe-webgpu',
    ...(process.platform === 'linux'
      ? [
          '--enable-features=Vulkan',
          '--use-angle=vulkan',
          '--use-vulkan=swiftshader',
          '--use-webgpu-adapter=swiftshader',
          '--ignore-gpu-blocklist',
        ]
      : []),
    ...(process.platform === 'darwin' ? ['--use-angle=metal'] : []),
    '--remote-debugging-port=0',
    `--user-data-dir=${profileDir}`,
    `--window-size=${width},${height}`,
    'about:blank',
  ],
  { env: softwareVulkanEnv(binary), stdio: ['ignore', 'ignore', process.env.SHOT_CHROME_LOG ? 'inherit' : 'ignore'], windowsHide: true },
);
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const exited = new Promise((resolve) => {
  if (chrome.exitCode !== null || chrome.signalCode !== null) resolve();
  else chrome.once('exit', resolve);
});
let socket;
let sendFn;
let cleanupPromise;

// Close Chrome cleanly so it releases its temp profile and macOS code-sign clone before exit,
// escalating to SIGTERM then SIGKILL only if it refuses to stop.
async function closeChrome() {
  if (cleanupPromise) return cleanupPromise;
  cleanupPromise = (async () => {
    try {
      if (sendFn && socket && socket.readyState === WebSocket.OPEN) {
        await Promise.race([sendFn('Browser.close').catch(() => {}), sleep(1000)]);
      }
    } catch {}
    try {
      socket?.close();
    } catch {}
    const waitExit = (ms) => Promise.race([exited.then(() => true), sleep(ms).then(() => false)]);
    if (!(await waitExit(2000))) {
      try {
        chrome.kill('SIGTERM');
      } catch {}
      if (!(await waitExit(1000))) {
        try {
          chrome.kill('SIGKILL');
        } catch {}
        await waitExit(1000);
      }
    }
    try {
      rmSync(profileDir, { recursive: true, force: true });
    } catch {}
  })();
  return cleanupPromise;
}

for (const sig of ['SIGINT', 'SIGTERM']) {
  process.once(sig, async () => {
    clearTimeout(watchdog);
    await closeChrome();
    process.exit(sig === 'SIGINT' ? 130 : 143);
  });
}

// A run that stalls (a page that stops answering, a navigation that never commits) would otherwise be killed from outside, skipping the `finally` below and leaving its Chrome and its ~100 MB profile behind. The watchdog ends it from inside.
const watchdog = setTimeout(async () => {
  console.log('[timeout] the run did not finish; Chrome was stopped');
  await closeChrome();
  process.exit(2);
}, Number(option('--timeout', 90000)));

try {
  let target;
  for (let attempt = 0; attempt < 50 && !target; attempt++) {
    await sleep(200);
    try {
      const port = readFileSync(join(profileDir, 'DevToolsActivePort'), 'utf8').split('\n')[0];
      const targets = await (await fetch(`http://127.0.0.1:${port}/json`)).json();
      target = targets.find((entry) => entry.type === 'page');
    } catch {}
  }
  socket = new WebSocket(target.webSocketDebuggerUrl);
  await new Promise((resolve) => (socket.onopen = resolve));
  let nextId = 1;
  const pending = new Map();
  socket.onmessage = ({ data }) => {
    const message = JSON.parse(data);
    if (message.id) pending.get(message.id)?.(message.result);
    if (message.method === 'Runtime.consoleAPICalled') {
      const text = message.params.args.map((arg) => arg.value ?? arg.description ?? '').join(' ');
      console.log(`[${message.params.type}] ${text.slice(0, 600)}`);
    }
    if (message.method === 'Inspector.targetCrashed') console.log('[crash] the page crashed');
    if (message.method === 'Runtime.exceptionThrown') {
      console.log('[exception]', message.params.exceptionDetails.exception?.description?.slice(0, 1200));
    }
  };
  const send = (method, params = {}) =>
    new Promise((resolve) => {
      const id = nextId++;
      pending.set(id, resolve);
      socket.send(JSON.stringify({ id, method, params }));
    });
  sendFn = send;
  socket.onclose = () => console.log('[devtools socket closed]');
  await send('Inspector.enable');
  await send('Runtime.enable');
  await send('Page.enable');
  await send('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: 1, mobile: false });
  await send('Page.navigate', { url });
  await sleep(wait);
  const mouse = (type, x, y, button = 'left', extra = {}) =>
    send('Input.dispatchMouseEvent', { type, x, y, button, clickCount: 1, pointerType: 'mouse', ...extra });
  // CDXC:WebGpui 2026-12-24 WHY: headless Chrome on a busy computer can go half a minute without drawing a frame. The canvas then still has the layout it last drew, so a click on something that appeared since hits nothing, while the screenshot (which forces a frame) shows it there. Taking a one-pixel picture makes the page draw before the press; `requestAnimationFrame` does not, it waits for the same frame.
  const drawFrame = () =>
    send('Page.captureScreenshot', { format: 'jpeg', clip: { x: 0, y: 0, width: 1, height: 1, scale: 1 } });
  // DevTools' own modifier bits.
  const modifierBits = { Alt: 1, Control: 2, Meta: 4, Shift: 8 };
  for (const [kind, value] of steps) {
    if (kind === 'click' || kind === 'rightclick' || kind === 'move') {
      // `Control+x,y`: a click with keys held, with the same modifier bits as `--key`.
      const held = value.split('+');
      const [x, y] = held.pop().split(',').map(Number);
      const modifiers = held.reduce((sum, name) => sum | (modifierBits[name] ?? 0), 0);
      await mouse('mouseMoved', x, y, 'none', { modifiers });
      await sleep(80);
      if (kind !== 'move') {
        await drawFrame();
        const button = kind === 'click' ? 'left' : 'right';
        await mouse('mousePressed', x, y, button, { modifiers });
        await mouse('mouseReleased', x, y, button, { modifiers });
      }
    } else if (kind === 'wheel') {
      // `x,y,deltaY`: one wheel event over the point, for reaching a sidebar row far down the list.
      const [x, y, deltaY] = value.split(',').map(Number);
      await mouse('mouseMoved', x, y, 'none');
      await send('Input.dispatchMouseEvent', { type: 'mouseWheel', x, y, deltaX: 0, deltaY, pointerType: 'mouse' });
    } else if (kind === 'insert') {
      // Text with no key events, the way browser automation and dictation insert it (`Input.insertText`).
      await send('Input.insertText', { text: value });
    } else if (kind === 'type') {
      // Real key events, one per character: the canvas listens for keydown, not for DOM text input.
      for (const character of value) {
        const key = { key: character, text: character, unmodifiedText: character };
        await send('Input.dispatchKeyEvent', { type: 'keyDown', ...key });
        await send('Input.dispatchKeyEvent', { type: 'keyUp', key: character });
      }
    } else if (kind === 'key') {
      // `Control+a` style chords.
      const parts = value.split('+');
      const key = parts.pop();
      const modifiers = parts.reduce((sum, name) => sum | (modifierBits[name] ?? 0), 0);
      // A letter or digit carries its real code (`KeyC`, `Digit1`) and key code, or a chord such as `Meta+c` matches no binding.
      const character = /^[a-z0-9]$/i.test(key) ? key.toUpperCase() : null;
      const event = character
        ? {
            type: 'rawKeyDown',
            key,
            code: /\d/.test(character) ? `Digit${character}` : `Key${character}`,
            windowsVirtualKeyCode: character.charCodeAt(0),
            nativeVirtualKeyCode: character.charCodeAt(0),
          }
        : { type: 'keyDown', key, code: key };
      await send('Input.dispatchKeyEvent', { ...event, modifiers });
      await send('Input.dispatchKeyEvent', { ...event, type: 'keyUp', modifiers });
    } else if (kind === 'eval') {
      await send('Runtime.evaluate', { expression: value, awaitPromise: true });
    } else if (kind === 'print') {
      // Evaluate and print the JSON of the result: `--print "window.gpuiA11y.snapshot()"` dumps the accessibility tree.
      const { result } = await send('Runtime.evaluate', { expression: `JSON.stringify(${value})`, awaitPromise: true, returnByValue: true });
      console.log(result?.value ?? result?.description ?? '');
    } else if (kind === 'pasteimage') {
      // A paste event carrying a small PNG file, fired at the focused element, the way a browser delivers a pasted screenshot.
      const expression = `(() => {
        const png = Uint8Array.from(atob('${value}'), (c) => c.charCodeAt(0));
        const data = new DataTransfer();
        data.items.add(new File([png], 'pasted.png', { type: 'image/png' }));
        const event = new ClipboardEvent('paste', { clipboardData: data, bubbles: true, cancelable: true });
        (document.activeElement ?? document.body).dispatchEvent(event);
      })()`;
      await send('Runtime.evaluate', { expression });
    } else if (kind === 'pause') {
      await sleep(Number(value));
      continue;
    } else if (kind === 'shot') {
      // A screenshot partway through, beside the one taken at the end.
      const { data } = await send('Page.captureScreenshot', { format: 'png' });
      writeFileSync(value, Buffer.from(data, 'base64'));
      console.log(`saved ${value}`);
      continue;
    }
    await sleep(600);
  }
  const { data } = await send('Page.captureScreenshot', { format: 'png' });
  writeFileSync(out, Buffer.from(data, 'base64'));
  console.log(`saved ${out}`);
} finally {
  clearTimeout(watchdog);
  await closeChrome();
}

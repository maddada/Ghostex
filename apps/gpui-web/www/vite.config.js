import { defineConfig } from 'vite';
import { resolve } from 'node:path';
import { createHash } from 'node:crypto';
import { readFileSync, writeFileSync } from 'node:fs';

// CDXC:Collab 2026-11-08 DECISION:
// User (#495, Q1722): the guest page is pinned to each release. The share relay serves this build
// at `/s/<page id>/` (so its files are relative, `base: './'`), and the page checks its own code:
// index.html carries the script's integrity hash (one script: the WebAssembly loader is inlined
// into it), and the script carries the WebAssembly's SHA-256 (main.js `verifiedWasm`). The whole
// build's manifest is what gxserver pins (server/src/collab/page_pin.rs).
function pinnedPage() {
  let outDir = '';
  let wasmHash = '';
  const placeholder = '__GHOSTEX_WASM_SHA256__';
  return {
    name: 'ghostex-pinned-page',
    apply: 'build',
    configResolved(config) {
      outDir = resolve(config.root, config.build.outDir);
    },
    // WHY: the hash goes in before minification. Swapping a placeholder in the finished bundle broke
    // whenever the minifier inlined or folded the constant (W180: "found 0"). The wasm is a prebuilt
    // input copied byte for byte, so its source hash is the published hash; writeBundle re-checks it.
    transform(code, id) {
      if (!id.split('?')[0].endsWith('/src/main.js')) return null;
      if (!code.includes(placeholder)) this.error('main.js lost the WebAssembly hash placeholder');
      wasmHash = createHash('sha256').update(readFileSync(resolve(import.meta.dirname, 'src/wasm/ghostex_gpui_web_bg.wasm'))).digest('hex');
      return { code: code.replaceAll(placeholder, wasmHash), map: null };
    },
    // After every file is written, so nothing Vite does later can change the bytes hashed here.
    writeBundle(_options, bundle) {
      const files = Object.values(bundle);
      const wasm = files.filter((file) => file.fileName.endsWith('.wasm'));
      if (wasm.length !== 1) this.error(`expected one .wasm in the build, found ${wasm.length}`);
      const builtHash = createHash('sha256').update(readFileSync(resolve(outDir, wasm[0].fileName))).digest('hex');
      if (builtHash !== wasmHash) this.error('the built .wasm differs from the one main.js was given the hash of');
      const scripts = files.filter((file) => file.fileName.endsWith('.js'));
      const holders = scripts.filter((script) => readFileSync(resolve(outDir, script.fileName), 'utf8').includes(wasmHash)).length;
      if (holders !== 1) this.error(`expected the WebAssembly hash in one script, found ${holders}`);
      const htmlPath = resolve(outDir, 'index.html');
      let html = readFileSync(htmlPath, 'utf8');
      for (const script of scripts) {
        const integrity = `sha384-${createHash('sha384').update(readFileSync(resolve(outDir, script.fileName))).digest('base64')}`;
        html = html.replace(`src="./${script.fileName}"`, `src="./${script.fileName}" integrity="${integrity}"`);
      }
      if (/<script(?![^>]*integrity)[^>]* src=[^>]*>/.test(html)) this.error('a script in index.html has no integrity hash');
      writeFileSync(htmlPath, html);
    },
  };
}

const repoRoot = resolve(import.meta.dirname, '../../..');

// The page and gxserver are different origins; gxserver already allows loopback origins through CORS, so nothing is proxied except the token bootstrap that `ghostex web` owns.
export default defineConfig({
  root: import.meta.dirname,
  // Same alias as the rest of the repo: `@/` is the repo root.
  resolve: { alias: { '@': repoRoot } },
  server: {
    port: 4174,
    strictPort: true,
    fs: { allow: [repoRoot] },
    proxy: {
      // `ghostex web` only answers its own origin, so the proxied request carries that origin. The page's
      // x-ghostex-web-bootstrap header (the run's key from the `#bootstrap=` link `ghostex web` prints)
      // passes through unchanged; without it the bootstrap is refused.
      '/api/webBootstrap': {
        target: 'http://127.0.0.1:4173',
        changeOrigin: true,
        headers: { origin: 'http://127.0.0.1:4173' },
      },
    },
  },
  base: './',
  plugins: [pinnedPage()],
  build: {
    target: 'esnext',
    outDir: 'dist',
    emptyOutDir: true,
    // One script, so index.html's integrity hash covers the WebAssembly loader too.
    rollupOptions: { output: { inlineDynamicImports: true } },
  },
});

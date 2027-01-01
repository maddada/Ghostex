import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import * as ts from 'typescript/ast';
/**
 * CDXC:Build 2026-12-28 WHY: this check runs under Bun, where TypeScript's simpler `typescript/sync` interface crashes on start (it reads a Node-only stream handle), so it uses the async one.
 */
import { API } from 'typescript/async';

const root = fileURLToPath(new URL('../../', import.meta.url));
const roots = [
  'packages/shared',
  'packages/core-ui',
  'packages/components',
  'packages/client-storage',
  'apps/desktop/sidebar',
  'apps/desktop/views',
  'apps/desktop/src',
  'apps/desktop/native',
  'apps/editor/web',
];
const excluded = new Set([
  'node_modules',
  'bower_components',
  'vendor',
  '.git',
  '.hg',
  '.svn',
  'dist',
  'build',
  'out',
  '.next',
  '.nuxt',
  '.svelte-kit',
  '.astro',
  '.vite',
  '.turbo',
  '.cache',
  '.parcel-cache',
  'coverage',
  '.nyc_output',
  '.pytest_cache',
  '.mypy_cache',
  '.ruff_cache',
  '.tox',
  '.venv',
  'venv',
  'target',
  'DerivedData',
  '.gradle',
  '.idea',
  '.vscode',
  '.dependencies',
]);
const adapters = new Set([
  'packages/client-storage/adapters/browser.ts',
  'packages/client-storage/adapters/database.ts',
]);
// JavaScript that Ghostex injects into third-party pages, where no client-storage handle exists.
// Such a script may write only keys of stores marked `external` in packages/client-storage/catalog.ts.
const externalStoreScripts = new Set(['apps/desktop/src/app/helpers/browser.rs']);
const forbidden = new Set(['localStorage', 'sessionStorage', 'indexedDB', 'webkitIndexedDB', 'mozIndexedDB']);
function* sources(directory) {
  if (!fs.existsSync(directory)) return;
  for (const entry of fs.readdirSync(directory, { withFileTypes: true })) {
    if (excluded.has(entry.name)) continue;
    const file = path.join(directory, entry.name);
    if (entry.isDirectory()) yield* sources(file);
    else if (/\.(?:[cm]?[jt]sx?|rs|mm|m|html)$/.test(entry.name) && !/\.(?:test|generated)\./.test(entry.name))
      yield file;
  }
}
function literal(node) {
  if (ts.isStringLiteralLikeNode(node)) return node.text;
  if (ts.isBinaryExpression(node) && node.operatorToken.kind === ts.SyntaxKind.PlusToken) {
    const left = literal(node.left),
      right = literal(node.right);
    return left !== undefined && right !== undefined ? left + right : undefined;
  }
  return undefined;
}
export async function checkClientStorage() {
  const errors = [];
  // The parser is TypeScript's native compiler running as a child process, so it has to be closed.
  // No `await using` here: the app's page builds load this file under Node 22, which can't parse it.
  const api = new API({ cwd: root });
  try {
    await checkSources(api, errors);
  } finally {
    await api.close();
  }
  if (errors.length) throw new Error(`Unmanaged browser storage access:\n${errors.join('\n')}`);
}
async function checkSources(api, errors) {
  for (const directory of roots)
    for (const file of sources(path.join(root, directory))) {
      const relative = path.relative(root, file).split(path.sep).join('/');
      if (adapters.has(relative) || externalStoreScripts.has(relative)) continue;
      const source = fs.readFileSync(file, 'utf8');
      const report = (offset) =>
        errors.push(
          `${relative}:${source.slice(0, offset).split('\n').length}: use a registered handle from packages/client-storage; direct browser storage is forbidden.`
        );
      if (/\.(?:rs|mm|m|html)$/.test(file)) {
        // Native code can inject JavaScript too. Ignore ordinary prose comments.
        const pattern =
          /\b(?:localStorage|sessionStorage|indexedDB)\s*(?:\.\s*(?:getItem|setItem|removeItem|clear|key|length|open|deleteDatabase)\b|\[)/g;
        for (const match of source.matchAll(pattern))
          if (!/^\s*(?:\/\/|\*|<!--)/.test(source.slice(source.lastIndexOf('\n', match.index) + 1, match.index)))
            report(match.index);
        continue;
      }
      const parsed = await api.createSourceFile(file, source);
      const ast = parsed.sourceFile;
      function visit(node) {
        if (
          ts.isImportDeclaration(node) &&
          ts.isStringLiteral(node.moduleSpecifier) &&
          !relative.startsWith('packages/client-storage/') &&
          /client-storage\/(?:adapters|service|migration|handles|budgets|codecs)/.test(node.moduleSpecifier.text)
        ) {
          errors.push(
            `${relative}: import the public client-storage handle API; adapters and persistence internals are private.`
          );
        }
        if ((ts.isIdentifier(node) && forbidden.has(node.text)) || forbidden.has(literal(node))) {
          report(node.getStart(ast));
          return;
        }
        if (
          ts.isIdentifier(node) &&
          ['Storage', 'IDBFactory'].includes(node.text) &&
          !ts.isTypeReferenceNode(node.parent)
        ) {
          report(node.getStart(ast));
          return;
        }
        node.forEachChild(visit);
      }
      visit(ast);
      await parsed.dispose();
    }
}
if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  await checkClientStorage();
  console.log('Client storage access check passed.');
}

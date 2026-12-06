#!/usr/bin/env node
// Builds the computer's language files: one signed on-demand component per language
// (`language-<code>`), each an archive holding `strings.json` with the lines keyed by short id.
//
// CDXC:Languages 2026-12-03 DECISION:
// The user picked "Each translation keyed by: short id" and "Where the computer language files
// live: components repo (the existing on-demand components repository, signed like
// CEF/code-server)", with "English stays built in". So the readable sources
// (packages/i18n/locales/<code>.json, English to translation) become `{"<8 hex>": "<translation>"}`
// here, where the id is FNV-1a (32 bits) of the English sentence (packages/i18n/src/lib.rs
// `string_id`). A missing or old line falls back to English, and this refuses two sentences that
// share an id. Each file is named by its contents (the component version is 12 hex of its
// SHA-256), so an app update downloads a language again only when its words changed.
//
// Usage: node tooling/i18n/build-language-files.mjs [--out DIR] [--versions] [--github-output]
//   --out DIR        writes DIR/<code>/strings.json, DIR/language-<code>-<version>-any.tar.gz and
//                    its .sha256 sidecar, and DIR/languages.json (default build/languages/out)
//   --versions       prints `<component> <version>` per language and writes nothing
//   --github-output  prints `components=<component>@<version> ...` for $GITHUB_OUTPUT
//   --files-only     writes only DIR/<code>/strings.json (a local build's own copy)
import { createHash } from 'node:crypto';
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { gzipSync } from 'node:zlib';

const root = fileURLToPath(new URL('../..', import.meta.url));
const LOCALES = join(root, 'packages/i18n/locales');
const SOURCE_STRINGS = join(root, 'packages/i18n/source-strings.json');
export const LANGUAGE_CODES = ['id', 'ru', 'zh-CN', 'ja', 'fr', 'de', 'pt-BR', 'es', 'pl', 'tr'];
export const COMPONENT_PREFIX = 'language-';
export const FILE_NAME = 'strings.json';
export const PLATFORM = 'any';

/** FNV-1a (32 bits) over the UTF-8 text, as 8 lowercase hex digits (packages/i18n `string_key`). */
export function stringKey(english) {
  let hash = 0x811c9dc5;
  for (const byte of Buffer.from(english, 'utf8')) {
    hash ^= byte;
    hash = Math.imul(hash, 0x01000193) >>> 0;
  }
  return hash.toString(16).padStart(8, '0');
}

function readJson(path) {
  return JSON.parse(readFileSync(path, 'utf8'));
}

/** Refuses two different sentences with the same short id, across the catalog and every locale. */
export function checkCollisions(sentences) {
  const seen = new Map();
  for (const english of sentences) {
    const key = stringKey(english);
    const other = seen.get(key);
    if (other !== undefined && other !== english) {
      throw new Error(
        `Two sentences share the short id ${key}: ${JSON.stringify(other)} and ${JSON.stringify(english)}. Reword one of them.`
      );
    }
    seen.set(key, english);
  }
  return seen.size;
}

/** One language's `strings.json` text: its translated lines by short id, sorted, compact. */
export function languageFile(locale) {
  const lines = {};
  for (const english of Object.keys(locale).sort()) {
    const translated = typeof locale[english] === 'string' ? locale[english].trim() : '';
    if (translated && translated !== english) lines[stringKey(english)] = translated;
  }
  const sorted = Object.fromEntries(Object.entries(lines).sort(([a], [b]) => a.localeCompare(b)));
  return `${JSON.stringify(sorted)}\n`;
}

export function fileVersion(text) {
  return createHash('sha256').update(text).digest('hex').slice(0, 12);
}

/** A one-file ustar archive with fixed owner, mode and time, so the same file gives the same bytes. */
function tarOneFile(name, contents) {
  const header = Buffer.alloc(512, 0);
  const write = (text, offset, length) => header.write(text, offset, length, 'ascii');
  const octal = (value, length) => `${value.toString(8).padStart(length - 1, '0')}\0`;
  write(name, 0, 100);
  write(octal(0o644, 8), 100, 8);
  write(octal(0, 8), 108, 8);
  write(octal(0, 8), 116, 8);
  write(octal(contents.length, 12), 124, 12);
  write(octal(0, 12), 136, 12);
  write('        ', 148, 8);
  write('0', 156, 1);
  write('ustar\0', 257, 6);
  write('00', 263, 2);
  let sum = 0;
  for (const byte of header) sum += byte;
  write(`${sum.toString(8).padStart(6, '0')}\0 `, 148, 8);
  const padding = Buffer.alloc((512 - (contents.length % 512)) % 512, 0);
  return Buffer.concat([header, contents, padding, Buffer.alloc(1024, 0)]);
}

export function buildLanguages() {
  const catalog = readJson(SOURCE_STRINGS);
  const locales = Object.fromEntries(LANGUAGE_CODES.map((code) => [code, readJson(join(LOCALES, `${code}.json`))]));
  checkCollisions(new Set([...catalog, ...Object.values(locales).flatMap((locale) => Object.keys(locale))]));
  return LANGUAGE_CODES.map((code) => {
    const text = languageFile(locales[code]);
    const version = fileVersion(text);
    const component = `${COMPONENT_PREFIX}${code}`;
    return {
      code,
      component,
      version,
      text,
      lines: Object.keys(JSON.parse(text)).length,
      assetName: `${component}-${version}-${PLATFORM}.tar.gz`,
    };
  });
}

function main(argv) {
  const flag = (name) => argv.includes(name);
  const outIndex = argv.indexOf('--out');
  const out = outIndex >= 0 ? argv[outIndex + 1] : join(root, 'build/languages/out');
  const languages = buildLanguages();
  if (flag('--versions')) {
    for (const language of languages) console.log(`${language.component} ${language.version}`);
    return;
  }
  if (flag('--github-output')) {
    console.log(`components=${languages.map((language) => `${language.component}@${language.version}`).join(' ')}`);
    return;
  }
  const summary = [];
  for (const language of languages) {
    const folder = join(out, language.code);
    mkdirSync(folder, { recursive: true });
    const bytes = Buffer.from(language.text, 'utf8');
    writeFileSync(join(folder, FILE_NAME), bytes);
    const entry = {
      code: language.code,
      component: language.component,
      version: language.version,
      lines: language.lines,
      fileBytes: bytes.length,
    };
    if (!flag('--files-only')) {
      const archive = gzipSync(tarOneFile(FILE_NAME, bytes), { level: 9 });
      writeFileSync(join(out, language.assetName), archive);
      const sha256 = createHash('sha256').update(archive).digest('hex');
      writeFileSync(join(out, `${language.assetName}.sha256`), `${sha256}  ${language.assetName}\n`);
      Object.assign(entry, { assetName: language.assetName, archiveBytes: archive.length, sha256 });
    }
    summary.push(entry);
  }
  writeFileSync(join(out, 'languages.json'), `${JSON.stringify(summary, null, 2)}\n`);
  for (const entry of summary) {
    console.log(
      `${entry.component} ${entry.version}: ${entry.lines} lines, ${entry.fileBytes} bytes${entry.archiveBytes ? `, archive ${entry.archiveBytes} bytes` : ''}`
    );
  }
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  main(process.argv.slice(2));
}

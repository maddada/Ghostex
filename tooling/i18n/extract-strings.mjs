#!/usr/bin/env bun
// Lists the English words the translated surfaces draw, for packages/i18n/locales/*.json.
//
// CDXC:Languages 2026-12-03 WHY:
// The English text names each translation (its short id, packages/i18n/src/lib.rs, is made from
// it; tooling/i18n/build-language-files.mjs builds the downloaded files), so the list is every
// plain string literal in the code that draws a translated surface: Settings, the native modals,
// the sidebar's menus, the work area header, the menu bar and the Settings catalog. Literals with
// `{` (format templates), log and error lines, and lower-case identifiers are left out.
//
// Usage: bun tooling/i18n/extract-strings.mjs            writes packages/i18n/source-strings.json
//        bun tooling/i18n/extract-strings.mjs --missing  says, per language, how many have a translation
import { lstatSync, readdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join, relative } from 'node:path';

const root = new URL('../..', import.meta.url).pathname;
const SOURCES = [
  'apps/desktop/src/app/native_chat/unsend.rs',
  'apps/desktop/src/app/islands',
  'apps/desktop/src/app/sidebar_rail/window_modes.rs',
  'apps/desktop/src/app/window',
  'apps/desktop/src/app/native_sidebar',
  'apps/desktop/src/app/render/workarea_header',
  'apps/desktop/src/app/titlebar',
  'apps/desktop/src/app/helpers/os_cli/main_menus.rs',
  'apps/desktop/src/app/helpers/titlebar',
  'packages/gx-core/src/sidebar_menu',
  'packages/gx-protocol/src/freefall.rs',
  'packages/gx-protocol/src/remote_screen_words.rs',
  'packages/gx-protocol/src/snooze.rs',
  'packages/settings-catalog/src',
];
/** Folders under the sources that hold no drawn words (the Help's Markdown generator). */
const SKIP = ['packages/settings-catalog/src/help'];
/** Drawn words that look like an identifier: the unit after a number box. */
const LOWER_CASE_WORDS = ['seconds'];
/** Each language's own name is never translated (the Language row lists them as they are). */
const NATIVE_NAMES = new Set([
  'English',
  'Bahasa Indonesia',
  'Русский',
  '简体中文',
  '日本語',
  'Français',
  'Deutsch',
  'Português (Brasil)',
  'Español',
  'Polski',
  'Türkçe',
]);
const NOT_UI_LINE =
  /\b(log::|tracing::|eprintln!|println!|anyhow!|bail!|panic!|unreachable!|assert|\.context\(|\.expect\(|telemetry)|#\[/;
const LITERAL = /(?<![A-Za-z0-9_#])"((?:[^"\\\n]|\\.)*)"/g;

function looksLikeUi(text) {
  if (text.length < 2 || !/[A-Za-z]/.test(text)) return false;
  if (text.includes('{') || text.includes('\\')) return false;
  if (!/^[A-Z0-9(•+−…]/u.test(text)) return false;
  if (/^[A-Z0-9_]+$/.test(text) && /_/.test(text)) return false;
  if (/\.svg$|\.png$|::|^https?:|\.rs\b|\.json$|\.md$/.test(text)) return false;
  // A slash in a sentence ("+/− counts", "on/off") is words; one in a single token is a path.
  if (text.includes('/') && !text.includes(' ')) return false;
  if (/^[A-Z][a-z]+[A-Z][A-Za-z]*$/.test(text)) return false;
  if (/^[A-Za-z0-9_.:-]+$/.test(text) && /[_.:]/.test(text)) return false;
  if (NATIVE_NAMES.has(text)) return false;
  return true;
}

function* rustFiles(path) {
  const full = join(root, path);
  const stat = lstatSync(full);
  if (stat.isSymbolicLink()) return;
  if (stat.isFile()) {
    if (path.endsWith('.rs')) yield path;
    return;
  }
  if (SKIP.some((skip) => path === skip || path.startsWith(skip + '/'))) return;
  for (const name of readdirSync(full).sort()) {
    if (name === 'target' || name === 'tests') continue;
    yield* rustFiles(join(path, name));
  }
}

function extract() {
  const found = new Set(LOWER_CASE_WORDS);
  for (const source of SOURCES) {
    for (const file of rustFiles(source)) {
      let text = readFileSync(join(root, file), 'utf8');
      const tests = text.indexOf('#[cfg(test)]');
      if (tests >= 0) text = text.slice(0, tests);
      for (const line of text.split('\n')) {
        const trimmed = line.trim();
        if (trimmed.startsWith('//') || trimmed.startsWith('*') || NOT_UI_LINE.test(line)) continue;
        for (const match of line.matchAll(LITERAL)) {
          if (looksLikeUi(match[1])) found.add(match[1]);
        }
      }
    }
  }
  return [...found].sort((a, b) => (a < b ? -1 : a > b ? 1 : 0));
}

const out = join(root, 'packages/i18n/source-strings.json');
if (process.argv.includes('--missing')) {
  const strings = JSON.parse(readFileSync(out, 'utf8'));
  const dir = join(root, 'packages/i18n/locales');
  for (const name of readdirSync(dir).sort()) {
    const table = JSON.parse(readFileSync(join(dir, name), 'utf8'));
    const done = strings.filter((s) => table[s]).length;
    console.log(`${name}: ${done}/${strings.length} translated`);
  }
} else {
  const strings = extract();
  writeFileSync(out, JSON.stringify(strings, null, 1) + '\n');
  const characters = strings.reduce((n, s) => n + s.length, 0);
  console.log(`${strings.length} strings, ${characters} characters -> ${relative(root, out)}`);
}

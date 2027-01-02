#!/usr/bin/env bun
// Lists the English words the translated surfaces draw, for packages/i18n/locales/*.json.
//
// CDXC:Languages 2026-12-03 WHY:
// The English text names each translation (its short id, packages/i18n/src/lib.rs, is made from
// it; tooling/i18n/build-language-files.mjs builds the downloaded files), so the list is every
// plain string literal in the code that draws a translated surface: Settings, the native modals,
// the sidebar's menus, the work area header, the menu bar and the Settings catalog. Literals with
// `{` (format templates), log and error lines, and lower-case identifiers are left out. A literal
// passed straight to `tr` or `tr_args` is on the list wherever it is in the app, `{name}` places too,
// and so are the sentences gxserver sends finished (packages/i18n/src/sent.rs).
// packages/i18n/keep-english.json holds the listed words that read the same in every language
// (product, theme, font and voice names, keys, sample ids), so `--missing` doesn't count them.
//
// Usage: bun tooling/i18n/extract-strings.mjs            writes packages/i18n/source-strings.json
//        bun tooling/i18n/extract-strings.mjs --missing  says, per language, how many have a translation
import { lstatSync, readdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join, relative } from 'node:path';

const root = new URL('../..', import.meta.url).pathname;
const SOURCES = [
  'apps/desktop/src/app/native_achievements',
  'apps/desktop/src/app/native_chat/unsend.rs',
  'apps/desktop/src/app/native_inbox/page_actions.rs',
  'apps/desktop/src/app/native_inbox/projects_menu.rs',
  'apps/desktop/src/app/native_library',
  'apps/desktop/src/app/native_media_gen/bar.rs',
  'apps/desktop/src/app/gx_air',
  'apps/desktop/src/app/islands',
  'apps/desktop/src/app/window',
  'apps/desktop/src/app/native_sidebar',
  'apps/desktop/src/app/render/workarea_header',
  'apps/desktop/src/app/titlebar',
  'apps/desktop/src/app/helpers/os_cli/main_menus.rs',
  'apps/desktop/src/app/helpers/titlebar',
  'packages/gx-chat-core/src/composer/delivery_card.rs',
  'packages/gx-chat-core/src/composer/delivery_words.rs',
  'packages/gx-chat-core/src/extras/page_menu.rs',
  'packages/gx-chat-core/src/menus/picker/model_menu.rs',
  'packages/gx-chat-core/src/menus/picker/refresh.rs',
  'packages/gx-core/src/background_model.rs',
  'packages/gx-core/src/computer_icons.rs',
  'packages/gx-core/src/confirm_in_place.rs',
  'packages/gx-core/src/outside_apps.rs',
  'packages/gx-core/src/sidebar_menu',
  'packages/gx-core/src/sidebar_rail.rs',
  'packages/gx-core/src/sidebar_rail_off.rs',
  'packages/gx-core/src/sidebar_view/machine_connection.rs',
  'packages/gx-protocol/src/download_failure.rs',
  'packages/gx-protocol/src/freefall.rs',
  'packages/gx-protocol/src/mac_permissions.rs',
  'packages/gx-protocol/src/remote_screen.rs',
  'packages/gx-protocol/src/remote_screen_words.rs',
  'packages/gx-protocol/src/snooze.rs',
  'packages/gx-protocol/src/suggestion_ratings.rs',
  'packages/gx-protocol/src/suggestion_types.rs',
  'packages/settings-catalog/src',
];
/** Where a literal passed straight to `tr` or `tr_args` counts, whatever surface draws it. */
const CALL_SOURCES = ['apps/desktop/src', 'apps/gpui-web/src', 'packages/gx-core/src', 'packages/settings-catalog/src'];
/** The sentences gxserver sends finished, which the app translates where it draws them (`tr_sent`). */
const SENT = 'packages/i18n/src/sent.rs';
/** The Boosts Ghostex brings: Settings > Boosts draws what each does. Their prompts are for agents. */
const BOOSTS = 'packages/gx-chat-core/src/extras/boosts.rs';
/** The Ghostex menu's rows: what each is called and what its tooltip says. Their search words aren't drawn. */
const APP_ROWS = 'packages/gx-core/src/app_lifecycle.rs';
/** Folders under the sources that hold no drawn words (the Help's Markdown generator). */
const SKIP = ['packages/settings-catalog/src/help'];
/** Drawn words that look like an identifier: the unit after a number box, and what an empty field shows. */
const LOWER_CASE_WORDS = ['seconds', 'machine username', 'signed in'];
/** Names written with a small letter, which a drawn sentence may begin with. */
const SMALL_LETTER_NAME = /^(?:macOS [a-z]|gxserver [A-Za-z]|agentbox (?:on|reported) |xAI API key$)/;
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
const TR_CALL = /\btr(?:_args)?\(\s*"((?:[^"\\]|\\.)*)"/g;
const LITERAL = /(?<![A-Za-z0-9_#])"((?:[^"\\\n]|\\.)*)"/g;

function looksLikeUi(text) {
  if (text.length < 2 || !/[A-Za-z]/.test(text)) return false;
  if (text.includes('{') || text.includes('\\')) return false;
  if (!/^[A-Z0-9(•+−…]/u.test(text) && !SMALL_LETTER_NAME.test(text)) return false;
  if (/^[A-Z0-9_]+$/.test(text) && /_/.test(text)) return false;
  if (/\.svg$|\.png$|::|^https?:|\.rs\b|\.json$|\.md$/.test(text)) return false;
  // A slash in a sentence ("+/− counts", "on/off") is words; one in a single token is a path.
  if (text.includes('/') && !text.includes(' ')) return false;
  if (/^[A-Z][a-z]+[A-Z][A-Za-z]*$/.test(text)) return false;
  // "Search..." is a word; "settings.json" is not.
  if (/^[A-Za-z0-9_.:-]+$/.test(text) && /[_.:]/.test(text) && !/^[A-Z][a-z]+\.\.\.$/.test(text)) return false;
  if (/^[0-9a-f]{32,}$/.test(text) || text.endsWith(', monospace')) return false;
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

/** The app-owned part of a file, with literals broken over lines by a trailing `\` joined again. */
function drawnText(file) {
  const text = readFileSync(join(root, file), 'utf8');
  // `#[cfg(all(test, …))]` too, but only at the tests themselves: above a `mod tests;` it stands at
  // the top of the file.
  const tests = text.search(/#\[cfg\(test\)\]|#\[cfg\(all\(test,[^\n]*\)\)\]\nmod \w+ \{/);
  return (tests >= 0 ? text.slice(0, tests) : text).replace(/\\\n\s*/g, '');
}

/** What a Rust literal's escapes stand for: the key is the text the app looks up. */
function unescapeRust(literal) {
  return literal
    .replace(/\\u\{([0-9a-fA-F]+)\}/g, (_, code) => String.fromCodePoint(parseInt(code, 16)))
    .replace(/\\n/g, '\n')
    .replace(/\\(["'\\])/g, '$1');
}

function extract() {
  const found = new Set(LOWER_CASE_WORDS);
  for (const source of SOURCES) {
    for (const file of rustFiles(source)) {
      for (const line of drawnText(file).split('\n')) {
        const trimmed = line.trim();
        if (trimmed.startsWith('//') || trimmed.startsWith('*') || NOT_UI_LINE.test(line)) continue;
        for (const match of line.matchAll(LITERAL)) {
          const words = unescapeRust(match[1]);
          if (looksLikeUi(words)) found.add(words);
        }
      }
    }
  }
  for (const source of CALL_SOURCES) {
    for (const file of rustFiles(source)) {
      const text = drawnText(file).replace(/^\s*\/\/.*$/gm, '');
      for (const match of text.matchAll(TR_CALL)) {
        const words = unescapeRust(match[1]);
        if (/[A-Za-z]{2}/.test(words) && !/^[\w.-]+\.md$/.test(words)) found.add(words);
      }
    }
  }
  // Its two lists: the sentences, and what stands behind one of them.
  for (const [, sent] of drawnText(SENT).matchAll(/const (?:SENT|ADDED)[^=]*= &?\[([\s\S]*?)\n\];/g)) {
    for (const match of sent.matchAll(LITERAL)) found.add(unescapeRust(match[1]));
  }
  for (const [, does] of drawnText(BOOSTS).matchAll(/^\s*description: "((?:[^"\\]|\\.)*)"/gm))
    found.add(unescapeRust(does));
  for (const [, words] of drawnText(APP_ROWS).matchAll(/^\s*(?:title|hint):\s*"((?:[^"\\]|\\.)+)"/gm))
    found.add(unescapeRust(words));
  return [...found].sort((a, b) => (a < b ? -1 : a > b ? 1 : 0));
}

const out = join(root, 'packages/i18n/source-strings.json');
if (process.argv.includes('--missing')) {
  const strings = JSON.parse(readFileSync(out, 'utf8'));
  const keep = new Set(JSON.parse(readFileSync(join(root, 'packages/i18n/keep-english.json'), 'utf8')));
  const dir = join(root, 'packages/i18n/locales');
  for (const name of readdirSync(dir).sort()) {
    const table = JSON.parse(readFileSync(join(dir, name), 'utf8'));
    const done = strings.filter((s) => table[s] || keep.has(s)).length;
    console.log(`${name}: ${done}/${strings.length} translated`);
  }
} else {
  const strings = extract();
  writeFileSync(out, JSON.stringify(strings, null, 1) + '\n');
  const characters = strings.reduce((n, s) => n + s.length, 0);
  console.log(`${strings.length} strings, ${characters} characters -> ${relative(root, out)}`);
}

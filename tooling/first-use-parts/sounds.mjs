#!/usr/bin/env node
// Which of media/sounds a package carries, and which are the `sounds` first-use part.
// Usage: sounds.mjs app <platform> <folder>   puts the package's own there (all of them where the part isn't left out)
//        sounds.mjs names <platform>          the same, as names
//        sounds.mjs part <folder>             puts the part's there
import { copyFileSync, mkdirSync, readdirSync, rmSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

import { leftOut } from './parts.mjs';

const source = join(dirname(fileURLToPath(import.meta.url)), '..', '..', 'media/sounds');

/**
 * Always in the app: the two that no setting picks (copy, not moving), and every sound that is a
 * default (packages/settings-catalog/src/data/defaults.rs) or that an unknown name plays (`gpui_normalize_completion_sound` and
 * `gpui_completion_sound_file_name` in
 * apps/desktop/src/app/helpers/os_cli/native_event_queue.rs), so a computer that never picked a
 * sound has all it can play.
 */
const ALWAYS = ['copy.mp3', 'not-moving.mp3', 'two-tone-1.mp3', 'shamisen.mp3', 'arcade.mp3'];

const [what, ...rest] = process.argv.slice(2);
const folder = what === 'app' ? rest[1] : rest[0];
if (!['app', 'names', 'part'].includes(what) || !folder) {
  throw new Error('usage: sounds.mjs app <platform> <folder> | names <platform> | part <folder>');
}
const all = readdirSync(source).filter((name) => name.endsWith('.mp3'));
const missing = ALWAYS.filter((name) => !all.includes(name));
if (missing.length) throw new Error(`media/sounds has no ${missing.join(', ')}`);
const inPart = (name) => !ALWAYS.includes(name);
const wanted = all.filter((name) => (what === 'part' ? inPart(name) : !leftOut('sounds', rest[0]) || !inPart(name)));
if (what === 'names') {
  console.log(wanted.join('\n'));
  process.exit(0);
}
mkdirSync(folder, { recursive: true });
for (const name of readdirSync(folder)) if (name.endsWith('.mp3') && !wanted.includes(name)) rmSync(join(folder, name));
for (const name of wanted) copyFileSync(join(source, name), join(folder, name));

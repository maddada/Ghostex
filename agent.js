// Like an agent in a terminal: reads single keys, hands the terminal to its editor, then goes on reading. Writes down every key it got
const { spawnSync } = require('child_process'), fs = require('fs');
const [exe, file, keepRaw] = process.argv.slice(2), got = [];
process.stdin.setRawMode(true); process.stdin.on('data', (d) => got.push(JSON.stringify(d.toString())));
process.stdout.write('\x1b[?1004h');
setTimeout(() => {
  process.stdin.pause();
  if (!keepRaw) process.stdin.setRawMode(false);
  const r = spawnSync(exe, ['prompt-editor', file], { stdio: 'inherit' });
  const before = got.length;
  process.stdin.setRawMode(true); process.stdin.resume();
  setTimeout(() => { fs.writeFileSync(file + '.keys', `keys the agent got after the editor: ${got.slice(before).join(' ') || 'none'}`); process.exit(r.status); }, 1500);
}, 500);

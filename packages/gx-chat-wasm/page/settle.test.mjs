// The chat page's own script with a stand-in for the compiled core, which answers what each test lists.
import { readFileSync } from 'node:fs';
import { gzipSync } from 'node:zlib';
import { expect, test } from 'bun:test';

const html = readFileSync(new URL('./chat-core.html', import.meta.url), 'utf8');
const [, script] = /<script>([\s\S]*?)<\/script>/u.exec(html);
const packed = gzipSync(Buffer.from('core')).toString('base64');

/** A page whose core answers an event of a type with `effects[type]`; what the core heard and made is in `log`. */
async function pageWith(effects) {
  const memory = { buffer: new ArrayBuffer(1 << 20) };
  const log = [];
  let top = 8;
  let length = 0;
  const put = (text) => {
    const data = new TextEncoder().encode(text);
    new Uint8Array(memory.buffer).set(data, top);
    [length, top] = [data.length, top + data.length];
    return top - data.length;
  };
  const text = (at, size) => new TextDecoder().decode(new Uint8Array(memory.buffer).slice(at, at + size));
  const exports = {
    memory,
    gx_alloc: (size) => ((top += size), top - size),
    gx_free: () => undefined,
    gx_result_len: () => length,
    gx_core_new: () => 0,
    gx_core_handle(_handle, at, size) {
      const event = JSON.parse(text(at, size));
      log.push(event.value === undefined ? event.type : `${event.type}:${event.value}`);
      return put(JSON.stringify(effects[event.type] ?? []));
    },
    gx_core_frame_changes_at: (_handle, now) => (log.push('frame'), put(JSON.stringify({ revision: 7, now }))),
  };
  const answers = [];
  let ready;
  const started = new Promise((resolve) => (ready = resolve));
  const window = {
    ReactNativeWebView: {
      postMessage(message) {
        const answer = JSON.parse(message);
        if (answer.id === null || answer.id === undefined) ready();
        else answers.push(answer);
      },
    },
    addEventListener: () => undefined,
  };
  const core = { ...WebAssembly, instantiate: async () => ({ instance: { exports }, exports }) };
  new Function('window', 'document', 'WebAssembly', script.replace('__GX_CHAT_CORE_WASM_GZIP_BASE64__', packed))(
    window,
    { addEventListener: () => undefined },
    core,
  );
  await started;
  const ask = (op, args) => {
    window.gxChatCore.receive({ id: answers.length + 1, op, handle: 0, args });
    return answers.at(-1);
  };
  ask('new', []);
  return { ask, log };
}
const events = (...types) => types.map((type) => JSON.stringify({ type }));
const boot = { type: 'readComposerBoot', requestId: 1 };
const unsend = { store: 'unsend', suffix: 'a' };

test('what came along is answered in the page, and the frame after it comes back with the effects', async () => {
  const { ask, log } = await pageWith({
    start: [{ type: 'subscribe' }, boot, { type: 'readRetainedSnapshot' }],
    composerBootRead: [{ type: 'sendRpc' }, { type: 'readStorage', key: unsend }],
  });
  const answer = ask('settle', [
    events('start'),
    '{}',
    {
      readComposerBoot: events('composerBootRead'),
      readRetainedSnapshot: events('retainedSnapshotLoaded'),
      records: { 'unsend\u0000a': 'kept' },
    },
    null,
    5,
  ]);
  expect(log).toEqual(['start', 'composerBootRead', 'retainedSnapshotLoaded', 'storageLoaded:kept', 'frame']);
  expect(answer.result.effects).toEqual([[{ type: 'subscribe' }], [{ type: 'sendRpc' }], [], []]);
  expect(answer.result.frame).toEqual({ revision: 7, now: 5 });
});

test('a read that did not come along goes to the phone, everything after it too, and no frame is made', async () => {
  const { ask, log } = await pageWith({
    start: [boot, { type: 'readRetainedSnapshot' }],
  });
  const answer = ask('settle', [events('start', 'visibility'), '{}', { readRetainedSnapshot: events('late') }, 3, 5]);
  expect(answer.result.effects).toEqual([[boot, { type: 'readRetainedSnapshot' }], []]);
  expect(answer.result.frame).toBeNull();
  expect(log).toEqual(['start', 'visibility']);
});

test('a batch of records is answered only when all of them came along; a record that is not stored is an answer', async () => {
  const keys = [unsend, { store: 'notices', suffix: 'a' }];
  const { ask, log } = await pageWith({ ask: [{ type: 'readStorageBatch', keys }] });
  expect(ask('settle', [events('ask'), '{}', { records: { 'unsend\u0000a': null } }, 3, 5]).result.frame).toBeNull();
  const records = { 'unsend\u0000a': null, 'notices\u0000a': '1' };
  expect(ask('settle', [events('ask'), '{}', { records }, 3, 5]).result.frame).toEqual({ revision: 7, now: 5 });
  expect(log).toEqual(['ask', 'ask', 'storageBatchLoaded', 'frame']);
});

test('a core that keeps asking ends in an error instead of holding the page', async () => {
  const { ask } = await pageWith({ ask: [{ type: 'readStorage', key: unsend }], storageLoaded: [{ type: 'readStorage', key: unsend }] });
  expect(ask('settle', [events('ask'), '{}', { records: { 'unsend\u0000a': '1' } }, 3, 5])).toMatchObject({
    ok: false,
    error: { code: 'unsettled' },
  });
});

test('what comes along behind a message answers the reads that one left open, before its own events', async () => {
  const { ask, log } = await pageWith({
    start: [{ type: 'subscribe' }, boot, { type: 'readRetainedSnapshot' }],
    composerBootRead: [{ type: 'readStorage', key: unsend }],
  });
  const first = ask('settle', [events('start'), '{}', {}, null, 5]).result;
  expect([first.lead, first.left, first.frame]).toEqual([0, 0, null]);
  const stored = {
    readComposerBoot: events('composerBootRead'),
    readRetainedSnapshot: events('retainedSnapshotLoaded'),
    records: { 'unsend\u0000a': 'kept' },
  };
  const second = ask('settle', [events('live'), '{}', stored, null, 6, true]).result;
  expect(log).toEqual(['start', 'composerBootRead', 'retainedSnapshotLoaded', 'live', 'storageLoaded:kept', 'frame']);
  expect([second.lead, second.left]).toEqual([2, 0]);
  expect(second.effects).toEqual([[], [], [], []]);
  expect(second.frame).toEqual({ revision: 7, now: 6 });
});

test('a read that is still open after what came along is counted, and no frame is made', async () => {
  const { ask, log } = await pageWith({
    start: [boot, { type: 'readRetainedSnapshot' }],
    live: [{ type: 'subscribe' }, { type: 'sendRpc' }],
  });
  ask('settle', [events('start'), '{}', {}, null, 5]);
  const second = ask('settle', [events('live'), '{}', { readComposerBoot: events('composerBootRead') }, null, 6, true]).result;
  expect([second.lead, second.left, second.frame]).toEqual([1, 1, null]);
  const third = ask('settle', [[], '{}', { readRetainedSnapshot: events('late') }, null, 7, true]).result;
  expect([third.lead, third.left]).toEqual([1, 0]);
  expect(third.frame).toEqual({ revision: 7, now: 7 });
  expect(log).toEqual(['start', 'composerBootRead', 'live', 'late', 'frame']);
});

test('without the word that it comes along, a message leaves the open reads to the phone', async () => {
  const { ask, log } = await pageWith({ start: [boot] });
  ask('settle', [events('start'), '{}', {}, null, 5]);
  const next = ask('settle', [events('composerBootRead'), '{}', { readComposerBoot: events('twice') }, null, 6]).result;
  expect([next.lead, next.left]).toEqual([0, 0]);
  expect(log).toEqual(['start', 'composerBootRead', 'frame']);
});

test('what the core wrote is never answered with the older value that came along', async () => {
  const write = { type: 'writeStorage', key: unsend, value: 'new', durable: true };
  const batch = { type: 'writeStorageBatch', writes: [{ key: unsend, value: null, durable: true }] };
  const records = { 'unsend\u0000a': 'old' };
  for (const wrote of [write, batch]) {
    const { ask, log } = await pageWith({ start: [wrote], next: [{ type: 'readStorage', key: unsend }] });
    ask('settle', [events('start'), '{}', {}, null, 5]);
    // Sent before the phone had carried out the write, so the old value is still in it.
    const behind = ask('settle', [events('next'), '{}', { records }, null, 6, true]).result;
    expect(behind.effects).toEqual([[{ type: 'readStorage', key: unsend }]]);
    expect(behind.frame).toBeNull();
    expect(log).toEqual(['start', 'frame', 'next']);
  }
  // The same inside one message.
  const { ask, log } = await pageWith({ start: [boot, write], composerBootRead: [{ type: 'readStorage', key: unsend }] });
  ask('settle', [events('start'), '{}', { readComposerBoot: events('composerBootRead'), records }, null, 5]);
  expect(log).toEqual(['start', 'composerBootRead']);
});

test('a frame asked for by itself goes by what was sent too, whatever revision the host names', async () => {
  const { ask, log } = await pageWith({});
  expect(ask('frameAt', [3, 9]).result).toEqual({ revision: 7, now: 9 });
  expect(ask('frameAt', [null, 10]).result).toEqual({ revision: 7, now: 10 });
  expect(log).toEqual(['frame', 'frame']);
});

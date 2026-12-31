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
    gx_core_frame_at: (_handle, last, now) => (log.push('frame'), put(JSON.stringify({ revision: 7, last, now }))),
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
  expect(answer.result.frame).toEqual({ revision: 7, last: -1, now: 5 });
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
  expect(ask('settle', [events('ask'), '{}', { records }, 3, 5]).result.frame).toEqual({ revision: 7, last: 3, now: 5 });
  expect(log).toEqual(['ask', 'ask', 'storageBatchLoaded', 'frame']);
});

test('a core that keeps asking ends in an error instead of holding the page', async () => {
  const { ask } = await pageWith({ ask: [{ type: 'readStorage', key: unsend }], storageLoaded: [{ type: 'readStorage', key: unsend }] });
  expect(ask('settle', [events('ask'), '{}', { records: { 'unsend\u0000a': '1' } }, 3, 5])).toMatchObject({
    ok: false,
    error: { code: 'unsettled' },
  });
});

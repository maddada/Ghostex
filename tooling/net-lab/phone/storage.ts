/**
 * The phone's storage on disk, in place of AsyncStorage, the secure store and expo-file-system, so what the app kept is
 * there again after a cold start of the lab's phone. Reads and writes cost this computer's time, not a phone's,
 * but answer in a later turn, as there.
 */
import {
  closeSync,
  copyFileSync,
  existsSync,
  ftruncateSync,
  mkdirSync,
  openSync,
  readdirSync,
  readFileSync,
  readSync,
  renameSync,
  rmSync,
  statSync,
  writeFileSync,
  writeSync,
} from 'node:fs';
import { basename, dirname, extname, join } from 'node:path';

import { answered } from './environment';

const DATA = process.env.NETLAB_DATA!;

class Values {
  private readonly file: string;
  private values: Record<string, string> = {};
  private saving = false;

  constructor(name: string) {
    this.file = join(DATA, name);
    if (existsSync(this.file)) this.values = JSON.parse(readFileSync(this.file, 'utf8')) as Record<string, string>;
  }

  get(key: string): string | null {
    return this.values[key] ?? null;
  }

  set(key: string, value: string | null): void {
    if (value === null) delete this.values[key];
    else this.values[key] = value;
    if (this.saving) return;
    this.saving = true;
    // Written before the next turn of the loop, so a phone that is killed right after keeps it.
    queueMicrotask(() => {
      this.saving = false;
      writeFileSync(`${this.file}.new`, JSON.stringify(this.values));
      renameSync(`${this.file}.new`, this.file);
    });
  }

  keys(): string[] {
    return Object.keys(this.values);
  }
}

const values = new Values('async-storage.json');
const secrets = new Values('secure-store.json');

export const AsyncStorage = {
  getItem: (key: string) => answered(() => values.get(key)),
  setItem: (key: string, value: string) => answered(() => values.set(key, value)),
  removeItem: (key: string) => answered(() => values.set(key, null)),
  mergeItem: (key: string, value: string) =>
    answered(() => values.set(key, JSON.stringify({ ...JSON.parse(values.get(key) ?? '{}'), ...JSON.parse(value) }))),
  getAllKeys: () => answered(() => values.keys()),
  multiGet: (keys: string[]) => answered(() => keys.map((key) => [key, values.get(key)] as const)),
  multiSet: (pairs: [string, string][]) => answered(() => pairs.forEach(([key, value]) => values.set(key, value))),
  multiRemove: (keys: string[]) => answered(() => keys.forEach((key) => values.set(key, null))),
  clear: () => answered(() => values.keys().forEach((key) => values.set(key, null))),
};

export const SecureStore = {
  AFTER_FIRST_UNLOCK: 0,
  AFTER_FIRST_UNLOCK_THIS_DEVICE_ONLY: 1,
  ALWAYS: 2,
  ALWAYS_THIS_DEVICE_ONLY: 3,
  WHEN_PASSCODE_SET_THIS_DEVICE_ONLY: 4,
  WHEN_UNLOCKED: 5,
  WHEN_UNLOCKED_THIS_DEVICE_ONLY: 6,
  isAvailableAsync: () => answered(() => true),
  canUseBiometricAuthentication: () => false,
  getItem: (key: string) => secrets.get(key),
  setItem: (key: string, value: string) => secrets.set(key, value),
  getItemAsync: (key: string) => answered(() => secrets.get(key)),
  setItemAsync: (key: string, value: string) => answered(() => secrets.set(key, value)),
  deleteItemAsync: (key: string) => answered(() => secrets.set(key, null)),
  /** The native module's own name for `getItem` (src/remote/earlyConnect.ts calls it directly). */
  getValueWithKeySync: (key: string) => secrets.get(key),
};

const path = (uri: string) => (uri.startsWith('file://') ? decodeURI(uri.slice(7)) : uri);
type Place = string | { uri: string };
const joined = (places: Place[]) => {
  const [first, ...rest] = places.map((place) => path(typeof place === 'string' ? place : place.uri));
  return join(first!, ...rest).replace(/(?<=.)\/+$/u, '');
};

class Entry {
  uri: string;
  constructor(...places: Place[]) {
    this.uri = `file://${joined(places)}`;
  }
  get path(): string {
    return path(this.uri).replace(/(?<=.)\/+$/u, '');
  }
  get name(): string {
    return basename(this.path);
  }
  get parentDirectory(): Directory {
    return new Directory(dirname(this.path));
  }
  protected destination(to: Entry): string {
    return to instanceof Directory && to.exists ? join(to.path, this.name) : to.path;
  }
  get modificationTime(): number | null {
    return existsSync(this.path) ? statSync(this.path).mtimeMs : null;
  }
  delete(): void {
    rmSync(this.path, { recursive: true });
  }
  moveSync(to: Entry): void {
    const target = this.destination(to);
    renameSync(this.path, target);
    this.uri = `file://${target}`;
  }
  move(to: Entry): Promise<void> {
    return answered(() => this.moveSync(to));
  }
  rename(name: string): void {
    this.moveSync(new Entry(dirname(this.path), name));
  }
}

export class Directory extends Entry {
  get exists(): boolean {
    return existsSync(this.path) && statSync(this.path).isDirectory();
  }
  create({ idempotent = false, intermediates = false } = {}): void {
    if (this.exists && idempotent) return;
    mkdirSync(this.path, { recursive: intermediates });
  }
  list(): (File | Directory)[] {
    return readdirSync(this.path, { withFileTypes: true }).map((entry) =>
      entry.isDirectory() ? new Directory(this.path, entry.name) : new File(this.path, entry.name)
    );
  }
  createFile(name: string): File {
    const file = new File(this.path, name);
    file.create({ overwrite: true });
    return file;
  }
  createDirectory(name: string): Directory {
    const folder = new Directory(this.path, name);
    folder.create({ idempotent: true, intermediates: true });
    return folder;
  }
}

class Handle {
  offset = 0;
  constructor(
    private readonly descriptor: number,
    private readonly file: string
  ) {}
  get size(): number {
    return statSync(this.file).size;
  }
  readBytes(length: number): Uint8Array {
    const bytes = new Uint8Array(length);
    const read = readSync(this.descriptor, bytes, 0, length, this.offset);
    this.offset += read;
    return bytes.subarray(0, read);
  }
  writeBytes(bytes: Uint8Array): void {
    this.offset += writeSync(this.descriptor, bytes, 0, bytes.length, this.offset);
  }
  close(): void {
    closeSync(this.descriptor);
  }
}

export class File extends Entry {
  get exists(): boolean {
    return existsSync(this.path) && statSync(this.path).isFile();
  }
  get size(): number {
    return this.exists ? statSync(this.path).size : 0;
  }
  get extension(): string {
    return extname(this.path);
  }
  create({ overwrite = false, intermediates = false } = {}): void {
    if (intermediates) mkdirSync(dirname(this.path), { recursive: true });
    if (this.exists && !overwrite) throw new Error(`${this.name} exists already.`);
    writeFileSync(this.path, '');
  }
  textSync(): string {
    return readFileSync(this.path, 'utf8');
  }
  text = (): Promise<string> => answered(() => this.textSync());
  bytesSync(): Uint8Array {
    return new Uint8Array(readFileSync(this.path));
  }
  bytes = (): Promise<Uint8Array> => answered(() => this.bytesSync());
  base64Sync(): string {
    return readFileSync(this.path, 'base64');
  }
  base64 = (): Promise<string> => answered(() => this.base64Sync());
  writeSync(content: string | Uint8Array, options: { append?: boolean; encoding?: string } = {}): void {
    const bytes =
      typeof content === 'string' && options.encoding === 'base64' ? Buffer.from(content, 'base64') : content;
    writeFileSync(this.path, bytes, { flag: options.append === true ? 'a' : 'w' });
  }
  write = this.writeSync;
  copySync(to: Entry): void {
    copyFileSync(this.path, this.destination(to));
  }
  copy(to: Entry): Promise<void> {
    return answered(() => this.copySync(to));
  }
  open(mode?: string): Handle {
    const descriptor = openSync(this.path, mode === 'r' ? 'r' : existsSync(this.path) ? 'r+' : 'w+');
    if (mode === 'wt') ftruncateSync(descriptor);
    return new Handle(descriptor, this.path);
  }
  info(): { exists: boolean; size: number; uri: string; modificationTime: number | null } {
    return { exists: this.exists, size: this.size, uri: this.uri, modificationTime: this.modificationTime };
  }
}

function folder(name: string): Directory {
  const made = new Directory(DATA, name);
  made.create({ idempotent: true, intermediates: true });
  return made;
}

export const Paths = {
  get document() {
    return folder('files');
  },
  get cache() {
    return folder('cache');
  },
  get bundle() {
    return folder('bundle');
  },
  appleSharedContainers: {},
  availableDiskSpace: 64e9,
  totalDiskSpace: 128e9,
  basename,
  dirname,
  extname,
  join: (...places: Place[]) => joined(places),
  info: (uri: string) => ({
    exists: existsSync(path(uri)),
    isDirectory: existsSync(path(uri)) ? statSync(path(uri)).isDirectory() : null,
  }),
};

export const FileMode = { ReadWrite: 'rw', ReadOnly: 'r', WriteOnly: 'w', Append: 'wa', Truncate: 'wt' };
export const EncodingType = { UTF8: 'utf8', Base64: 'base64' };
export const UploadType = { BINARY_CONTENT: 0, MULTIPART: 1 };

/** The native half, which src/remote/earlyConnect.ts calls before the package loads. */
export const nativeFileSystem = {
  documentDirectory: `${Paths.document.uri}/`,
  cacheDirectory: `${Paths.cache.uri}/`,
  FileSystemFile: File,
};

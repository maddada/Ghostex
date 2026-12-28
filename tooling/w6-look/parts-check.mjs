// parts-check.mjs <on-demand-resources.json> <folder with the archives> <app> <platform>   every record: Ghostex's signature, and the archive of the same run against it; and which first-use parts the app still carries
import { createHash } from 'node:crypto';
import { readdirSync, readFileSync, statSync } from 'node:fs';
import { join } from 'node:path';
const root = process.env.REPO || new URL('../..', import.meta.url).pathname;
const { componentSigningStatement, expectedSigningPublicKeyHex, verifyComponentSignature } = await import(join(root, 'tooling/release-gpui/component-signing.mjs'));
const [list, folder, app, platform] = process.argv.slice(2);
const files = (dir) => { try { return readdirSync(dir, { withFileTypes: true }).flatMap((e) => (e.isDirectory() ? files(join(dir, e.name)) : [join(dir, e.name)])); } catch { return []; } };
const archives = new Map(files(folder).map((f) => [f.split('/').pop(), f])), key = expectedSigningPublicKeyHex(), document = JSON.parse(readFileSync(list, 'utf8'));
const parts = JSON.parse(readFileSync(join(root, 'packages/first-use/parts.json'), 'utf8')).parts.filter((p) => p.holds[platform.split('-')[0]] || p.holds.any);
for (const [name, c] of Object.entries(document.components)) {
  const where = c.platforms[platform] ? platform : c.platforms.any ? 'any' : null;
  if (!where) continue;
  const r = c.platforms[where], signed = r.signature && verifyComponentSignature(componentSigningStatement({ name, componentVersion: c.componentVersion, platform: where, assetName: r.assetName, sha256: r.sha256, sizeBytes: r.sizeBytes }), r.signature, key);
  const file = archives.get(r.assetName), same = file && statSync(file).size === r.sizeBytes && createHash('sha256').update(readFileSync(file)).digest('hex') === r.sha256;
  console.log(`${signed && same !== false ? 'PASS' : 'FAIL'}  record ${name}: ${signed ? 'signed by Ghostex' : 'NOT SIGNED'}, ${file ? (same ? 'the archive of this run matches' : 'the archive of this run is ANOTHER one') : 'no archive in this run'}, ${(r.sizeBytes / 1e6).toFixed(1)} MB`);
}
const names = files(app).map((f) => f.slice(app.length));
for (const p of parts) {
  const holds = p.holds[platform.split('-')[0]] || p.holds.any, inside = names.some((f) => f.endsWith(`/${holds}`)), listed = !!document.components[p.name];
  console.log(`${inside !== listed ? 'PASS' : 'FAIL'}  part ${p.name}: ${inside ? 'inside the app' : 'not in the app'}, ${listed ? 'in its list' : 'not in its list'}`);
}

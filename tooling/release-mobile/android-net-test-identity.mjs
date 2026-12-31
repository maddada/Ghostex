// Gives the generated android/ folder the test app's own identity (android-net-test.sh says why).
//
//   node android-net-test-identity.mjs <android folder> <application id>
import { readFileSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

const [folder, applicationId] = process.argv.slice(2);

/** Rewrites one file; a template that no longer matches fails the build instead of giving a wrong app. */
function change(file, edit) {
  const path = join(folder, file);
  const before = readFileSync(path, 'utf8');
  writeFileSync(path, edit(before));
}

function replaceOnce(text, pattern, value, what) {
  if (!pattern.test(text)) throw new Error(`${what} was not found in the generated Android project`);
  return text.replace(pattern, value);
}

change('app/build.gradle', (text) =>
  replaceOnce(text, /applicationId\s+['"][^'"]+['"]/u, `applicationId '${applicationId}'`, 'The application id')
    // Its file names the normal app's package, so the plugin would refuse this one; there is no push here.
    .replace(/^apply plugin: ['"]com\.google\.gms\.google-services['"]\s*$/mu, '')
);
rmSync(join(folder, 'app/google-services.json'), { force: true });

change('app/src/main/res/values/strings.xml', (text) =>
  replaceOnce(text, /(<string name="app_name">)[^<]*/u, '$1Ghostex Net Test', 'The app name')
);

// Only the launcher opens it: links to pair, notification links and shared files stay the normal app's.
change('app/src/main/AndroidManifest.xml', (text) => {
  const kept = text.replace(/\s*<intent-filter\b[^>]*>[\s\S]*?<\/intent-filter>/gu, (filter) =>
    /android\.intent\.action\.(VIEW|SEND|SEND_MULTIPLE)"/u.test(filter) ? '' : filter
  );
  if (!kept.includes('android.intent.category.LAUNCHER')) throw new Error('The launcher entry was not found');
  return kept;
});

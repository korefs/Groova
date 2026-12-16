import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { findRelease, render } from './releases.mjs';

const page = readFileSync(new URL('./index.html', import.meta.url), 'utf8');
function release(n) {
  const files = ['macos-apple-silicon', 'macos-intel', 'windows-x64'].map(os => `groova-0.4.2-party.${n}-${os}.zip`);
  return {
    tag_name: `party-0.4.2-${n}`, prerelease: true, draft: false, published_at: `2026-10-0${n}T12:00:00Z`,
    assets: [...files, 'SHA256SUMS.txt'].map(name => ({ name, state: 'uploaded', size: 21500000 })),
  };
}

test('newest complete public Music Party release, including prereleases', () => {
  const partial = release(4);
  partial.assets[1].state = 'new';
  const latest = findRelease([release(1), partial, { ...release(5), draft: true }, release(3), { ...release(6), tag_name: 'nightly' }]);
  assert.equal(latest.version, '0.4.2-party.3');
  const html = render(page, latest);
  assert.equal(html.match(/releases\/download\/party-0\.4\.2-3\//g).length, 4);
  for (const asset of release(3).assets) assert.ok(html.includes(`/${asset.name}"`));
  assert.match(html, /21,5 MB/);
  assert.doesNotMatch(html, /{{|undefined/);
});

test('Groova packages take over from Party only when all downloads are ready', () => {
  const next = release(5);
  next.tag_name = 'groova-0.1.0';
  for (const asset of next.assets) asset.name = asset.name.replace('groova-0.4.2-party.5', 'Groova-0.1.0');
  const latest = findRelease([release(3), next]);
  assert.equal(latest.version, '0.1.0');
  assert.ok(render(page, latest).includes('https://github.com/korefs/Groova/releases/download/groova-0.1.0/Groova-0.1.0-windows-x64.zip'));
  next.assets.pop();
  assert.equal(findRelease([release(3), next]).tag, 'party-0.4.2-3');
});

test('missing checksum, malformed tag or no data: link to Releases, never guess a URL', () => {
  const incomplete = release(3);
  incomplete.assets.pop();
  assert.equal(findRelease([incomplete, { ...release(1), tag_name: 'party-../a' }]), null);
  const html = render(page, null);
  assert.equal(html.match(/class="download" href="https:\/\/github.com\/korefs\/Groova\/releases"/g).length, 3);
  assert.doesNotMatch(html, /{{|undefined|\/download\//);
});

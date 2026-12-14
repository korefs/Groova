import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { findRelease, render } from './releases.mjs';

const page = readFileSync(new URL('./index.html', import.meta.url), 'utf8');
function release(n) {
  const files = ['macos-apple-silicon', 'macos-intel', 'windows-x64'].map(os => `ytm-rs-0.4.2-party.${n}-${os}.zip`);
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

test('missing checksum, malformed tag or no data: link to Releases, never guess a URL', () => {
  const incomplete = release(3);
  incomplete.assets.pop();
  assert.equal(findRelease([incomplete, { ...release(1), tag_name: 'party-../a' }]), null);
  const html = render(page, null);
  assert.equal(html.match(/class="download" href="https:\/\/github.com\/korefs\/ytm-rs\/releases"/g).length, 3);
  assert.doesNotMatch(html, /{{|undefined|\/download\//);
});

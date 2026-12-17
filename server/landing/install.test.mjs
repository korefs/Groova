import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { render } from './releases.mjs';
import { languages } from './languages.mjs';

const page = readFileSync(new URL('./index.html', import.meta.url), 'utf8');
const files = Object.fromEntries(['windows-x64', 'macos-apple-silicon', 'macos-intel'].map(key => [key, { name: `${key}.zip`, size: 100 }]));

for (const [language, text] of Object.entries(languages)) {
  test(`${language}: guides are enabled only for actual ZIP downloads`, () => {
    const ready = render(page, { tag: 'groova-1.0.0', version: '1.0.0', files }, language);
    assert.equal((ready.match(/\.zip" data-install="mac"/g) || []).length, 2);
    assert.equal((ready.match(/\.zip" data-install="windows"/g) || []).length, 1);
    assert.match(ready, /<a class="download" href="https:\/\/apps\.microsoft\.com\/detail\/9PB4CKN8M5WF">/);
    assert.doesNotMatch(render(page, null, language), /data-install=/);
    assert.ok(ready.includes(`data-language="${language}"`));
    assert.doesNotMatch(ready.match(/<video id="install-video"[^>]+>/)[0], /\bsrc=/);
  });

  for (const platform of ['mac', 'windows']) {
    test(`${language}: ${platform} has one localized instruction per three-second scene`, () => {
      const file = readFileSync(new URL(`./public/music/install-${platform}-${language}.mp4`, import.meta.url));
      // Version 0 movie header: timescale and duration, following version/flags and timestamps.
      const header = file.indexOf('mvhd');
      assert.ok(header > 0 && header < file.indexOf('mdat'));
      assert.equal(file[header + 4], 0);
      const duration = file.readUInt32BE(header + 20) / file.readUInt32BE(header + 16);
      assert.equal(duration, text[`${platform}Steps`].length * 3);
    });
  }
}

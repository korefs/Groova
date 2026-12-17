import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { languages, languageFor } from './languages.mjs';
import { render } from './releases.mjs';

const page = readFileSync(new URL('./index.html', import.meta.url), 'utf8');

test('browser language preferences respect weights, regions and explicit links', () => {
  assert.equal(languageFor('/', 'es-MX, en;q=0.8'), 'es');
  assert.equal(languageFor('/', 'fr, pt;q=0.2, EN-gb;q=0.6'), 'en');
  assert.equal(languageFor('/', 'es;q=0, *'), 'pt');
  assert.equal(languageFor('/', null), 'pt');
  assert.equal(languageFor('/en/', 'pt-BR'), 'en');
  assert.equal(languageFor('/pt', 'en-US'), 'pt');
  assert.equal(languageFor('/es/', 'en-US'), 'es');
  assert.equal(languageFor('/other', 'es'), null);
});

for (const [code, text] of Object.entries(languages)) {
  test(`${code}: on-demand video with native controls`, () => {
    const html = render(page, null, code);
    const player = html.match(/<video\b[^>]*>/)?.[0];
    assert.ok(player);
    assert.match(player, /\bcontrols\b/);
    assert.match(player, /\bplaysinline\b/);
    assert.match(player, /preload="none"/);
    assert.match(player, /poster="\/music\/groova-poster\.webp"/);
    assert.match(player, /src="\/music\/groova\.mp4"/);
    assert.doesNotMatch(html, /\bautoplay\b|as="video"/i);
    assert.ok(html.includes(`id="video-title">${text.video}</h2>`));
    assert.match(player, /aria-labelledby="video-title"/);
  });

  test(`${code}: translated page, help, downloads and fallback`, () => {
    assert.deepEqual(Object.keys(text).sort(), Object.keys(languages.pt).sort());
    const html = render(page, null, code);
    assert.doesNotMatch(html, /{{|undefined/);
    assert.match(html, /href="https:\/\/apps\.microsoft\.com\/detail\/9PB4CKN8M5WF"/);
    assert.ok(html.includes('Microsoft Store'));
    assert.ok(html.includes('x64 · ZIP'));
    for (const value of Object.values(text).flat()) assert.ok(html.includes(value), value);
    assert.ok(html.includes(`<html lang="${text.locale}">`));
    assert.equal(html.match(/aria-current="page"/g).length, 1);
    assert.ok(html.includes(`href="/${code}/" hreflang="${text.locale}" lang="${text.locale}" aria-current="page"`));
    const file = { name: 'Groova-0.2.0-windows-x64.zip', size: 21500000 };
    const ready = render(page, { tag: 'groova-0.2.0', version: '0.2.0', files: { 'windows-x64': file } }, code);
    assert.ok(ready.includes(code === 'en' ? '21.5 MB' : '21,5 MB'));
    assert.ok(ready.includes(`/groova-0.2.0/${file.name}`));
  });
}

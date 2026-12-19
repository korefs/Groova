import { test } from 'node:test';
import assert from 'node:assert/strict';
import worker from './music/worker.mjs';

const song = '/watch?v=JUra-NLMIjg';
const youtube = `https://music.youtube.com${song}`;
const request = (path, headers, method) => worker.fetch(new Request(`https://music.groova.cc${path}`, { headers, method }));

for (const [locale, button] of [['pt-BR', 'Abrir no Groova'], ['es', 'Abrir en Groova'], ['en-US', 'Open in Groova']]) {
  test(`${locale}: desktop offers both links with only the song and timestamp`, async () => {
    const response = request(`${song}&t=90&list=PLabc&next=https://example.com`, { 'Accept-Language': locale });
    assert.equal(response.status, 200);
    assert.equal(response.headers.get('Content-Language'), locale);
    assert.equal(response.headers.get('Referrer-Policy'), 'no-referrer');
    const page = await response.text();
    assert.ok(page.includes(`href="groova://watch?v=JUra-NLMIjg&t=90">${button}</a>`));
    assert.ok(page.includes(`href="${youtube}&t=90"`));
    assert.match(page, /src="\/open.js"/);
    assert.doesNotMatch(page, /example.com|PLabc/);
  });
}

test('mobile goes directly to the same song, ignoring invalid timestamps and redirects', () => {
  for (const agent of ['Android', 'iPhone', 'iPad', 'Macintosh Mobile/15E148']) {
    const response = request(`${song}&t=4294967296&url=https://example.com`, { 'User-Agent': agent });
    assert.equal(response.status, 302);
    assert.equal(response.headers.get('Location'), youtube);
  }
  assert.equal(request(`${song}&t=90`, { 'User-Agent': 'Android' }).headers.get('Location'), `${youtube}&t=90`);
});

test('missing, ambiguous and malformed IDs never launch the app or redirect', async () => {
  for (const path of ['/watch', '/watch?v=', '/watch?v=too-short', '/watch?v=JUra-NLMIj%2F', '/watch?v=%22%3E%3Cscript%3E', `${song}&v=aaaaaaaaaaa`]) {
    const response = request(path, { 'User-Agent': 'Android' });
    assert.equal(response.status, 400);
    assert.equal(response.headers.get('Location'), null);
    assert.doesNotMatch(await response.text(), /groova:\/\/|music.youtube.com|<script/);
  }
});

test('only watch is a song route and HEAD has no body', () => {
  assert.equal(request('/playlist?list=PLabc').status, 404);
  assert.equal(request(song, {}, 'POST').status, 405);
  assert.equal(request(song, {}, 'HEAD').body, null);
});

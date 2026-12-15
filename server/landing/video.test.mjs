import { test } from 'node:test';
import assert from 'node:assert/strict';
import { videoResponse } from './video.mjs';

function video(range, method = 'GET', extra = {}) {
  const headers = range ? { Range: range, ...extra } : extra;
  const request = new Request('https://groova.cc/music/groova.mp4', { method, headers });
  const asset = new Response(method === 'HEAD' ? null : '0123456789', {
    headers: { 'Content-Type': 'video/mp4', 'Content-Length': '10', ETag: '"v1"' },
  });
  return videoResponse(request, asset);
}

test('video: metadata, full playback and stale If-Range', async () => {
  const head = await video('bytes=0-1', 'HEAD');
  assert.equal(head.status, 200);
  assert.equal(head.headers.get('Accept-Ranges'), 'bytes');
  assert.equal(head.headers.get('Content-Length'), '10');
  assert.equal(head.body, null);
  for (const response of [await video(), await video('bytes=1-3', 'GET', { 'If-Range': '"old"' })]) {
    assert.equal(response.status, 200);
    assert.equal(await response.text(), '0123456789');
  }
});

test('video: initial probe, open-ended seek, bounded and suffix ranges', async () => {
  for (const [range, actual, content] of [
    ['0-1', '0-1', '01'], ['0-', '0-9', '0123456789'], ['7-', '7-9', '789'],
    ['3-5', '3-5', '345'], ['8-20', '8-9', '89'], ['-2', '8-9', '89'],
  ]) {
    const response = await video(`bytes=${range}`);
    assert.equal(response.status, 206);
    assert.equal(response.headers.get('Content-Type'), 'video/mp4');
    assert.equal(response.headers.get('Content-Range'), `bytes ${actual}/10`);
    assert.equal(response.headers.get('Content-Length'), String(content.length));
    assert.equal(await response.text(), content);
  }
});

test('video: unsatisfiable ranges report the actual length', async () => {
  for (const range of ['10-', '4-1', '-0']) {
    const response = await video(`bytes=${range}`);
    assert.equal(response.status, 416);
    assert.equal(response.headers.get('Content-Range'), 'bytes */10');
  }
});

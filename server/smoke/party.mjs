// Local-only protocol check. No real catalog requests or user profiles.
import assert from 'node:assert/strict';
import { randomInt } from 'node:crypto';
import { once } from 'node:events';

const alphabet = 'ABCDEFGHJKMNPQRSTUVWXYZ23456789';
const code = Array.from({ length: 6 }, () => alphabet[randomInt(alphabet.length)]).join('');
const base = `ws://127.0.0.1:8787/jam/${code}`;
const sockets = [];
const signal = AbortSignal.timeout(15000);
function connect(query) {
  const ws = new WebSocket(`${base}?${query}`);
  sockets.push(ws);
  ws.frames = [];
  ws.addEventListener('message', e => ws.frames.push(JSON.parse(e.data)));
  ws.post = data => ws.send(JSON.stringify(data));
  ws.take = async predicate => {
    for (;;) {
      const index = ws.frames.findIndex(predicate);
      if (index >= 0) return ws.frames.splice(index, 1)[0];
      assert.notEqual(ws.readyState, WebSocket.CLOSED);
      await once(ws, 'message', { signal });
    }
  };
  return ws;
}
try {
  const host = connect('create=1&name=Host&v=1');
  const welcome = await host.take(m => m.t === 'welcome');
  assert.equal(welcome.browser_party, true);
  host.post({ t: 'party', enabled: true });
  host.post({ t: 'ping', c: 1 });
  await host.take(m => m.t === 'pong');
  const guest = connect('party=1&name=Alex');
  const hello = await host.take(m => m.t === 'party_request' && m.op === 'hello');
  assert.ok(hello.from);
  assert.equal(hello.name, 'Alex');
  const other = connect('party=1&name=Alex');
  const second = await host.take(m => m.t === 'party_request' && m.op === 'hello');
  assert.notEqual(second.from, hello.from);
  guest.post({ t: 'party_request', op: 'search', value: 'sample', from: second.from });
  const search = await host.take(m => m.t === 'party_request' && m.op === 'search');
  assert.equal(search.from, hello.from);
  assert.equal(search.value, 'sample');
  const data = { type: 'results', tracks: [] };
  host.post({ t: 'party_reply', to: hello.from, data });
  assert.deepEqual(await guest.take(m => m.type === 'results'), data);
  const closed = Promise.all([guest, other].map(ws => once(ws, 'close', { signal })));
  host.post({ t: 'party', enabled: false });
  await closed;
  assert.ok(!other.frames.some(m => m.type === 'results'));
  assert.ok(![...guest.frames, ...other.frames].some(m => m.t === 'welcome'));
  host.post({ t: 'end' });
  console.log('Party mode: identity, private replies and disconnection passed.');
} finally {
  for (const ws of sockets) ws.close();
}

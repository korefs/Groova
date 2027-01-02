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
      try {
        await once(ws, 'message', { signal });
      } catch (error) {
        throw new Error(`Missing frame for ${predicate}: ${ws.frames.map(m => m.t ?? m.type).join(', ')}`, { cause: error });
      }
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
  assert.equal(welcome.party_v2, true);
  const desktop = connect('create=0&name=Desktop&v=1');
  const member = await desktop.take(m => m.t === 'welcome');
  const guests = [guest, other];
  const owners = [hello.from, second.from];
  for (let i = 2; i < 16; i++) {
    guests.push(connect(`party=1&pv=2&name=Guest${i}`));
    owners.push((await host.take(m => m.op === 'hello')).from);
  }
  assert.equal(new Set(owners).size, 16);
  const track = { id: 'aaaaaaaaaaa', title: 'Sample', artist: 'Artist', duration: 180 };
  for (const seq of [1, 2]) {
    const queue = owners.map((owner, i) => ({ owner, name: 'Guest', id: `${seq}-${i}`, track }));
    host.post({ t: 'party_state', seq, data: { type: 'state', current: track, playing: false, position: 0, queue } });
    host.post({ t: 'state', queue: [track], by: {}, index: 0, vid: track.id, pos: seq, playing: false });
    assert.equal((await host.take(m => m.t === 'party_ack' && m.seq === seq)).ok, true);
    assert.equal((await desktop.take(m => m.t === 'state')).pos, seq);
    await Promise.all(guests.map(async (ws, i) => {
      const state = await ws.take(m => m.type === 'state');
      assert.deepEqual(state.queue.filter(row => row.mine).map(row => row.id), [`${seq}-${i}`]);
      assert.ok(state.queue.every(row => !('owner' in row)));
      assert.ok(!owners.some(id => JSON.stringify(state).includes(id)));
    }));
  }
  host.post({ t: 'party_state', seq: 3, data: { type: 'tick', position: 2000, playing: true } });
  const tick = await guests[2].take(m => m.type === 'tick');
  assert.equal(tick.position, 2000);
  assert.ok(!('queue' in tick));
  // Exhaust the Party bucket without spending the ordinary Jam bucket.
  for (let seq = 4; seq <= 18; seq++) {
    host.post({ t: 'party_state', seq, data: { type: 'tick', position: seq, playing: true } });
  }
  await host.take(m => m.t === 'party_ack' && m.ok === false);
  host.post({ t: 'tick', vid: track.id, pos: 100, playing: false });
  assert.equal((await desktop.take(m => m.t === 'tick')).pos, 100);
  await new Promise(resolve => setTimeout(resolve, 500));
  host.post({ t: 'party_state', seq: 19, data: { type: 'tick', position: 19, playing: true } });
  assert.equal((await host.take(m => m.t === 'party_ack' && m.seq === 19)).ok, true);
  assert.equal((await guests[2].take(m => m.type === 'tick' && m.position === 19)).position, 19);
  guests[2].post({ t: 'party_request', op: 'mine', value: '1' });
  assert.equal((await host.take(m => m.op === 'mine')).from, owners[2]);
  const closed = Promise.all(guests.map(ws => once(ws, 'close', { signal })));
  host.post({ t: 'party', enabled: false });
  await closed.catch(error => { throw new Error('Guests did not disconnect on disable', { cause: error }); });
  assert.ok(!other.frames.some(m => m.type === 'results'));
  assert.ok(![...guest.frames, ...other.frames].some(m => m.t === 'welcome'));
  host.post({ t: 'party', enabled: true });
  host.post({ t: 'ping', c: 2 });
  await host.take(m => m.t === 'pong' && m.c === 2);
  const last = connect('party=1&pv=2&name=Last');
  const { from: lastOwner } = await host.take(m => m.op === 'hello' && m.name === 'Last');
  // The host can receive hello before the HTTP upgrade reaches the browser.
  if (last.readyState === WebSocket.CONNECTING) await once(last, 'open', { signal });
  host.post({ t: 'party_reply', to: lastOwner, data: { type: 'results', tracks: [] } });
  await last.take(m => m.type === 'results');
  const disconnected = last.take(m => m.type === 'closed');
  host.post({ t: 'transfer', to: member.you });
  await desktop.take(m => m.t === 'members' && m.host === member.you);
  await disconnected.catch(error => {
    throw new Error(`Transfer did not complete: ${JSON.stringify(host.frames.filter(m => m.t === 'error'))}`, { cause: error });
  });
  desktop.post({ t: 'end' });
  console.log('Party mode: identity, private replies and disconnection passed.');
} finally {
  for (const ws of sockets) ws.close();
}

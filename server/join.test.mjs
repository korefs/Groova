import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import vm from 'node:vm';

const html = readFileSync(new URL('./join.html', import.meta.url), 'utf8');
const script = html.match(/<script>([\s\S]*?)<\/script>/)[1];
const submit = { preventDefault() {} };
const track = { id: 'abcdefghijk', title: '<b>Title</b>', artist: 'Artist', duration: 180 };
const state = { type: 'state', current: track, position: 65000, playing: false, queue: [] };

function page(hash = '#abc234', language = 'en', protocol = 'https:') {
  const nodes = {}, sockets = [];
  function element(tag) {
    return {
      tag, children: [], value: '', focus() {}, setAttribute() {},
      append(child) { this.children.push(child); },
      replaceChildren(...children) { this.children = children; },
    };
  }
  for (const [, tag, id, attrs] of html.matchAll(/<(\w+) [^>]*?id="([^"]+)"([^>]*)>/g)) {
    nodes[id] = { ...element(tag), hidden: attrs.includes('hidden') };
  }
  const labels = Array.from(html.matchAll(/data-text="(\w+)">([^<]+)/g),
    ([, text, textContent]) => ({ dataset: { text }, textContent }));
  const get = id => nodes[id];
  const document = {
    documentElement: {}, createElement: element, getElementById: get, querySelectorAll: () => labels,
    querySelector(selector) { return selector.startsWith('#') ? get(selector.slice(1)) : nodes[selector] ??= {}; },
  };
  class WebSocket {
    static OPEN = 1;
    readyState = 1;
    sent = [];
    constructor(url) { this.url = url; sockets.push(this); }
    send(data) { this.sent.push(JSON.parse(data)); }
    receive(data) { this.onmessage({ data: JSON.stringify(data) }); }
    close() { this.closed = true; }
  }
  vm.runInNewContext(script, {
    location: { hash, protocol, host: 'relay.example:8787' }, navigator: { language }, document,
    WebSocket, window: { addEventListener() {} }, self: {},
    setTimeout() {}, clearTimeout() {}, setInterval() {}, clearInterval() {},
  });
  function join() {
    nodes.guest.value = ' Ana & Jo ';
    nodes.join.onsubmit(submit);
    return sockets.at(-1);
  }
  return { nodes, sockets, labels, join };
}

test('opening a valid invitation does not connect; invalid codes never join', () => {
  const { nodes, sockets, join } = page();
  assert.equal(sockets.length, 0);
  assert.equal(nodes['[data-text="open"]'].href, 'groova://jam/ABC234?server=wss%3A%2F%2Frelay.example%3A8787');
  assert.equal(join().url, 'wss://relay.example:8787/jam/ABC234?party=1&name=Ana%20%26%20Jo');
  join();
  assert.equal(sockets.length, 1);
  assert.equal(page('#ABC23I').join(), undefined);
  assert.match(page('#ABC234', 'en', 'http:').join().url, /^ws:\/\//);
});

test('guest sends only queries, result IDs and owned occurrence IDs', () => {
  const { nodes, join } = page();
  const socket = join();
  socket.receive(state);
  assert.equal(nodes.party.hidden, false);
  assert.equal(nodes.clock.textContent, 'Paused  1:05 / 3:00');
  nodes.query.value = ' song ';
  nodes.search.onsubmit(submit);
  socket.receive({ type: 'results', tracks: [track] });
  const [result] = nodes.results.children;
  assert.equal(result.children[1].textContent, track.title);
  result.children.at(-1).onclick();
  socket.receive({ ...state, queue: [false, true].map(mine => ({ track, mine, name: 'Ana', id: String(mine) })) });
  const [other, mine] = nodes.queue.children;
  assert.equal(other.children.some(el => el.tag === 'button'), false);
  mine.children.at(-1).onclick();
  assert.deepEqual(socket.sent, [
    { t: 'party_request', op: 'search', value: 'song' },
    { t: 'party_request', op: 'add', value: track.id },
    { t: 'party_request', op: 'remove', value: 'true' },
  ]);
  socket.receive({ type: 'error', message: 'Limit reached' });
  assert.equal(nodes.notice.textContent, 'Limit reached');
  socket.onclose();
  assert.equal(nodes.party.hidden, true);
  assert.equal(nodes.invite.hidden, false);
  const next = join();
  socket.receive(state);
  assert.equal(nodes.party.hidden, true);
  next.receive({ ...state, current: null });
  nodes.leave.onclick();
  assert.equal(next.closed, true);
});

for (const language of ['en', 'pt-BR', 'es', 'fr']) {
  test(`complete invitation labels and recoverable rejection: ${language}`, () => {
    const { labels, nodes, join } = page('#ABC234', language);
    assert.ok(labels.every(label => label.textContent?.trim()));
    join().receive({ t: 'welcome' });
    assert.ok(nodes.notice.textContent);
    assert.equal(nodes.connect.disabled, false);
    assert.equal(nodes.party.hidden, true);
  });
}

// The shared stage's reply routing, without a browser: stage.js in Node with
// a stand-in window, one frame, its hello ports and the host's ipc.
//   node --test crates/sixm-nui-host/tests/stage_reply.test.cjs
'use strict';
const test = require('node:test');
const assert = require('node:assert');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

function stage() {
  const listeners = [], sent = [], ports = [];
  const focused = [], windowFocused = [];
  const frameWindow = {postMessage: (_m, _o, [port]) => ports.push(port), focus() { windowFocused.push(1); }};
  const el = () => ({style: {}, setAttribute() {}, remove() {}, focus() { focused.push(this); document.activeElement = this; },
    blur() { document.activeElement = document.body; }, contentWindow: frameWindow});
  const window = {
    addEventListener: (t, f) => t === 'message' && listeners.push(f),
    ipc: {postMessage: (s) => sent.push(JSON.parse(s))},
  };
  const document = {createElement: el, body: {append() {}}, activeElement: null};
  const context = {window, document, MessageChannel, HTMLIFrameElement: class {}, innerWidth: 1, innerHeight: 1};
  vm.runInNewContext(fs.readFileSync(path.join(__dirname, '../src/stage.js'), 'utf8'), context);
  const s = window.__sixmStage;
  s.mount('alpha', 7, 'https://alpha.nui/ui/index.html', 'https://alpha.nui', true, null, false, false);
  // The page's bridge says hello (at start, and again after a reload): a fresh port each time.
  const hello = () => {
    for (const f of listeners) f({source: frameWindow, origin: 'https://alpha.nui', data: {sixm: 'hello'}});
    const port = ports.at(-1), got = [];
    port.onmessage = ({data}) => got.push(data);
    return {port, got, call: (id, route) => port.postMessage({t: 'call', id, route, data: null})};
  };
  return {s, sent, hello, ports, focused, windowFocused, document};
}
const tick = () => new Promise((r) => setTimeout(r, 20));
const calls = (sent) => sent.filter((m) => m.op === 'call');

test('a reloaded page never gets a reply meant for the page before it', async (t) => {
  const {s, sent, hello, ports} = stage();
  t.after(() => { for (const p of ports) p.close(); });
  const first = hello();
  first.call(1, 'old');
  await tick();
  const second = hello(); // the page reloaded: same frame, same gen, ids from 1 again
  second.call(1, 'new');
  second.call(2, 'other');
  await tick();
  const [old, fresh, other] = calls(sent);
  assert.deepStrictEqual([old.route, fresh.route, other.route], ['old', 'new', 'other']);
  assert.strictEqual(new Set([old.id, fresh.id, other.id]).size, 3, 'the host sees distinct ids');
  // Replies out of order: each reaches its own port, under the page's own id.
  s.reply('alpha', 7, other.id, 'B');
  s.reply('alpha', 7, old.id, 'stale');
  s.reply('alpha', 7, fresh.id, 'A');
  await tick();
  assert.deepStrictEqual(second.got, [{t: 'reply', id: 2, data: 'B'}, {t: 'reply', id: 1, data: 'A'}]);
  assert.deepStrictEqual(first.got, [{t: 'reply', id: 1, data: 'stale'}], 'only the old document hears its own');
  // Once answered, the same reply goes nowhere; nor one for another gen.
  s.reply('alpha', 7, fresh.id, 'again');
  s.reply('alpha', 8, other.id, 'wrong gen');
  await tick();
  assert.strictEqual(second.got.length, 2);
});

test('a page that is never answered keeps a bounded list', async (t) => {
  const {s, sent, hello, ports} = stage();
  t.after(() => { for (const p of ports) p.close(); });
  const page = hello();
  for (let i = 1; i <= 300; i++) page.call(i, 'r');
  await tick();
  const all = calls(sent);
  assert.strictEqual(all.length, 300);
  s.reply('alpha', 7, all[0].id, 'dropped'); // the oldest made way
  s.reply('alpha', 7, all.at(-1).id, 'kept');
  await tick();
  assert.deepStrictEqual(page.got, [{t: 'reply', id: 300, data: 'kept'}]);
});

test('FiveM callback names with colons reach the host; paths do not', async (t) => {
  const {sent, hello, ports} = stage();
  t.after(() => { for (const p of ports) p.close(); });
  const page = hello();
  for (const route of ['menu:opened', 'state::visibility::app::sync', 'a/b', '..', 'a%3Ab', 'a b']) page.call(1, route);
  await tick();
  assert.deepStrictEqual(calls(sent).map((m) => m.route), ['menu:opened', 'state::visibility::app::sync']);
});

test('a page is told once when it gets the keys, to focus what it asked for', async (t) => {
  const {s, hello, ports} = stage();
  t.after(() => { for (const p of ports) p.close(); });
  const page = hello();
  const focus = () => page.got.filter((m) => m.t === 'focus').length;
  s.focus('alpha', false, true); // the mouse only
  s.focus('alpha', true, false); // the game isn't in front
  await tick();
  assert.strictEqual(focus(), 0);
  s.focus('alpha', true, true);
  s.focus('alpha', true, true); // nothing changed
  await tick();
  assert.strictEqual(focus(), 1);
  s.focus('', false, false);
  s.focus('alpha', true, true); // opened again
  await tick();
  assert.strictEqual(focus(), 2);
});

test('a frame that has the focus already is not focused again', async (t) => {
  const {s, hello, ports, focused, document} = stage();
  t.after(() => { for (const p of ports) p.close(); });
  hello();
  s.focus('alpha', true, true);
  assert.strictEqual(focused.length, 1, 'the frame is focused when it gets the keys');
  s.focus('', false, false);
  const frame = focused[0];
  document.activeElement = frame; // the view gave the focus back to the frame
  s.focus('alpha', true, true);
  assert.strictEqual(focused.length, 1, 'refocusing it would send the page to its body');
});

test('a page that waits for the game to come back keeps its field', async (t) => {
  const {s, hello, ports, focused, document} = stage();
  t.after(() => { for (const p of ports) p.close(); });
  hello();
  s.focus('alpha', true, true);
  const frame = focused[0];
  assert.strictEqual(document.activeElement, frame);
  // Alt-Tab, or a FasterMP menu over the pages: the frame is not blurred,
  // which would lose the field the player clicked in it.
  s.focus('alpha', true, false);
  assert.strictEqual(document.activeElement, frame);
  s.focus('alpha', true, true);
  assert.strictEqual(focused.length, 1, 'nor focused again, which sends the page to its body');
  // The keys taken from the page (released, or the mouse only): blurred.
  s.focus('alpha', false, true);
  assert.strictEqual(document.activeElement, document.body);
});

test('a page that waits takes no keys from the console or the chat', async (t) => {
  // The kept field is only the page's own focus: while the game's input is
  // elsewhere (console, menu: the host disables the view and focuses the
  // game), the stage focuses nothing, so it cannot take the typing.
  const {s, hello, ports, focused, windowFocused} = stage();
  t.after(() => { for (const p of ports) p.close(); });
  const page = hello();
  s.focus('alpha', true, true);
  await tick();
  const [frames, windows, asked] = [focused.length, windowFocused.length, page.got.length];
  for (let i = 0; i < 5; i++) s.focus('alpha', true, false);
  await tick();
  assert.strictEqual(focused.length, frames, 'no frame focused while it waits');
  assert.strictEqual(windowFocused.length, windows, 'no frame window focused while it waits');
  assert.deepStrictEqual(page.got.slice(asked).filter((m) => m.t === 'focus'), [], 'nor the page told to focus');
});

test('a page given the keys while it loaded gets them again once loaded', async (t) => {
  const {s, hello, ports, focused, windowFocused, document} = stage();
  t.after(() => { for (const p of ports) p.close(); });
  // First use: the page loads as it is opened, and gets the keys before its document is in.
  s.focus('alpha', true, true);
  assert.strictEqual(windowFocused.length, 1);
  const page = hello();
  page.port.postMessage({t: 'loaded'});
  await tick();
  assert.strictEqual(windowFocused.length, 2, 'the loaded page\'s window is focused');
  assert.strictEqual(focused.length, 1, 'the frame itself, focused already, is left as it is');
  assert.strictEqual(page.got.filter((m) => m.t === 'focus').length, 2, 'and the page refocuses what it asked for');
  // A page loaded while another has the keys is not given them.
  s.focus('', false, false);
  document.activeElement = document.body;
  page.port.postMessage({t: 'loaded'});
  await tick();
  assert.strictEqual(windowFocused.length, 2);
});

const held = (page) => page.got.filter((m) => m.t === 'held');
test('the page holding the keys is asked what it draws, and only its answer goes on', async (t) => {
  const {s, sent, hello, ports} = stage();
  t.after(() => { for (const p of ports) p.close(); });
  const page = hello();
  await tick();
  assert.deepStrictEqual(held(page), [], 'not asked while it does not hold the keys');
  page.port.postMessage({t: 'drawn', v: false});
  await tick();
  assert.deepStrictEqual(sent.filter((m) => m.op === 'drawn'), [], 'a page without the keys is not heard');
  s.focus('alpha', true, true);
  await tick();
  assert.deepStrictEqual(held(page), [{t: 'held', on: true}]);
  page.port.postMessage({t: 'drawn', v: false});
  await tick();
  assert.deepStrictEqual(sent.filter((m) => m.op === 'drawn'), [{op: 'drawn', name: 'alpha', gen: 7, drawn: false}]);
  // A reload while it holds the keys: the new document is asked too.
  const again = hello();
  await tick();
  assert.deepStrictEqual(held(again), [{t: 'held', on: true}]);
  s.focus('', false, false);
  await tick();
  assert.deepStrictEqual(held(again), [{t: 'held', on: true}, {t: 'held', on: false}]);
});

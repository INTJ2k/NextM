// The bridge's fetch route check, without a browser: its fetch in Node with
// a stand-in host that records each call.
//   node --test crates/sixm-nui-host/tests/bridge_route.test.cjs
'use strict';
const test = require('node:test');
const assert = require('node:assert');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

function page() {
  const src = fs.readFileSync(path.join(__dirname, '../src/bridge.js'), 'utf8');
  const block = src.slice(src.indexOf('function isCallback'), src.indexOf('// jQuery and older pages'));
  const routes = [], window = {}, pending = new Map();
  // The host answers each call at once.
  const toHost = (m) => { routes.push(m.route); const c = pending.get(m.id); clearTimeout(c.timer); c.resolve(m.route); };
  const context = {window, Request, URL, TextEncoder, setTimeout, clearTimeout, TypeError, Error, JSON, Promise,
    name: 'hud', origin: 'https://sixmnui.r1-1.localhost', pending, next: 1,
    rawFetch: () => { throw new Error('not a callback'); }, toHost};
  vm.runInNewContext(block, context);
  return {fetch: (url) => window.fetch(url, {method: 'POST', body: '{}'}), routes};
}

test('a FiveM callback name with colons reaches the host as written', async () => {
  const p = page();
  await p.fetch('https://hud/menu:opened');
  await p.fetch('https://hud/state::visibility::app::sync');
  assert.deepStrictEqual(p.routes, ['menu:opened', 'state::visibility::app::sync']);
});

test('paths, queries, encoded bytes and dot names are still refused', async () => {
  const p = page();
  for (const url of ['https://hud/a/b', 'https://hud/menu:opened?x=1', 'https://hud/menu:opened#x',
    'https://hud/menu%3Aopened', 'https://hud/a%2Fb', 'https://hud/a%20b', 'https://hud/..', 'https://hud/']) {
    await assert.rejects(p.fetch(url), TypeError, url);
  }
  assert.deepStrictEqual(p.routes, []);
});

// The viewer page's logic without a browser: the messages the game sends,
// the tabs and search, the options form, the words and the line of code.
//   node --test apps/sixm-server/resources/anime/tests/page.test.cjs
const test = require('node:test');
const assert = require('node:assert/strict');
const page = require('../ui/anime.js');

const D = 'ambient@iteminteraction@cellphone@lh@portrait@hud', C = 'texting_portrait';

function opened(extra) {
  return page.receive(page.state(), Object.assign({
    action: 'open',
    text: { tab_all: 'Tout', status_playing: 'En cours', empty: 'Aucun résultat' },
    groups: [
      { name: 'Stand', label: 'Debout', kind: 's', items: [['s', '03F4C5C7', 'Arms Crossed (Female, Male) #1'], ['s', '240964f6', 'Arms Crossed (Female, Male) #2']] },
      { name: 'Sit', label: 'Assis', kind: 's', items: [['s', '17B79495', 'Sit Bench (Female, Male)']] },
      { name: 'Phone', label: 'Téléphone', kind: 'c', items: [['c', D, C]] },
    ],
    favourites: [['s', '17B79495'], ['c', D, C]],
    typed: [['c', 'mine', 'one']],
  }, extra));
}

test('an empty Lua table ({}) is an empty list, and bad entries are left out', () => {
  const s = page.receive(page.state(), { action: 'open', groups: {}, favourites: {}, typed: {}, text: [] });
  assert.equal(s.open, true);
  assert.deepEqual([s.groups, s.favourites, s.typed], [[], [], []]);
  assert.deepEqual(page.entries(s), []);
  const t = page.receive(page.state(), { action: 'open', groups: [{ name: 'X', kind: 's', items: [['s', '0000000'], ['s', '00000000'], ['s', 'ZZZZZZZZ'], ['s', '0000000A', 'Ten'], 'x', ['c', 'a b', 'c']] }, { items: [] }, null] });
  assert.deepEqual(t.groups[0].items.map((e) => e.key), ['s:0000000A']);
  assert.equal(t.groups.length, 1);
});

test('unknown and malformed messages change nothing', () => {
  const s = opened();
  const before = page.entries(s).map((e) => e.key).join();
  for (const m of [null, 'open', 42, {}, { action: 'explode' }]) page.receive(s, m);
  assert.equal(page.entries(s).map((e) => e.key).join(), before);
  page.receive(s, { action: 'status', state: 'weird', entry: 5 });
  assert.deepEqual(s.status, { state: 'none', entry: null });
  page.receive(s, { action: 'status', state: 'playing', entry: ['s', '03f4c5c7'] });
  assert.equal(s.status.entry.name, 'Arms Crossed (Female, Male) #1');
  assert.equal(page.statusText(s), 'En cours — Arms Crossed (Female, Male) #1');
  page.receive(s, { action: 'close' });
  assert.equal(s.open, false);
});

test('tabs in the server language, search over names, groups and hashes', () => {
  const s = opened();
  assert.deepEqual(page.tabs(s).map((t) => [t.label, t.n]), [['Tout', 5], ['Favourites', 2], ['Typed', 1], ['Debout', 2], ['Assis', 1], ['Téléphone', 1]]);
  assert.deepEqual(page.entries(s).map((e) => e.name), ['Arms Crossed (Female, Male) #1', 'Arms Crossed (Female, Male) #2', 'Sit Bench (Female, Male)', C, 'one']);
  s.query = 'crossed #2';
  assert.deepEqual(page.entries(s).map((e) => e.hash), ['240964F6']);
  s.query = '17b79495';
  assert.equal(page.entries(s).length, 1);
  s.query = 'assis';
  assert.deepEqual(page.entries(s).map((e) => e.name), ['Sit Bench (Female, Male)']);
  s.query = 'portrait';
  assert.deepEqual(page.entries(s).map((e) => e.clip), [C]);
  s.query = '';
  s.tab = 'fav';
  assert.deepEqual(page.entries(s).map((e) => e.name), ['Sit Bench (Female, Male)', C]);
  s.tab = 'g:s:Stand';
  assert.equal(page.entries(s).length, 2);
  page.receive(s, { action: 'favourites', list: {} });
  assert.deepEqual(s.favourites, []);
  page.receive(s, { action: 'typed', list: [['c', 'x', 'y'], ['c', 'mine', 'one']] });
  assert.equal(s.typed.length, 2);
});

test('options and the line of code', () => {
  const s = opened();
  assert.deepEqual(page.options(s, { mode: 'loop' }), { opts: { mode: 'loop' } });
  assert.deepEqual(page.options(s, { mode: 'once', duration: ' 3000 ', cancel: true, model: '0x1a2B', bone: '28' }),
    { opts: { mode: 'once', duration: 3000, cancel_on_move: true, prop: { model: '0x1a2B', bone: 28 } } });
  for (const bad of [{ duration: '0' }, { duration: '600001' }, { duration: '1.5' }, { model: 'xyz', bone: '1' }, { model: '1', bone: '4096' }, { model: '1' }]) {
    assert.ok(page.options(s, Object.assign({ mode: 'loop' }, bad)).error, JSON.stringify(bad));
  }
  const [arms] = page.entries(s);
  assert.equal(page.code(arms, { enter: true }), 'anim.scenario("03F4C5C7")');
  assert.equal(page.code(arms, { enter: false }), 'anim.scenario("03F4C5C7", {enter = false})');
  const clip = page.entry(['c', D, C]);
  assert.equal(page.code(clip, { mode: 'loop' }), `anim.play("${D}", "${C}", {mode = "loop"})`);
  assert.equal(page.code(page.entry(['c', 'd', 'c']), { mode: 'once', duration: 3000, cancel_on_move: true, prop: { model: '0x1a', bone: 28 } }),
    'anim.play("d", "c", {mode = "once", duration = 3000, cancel_on_move = true, prop = {model = "0x1a", bone = 28}})');
});

// The game sends a long list in parts: `open` with the words, favourites and
// typed clips, then `groups` messages, the last with `last: true`.
function inParts() {
  const s = page.receive(page.state(), {
    action: 'open', text: { tab_all: 'Tout' }, more: true,
    favourites: [['s', '17B79495'], ['c', D, C], ['s', 'ABCDEF01']], typed: [['c', D, C]],
  });
  return s;
}

test('parts after open add their groups and entries', () => {
  const s = inParts();
  assert.equal(s.open, true);
  assert.deepEqual(s.groups, []);
  page.receive(s, { action: 'groups', last: false, groups: [
    { name: 'Stand', label: 'Debout', kind: 's', items: [['s', '03F4C5C7', 'Arms Crossed (Female, Male) #1']] },
  ] });
  page.receive(s, { action: 'groups', last: true, groups: [
    { name: 'Sit', label: 'Assis', kind: 's', items: [['s', '17B79495', 'Sit Bench (Female, Male)']] },
    { name: 'Phone', label: 'Téléphone', kind: 'c', items: [['c', D, C]] },
  ] });
  assert.deepEqual(s.groups.map((g) => g.id), ['g:s:Stand', 'g:s:Sit', 'g:c:Phone']);
  assert.deepEqual(page.entries(s).map((e) => e.name), ['Arms Crossed (Female, Male) #1', 'Sit Bench (Female, Male)', C]);
  assert.deepEqual(page.tabs(s).map((t) => [t.label, t.n]), [['Tout', 3], ['Favourites', 3], ['Typed', 1], ['Debout', 1], ['Assis', 1], ['Téléphone', 1]]);
});

test('a group split across two parts is one group', () => {
  const s = inParts();
  page.receive(s, { action: 'groups', last: false, groups: [
    { name: 'Stand', label: 'Debout', kind: 's', items: [['s', '03F4C5C7', 'Arms Crossed #1']] },
  ] });
  page.receive(s, { action: 'groups', last: true, groups: [
    { name: 'Stand', label: 'Debout', kind: 's', items: [['s', '240964F6', 'Arms Crossed #2'], ['s', '03F4C5C7', 'again']] },
    { name: 'Stand', label: 'Debout', kind: 'c', items: [['c', D, C]] },
  ] });
  assert.deepEqual(s.groups.map((g) => [g.id, g.items.length]), [['g:s:Stand', 2], ['g:c:Stand', 1]]);
  s.tab = 'g:s:Stand';
  assert.deepEqual(page.entries(s).map((e) => e.name), ['Arms Crossed #1', 'Arms Crossed #2']);
  assert.equal(s.index.get('s:240964F6').group, s.groups[0]);
});

test('favourites, typed and status are known once the last part is in', () => {
  const s = inParts();
  page.receive(s, { action: 'status', state: 'playing', entry: ['s', '17B79495'] });
  assert.equal(s.favourites[0].name, '17B79495', 'not listed yet: its hash');
  page.receive(s, { action: 'groups', last: false, groups: [{ name: 'Phone', label: 'Téléphone', kind: 'c', items: [['c', D, C]] }] });
  page.receive(s, { action: 'groups', last: true, groups: [{ name: 'Sit', label: 'Assis', kind: 's', items: [['s', '17B79495', 'Sit Bench (Female, Male)']] }] });
  assert.deepEqual(s.favourites.map((e) => e.name), ['Sit Bench (Female, Male)', C, 'ABCDEF01']);
  assert.equal(s.favourites[0], s.index.get('s:17B79495'));
  assert.equal(s.favourites[1].group.label, 'Téléphone');
  assert.equal(s.typed[0], s.index.get(s.favourites[1].key));
  assert.equal(page.statusText(s), 'Playing — Sit Bench (Female, Male)');
  // Typed clips that are listed are not counted twice in All.
  assert.equal(page.tabs(s)[0].n, 2);
});

test('a bad or stray part changes nothing it should not', () => {
  const s = inParts();
  page.receive(s, { action: 'groups', last: false, groups: [{ name: 'Sit', label: 'Assis', kind: 's', items: [['s', '17B79495', 'Sit']] }] });
  const before = JSON.stringify(page.entries(s).map((e) => e.key));
  for (const m of [{ action: 'groups' }, { action: 'groups', groups: {} }, { action: 'groups', groups: 'x' }, { action: 'groups', groups: [null, 5, 'x', { items: [] }, { name: 7 }] },
    { action: 'groups', groups: [{ name: 'Bad', kind: 's', items: 'x' }, { name: 'Sit', kind: 's', items: [null, 'x', ['s', 'ZZ'], 7] }] }]) {
    page.receive(s, m);
  }
  assert.equal(JSON.stringify(page.entries(s).map((e) => e.key)), before);
  assert.ok(s.groups.every((g) => g.name !== undefined));
  // A part with no open before it adds to an empty list without breaking.
  const t = page.receive(page.state(), { action: 'groups', last: true, groups: [{ name: 'Sit', kind: 's', items: [['s', '17B79495', 'Sit']] }] });
  assert.equal(t.index.size, 1);
  // Opening again starts the list again.
  page.receive(s, { action: 'open', more: true });
  assert.deepEqual([s.groups.length, s.index.size], [0, 0]);
});

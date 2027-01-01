// The player list's page without a browser: which keys close it, from the
// list and from its search.
//   node --test apps/sixm-server/resources/roster/tests/page.test.cjs
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');

const script = fs.readFileSync(require.resolve('../ui/roster.js'), 'utf8');

// Opens the list as the game does, bound to `bound`, and presses a key in
// `where`: whether that asked the game to close it or was left to be typed.
function press(bound, where, key, code = '') {
  const els = {}, on = {}, asked = [];
  const make = () => {
    const el = { children: [], value: '', classList: { toggle() {} } };
    for (const name of ['setAttribute', 'removeAttribute', 'addEventListener', 'contains', 'focus']) el[name] = () => {};
    el.append = (...more) => { el.children.push(...more); };
    el.replaceChildren = (...all) => { el.children = all; };
    return el;
  };
  vm.runInNewContext(script, {
    document: { getElementById: (id) => (els[id] ??= make()), createElement: make, createElementNS: make },
    window: { addEventListener: (type, f) => { on[type] = f; } },
    GetParentResourceName: () => 'roster',
    fetch: async (url) => { asked.push(url); return { json: async () => ({}) }; },
  });
  els.roster.hidden = true;
  for (const data of [
    { type: 'sixm-roster-start', id: 1, total: 1, closeKey: bound },
    { type: 'sixm-roster-part', id: 1, first: 1, rows: [{ id: 10, name: 'Jo', self: true }] },
    { type: 'sixm-roster-commit', id: 1 },
  ]) on.message({ data });
  assert.equal(els.roster.hidden, false, 'the list is open');
  let kept = true;
  on.keydown({ target: els[where], key, code, preventDefault() { kept = false; } });
  assert.deepEqual(asked, kept ? [] : ['https://roster/roster-close']);
  return kept ? 'typed' : 'closed';
}

test('the key the list is on closes it, and is typed in the search', () => {
  assert.equal(press('J', 'members', 'j'), 'closed');
  assert.equal(press('J', 'search', 'j'), 'typed');
  assert.equal(press('5', 'search', '5'), 'typed');
  assert.equal(press(' ', 'search', ' '), 'typed');
  assert.equal(press('BACKSPACE', 'search', 'Backspace'), 'typed');
  // One that writes nothing closes it from there as well.
  assert.equal(press('F6', 'search', 'F6'), 'closed');
  assert.equal(press('J', 'search', 'Escape'), 'closed');
});

test('the key under Esc closes the list from the search, but not where it is a letter, a digit or #', () => {
  // American, German, Spanish, French, Danish; one without its character yet.
  for (const key of ['`', 'Dead', 'º', '²', '½', 'Unidentified']) assert.equal(press('`', 'search', key, 'Backquote'), 'closed', key);
  // Hungarian, Russian, Canadian French.
  for (const key of ['0', 'ё', '#']) {
    assert.equal(press('`', 'search', key, 'Backquote'), 'typed', key);
    assert.equal(press('`', 'members', key, 'Backquote'), 'closed', key);
  }
});

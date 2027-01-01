// The menus and dialogs page's logic without a browser: the views the game
// sends, what a click or a key answers, the form's checks and values.
//   node --test apps/sixm-server/resources/dialogs/tests/page.test.cjs
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');
const page = require('../ui/dialogs.js');

const open = (view, text) => page.receive(page.state(), { action: 'open', id: 4, view, text });

// The page as it is drawn, on enough of a document for it: elements in a
// tree, found by tag, id or class. `sent` is what it answered the game.
function drawn() {
  const fits = (el, sel) => sel.split(',').some((one) => {
    const [, tag, id, cls, enabled] = /^\s*(\w+)?(?:#(\w+))?(?:\.([\w-]+))?(:not\(\[disabled\]\))?$/.exec(one);
    return (!tag || el.tagName === tag.toUpperCase()) && (!id || el.id === id) && (!cls || el.className.split(' ').includes(cls)) && !(enabled && el.disabled);
  });
  const document = { activeElement: null };
  const make = document.createElement = (tag) => {
    const el = { tagName: tag.toUpperCase(), id: '', className: '', value: '', disabled: false, style: {}, children: [], on: {} };
    return Object.assign(el, {
      append(...more) { el.children.push(...more); },
      replaceChildren(...all) { el.children = all; },
      addEventListener(type, f) { el.on[type] = f; },
      focus() { document.activeElement = el; },
      querySelectorAll: (sel) => el.children.flatMap((c) => [...(fits(c, sel) ? [c] : []), ...c.querySelectorAll(sel)]),
      querySelector: (sel) => el.querySelectorAll(sel)[0] || null,
    });
  };
  const root = make('main'), window = make('window'), sent = [];
  Object.assign(document, { getElementById: () => root, querySelectorAll: root.querySelectorAll, addEventListener: window.addEventListener });
  vm.runInNewContext(fs.readFileSync(require.resolve('../ui/dialogs.js'), 'utf8'), {
    document, window, setTimeout: (f) => f(), fetch: async (route, { body }) => { sent.push(JSON.parse(body)); },
  });
  const ev = { preventDefault() {} };
  return { root, sent, focused: () => document.activeElement, game: (data) => window.on.message({ data }), key: (key) => window.on.keydown({ ...ev, key }), press: (el, type) => el.on[type](ev) };
}

test('malformed messages and views change nothing; close empties the page', () => {
  const s = page.state();
  for (const m of [null, 'open', 42, {}, { action: 'open' }, { action: 'open', id: 1, view: { kind: 'bomb' } }, { action: 'open', id: 'x', view: { kind: 'alert' } }]) page.receive(s, m);
  assert.equal(s.open, false);
  page.receive(s, { action: 'open', id: 2, view: { kind: 'alert', header: 'Hi' } });
  assert.equal(s.open, true);
  page.receive(s, { action: 'close' });
  assert.deepEqual([s.open, s.id, s.view], [false, null, null]);
});

test('an empty Lua table ({}) is an empty list everywhere', () => {
  const c = open({ kind: 'context', title: 'T', options: {} });
  assert.deepEqual(c.view.options, []);
  const m = open({ kind: 'menu', title: 'M', options: {}, index: 3 });
  assert.deepEqual([m.view.options, m.view.index], [[], 1]);
  const f = open({ kind: 'input', heading: 'F', rows: [{ type: 'select', label: 'S', options: {} }, { type: 'mystery', label: 'X' }] });
  assert.deepEqual(f.view.rows[0].options, []);
  assert.equal(f.view.rows[1].type, 'input');
  const o = open({ kind: 'context', options: [{ title: 'a', metadata: {} }] });
  assert.deepEqual(o.view.options[0].metadata, []);
});

test('a context menu picks rows that can be picked, goes back and closes where allowed', () => {
  const s = open({
    kind: 'context', title: 'Shop', back: true, close: false,
    options: [{ title: 'Apple' }, { title: 'Sold out', disabled: true }, { title: 'Note', readOnly: true }, { title: 'Drinks', arrow: true, stay: true }],
  });
  assert.deepEqual(page.pick(s, 1), { id: 4, kind: 'pick', index: 1 });
  assert.equal(page.pick(s, 2), null);
  assert.equal(page.pick(s, 3), null);
  assert.equal(page.pick(s, 9), null);
  assert.deepEqual(page.pick(s, 4), { id: 4, kind: 'pick', index: 4 });
  assert.deepEqual(page.back(s), { id: 4, kind: 'back' });
  assert.equal(page.escape(s), null, 'canClose = false');
  const t = open({ kind: 'context', title: 'Top', options: [] });
  assert.equal(page.back(t), null, 'no parent');
  assert.deepEqual(page.escape(t), { id: 4, kind: 'close' });
  assert.equal(page.confirm(t), null);
});

test('a list menu row shows its value and the words under the menu', () => {
  const s = open({
    kind: 'menu', title: 'Garage', position: 'nowhere', index: 2,
    options: [{ label: 'Out', description: 'Your car' }, { label: 'Colour', description: 'Paint', values: [{ label: 'Red' }, { label: 'Blue', description: 'Deep' }], scroll: 2 }, { label: 'Lights', checked: true }],
  });
  assert.equal(s.view.position, 'top-left');
  assert.deepEqual(page.menuRow(s.view.options[0]), { label: 'Out', value: null, checked: null, about: 'Your car' });
  assert.deepEqual(page.menuRow(s.view.options[1]), { label: 'Colour', value: 'Blue', checked: null, about: 'Deep' });
  s.view.options[1].scroll = 1;
  assert.equal(page.menuRow(s.view.options[1]).about, 'Paint');
  assert.equal(page.menuRow(s.view.options[2]).checked, true);
  assert.equal(page.escape(s), null, 'the game reads a list menu\'s keys');
  assert.equal(page.pick(s, 1), null);
});

test('a form checks its rows and answers each value with its row', () => {
  const s = open({
    kind: 'input', heading: 'Register', cancel: false,
    rows: [
      { type: 'input', label: 'Name', required: true },
      { type: 'number', label: 'Age', min: 18, max: 99 },
      { type: 'checkbox', label: 'Agree' },
      { type: 'select', label: 'Colour', options: [{ value: 'r', label: 'Red' }, { value: 'b', label: 'Blue' }] },
      { type: 'multi-select', label: 'Tags', options: [{ value: 'x' }, { value: 'y' }] },
      { type: 'textarea', label: 'About' },
      { type: 'slider', label: 'Volume', min: 0, max: 10 },
    ],
  }, { required: 'Obligatoire', between: 'Entre {min} et {max}' });
  assert.equal(page.escape(s), null, 'allowCancel = false');
  let r = page.submit(s, ['', '7', false, '', [], '', '3']);
  assert.deepEqual(r.errors, [{ row: 1, message: 'Obligatoire' }, { row: 2, message: 'Entre 18 et 99' }]);
  r = page.submit(s, ['Kim', 'abc', true, 'z', ['y', 'q'], 'Hello', '3']);
  assert.deepEqual(r.errors, [{ row: 2, message: 'A number' }, { row: 4, message: 'Obligatoire' }]);
  r = page.submit(s, ['Kim', '42', true, 'b', ['y', 'q'], '', '3']);
  assert.deepEqual(r.answer, { id: 4, kind: 'submit', values: [[1, 'Kim'], [2, 42], [3, true], [4, 'b'], [5, ['y']], [7, 3]] });
});

test('a form row starts from its default', () => {
  const s = open({
    kind: 'input', rows: [
      { type: 'input', default: 'Sam' }, { type: 'number', default: 5 }, { type: 'checkbox', checked: true },
      { type: 'select', default: 'b', options: [{ value: 'b' }] }, { type: 'select', default: 'q', options: [{ value: 'b' }] },
      { type: 'multi-select', default: ['x', 'n'], options: [{ value: 'x' }] }, { type: 'slider', min: 2 }, { type: 'color', default: 'red' },
      { type: 'input', default: {} },
    ],
  });
  assert.deepEqual(s.view.rows.map(page.initial), ['Sam', '5', true, 'b', '', ['x'], '2', '#000000', '']);
  assert.deepEqual(page.escape(s), { id: 4, kind: 'cancel' });
});

test('a press on a controller leaves what is typed, and the row chosen, alone', () => {
  const pad = { type: 'sixm-controller', action: 'down' };
  const p = drawn();
  p.game({ action: 'open', id: 1, view: { kind: 'input', heading: 'Report', rows: [{ type: 'input', label: 'Who', default: 'Sam' }, { type: 'textarea', label: 'What happened' }] } });
  p.root.querySelector('input').value = 'Kim';
  const what = p.root.querySelector('textarea');
  what.value = 'Took my car';
  what.focus();
  p.game(pad);
  assert.ok(p.focused() === what, 'still in the field being typed in');
  p.press(p.root.querySelector('form'), 'submit');
  assert.deepEqual(p.sent, [{ id: 1, kind: 'submit', values: [[1, 'Kim'], [2, 'Took my car']] }]);

  p.game({ action: 'open', id: 2, view: { kind: 'context', title: 'Shop', options: [{ title: 'Apple' }, { title: 'Water' }] } });
  p.key('ArrowDown');
  p.game(pad);
  p.press(p.focused(), 'click');
  assert.deepEqual(p.sent[1], { id: 2, kind: 'pick', index: 2 });
  p.game({ action: 'close' });
  assert.equal(p.root.children.length, 0);
});

test('a confirm box confirms, and cancels only with a cancel button', () => {
  const s = open({ kind: 'alert', header: 'Sell?', content: 'For 5', labels: { confirm: 'Sell' } });
  assert.deepEqual(page.confirm(s), { id: 4, kind: 'confirm' });
  assert.equal(page.escape(s), null);
  assert.deepEqual(s.view.labels, { confirm: 'Sell', cancel: null });
  const c = open({ kind: 'alert', header: 'Sell?', cancel: true });
  assert.deepEqual(page.escape(c), { id: 4, kind: 'cancel' });
});

test('the words come from the game, else English', () => {
  const s = open({ kind: 'alert' }, { confirm: 'Valider' });
  assert.equal(page.words(s, 'confirm', 'Confirm'), 'Valider');
  assert.equal(page.words(s, 'cancel', 'Cancel'), 'Cancel');
  assert.equal(page.words(s, 'at_least', 'At least {min}', { min: 3 }), 'At least 3');
  const t = open({ kind: 'alert' }, []);
  assert.deepEqual(t.text, {});
});

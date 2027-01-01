// What the menu shows once the script has answered a change, without a browser.
//   node --test examples/nui_mod_menu/tests/page.test.cjs
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const script = fs.readFileSync(path.join(__dirname, '../ui/menu.js'), 'utf8');

// The page with `rows` on it, on as much of a document as it asks for.
// `answer` gets what the page sends and gives what the script replies.
function menu(rows, answer) {
  const document = { activeElement: null, getElementById: (id) => byId[id], createElement: (tag) => new Element(tag) };
  class Element {
    #value = '';
    constructor(tag) { Object.assign(this, { tag, children: [], dataset: {}, disabled: false, textContent: '' }); }
    get value() { return this.#value; }
    set value(v) { this.#value = String(v); }
    get valueAsNumber() { return Number(this.#value); }
    append(...some) { this.children.push(...some); }
    replaceChildren() { this.children = []; }
    all() { return this.children.flatMap((c) => [c, ...c.all()]); }
    contains(other) { return other === this || this.all().includes(other); }
    querySelectorAll(what) { return this.all().filter((e) => (what[0] === '[' ? e.dataset.id && !e.disabled : what.split(',').includes(e.tag))); }
    focus() { document.activeElement = this; }
    setAttribute() {} addEventListener() {} scrollIntoView() {}
  }
  const byId = Object.fromEntries(['panel', 'rows', 'status', 'eyebrow', 'title', 'description', 'back', 'close'].map((id) => [id, new Element('div')]));
  byId.panel.append(byId.rows);
  let message;
  vm.runInNewContext(script, {
    document,
    window: { addEventListener: (name, f) => { if (name === 'message') message = f; } },
    fetch: async (route, init) => ({ json: async () => answer(JSON.parse(init.body)) }),
  });
  message({ data: { action: 'sixm-mod-menu:show', revision: 1, page: 'Preferences', rows } });
  return {
    control: (id) => byId.rows.all().find((e) => e.dataset.id === id),
    first: (tag) => byId.rows.all().find((e) => e.tag === tag),
    status: () => byId.status.textContent,
  };
}

const style = { id: 'style', kind: 'choice', label: 'List style', value: 'roomy', options: [{ id: 'roomy', label: 'Roomy' }, { id: 'compact', label: 'Compact' }] };

test('a refused choice goes back to the one that still counts', async () => {
  const sent = [];
  const page = menu([style], (m) => { sent.push(m.value); return { ok: false, error: 'Members only.' }; });
  page.control('style').value = 'compact';
  await page.control('style').onchange();
  assert.deepEqual([sent, page.control('style').value, page.status()], [['compact'], 'roomy', 'Members only.']);
});

test('a refused slider goes back, and so does the number beside it', async () => {
  const page = menu([{ id: 'scale', kind: 'slider', label: 'HUD scale', min: 75, max: 125, step: 5, value: 100 }], () => ({ ok: false, error: 'Not while driving.' }));
  page.control('scale').value = 120;
  page.control('scale').oninput();
  assert.equal(page.first('output').textContent, '120', 'follows the slider while it moves');
  await page.control('scale').onchange();
  assert.deepEqual([page.control('scale').value, page.first('output').textContent, page.status()], ['100', '100', 'Not while driving.']);
});

test('a choice that never reached the script goes back too', async () => {
  const page = menu([style], () => { throw new Error('stopped'); });
  page.control('style').value = 'compact';
  await page.control('style').onchange();
  assert.deepEqual([page.control('style').value, page.status()], ['roomy', 'Could not reach the resource.']);
});

test('an accepted choice stays, and so does refused text, to be corrected', async () => {
  const page = menu([style, { id: 'name', kind: 'text', label: 'Call sign', value: 'Ace', maxLength: 24 }],
    (m) => (m.id === 'style' ? { ok: true } : { ok: false, error: 'That call sign is taken.' }));
  page.control('style').value = 'compact';
  await page.control('style').onchange();
  assert.equal(page.control('style').value, 'compact');
  page.control('name').value = 'Maverick';
  page.first('button').onclick();
  await new Promise(setImmediate);
  assert.deepEqual([page.control('name').value, page.status()], ['Maverick', 'That call sign is taken.']);
});

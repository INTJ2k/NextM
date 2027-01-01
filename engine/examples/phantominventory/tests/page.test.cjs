// What the keys do on the inventory's page, without a browser.
//   node --test examples/phantominventory/tests/page.test.cjs
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const script = fs.readFileSync(path.join(__dirname, '../ui/app.js'), 'utf8');

// The page with this config and an empty inventory open on it. Pressing a key
// gives what the page asked the resource for.
function inventory(config) {
  const heard = {}, byId = {};
  let asked = [];
  const element = () => ({
    value: '', style: { setProperty() {} }, classList: { add() {}, remove() {}, toggle() {} },
    querySelector: () => null, addEventListener() {},
  });
  const addEventListener = (name, f) => { heard[name] = f; };
  vm.runInNewContext(script, {
    addEventListener, URLSearchParams, location: { search: '' }, innerWidth: 1600, innerHeight: 900,
    document: {
      addEventListener, body: element(), documentElement: element(),
      querySelector: (id) => (byId[id] ??= element()), querySelectorAll: () => [],
    },
    fetch: async (route) => { asked.push(route); return { json: async () => ({}) }; },
  });
  heard.message({ data: { type: 'config', ...config } });
  heard.message({ data: { type: 'state', open: true, me: { label: 'Pockets', slots: 5, most: 1000, weight: 0, items: [] } } });
  return (key, target = { tagName: 'BODY' }) => {
    asked = [];
    heard.keydown({ key, target, preventDefault() {} });
    return asked;
  };
}

const search = { tagName: 'INPUT', type: 'text' };

test('a letter as open_key can still be typed into the search', () => {
  const press = inventory({ open_key: 'i' });
  assert.deepEqual([...'pISTOLi'].map((k) => press(k, search)).flat(), []);
  assert.deepEqual(press('i'), ['/close'], 'anywhere else it closes the inventory');
});

test('a key that types nothing closes it from the search too', () => {
  for (const key of ['F2', 'Escape']) assert.deepEqual(inventory({ open_key: 'f2' })(key, search), ['/close'], key);
});

// node --test tools/chat-suggestions.test.cjs
// The chat's command suggestions: every match is listed, ↑/↓ move the chosen
// one through all of them (kept in view), Tab asks the chat's script for it
// and more Tabs go on through every match the script knows.
const test = require('node:test');
const assert = require('node:assert/strict');
const vm = require('node:vm');
const fs = require('node:fs');
const source = fs.readFileSync(require.resolve('../apps/sixm-server/resources/chat/ui/chat.js'), 'utf8');

const ROW = 30;
const names = n => Array.from({length:n}, (_, i) => 'cmd' + String(i).padStart(2, '0'));
function page(sent = names(20)) {
  const nodes = {}, events = {}, requests = [];
  const element = tag => {
    const el = {tag, style:{}, dataset:{}, children:[], attrs:{}, classes:new Set(),
      textContent:'', offsetHeight:28,
      append(...c) { for (const x of c) { if (tag === 'ul') x.offsetTop = this.children.length * ROW; this.children.push(x); } },
      replaceChildren() { this.children = []; this.scrollTop = 0; },
      setAttribute(k, v) { this.attrs[k] = v; },
      classList:null};
    el.classList = {toggle: (c, on) => on ? el.classes.add(c) : el.classes.delete(c)};
    return el;
  };
  const document = {
    getElementById(id) {
      if (!nodes[id]) {
        nodes[id] = Object.assign(element(id === 'suggestions' ? 'ul' : 'div'), {
          addEventListener(){}, focus(){}, value:'', scrollTop:0, scrollHeight:0,
          clientHeight: id === 'suggestions' ? 6 * ROW - 2 : 0,
          setSelectionRange(){}
        });
        nodes[id].dataset.codepoints = '200';
      }
      return nodes[id];
    },
    createElement: element, querySelector(){ return null; }
  };
  vm.runInNewContext(source, {document, performance:{now:()=>0}, window:{addEventListener(k,f){events[k]=f;}},
    fetch(_, o) { return new Promise(resolve => requests.push({...JSON.parse(o.body), resolve})); }});
  const commands = sent.map((name, i) => ({name, help:'help ' + i}));
  const show = extra => events.message({data:{type:'sixm-server-chat', open:true, session:1, edit:1,
    lines:[], ages:[], history:['hello'], commands, ...extra}});
  show();
  const list = nodes.suggestions;
  const type = text => { nodes.line.value = text; nodes.line.oninput({}); };
  const key = (k, more) => events.keydown({key:k, target:nodes.line, preventDefault(){}, ...more});
  const chosen = () => list.children.findIndex(li => li.classes.has('picked'));
  const inView = () => { const li = list.children[chosen()];
    return li.offsetTop >= list.scrollTop && li.offsetTop + li.offsetHeight <= list.scrollTop + list.clientHeight; };
  // The script's answer to request `i`, as the chat's client.luau gives it.
  const answer = async (i, text, matches) => {
    requests[i].resolve({json:()=>({ok:true, text, matches})});
    await new Promise(r => setImmediate(r));
  };
  return {nodes, list, show, type, key, chosen, inView, requests, answer};
}

test('every matching command is listed, not only the first four', () => {
  const p = page();
  p.type('/cmd');
  assert.equal(p.list.children.length, 20);
  assert.equal(p.chosen(), 0);
  p.type('/cmd1');
  assert.equal(p.list.children.length, 10);
});

test('capitals A to Z are ignored and other letters kept, as the script matches them for Tab', () => {
  // Names as the script sends them, in its order: chat:addSuggestion lowers
  // A to Z only, so /École keeps its É.
  const p = page(['atm', 'revive', 'rules', 'École', 'étage']);
  const shown = () => p.list.children.map(li => li.textContent.split('  ')[0]);
  p.type('/RE');
  assert.deepEqual(shown(), ['/revive']);
  p.type('/é');
  assert.deepEqual(shown(), ['/étage'], 'Tab would not take /École for /é');
  p.type('/É');
  assert.deepEqual(shown(), ['/École']);
});

test('ArrowDown and ArrowUp move through all of them and keep the chosen one in view', () => {
  const p = page();
  p.type('/cmd');
  for (let i = 0; i < 15; i++) p.key('ArrowDown', {repeat: i > 0});
  assert.equal(p.chosen(), 15);
  assert.ok(p.list.scrollTop > 0, 'the list scrolled');
  assert.ok(p.inView());
  assert.equal(p.nodes.line.value, '/cmd', 'the arrows do not recall sent lines');
  for (let i = 0; i < 5; i++) p.key('ArrowDown');
  assert.equal(p.chosen(), 0, 'past the last, back to the first');
  assert.equal(p.list.scrollTop, 0);
  p.key('ArrowUp');
  assert.equal(p.chosen(), 19, 'above the first, the last');
  assert.ok(p.inView());
});

test('Tab asks the script for the chosen command, and Tab again for the next', async () => {
  const p = page();
  const all = names(20);
  p.type('/cmd');
  for (let i = 0; i < 7; i++) p.key('ArrowDown');
  p.key('Tab');
  assert.equal(p.requests.length, 1);
  assert.deepEqual([p.requests[0].action, p.requests[0].text, p.requests[0].step], ['complete', '/cmd', 7]);
  assert.equal(p.nodes.line.value, '/cmd', 'nothing is taken from the list itself');
  await p.answer(0, '/cmd07 ', all);
  assert.equal(p.nodes.line.value, '/cmd07 ');
  assert.equal(p.list.children.length, 20);
  assert.equal(p.chosen(), 7);
  assert.ok(p.inView());
  p.key('Tab');
  assert.deepEqual([p.requests[1].text, p.requests[1].step], ['/cmd', 8], 'what was typed, one further');
  await p.answer(1, '/cmd08 ', all);
  assert.equal(p.nodes.line.value, '/cmd08 ');
  assert.equal(p.chosen(), 8);
  p.type('/cmd08 a');
  p.key('Tab');
  assert.deepEqual([p.requests[2].text, p.requests[2].step], ['/cmd08 a', 0], 'past the name, Tab asks as before');
});

test('Tab goes on to commands the page was not sent, with their whole names', async () => {
  // The page's message has room for the first commands only, each name cut
  // to 48 characters; the script knows them all, in the same order.
  const long = 'cmd09' + 'x'.repeat(55);
  const all = [...names(10), long, ...names(20).slice(10)];
  const p = page([...names(10), long.slice(0, 48)]);
  p.type('/cmd');
  assert.equal(p.list.children.length, 11);
  p.key('ArrowUp');
  assert.equal(p.chosen(), 10);
  p.key('Tab');
  assert.equal(p.requests[0].step, 10);
  await p.answer(0, '/' + long + ' ', all);
  assert.equal(p.nodes.line.value, '/' + long + ' ', 'the whole name, not the one cut short');
  assert.equal(p.list.children.length, 21);
  p.key('Tab');
  assert.equal(p.requests[1].step, 11);
  await p.answer(1, '/cmd10 ', all);
  assert.equal(p.nodes.line.value, '/cmd10 ');
  assert.equal(p.chosen(), 11);
});

test('a click on a command asks the script for that one', async () => {
  const p = page();
  p.type('/cmd');
  p.key('ArrowDown');
  p.list.children[4].onclick();
  assert.deepEqual([p.requests[0].text, p.requests[0].step], ['/cmd', 4]);
  await p.answer(0, '/cmd04 ', names(20));
  assert.equal(p.nodes.line.value, '/cmd04 ');
  assert.equal(p.chosen(), 4);
});

test('a new chat line keeps the chosen command', () => {
  const p = page();
  p.type('/cmd');
  for (let i = 0; i < 9; i++) p.key('ArrowDown');
  p.show({lines:[[{text:'hi', color:'text'}]], ages:[0]});
  assert.equal(p.chosen(), 9);
  assert.ok(p.inView());
});

test('with no suggestions, or while recalling, the arrows recall sent lines', () => {
  const p = page();
  p.type('');
  p.key('ArrowUp');
  assert.equal(p.nodes.line.value, 'hello');
  p.key('ArrowDown');
  assert.equal(p.nodes.line.value, '');
});

// Whether a page draws anything (a page holding the keys that shows nothing
// gives them back), without a browser: the bridge's check in Node with
// stand-in elements and their computed styles.
//   node --test crates/sixm-nui-host/tests/bridge_drawn.test.cjs
'use strict';
const test = require('node:test');
const assert = require('node:assert');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const clear = {visibility: 'visible', opacity: '1', backgroundColor: 'rgba(0, 0, 0, 0)', backgroundImage: 'none',
  boxShadow: 'none', color: 'rgb(0, 0, 0)', borderTopWidth: '0px', borderRightWidth: '0px', borderBottomWidth: '0px',
  borderLeftWidth: '0px', borderTopStyle: 'none', borderRightStyle: 'none', borderBottomStyle: 'none', borderLeftStyle: 'none',
  borderTopColor: 'rgb(0, 0, 0)', borderRightColor: 'rgb(0, 0, 0)', borderBottomColor: 'rgb(0, 0, 0)', borderLeftColor: 'rgb(0, 0, 0)'};
function el(tag, {rect = [0, 0, 800, 600], style = {}, text = '', shown = true, children = []} = {}) {
  const [left, top, width, height] = rect;
  return {tagName: tag, style: {...clear, ...style}, children, shown,
    childNodes: text ? [{nodeType: 3, textContent: text}] : [],
    getBoundingClientRect: () => ({left, top, width, height, right: left + width, bottom: top + height}),
    checkVisibility() { return this.shown; }};
}
function draws(body) {
  const src = fs.readFileSync(path.join(__dirname, '../src/bridge.js'), 'utf8');
  const block = src.slice(src.indexOf('const SOLID'), src.indexOf('function isCallback'));
  const all = (e) => e.children.flatMap((c) => [c, ...all(c)]);
  if (body) body.getElementsByTagName = () => all(body);
  const context = {document: {body}, innerWidth: 800, innerHeight: 600, getComputedStyle: (e) => e.style};
  return vm.runInNewContext(block + ';drawsAnything()', context);
}

test('an empty see-through page draws nothing', () => {
  assert.strictEqual(draws(el('BODY')), false);
  assert.strictEqual(draws(el('BODY', {style: {backgroundColor: 'transparent'}})), false);
  assert.strictEqual(draws(null), false);
});

test('a hidden screen draws nothing, a shown one does', () => {
  const box = (shown) => el('DIV', {shown, style: {backgroundColor: 'rgb(20, 20, 20)'}});
  assert.strictEqual(draws(el('BODY', {children: [box(false)]})), false, 'display:none or opacity 0');
  assert.strictEqual(draws(el('BODY', {children: [el('DIV', {rect: [0, 0, 0, 0], style: {backgroundColor: 'red'}})]})), false, 'no size');
  assert.strictEqual(draws(el('BODY', {children: [el('DIV', {rect: [900, 0, 100, 100], style: {backgroundColor: 'red'}})]})), false, 'off screen');
  assert.strictEqual(draws(el('BODY', {children: [box(true)]})), true);
});

test('text, pictures, borders and images count', () => {
  assert.strictEqual(draws(el('BODY', {children: [el('P', {text: 'Choose a character'})]})), true);
  assert.strictEqual(draws(el('BODY', {children: [el('P', {text: '   '})]})), false, 'blank text');
  assert.strictEqual(draws(el('BODY', {children: [el('P', {text: 'x', style: {color: 'rgba(0, 0, 0, 0)'}})]})), false, 'see-through text');
  assert.strictEqual(draws(el('BODY', {children: [el('IMG')]})), true);
  assert.strictEqual(draws(el('BODY', {children: [el('svg')]})), true);
  assert.strictEqual(draws(el('BODY', {style: {backgroundImage: 'url(bg.png)'}})), true);
  assert.strictEqual(draws(el('BODY', {style: {borderTopWidth: '2px', borderTopStyle: 'solid'}})), true);
});

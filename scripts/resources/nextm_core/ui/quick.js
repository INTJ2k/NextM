// The quick menu (F1): a wheel of sectors beside the character, after the one of ox_lib, in our colours. Pointing
// towards a choice chooses it, a click takes it; a click on the hub or the right button goes a step back.
// client/quick.luau says what is in it and does it. The vehicle's list is a panel instead, with all of it at once.
'use strict';

(() => {
  const { h, t, list, text, svg, handlers, post } = UI;
  const root = document.getElementById('quick');
  root.tabIndex = -1;
  const TURN = Math.PI * 2;
  let items = [];
  let name = '';
  let deep = false;
  let chosen = null; // the id; '' is the hub, null nothing yet
  let marks = [];
  let wheel = null;
  let panel = null; // {told, spots: [{id, x, y, el}]} while the vehicle's is open

  // Where things are: the wheel is 100 wide in its own measure, its middle at 0 0, angles from the top, clockwise.
  const OUTER = 55;
  const INNER = 23.5;
  const HUB = 21.15;
  const MIDDLE = (OUTER + INNER) / 2;
  const SCALE = 3.6; // that measure on a screen 1080 high
  const near = (n) => +n.toFixed(3);
  const spot = (angle, r) => [near(Math.sin(angle) * r), near(-Math.cos(angle) * r)];
  const arc = (from, to, r) => `M${spot(from, r)}A${r} ${r} 0 ${to - from > Math.PI ? 1 : 0} 1 ${spot(to, r)}`;
  const sector = (from, to) => `${arc(from, to, OUTER)}L${spot(to, INNER)}A${INNER} ${INNER} 0 ${to - from > Math.PI ? 1 : 0} 0 ${spot(from, INNER)}Z`;

  // A name in two or three short lines.
  function lines(label) {
    const out = [''];
    for (const word of label.split(' ')) {
      const last = out[out.length - 1];
      if (last && last.length + word.length + 1 > 12) out.push(word); else out[out.length - 1] = last ? `${last} ${word}` : word;
    }
    return out.slice(0, 3);
  }
  const write = (x, y, size, rows) => {
    const el = svg('text', { class: 'name', x, y: near(y), 'font-size': size });
    rows.forEach((row, i) => {
      const part = svg('tspan', { x, dy: i ? '1.02em' : 0 });
      part.textContent = row;
      el.append(part);
    });
    return el;
  };

  function choose(id) {
    chosen = id;
    for (const mark of marks) mark.el.toggleAttribute('data-chosen', mark.id === id);
    if (panel) tellPanel();
  }

  // ---- the vehicle's panel: five parts of four places
  const PARTS = ['body', 'doors', 'lights', 'seats', 'other'];
  function tellPanel() {
    const item = items.find((i) => i.id === chosen);
    panel.told.replaceChildren(item ? t(`quick_${item.id}`) : '', item && item.on !== undefined && !item.off ? h('b', {}, t(item.group === 'doors' || item.group === 'body' ? (item.on ? 'quick_open' : 'quick_closed') : item.on ? 'quick_on' : 'quick_off')) : '');
  }
  function dressPanel() {
    items.forEach((item, i) => { marks[i].el.toggleAttribute('data-lit', item.on === true); marks[i].el.toggleAttribute('data-off', item.off === true); });
  }
  function buildPanel(car) {
    marks = [];
    const parts = PARTS.map((part, p) => {
      const mine = items.filter((i) => i.group === part);
      return h('div', { class: 'part' }, h('h2', {}, t(`quick_group_${part}`)), h('div', {}, [0, 1, 2, 3].map((n) => {
        const item = mine[n];
        if (!item) return h('span', { class: 'spot none' });
        const el = h('button', { class: 'spot', tabindex: -1, 'aria-label': t(`quick_${item.id}`), onmouseenter: () => choose(item.id), onclick: (e) => { e.stopPropagation(); choose(item.id); take(); } },
          svg('svg', { viewBox: '0 0 24 24', 'aria-hidden': 'true' }, svg('path', { d: ICONS[item.icon] ?? ICONS.gear, 'fill-rule': 'evenodd' })));
        marks.push({ id: item.id, el, x: p * 2 + (n % 2), y: n >> 1 });
        return el;
      })));
    });
    const order = new Map(marks.map((m) => [m.id, m]));
    items = items.filter((i) => order.has(i.id));
    marks = items.map((i) => order.get(i.id));
    panel = { told: h('span', { class: 'told' }) };
    const key = (k, words) => [h('kbd', {}, k), words];
    root.toggleAttribute('data-panel', true);
    root.replaceChildren(h('div', { class: 'crumb' }, h('small', {}, t('quick_menu')), t('quick_vehicle')),
      h('div', { class: 'panel-car' }, h('div', { class: 'plate' }, h('span', { class: 'car' }, car || t('quick_vehicle')), panel.told, h('i', {}), h('i', {})), h('div', { class: 'sections' }, parts)),
      h('div', { class: 'keys' }, key('✥', t('quick_move')), h('i', {}), key('↵', t('quick_take')), h('i', {}), key('⌫', t('quick_back')), h('i', {}), key('Esc', t('quick_shut'))));
    dressPanel();
  }
  // To the next place that way, going round at the ends; over the empty ones.
  function walk(dx, dy) {
    const from = marks.find((m) => m.id === chosen);
    if (!from) { choose(marks[0]?.id ?? null); return; }
    const wide = PARTS.length * 2;
    for (let n = 1; n < wide; n += 1) {
      const x = (from.x + dx * n + wide) % wide;
      const y = (from.y + dy * n + 2) % 2;
      const next = marks.find((m) => m !== from && m.x === x && m.y === y);
      if (next) { choose(next.id); return; }
    }
  }
  const back = () => post('quickBack');
  const take = () => {
    if (chosen === '') back();
    else if (chosen !== null) post('quickPick', { list: name, id: chosen });
  };
  function turn(by) {
    const at = items.findIndex((i) => i.id === chosen);
    choose(items[at < 0 ? (by > 0 ? 0 : items.length - 1) : (at + by + items.length) % items.length].id);
  }

  const layer = UI.layer(root, 25, {
    steps: true,
    focus: () => root.focus({ preventScroll: true }),
    key: (action) => {
      if (action === 'escape') post('quickClose');
      else if (action === 'back' || action === 'erase') back();
      else if (action === 'accept') take();
      else if (panel) { if (action === 'right' || action === 'left') walk(action === 'right' ? 1 : -1, 0); else if (action === 'up' || action === 'down') walk(0, 1); }
      else if (action === 'right' || action === 'down') turn(1);
      else if (action === 'left' || action === 'up') turn(-1);
      return true;
    },
  });

  // Where the mouse points: the hub, or the choice that lies that way, however far out.
  function point(e) {
    if (!items.length || !wheel) return;
    const middle = wheel.getBoundingClientRect();
    const x = e.clientX - middle.left;
    const y = e.clientY - middle.top;
    const inside = Math.hypot(x, y) < HUB * SCALE * innerHeight / 1080;
    const id = inside ? '' : items[Math.round(((Math.atan2(x, -y) + TURN) % TURN) / TURN * items.length) % items.length].id;
    if (id !== chosen) choose(id);
  }
  root.addEventListener('pointermove', point);
  root.addEventListener('click', (e) => { if (panel) return; point(e); take(); });
  root.addEventListener('wheel', (e) => { if (items.length && !panel) turn(e.deltaY > 0 ? 1 : -1); }, { passive: true });
  root.addEventListener('contextmenu', (e) => e.preventDefault());
  root.addEventListener('mouseup', (e) => { if (e.button === 2) back(); });

  // A mouse with one of its buttons pressed.
  const mouse = (right) => svg('svg', { class: 'mouse', viewBox: '0 0 20 26', 'aria-hidden': 'true' },
    svg('path', { class: 'press', d: right ? 'M10 2H11A7 7 0 0 1 18 9V11H10Z' : 'M10 2H9A7 7 0 0 0 2 9V11H10Z' }),
    svg('path', { class: 'shape', d: 'M9 2H11A7 7 0 0 1 18 9V17A7 7 0 0 1 11 24H9A7 7 0 0 1 2 17V9A7 7 0 0 1 9 2ZM10 2V11M2 11H18' }));

  function build() {
    const step = TURN / items.length;
    const gap = items.length > 1 ? Math.min(.06, step * .1) : .0001;
    const ring = svg('svg', { class: 'sectors', viewBox: '-60 -60 120 120', 'aria-hidden': 'true' });
    const hub = svg('g', { class: 'hub' }, svg('circle', { r: HUB }), write(0, 1.9, 5.4, [t(deep ? 'quick_back' : 'quick_menu')]));
    marks = [{ id: '', el: hub }];
    items.forEach((item, i) => {
      const from = step * (i - .5) + gap / 2;
      const to = step * (i + .5) - gap / 2;
      const [x, y] = spot(step * i, MIDDLE);
      const rows = lines(t(`quick_${text(item.id)}`));
      const size = 11;
      const el = svg('g', { class: 'pick' },
        svg('path', { class: 'sector', d: sector(from, to) }),
        svg('path', { class: 'edge', d: arc(from, to, INNER) }),
        svg('path', { class: 'edge', d: arc(from, to, HUB) }),
        svg('svg', { class: 'icon', x: x - size / 2, y: near(y - size * .5 - 1.3 - rows.length * 1.55), width: size, height: size, viewBox: '0 0 24 24' },
          svg('path', { d: ICONS[item.icon] ?? ICONS.gear, 'fill-rule': 'evenodd' })),
        write(x, y + 7.6 - rows.length * 1.55, rows.length > 1 ? 3.75 : 4.1, rows),
        svg('circle', { class: 'lamp', cx: spot(step * i, OUTER - 4)[0], cy: spot(step * i, OUTER - 4)[1], r: 1.3 }));
      el.toggleAttribute('data-lit', item.on === true);
      marks.push({ id: item.id, el });
      ring.append(el);
    });
    ring.append(hub);
    wheel = h('div', { class: 'wheel' }, ring);
    root.replaceChildren(wheel, h('div', { class: 'keys' }, mouse(false), t('quick_take'), h('i', {}), mouse(true), t(deep ? 'quick_back' : 'quick_shut')));
  }

  handlers.quick = (message) => {
    if (message.open !== true) {
      items = []; name = ''; chosen = null; wheel = null; panel = null;
      root.removeAttribute('data-panel');
      root.replaceChildren();
      layer.hide();
      return;
    }
    const next = list(message.items);
    const same = message.list === name && next.length === items.length && next.every((item, i) => item.id === items[i].id);
    items = next; name = text(message.list); deep = message.deep === true;
    if (same && panel) dressPanel();
    else if (same) {
      // Only a lamp: nothing moves.
      items.forEach((item, i) => marks[i + 1].el.toggleAttribute('data-lit', item.on === true));
    } else {
      chosen = null; wheel = null; panel = null;
      root.removeAttribute('data-panel');
      if (name === 'vehicle') { buildPanel(text(message.name)); chosen = (marks.find((m) => !m.el.hasAttribute('data-off')) ?? marks[0])?.id ?? null; } else build();
    }
    choose(chosen);
    if (!layer.open) layer.show();
  };
})();
/* XEL framework (https://github.com/xel-framework/xel). Copyright (c) the XEL authors. LGPL-3.0-or-later: see LICENSE. */
// The inventory: big square slots in the middle (the open container's beside yours), the kinds of things over them,
// and a bar under them with the name of the chosen one. What can be done with an item is in a menu on it: the right
// mouse button, Enter, or A on a controller.
// The page never changes a slot by itself: it asks, and draws the `inventory` message that comes back.
'use strict';

(() => {
  const { t, h, text, list, number } = UI;
  const root = document.getElementById('inventory');
  const dragLayer = document.getElementById('drag');
  const COLUMNS = 6;
  const columns = () => COLUMNS;
  // The tabs, and the kinds of things in each. "all" shows the slots as they are; the others only what is in them.
  const TABS = { all: null, food: ['food', 'drink'], care: ['care'], weapon: ['weapon'], gear: ['gear'], other: ['other'] };
  const GLYPHS = { food: 'bread', drink: 'drop', care: 'heart', weapon: 'gun', gear: 'toolbox', other: 'parcel' };

  let data = null; // {player, other, nearby, drop}
  const trays = {}; // side -> {el, grid, slots, ...}
  let details = null;
  let menu = null; // what can be done with the chosen item
  let menuAt = null; // {x, y} where it was opened; null: shut
  let at = { side: 'player', slot: 1 }; // the chosen slot
  let panel = ''; // '', split, give, drop, destroy
  let amount = 1;
  let carry = null; // {side, slot, count}: picked up with the keyboard or a controller
  let drag = null;
  let pending = false;
  let asked = null; // {side, slot}: where the thing was that was just moved, in case it stays there
  let error = '';
  let tab = 'all';
  let tabs = null;
  let peek = null; // {side, slot} under the mouse: the bar tells about it, nothing else changes

  const layer = UI.layer(root, 10, { key: onKey, letter: onLetter, focus: () => focusSlot() });

  const inv = (side) => (side === 'other' ? data?.other : data?.player);
  const itemAt = (side, slot) => inv(side)?.items.find((i) => i.slot === slot) ?? null;
  const shown = (side, slot) => {
    if (tab === 'all') return slot >= 1 && slot <= (inv(side)?.slots ?? 0);
    const item = itemAt(side, slot);
    return !!item && TABS[tab].includes(itemKind(item));
  };
  const visible = (side) => Array.from({ length: inv(side)?.slots ?? 0 }, (_, i) => i + 1).filter((slot) => shown(side, slot));
  const chosen = () => (shown(at.side, at.slot) ? itemAt(at.side, at.slot) : null);
  const otherSide = (side) => (side === 'player' ? 'other' : 'player');

  // ---------------------------------------------------------------- trays

  function buildTray(side) {
    const tray = {
      title: h('h2'),
      used: h('span', { class: 'used' }),
      fill: h('i'),
      grid: h('div', { class: 'slots', role: 'group' }),
      slots: [],
      drawn: [],
    };
    tray.gauge = h('div', { class: 'track', 'aria-hidden': 'true' }, tray.fill);
    tray.none = h('p', { class: 'none', hidden: true }, t('inventory_none'));
    tray.el = h('section', { class: 'tray', 'data-side': side },
      tray.title, tray.grid, tray.none, h('footer', {}, tray.gauge, tray.used));
    return tray;
  }

  function buildSlot(side, slot) {
    const button = h('button', { class: 'tile empty', 'data-side': side, 'data-slot': slot });
    button.addEventListener('focus', () => pick(side, slot));
    button.addEventListener('click', (e) => onSlotClick(e, side, slot));
    button.addEventListener('dblclick', () => { if (side === 'player') use(); });
    button.addEventListener('contextmenu', (e) => { e.preventDefault(); pick(side, slot); openMenu({ x: e.clientX, y: e.clientY }); });
    button.addEventListener('pointerdown', (e) => onGrab(e, side, slot));
    button.addEventListener('pointerenter', (e) => { if (e.pointerType === 'mouse' && !drag && !carry && !menuAt) { peek = { side, slot }; drawDetails(); } });
    button.addEventListener('pointerleave', () => { if (peek) { peek = null; drawDetails(); } });
    return button;
  }

  const contents = (item, n) => [
    UI.picture(text(item.name)),
    ...(n > 1 ? [h('span', { class: 'count' }, UI.count(n))] : [])];
  // An item in the hand: under the pointer, or over the slot it would go to.
  const badge = (item) => (item.drawn ? h('span', { class: 'drawn' }, t('inventory_drawn')) : null);
  const lifted = (item, n) => h('span', { class: 'tile lifted', 'data-kind': itemKind(item) }, contents(item, n));

  function drawTray(side) {
    const tray = trays[side];
    const box = inv(side);
    tray.title.textContent = text(box.label) || t('inventory_title');
    tray.used.textContent = t('inventory_weight', { used: UI.weight(box.weight), max: UI.weight(box.maxWeight) });
    const load = box.maxWeight > 0 ? Math.min(1, box.weight / box.maxWeight) : 0;
    tray.fill.style.width = `${load * 100}%`;
    tray.gauge.dataset.level = load >= 0.98 ? 'full' : load >= 0.85 ? 'high' : 'fine';
    while (tray.slots.length < box.slots) {
      const button = buildSlot(side, tray.slots.length + 1);
      tray.slots.push(button);
      tray.grid.append(button);
    }
    while (tray.slots.length > box.slots) { tray.slots.pop().remove(); tray.drawn.length = tray.slots.length; }
    tray.slots.forEach((button, i) => {
      const item = itemAt(side, i + 1);
      button.hidden = !shown(side, i + 1);
      const left = item && carry?.side === side && carry.slot === i + 1 ? item.count - carry.count : item?.count;
      const key = item ? `${UI.style}|${item.name}|${item.kind}|${item.label}|${left}|${item.usable}|${item.drawn}` : '';
      if (tray.drawn[i] === key) return;
      tray.drawn[i] = key;
      button.replaceChildren(...(item ? [...contents(item, left), badge(item)].filter(Boolean) : []));
      button.classList.toggle('empty', !item);
      if (item) button.dataset.kind = itemKind(item);
      else delete button.dataset.kind;
      button.setAttribute('aria-label', item ? `${text(item.label)}, ${item.count}` : t('inventory_slot_empty'));
      button.toggleAttribute('data-gone', left === 0);
    });
    tray.none.hidden = tray.slots.some((button) => !button.hidden);
  }

  // ---------------------------------------------------------------- tabs

  function buildTabs() {
    return h('nav', { class: 'kinds', role: 'tablist' }, Object.keys(TABS).map((name) =>
      h('button', { 'data-tab': name, role: 'tab', tabindex: -1, onclick: () => setTab(name) }, h('span', {}, t(`inventory_tab_${name}`)))));
  }

  function drawTabs() {
    for (const button of tabs.children) button.setAttribute('aria-selected', String(button.dataset.tab === tab));
  }

  function setTab(name, stay = false) {
    if (carry || drag) return;
    tab = name;
    panel = '';
    menuAt = null;
    error = '';
    drawAll();
    if (stay) focusTab(); else focusSlot();
  }

  const focusTab = () => UI.focus(tabs.querySelector(`[data-tab="${tab}"]`));
  function turnTab(by, stay) {
    const names = Object.keys(TABS);
    setTab(names[(names.indexOf(tab) + by + names.length) % names.length], stay);
  }

  // The chosen slot is always one that is to be seen, when there is any.
  function settle() {
    if (shown(at.side, at.slot)) return;
    for (const side of [at.side, otherSide(at.side)]) {
      const slots = visible(side);
      if (slots.length) { at = { side, slot: slots.find((slot) => side === at.side && slot >= at.slot) ?? slots[side === at.side ? slots.length - 1 : 0] }; return; }
    }
  }

  let hand = null; // {el, key}: made once for what is carried, then moved from slot to slot
  function drawMarks() {
    const key = carry ? `${carry.side}|${carry.slot}|${carry.count}` : '';
    if (hand?.key !== key) {
      hand?.el.remove();
      hand = carry ? { key, el: lifted(itemAt(carry.side, carry.slot), carry.count) } : null;
    }
    for (const side of Object.keys(trays)) {
      trays[side].slots.forEach((button, i) => {
        const here = at.side === side && at.slot === i + 1;
        if (button.hasAttribute('data-cur') !== here) button.toggleAttribute('data-cur', here);
        if (here && hand && hand.el.parentNode !== button) button.append(hand.el);
      });
    }
  }

  // ---------------------------------------------------------------- the card

  // What can be done with the chosen item: [key, words, picture, run], the main things first.
  function actions() {
    const item = chosen();
    if (!item) return { main: [], minor: [] };
    const there = data[otherSide(at.side)];
    const move = ['secondary', t('inventory_move'), 'move', pickUp];
    const split = item.count > 1 ? ['split', t('inventory_split'), 'split', () => openPanel('split', Math.floor(item.count / 2))] : null;
    if (at.side === 'other') {
      return { main: [['send', t('inventory_take'), 'check', () => send(item.count)]], minor: [move, split].filter(Boolean) };
    }
    return {
      main: [
        item.usable ? ['use', t(item.drawn ? 'inventory_stow' : 'inventory_use'), 'check', use] : null,
        ['give', t('inventory_give'), 'people', () => openPanel('give', 1)],
        data.drop ? ['drop', t('inventory_drop'), 'parcel', () => (item.count > 1 ? openPanel('drop', item.count) : drop(1))] : null,
        ['destroy', t('inventory_destroy'), 'trash', () => openPanel('destroy', item.count)]].filter(Boolean),
      minor: [
        there ? ['send', t('inventory_put_in', { label: text(there.label) }), 'send', () => send(item.count)] : null,
        move, split].filter(Boolean),
    };
  }

  function drawDetails() {
    const item = carry ? itemAt(carry.side, carry.slot) : (peek && itemAt(peek.side, peek.slot)) || chosen();
    const say = carry ? t('inventory_moving', { label: text(item.label) }) : item ? '' : t('inventory_pick');
    details.replaceChildren(...[
      item ? describe(item, carry ? carry.count : item.count, say) : h('p', { class: 'say' }, say),
      error ? h('p', { class: 'error', role: 'alert' }, error) : null].filter(Boolean));
    drawMenu();
  }

  function drawMenu() {
    const item = chosen();
    if (!menuAt || carry || !item) { menuAt = null; menu.hidden = true; menu.replaceChildren(); return; }
    if (panel) {
      const { inside, buttons } = drawPanel(item);
      menu.replaceChildren(h('h3', {}, t(`inventory_${panel}`)), ...inside.filter(Boolean), ...buttons.filter(Boolean));
    } else {
      const { main, minor } = actions();
      const last = main.filter(([key]) => key === 'destroy');
      menu.replaceChildren(...[...main.filter((a) => !last.includes(a)), ...minor, ...last].map(row));
    }
    menu.hidden = false;
    // Beside the pointer, and whole on the screen.
    const { offsetWidth: w, offsetHeight: high } = menu;
    menu.style.left = `${Math.max(8, Math.min(menuAt.x, window.innerWidth - w - 8))}px`;
    menu.style.top = `${Math.max(8, Math.min(menuAt.y, window.innerHeight - high - 8))}px`;
  }

  const row = ([key, label, picture, run]) => h('button', { class: `pick action${key === 'destroy' ? ' danger' : ''}`, 'data-action': key, role: 'menuitem', onclick: run }, icon(picture), label);

  function openMenu(where) {
    if (carry || pending) return;
    panel = '';
    error = '';
    menuAt = chosen() ? where : null;
    drawDetails();
    if (menuAt) UI.focus(menu.querySelector('.action')); else focusSlot();
  }

  function closeMenu() {
    if (!menuAt) return;
    menuAt = null;
    panel = '';
    drawMenu();
  }

  // What sort of thing it is, its name, a line about it, and on the other side how many and how heavy.
  function describe(item, n, say) {
    const kind = itemKind(item);
    const word = t(`kind_${kind}`);
    return h('div', { class: 'info', 'data-kind': kind },
      h('i', { class: 'mark' }, icon(GLYPHS[kind] ?? 'parcel')),
      h('h2', {}, h('span', {}, text(item.label) || text(item.name)), h('small', {}, word)),
      h('p', { class: 'sub' }, say || text(item.description) || '\u00a0'),
      h('div', { class: 'facts' },
        extras(item.metadata).map(([name, value]) => h('span', {}, `${name} `, h('b', {}, value))),
        n > 1 ? h('span', {}, h('b', {}, `× ${UI.count(n)}`)) : null,
        item.weight > 0 ? h('span', {}, h('b', {}, UI.weight(item.weight * n))) : null));
  }

  // Item data a script put there, such as a serial number. Only plain values, and only those with a
  // string `meta_<key>`: the rest is the script's own business.
  function extras(metadata) {
    if (!metadata || typeof metadata !== 'object') return [];
    return Object.entries(metadata)
      .filter(([key, value]) => UI.has(`meta_${key}`) && ['string', 'number'].includes(typeof value))
      .slice(0, 6).map(([key, value]) => [t(`meta_${key}`), String(value)]);
  }

  // Words with the amount in them. They follow it while it is typed: nothing is drawn again under the player's
  // hands, so the field keeps its caret and a click on a button lands.
  let follow = [];
  function words(make) {
    const node = document.createTextNode('');
    const write = () => { node.data = make(UI.count(amount)); };
    follow.push(write);
    write();
    return node;
  }

  // Split, give or destroy: what goes in the card, and the buttons.
  function drawPanel(item) {
    const there = data[otherSide(at.side)];
    const button = (kind, label, run, disabled = false) => h('button', { class: `button action ${kind}`, onclick: run, disabled }, label);
    follow = [];
    if (panel === 'split') {
      const free = freeSlot(at.side);
      return {
        inside: [stepper(item.count - 1), free ? null : h('p', { class: 'say' }, t('inventory_no_room', { label: text(inv(at.side).label) }))],
        buttons: [
          button('primary', words((n) => t('inventory_split_do', { n })), splitOff, !free),
          there ? button('', words((n) => (at.side === 'player'
            ? t('inventory_put_in_n', { n, label: text(there.label) }) : t('inventory_take_n', { n }))), () => send(amount)) : null],
      };
    }
    const steps = item.count > 1 ? stepper(item.count) : null;
    if (panel === 'drop') {
      return {
        inside: [steps, h('p', { class: 'say' }, t('inventory_drop_text'))],
        buttons: [button('primary', words((n) => t('inventory_drop_do', { n })), () => drop(amount))],
      };
    }
    if (panel === 'destroy') {
      return {
        inside: [steps, h('p', { class: 'say' }, t('inventory_destroy_text'))],
        buttons: [button('danger', words((n) => t('inventory_destroy_do', { n })), destroy)],
      };
    }
    if (!data.nearby.length) return { inside: [h('p', { class: 'say' }, t('inventory_give_nobody'))], buttons: [] };
    return {
      inside: [steps, h('p', { class: 'say' }, words((n) => t('inventory_give_to', { n }))),
        h('div', { class: 'people' }, data.nearby.map((person) => h('button', { class: 'row action', onclick: () => give(person.id) },
          h('span', { class: 'name' }, text(person.name)), h('span', { class: 'aside' }, t('hud_id', { id: text(person.id) })))))],
      buttons: [],
    };
  }

  // An amount from 1 to max. Left and right change it on the field itself, so a controller can too.
  function stepper(max) {
    const read = () => Math.max(1, Math.min(max, parseInt(field.value, 10) || 1));
    const take = (n) => { amount = Math.max(1, Math.min(max, n)); for (const write of follow) write(); };
    const set = (n) => { take(n); field.value = String(amount); };
    const field = h('input', {
      type: 'text', inputmode: 'numeric', maxlength: 7, value: String(amount), 'data-step': 'field', 'aria-label': t('inventory_count'),
      oninput: () => take(read()),
      onchange: () => set(read()),
      onfocus: () => field.select(),
    });
    field.onAct = (act) => {
      const by = { left: -1, right: 1, page_up: 10, page_down: -10 }[act];
      if (by) { set(read() + by); field.select(); } else if (act === 'accept' && UI.input !== 'pad') {
        set(read());
        UI.step(menu, 'down');
      } else return false;
      return true;
    };
    const turn = (sign, label, by) => h('button', { class: 'turn', 'aria-label': label, tabindex: -1, onclick: () => { set(read() + by); UI.focus(field); } }, sign);
    return h('div', { class: 'stepper' },
      turn('−', t('inventory_less'), -1), field, turn('+', t('inventory_more'), 1),
      h('button', { class: 'all', 'data-step': 'all', onclick: () => set(max) }, t('inventory_all')));
  }

  // ---------------------------------------------------------------- choosing

  function pick(side, slot) {
    if (at.side === side && at.slot === slot) return;
    at = { side, slot };
    if (!pending) error = '';
    panel = '';
    menuAt = null;
    drawMarks();
    if (!carry) drawDetails(); // what is carried stays the same wherever it goes
  }

  function focusSlot() {
    if (shown(at.side, at.slot)) UI.focus(trays[at.side]?.slots[at.slot - 1]);
    else if (tabs) focusTab();
  }

  // From the keyboard or a controller: on the slot itself.
  function focusActions() {
    const box = trays[at.side].slots[at.slot - 1].getBoundingClientRect();
    openMenu({ x: box.left + box.width * 0.6, y: box.top + box.height * 0.5 });
  }

  function openPanel(name, n) {
    if (!chosen()) return;
    error = '';
    panel = name;
    amount = Math.max(1, n);
    if (!menuAt) {
      const box = trays[at.side].slots[at.slot - 1].getBoundingClientRect();
      menuAt = { x: box.left + box.width * 0.6, y: box.top + box.height * 0.5 };
    }
    drawDetails();
    if (!UI.focus(menu.querySelector('[data-step="field"]') ?? menu.querySelector('.action'))) focusSlot();
  }

  function closePanel() {
    const last = panel;
    panel = '';
    error = '';
    drawDetails();
    UI.focus(menu.querySelector(`[data-action="${last}"]`) ?? menu.querySelector('.action'));
  }

  // ---------------------------------------------------------------- requests

  async function request(route, body, then) {
    if (pending) return;
    pending = true;
    error = '';
    root.dataset.pending = '';
    const answer = await UI.post(route, body);
    pending = false;
    delete root.dataset.pending;
    if (!layer.open) return;
    const inMenu = menu.contains(document.activeElement);
    if (answer.ok) { panel = ''; then?.(); } else error = UI.errorText(answer.error);
    if (!panel) menuAt = null; // a form that was refused stays, with what was typed in it
    drawAll();
    if (inMenu && !menuAt) focusSlot();
  }

  function use() {
    const item = chosen();
    if (at.side !== 'player' || !item?.usable) return;
    request('inventoryUse', { slot: item.slot });
  }

  function give(target) {
    request('inventoryGive', { slot: at.slot, count: amount, target });
  }

  function destroy() {
    request('inventoryDestroy', { slot: at.slot, count: amount });
  }

  // On the ground where they stand.
  function drop(n, slot = at.slot) {
    request('inventoryDrop', { slot, count: n });
  }

  function move(from, to, n, follow) {
    if (from.side === to.side && from.slot === to.slot) return;
    request('inventoryMove', { from: from.side, fromSlot: from.slot, to: to.side, toSlot: to.slot, count: n },
      () => { if (follow) { asked = { side: from.side, slot: from.slot }; at = { side: to.side, slot: to.slot }; } });
  }

  function freeSlot(side) {
    const box = inv(side);
    const taken = new Set(box.items.map((i) => i.slot));
    for (let slot = 1; slot <= box.slots; slot += 1) if (!taken.has(slot)) return slot;
    return 0;
  }

  // To the other side, wherever it fits: the server chooses the slot (0), as it alone knows which things are alike.
  function send(n, from = at) {
    const item = itemAt(from.side, from.slot);
    const side = otherSide(from.side);
    if (!item || !data[side]) return;
    if (freeSlot(side) || inv(side).items.some((i) => i.name === item.name)) move({ ...from }, { side, slot: 0 }, n, false);
    else { error = t('inventory_no_room', { label: text(inv(side).label) }); panel = ''; menuAt = null; drawDetails(); focusSlot(); }
  }

  function splitOff() {
    const slot = freeSlot(at.side);
    if (slot) move({ ...at }, { side: at.side, slot }, amount, true);
  }

  // ---------------------------------------------------------------- carrying with the keyboard or a controller

  function pickUp() {
    const item = chosen();
    if (!item || pending) return;
    tab = 'all'; // it can go to any slot
    peek = null;
    carry = { ...at, count: item.count };
    menuAt = null;
    panel = '';
    error = '';
    drawAll();
    focusSlot();
  }

  function dropCarry() {
    if (!carry) return;
    at = { side: carry.side, slot: carry.slot };
    carry = null;
    drawAll();
    focusSlot();
  }

  function putDown() {
    const from = carry;
    if (!from) return;
    carry = null;
    const to = { ...at };
    drawAll();
    focusSlot();
    move(from, to, from.count, true);
  }

  // ---------------------------------------------------------------- mouse

  function onSlotClick(e, side, slot) {
    pick(side, slot);
    if (carry) putDown();
    else if (e.shiftKey && itemAt(side, slot)) send(itemAt(side, slot).count);
  }

  // Own drag and drop on pointer events: the browser's is not reliable in a page composed over a game.
  function onGrab(e, side, slot) {
    const item = itemAt(side, slot);
    if (e.button !== 0 || !item || carry || pending) return;
    drag = { side, slot, x: e.clientX, y: e.clientY, count: e.shiftKey ? Math.ceil(item.count / 2) : item.count, live: false, over: null };
  }

  function dropTarget(x, y) {
    const el = document.elementFromPoint(x, y);
    const slot = el?.closest?.('[data-slot]');
    if (slot) return { side: slot.dataset.side, slot: Number(slot.dataset.slot), el: slot };
    const tray = el?.closest?.('.tray');
    if (tray) return { side: tray.dataset.side, slot: 0, el: tray };
    // Let go of outside of everything: on the ground.
    return data.drop && drag.side === 'player' && !(el && details.contains(el)) ? { side: 'ground', slot: 0, el: root } : null;
  }

  function endDrag() {
    drag?.over?.el.removeAttribute('data-over');
    if (drag?.live) trays[drag.side]?.slots[drag.slot - 1]?.removeAttribute('data-dragged');
    dragLayer.replaceChildren();
    drag = null;
  }

  window.addEventListener('pointermove', (e) => {
    if (!drag) return;
    if (!drag.live) {
      if (Math.hypot(e.clientX - drag.x, e.clientY - drag.y) < 6) return;
      const item = itemAt(drag.side, drag.slot);
      if (!item) { endDrag(); return; }
      drag.live = true;
      const from = trays[drag.side].slots[drag.slot - 1];
      from.setAttribute('data-dragged', '');
      pick(drag.side, drag.slot);
      drag.ghost = lifted(item, drag.count);
      drag.ghost.style.width = `${from.offsetWidth}px`;
      drag.ghost.style.height = `${from.offsetHeight}px`;
      peek = null;
      dragLayer.replaceChildren(drag.ghost);
    }
    drag.ghost.style.transform = `translate(${e.clientX}px, ${e.clientY}px) translate(-50%, -50%)`;
    const over = dropTarget(e.clientX, e.clientY);
    if (over?.el !== drag.over?.el) {
      drag.over?.el.removeAttribute('data-over');
      over?.el.setAttribute('data-over', '');
      drag.over = over;
    }
    // Near the top or bottom of a long tray: scroll it.
    const grid = over && trays[over.side]?.grid;
    if (grid) {
      const box = grid.getBoundingClientRect();
      if (e.clientY < box.top + 24) grid.scrollTop -= 12;
      else if (e.clientY > box.bottom - 24) grid.scrollTop += 12;
    }
  });

  window.addEventListener('pointerup', (e) => {
    if (!drag) return;
    const { live, side, slot, count } = drag;
    const over = live ? dropTarget(e.clientX, e.clientY) : null;
    endDrag();
    if (!live) return;
    // A drag that ends where it began is followed by a click at once; don't let it act as well.
    const swallow = (click) => click.stopPropagation();
    window.addEventListener('click', swallow, { capture: true });
    setTimeout(() => window.removeEventListener('click', swallow, { capture: true }), 0);
    if (!over) return;
    if (over.side === 'ground') drop(count, slot);
    else if (over.slot) move({ side, slot }, over, count, true);
    else if (over.side !== side) send(count, { side, slot });
  });
  window.addEventListener('pointercancel', endDrag);

  // ---------------------------------------------------------------- keyboard and controller

  // A press anywhere else shuts the menu, and is still a press there.
  window.addEventListener('pointerdown', (e) => {
    if (!menuAt || menu.contains(e.target)) return;
    closeMenu();
    if (!e.target.closest?.('[data-slot]')) focusSlot();
  }, true);

  function onKey(act, el) {
    if (act === 'back') {
      if (drag) endDrag();
      else if (carry) dropCarry();
      else if (panel) closePanel();
      else if (menuAt) { closeMenu(); focusSlot(); }
      else close();
      return true;
    }
    const onSlot = el?.dataset.slot !== undefined;
    if (act === 'tertiary') { if (onSlot && !carry) use(); return true; }
    if (act === 'secondary') {
      if (!onSlot) return UI.input === 'pad';
      if (carry) putDown(); else pickUp();
      return true;
    }
    if (act === 'delete') { if (onSlot && !carry && at.side === 'player' && chosen()) openPanel('destroy', chosen().count); return true; }
    if (['page_up', 'page_down'].includes(act) && !panel) { turnTab(act === 'page_up' ? -1 : 1); return true; }
    if (!el) { if (act !== 'accept') focusSlot(); return act !== 'accept'; }
    if (el.dataset.tab) {
      if (act === 'left' || act === 'right') turnTab(act === 'left' ? -1 : 1, true);
      else if (act === 'down' && (shown(at.side, at.slot))) focusSlot();
      else return act !== 'accept';
      return true;
    }
    if (!onSlot) {
      if (!['up', 'down', 'left', 'right'].includes(act)) return false;
      UI.step(menu, act);
      return true;
    }
    if (act === 'accept') {
      if (carry) putDown();
      else if (chosen()) focusActions();
      return true;
    }
    return walk(act);
  }

  // Slots sit in rows of six, only those of the open tab; the trays stand side by side, and the tabs are above.
  function walk(act) {
    const slots = visible(at.side);
    const last = slots.length - 1;
    let i = slots.indexOf(at.slot);
    const column = i % COLUMNS;
    let { side } = at;
    let slot = 0;
    if (act === 'left') {
      if (column > 0) i -= 1;
      else if (side === 'other') { side = 'player'; slot = across('other', 'player', COLUMNS - 1); }
    } else if (act === 'right') {
      if (column < COLUMNS - 1 && i < last) i += 1;
      else if (side === 'player' && data.other) { side = 'other'; slot = across('player', 'other', 0); }
    } else if (act === 'up') {
      if (i < COLUMNS) { if (!carry) focusTab(); return true; }
      i -= COLUMNS;
    } else if (act === 'down') {
      if (i + COLUMNS <= last) i += COLUMNS;
    } else if (act === 'home') i = 0;
    else if (act === 'end') i = last;
    else return false;
    if (side === at.side) slot = slots[i];
    if (slot) UI.focus(trays[side].slots[slot - 1]);
    return true;
  }

  const within = (n, low, high) => Math.max(low, Math.min(high, n));

  // The slot straight across, as seen on screen: either tray may be scrolled.
  function across(from, to, column) {
    const y = trays[from].slots[at.slot - 1].getBoundingClientRect().top;
    let best = 0;
    let off = Infinity;
    const slots = visible(to);
    slots.forEach((slot, i) => {
      if (i % COLUMNS !== column && i !== slots.length - 1) return;
      const d = Math.abs(trays[to].slots[slot - 1].getBoundingClientRect().top - y);
      if (d < off) { off = d; best = slot; }
    });
    return best;
  }

  // The first row in sight, coming from above; the last one, coming from below.
  function into(to, column, way) {
    const box = trays[to].grid.getBoundingClientRect();
    const seen = trays[to].slots.map((el, i) => [i + 1, el.getBoundingClientRect()])
      .filter(([n, r]) => (n - 1) % columns() === column && r.top >= box.top - 2 && r.bottom <= box.bottom + 2);
    return (way === 'up' ? seen.at(-1) : seen[0])?.[0] ?? Math.min(column + 1, trays[to].slots.length);
  }

  // With `free` the player walks meanwhile and the keys are the game's. Only a field that is clicked asks for them.
  let free = false;
  let typing = false;
  function keys(on) {
    if (typing === on || (on && !free)) return; // given back in any case
    typing = on;
    UI.post('inventoryKeys', { on });
  }
  root.addEventListener('pointerdown', (e) => keys(!!e.target.closest?.('input')), true);
  // The page had no keyboard until now: what is typed replaces what is there.
  const whole = () => { const el = document.activeElement; if (typing && root.contains(el) && el.matches('input')) el.select(); };
  root.addEventListener('click', whole);
  window.addEventListener('focus', () => setTimeout(whole, 50));

  function onLetter(key) {
    if (free && !UI.isKey(key, 'inventory')) return false;
    const pressed = key.toLowerCase();
    const is = (name) => t(`key_${name}`).toLowerCase() === pressed;
    if (UI.isKey(key, 'inventory')) { close(); return true; }
    if (carry || panel) return false;
    const { main, minor } = actions();
    const hit = [...main, ...minor].find(([name]) => ['use', 'send', 'split', 'give', 'drop'].includes(name) && is(name));
    if (!hit) return false;
    hit[3]();
    return true;
  }

  function close() {
    hide();
    UI.post('inventoryClose');
  }

  function hide() {
    endDrag();
    carry = null;
    panel = '';
    menuAt = null;
    error = '';
    tab = 'all';
    peek = null;
    data = null;
    layer.hide();
    root.replaceChildren();
    for (const side of Object.keys(trays)) delete trays[side];
  }

  // ---------------------------------------------------------------- messages

  function drawAll() {
    if (!data) return;
    settle();
    drawTabs();
    for (const side of Object.keys(trays)) drawTray(side);
    drawMarks();
    const typing = menu.contains(document.activeElement);
    const key = document.activeElement?.dataset?.action ?? document.activeElement?.dataset?.step;
    drawDetails();
    // Redrawing the details removes the focused button: put the focus back, or on the slot it was about.
    if (typing && layer.open) UI.focus((menuAt && key && menu.querySelector(`[data-action="${key}"], [data-step="${key}"]`)) || (shown(at.side, at.slot) ? trays[at.side].slots[at.slot - 1] : tabs.querySelector(`[data-tab="${tab}"]`)));
    else if (layer.open && UI.isFront(layer) && document.activeElement?.dataset.slot !== undefined) focusSlot();
  }

  function read(box) {
    if (!box || typeof box !== 'object' || Array.isArray(box)) return null;
    return {
      id: box.id,
      label: box.label,
      slots: Math.max(0, Math.min(500, Math.round(number(box.slots)))),
      weight: number(box.weight),
      maxWeight: number(box.maxWeight),
      // `weight` comes for the whole stack; here it is that of one.
      items: list(box.items).map((i) => {
        const count = Math.max(1, number(i.count, 1));
        return { ...i, slot: number(i.slot), count, weight: number(i.weight) / count };
      }),
    };
  }

  // While the player arranges their screen: what is really open, or something to look at, with a container in any case.
  const thing = (slot, name, count = 1) => ({ slot, name, label: t('edit_sample_item'), count, weight: 500 * count });
  const example = (name, label, slots) => ({ id: name, label, slots, weight: 4000, maxWeight: 30000, items: [thing(1, 'phone'), thing(2, 'water', 3), thing(3, 'bread', 2), thing(7, 'medkit')] });
  let open = null; // the last message of one that is open
  let previewing = false;
  const previewed = () => ({ open: true, nearby: [], drop: true, player: open?.player ?? example('pockets', t('edit_pockets'), 30), other: open?.other ?? example('example', t('edit_container'), 30) });

  // true: to be arranged; false: out of the way of the HUD; null: over, back to how it was.
  UI.inventoryPreview = (on) => {
    previewing = on !== null;
    if (on) show(previewed());
    else if (on === null) show(open ?? { open: false });
    root.hidden = on === false || !layer.open;
  };

  UI.handlers.inventory = (message) => {
    open = message.open ? message : null;
    if (!previewing) show(message);
    else if (!root.hidden) show(previewed());
  };

  function show(message) {
    if (!message.open) { if (layer.open) hide(); return; }
    const player = read(message.player);
    if (!player) return;
    const other = read(message.other);
    const fresh = !layer.open || String(data?.other?.id) !== String(other?.id) || !!data?.other !== !!other;
    if (!layer.open) typing = false;
    free = message.free === true;
    root.toggleAttribute('data-free', free);
    const before = chosen();
    data = { player, other, nearby: list(message.nearby), drop: message.drop === true };
    if (fresh) {
      endDrag();
      carry = null;
      panel = '';
      menuAt = null;
      error = '';
      tab = 'all';
      peek = null;
      at = { side: 'player', slot: Math.min(...player.items.map((i) => i.slot), player.slots) || 1 };
      for (const side of Object.keys(trays)) delete trays[side];
      trays.player = buildTray('player');
      if (other) trays.other = buildTray('other');
      tabs = buildTabs();
      details = h('aside', { class: 'bar' });
      menu = h('div', { class: 'context', role: 'menu', hidden: true });
      root.replaceChildren(h('div', { class: other ? 'bag two' : 'bag' }, tabs,
        h('div', { class: 'trays' }, [trays.player.el, trays.other?.el].filter(Boolean)), details), menu);
    } else {
      // The server said no: back to where it still is.
      if (asked && !itemAt(at.side, at.slot) && itemAt(asked.side, asked.slot)) at = asked;
      if (carry) {
        const held = itemAt(carry.side, carry.slot);
        if (!held) carry = null;
        else carry.count = Math.min(carry.count, held.count);
      }
      if (drag && !itemAt(drag.side, drag.slot)) endDrag();
      if (!itemAt(at.side, at.slot) || itemAt(at.side, at.slot).name !== before?.name) { panel = ''; menuAt = null; }
      if (at.slot > inv(at.side).slots) at.slot = 1;
      if (panel) amount = Math.max(1, Math.min(amount, chosen().count - (panel === 'split' ? 1 : 0)));
      if (panel === 'split' && chosen().count < 2) panel = '';
    }
    asked = null;
    drawAll();
    if (fresh) { if (layer.open) focusSlot(); else layer.show(); }
  }

  UI.onInit.push(() => { if (layer.open) drawAll(); });
})();

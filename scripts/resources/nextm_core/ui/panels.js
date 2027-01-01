// The shop and the gestures. Both are asked for as a form (player:input) with a `look`: what they send back goes in
// its fields, and the script that asked checks it. panels.css has their sizes.
'use strict';

(() => {
  const { h, svg, text, list, number, money } = UI;
  const plain = UI.handlers.dialog;
  const LOOKS = { shop: buildShop, emotes: buildEmotes, garage: buildGarage };
  const PATIENCE = 2500; // how long an answered one waits for what comes next
  const root = document.getElementById('panel');
  let open = null; // {id, look, busy, key, letter, land, ...}
  let shift = false;

  const layer = UI.layer(root, 40, {
    key: (action, el) => {
      if (action === 'back') { if (!open?.back?.()) close(); return true; }
      return open?.key?.(action, el) ?? false;
    },
    letter: (c) => open?.letter?.(c) ?? false,
    focus: () => open?.land?.(),
  });
  for (const type of ['keydown', 'keyup']) window.addEventListener(type, (e) => { shift = e.shiftKey; }, true);

  UI.handlers.dialog = (message) => {
    const build = message.open ? LOOKS[message.look] : null;
    if (!build) {
      if (open && (message.open || message.id === undefined || message.id === open.id)) hide();
      return plain(message);
    }
    plain({ open: false });
    const before = open?.look === message.look ? open : null;
    clearTimeout(open?.timer);
    open = { id: message.id, look: message.look, busy: false };
    root.dataset.look = message.look;
    build(message, before);
    layer.show();
    if (before && !root.contains(document.activeElement)) open.land();
  };

  function hide() {
    clearTimeout(open?.timer);
    open = null;
    layer.hide();
    root.replaceChildren();
  }

  function close() {
    if (!open) return;
    const { id } = open;
    hide();
    UI.post('dialogClose', { id });
  }

  async function send(values) {
    const mine = open;
    if (!mine || mine.busy) return;
    mine.busy = true;
    const answer = await UI.post('dialogSubmit', { id: mine.id, values });
    if (open !== mine) return;
    if (answer.ok) mine.timer = setTimeout(() => { if (open === mine) hide(); }, PATIENCE);
    else { mine.busy = false; mine.say?.(UI.errorText(answer.error)); }
  }

  const keyHint = (key, words) => h('span', {}, h('kbd', {}, key), words);
  const hints = (...all) => h('div', { class: 'hints' }, all.map(([key, words]) => keyHint(key, words)));
  const icon = (name) => svg('svg', { class: 'icon', viewBox: '0 0 24 24', 'aria-hidden': 'true' }, svg('path', { d: ICONS[name] ?? ICONS.parcel, 'fill-rule': 'evenodd' }));

  // The picture of a vehicle by its model's hash; the drawing of a car for one we have none of.
  function carPicture(model, other = 'car') {
    const hash = text(model).toLowerCase();
    if (!Object.hasOwn(CARS, hash)) return icon(other);
    const img = h('img', { class: 'car', src: `cars/${CARS[hash]}.webp`, alt: '', draggable: 'false' });
    img.addEventListener('error', () => img.replaceWith(icon(other)), { once: true });
    return img;
  }

  // ---------------------------------------------------------------- the shop

  // message.shop: {name, cash, bank, goods: [{i, name, label, price, max, kind, locked}], kinds: [{id, label, icon}], one}
  // `one`: one thing at a time (a vehicle). The cart goes back as "i:count,i:count", the prices don't.
  const SHELVES = { food: ['Food', 'food'], drink: ['Drinks', 'water'], care: ['Care', 'heart'], weapon: ['Weapons', 'gun'], gear: ['Gear', 'tool'], other: ['Other', 'parcel'] };

  function buildShop(message, before) {
    const shop = message.shop ?? {};
    const self = open;
    const goods = list(shop.goods).map((g) => ({ ...g, kind: text(g.kind) || itemKind({ name: g.name }) }));
    const given = list(shop.kinds);
    const kinds = given.length ? given
      : Object.keys(SHELVES).filter((id) => goods.some((g) => g.kind === id)).map((id) => ({ id, label: SHELVES[id][0], icon: SHELVES[id][1] }));
    self.cart = new Map();
    for (const part of text(shop.cart).split(',')) {
      const [i, n] = part.split(':').map(Number);
      if (n > 0 && goods.some((g) => g.i === i)) self.cart.set(i, n);
    }
    self.kind = kinds.some((k) => k.id === before?.kind) ? before.kind : kinds[0]?.id;
    self.good = before?.good;

    const shelves = h('div', { class: 'shelves' });
    const label = h('div', { class: 'of' });
    const items = h('div', { class: 'items' });
    const lines = h('div', { class: 'cart-lines' });
    const total = h('b', { class: 'val' });
    const toast = h('div', { class: 'toast', role: 'alert' });
    const pays = ['bank', 'cash'].map((account) => h('button', { class: 'pay', 'data-account': account, onclick: () => pay(account) }, `${account} pay`));
    const title = text(shop.name) || text(message.title);

    root.replaceChildren(h('div', { class: 'app' },
      h('div', { class: 'brand' }, h('small', {}, title), h('b', {}, shop.one ? 'Dealer' : 'Store')),
      h('header', {}, h('h1', { id: 'panel-title' }, title), h('i', {}), h('i', {}), h('i', {})),
      shelves, h('div', { class: 'rule one' }), label, items, h('div', { class: 'rule two' }),
      h('section', { class: 'cart' },
        h('div', { class: 'cart-head' }, h('b', {}, shop.one ? 'Your choice' : 'Shopping cart'), h('small', {}, shop.one ? 'Choose how to pay for it' : 'Finalize the purchase of your items')),
        lines,
        h('div', { class: 'sums' }, h('p', {}, 'Bank', h('b', {}, money(number(shop.bank)))), h('p', {}, 'Cash', h('b', {}, money(number(shop.cash))))),
        h('div', { class: 'total' }, h('span', {}, 'Total cost'), total),
        h('div', { class: 'pays' }, pays)),
      hints(['✥', 'Navigate'], ['↵', shop.one ? 'Choose' : 'Add to cart'], ...(shop.one ? [] : [['Shift', '+10']]), ['Esc', 'Close']),
      toast));

    const cost = () => [...self.cart].reduce((sum, [i, n]) => sum + n * goods.find((g) => g.i === i).price, 0);
    self.say = (words) => {
      toast.textContent = words;
      toast.toggleAttribute('data-on', true);
      clearTimeout(self.toast);
      self.toast = setTimeout(() => toast.removeAttribute('data-on'), 2200);
    };

    function put(good, by) {
      if (self.busy) return;
      if (good.locked) { self.say(good.locked); return; }
      if (shop.one) self.cart.clear();
      const had = self.cart.get(good.i) ?? 0;
      const n = Math.max(0, Math.min(number(good.max, 1), had + by));
      if (n === had && by > 0) self.say(`${n} at most`);
      if (n > 0) self.cart.set(good.i, n); else self.cart.delete(good.i);
      drawCart(by > 0 && had === 0 ? good.i : null);
    }

    function pay(account) {
      if (!self.cart.size) { self.say('Your cart is empty'); return; }
      if (cost() > number(shop[account])) { self.say(`Not enough money: ${account}`); return; }
      for (const b of pays) b.disabled = true;
      send({ cart: [...self.cart].map(([i, n]) => `${i}:${n}`).join(','), account });
    }

    function drawCart(fresh) {
      lines.replaceChildren(...(self.cart.size ? [...self.cart].map(([i, n]) => {
        const good = goods.find((g) => g.i === i);
        return h('div', { class: 'cart-line', 'data-new': i === fresh },
          h('i', {}), good.name ? UI.picture(good.name) : carPicture(good.model), h('span', { class: 'qty' }, `${n}x`), h('span', { class: 'nm' }, good.label),
          h('span', {}, money(good.price * n)),
          h('button', { tabindex: -1, 'aria-label': `One less: ${good.label}`, onclick: () => put(good, -1) }, '−'),
          shop.one ? null : h('button', { tabindex: -1, 'aria-label': `One more: ${good.label}`, onclick: () => put(good, 1) }, '+'));
      }) : [h('p', { class: 'nothing' }, shop.one ? 'Nothing chosen' : 'Your cart is empty')]));
      const sum = cost();
      total.textContent = money(sum);
      for (const b of pays) {
        b.disabled = self.busy || !self.cart.size;
        b.toggleAttribute('data-short', self.cart.size > 0 && sum > number(shop[b.dataset.account]));
      }
      for (const el of items.children) el.toggleAttribute('data-in', self.cart.has(Number(el.dataset.i)));
    }

    function drawItems() {
      for (const b of shelves.children) b.setAttribute('aria-pressed', String(b.dataset.kind === self.kind));
      label.textContent = kinds.find((k) => k.id === self.kind)?.label ?? '';
      items.replaceChildren(...goods.filter((g) => g.kind === self.kind).map((good) => h('button', {
        class: 'item', 'data-i': good.i, 'data-locked': Boolean(good.locked),
        onfocus: () => { self.good = good.i; }, onclick: (e) => put(good, e.shiftKey || shift ? 10 : 1),
      }, h('b', {}, good.label), h('span', { class: 'price' }, money(good.price)),
      h('span', { class: 'img' }, good.name ? UI.picture(good.name) : carPicture(good.model, self.kind === 'motorcycles' ? 'wheel' : 'car')),
      h('span', { class: 'add' }, good.locked ? good.locked : shop.one ? 'Choose' : 'Add to cart'))));
      items.scrollTop = 0;
      drawCart();
    }
    shelves.replaceChildren(...kinds.map((k) => h('button', { class: 'shelf', 'data-kind': k.id, onclick: () => { self.kind = k.id; drawItems(); } }, icon(k.icon), h('span', {}, k.label))));
    drawItems();
    self.land = () => UI.focus([...items.children].find((el) => Number(el.dataset.i) === self.good) ?? items.firstElementChild);
  }

  // ---------------------------------------------------------------- the garage and the impound

  // message.garage: {impound, cash, bank, accounts, cars: [{id, label, model, plate, state, act, where, fuel, km, fee, note}]}.
  // `act`: what can be done with it here: "out", "store", "pay", or nothing. Back goes the car's number and what to do:
  // "out", "store", or the account that pays. The script that asked looks at everything again.
  function buildGarage(message, before) {
    const told = message.garage ?? {};
    const self = open;
    const impound = told.impound === true;
    const cars = list(told.cars);
    const here = (c) => Boolean(c.act);
    const TABS_ = [['all', 'All', () => true], ['here', impound ? 'To pay' : 'Here', here], ['away', 'Elsewhere', (c) => !here(c)]];
    self.tab = before?.tab ?? 'all';
    let find = '';
    let info = null;

    const grid = h('div', { class: 'g-grid' });
    const tabs = TABS_.map(([id, label, fits]) => h('button', { class: 'g-tab', tabindex: -1, 'data-tab': id, onclick: () => turnTo(id) }, label, h('b', {}, String(cars.filter(fits).length))));
    const search = h('input', { type: 'text', maxlength: 30, placeholder: 'Search', autocomplete: 'off', spellcheck: 'false', 'aria-label': 'Search', oninput: () => { find = search.value.trim().toLowerCase(); draw(); } });
    const toast = h('div', { class: 'toast', role: 'alert' });
    const head = (words, ...more) => h('div', { class: 'g-head' }, h('h1', {}, words), ...more, h('i', {}), h('i', {}));
    const box = h('div', { class: 'app' }, head(text(message.title), h('label', { class: 'g-find' }, search)),
      impound ? null : h('div', { class: 'g-tabs' }, h('kbd', {}, 'Q'), tabs, h('kbd', {}, 'E')),
      grid, toast);
    if (impound) grid.style.marginTop = 'calc(var(--g) * 18)';
    root.replaceChildren(box, hints(['✥', 'Move'], ['↵', 'Select'], ['I', 'Information'], ['Esc', 'Close']));

    self.say = (words) => {
      toast.textContent = words;
      toast.toggleAttribute('data-on', true);
      clearTimeout(self.toast);
      self.toast = setTimeout(() => toast.removeAttribute('data-on'), 2200);
    };
    const STATE = { here: 'Stored', away: 'Stored', out: 'Out', impound: 'Impounded' };
    const stateOf = (c) => (c.state === 'stored' ? (here(c) ? 'here' : 'away') : c.state);
    const percent = (n) => (typeof n === 'number' ? `${n}%` : '-');
    const distance = (c) => `${Math.floor(number(c.km)).toLocaleString('en-US')} km`;

    // What can be done with one, as buttons.
    function acts(c, tabindex) {
      const one = (words, act, off) => h('button', { class: 'g-act go', tabindex, disabled: off === true, onclick: (e) => { e.stopPropagation(); if (!self.busy) send({ car: c.id, act }); } }, words);
      if (c.act === 'out') return [one('Retrieve', 'out')];
      if (c.act === 'store') return [one('Store', 'store')];
      if (c.act !== 'pay') return [];
      const fee = number(c.fee);
      if (fee <= 0) return [one('Take it: free', list(told.accounts)[0])];
      return list(told.accounts).map((a) => one(`${a} ${money(fee)}`, a, number(told[a]) < fee));
    }

    function draw() {
      const fits = (impound ? TABS_[0] : TABS_.find(([id]) => id === self.tab))[2];
      for (const t of tabs) t.setAttribute('aria-pressed', String(t.dataset.tab === self.tab));
      const shown = cars.filter((c) => fits(c) && `${c.label} ${c.plate}`.toLowerCase().includes(find));
      grid.replaceChildren(...(shown.length ? shown.map((c) => {
        const el = h('div', { class: 'g-car', role: 'button', tabindex: 0, 'data-id': c.id, 'data-state': stateOf(c), 'aria-label': `${c.label} ${c.plate}`, onclick: () => { if (!c.act) about(c); } },
          h('div', { class: 'top' }, h('div', {}, h('b', {}, text(c.label)), h('span', { class: 'state' }, STATE[stateOf(c)] ?? '')), h('span', { class: 'g-plate' }, text(c.plate))),
          h('div', { class: 'pic' }, carPicture(c.model)),
          h('div', { class: 'foot' }, h('span', {}, 'Fuel', h('b', {}, percent(c.fuel))), h('span', {}, 'Driven', h('b', {}, distance(c)))),
          h('div', { class: 'over' }, acts(c, -1), h('button', { class: 'g-act', tabindex: -1, onclick: (e) => { e.stopPropagation(); about(c); } }, 'Information')));
        // One way to act: Enter does it. Money to choose, or nothing to do here: the information, which has the buttons.
        el.onAct = (action) => {
          if (action !== 'accept') return false;
          if (c.act === 'out' || c.act === 'store') el.querySelector('.g-act').click(); else about(c);
          return true;
        };
        return el;
      }) : [h('p', { class: 'g-none' }, find ? 'Nothing of that name' : text(told.none) || 'No vehicles')]));
      grid.scrollTop = 0;
    }

    function about(c) {
      const row = (a, b) => h('div', {}, h('dt', {}, a), h('dd', {}, b));
      const ways = acts(c, 0);
      info?.el.remove();
      info = { car: c, el: h('div', { class: 'g-info', onclick: (e) => { if (e.target === info?.el) self.back(); } }, h('div', {}, head(text(c.label)), h('div', { class: 'pic' }, carPicture(c.model)),
        h('dl', {}, row('Plate', text(c.plate)), row('State', text(c.where)), row('Fuel', percent(c.fuel)), row('Driven', distance(c)), text(c.note) ? row('Note', text(c.note)) : null),
        h('div', { class: 'g-ways' }, ways, h('button', { class: 'g-act', onclick: () => self.back() }, 'Close')))) };
      grid.inert = true;
      box.append(info.el);
      UI.focus(info.el.querySelector('.g-act:not(:disabled)'));
    }
    self.back = () => {
      if (!info) return false;
      const { id } = info.car;
      info.el.remove();
      info = null;
      grid.inert = false;
      UI.focus([...grid.children].find((el) => el.dataset.id === String(id)) ?? grid.firstElementChild);
      return true;
    };
    function turnTo(id) { if (info) return; self.tab = id; draw(); self.land(); }
    function turn(by) { const at = TABS_.findIndex(([id]) => id === self.tab); turnTo(TABS_[(at + by + TABS_.length) % TABS_.length][0]); }
    self.key = (action, el) => { if (action === 'accept' && el === search) { self.land(); return true; } return false; };
    self.letter = (c) => {
      const key = c.toLowerCase();
      if (info) return false;
      if (key === 'q' && !impound) turn(-1);
      else if (key === 'e' && !impound) turn(1);
      else if (key === 'i') { const car = cars.find((one) => String(one.id) === document.activeElement?.dataset?.id); if (car) about(car); } else return false;
      return true;
    };
    self.land = () => UI.focus(info ? info.el.querySelector('.g-act:not(:disabled)') : grid.querySelector('.g-car') ?? search);
    draw();
  }

  // ---------------------------------------------------------------- the gestures

  // message.emotes: {fav: [names], slots: {"1": name}, recent: [names], hidden: [names, groups, parts]}. What is chosen goes
  // back as words: "play name", "stop", "fav name", "slot 3 name", "slot 3".
  const TABS = [
    ['all', 'All', 'people'], ['fav', 'Favorites', 'star'], ['dance', 'Dances', 'dance', 'dance'], ['stand', 'Standing', 'person', 'attitude lean'],
    ['sit', 'Sitting', 'seat', 'seat ground kneel lying'], ['talk', 'Talking', 'mic', 'talk greet'], ['use', 'Everyday', 'phone', 'smoke phone use'],
    ['work', 'Work', 'tool', 'work workout sport'], ['hurt', 'Hurt', 'alert', 'hurt fear'],
  ];
  const STAR = 'M12 2.6l2.9 6.2 6.700.8-5 4.600 1.400 6.700L12 17.500l-6 3.400 1.400-6.700-5-4.600 6.700-.8z';
  const star = () => svg('svg', { viewBox: '0 0 24 24', 'aria-hidden': 'true' }, svg('path', { d: STAR }));
  const AT_ONCE = 60; // cards drawn at a time: there are some two thousand
  let figures = null;

  function buildEmotes(message, before) {
    const told = message.emotes ?? {};
    const self = open;
    const hidden = new Set(list(told.hidden));
    self.tab = before?.tab ?? 'all';
    self.find = before?.find ?? '';
    self.chosen = before?.chosen;
    self.fav = new Set(list(told.fav));
    self.slots = { ...(told.slots && typeof told.slots === 'object' ? told.slots : {}) };
    // What was pressed while an answer was still on its way.
    self.queue = before?.queue ?? [];
    for (const [what] of self.queue) local(self, what);

    // The same one again after each answer: only what the server says is new, nothing moves.
    if (before) {
      Object.assign(self, { draw: before.draw, land: before.land, say: before.say, key: before.key, letter: before.letter, refresh: before.refresh, all: before.all });
      self.refresh();
      next();
      return;
    }
    const parts = EMOTE_PARTS.map((part) => ({ part, group: part.split('/')[0] }));
    self.all = new Map(EMOTES.filter(([name, at]) => !hidden.has(name) && !hidden.has(parts[at].part) && !hidden.has(parts[at].group))
      .map(([name, at, label]) => [name, { name, label, at: PLACE.get(name), ...parts[at], words: `${name} ${label} ${parts[at].part}`.toLowerCase() }]));

    const tabs = h('div', { class: 'tabs' });
    const count = h('b', {});
    const heading = h('span', {});
    const grid = h('div', { class: 'grid' });
    const wrap = h('div', { class: 'gridwrap', tabindex: -1, onscroll: () => { if (wrap.scrollTop + wrap.clientHeight * 2 > wrap.scrollHeight) more(); } }, grid);
    const filled = h('b', {});
    const slots = h('div', { class: 'slots' });
    const toast = h('div', { class: 'toast', role: 'status' });
    const found = h('span', {});
    const search = h('input', { type: 'text', maxlength: 40, placeholder: 'Search', autocomplete: 'off', spellcheck: 'false', 'aria-label': 'Search', value: self.find,
      oninput: () => { open.find = search.value; fill(); } });

    root.replaceChildren(h('div', { class: 'app' },
      h('h1', { id: 'panel-title' }, text(message.title)), h('p', { class: 'sub' }, 'Pick one, or keep it on a key'),
      h('div', { class: 'main' },
        h('div', { class: 'left' }, h('div', { class: 'bar' }, h('kbd', {}, 'Q'), tabs, h('kbd', {}, 'E'), h('label', { class: 'search' }, search, found)),
          h('div', { class: 'head' }, heading, count), wrap),
        h('div', { class: 'right' }, h('div', { class: 'head' }, h('span', {}, 'Quick slots'), filled), slots)),
      hints(['↵', 'Play'], ['X', 'Stop'], ['F', 'Favorite'], ['1-8', 'Keep on a key'], ['Esc', 'Close']), toast));

    let shownList = [];
    let drawn = 0;

    function more() {
      const to = Math.min(shownList.length, drawn + AT_ONCE);
      for (; drawn < to; drawn += 1) grid.append(card(shownList[drawn]));
    }
    function card(e) {
      const el = h('div', { class: 'card', role: 'button', tabindex: 0, 'data-name': e.name, 'data-fav': open.fav.has(e.name), title: e.label,
        onfocus: () => choose(el), onclick: (c) => { if (moved) return; if (c.target.closest('.star')) { tell(`fav ${e.name}`); return; } choose(el); tell(`play ${e.name}`); },
        onpointerdown: (c) => lift(c, e) },
      h('button', { class: 'star', tabindex: -1, 'aria-label': `Favorite: ${e.label}` }, star()), figure(e), h('span', { class: 'name' }, e.label));
      return el;
    }
    function choose(el) {
      grid.querySelector('[data-sel]')?.removeAttribute('data-sel');
      el.setAttribute('data-sel', '');
      open.chosen = el.dataset.name;
    }
    function fill() {
      const [, , , groups = ''] = TABS.find(([id]) => id === open.tab);
      const words = open.find.trim().toLowerCase().split(/\s+/).filter(Boolean);
      const all = [...open.all.values()];
      shownList = all.filter((e) => (words.length ? words.every((w) => e.words.includes(w)) : open.tab === 'all' || (open.tab === 'fav' ? open.fav.has(e.name) : groups.split(' ').includes(e.group))));
      for (const b of tabs.children) b.setAttribute('aria-pressed', String(b.dataset.tab === open.tab && !words.length));
      heading.textContent = words.length ? 'Search' : TABS.find(([id]) => id === open.tab)[1];
      count.textContent = String(shownList.length);
      found.textContent = words.length ? String(shownList.length) : '';
      drawn = 0;
      grid.replaceChildren();
      if (shownList.length) more(); else grid.append(h('p', { class: 'nothing' }, words.length ? 'Nothing is called that.' : 'No favorites yet: press F on one.'));
      wrap.scrollTop = 0;
      const first = grid.querySelector('.card');
      if (first) choose(first);
    }
    function drawSlots() {
      const { slots: kept, all } = open;
      filled.textContent = `${Object.values(kept).filter((n) => all.has(n)).length}/8`;
      slots.replaceChildren(...Array.from({ length: 8 }, (_, i) => {
        const n = i + 1;
        const e = all.get(kept[n]);
        return h('div', { class: 'slot', 'data-slot': n, 'data-has': Boolean(e) },
          h('span', { class: 'k' }, h('kbd', {}, 'Shift'), '+', h('kbd', {}, n)),
          h('div', { class: 'box', role: 'button', 'aria-label': e ? `${n}: ${e.label}` : `${n}: empty`, onclick: () => { if (e) tell(`play ${e.name}`); else if (open.chosen) tell(`slot ${n} ${open.chosen}`); } },
            e ? [figure(e), h('span', { class: 'name' }, e.label)] : h('span', { class: 'plus' }, '+')),
          e ? h('button', { class: 'clear', tabindex: -1, 'aria-label': `Empty ${n}`, onclick: () => tell(`slot ${n}`) }, '×') : null);
      }));
    }

    function tell(what) {
      const [verb, one] = what.split(' ');
      local(open, what);
      if (verb === 'fav') { open.say(open.fav.has(one) ? 'Added to favorites' : 'Removed from favorites'); }
      if (verb === 'fav' || verb === 'slot') open.refresh();
      if (open.queue.length < 8) open.queue.push([what]);
      next();
    }

    // A card held and moved: it goes on the slot it is dropped on.
    let moved = false;
    function lift(start, e) {
      if (start.button !== 0 || start.target.closest('.star')) return;
      moved = false;
      let ghost = null;
      const at = (c) => document.elementFromPoint(c.clientX, c.clientY)?.closest?.('.slot');
      const move = (c) => {
        if (!ghost && Math.hypot(c.clientX - start.clientX, c.clientY - start.clientY) < 8) return;
        if (!ghost) { ghost = h('div', { class: 'ghost' }, figure(e), h('span', { class: 'name' }, e.label)); root.append(ghost); moved = true; }
        ghost.style.translate = `${c.clientX}px ${c.clientY}px`;
        for (const s of slots.children) s.toggleAttribute('data-over', s === at(c));
      };
      const drop = (c) => {
        window.removeEventListener('pointermove', move);
        window.removeEventListener('pointerup', drop);
        window.removeEventListener('pointercancel', drop);
        if (!ghost) return;
        ghost.remove();
        const slot = c.type === 'pointerup' && open ? at(c) : null;
        for (const s of slots.children) s.removeAttribute('data-over');
        if (slot) tell(`slot ${slot.dataset.slot} ${e.name}`);
        setTimeout(() => { moved = false; }, 0);
      };
      window.addEventListener('pointermove', move);
      window.addEventListener('pointerup', drop);
      window.addEventListener('pointercancel', drop);
    }

    const turn = (by) => {
      const i = TABS.findIndex(([id]) => id === open.tab);
      open.tab = TABS[(i + by + TABS.length) % TABS.length][0];
      open.find = search.value = '';
      fill();
      open.land();
    };
    tabs.replaceChildren(...TABS.map(([id, label, picture]) => h('button', { class: 'tab', tabindex: -1, 'data-tab': id, 'aria-label': label, onclick: () => { open.tab = id; open.find = search.value = ''; fill(); open.land(); } }, icon(picture), h('span', {}, label))));

    self.say = (words) => {
      toast.textContent = words;
      toast.toggleAttribute('data-on', true);
      clearTimeout(toast.timer);
      toast.timer = setTimeout(() => toast.removeAttribute('data-on'), 1500);
    };
    self.refresh = () => {
      for (const el of grid.querySelectorAll('.card')) el.toggleAttribute('data-fav', open.fav.has(el.dataset.name));
      drawSlots();
    };
    self.land = () => UI.focus([...grid.querySelectorAll('.card')].find((el) => el.dataset.name === open.chosen) ?? grid.querySelector('.card') ?? wrap);
    self.key = (action, el) => {
      if (action === 'accept' && el === search) { self.land(); return true; }
      if (action === 'secondary') { if (open.chosen) tell(`fav ${open.chosen}`); return true; }
      return false;
    };
    self.letter = (c) => {
      const key = c.toLowerCase();
      if (key === 'q') turn(-1);
      else if (key === 'e') turn(1);
      else if (key === 'x') tell('stop');
      else if (key === 'f' && open.chosen) tell(`fav ${open.chosen}`);
      else if (key >= '1' && key <= '8' && key.length === 1 && open.chosen) { tell(`slot ${key} ${open.chosen}`); open.say(`Shift + ${key}`); } else return false;
      return true;
    };
    fill();
    drawSlots();
  }

  // What a choice changes here, before the server has said so.
  function local(self, what) {
    const [verb, one, two] = what.split(' ');
    if (verb === 'fav') { if (!self.fav.delete(one)) self.fav.add(one); }
    if (verb === 'slot') { if (two) self.slots[one] = two; else delete self.slots[one]; }
  }
  function next() {
    if (!open?.queue?.length || open.busy) return;
    const [what] = open.queue.shift();
    send({ act: what });
  }

  // ---------------------------------------------------------------- the little people on the cards

  // On a plan of 44 by 66: head, neck, hips, then elbow and hand twice, knee and foot twice. After it, what they sit on
  // or hold. Our own drawings: one for each part of the list, and a gesture of it leans or turns a little by its name.
  const POSES = {
    stand: ['22 9 22 18 22 37 16 27 15 37 28 27 29 37 19 49 18 62 25 49 26 62'],
    akimbo: ['22 9 22 18 22 37 12 25 18 34 32 25 26 34 19 49 17 62 25 49 27 62'],
    crossed: ['22 9 22 18 22 37 14 25 25 27 30 25 19 28 19 49 18 62 25 49 27 62'],
    look: ['24 10 22 19 21 38 15 28 17 37 30 23 29 12 19 50 17 62 24 49 26 62'],
    sad: ['24 12 22 20 21 38 17 29 18 39 26 29 25 39 18 50 17 62 24 50 25 62'],
    open: ['22 9 22 18 22 37 13 26 6 19 31 26 38 19 19 49 18 62 25 49 26 62'],
    point: ['21 9 21 18 21 37 14 27 13 36 30 20 40 18 18 49 17 62 24 49 26 62'],
    no: ['22 9 22 18 22 37 14 24 17 14 30 24 27 14 19 49 17 62 25 49 27 62'],
    calm: ['22 9 22 18 22 37 15 27 10 33 29 27 35 33 19 49 18 62 25 49 26 62'],
    wave: ['22 10 22 19 22 38 15 28 15 38 31 17 33 5 19 50 18 62 25 50 26 62'],
    two: ['14 10 14 19 13 38 10 28 12 37 21 25 26 24 11 50 10 62 16 50 17 62', 'M32 6a4.500 4.500 0 1 1-.01 0M32 18V38M31 22L25 27M32 38L29 50 28 62M33 38L35 50 36 62'],
    dance1: ['23 9 22 18 21 36 13 15 15 4 31 14 34 4 15 47 18 61 28 46 33 59'],
    dance2: ['20 10 21 19 24 37 12 23 5 16 30 25 37 31 17 47 11 60 31 48 28 62'],
    dance3: ['24 9 23 18 20 37 15 12 20 3 31 25 27 34 13 46 16 60 26 49 30 62'],
    ground: ['17 25 18 34 19 53 12 43 9 54 24 43 30 46 30 43 36 57 28 48 33 58', 'M4 63H40'],
    wall: ['18 24 18 33 17 53 22 43 28 44 14 43 12 54 28 41 30 58 31 44 35 59', 'M8 12V63H40'],
    lie: ['7 48 14 50 28 52 17 43 10 41 20 45 27 43 34 45 39 54 35 52 42 55', 'M3 60H42'],
    kneel: ['20 14 20 23 20 42 14 32 22 38 27 32 28 40 30 44 29 60 18 58 8 60'],
    seat: ['18 14 18 23 19 42 13 32 21 39 24 33 29 40 31 42 31 60 29 44 35 60', 'M9 22V61M9 45H25M25 46V61'],
    table: ['15 16 16 25 16 43 18 35 27 35 21 34 30 34 27 44 27 60 25 46 24 60', 'M7 46H20M24 39H41M36 40V61M9 47V61'],
    stool: ['18 8 18 17 19 36 14 26 23 30 25 26 31 28 30 37 27 52 29 39 29 53', 'M12 39H25M18 40V62M11 62H26'],
    lean: ['18 10 18 19 20 38 13 28 15 37 25 27 24 37 26 49 27 62 16 48 10 52', 'M9 5V63'],
    rail: ['19 13 20 22 17 40 25 30 32 33 24 31 34 34 15 51 13 63 20 51 21 63', 'M27 36H42M34 37V63'],
    drink: ['22 9 22 18 22 37 16 27 16 37 31 24 27 12 19 49 18 62 25 49 26 62', 'M28 6L32 13'],
    smoke: ['22 9 22 18 22 37 14 25 24 28 29 22 26 13 19 49 18 62 25 49 27 62', 'M28 12H35M36 8Q33 5 37 2'],
    phone: ['22 10 22 19 22 38 15 27 24 27 29 28 27 25 19 50 18 62 25 50 26 62', 'M27 20V27'],
    selfie: ['20 11 20 20 20 39 14 29 13 39 29 18 37 9 17 50 16 62 23 50 25 62', 'M36 5L40 11'],
    lift: ['22 14 22 23 22 41 13 18 13 7 31 18 31 7 15 50 15 62 29 50 29 62', 'M3 7H41M5 2V12M39 2V12'],
    run: ['27 9 24 18 20 36 15 23 10 31 31 24 37 18 30 43 28 56 14 47 4 49'],
    work: ['27 17 23 23 15 38 25 33 33 41 29 32 36 38 20 48 17 62 10 49 8 62', 'M30 34L39 60'],
    carry: ['17 10 18 19 18 38 17 29 27 31 23 28 33 31 15 50 13 62 21 50 23 62', 'M25 18H39V30H25Z'],
    drunk: ['27 11 24 20 19 37 18 29 11 33 31 27 36 22 14 48 18 61 25 48 31 61'],
    ill: ['27 24 23 27 15 38 25 36 20 43 26 37 23 44 19 49 17 62 11 50 9 62'],
    hands: ['22 10 22 19 22 38 12 21 14 8 32 21 30 8 19 50 18 62 25 50 26 62'],
    cower: ['21 32 22 38 17 52 15 34 22 25 29 37 27 27 28 48 25 60 24 50 20 61', 'M5 63H39'],
  };
  const DRAWN = {
    'attitude/look': 'look', 'attitude/mood': 'sad', 'attitude/pose': 'akimbo', 'attitude/style': 'crossed', 'talk/angry': 'point', 'talk/annoyed': 'akimbo', 'talk/calming': 'calm', 'talk/firm': 'point',
    'talk/happy': 'open', 'talk/mocking': 'open', 'talk/no': 'no', 'talk/relieved': 'calm', 'talk/scared': 'hands', 'talk/surprised': 'no', 'talk/talk': 'calm', 'talk/unsure': 'open',
    'greet/couple': 'two', 'greet/hello': 'wave', 'greet/together': 'two', 'dance/couple': 'two', 'dance/hiphop': 'dance2', 'dance/latin': 'dance3', 'dance/other': 'dance1', 'dance/rock': 'dance1', 'dance/techno': 'dance3',
    'ground/ground': 'ground', 'ground/steps': 'ground', 'ground/wall': 'wall', 'lying/beach': 'lie', 'lying/furniture': 'lie', 'lying/ground': 'lie', kneel: 'kneel',
    'seat/table': 'table', 'seat/barstool': 'stool', 'seat/office': 'table', seat: 'seat', 'lean/railing': 'rail', 'lean/bar': 'rail', lean: 'lean',
    'smoke/drink': 'drink', 'smoke/eat': 'drink', 'smoke/smoke': 'smoke', 'phone/selfie': 'selfie', 'phone/pose': 'akimbo', phone: 'phone', 'use/papers': 'phone', 'use/clothes': 'no', use: 'point',
    'workout/machine': 'lift', workout: 'lift', sport: 'run', 'work/carry': 'carry', 'work/shop': 'calm', work: 'work', 'hurt/drunk': 'drunk', 'hurt/ill': 'ill', 'hurt/injured': 'ill', 'fear/held': 'hands', 'fear/cower': 'cower',
  };
  const SWAYING = /^(dance|talk|greet|hurt)/;

  // The gesture itself, as the game shows it: pictures of 144 x 136, ten to a sheet (5 x 2), asked for when a card needs
  // them. The drawing stays until then, and for a gesture without one.
  const PLACE = new Map(EMOTES.map(([name], i) => [name, i]));
  const sheets = new Map(); // sheet -> a promise of its address, or null
  const line = [];
  let asking = 0;
  function sheet(n) {
    if (!sheets.has(n)) sheets.set(n, new Promise((done) => { line.push([n, done]); askNext(); }));
    return sheets.get(n);
  }
  async function askNext() {
    while (asking < 6 && line.length) {
      const [n, done] = line.pop(); // the last asked for is what is on the screen now
      asking += 1;
      fetch('/emotePictures', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ sheet: n }) })
        .then((r) => r.json()).then((r) => (typeof r?.sheet === 'string' ? `url(data:image/webp;base64,${r.sheet})` : null)).catch(() => null)
        .then((url) => { if (!url) sheets.delete(n); done(url); asking -= 1; askNext(); });
    }
  }
  function figure(e) {
    const el = h('span', { class: 'shot' }, drawing(e));
    sheet(Math.floor(e.at / 10)).then((url) => {
      if (!url) return;
      const i = e.at % 10;
      el.replaceChildren();
      el.style.backgroundImage = url;
      el.style.backgroundPosition = `${(i % 5) * 25}% ${Math.floor(i / 5) * 100}%`;
    });
    return el;
  }

  function drawing(e) {
    figures ??= new Map();
    let seed = 7;
    for (const c of e.name) seed = (seed * 31 + c.charCodeAt(0)) >>> 0;
    const pose = DRAWN[e.part] ?? DRAWN[e.group] ?? 'stand';
    const key = `${pose} ${seed % 12}`;
    if (!figures.has(key)) figures.set(key, drawPose(pose, seed % 12, SWAYING.test(e.part)));
    return figures.get(key).cloneNode(true);
  }
  function drawPose(pose, seed, sways) {
    const [plan, thing] = POSES[pose];
    const n = plan.split(' ').map(Number);
    const p = Array.from({ length: 11 }, (_, i) => [n[i * 2], n[i * 2 + 1]]);
    if (sways) for (const [i, by] of [[4, 4], [6, 4], [3, 2], [5, 2]]) { p[i][0] += ((seed * (i + 3)) % 5 - 2) * by / 2; p[i][1] += ((seed * (i + 1)) % 5 - 2) * by / 2; }
    const line = (...at) => `M${at.map((i) => p[i].join(' ')).join('L')}`;
    const mirrored = seed % 2 ? 'translate(44 0) scale(-1 1)' : 'translate(0 0)';
    return svg('svg', { class: 'figure', viewBox: '-2 -2 48 70', 'aria-hidden': 'true' }, svg('g', { transform: mirrored },
      ...(thing ? [svg('path', { class: 'thing', d: thing })] : []),
      svg('path', { class: 'limb', d: line(1, 3, 4) + line(1, 5, 6) }), svg('path', { class: 'leg', d: line(2, 7, 8) + line(2, 9, 10) }),
      svg('path', { class: 'trunk', d: line(1, 2) }), svg('circle', { cx: p[0][0], cy: p[0][1], r: 5 })));
  }
})();

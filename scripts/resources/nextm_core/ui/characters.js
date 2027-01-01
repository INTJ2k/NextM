/* XEL framework (https://github.com/xel-framework/xel). Copyright (c) the XEL authors. LGPL-3.0-or-later: see LICENSE. */
// Character selection and creation, one thing at a time: who (a bar at the bottom), what to do with them (a slanted sheet
// on the left), and for a new one the body, then the papers. The person themself stands in the middle, in the game.
'use strict';

(() => {
  const { t, h, text, list, number } = UI;
  const root = document.getElementById('characters');
  const stage = h('div', { class: 'mc' });
  const over = h('div', { class: 'mc-proc', hidden: true, role: 'status' });
  root.append(stage, over);

  let data = { max: 1, canDelete: false, list: [], models: { m: [], f: [] }, minAge: 18, maxAge: 90 };
  let view = 'pick'; // pick, menu, delete, body, create
  let current = 0; // index in the list; list.length is the new character
  let busy = '';
  let error = '';
  let busyTimer = 0;
  let draft = null;
  let picker = null; // the calendar, while it is open
  // A new character so far: kept while they go back and forth.
  const blank = () => ({ sex: 'm', firstname: '', lastname: '', nationality: '', dob: null, own: true, style: {} });
  let fresh = blank();
  // The game puts a new look on only every few seconds: Play waits until the one
  // pointed at stands there. And after a /logout, a while before playing again.
  let look = { ready: true, wait: 0 };
  let playAt = 0; // Date.now() before which nothing can be played
  let tick = 0;

  const layer = UI.layer(root, 50, {
    key(action, el) {
      if (busy) return true;
      if (action === 'back') { back(); return true; }
      if (view === 'pick') {
        if (action === 'left') move(-1);
        else if (action === 'right') move(1);
        else if (action === 'accept') activate();
        else return false;
        return true;
      }
      if (view === 'menu' && (action === 'up' || action === 'down')) {
        const items = [...stage.querySelectorAll('.mc-item')];
        const at = items.indexOf(el);
        UI.focus(items[(at + (action === 'up' ? -1 : 1) + items.length) % items.length]);
        return true;
      }
      if (view === 'body') {
        if (action === 'left' || action === 'right') body(fresh.sex === 'm' ? 'f' : 'm');
        else if (action === 'accept') go('create');
        else return false;
        return true;
      }
      if (picker) return picker.key(action, el);
      if (action === 'accept' && !el?.matches('button')) { // a field, or a list
        if (view === 'create') create();
        else if (view === 'delete') remove();
        return true;
      }
      return false;
    },
    focus: land,
  });

  // The player's own body shows it, in the free middle of the screen.
  // preset: a character's own look (clothes and face); a new one has none yet.
  // roll: a new character's outfit at random, a new pick for each number.
  // pieces: what a character made in the creator is made of, instead of a preset.
  const preview = (model, preset, roll, pieces) => { if (text(model)) UI.post('characterLook', { model: text(model), preset: text(preset) || undefined, roll, pieces: Array.isArray(pieces) ? pieces : undefined }); };
  let rolls = 0;
  // Whether the game can pick outfits at random and say which (people shown, peds.presets),
  // and the last one it read: {model, roll, preset}.
  let outfits = false;
  let lastRead = null;
  const person = () => data.list[current];
  const room = () => data.list.length < data.max;
  const count = () => data.list.length + (room() ? 1 : 0);
  const showPerson = () => {
    const p = person();
    if (p) return preview(p.model, p.preset, undefined, p.pieces);
    const all = data.models[fresh.sex];
    const m = all.find((x) => x.made) ?? all[0];
    if (m) preview(m.model, undefined, undefined, m.pieces);
  };

  // ---------------------------------------------------------------- pieces of a screen

  const key = (letter, pad) => h('kbd', { class: 'mc-key', 'data-pad': pad, 'aria-hidden': 'true' }, h('span', {}, letter));
  const chevron = (to) => { const el = h('span', { class: `mc-chev ${to}`, 'aria-hidden': 'true' }); el.append(icon(to)); return el; };
  const head = (words) => h('div', { class: 'mc-head' }, h('h1', {}, words));
  const hints = (...way) => h('div', { class: 'mc-hints', 'aria-hidden': 'true' },
    h('span', {}, key('◂ ▸', '✥'), t('hint_move')), h('i', {}, '/'), h('span', {}, key('↵', 'A'), t('hint_select')),
    way.length ? [h('i', {}, '/'), h('span', {}, key('ESC', 'B'), t('create_back'))] : null);
  // Each wait under way, one line each: playing again after a /logout, and the look.
  const secondsLeft = () => Math.max(0, Math.ceil((playAt - Date.now()) / 1000));
  function waits() {
    const lines = [];
    if (secondsLeft() > 0) lines.push(t('characters_wait', { seconds: secondsLeft() }));
    if (person() && !look.ready) lines.push(look.wait > 0 ? t('characters_look_wait', { seconds: look.wait }) : t('characters_look'));
    return lines;
  }
  const notYet = () => waits().length > 0;
  const sheet = (name, title, about, ...content) => h('section', { class: `mc-panel ${name}` },
    h('h1', {}, title), h('p', { class: 'mc-about' }, about), content);

  function draw() {
    root.dataset.view = view;
    picker = null;
    if (view !== 'create') draft = null;
    ({ pick: drawPick, menu: drawMenu, delete: drawDelete, body: drawBody, create: drawCreate })[view]();
    drawState();
  }

  // What changes by itself: the waits, an error, and whether anything is under way.
  function drawState() {
    over.hidden = !busy;
    over.replaceChildren(...(busy ? [h('span', { class: 'mc-spin', 'aria-hidden': 'true' }), h('span', {}, busy)] : []));
    const say = stage.querySelector('.mc-say');
    if (say) say.replaceChildren(...[
      ...(view === 'menu' ? waits().map((line) => h('p', { role: 'status' }, h('span', { class: 'mc-spin', 'aria-hidden': 'true' }), line)) : []),
      error ? h('p', { class: 'mc-error', role: 'alert' }, error) : null].filter(Boolean));
    const play = stage.querySelector('[data-play]');
    if (play) play.toggleAttribute('data-wait', notYet());
  }

  function land() {
    if (picker) picker.land();
    else if (view === 'pick') UI.focus(stage.querySelector('.mc-main'));
    else if (view === 'menu') UI.focus(stage.querySelector('.mc-item'));
    else if (view === 'delete') UI.focus(stage.querySelector('input'));
    else if (view === 'body') UI.focus(stage.querySelector('.mc-side.on .mc-body'));
    else UI.focus(draft?.inputs.firstname);
  }

  function go(next) {
    view = next;
    error = '';
    draw();
    if (layer.open) land();
  }

  function back() {
    if (picker) return picker.back();
    if (view === 'menu') go('pick');
    else if (view === 'delete') go('menu');
    else if (view === 'create') { keep(); go('body'); }
    else if (view === 'body' && data.list.length) go('pick'); // the first screen has no way out
  }

  // A countdown on screen: drawn again each second while one runs.
  function keepTime() {
    clearInterval(tick);
    if (secondsLeft() > 0) tick = setInterval(() => {
      if (secondsLeft() <= 0) clearInterval(tick);
      if (layer.open) drawState();
    }, 1000);
  }

  // ---------------------------------------------------------------- choosing

  function drawPick() {
    const p = person();
    const dots = h('div', { class: 'mc-dots', 'aria-hidden': 'true' }, Array.from({ length: data.max }, (_, i) =>
      h('i', { class: i === current ? 'on' : i < data.list.length ? 'full' : '' })));
    stage.replaceChildren(
      head(t('characters_title')),
      h('div', { class: 'mc-bar' }, dots,
        h('div', { class: 'mc-name' }, p ? text(p.fullname) : t('characters_new')),
        h('div', { class: 'mc-acts' },
          h('button', { class: 'mc-turn', tabindex: -1, 'aria-label': '‹', onclick: () => move(-1) }, chevron('left')),
          h('button', { class: 'mc-main', onclick: activate }, key('↵', 'A'), p ? t('characters_choose') : t('sel_create')),
          h('button', { class: 'mc-turn', tabindex: -1, 'aria-label': '›', onclick: () => move(1) }, chevron('right'))),
        h('div', { class: 'mc-say' })),
      hints());
  }

  function move(by) {
    if (busy || count() < 2) return;
    current = (current + by + count()) % count();
    error = '';
    showPerson();
    draw();
    land();
  }

  function activate() {
    if (busy) return;
    if (person()) go('menu');
    else if (room()) go('body');
  }

  // ---------------------------------------------------------------- the chosen one

  function drawMenu() {
    const p = person();
    const items = [
      [t('char_begin'), play, { 'data-play': '' }],
      data.canLook && [t('characters_look_change'), changeLook],
      data.canDelete && [t('characters_delete'), () => go('delete')],
      [t('create_back'), () => go('pick')],
    ].filter(Boolean);
    const facts = [text(p.job), `${t('hud_cash')} ${UI.money(number(p.cash))}`, `${t('hud_bank')} ${UI.money(number(p.bank))}`].filter(Boolean);
    stage.replaceChildren(
      h('section', { class: 'mc-menu' },
        h('div', { class: 'mc-slab', 'aria-hidden': 'true' }), h('div', { class: 'mc-edge', 'aria-hidden': 'true' }),
        h('h1', {}, text(p.fullname)),
        h('div', { class: 'mc-facts' }, facts.map((f) => h('span', {}, f))),
        h('div', { class: 'mc-items' }, items.map(([label, act, more]) => {
          const el = h('button', { class: 'mc-item', onclick: act, ...more }, h('span', {}, label));
          el.addEventListener('mouseenter', () => UI.focus(el));
          return el;
        })),
        h('div', { class: 'mc-say' }),
        h('p', { class: 'mc-id' }, `${text(p.citizenid)} · ${p.lastPlayed ? `${t('characters_last_played')} ${UI.date(p.lastPlayed)}` : t('characters_never_played')}`)),
      hints('back'));
  }

  function play() {
    const p = person();
    if (!p || busy || notYet()) return;
    send('characterSelect', { citizenid: p.citizenid }, t('characters_loading', { name: text(p.fullname) }));
  }

  // Plays them, and the character screen opens once they stand in the city.
  function changeLook() {
    const p = person();
    if (!data.canLook || !p || busy || notYet()) return;
    send('characterSelect', { citizenid: p.citizenid, look: true }, t('characters_loading', { name: text(p.fullname) }));
  }

  function drawDelete() {
    const name = text(person().fullname);
    const same = (v) => v.trim().replace(/\s+/g, ' ').toLowerCase() === name.trim().replace(/\s+/g, ' ').toLowerCase();
    const gone = h('button', { class: 'mc-button danger', disabled: true, onclick: remove }, t('characters_delete_confirm'));
    const field = h('input', { type: 'text', maxlength: 60, autocomplete: 'off', spellcheck: 'false', placeholder: name, 'aria-label': t('delete_type'),
      oninput: () => { gone.disabled = !same(field.value); } });
    stage.replaceChildren(h('div', { class: 'mc-dim' }),
      sheet('small', t('characters_delete_title', { name }), t('characters_delete_text'),
        h('div', { class: 'mc-fields' }, h('div', { class: 'mc-field' }, h('span', { class: 'mc-label' }, t('delete_type')), field), h('div', { class: 'mc-say' })),
        h('div', { class: 'mc-buttons' }, gone, h('button', { class: 'mc-button', onclick: () => go('menu') }, t('create_cancel')))));
  }

  function remove() {
    const p = person();
    if (busy || !p || stage.querySelector('.danger')?.disabled !== false) return;
    send('characterDelete', { citizenid: p.citizenid }, t('characters_deleting', { name: text(p.fullname) }));
  }

  // ---------------------------------------------------------------- requests

  function setBusy(words) {
    clearTimeout(busyTimer);
    busy = words;
    // The answer is a new `characters` message. If none comes, give the screen back.
    if (words) busyTimer = setTimeout(() => fail(t('error_no_answer')), 20000);
  }

  function fail(words) {
    setBusy('');
    error = words;
    drawState();
  }

  async function send(route, body_, words) {
    if (busy) return;
    error = '';
    setBusy(words);
    drawState();
    const answer = await UI.post(route, body_);
    if (!answer.ok && busy) fail(UI.errorText(answer.error));
  }

  // ---------------------------------------------------------------- a new one: the body

  function drawBody() {
    const side = (sex, where) => h('div', { class: `mc-side ${where}${fresh.sex === sex ? ' on' : ''}` },
      h('button', { class: 'mc-out', tabindex: -1, 'aria-label': t(`sex_${sex}`), onclick: () => body(sex) }, chevron(where)),
      h('button', { class: 'mc-body', 'aria-pressed': String(fresh.sex === sex), onclick: () => (fresh.sex === sex ? go('create') : body(sex)) },
        key('↵', 'A'), h('span', {}, t(`sex_${sex}`))));
    stage.replaceChildren(head(t('body_title')), side('m', 'left'), side('f', 'right'), data.list.length ? hints('back') : hints());
  }

  function body(sex) {
    if (busy || sex === fresh.sex) return;
    fresh.sex = sex;
    showPerson();
    draw();
    land();
  }

  // ---------------------------------------------------------------- a new one: the papers

  const pad = (n) => String(n).padStart(2, '0');
  const iso = (y, m, d) => `${y}-${pad(m)}-${pad(d)}`;
  const today = () => { const n = new Date(); return [n.getFullYear(), n.getMonth() + 1, n.getDate()]; };

  // A date in three steps: a year out of twenty, a month, a day. Escape is one step back.
  function openPicker(from, done) {
    const [ty, tm, td] = today();
    const least = iso(Math.max(1900, ty - data.maxAge), tm, td), most = iso(ty - data.minAge, tm, td);
    const start = (from || most).split('-').map(Number);
    let step = 'year', year = start[0], month = start[1], page = Math.floor(year / 20) * 20;
    const days = (y, m) => new Date(y, m, 0).getDate();
    const months = Array.from({ length: 12 }, (_, i) => new Date(2000, i, 1).toLocaleString(document.documentElement.lang || 'en', { month: 'short' }).replace('.', ''));
    const box = h('div', { class: 'mc-dates' });
    const cells = () => {
      if (step === 'year') return Array.from({ length: 20 }, (_, i) => [page + i, String(page + i), iso(page + i, 12, 31) < least || iso(page + i, 1, 1) > most]);
      if (step === 'month') return months.map((m, i) => [i + 1, m, iso(year, i + 1, days(year, i + 1)) < least || iso(year, i + 1, 1) > most]);
      return Array.from({ length: days(year, month) }, (_, i) => [i + 1, String(i + 1), iso(year, month, i + 1) < least || iso(year, month, i + 1) > most]);
    };
    const pick = (value) => {
      if (step === 'year') { year = value; step = 'month'; show(); }
      else if (step === 'month') { month = value; step = 'day'; show(); }
      else { shut(); done(iso(year, month, value)); }
    };
    const turn = (by) => {
      if (step === 'year') page += by * 20;
      else if (step === 'month') year += by;
      else { month += by; if (month < 1) { month = 12; year -= 1; } else if (month > 12) { month = 1; year += 1; } }
      show();
    };
    const canTurn = (by) => {
      if (step === 'year') return by < 0 ? iso(page - 1, 12, 31) >= least : iso(page + 20, 1, 1) <= most;
      if (step === 'month') return by < 0 ? iso(year - 1, 12, 31) >= least : iso(year + 1, 1, 1) <= most;
      const first = iso(year, month, 1), last = iso(year, month, days(year, month));
      return by < 0 ? first > least : last < most;
    };
    const show = () => {
      box.replaceChildren(
        h('button', { class: 'mc-page left', tabindex: -1, disabled: !canTurn(-1), 'aria-label': '‹', onclick: () => turn(-1) }, chevron('left')),
        h('span', { class: 'mc-range' }, step === 'year' ? `${page} – ${page + 19}` : step === 'month' ? String(year) : `${months[month - 1]} ${year}`),
        h('button', { class: 'mc-page right', tabindex: -1, disabled: !canTurn(1), 'aria-label': '›', onclick: () => turn(1) }, chevron('right')),
        h('div', { class: `mc-grid ${step}` }, cells().map(([value, label, off]) => h('button', { disabled: off, 'data-value': value, onclick: () => pick(value) }, label))));
      picker.land();
    };
    const rest = [...stage.querySelectorAll('.mc-field, .mc-buttons')];
    const shut = () => { box.remove(); picker = null; for (const el of rest) el.inert = false; };
    picker = {
      land: () => UI.focus(box.querySelector(`.mc-grid [data-value="${step === 'year' ? year : step === 'month' ? month : start[2]}"]:not([disabled])`) ?? box.querySelector('.mc-grid button:not([disabled])')),
      back: () => { if (step === 'day') { step = 'month'; show(); } else if (step === 'month') { step = 'year'; page = Math.floor(year / 20) * 20; show(); } else { shut(); UI.focus(draft?.dob); } },
      key: (action) => { if (action === 'page_up' || action === 'page_down') { const by = action === 'page_up' ? -1 : 1; if (canTurn(by)) turn(by); return true; } return false; },
    };
    for (const el of rest) el.inert = true;
    draft.dob.closest('.mc-field').after(box);
    show();
  }

  const keep = () => { if (draft) for (const [name, el] of Object.entries(draft.inputs)) fresh[name] = el.value; };

  function drawCreate() {
    // own: a face of their own, made in nextm_character's screen right after; else a ready-made person of a style.
    const values = { sex: fresh.sex, model: undefined, own: fresh.own, style: fresh.style };
    const inputs = {};
    const clear = () => { for (const el of stage.querySelectorAll('[aria-invalid]')) el.removeAttribute('aria-invalid'); if (error && !busy) { error = ''; drawState(); } };
    const line = (name, size) => {
      const left = h('span', { class: 'mc-count' });
      const tell = () => { left.textContent = inputs[name].value ? `${inputs[name].value.length}/${size}` : ''; };
      inputs[name] = h('input', { type: 'text', maxlength: size, autocomplete: 'off', spellcheck: 'false', value: fresh[name], placeholder: t(`ph_${name}`), 'aria-label': t(`character_${name}`),
        oninput: () => { tell(); clear(); } });
      tell();
      return h('div', { class: 'mc-field' }, h('span', { class: 'mc-label' }, t(`character_${name}`)), inputs[name], left);
    };
    const day = h('button', { class: 'mc-date', 'aria-haspopup': 'dialog', onclick: () => { keep(); openPicker(fresh.dob, (v) => { fresh.dob = v; tellDay(); clear(); UI.focus(day); }); } });
    const tellDay = () => { day.replaceChildren(fresh.dob ? UI.date(fresh.dob) : t('ph_dob')); day.toggleAttribute('data-empty', !fresh.dob); };
    tellDay();

    // The style (a model: the game's wardrobe kit, a style of clothes many people wear),
    // and a person in it: whole looks (face, body and clothes together, a preset) the
    // game picks at random, kept in the order seen, so going back shows an earlier one
    // again. The one shown when they create is the look they spawn with.
    const way = h('div', { class: 'mc-field' });
    const hint = h('p', { class: 'mc-hint' }, t('look_own_hint'));
    const look = h('div', { class: 'mc-field' });
    const outfit = h('div', { class: 'mc-field outfit' });
    const seen = {}; // model id -> {list: [{roll, preset?}], at}
    const model = () => data.models[values.sex].find((m) => m.id === values.model);
    const here = () => { const o = seen[`${values.sex}:${values.model}`]; return o ? o.list[o.at] : undefined; };
    const show = () => {
      const m = model();
      if (!m) return;
      if (m.made) { preview(m.model); drawOutfit(); return; } // made after, in its own screen
      const o = here();
      // Their face is made right after: shown as it starts there, always the same person.
      if (m.pieces) preview(m.model, undefined, undefined, m.pieces);
      else if (outfits && o) preview(m.model, o.preset, o.preset ? undefined : o.roll);
      else preview(m.model);
      drawOutfit();
    };
    const roll = () => {
      if (model()?.pieces) { show(); return; }
      const key = `${values.sex}:${values.model}`;
      const o = seen[key] ??= { list: [], at: -1 };
      o.list.push({ roll: ++rolls });
      o.at = o.list.length - 1;
      show();
    };
    const step = (by) => {
      const o = seen[`${values.sex}:${values.model}`];
      if (!o) return roll();
      if (o.at + by >= o.list.length) return roll(); // past the newest: a new one
      if (o.at + by < 0) return;
      o.at += by;
      show();
    };
    const drawOutfit = () => {
      outfit.hidden = !outfits || !model() || !!model().pieces || model().made;
      if (outfit.hidden) return;
      const o = seen[`${values.sex}:${values.model}`];
      const cur = here();
      const label = !cur ? t('outfit_none') : cur.preset ? t('outfit_n', { n: o.at + 1 }) : t('outfit_picking');
      const arrow = (picture, by, off) => h('span', { class: 'turn', 'aria-disabled': String(off), onclick: (e) => { e.stopPropagation(); step(by); } }, icon(picture));
      const box = h('div', { class: 'choose', role: 'spinbutton', tabindex: 0, 'aria-label': t('character_outfit') },
        arrow('left', -1, !o || o.at <= 0), h('span', { class: 'shown' }, label), arrow('right', 1, false));
      box.onAct = (action) => {
        if (action === 'left') step(-1);
        else if (action === 'right') step(1);
        else if (action === 'secondary') roll();
        else return false;
        return true;
      };
      const random = h('button', { class: 'button', onclick: roll }, t('outfit_random'));
      const had = outfit.contains(document.activeElement);
      outfit.replaceChildren(h('span', { class: 'mc-label' }, t('character_outfit')), h('div', { class: 'pair' }, box, random));
      if (had) box.focus();
    };
    const dress = () => {
      const all = data.models[values.sex];
      const made = all.filter((m) => m.made), ready = all.filter((m) => !m.made);
      // Both kinds: a choice between them, their own first. One kind only: that one.
      if (!made.length) values.own = false;
      if (!ready.length) values.own = true;
      way.hidden = !made.length || !ready.length;
      way.replaceChildren(h('span', { class: 'mc-label' }, t('character_way')), UI.choice({
        options: [{ value: 'own', label: t('look_own') }, { value: 'ready', label: t('look_ready') }],
        value: values.own ? 'own' : 'ready',
        label: t('character_way'),
        onchange: (v) => { values.own = v === 'own'; fresh.own = values.own; dress(); },
      }).el);
      hint.hidden = !values.own;
      const list = (values.own ? made : ready).map((m) => ({ value: m.id, label: text(m.label) || text(m.id) }));
      const kept = values.style[values.sex];
      values.model = values.own ? list[0]?.value : (list.some((m) => m.value === kept) ? kept : list[0]?.value);
      look.hidden = values.own || list.length < 2;
      look.replaceChildren(h('span', { class: 'mc-label' }, t('character_look')),
        UI.choice({ options: list, value: values.model, label: t('character_look'), onchange: (id) => { values.model = id; values.style[values.sex] = id; if (!here()) roll(); else show(); } }).el);
      if (outfits && !model()?.made && !here()) roll(); else show();
    };
    // The game read the look it picked for a roll: kept with that roll.
    const read = (r) => {
      for (const o of Object.values(seen)) {
        const hit = o.list.find((e) => e.roll === r.roll);
        if (hit && !hit.preset) { hit.preset = text(r.preset); drawOutfit(); }
      }
    };
    // Outfits came to be pickable (the scene got ready): start with one.
    const ready = () => { if (outfits && model() && !model().made && !here()) roll(); else drawOutfit(); };
    dress();
    hint.hidden = true; // the button after it says as much

    draft = { inputs, values, read, ready, dob: day, preset: () => (outfits && !model()?.pieces ? here()?.preset : undefined) };
    stage.replaceChildren(h('div', { class: 'mc-dim' }),
      sheet('', t('identity_title'), t('identity_about'),
        h('div', { class: 'mc-fields' }, line('firstname', 24), line('lastname', 24), line('nationality', 32),
          h('div', { class: 'mc-field' }, h('span', { class: 'mc-label' }, t('character_dob')), day),
          way, look, outfit, h('div', { class: 'mc-say' })),
        h('div', { class: 'mc-buttons' },
          h('button', { class: 'mc-button', onclick: create }, key('↵', 'A'), t('create_confirm')),
          h('button', { class: 'mc-button', onclick: back }, key('ESC', 'B'), t('create_cancel')))));
  }

  function create() {
    if (busy || !draft) return;
    keep();
    const { inputs, values } = draft;
    const value = (name) => inputs[name].value.trim().replace(/\s+/g, ' ');
    const bad = (name, el) => {
      el.setAttribute('aria-invalid', 'true');
      error = t(`create_need_${name}`);
      drawState();
      UI.focus(el);
    };
    for (const name of ['firstname', 'lastname', 'nationality']) if (!value(name)) return bad(name, inputs[name]);
    if (!fresh.dob) return bad('dob', draft.dob);
    if (secondsLeft() > 0) { error = t('characters_wait', { seconds: secondsLeft() }); drawState(); return; }
    send('characterCreate', {
      firstname: value('firstname'),
      lastname: value('lastname'),
      dob: fresh.dob,
      sex: values.sex,
      nationality: value('nationality'),
      model: values.model,
      preset: (!values.own && draft.preset?.()) || undefined,
    }, t('create_busy'));
  }

  // ---------------------------------------------------------------- messages

  UI.handlers.characters = (message) => {
    const wasBusy = !!busy;
    setBusy('');
    error = '';
    if (!message.open) {
      layer.hide();
      showComing(false);
      stage.replaceChildren();
      over.hidden = true;
      draft = null;
      picker = null;
      fresh = blank();
      view = 'pick';
      return;
    }
    const people = list(message.list);
    playAt = Date.now() + number(message.wait, 0) * 1000;
    keepTime();
    data = {
      max: Math.max(number(message.max, 1), people.length),
      canDelete: message.canDelete === true,
      canLook: message.canLook === true,
      list: people,
      models: { m: list(message.models?.m), f: list(message.models?.f) },
      minAge: number(message.minAge, 18),
      maxAge: number(message.maxAge, 90),
    };
    // A refresh doesn't wipe a half-filled form.
    if (layer.open && (view === 'create' || view === 'body') && !wasBusy) { drawState(); return; }
    view = people.length ? 'pick' : 'body';
    current = people.length ? Math.max(0, Math.min(current, people.length - 1)) : 0;
    showPerson();
    draw();
    if (layer.open) land();
    else layer.show();
  };

  // The game says whether the look pointed at stands there yet, and how long until the next.
  UI.handlers.characterState = (message) => {
    showComing(message.coming === true);
    const next = { ready: message.ready !== false, wait: number(message.wait, 0) };
    const could = outfits;
    outfits = message.outfits === true;
    const r = message.read && typeof message.read === 'object' ? message.read : null;
    if (r && (!lastRead || r.roll !== lastRead.roll)) { lastRead = r; if (view === 'create') draft?.read?.(r); }
    if (outfits !== could && view === 'create') draft?.ready?.();
    if (next.ready === look.ready && next.wait === look.wait) return;
    look = next;
    if (layer.open && !busy) drawState();
  };

  // A spinner with a word, over the picture and nothing else, while the person pointed at
  // is on its way: made, then dressed out of sight. Only after a short moment, so a quick
  // change doesn't flash it.
  const coming = h('div', { id: 'person-coming', hidden: true, role: 'status' },
    h('span', { class: 'spinner', 'aria-hidden': 'true' }), h('span', {}, t('person_coming')));
  document.body.append(coming);
  let comingTimer = 0;
  function showComing(on) {
    clearTimeout(comingTimer);
    // Never left on: past 10 s the person shows anyway (the platform's own limit).
    if (on && layer.open) comingTimer = setTimeout(() => { coming.hidden = false; comingTimer = setTimeout(() => { coming.hidden = true; }, 10000); }, 300);
    else coming.hidden = true;
  }

  // Black while their game moves them to the scene or into the world, or `clear` while it
  // shows the trip itself from the clouds. Either way nothing of the list shows.
  const loading = h('div', { id: 'loading', hidden: true, 'aria-busy': 'true' });
  document.body.append(loading);
  let loadingTimer = 0;
  // The same picture as nextm_loading and the game's own cover: one loading screen from start to end.
  UI.handlers.loading = (message) => {
    clearTimeout(loadingTimer);
    if (message.on) {
      if (message.clear) loading.replaceChildren();
      // Already on: it stays as it is, and its line goes on.
      else if (!loading.firstChild) loading.replaceChildren(h('div', {},
        h('img', { class: 'mark', src: UI.brand.logo || 'nextm-logo.png', alt: '' }),
        h('span', { class: 'bar' }, h('i')), h('span', { class: 'say' }, t('loading_city'))));
      loading.hidden = false;
      loading.classList.remove('going');
      loading.classList.toggle('clear', message.clear === true);
      // Never left on: the game would say when it is done, unless something went wrong.
      loadingTimer = setTimeout(() => UI.handlers.loading({ on: false }), 60000);
    } else if (!loading.hidden) {
      loading.classList.add('going');
      loadingTimer = setTimeout(() => { loading.hidden = true; loading.classList.remove('going'); loading.replaceChildren(); }, 600);
    }
  };

  UI.handlers.charactersError = (message) => {
    if (layer.open) fail(text(message.text) || t('error_generic'));
  };

  UI.onInit.push(() => { if (layer.open && view !== 'create' && view !== 'delete') { draw(); land(); } });
})();

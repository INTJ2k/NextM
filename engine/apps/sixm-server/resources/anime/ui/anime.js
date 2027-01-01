'use strict';
// The animation viewer's window. The game (client.luau) sends the lists, the
// words in the server's language and what plays; this page asks it to play,
// stop, turn the camera and keep favourites. The logic part has no DOM and is
// tested on its own (tests/page.test.cjs).
//
// An entry goes over the wire as ["s", hash] (a scenario) or
// ["c", dict, clip] (a clip).
(function () {
  const NAME = /^[!-~]{1,200}$/;
  const HASH = /^[0-9A-Fa-f]{8}$/;
  // An empty Lua table arrives as {}: every list from the game goes through this.
  const list = (v) => (Array.isArray(v) ? v : []);

  // A wire entry checked, as an entry: {kind, key, hash | dict + clip, name}.
  function entry(w, name, group) {
    if (!Array.isArray(w)) return null;
    if (w[0] === 's' && typeof w[1] === 'string' && HASH.test(w[1]) && !/^0+$/.test(w[1])) {
      const hash = w[1].toUpperCase();
      return { kind: 's', key: 's:' + hash, wire: ['s', hash], hash, name: typeof name === 'string' && name ? name : hash, group: group || null };
    }
    if (w[0] === 'c' && typeof w[1] === 'string' && typeof w[2] === 'string' && NAME.test(w[1]) && NAME.test(w[2])) {
      return { kind: 'c', key: 'c:' + JSON.stringify([w[1], w[2]]), wire: ['c', w[1], w[2]], dict: w[1], clip: w[2], name: w[2], group: group || null };
    }
    return null;
  }

  function state() {
    return { open: false, loading: false, text: {}, groups: [], index: new Map(), favourites: [], typed: [], tab: 'all', query: '', selected: null,
      status: { state: 'none', entry: null } };
  }

  // A known entry by its wire form (with its name and group), or a new one.
  const known = (s, w) => { const e = entry(w); return e ? s.index.get(e.key) || e : null; };

  // Groups from the game added to the list: a group already there (sent in
  // two parts) gets the new items. Entries listed already are left out.
  function addGroups(s, groups) {
    for (const g of list(groups)) {
      if (!g || typeof g !== 'object' || typeof g.name !== 'string') continue;
      const id = 'g:' + (g.kind === 'c' ? 'c' : 's') + ':' + g.name;
      let group = s.groups.find((o) => o.id === id);
      const items = list(g.items).filter(Array.isArray);
      if (!group) {
        if (!items.length) continue;
        group = { id, name: g.name, label: typeof g.label === 'string' && g.label ? g.label : g.name, items: [] };
        s.groups.push(group);
      }
      for (const item of items) {
        const e = entry(item[0] === 's' ? ['s', item[1]] : item, item[0] === 's' ? item[2] : null, group);
        if (e && !s.index.has(e.key)) { s.index.set(e.key, e); group.items.push(e); }
      }
      if (!group.items.length) s.groups.splice(s.groups.indexOf(group), 1);
    }
  }

  // Favourites, typed clips and what plays, as listed entries now that the
  // list has more of them (with their names and groups).
  function relink(s) {
    const again = (e) => (e ? known(s, e.wire) : null);
    s.favourites = s.favourites.map(again).filter(Boolean);
    s.typed = s.typed.map(again).filter(Boolean);
    s.status = { state: s.status.state, entry: again(s.status.entry) };
  }

  // A message from the game, applied to the state. Unknown or bad messages
  // change nothing. A long list comes in parts: `open` (with `more`), then
  // `groups` messages, the last with `last`.
  function receive(s, data) {
    if (!data || typeof data !== 'object') return s;
    switch (data.action) {
      case 'open': {
        s.open = true;
        if (data.text && typeof data.text === 'object' && !Array.isArray(data.text)) s.text = data.text;
        s.index = new Map();
        s.groups = [];
        addGroups(s, data.groups);
        s.favourites = list(data.favourites).map((w) => known(s, w)).filter(Boolean);
        s.typed = list(data.typed).map((w) => known(s, w)).filter(Boolean);
        s.loading = data.more === true;
        if (!s.loading && !tabs(s).some((t) => t.id === s.tab)) s.tab = 'all';
        break;
      }
      case 'groups':
        addGroups(s, data.groups);
        relink(s);
        if (data.last === true) {
          s.loading = false;
          if (!tabs(s).some((t) => t.id === s.tab)) s.tab = 'all';
        }
        break;
      case 'close': s.open = false; break;
      case 'favourites': s.favourites = list(data.list).map((w) => known(s, w)).filter(Boolean); break;
      case 'typed': s.typed = list(data.list).map((w) => known(s, w)).filter(Boolean); break;
      case 'status':
        s.status = {
          state: ['none', 'loading', 'asked', 'playing', 'stopped', 'failed'].includes(data.state) ? data.state : 'none',
          entry: known(s, data.entry),
        };
        break;
    }
    return s;
  }

  // A word of the server's language, or the English given.
  const t = (s, key, fallback) => (typeof s.text[key] === 'string' ? s.text[key] : fallback);

  function tabs(s) {
    const all = s.index.size + s.typed.filter((e) => !s.index.has(e.key)).length;
    const out = [{ id: 'all', label: t(s, 'tab_all', 'All'), n: all }, { id: 'fav', label: t(s, 'tab_favourites', 'Favourites'), n: s.favourites.length }];
    if (s.typed.length) out.push({ id: 'typed', label: t(s, 'tab_typed', 'Typed'), n: s.typed.length });
    for (const g of s.groups) out.push({ id: g.id, label: g.label, n: g.items.length });
    return out;
  }

  // The entries of the open tab that match the search.
  function entries(s) {
    let shown;
    if (s.tab === 'fav') shown = s.favourites;
    else if (s.tab === 'typed') shown = s.typed;
    else if (s.tab.startsWith('g:')) shown = (s.groups.find((g) => g.id === s.tab) || { items: [] }).items;
    else shown = [...s.index.values(), ...s.typed.filter((e) => !s.index.has(e.key))];
    const words = s.query.toLowerCase().split(/\s+/).filter(Boolean);
    if (!words.length) return shown;
    return shown.filter((e) => {
      const text = [e.name, e.hash, e.dict, e.clip, e.group && e.group.label, e.group && e.group.name].filter(Boolean).join(' ').toLowerCase();
      return words.every((w) => text.includes(w));
    });
  }

  // anim.play's options from the form: {opts} or {error}.
  function options(s, form) {
    const opts = { mode: form.mode === 'once' ? 'once' : 'loop' };
    const d = String(form.duration || '').trim();
    if (d) {
      if (!/^\d+$/.test(d) || +d < 1 || +d > 600000) return { error: t(s, 'err_duration', 'Duration: whole milliseconds, 1 to 600000.') };
      opts.duration = +d;
    }
    if (form.cancel) opts.cancel_on_move = true;
    const model = String(form.model || '').trim(), bone = String(form.bone || '').trim();
    if (model || bone) {
      if (!/^(0x)?[0-9a-fA-F]{1,16}$/.test(model)) return { error: t(s, 'err_model', 'Prop model: up to 16 hex digits.') };
      if (!/^\d+$/.test(bone) || +bone > 4095) return { error: t(s, 'err_bone', 'Prop bone: 0 to 4095.') };
      opts.prop = { model, bone: +bone };
    }
    return { opts };
  }

  // The line of script that plays it, as the game prints it.
  function code(e, o) {
    const q = JSON.stringify;
    if (e.kind === 's') return 'anim.scenario(' + q(e.hash) + (o && o.enter === false ? ', {enter = false}' : '') + ')';
    const parts = ['mode = ' + q(o.mode)];
    if (o.duration) parts.push('duration = ' + o.duration);
    if (o.cancel_on_move) parts.push('cancel_on_move = true');
    if (o.prop) parts.push('prop = {model = ' + q(o.prop.model) + ', bone = ' + o.prop.bone + '}');
    return 'anim.play(' + q(e.dict) + ', ' + q(e.clip) + ', {' + parts.join(', ') + '})';
  }

  // What the status line says.
  function statusText(s) {
    const st = s.status, e = st.entry;
    const words = {
      none: t(s, 'status_none', 'Nothing played yet'), asked: t(s, 'status_asked', 'Starting'), loading: t(s, 'status_loading', 'Loading'),
      playing: t(s, 'status_playing', 'Playing'), stopped: t(s, 'status_stopped', 'Stopped'),
      failed: e && e.kind === 's' ? t(s, 'status_failed_scenario', 'Did not start') : t(s, 'status_failed', 'Did not start: check the names'),
    };
    return words[st.state] + (e && st.state !== 'none' ? ' — ' + e.name : '');
  }

  const api = { state, receive, tabs, entries, options, code, statusText, entry };
  if (typeof module !== 'undefined' && module.exports) module.exports = api;
  if (typeof document === 'undefined') return;

  // ---- The window ----
  const $ = (id) => document.getElementById(id);
  const s = state();
  let mode = 'loop';
  const shown = () => entries(s);
  const tr = (key, fallback) => t(s, key, fallback);

  async function post(route, body) {
    try {
      const r = await fetch('/' + route, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body || {}) });
      return await r.json();
    } catch (e) {
      return { ok: false, error: tr('err_answer', 'The game did not answer.') };
    }
  }
  const note = (text) => { $('note').textContent = text || ''; };

  // The page's words in the server's language: data-t sets the text,
  // data-t-placeholder and data-t-title the attributes.
  function translate() {
    for (const el of document.querySelectorAll('[data-t]')) el.textContent = tr(el.dataset.t, el.textContent);
    for (const el of document.querySelectorAll('[data-t-placeholder]')) el.placeholder = tr(el.dataset.tPlaceholder, el.placeholder);
    for (const el of document.querySelectorAll('[data-t-label]')) el.setAttribute('aria-label', tr(el.dataset.tLabel, el.getAttribute('aria-label') || ''));
    document.documentElement.lang = tr('lang', document.documentElement.lang);
  }

  function selected() {
    const all = shown();
    return all.find((e) => e.key === s.selected) || all[0] || null;
  }
  function form() {
    return { mode, duration: $('duration').value, cancel: $('cancel').checked, model: $('prop-model').value, bone: $('prop-bone').value };
  }
  function opts(e) {
    return e.kind === 's' ? { opts: { enter: $('intro').checked } } : options(s, form());
  }
  const isFavourite = (e) => s.favourites.some((f) => f.key === e.key);

  // `follow`: the player moved, so the tabs and the list scroll to what is
  // selected. News from the game leaves both where they are.
  function renderTabs(follow) {
    const bar = $('tabs'), left = bar.scrollLeft;
    bar.replaceChildren(...tabs(s).map((tab) => {
      const b = document.createElement('button');
      b.type = 'button';
      b.setAttribute('aria-selected', String(tab.id === s.tab));
      b.append(tab.label + ' ');
      const n = document.createElement('span');
      n.className = 'n';
      n.textContent = String(tab.n);
      b.append(n);
      b.addEventListener('click', () => { s.tab = tab.id; render(); });
      return b;
    }));
    const on = bar.querySelector('[aria-selected="true"]');
    if (!follow) bar.scrollLeft = left;
    else if (on) on.scrollIntoView({ block: 'nearest', inline: 'nearest' });
  }

  function renderList(follow) {
    const all = shown(), current = selected(), ul = $('list'), top = ul.scrollTop;
    $('count').textContent = String(all.length);
    const playing = s.status.state === 'playing' && s.status.entry ? s.status.entry.key : null;
    ul.replaceChildren(...all.map((e) => {
      const li = document.createElement('li');
      li.setAttribute('role', 'option');
      li.setAttribute('aria-selected', String(current !== null && e.key === current.key));
      if (e.key === playing) li.className = 'playing';
      const main = document.createElement('span'); main.className = 'main'; main.textContent = e.name;
      const sub = document.createElement('span'); sub.className = 'sub';
      sub.textContent = e.kind === 's' ? (e.group ? e.group.label + ' · ' : '') + e.hash : e.dict;
      const star = document.createElement('button');
      star.type = 'button'; star.className = 'star'; star.textContent = isFavourite(e) ? '★' : '☆';
      star.title = tr('favourite', 'Favourite'); star.setAttribute('aria-pressed', String(isFavourite(e)));
      star.addEventListener('click', (ev) => { ev.stopPropagation(); favourite(e); });
      li.append(main, star, sub);
      li.addEventListener('click', () => { s.selected = e.key; render(); });
      li.addEventListener('dblclick', () => { s.selected = e.key; play(); });
      return li;
    }));
    if (!all.length) {
      const li = document.createElement('li');
      li.className = 'empty';
      li.textContent = s.query.trim() ? tr('empty', 'Nothing matches this search.') : tr('empty_tab', 'Nothing here yet.');
      ul.append(li);
    }
    const on = ul.querySelector('[aria-selected="true"]');
    if (!follow) ul.scrollTop = top;
    else if (on) on.scrollIntoView({ block: 'nearest' });
  }

  function renderDetail() {
    const e = selected();
    const scenario = !e || e.kind === 's';
    $('scenario-names').hidden = !scenario;
    $('clip-names').hidden = scenario;
    $('scenario-options').hidden = !scenario;
    $('clip-options').hidden = scenario;
    if (scenario) {
      $('s-name').textContent = e ? e.name : '-';
      $('s-group').textContent = e && e.group ? e.group.label : '-';
      $('s-hash').textContent = e ? e.hash : '-';
    } else {
      $('dict').textContent = e.dict;
      $('clip').textContent = e.clip;
    }
    const fav = e ? isFavourite(e) : false;
    $('fav').setAttribute('aria-pressed', String(fav));
    $('fav').textContent = tr('favourite', 'Favourite') + (fav ? ' ★' : '');
    for (const b of document.querySelectorAll('[data-mode]')) b.setAttribute('aria-checked', String(b.dataset.mode === mode));
    $('status').dataset.state = s.status.state;
    $('status-text').textContent = statusText(s);
    const o = e ? opts(e) : null;
    $('code').textContent = e ? (o.opts ? code(e, o.opts) : o.error) : '';
    $('code').parentElement.hidden = !e;
    for (const id of ['play', 'fav', 'copy']) $(id).disabled = !e;
  }

  function render(follow = true) {
    $('viewer').hidden = !s.open;
    if (!s.open) return;
    renderTabs(follow);
    renderList(follow);
    renderDetail();
  }

  function move(by) {
    const all = shown();
    if (!all.length) return;
    const cur = selected(), at = cur ? all.findIndex((e) => e.key === cur.key) : 0;
    const next = all[Math.min(all.length - 1, Math.max(0, at + by))];
    s.selected = next.key;
    render();
  }

  async function playEntry(e, typed) {
    const o = opts(e);
    if (o.error) return note(o.error);
    const r = await post('play', { entry: e.wire, opts: o.opts, typed: typed === true });
    note(r && r.ok ? '' : (r && r.error) || tr('err_play', 'Could not play it.'));
  }
  function play() { const e = selected(); if (e) playEntry(e); }

  async function favourite(e) {
    const r = await post('favourite', { entry: e.wire, on: !isFavourite(e) });
    if (!r || !r.ok) note((r && r.error) || tr('err_favourite', 'Could not change favourites.'));
  }

  async function copy() {
    const e = selected();
    if (!e) return;
    const o = opts(e);
    if (o.error) return note(o.error);
    const line = code(e, o.opts);
    let copied = false;
    try { await navigator.clipboard.writeText(line); copied = true; } catch (_) {
      const area = document.createElement('textarea');
      area.value = line; document.body.append(area); area.select();
      try { copied = document.execCommand('copy'); } catch (_) { copied = false; }
      area.remove();
    }
    await post('copy', { entry: e.wire, opts: o.opts });
    note(copied ? tr('copied', 'Copied. It is in your chat and console too.') : tr('copied_chat', 'In your chat and console: copy it from there.'));
  }

  const camera = (where) => post('camera', { move: where });
  const close = () => post('close', {});

  window.addEventListener('message', ({ data }) => {
    try {
      receive(s, data);
      const news = data ? data.action : '';
      if (news === 'open') { translate(); note(''); setTimeout(() => $('search').focus(), 0); }
      // The window opens at what was chosen last. The list for it comes right after, in `groups`.
      render(news === 'open' || news === 'groups');
    } catch (e) {
      note('The window could not read the game: ' + e.message);
    }
  });

  $('tabs').addEventListener('wheel', (ev) => {
    if (Math.abs(ev.deltaY) > Math.abs(ev.deltaX)) { $('tabs').scrollLeft += ev.deltaY; ev.preventDefault(); }
  }, { passive: false });
  $('search').addEventListener('input', (ev) => { s.query = ev.target.value; render(); });
  for (const id of ['duration', 'cancel', 'prop-model', 'prop-bone', 'intro']) $(id).addEventListener('input', renderDetail);
  for (const b of document.querySelectorAll('[data-mode]')) b.addEventListener('click', () => { mode = b.dataset.mode; renderDetail(); });
  for (const b of document.querySelectorAll('[data-cam]')) b.addEventListener('click', () => camera(b.dataset.cam));
  $('play').addEventListener('click', play);
  $('stop').addEventListener('click', () => post('stop', {}));
  $('fav').addEventListener('click', () => { const e = selected(); if (e) favourite(e); });
  $('copy').addEventListener('click', copy);
  $('close').addEventListener('click', close);
  $('byname').addEventListener('submit', (ev) => {
    ev.preventDefault();
    const e = entry(['c', $('by-dict').value.trim(), $('by-clip').value.trim()]);
    if (!e) return note(tr('err_names', 'Names: 1 to 200 characters, no spaces.'));
    playEntry(e, true);
  });

  document.addEventListener('keydown', (ev) => {
    const el = document.activeElement;
    const typing = el && (el.tagName === 'INPUT' || el.tagName === 'TEXTAREA') && el.id !== 'search';
    if (ev.key === 'Escape') { ev.preventDefault(); close(); return; }
    if (typing) return;
    if (ev.key === 'ArrowDown') { ev.preventDefault(); move(1); }
    else if (ev.key === 'ArrowUp') { ev.preventDefault(); move(-1); }
    else if (ev.key === 'PageDown') { ev.preventDefault(); move(10); }
    else if (ev.key === 'PageUp') { ev.preventDefault(); move(-10); }
    else if (ev.key === 'Enter' && (!el || el.tagName !== 'BUTTON')) { ev.preventDefault(); play(); }
    else if (el && el.id === 'search') return;
    else if (ev.key === 'q' || ev.key === 'Q') camera('left');
    else if (ev.key === 'e' || ev.key === 'E') camera('right');
    else if (ev.key === '+' || ev.key === '=') camera('in');
    else if (ev.key === '-') camera('out');
  });
})();

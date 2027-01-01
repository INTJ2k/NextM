// NextM's character screen: making somebody, and the clothes shop. The layout follows coderadev's illenium-appearance (MIT).
// It knows nothing of the game: the Luau side says what there is to choose, and hears what was chosen. What is paid is the server's to say.
//
// To the page:    {action: 'stock', parts: {part: text}}   the choices, before 'open': 'id;colour;tag' with '|' between, 'id id id' for the colours of a style
//                 {action: 'open', catalogue, look, strings, ready, leave, shop, money, outfits}
//                 {action: 'look', look, waiting}   what they wear now; waiting: a part being made
//                 {action: 'outfits', outfits}   {action: 'note', text}   {action: 'close'}
// From the page:  change {look, part}   turn {by}   pan {by}   zoom {by}   focus {on, light, side}   leave {}
//                 done {look, account, name}   drop {name}
// catalogue: [{id, label, focus, light, groups: [{id, label, focus}], parts: [{id, label, kind, none, price, focus, light, side, group, section, sheet}]}]
'use strict';

(() => {
  const STRINGS = {
    search: 'Search...', only_mine: 'Only what you own', off: 'Take off', none: 'NONE', free: 'FREE', owned: 'OWNED', style: 'STYLE', styles: 'STYLES', custom: 'CUSTOMIZATION',
    nothing: 'Nothing found', total: 'TOTAL COST', confirm: 'CONFIRM', leave: 'LEAVE', wait: 'ONE MOMENT', reset: 'Reset', natural: 'NATURAL', min: 'MIN', max: 'MAX', outfits: 'Outfits', pieces: '{n} PIECES',
    no_outfits: 'No outfits yet. Wear what you like and name it when you pay.', outfit_on: 'On. Confirm to keep it', drop: 'DELETE OUTFIT?', remove: 'Delete', cancel: 'Cancel', save: 'Save',
    you: 'IS THIS YOU?', later: 'You can change it later in the shops.', keep: 'SAVE YOUR LOOK', nothing_to_pay: 'Nothing to pay.', pay: 'PAYMENT METHOD', amount: 'TOTAL AMOUNT', cash: 'CASH', bank: 'CARD / BANK',
    available: 'Available: {n}', short: 'INSUFFICIENT', outfit_name: 'Save it as an outfit (name, optional)', leave_title: 'LEAVE WITHOUT SAVING?', leave_text: 'You get back what you wore before.', no_answer: 'No answer, try again',
    k_move: 'MOVE CAMERA', k_turn: 'ROTATE', k_zoom: 'ZOOM', k_focus: 'FOCUS', k_arrows: 'MOVE', k_select: 'SELECT', k_exit: 'EXIT', k_pay: 'CHECKOUT', tag_young: 'Young', tag_adult: 'Adult', tag_old: 'Older',
  };
  const PAGE = 60, VIEWS = ['body', 'face', 'legs', 'feet'];
  const BANK = '<svg viewBox="0 0 24 24"><path d="M12 2L2 7H22L12 2ZM2 9V20H4V9H2ZM6 9V20H8V9H6ZM10 9V20H12V9H10ZM14 9V20H16V9H14ZM18 9V20H20V9H18ZM2 22H22V24H2V22Z"/></svg>';
  const PART_ICON = {
    outfits: 'layers', tops: 'shirt', bottoms: 'pants', hands: 'watch', head: 'crown', face: 'users', skin: 'sun', hair: 'scissors', haircolor: 'paintbrush', brows: 'eye', browscolor: 'paintbrush', beard: 'face-slightly-smiling',
    beardcolor: 'paintbrush', lips: 'heart', liner: 'eye', shadow: 'sparkles', blush: 'sparkles', nails: 'hand', toenails: 'footprints', top: 'shirt', jacket: 'vest', dress: 'shirt', legs: 'pants', shoes: 'footprints',
    gloves: 'hand', watch: 'watch', bracelet: 'gem', ring: 'gem', hat: 'crown', glasses: 'glasses', mask: 'ghost', neck: 'harness', piercing: 'gem', tattooneck: 'scan-face', tattoohandl: 'hand', tattoohandr: 'hand',
    tattoochest: 'user', tattooback: 'user', tattoolegl: 'pants', tattoolegr: 'pants',
  };
  const HEX = /^#[0-9a-f]{6}$/i;

  const $ = (q, from = document) => from.querySelector(q);
  const $$ = (q, from = document) => [...from.querySelectorAll(q)];
  const list = (x) => (Array.isArray(x) ? x.filter((v) => v && typeof v === 'object') : []); // Luau's empty table is {}
  const esc = (x) => String(x ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]);
  const cash = (n) => '$' + Math.round(Number(n) || 0).toLocaleString('en-US');
  const icon = (n) => `<svg class="i" viewBox="0 0 24 24">${ICONS[n] || ICONS.shirt}</svg>`;
  const iconOf = (id) => icon(PART_ICON[id] || 'paintbrush');
  const RES = typeof GetParentResourceName === 'function' ? GetParentResourceName() : null;
  function tell(name, body = {}) {
    if (RES) fetch(`https://${RES}/${name}`, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) }).catch(() => {});
    else window.dispatchEvent(new CustomEvent('told', { detail: { name, body } })); // the preview
  }

  // ---- what a piece is called: hash -> [name, colour]
  const names = new Map();
  for (const [name, all] of Object.entries(NAMES)) for (const x of all.split('|')) names.set(x.slice(0, 8), [name, x.slice(8)]);
  const nameOf = (id) => names.get(id)?.[0] || '', colourOf = (id) => names.get(id)?.[1] || '';

  let S = STRINGS, stock = {}, d = null, look = {}, first = {}, past = [], waiting = false, busy = 0;
  let tab = null, group = null, view = null, find = '', mine = false, shown = 0, cards = [];
  const t = (key, vars = {}) => String(S[key] ?? key).replace(/\{(\w+)\}/g, (all, k) => vars[k] ?? all);

  let sayTimer;
  function say(text, bad) {
    $('.say')?.remove();
    $('#app').insertAdjacentHTML('beforeend', `<div class="say ${bad ? 'bad' : ''}">${esc(text)}</div>`);
    clearTimeout(sayTimer); sayTimer = setTimeout(() => $('.say')?.remove(), 3500);
  }

  // ---- the parts of a tab
  const theTab = () => d.tabs.find((x) => x.id === tab);
  const parts = () => d.tabs.flatMap((x) => x.parts);
  const part = () => theTab().parts.find((p) => p.id === view) || null;
  const groups = () => theTab().groups.filter((g) => (g.id === 'outfits' ? d.shop : theTab().parts.some((p) => p.group === g.id)));
  function entries() {
    if (group === 'outfits') return [{ id: 'outfits', label: t('outfits') }];
    const out = [];
    for (const p of theTab().parts) {
      if (group && p.group !== group) continue;
      if (p.kind !== 'steps') out.push(p);
      else if (!out.some((e) => e.id === 's:' + p.section)) out.push({ id: 's:' + p.section, label: p.section });
    }
    return out;
  }
  const has = (o, id) => o.id === id || Boolean(o.all?.includes(id));
  const chosen = (p) => p.options.find((o) => has(o, look[p.id])) || null;
  const owned = (id) => d.owned.has(id);

  // ---- changes
  function set(changes, id) {
    const next = { ...look };
    for (const [k, v] of Object.entries(changes)) { if (v === null) delete next[k]; else next[k] = v; }
    if (JSON.stringify(next) === JSON.stringify(look)) return;
    past.push(look); if (past.length > 60) past.shift();
    look = next; tell('change', { look, part: id ?? null }); marks();
  }
  function undo() { if (past.length) { look = past.pop(); tell('change', { look, part: null }); if (view) draw(); else marks(); } }
  // What it comes to: the server counts it again, the same way.
  function quote() {
    const lines = [];
    if (d.shop) for (const p of parts()) if (look[p.id] !== undefined && look[p.id] !== first[p.id]) lines.push({ label: p.label, price: owned(look[p.id]) ? 0 : p.price || 0 });
    return { lines, total: lines.reduce((n, l) => n + l.price, 0), changed: [...new Set([...Object.keys(look), ...Object.keys(first)])].some((k) => look[k] !== first[k]) };
  }

  // ---- drawing
  function go(id) {
    if (!d.tabs.some((x) => x.id === id)) return;
    tab = id; group = null; view = null; find = '';
    const many = d.tabs.length > 1;
    $('#tabs').innerHTML = (many ? '<kbd><span>Q</span></kbd>' : '') + d.tabs.map((x) => `<button class="${x.id === id ? 'on' : ''}" data-do="tab" data-id="${esc(x.id)}">${esc(x.label)}</button>`).join('') + (many ? '<kbd><span>E</span></kbd>' : '');
    const only = !groups().length && entries().length === 1;
    if (only) enter(null, entries()[0].id); else { aim(); draw(); }
  }
  function enter(g, v) {
    group = g ?? group; view = v ?? entries()[0]?.id ?? null; find = '';
    aim(); draw();
  }
  function draw() {
    const x = theTab(), gs = groups();
    if (view === null) {
      const l = gs.length ? gs.map((g) => ['group', g.id, g.label]) : entries().map((e) => ['view', e.id, e.label]);
      $('#left').innerHTML = `<div class="crumb"><h1>${esc(x.label)}</h1></div><div class="list">${l.map(([a, id, n]) => `<button data-do="${a}" data-id="${esc(id)}">${iconOf(id.startsWith('s:') ? 'tattoochest' : id)}${esc(n)}</button>`).join('')}</div>`;
      $('#right').hidden = true; bill(); return;
    }
    const es = entries(), g = gs.find((y) => y.id === group), alone = !gs.length && es.length === 1;
    const at = es.find((e) => e.id === view)?.label || '';
    $('#left').innerHTML = `<div class="crumb">${alone ? '' : '<button class="back" data-do="back">&lt;</button>'}<button data-do="back">${esc(x.label)}</button>${g ? `<button data-do="group" data-id="${esc(g.id)}">${esc(g.label)}</button>` : ''}${group === 'outfits' || alone ? '' : `<button>${esc(at)}</button>`}</div>
      <div class="shop">${gs.length ? `<div class="col">${gs.map((y) => `<button class="${y.id === group ? 'in' : ''}" title="${esc(y.label)}" data-do="group" data-id="${esc(y.id)}">${iconOf(y.id)}</button>`).join('')}</div>` : ''}
      ${group === 'outfits' || alone ? '' : `<div class="col kinds">${es.map((e) => `<button title="${esc(e.label)}" data-do="view" data-id="${esc(e.id)}">${iconOf(e.id.startsWith('s:') ? 'tattoochest' : e.id)}</button>`).join('')}</div>`}
      <div class="main"></div></div>`;
    if (view === 'outfits') outfits(); else if (view.startsWith('s:')) sliders(); else if (part().kind === 'tones') tones(); else pieces();
    marks();
    $('.kinds .on')?.scrollIntoView({ block: 'nearest' });
  }

  // One picture of a sheet.
  function picture(p, o, fallback) {
    const s = p.sheet;
    if (!s || !Number.isInteger(o.at)) return `<div class="pic"><b>${esc(fallback)}</b></div>`;
    const x = s.cols > 1 ? (o.at % s.cols) / (s.cols - 1) * 100 : 0, y = s.rows > 1 ? Math.floor(o.at / s.cols) / (s.rows - 1) * 100 : 0;
    return `<div class="pic"><i style="background-image:url('${esc(encodeURI(s.src))}');background-size:${s.cols * 100}% ${s.rows * 100}%;background-position:${x}% ${y}%"></i></div>`;
  }
  const label = (p, o) => o.name || `${p.label} ${o.n}`;

  function pieces() {
    const p = part();
    $('.main').innerHTML = `<div class="find"><label><svg class="i" viewBox="0 0 24 24"><circle cx="11" cy="11" r="8"/><path d="m21 21-4.3-4.3"/></svg><input id="search" placeholder="${esc(t('search'))}" value="${esc(find)}" autocomplete="off" spellcheck="false"></label>
      ${d.shop && d.owned.size ? `<button class="${mine ? 'on' : ''}" title="${esc(t('only_mine'))}" data-do="mine">${icon('funnel')}</button>` : ''}
      ${p.none ? `<button title="${esc(t('off'))}" data-do="off">${icon('trash')}</button>` : ''}</div><div class="cards"></div>`;
    $('#search').addEventListener('input', (e) => { find = e.target.value; fill(); });
    $('.main .cards').addEventListener('scroll', (e) => { const l = e.target; if (shown < cards.length && l.scrollHeight - l.scrollTop - l.clientHeight < 500) more(); }, { passive: true });
    fill(true);
  }
  function fill(seek) {
    const p = part(), q = find.trim().toLowerCase(), box = $('.main .cards');
    cards = p.options.filter((o) => (!q || o.words.includes(q)) && (!mine || !d.shop || (o.all || [o.id]).some(owned)));
    if (p.none && !q && !(mine && d.shop)) cards = [null, ...cards];
    shown = 0; box.innerHTML = cards.length ? '' : `<p class="empty" style="grid-column:1/-1">${esc(t('nothing'))}</p>`; box.scrollTop = 0;
    const at = seek ? cards.findIndex((o) => o && has(o, look[p.id])) : -1;
    do more(); while (shown <= at);
    if (at > 11) $('.card.on', box)?.scrollIntoView({ block: 'center' });
  }
  function more() { $('.main .cards').insertAdjacentHTML('beforeend', cards.slice(shown, shown + PAGE).map(card).join('')); shown += PAGE; }
  function card(o) {
    const p = part();
    if (!o) return `<button class="card ${look[p.id] === undefined ? 'on' : ''}" data-do="off"><div class="pic"><em>${icon('x')}</em></div><div class="name"><span>${esc(t('none'))}</span></div></button>`;
    const on = has(o, look[p.id]), name = label(p, o), all = o.all || [o.id];
    const price = on ? icon('check') : !d.shop || !p.price ? `<span class="free">${esc(t('free'))}</span>` : all.some(owned) ? `<span class="free">${esc(t('owned'))}</span>` : `<span class="price"><u>$</u>${p.price}</span>`;
    return `<button class="card ${on ? 'on' : ''}" title="${esc(name)}" data-do="card" data-i="${o.n}">${picture(p, o, name)}${all.length > 1 ? `<span class="many">${all.length}</span>` : ''}<div class="name"><span>${esc(name.toUpperCase())}</span>${price}</div></button>`;
  }

  // The colours one style comes in. There is a picture of the style only: a colour shows as its own colours, by its name.
  const DYES = { black: '#17171a', white: '#f5f5f2', gray: '#8a8a90', grey: '#8a8a90', charcoal: '#3a3b40', silver: '#c3c6cc', red: '#c92a2f', maroon: '#6b1826', burgundy: '#6b1830', crimson: '#a3142e', wine: '#5b1430', pink: '#f07fb0', magenta: '#d0308f', fuchsia: '#d62c93', rose: '#e58a98', coral: '#f27762', salmon: '#f39a82', peach: '#f6bd98', orange: '#ee7a22', rust: '#a4481f', copper: '#b06a3b', bronze: '#8f6a3a', brown: '#6b4630', chocolate: '#4b2e20', tan: '#c6a27a', beige: '#dccbae', cream: '#f1e7cf', ivory: '#f3ecdc', khaki: '#b3a077', sand: '#d5bf98', camel: '#b98a55', gold: '#d2a43c', mustard: '#d0a02c', yellow: '#f0cf3a', lime: '#b1da3a', green: '#3b8a48', olive: '#6d6f37', mint: '#a6dfc3', sage: '#9fae8b', forest: '#234f34', emerald: '#1c8a5f', teal: '#1c7f82', turquoise: '#35bdb5', aqua: '#58cfd4', cyan: '#38c5e0', blue: '#2f62c4', navy: '#1d2a50', indigo: '#33408a', denim: '#49699a', sky: '#8cc3ea', purple: '#6d3ba0', violet: '#7a4fc0', lavender: '#b9a3e0', lilac: '#c3a5dc', plum: '#5e2a56', nude: '#dcb398', stone: '#a9a294', clear: '#dfe8ee', plaid: '', camo: '#5a5f41', leopard: '#b98b4e' };
  function swatch(id, i) {
    const name = colourOf(id), found = [];
    for (const words of name.toLowerCase().split(/,|&|\/|\band\b/)) {
      const w = words.match(/[a-z]+/g) || [], hue = DYES[w.findLast((x) => DYES[x])];
      if (hue) found.push(`color-mix(in srgb, ${hue}, ${w.some((x) => x === 'dark' || x === 'deep') ? '#000 38%' : w.some((x) => x === 'light' || x === 'pale' || x === 'pastel') ? '#fff 45%' : '#000 0%'})`);
    }
    const n = found.length, stops = found.map((c, k) => `${c} ${k / n * 100}% ${(k + 1) / n * 100}%`).join(',');
    return n ? `<div class="pic"><s style="background:linear-gradient(135deg,${stops})"></s></div>` : `<div class="pic"><b>${i + 1}</b></div>`;
  }
  function styles() {
    const p = view && !view.startsWith('s:') && view !== 'outfits' ? part() : null, o = p && p.kind !== 'tones' ? chosen(p) : null, box = $('#right');
    box.hidden = !o || !o.all; if (box.hidden) { box.replaceChildren(); return; }
    const top = box.dataset.of === o.id ? $('.cards', box)?.scrollTop || 0 : 0;
    box.dataset.of = o.id;
    box.innerHTML = `<h2>${esc(t('custom'))}</h2><div class="bar">${esc(t('styles'))}</div><div class="cards">${o.all.map((id, i) => `<button class="card ${look[p.id] === id ? 'on' : ''}" title="${esc(colourOf(id))}" data-do="style" data-id="${id}">${swatch(id, i)}<div class="name"><span>${esc((colourOf(id) || `${t('style')} ${i + 1}`).toUpperCase())}</span></div></button>`).join('')}</div>`;
    $('.cards', box).scrollTop = top;
  }

  function tones() {
    const p = part();
    $('.main').innerHTML = `<div class="scroll"><div><div class="bar"><span>${esc(p.label)}</span></div><div class="box"><div class="dots">${p.options.map((o) => `<button data-do="tone" data-id="${o.id}" style="--c:${HEX.test(o.color) ? o.color : '#777'}"></button>`).join('')}</div></div></div></div>`;
  }

  // ---- sliders: each step is one of the game's own shapes
  function sliders() {
    const l = theTab().parts.filter((p) => p.kind === 'steps' && 's:' + p.section === view);
    $('.main').innerHTML = `<div class="scroll">${l.map((p) => `<div data-key="${p.id}"><div class="bar"><span>${esc(p.label)}</span><div><button data-do="step" data-n="-1">‹</button><output></output><button data-do="step" data-n="1">›</button></div></div>
      <div class="box ends">${esc(t('min'))}<input type="range" min="0" max="${p.options.length - 1}">${esc(t('max'))}</div></div>`).join('')}${l.some((p) => p.none || first[p.id] !== undefined) ? `<button class="wide" data-do="plain">${esc(t('reset'))}</button>` : ''}</div>`;
  }
  const stepped = (box) => theTab().parts.find((p) => p.id === box.dataset.key);
  function slid(box) {
    const p = stepped(box), max = p.options.length - 1, i = p.options.findIndex((o) => o.id === look[p.id]), at = i < 0 ? Math.round(max / 2) : i, bar = $('input', box);
    bar.value = at; bar.style.setProperty('--at', (max ? at / max * 100 : 0) + '%'); bar.classList.toggle('natural', i < 0);
    $('output', box).textContent = i < 0 ? t('natural') : `${i + 1}/${max + 1}`;
  }

  // ---- outfits
  function outfits() {
    $('.main').innerHTML = `<div class="scroll" style="gap:3px">${d.outfits.length ? d.outfits.map((o, i) => `<div class="outfit"><button data-do="outfit" data-i="${i}">${icon('layers')}<span>${esc(o.name)}</span><small>${esc(t('pieces', { n: Object.keys(o.look).length }))}</small></button><button data-do="drop" data-i="${i}">${icon('trash')}</button></div>`).join('') : `<p class="empty">${esc(t('no_outfits'))}</p>`}</div>`;
  }
  function kept(l) {
    d.outfits = list(l).map((o) => ({ name: String(o.name ?? ''), look: o.look && typeof o.look === 'object' && !Array.isArray(o.look) ? o.look : {} }));
    d.owned = new Set(d.outfits.flatMap((o) => Object.values(o.look)));
  }

  // After a change: what is drawn is made to agree, where it is.
  function marks() {
    if (!d) return;
    const p = view && part();
    if (p && p.kind === 'tones') for (const b of $$('.dots button')) b.classList.toggle('on', b.dataset.id === look[p.id]);
    else if (p && $('.main .cards')) { const old = $$('.main .card'); cards.slice(0, shown).forEach((o, i) => { const html = card(o); if (old[i] && old[i].outerHTML !== html) { const on = old[i] === document.activeElement; old[i].outerHTML = html; if (on) $$('.main .card')[i].focus(); } }); }
    for (const box of $$('.main [data-key]')) slid(box);
    const es = view ? entries() : [];
    $$('.kinds button').forEach((b, i) => { b.classList.toggle('on', es[i]?.id === view); b.classList.toggle('has', Boolean(es[i]?.options && (es[i].none ? look[es[i].id] !== undefined : look[es[i].id] !== first[es[i].id]))); });
    styles(); bill();
  }
  function bill() {
    const q = quote();
    $('#cost').textContent = t('total'); $('#total').textContent = q.total ? cash(q.total) : t('free');
    $('#confirm').disabled = waiting; $('#confirm').textContent = waiting ? t('wait') : t('confirm');
  }

  // ---- questions
  function ask(html) {
    return new Promise((done) => {
      $('#app').insertAdjacentHTML('beforeend', `<div class="veil"><form class="ask">${html}</form></div>`);
      const v = $('.veil:last-child'), end = (x) => { v.remove(); done(x); };
      v.addEventListener('submit', (e) => { e.preventDefault(); $('[data-yes]:not(:disabled)', v)?.click(); });
      v.addEventListener('mousedown', (e) => { if (e.target === v) end(null); });
      v.addEventListener('click', (e) => { const b = e.target.closest('button'); if (!b || b.disabled) return; e.preventDefault(); end(b.dataset.yes ? { yes: b.dataset.yes, name: $('input', v)?.value.trim() || '' } : null); });
      v.end = end;
    });
  }
  const two = (yes) => `<div class="two"><button type="button" class="wide">${esc(t('cancel'))}</button><button type="button" class="wide go" data-yes="cash">${esc(yes)}</button></div>`;
  const sure = (title, text, yes) => ask(`<h2>${esc(title)}</h2><p>${esc(text)}</p>${two(yes)}`);

  async function confirm() {
    if (busy || waiting || $('.veil')) return;
    const q = quote(), now = d;
    const name = d.shop ? `<input maxlength="30" placeholder="${esc(t('outfit_name'))}" autocomplete="off" spellcheck="false">` : '';
    const way = (a, mark) => { const ok = d.money[a] >= q.total; return `<button type="button" class="pay" data-yes="${a}" ${ok ? '' : 'disabled'}><u>${mark}</u><span>${esc(t(a))}<small>${esc(t('available', { n: cash(d.money[a]) }))}</small></span>${ok ? '' : `<em>${esc(t('short'))}</em>`}</button>`; };
    const r = await ask(!q.total ? `<h2>${esc(t(d.fresh ? 'you' : 'keep'))}</h2><p>${esc(t(d.fresh ? 'later' : 'nothing_to_pay'))}</p>${name}${two(d.fresh ? d.ready : t('save'))}`
      : `<h2>${esc(t('pay'))}</h2><div class="lines">${q.lines.map((l) => `<div><span>${esc(l.label)}</span><span>${l.price ? cash(l.price) : esc(t('owned'))}</span></div>`).join('')}</div><div class="sum"><span>${esc(t('amount'))}</span><span>${cash(q.total)}</span></div>${name}${way('cash', '$')}${way('bank', BANK)}<button type="button" class="wide">${esc(t('cancel'))}</button>`);
    if (!r || d !== now || busy) return;
    busy = setTimeout(() => { busy = 0; if (d) say(t('no_answer'), true); }, 9000); // closed by the server, or told why not
    tell('done', { look, account: r.yes, name: r.name });
  }
  async function leave() {
    if (busy || $('.veil') || !d.leave) return;
    const now = d;
    if (quote().changed && !(await sure(t('leave_title'), t('leave_text'), t('leave')))) return;
    if (d === now) tell('leave');
  }

  const acts = {
    tab: (el) => go(el.dataset.id), group: (el) => { view = null; enter(el.dataset.id); }, view: (el) => enter(null, el.dataset.id),
    back: () => { if (!groups().length && entries().length === 1) return; group = null; view = null; aim(); draw(); },
    confirm, leave, off: () => { const p = part(); if (p?.none) set({ [p.id]: null }, p.id); },
    mine: () => { mine = !mine; pieces(); },
    card: (el) => { const p = part(), o = p.options.find((x) => x.n === +el.dataset.i); if (has(o, look[p.id])) return; set({ [p.id]: (o.all || []).find(owned) || o.id }, p.id); },
    style: (el) => set({ [part().id]: el.dataset.id }, part().id), tone: (el) => set({ [part().id]: el.dataset.id }, part().id),
    step: (el) => { const box = el.closest('[data-key]'), p = stepped(box), o = p.options[Math.max(0, Math.min(p.options.length - 1, +$('input', box).value + +el.dataset.n))]; set({ [p.id]: o.id }, p.id); },
    plain: () => { const c = {}; for (const box of $$('.main [data-key]')) { const p = stepped(box); c[p.id] = p.none ? null : first[p.id] ?? look[p.id] ?? null; } set(c, null); },
    outfit: (el) => { const o = d.outfits[+el.dataset.i], c = {}; for (const p of parts()) { if (o.look[p.id]) c[p.id] = o.look[p.id]; else if (p.none) c[p.id] = null; } set(c, null); say(t('outfit_on')); },
    drop: async (el) => { const o = d.outfits[+el.dataset.i], now = d; if ((await sure(t('drop'), o.name, t('remove'))) && d === now) tell('drop', { name: o.name }); },
  };
  document.addEventListener('click', (e) => { const el = e.target.closest('[data-do]'); if (el && !el.disabled && d) acts[el.dataset.do](el); });
  $('#left').addEventListener('input', (e) => { // drawn while it is dragged, worn when it is let go
    const el = e.target; if (el.type !== 'range') return;
    const box = el.closest('[data-key]'), max = +el.max; el.classList.remove('natural'); el.style.setProperty('--at', (max ? el.value / max * 100 : 0) + '%'); $('output', box).textContent = `${+el.value + 1}/${max + 1}`;
  });
  $('#left').addEventListener('change', (e) => { const el = e.target; if (el.type === 'range') { const p = stepped(el.closest('[data-key]')); set({ [p.id]: p.options[+el.value].id }, p.id); } });

  // ---- the camera
  let cam = 'body', drag = null, frame = 0, move = {};
  function aim(on) {
    const x = theTab(), p = view ? part() : null, g = x.groups.find((y) => y.id === group);
    cam = on || p?.focus || g?.focus || x.focus || 'body';
    tell('focus', { on: cam, light: Boolean(p?.light || x.light), side: on ? undefined : p?.side || 0 });
  }
  const stage = $('#stage');
  const add = (k, v) => { move[k] = (move[k] || 0) + v; frame ||= setTimeout(() => { const m = move; frame = 0; move = {}; if (d) for (const [name, by] of Object.entries(m)) tell(name, { by }); }, 40); };
  document.addEventListener('contextmenu', (e) => e.preventDefault());
  stage.addEventListener('pointerdown', (e) => {
    if (!d) return;
    if (e.button === 1) { e.preventDefault(); return aim(VIEWS[(VIEWS.indexOf(cam) + 1) % VIEWS.length]); }
    drag = { x: e.clientX, y: e.clientY, turn: e.button === 2 }; stage.setPointerCapture(e.pointerId);
  });
  stage.addEventListener('pointermove', (e) => {
    if (!drag) return;
    if (e.clientX !== drag.x) add('turn', (e.clientX - drag.x) / innerHeight * 240); // degrees
    if (!drag.turn && e.clientY !== drag.y) add('pan', (e.clientY - drag.y) / innerHeight * 1.6); // metres
    drag.x = e.clientX; drag.y = e.clientY;
  });
  for (const end of ['pointerup', 'pointercancel']) stage.addEventListener(end, () => { drag = null; });
  stage.addEventListener('wheel', (e) => { e.preventDefault(); if (d) tell('zoom', { by: Math.sign(e.deltaY) }); }, { passive: false });

  document.addEventListener('keydown', (e) => {
    if (!d) return;
    const veil = $('.veil'), typing = e.target.matches?.('input:not([type=range])');
    if (e.key === 'Escape') { e.preventDefault(); if (veil) return veil.end(null); if (typing) return e.target.blur(); return d.leave ? leave() : acts.back(); }
    if (e.key === 'Tab') { e.preventDefault(); return veil ? undefined : confirm(); }
    if (veil || typing) return;
    if (e.ctrlKey && e.code === 'KeyZ') { e.preventDefault(); return undo(); }
    const step = (n) => { const i = d.tabs.findIndex((x) => x.id === tab); if (d.tabs.length > 1) go(d.tabs[(i + n + d.tabs.length) % d.tabs.length].id); };
    if (e.code === 'KeyQ') step(-1); else if (e.code === 'KeyE') step(1); else if (e.key === 'Backspace' && view !== null) acts.back();
    else if (/^Arrow/.test(e.key) && !e.target.matches('input')) {
      const all = $$(view === null ? '.list button' : '.main .card, .main .dots button, .main .outfit > button:first-child'); if (!all.length) return;
      e.preventDefault(); const i = all.indexOf(document.activeElement), wide = view === null || view === 'outfits' ? 1 : $('.dots') ? 12 : 4;
      const n = i < 0 ? 0 : i + ({ ArrowRight: 1, ArrowLeft: -1, ArrowDown: wide, ArrowUp: -wide })[e.key]; all[Math.max(0, Math.min(all.length - 1, n))].focus();
    }
  });

  // ---- the keys, and the size of the screen
  const mouse = (p) => `<svg viewBox="0 0 24 28">${{ left: '<path d="M5 11V9a7 7 0 0 1 7-7v9z" fill="#fff" stroke="none"/>', right: '<path d="M19 11V9a7 7 0 0 0-7-7v9z" fill="#fff" stroke="none"/>' }[p] || ''}<rect x="5" y="2" width="14" height="24" rx="7"/><path d="M5 11h14M12 2v9"/>${p === 'wheel' || p === 'press' ? `<rect x="10.2" y="4.5" width="3.6" height="${p === 'press' ? 7 : 5.5}" rx="1.8" fill="#fff" stroke="none"/>` : ''}</svg>`;
  const key = (x) => `<kbd><span>${x}</span></kbd>`;
  const keys = () => { $('#keys').innerHTML = [[[mouse('left'), 'k_move'], [mouse('right'), 'k_turn'], [mouse('wheel'), 'k_zoom'], [mouse('press'), 'k_focus']], [[key('↔'), 'k_arrows'], [key('↵'), 'k_select'], ...(d.leave ? [[key('ESC'), 'k_exit']] : []), [key('TAB'), 'k_pay']]]
    .map((r) => `<div>${r.map(([a, b]) => `<span>${a}${esc(t(b))}</span>`).join('<s>/</s>')}</div>`).join(''); };
  function size() { const z = innerHeight / 1080, a = $('#app'); a.style.zoom = z; a.style.width = innerWidth / z + 'px'; a.style.height = '1080px'; }
  addEventListener('resize', size); size();

  // ---- messages
  // One left out keeps its place, so that the others keep their picture.
  const unpack = (p, text) => text.split('|').map((x, at) => {
    const [ids, color, tag] = x.split(';'), all = ids.split(' ');
    if (!ids) return null;
    const named = all.find(nameOf), age = tag ? t('tag_' + tag) : '';
    const name = !named ? '' : p.id.startsWith('tattoo') && colourOf(named) ? `${colourOf(named)}, ${nameOf(named)}` : nameOf(named); // a tattoo's own name is where the colour is
    return { id: all[0], n: at + 1, at, color, all: all.length > 1 ? all : undefined, name, words: `${name || `${p.label} ${at + 1}`} ${age} ${all.map(colourOf).join(' ')}`.toLowerCase() };
  }).filter(Boolean);

  function open(m) {
    clearTimeout(busy); busy = 0; $$('.veil, .say').forEach((x) => x.remove());
    S = { ...STRINGS, ...(m.strings && typeof m.strings === 'object' ? m.strings : {}) };
    const tabs = list(m.catalogue).map((c) => ({ ...c, groups: list(c.groups), parts: list(c.parts).map((p) => ({ ...p, section: p.section || p.label, options: unpack(p, stock[p.id] ?? '') })).filter((p) => p.options.length) })).filter((c) => c.parts.length);
    stock = {};
    if (!tabs.length) return;
    const money = m.money && typeof m.money === 'object' ? m.money : {};
    d = { tabs, shop: m.shop === true, fresh: !m.leave, leave: m.leave || '', ready: m.ready || t('save'), money: { cash: Number(money.cash) || 0, bank: Number(money.bank) || 0 } };
    kept(m.outfits);
    look = { ...(m.look ?? {}) }; first = { ...look }; past = []; waiting = false; mine = false;
    $('#money').innerHTML = `<div>$ <span>${cash(d.money.cash).slice(1)}</span></div><div>${BANK}<span>${cash(d.money.bank).slice(1)}</span></div>`;
    $('#money').hidden = !d.shop;
    $('#leave').hidden = !d.leave; $('#leave').textContent = t('leave');
    keys(); $('#app').hidden = false;
    go(tabs[0].id);
  }
  function close() { d = null; clearTimeout(busy); busy = 0; drag = null; $('#app').hidden = true; $$('.veil, .say').forEach((x) => x.remove()); }

  addEventListener('message', (e) => {
    const m = e.data;
    if (!m || typeof m !== 'object') return;
    if (m.action === 'stock') Object.assign(stock, m.parts);
    else if (m.action === 'open') open(m);
    else if (m.action === 'close') close();
    else if (!d) return;
    else if (m.action === 'note') { clearTimeout(busy); busy = 0; say(m.text, true); }
    else if (m.action === 'outfits') { kept(m.outfits); if (view === 'outfits') outfits(); marks(); }
    else if (m.action === 'look') {
      if (m.look && typeof m.look === 'object') look = { ...m.look };
      waiting = Boolean(m.waiting); marks();
      $('.main .card.on')?.classList.toggle('try', waiting);
    }
  });

})();

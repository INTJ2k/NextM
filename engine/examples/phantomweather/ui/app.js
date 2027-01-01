/* Phantom Weather page: the snow over the game, and the window.
 * Created by BlckPhantom */
(() => {
  'use strict';
  const $ = (s, r = document) => r.querySelector(s);
  const clamp = (v, a, b) => Math.max(a, Math.min(b, v));
  // The game sends an empty list as {}.
  const arr = (v) => (Array.isArray(v) ? v : []);
  const DEMO = new URLSearchParams(location.search).get('demo');
  const KEYS = ['flakes', 'wind', 'haze', 'frost'];
  let text = {};
  const say = (k, v) => String(text[k] || k).replace('%s', v == null ? '' : v);

  async function post(name, data = {}) {
    if (window.demoPost) return window.demoPost(name, data);
    try { await fetch('/' + name, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(data) }); } catch (e) { /* the game is gone */ }
  }

  /* ================================================================
   * The snow
   *
   * The flakes hang in the world, not on the screen: each has a place
   * in a box of air by the camera, and one that leaves on one side
   * comes in on the other. The game tells us where the camera is.
   * ============================================================== */
  const canvas = $('#snow'), g = canvas.getContext('2d');
  const QUALITY = { off: 0, low: 0.3, normal: 0.65, high: 1 };
  // The box sits ahead of the camera, where they are seen.
  // Half the box in metres, how many at most, and the size in metres.
  const LAYERS = [
    { half: 4, most: 900, size: [0.008, 0.018], far: false },
    { half: 11, most: 1700, size: [0.016, 0.034], far: false },
    { half: 30, most: 2400, size: [0.035, 0.07], far: true },
  ];
  const level = { flakes: 0, wind: 0, haze: 0, frost: 0 };
  let from = { ...level }, to = { ...level }, began = 0, takes = 0;
  let mine = { quality: 'normal', sound: true, frost: true };
  let shelter = 'out', cover = false, hour = 12;
  const roof = { near: 1, far: 1, air: 1 };      // eased, 1 = under the open sky
  let day = 1;                                   // 1 by day, 0 at night
  let easy = 1;                                  // fewer flakes when the PC can't keep up
  const cam = { x: 0, y: 0, z: 0, h: 0, p: 0, f: 50 };       // as drawn
  let last = null, before = null;                             // as told
  const speed = { x: 0, y: 0, z: 0 };                         // of the camera, m/s

  const rnd = (a, b) => a + Math.random() * (b - a);
  for (const L of LAYERS) {
    L.f = Array.from({ length: L.most }, () => ({
      x: rnd(0, 2 * L.half), y: rnd(0, 2 * L.half), z: rnd(0, 2 * L.half),
      s: rnd(...L.size), fall: rnd(0.75, 1.3), sway: rnd(0.1, 0.45), at: rnd(0, 6.28), turn: rnd(0.6, 1.8), k: Math.random() < 0.25 ? 1 : 0,
    }));
  }
  const drift = { x: 0, y: 0, z: 0 };            // how far a plain flake has come

  // A soft round flake, and a crystal for the ones that come close.
  const sprites = [0, 1].map((kind) => {
    const c = document.createElement('canvas'); c.width = c.height = 64;
    const s = c.getContext('2d'), r = s.createRadialGradient(32, 32, 0, 32, 32, 32);
    r.addColorStop(0, 'rgba(255,255,255,1)'); r.addColorStop(0.35, 'rgba(250,253,255,.85)'); r.addColorStop(1, 'rgba(235,244,255,0)');
    if (!kind) { s.fillStyle = r; s.fillRect(0, 0, 64, 64); return c; }
    s.globalAlpha = 0.45; s.fillStyle = r; s.fillRect(0, 0, 64, 64); s.globalAlpha = 1;
    s.strokeStyle = 'rgba(255,255,255,.95)'; s.lineWidth = 3; s.lineCap = 'round'; s.translate(32, 32);
    for (let i = 0; i < 6; i++) { s.rotate(Math.PI / 3); s.beginPath(); s.moveTo(0, 0); s.lineTo(0, -26); s.moveTo(-7, -21); s.lineTo(0, -14); s.lineTo(7, -21); s.stroke(); }
    return c;
  });

  let W = 0, H = 0;
  function size() {
    // At 4K the flakes are drawn smaller and stretched: nobody sees it.
    const k = Math.min(1, 1920 / innerWidth);
    W = canvas.width = Math.max(1, Math.round(innerWidth * k));
    H = canvas.height = Math.max(1, Math.round(innerHeight * k));
    $('#stage').style.setProperty('--fit', Math.min(innerWidth / 1600, innerHeight / 900));
    if (level.frost > 0) frost();
  }

  const turn = (a, b) => ((b - a + 540) % 360) - 180;
  function follow(now, dt) {
    if (!last) return;
    // Where it will be by now, but never guessing further than a moment.
    const ahead = clamp((now - last.t) / 1000, 0, 0.08);
    const pull = 1 - Math.exp(-dt * 30);
    const span = before ? clamp((last.t - before.t) / 1000, 0.015, 0.5) : 0;
    const want = { x: last.x, y: last.y, z: last.z, h: last.h, p: last.p, f: last.f };
    for (const k of ['x', 'y', 'z']) {
      const v = span ? (last[k] - before[k]) / span : 0;
      speed[k] += (v - speed[k]) * (1 - Math.exp(-dt * 12));
      want[k] += v * ahead;
    }
    if (span) { want.h += turn(before.h, last.h) / span * ahead; want.p += (last.p - before.p) / span * ahead; }
    if (Math.hypot(want.x - cam.x, want.y - cam.y, want.z - cam.z) > 15) Object.assign(cam, want); // a teleport or a cut
    for (const k of ['x', 'y', 'z', 'p', 'f']) cam[k] += (want[k] - cam[k]) * pull;
    cam.h += turn(cam.h, want.h) * pull;
  }

  function fall(t, dt) {
    const gust = 0.75 + 0.25 * Math.sin(t * 0.7) + 0.2 * Math.sin(t * 1.9 + 1);
    const blow = level.wind * 13 * gust + 0.25, way = 0.6 + Math.sin(t * 0.05) * 0.5;
    const v = { x: Math.cos(way) * blow, y: Math.sin(way) * blow, z: -(1.1 + level.wind * 1.8) };
    drift.x += v.x * dt; drift.y += v.y * dt; drift.z += v.z * dt;

    const h = cam.h * Math.PI / 180, p = cam.p * Math.PI / 180;
    const sh = Math.sin(h), ch = Math.cos(h), sp = Math.sin(p), cp = Math.cos(p);
    // Heading 0 looks north (+y), 90 west (-x).
    const fx = -sh * cp, fy = ch * cp, fz = sp, ux = sh * sp, uy = -ch * sp, uz = cp;
    const zoom = H / 2 / Math.tan(clamp(cam.f, 10, 120) * Math.PI / 360);
    const light = 0.5 + 0.5 * day, amount = level.flakes * QUALITY[mine.quality] * easy;
    // What a flake moves past the camera while the picture is taken.
    const shot = 0.014, mx = (v.x - speed.x) * shot, my = (v.y - speed.y) * shot, mz = (v.z - speed.z) * shot;
    const streak = Math.hypot(mx, my, mz) > 0.05;
    g.strokeStyle = '#f4f9ff'; g.lineCap = 'round';

    for (const L of LAYERS) {
      const seen = L.far ? roof.far : roof.near, box = 2 * L.half;
      const n = Math.round(L.most * amount);
      if (seen < 0.01) continue;
      const bx = fx * L.half * 0.8, by = fy * L.half * 0.8, bz = fz * L.half * 0.8;
      const wrap = (v) => v - Math.floor(v / box) * box - L.half;
      for (let i = 0; i < n; i++) {
        const f = L.f[i], a = f.at + t * f.turn;
        // From the middle of the box, then from the camera.
        const ox = wrap(f.x + drift.x * f.fall + Math.sin(a) * f.sway - cam.x - bx), x = ox + bx;
        const oy = wrap(f.y + drift.y * f.fall + Math.cos(a * 0.8) * f.sway - cam.y - by), y = oy + by;
        const oz = wrap(f.z + drift.z * f.fall - cam.z - bz), z = oz + bz;
        const deep = x * fx + y * fy + z * fz;
        if (deep < 0.35) continue;
        const k = zoom / deep, sx = W / 2 + (x * ch + y * sh) * k, sy = H / 2 - (x * ux + y * uy + z * uz) * k;
        const r = clamp(f.s * k, 0.7, 26);
        if (sx < -40 || sy < -40 || sx > W + 40 || sy > H + 40) continue;
        // Thin near the lens and at the edge of the box, where they come and go.
        const out = Math.max(Math.abs(ox), Math.abs(oy), Math.abs(oz)) / L.half;
        const alpha = clamp((deep - 0.35) / 0.8, 0, 1) * clamp((1 - out) * 5, 0, 1) * light * seen * (r > 12 ? 0.55 : 0.9);
        if (alpha < 0.02) continue;
        g.globalAlpha = alpha;
        if (streak) {
          const px = x - mx, py = y - my, pz = z - mz, pd = px * fx + py * fy + pz * fz;
          if (pd > 0.35) {
            const q = zoom / pd, ex = W / 2 + (px * ch + py * sh) * q, ey = H / 2 - (px * ux + py * uy + pz * uz) * q;
            const len = Math.hypot(ex - sx, ey - sy);
            if (len > r * 1.2) {
              g.globalAlpha = alpha * clamp(r * 3 / len, 0.25, 0.8);
              g.lineWidth = Math.min(r * 1.1, 7); g.beginPath(); g.moveTo(sx, sy); g.lineTo(ex, ey); g.stroke();
              continue;
            }
          }
        }
        if (f.k && r > 5) {
          g.save(); g.translate(sx, sy); g.rotate(a); g.drawImage(sprites[1], -r * 1.5, -r * 1.5, r * 3, r * 3); g.restore();
        } else g.drawImage(sprites[0], sx - r * 1.5, sy - r * 1.5, r * 3, r * 3);
      }
    }
    g.globalAlpha = 1;
  }

  /* Ice that grows in from the edges. Drawn once a size, then only faded. */
  let iced = '';
  function frost() {
    const key = innerWidth + 'x' + innerHeight;
    if (iced === key) return;
    iced = key;
    const c = $('#ice'), w = c.width = 1280, h = c.height = Math.round(1280 * innerHeight / innerWidth), s = c.getContext('2d');
    let seed = 7;
    const R = () => (seed = (seed * 16807) % 2147483647) / 2147483647;
    s.lineCap = 'round';
    // A cold breath under the crystals.
    for (let i = 0; i < 320; i++) {
      const [x, y] = edge(R, w, h), r = 30 + R() * 90 * (corner(x, y, w, h) * 1.3 + 0.5);
      const b = s.createRadialGradient(x, y, 0, x, y, r);
      b.addColorStop(0, 'rgba(232,243,252,.1)'); b.addColorStop(1, 'rgba(232,243,252,0)');
      s.fillStyle = b; s.fillRect(x - r, y - r, 2 * r, 2 * r);
    }
    const fern = (x, y, a, len, wide, deep) => {
      const steps = 6 + Math.floor(R() * 4);
      for (let i = 0; i < steps && len > 2; i++) {
        const nx = x + Math.cos(a) * len / steps, ny = y + Math.sin(a) * len / steps;
        s.strokeStyle = `rgba(240,248,255,${0.5 * (1 - i / steps) + 0.08})`; s.lineWidth = wide * (1 - i / steps * 0.7);
        s.beginPath(); s.moveTo(x, y); s.lineTo(nx, ny); s.stroke();
        x = nx; y = ny; a += (R() - 0.5) * 0.3;
        if (deep) for (const side of [-1, 1]) if (R() > 0.2) fern(x, y, a + side * (0.8 + R() * 0.4), len * (0.15 + R() * 0.35) * (1 - i / steps), wide * 0.6, deep - 1);
      }
    };
    for (let i = 0; i < 330; i++) {
      const [x, y] = edge(R, w, h), c2 = corner(x, y, w, h);
      fern(x, y, Math.atan2(h / 2 - y, w / 2 - x) + (R() - 0.5) * 2.6, (12 + R() * R() * 95) * (0.45 + c2 * 1.6), 1.3, 2);
    }
  }
  function edge(R, w, h) {
    const q = R() * 2 * (w + h);
    return q < w ? [q, 0] : q < 2 * w ? [q - w, h] : q < 2 * w + h ? [0, q - 2 * w] : [w, q - 2 * w - h];
  }
  // 0 in the middle of a side, 1 in a corner.
  const corner = (x, y, w, h) => (Math.abs(x / w - 0.5) * 2) ** 3 * (Math.abs(y / h - 0.5) * 2) ** 3;

  /* The wind: noise through a filter that opens as it blows. */
  const Wind = {
    set(v) {
      try {
        if (!this.gain) {
          if (v < 0.01) return;
          const c = this.ctx = new (window.AudioContext || window.webkitAudioContext)();
          const b = c.createBuffer(1, c.sampleRate * 4, c.sampleRate), d = b.getChannelData(0);
          let low = 0;
          for (let i = 0; i < d.length; i++) { low = low * 0.97 + (Math.random() * 2 - 1) * 0.03; d[i] = low * 6 * Math.min(1, i / 4000, (d.length - i) / 4000); }
          const s = c.createBufferSource(); s.buffer = b; s.loop = true;
          this.pass = c.createBiquadFilter(); this.pass.type = 'bandpass'; this.pass.Q.value = 1.4;
          this.gain = c.createGain(); this.gain.gain.value = 0;
          s.connect(this.pass).connect(this.gain).connect(c.destination); s.start();
        }
        const t = this.ctx.currentTime;
        this.gain.gain.setTargetAtTime(v * 0.22, t, 0.4);
        this.pass.frequency.setTargetAtTime(240 + v * 420, t, 0.5);
      } catch (e) { /* no sound, no problem */ }
    },
  };

  let running = false, then = 0, slow = 0, heard = 0;
  function frame(now) {
    const dt = clamp((now - then) / 1000, 0, 0.1), t = now / 1000;
    then = now;
    const k = takes ? clamp((now - began) / takes, 0, 1) : 1;
    for (const q of KEYS) level[q] = from[q] + (to[q] - from[q]) * k;
    const ease = 1 - Math.exp(-dt * 3);
    roof.near += ((shelter === 'out' ? 1 : 0) - roof.near) * ease;
    roof.far += ((shelter === 'out' ? 1 : shelter === 'under' ? 0.5 : 0) - roof.far) * ease;
    roof.air += ((shelter === 'in' ? 0.15 : 1) - roof.air) * ease;
    // Dark from 21 to 5, with an hour or two of dusk and dawn.
    day = clamp(Math.min((hour - 5) / 2, (21 - hour) / 2), 0, 1);

    // Someone whose PC drops under 40 pictures a second gets fewer flakes.
    slow += ((dt > 0.025 ? 1 : 0) - slow) * 0.02;
    if (!DEMO && slow > 0.6 && easy > 0.35) { easy *= 0.8; slow = 0.3; }

    const on = mine.quality !== 'off';
    g.clearRect(0, 0, W, H);
    follow(now, dt);
    if (on && !cover && level.flakes > 0) fall(t, dt);
    const night = 1 - day;
    $('#haze').style.opacity = on ? (level.haze * roof.air * (0.42 - 0.27 * night)).toFixed(3) : 0;
    if (level.frost > 0 && on && mine.frost) frost();
    $('#ice').style.opacity = on && mine.frost ? (level.frost * (0.25 + 0.75 * roof.air) * (1 - 0.35 * night)).toFixed(3) : 0;
    if (now - heard > 200) {
      heard = now;
      Wind.set(on && mine.sound && !cover ? level.wind * Math.min(1, level.flakes * 2) * (0.25 + 0.75 * roof.near) * (0.8 + 0.2 * Math.sin(t * 0.9)) : 0);
    }
    // Nothing left to draw: stop until the weather changes.
    if (k === 1 && !level.flakes && !level.haze && !level.frost) { running = false; g.clearRect(0, 0, W, H); Wind.set(0); return; }
    requestAnimationFrame(frame);
  }
  function run() {
    if (running) return;
    running = true; then = performance.now();
    requestAnimationFrame(frame);
  }

  function weather(m) {
    from = { ...level };
    for (const k of KEYS) to[k] = clamp(Number(m.levels && m.levels[k]) || 0, 0, 1);
    began = performance.now(); takes = Math.max(0, Number(m.ms) || 0);
    run();
  }

  /* ================================================================
   * The window
   * ============================================================== */
  let open = false, staff = false, page = 'weather', instant = false;
  let list = [], state = { name: 'clear', mode: 'server', levels: {} }, info = {};
  let held = -1e9;                                  // a slider was just moved: don't pull it back

  const el = (tag, cls, inner) => { const e = document.createElement(tag); if (cls) e.className = cls; if (inner != null) e.textContent = inner; return e; };
  function icon(name) {
    const s = document.createElementNS('http://www.w3.org/2000/svg', 'svg'), u = document.createElementNS('http://www.w3.org/2000/svg', 'use');
    s.setAttribute('viewBox', '0 0 24 24'); u.setAttribute('href', '#w-' + (document.getElementById('w-' + name) ? name : 'snow')); s.append(u);
    return s;
  }
  const act = (action, a, b) => post('act', { action, a, b });
  const pages = () => (staff ? ['weather', 'time', 'view'] : ['view']);

  function section(title, cls) { const s = el('section', 'sec ' + (cls || '')); s.append(el('small', '', '// ' + title)); $('#body').append(s); return s; }
  function row(into, n) { const r = el('div', 'row'); r.style.gridTemplateColumns = `repeat(${n}, minmax(0, 1fr))`; into.append(r); return r; }
  function tile(into, name, label, cls, note) {
    const b = el('button', 'w ' + (cls || '')), s = el('span', '', label);
    b.type = 'button'; b.dataset.w = name; b.title = label;
    if (note) s.append(el('em', '', note));
    b.append(icon(name), s);
    b.onclick = () => act('set', name, instant);
    into.append(b);
  }
  function slider(into, id, label, max, show, moved) {
    const d = el('label', 'sl'), b = el('b', '', label), v = el('i'), i = el('input');
    i.type = 'range'; i.min = 0; i.max = max; i.id = id; b.append(v); d.append(b, i); into.append(d);
    i.show = (n) => { i.value = n; i.style.setProperty('--p', n / max * 100 + '%'); v.textContent = show(Number(n)); };
    let wait = 0;
    i.oninput = () => {
      held = performance.now(); i.show(i.value);
      clearTimeout(wait); wait = setTimeout(() => moved(Number(i.value)), 140);
    };
    return i;
  }
  function toggle(into, id, label, flip) {
    const b = el('button', 'sw', label); b.type = 'button'; b.id = id; b.setAttribute('role', 'switch'); b.append(el('i'));
    b.onclick = () => { const v = b.getAttribute('aria-checked') !== 'true'; b.setAttribute('aria-checked', v); flip(v); };
    into.append(b);
  }
  function button(into, key, label, run) { const b = el('button', 'btn', label); b.type = 'button'; b.dataset.b = key; b.onclick = run; into.append(b); }
  const hhmm = (n) => String(Math.floor(n / 60)).padStart(2, '0') + ':' + String(Math.floor(n % 60)).padStart(2, '0');

  // The parts of a page, made when it is opened. fill() puts the numbers in.
  function build() {
    const nav = $('#nav'); nav.replaceChildren();
    for (const p of pages()) {
      const b = el('button', p === page ? 'on' : '', say(p)); b.type = 'button';
      b.onclick = () => { page = p; build(); };
      nav.append(b);
    }
    $('#nowtag').textContent = '// ' + say('now'); $('#clocktag').textContent = say('clock');
    $('#fpage').textContent = say('page'); $('#fclose').textContent = say('close');
    const body = $('#body'); body.replaceChildren();
    if (page === 'weather') {
      const winter = list.filter((w) => w.winter), game = list.filter((w) => !w.winter);
      const a = row(section(say('winter')), clamp(winter.length, 1, 6));
      for (const w of winter) tile(a, w.name, w.label);
      const b = row(section(say('game')), 9);
      for (const w of game) tile(b, w.name, w.label, 'small');
      const c = row(section(say('itself'), 'amber'), 2);
      tile(c, 'christmas', say('christmas'), 'wide', say('christmas_info'));
      tile(c, 'cycle', say('cycle'), 'wide', say('cycle_info'));
      const d = el('div', 'tune'); section(say('tune')).append(d);
      for (const k of KEYS) slider(d, 's-' + k, say(k), 100, (n) => n + '%', (n) => act('tune', k, n / 100));
      const e = el('div', 'sws'); body.append(e);
      toggle(e, 't-instant', say('instant'), (v) => { instant = v; });
      toggle(e, 't-auto', say('auto'), (v) => act('auto', v));
    } else if (page === 'time') {
      const a = section(say('clock')), d = el('div', 'day');
      d.innerHTML = '<svg viewBox="0 0 674 150" preserveAspectRatio="none"><path d="M0 105H674" stroke="rgba(155,251,234,.3)" stroke-dasharray="4 6"/><path d="M0 135C112 135 168 105 168 105S250 20 337 20S506 105 506 105S562 135 674 135" fill="none" stroke="var(--teal)" stroke-width="2" opacity=".55"/><circle id="sun" r="9"/></svg>';
      a.append(d);
      slider(a, 's-time', say('time'), 1439, hhmm, (n) => act('time', n));
      const b = el('div', 'btns'); body.append(b);
      for (const [k, n] of [['dawn', 390], ['noon', 720], ['dusk', 1170], ['night', 0]]) button(b, k, say(k), () => act('time', n));
      const c = section(say('speed')), e = el('div', 'btns'); c.append(e);
      button(e, 'stop', say('stop'), () => act('stop', !(info.minute_ms === 0)));
      for (const s of [1, 2, 4, 10, 60]) button(e, 'v' + s * 1000, s + ' s', () => act('speed', s * 1000));
      const p = el('p', 'hint'); p.id = 'pace'; p.style.marginTop = '10px'; c.append(p);
    } else {
      const b = el('div', 'btns'); section(say('quality')).append(b);
      for (const q of ['off', 'low', 'normal', 'high']) button(b, 'q' + q, say(q), () => post('mine', { key: 'quality', value: q }));
      const e = el('div', 'sws'); body.append(e);
      toggle(e, 't-sound', say('sound'), (v) => post('mine', { key: 'sound', value: v }));
      toggle(e, 't-frost', say('edges'), (v) => post('mine', { key: 'frost', value: v }));
      body.append(el('p', 'hint', say('view_info')));
    }
    fill();
  }

  function fill() {
    if (!open) return;
    const here = list.find((w) => w.name === state.name), xmas = state.mode === 'christmas';
    $('#now').classList.toggle('xmas', xmas);
    $('#nowname').textContent = (here && here.label) || state.label || state.name;
    $('#nowicon').setAttribute('href', '#w-' + (document.getElementById('w-' + state.name) ? state.name : 'snow'));
    $('#nowhow').textContent = xmas ? say('christmas') + (info.left != null ? ' · ' + say('next', info.left) : '') : state.mode === 'cycle' ? say('cycle_info') : state.mode === 'hold' ? say('held') : say('server');
    const at = staff && info.hour != null ? info.hour * 60 + (info.minute || 0) : hour * 60;
    $('#nowclock').textContent = hhmm(at);
    const mark = (id, v) => { const b = document.getElementById(id); if (b) b.setAttribute('aria-checked', !!v); };
    for (const b of document.querySelectorAll('.w')) b.classList.toggle('on', b.dataset.w === state.name || (xmas && b.dataset.w === 'christmas') || (state.mode === 'cycle' && b.dataset.w === 'cycle'));
    const free = performance.now() - held > 900;
    for (const k of KEYS) { const i = document.getElementById('s-' + k); if (i && free) i.show(Math.round((state.levels[k] || 0) * 100)); }
    mark('t-instant', instant); mark('t-auto', info.auto); mark('t-sound', mine.sound); mark('t-frost', mine.frost);
    const time = document.getElementById('s-time');
    if (time) {
      if (free) time.show(at);
      const n = Number(time.value) / 1440, up = Math.sin((n - 0.25) * Math.PI * 2), sun = $('#sun');
      sun.setAttribute('cx', n * 674); sun.setAttribute('cy', up > 0 ? 105 - up * 85 : 105 - up * 30);
      sun.setAttribute('fill', up > 0 ? 'var(--amber)' : '#dfeaf6');
      $('#pace').textContent = info.minute_ms === 0 ? say('stop') : say('a_minute', (info.minute_ms || 0) / 1000);
    }
    for (const b of document.querySelectorAll('.btn')) {
      const k = b.dataset.b;
      b.classList.toggle('on', k === 'q' + mine.quality || (k === 'stop' && info.minute_ms === 0) || k === 'v' + info.minute_ms);
      if (k === 'stop') b.textContent = say(info.minute_ms === 0 ? 'run' : 'stop');
    }
  }

  function show(on) {
    open = on;
    document.body.classList.toggle('open', on);
    $('#stage').hidden = !on;
    if (on) { if (!pages().includes(page)) page = pages()[0]; build(); }
  }
  function close() { show(false); post('close'); }

  addEventListener('keydown', (e) => {
    if (!open) return;
    const step = { q: -1, e: 1 }[e.key.toLowerCase()];
    if (e.key === 'Escape') close();
    else if (step) { const p = pages(); page = p[(p.indexOf(page) + step + p.length) % p.length]; build(); }
  });

  /* ------------------------------------------------- from the game */
  const take = {
    config(m) {
      list = arr(m.list); text = m.text || {};
      for (const k of ['teal', 'amber']) if (m.colours && m.colours[k]) document.documentElement.style.setProperty('--' + k, m.colours[k]);
      if (open) build();
    },
    state(m) { state = { ...m, levels: m.levels || {} }; weather(state); fill(); },
    panel(m) { info = m; if (m.state) state = { ...m.state, levels: m.state.levels || {} }; fill(); },
    mine(m) { mine = { ...mine, ...m.mine }; easy = 1; fill(); },
    cam(m) {
      const [x, y, z, h, p, f] = arr(m.c).map(Number);
      if (![x, y, z, h, p, f].every(Number.isFinite)) return;
      before = last; last = { x, y, z, h, p, f, t: performance.now() };
      if (before && last.t - before.t > 500) before = null;
      if (!before) Object.assign(cam, last);
    },
    hour(m) { hour = Number(m.hour) || 0; if (open && !staff) fill(); },
    shelter(m) { shelter = m.at; },
    cover(m) { cover = !!m.on; $('#sky').classList.toggle('cover', cover); },
    open(m) { staff = !!m.staff; show(true); },
    close() { show(false); },
  };
  addEventListener('message', (e) => { const m = e.data; if (m && Object.hasOwn(take, m.type)) take[m.type](m); });
  // A pad's buttons come as messages while the window is open.
  addEventListener('message', (e) => {
    if (!open || !e.data || e.data.type !== 'sixm-controller') return;
    const all = [...document.querySelectorAll('#stage button, #stage input')], at = all.indexOf(document.activeElement), a = e.data.action;
    if (a === 'back') close();
    else if (a === 'accept') document.activeElement.click();
    else if (document.activeElement.type === 'range' && (a === 'left' || a === 'right')) {
      const i = document.activeElement; i.value = Number(i.value) + (a === 'left' ? -1 : 1) * i.max / 20; i.dispatchEvent(new Event('input'));
    } else if (all.length) all[(at + (a === 'up' || a === 'left' ? -1 : 1) + all.length) % all.length].focus();
  });
  addEventListener('resize', size);
  size();
  if (DEMO) { const s = document.createElement('script'); s.src = '../../tests/demo.js'; document.body.append(s); }
})();

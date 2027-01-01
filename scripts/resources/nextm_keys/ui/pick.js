// The lock, felt out: the mouse turns the pick round, the left bow fills the nearer it is to where the lock gives, and
// once it does the right bow fills for as long as it is held there. {open, token, seconds, give, hold, feel, stop},
// {close}, {escape}. What came of it goes back once: "won", "lost" or "stopped".
'use strict';
(() => {
  const lock = document.getElementById('lock');
  const give = lock.querySelector('.give'), hold = lock.querySelector('.hold'), core = lock.querySelector('.core');
  const time = lock.querySelector('.time i');
  const num = (v, other) => (typeof v === 'number' && Number.isFinite(v) && v > 0 ? v : other);
  const NEAR = 75; // degrees from the spot at which it begins to be felt

  let on = null; // the one that is open
  let angle = 0; // where the pick points, clockwise from the top
  let escaped = -1000;

  const post = (name, body) => {
    if (typeof GetParentResourceName !== 'function') return;
    fetch(`https://${GetParentResourceName()}/${name}`, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) }).catch(() => {});
  };
  const fill = (el, part) => { el.style.strokeDashoffset = String(1 - part); el.toggleAttribute('data-none', part <= 0.004); };

  function end(how) {
    if (!on || on.over) return;
    on.over = true;
    lock.toggleAttribute('data-won', how === 'won');
    lock.toggleAttribute('data-lost', how !== 'won');
    const { token } = on;
    // Long enough to be seen. Stopped goes at once.
    setTimeout(() => post('felt', { token, how }), how === 'stopped' ? 0 : 320);
  }

  function frame(t) {
    if (!on) return;
    requestAnimationFrame(frame);
    if (on.over) return;
    const by = Math.min(0.1, (t - on.last) / 1000);
    on.last = t;
    on.left -= by;
    const off = Math.abs(((angle - on.spot + 540) % 360) - 180);
    const inside = off <= on.give;
    const near = inside ? 1 : Math.max(0, 1 - (off - on.give) / NEAR) * 0.82;
    on.held = Math.max(0, Math.min(on.hold, on.held + (inside ? by : -by * 1.6)));
    lock.toggleAttribute('data-in', inside);
    lock.toggleAttribute('data-late', on.left < on.seconds * 0.25);
    fill(give, near);
    fill(hold, on.held / on.hold);
    // It trembles in the hand where it is about to give.
    const shake = inside ? Math.sin(t / 22) * 1.6 : 0;
    core.setAttribute('transform', `translate(${shake.toFixed(2)} 0) rotate(${angle.toFixed(1)})`);
    time.style.transform = `scaleX(${Math.max(0, on.left / on.seconds)})`;
    if (on.held >= on.hold) end('won'); else if (on.left <= 0) end('lost');
  }

  addEventListener('mousemove', (e) => {
    if (!on || on.over) return;
    const box = lock.querySelector('svg').getBoundingClientRect();
    const x = e.clientX - (box.left + box.width / 2), y = e.clientY - (box.top + box.height / 2);
    if (Math.hypot(x, y) > 6) angle = (Math.atan2(x, -y) * 180 / Math.PI + 360) % 360;
  });

  const stop = () => {
    if (performance.now() - escaped < 300) return; // the same press, heard twice
    escaped = performance.now();
    end('stopped');
  };
  addEventListener('keydown', (e) => { if (on && (e.key === 'Escape' || e.key === 'x' || e.key === 'X')) { e.preventDefault(); stop(); } });

  addEventListener('message', ({ data }) => {
    if (!data || typeof data !== 'object') return;
    if (data.close) { on = null; lock.hidden = true; return; }
    if (data.escape) { stop(); return; }
    if (!data.open) return;
    angle = 0;
    const seconds = num(data.seconds, 20);
    // Never where the pick already points.
    on = { token: data.token, seconds, left: seconds, give: num(data.give, 11), hold: num(data.hold, 1.4), held: 0, spot: 60 + Math.random() * 240, last: performance.now(), over: false };
    escaped = -1000;
    for (const name of ['data-won', 'data-lost', 'data-in', 'data-late']) lock.removeAttribute(name);
    document.getElementById('feel').textContent = String(data.feel ?? 'Feel');
    document.getElementById('stop').textContent = String(data.stop ?? 'Stop');
    lock.hidden = false;
    requestAnimationFrame(frame);
  });
})();

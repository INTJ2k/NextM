'use strict';
// The menus and dialogs page. The game (client.luau) sends the view to draw;
// this page answers what the player did (`/answer`). The logic part has no
// DOM and is tested on its own (tests/page.test.cjs).
//
// Views: `context` (rows to click, sub-menus, back), `menu` (rows the game's
// keys move through: drawn only), `input` (a form) and `alert` (a confirm box).
(function () {
  // An empty Lua table arrives as {}: every list from the game goes through this.
  const list = (v) => (Array.isArray(v) ? v : []);
  const str = (v) => (typeof v === 'string' ? v : v == null ? '' : String(v));
  const num = (v) => (typeof v === 'number' && Number.isFinite(v) ? v : null);
  const INPUTS = ['input', 'number', 'checkbox', 'select', 'multi-select', 'textarea', 'slider', 'color'];

  function state() {
    return { open: false, id: null, view: null, text: {} };
  }

  function words(s, key, fallback, vars) {
    const w = s.text && typeof s.text[key] === 'string' ? s.text[key] : fallback;
    return w.replace(/\{(\w+)\}/g, (all, name) => (vars && vars[name] != null ? String(vars[name]) : all));
  }

  // The view as this page draws it: lists made lists, kinds checked.
  function normal(v) {
    const kind = v.kind;
    if (kind === 'context') {
      return {
        kind, title: str(v.title), back: v.back === true, close: v.close !== false,
        options: list(v.options).filter((o) => o && typeof o === 'object').map((o) => ({
          title: str(o.title), description: str(o.description), disabled: o.disabled === true, readOnly: o.readOnly === true,
          arrow: o.arrow === true, stay: o.stay === true, progress: num(o.progress),
          metadata: list(o.metadata).filter((m) => m && typeof m === 'object').map((m) => ({ label: str(m.label), value: m.value == null ? null : str(m.value) })),
        })),
      };
    }
    if (kind === 'menu') {
      const options = list(v.options).filter((o) => o && typeof o === 'object').map((o) => ({
        label: str(o.label), description: str(o.description), checked: typeof o.checked === 'boolean' ? o.checked : null,
        values: list(o.values).filter((x) => x && typeof x === 'object').map((x) => ({ label: str(x.label), description: str(x.description) })),
        scroll: Number.isInteger(o.scroll) ? o.scroll : 1, progress: num(o.progress),
      }));
      const index = Number.isInteger(v.index) ? Math.min(Math.max(v.index, 1), Math.max(options.length, 1)) : 1;
      const position = ['top-left', 'top-right', 'bottom-left', 'bottom-right'].includes(v.position) ? v.position : 'top-left';
      return { kind, title: str(v.title), position, index, options };
    }
    if (kind === 'input') {
      return {
        kind, heading: str(v.heading), cancel: v.cancel !== false,
        rows: list(v.rows).filter((r) => r && typeof r === 'object').map((r) => ({
          type: INPUTS.includes(r.type) ? r.type : 'input', label: str(r.label), description: str(r.description),
          placeholder: str(r.placeholder), required: r.required === true, disabled: r.disabled === true, password: r.password === true,
          checked: r.checked === true, min: num(r.min), max: num(r.max), step: num(r.step), default: r.default,
          options: list(r.options).filter((o) => o && typeof o === 'object').map((o) => ({ value: str(o.value), label: str(o.label || o.value) })),
        })),
      };
    }
    if (kind === 'alert') {
      const labels = v.labels && typeof v.labels === 'object' ? v.labels : {};
      return {
        kind, header: str(v.header), content: str(v.content), cancel: v.cancel === true, centered: v.centered === true,
        labels: { confirm: labels.confirm == null ? null : str(labels.confirm), cancel: labels.cancel == null ? null : str(labels.cancel) },
      };
    }
    return null;
  }

  function receive(s, data) {
    if (!data || typeof data !== 'object') return s;
    if (data.action === 'open' && Number.isInteger(data.id) && data.view && typeof data.view === 'object') {
      const view = normal(data.view);
      if (!view) return s;
      s.open = true;
      s.id = data.id;
      s.view = view;
      s.text = data.text && typeof data.text === 'object' && !Array.isArray(data.text) ? data.text : {};
    } else if (data.action === 'close') {
      s.open = false;
      s.id = null;
      s.view = null;
    }
    return s;
  }

  const kindIs = (s, kind) => s.open && s.view && s.view.kind === kind;

  // A context menu's row picked (from 1): the answer, or null for a row
  // that can't be picked.
  function pick(s, index) {
    if (!kindIs(s, 'context')) return null;
    const o = s.view.options[index - 1];
    if (!o || o.disabled || o.readOnly) return null;
    return { id: s.id, kind: 'pick', index };
  }
  function back(s) {
    return kindIs(s, 'context') && s.view.back ? { id: s.id, kind: 'back' } : null;
  }
  // Escape: a context menu closes, a form or a confirm box cancels, where
  // the view allows it.
  function escape(s) {
    if (kindIs(s, 'context')) return s.view.close ? { id: s.id, kind: 'close' } : null;
    if (kindIs(s, 'input')) return s.view.cancel ? { id: s.id, kind: 'cancel' } : null;
    if (kindIs(s, 'alert')) return s.view.cancel ? { id: s.id, kind: 'cancel' } : null;
    return null;
  }
  function confirm(s) {
    return kindIs(s, 'alert') ? { id: s.id, kind: 'confirm' } : null;
  }

  // A form row's first value, as its field holds it.
  function initial(row) {
    const d = row.default;
    if (row.type === 'checkbox') return row.checked || d === true;
    if (row.type === 'multi-select') return list(d).map(str).filter((x) => row.options.some((o) => o.value === x));
    if (row.type === 'slider') return String(num(d) != null ? d : row.min != null ? row.min : 0);
    if (row.type === 'color') return typeof d === 'string' && /^#[0-9a-fA-F]{6}$/.test(d) ? d : '#000000';
    if (row.type === 'select') return typeof d === 'string' && row.options.some((o) => o.value === d) ? d : '';
    return d == null || typeof d === 'object' ? '' : String(d);
  }

  // The form sent: `raw` holds each row's field as read (words, true/false,
  // a list for a multi-select). The answer, or the rows' errors.
  function submit(s, raw) {
    if (!kindIs(s, 'input')) return { errors: [] };
    const values = [], errors = [];
    const fail = (i, message) => errors.push({ row: i + 1, message });
    s.view.rows.forEach((row, i) => {
      const v = raw[i];
      if (row.type === 'checkbox') return values.push([i + 1, v === true]);
      if (row.type === 'multi-select') {
        const chosen = list(v).map(str).filter((x) => row.options.some((o) => o.value === x));
        if (!chosen.length) return row.required && !row.disabled ? fail(i, words(s, 'required', 'Required')) : undefined;
        return values.push([i + 1, chosen]);
      }
      const text = str(v);
      if (text === '') return row.required && !row.disabled ? fail(i, words(s, 'required', 'Required')) : undefined;
      if (row.type === 'number' || row.type === 'slider') {
        const n = Number(text.trim().replace(',', '.'));
        if (!Number.isFinite(n) || text.trim() === '') return fail(i, words(s, 'not_number', 'A number'));
        if ((row.min != null && n < row.min) || (row.max != null && n > row.max)) {
          if (row.min != null && row.max != null) return fail(i, words(s, 'between', 'Between {min} and {max}', row));
          return fail(i, row.min != null ? words(s, 'at_least', 'At least {min}', row) : words(s, 'at_most', 'At most {max}', row));
        }
        return values.push([i + 1, n]);
      }
      if (row.type === 'select' && !row.options.some((o) => o.value === text)) return fail(i, words(s, 'required', 'Required'));
      values.push([i + 1, text]);
    });
    return errors.length ? { errors } : { answer: { id: s.id, kind: 'submit', values } };
  }

  // A list menu's row as drawn: its value now (`‹ Blue ›`) and the words
  // under the menu (the value's own, else the row's).
  function menuRow(o) {
    const value = o.values.length ? o.values[Math.min(Math.max(o.scroll, 1), o.values.length) - 1] : null;
    return { label: o.label, value: value ? value.label : null, checked: o.checked, about: (value && value.description) || o.description };
  }

  const api = { state, receive, pick, back, escape, confirm, initial, submit, menuRow, words };
  if (typeof module !== 'undefined' && module.exports) module.exports = api;
  if (typeof document === 'undefined') return;

  // ---- The page ----
  const $ = (id) => document.getElementById(id);
  const s = state();
  const make = (tag, cls, text) => {
    const el = document.createElement(tag);
    if (cls) el.className = cls;
    if (text != null) el.textContent = text;
    return el;
  };

  async function post(answer) {
    if (!answer) return;
    try {
      await fetch('/answer', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(answer) });
    } catch (_) { /* the game is gone: nothing to tell */ }
  }

  function header(title, withBack, withClose) {
    const h = make('header');
    if (withBack) {
      const b = make('button', 'icon', '‹');
      b.type = 'button';
      b.title = b.ariaLabel = words(s, 'back', 'Back');
      b.addEventListener('click', () => post(back(s)));
      h.append(b);
    }
    h.append(make('h1', null, title));
    if (withClose) {
      const c = make('button', 'icon', '×');
      c.type = 'button';
      c.title = c.ariaLabel = words(s, 'close', 'Close');
      c.addEventListener('click', () => post(escape(s)));
      h.append(c);
    }
    return h;
  }

  function bar(progress) {
    const b = make('span', 'bar');
    const fill = make('span');
    fill.style.width = Math.min(Math.max(progress, 0), 100) + '%';
    b.append(fill);
    return b;
  }

  function drawContext(v) {
    const panel = make('section', 'panel context');
    panel.append(header(v.title, v.back, v.close));
    const rows = make('div', 'rows');
    v.options.forEach((o, i) => {
      const b = make('button', 'option');
      b.type = 'button';
      b.disabled = o.disabled;
      if (o.readOnly) b.classList.add('read-only');
      const top = make('span', 'line');
      top.append(make('span', 'title', o.title));
      if (o.arrow) top.append(make('span', 'arrow', '›'));
      b.append(top);
      if (o.description) b.append(make('span', 'about', o.description));
      if (o.progress != null) b.append(bar(o.progress));
      for (const m of o.metadata) b.append(make('span', 'meta', m.value != null ? m.label + ': ' + m.value : m.label));
      b.addEventListener('click', () => post(pick(s, i + 1)));
      rows.append(b);
    });
    panel.append(rows);
    return panel;
  }

  function drawMenu(v) {
    const panel = make('section', 'panel menu ' + v.position);
    panel.append(header(v.title, false, false));
    const rows = make('div', 'rows');
    let about = '';
    v.options.forEach((o, i) => {
      const r = menuRow(o);
      const row = make('div', 'row');
      if (i + 1 === v.index) { row.classList.add('on'); about = r.about; }
      row.append(make('span', 'title', r.label));
      if (r.value != null) row.append(make('span', 'value', '‹ ' + r.value + ' ›'));
      if (r.checked != null) row.append(make('span', 'check' + (r.checked ? ' yes' : ''), r.checked ? '✓' : ''));
      if (o.progress != null) row.append(bar(o.progress));
      rows.append(row);
    });
    panel.append(rows);
    const foot = make('footer');
    foot.append(make('span', 'about', about), make('span', 'count', v.index + '/' + v.options.length));
    panel.append(foot);
    return { panel, on: rows.querySelector('.on') };
  }

  function field(row, i) {
    const id = 'f' + i;
    const wrap = make('div', 'field' + (row.type === 'checkbox' ? ' tick' : ''));
    const label = make('label', null, row.label + (row.required ? ' *' : ''));
    label.htmlFor = id;
    let el;
    if (row.type === 'textarea') {
      el = make('textarea');
      el.rows = 3;
    } else if (row.type === 'select' || row.type === 'multi-select') {
      el = make('select');
      if (row.type === 'multi-select') el.multiple = true;
      else el.append(make('option', null, row.placeholder || words(s, 'choose', 'Choose…')));
      if (row.type === 'select') el.options[0].value = '';
      for (const o of row.options) {
        const opt = make('option', null, o.label);
        opt.value = o.value;
        el.append(opt);
      }
    } else {
      el = make('input');
      el.type = { number: 'number', checkbox: 'checkbox', slider: 'range', color: 'color' }[row.type] || (row.password ? 'password' : 'text');
      if (row.min != null) el.min = String(row.min);
      if (row.max != null) el.max = String(row.max);
      if (row.step != null) el.step = String(row.step);
    }
    el.id = id;
    el.disabled = row.disabled;
    if (row.placeholder && el.tagName !== 'SELECT') el.placeholder = row.placeholder;
    const first = initial(row);
    if (row.type === 'checkbox') el.checked = first;
    else if (row.type === 'multi-select') for (const o of el.options) o.selected = first.includes(o.value);
    else el.value = first;
    if (row.type === 'checkbox') wrap.append(el, label); else wrap.append(label, el);
    if (row.description) wrap.append(make('small', null, row.description));
    wrap.append(make('small', 'error'));
    return wrap;
  }

  function read(form, v) {
    return v.rows.map((row, i) => {
      const el = form.querySelector('#f' + i);
      if (row.type === 'checkbox') return el.checked;
      if (row.type === 'multi-select') return Array.from(el.selectedOptions).map((o) => o.value);
      return el.value;
    });
  }

  function drawInput(v) {
    const form = make('form', 'panel dialog');
    form.noValidate = true;
    form.append(header(v.heading, false, v.cancel));
    v.rows.forEach((row, i) => form.append(field(row, i)));
    const foot = make('footer');
    if (v.cancel) {
      const c = make('button', 'quiet', words(s, 'cancel', 'Cancel'));
      c.type = 'button';
      c.addEventListener('click', () => post(escape(s)));
      foot.append(c);
    }
    const ok = make('button', 'main', words(s, 'confirm', 'Confirm'));
    ok.type = 'submit';
    foot.append(ok);
    form.append(foot);
    form.addEventListener('submit', (ev) => {
      ev.preventDefault();
      const r = submit(s, read(form, v));
      for (const e of form.querySelectorAll('.error')) e.textContent = '';
      if (r.errors && r.errors.length) {
        for (const e of r.errors) form.querySelectorAll('.field')[e.row - 1].querySelector('.error').textContent = e.message;
        return;
      }
      post(r.answer);
    });
    return form;
  }

  function drawAlert(v) {
    const box = make('section', 'panel dialog' + (v.centered ? ' centered' : ''));
    box.setAttribute('role', 'alertdialog');
    box.append(header(v.header, false, false));
    if (v.content) box.append(make('p', 'content', v.content));
    const foot = make('footer');
    if (v.cancel) {
      const c = make('button', 'quiet', v.labels.cancel || words(s, 'cancel', 'Cancel'));
      c.type = 'button';
      c.addEventListener('click', () => post(escape(s)));
      foot.append(c);
    }
    const ok = make('button', 'main', v.labels.confirm || words(s, 'confirm', 'Confirm'));
    ok.type = 'button';
    ok.addEventListener('click', () => post(confirm(s)));
    foot.append(ok);
    box.append(foot);
    return box;
  }

  function render() {
    const root = $('root');
    root.className = s.open && s.view ? s.view.kind : '';
    if (!s.open || !s.view) return root.replaceChildren();
    const v = s.view;
    if (v.kind === 'menu') {
      const { panel, on } = drawMenu(v);
      root.replaceChildren(panel);
      if (on) on.scrollIntoView({ block: 'nearest' });
      return;
    }
    const drawn = v.kind === 'context' ? drawContext(v) : v.kind === 'input' ? drawInput(v) : drawAlert(v);
    root.replaceChildren(drawn);
    const first = drawn.querySelector('input:not([disabled]), textarea:not([disabled]), select:not([disabled]), .option:not([disabled]), button.main');
    if (first) setTimeout(() => first.focus(), 0);
  }

  window.addEventListener('message', ({ data }) => {
    try {
      const was = s.id, view = s.view;
      receive(s, data);
      // Not all that comes here is a view: a controller's presses are
      // messages too, and change nothing drawn.
      if (s.view === view) return;
      // A form sent again (the player chose another language) is left as
      // it is: drawing it again would lose what they typed.
      if (s.open && s.view && s.view.kind === 'input' && was === s.id && data && data.action === 'open') return;
      render();
    } catch (e) {
      $('root').textContent = 'The page could not read the game: ' + e.message;
    }
  });

  document.addEventListener('keydown', (ev) => {
    if (!s.open || !s.view) return;
    const el = document.activeElement;
    if (ev.key === 'Escape') { ev.preventDefault(); post(escape(s)); return; }
    if (s.view.kind === 'context') {
      if (ev.key === 'Backspace') { ev.preventDefault(); post(back(s)); return; }
      if (ev.key === 'ArrowDown' || ev.key === 'ArrowUp') {
        ev.preventDefault();
        const all = Array.from(document.querySelectorAll('.option:not([disabled])'));
        if (!all.length) return;
        const at = all.indexOf(el);
        const next = ev.key === 'ArrowDown' ? (at + 1) % all.length : (at - 1 + all.length) % all.length;
        all[at < 0 ? 0 : next].focus();
      }
    } else if (s.view.kind === 'alert' && ev.key === 'Enter' && (!el || el.tagName !== 'BUTTON')) {
      ev.preventDefault();
      post(confirm(s));
    }
  });
})();

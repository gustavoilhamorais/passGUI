// features · the other toys: login codes, the clipboard that forgets, search, instant start, the tray,
// entry types, light/dark and the live "0 requests to other sites" counter.
// Every text built here comes from t() and is re-rendered on langchange (S.onLang).
import { randInt } from './gen.js';

/** Deterministic PRNG for the demo login code (not a secret: the same code for everyone in a window). */
function mulberry32(a) {
  return function () {
    a |= 0; a = (a + 0x6d2b79f5) | 0;
    let x = Math.imul(a ^ (a >>> 15), 1 | a);
    x = (x + Math.imul(x ^ (x >>> 7), 61 | x)) ^ x;
    return ((x ^ (x >>> 14)) >>> 0) / 4294967296;
  };
}
const demoCode = (w) => String(Math.floor(mulberry32(w ^ 0x9e3779b9)() * 1e6)).padStart(6, '0');
const spaced = (c) => `${c.slice(0, 3)} ${c.slice(3)}`;
let tt = (k) => k;
/** features.js hands over ctx.t once, before any toy starts. */
export function useT(fn) { tt = fn; }
/** Points a node at another key (so i18n.apply keeps it right on langchange) and renders it now. */
function setKey(el, key, vars) {
  if (!el) return;
  el.setAttribute('data-i18n', key);
  if (vars) el.setAttribute('data-i18n-vars', JSON.stringify(vars)); else el.removeAttribute('data-i18n-vars');
  el.textContent = tt(key, vars);
}

// ---- 1 · login codes ------------------------------------------------------------------------------
export function initTotp(S) {
  const { q, t, motion, ui, chars } = S;
  const cell = q('.fx-totp');
  const digits = q('[data-totp-digits]');
  const sr = q('[data-totp-sr]');
  const left = q('[data-totp-left]');
  const copy = q('[data-totp-copy]');
  const copyLabel = q('[data-copy-label]');
  const lockCode = q('[data-lock-code]');
  const meta = q('.fx-totp__meta');
  const lockCell = q('.fx-lock');
  const tico = chars.tico;
  let win = -1, lastS = -1, lastTick = -1, hurry = false, raf = 0, iv = 0, wt = 0, revert = 0;
  let visible = false, near = false, lockNear = false;

  // The bezel around Tico: 30 ticks, one per second of the window, going out clockwise from the top.
  const tickSvg = q('[data-totp-ticks]');
  const ticks = [];
  if (tickSvg) {
    const NS = 'http://www.w3.org/2000/svg';
    for (let i = 0; i < 30; i++) {
      const a = (i / 30) * Math.PI * 2 - Math.PI / 2, major = i % 5 === 0;
      const r0 = major ? 82 : 86, r1 = 95;
      const l = document.createElementNS(NS, 'line');
      l.setAttribute('x1', (Math.cos(a) * r0).toFixed(2)); l.setAttribute('y1', (Math.sin(a) * r0).toFixed(2));
      l.setAttribute('x2', (Math.cos(a) * r1).toFixed(2)); l.setAttribute('y2', (Math.sin(a) * r1).toFixed(2));
      if (major) l.setAttribute('class', 'is-major');
      tickSvg.append(l);
      ticks.push(l);
    }
  }
  const paintTicks = (s) => ticks.forEach((l, i) => {
    l.classList.toggle('is-past', i < s);
    l.classList.toggle('is-now', i === s);
  });

  digits.textContent = '';
  const spans = [];
  for (let i = 0; i < 6; i++) {
    if (i === 3) { const g = document.createElement('span'); g.className = 'gap'; digits.append(g); }
    const s = document.createElement('span');
    s.className = 'd';
    digits.append(s);
    spans.push(s);
  }

  const setCode = (c, animate) => {
    spans.forEach((s, i) => {
      if (s.textContent === c[i]) return;
      s.textContent = c[i];
      if (!animate) return;
      s.classList.remove('is-flip');
      void s.offsetWidth;
      s.style.animationDelay = `${i * 40}ms`;
      s.classList.add('is-flip');
    });
    setKey(sr, 'features.totp.code_label', { code: spaced(c) });
    if (lockCode) lockCode.textContent = spaced(c);
    S.code = c;
  };

  // The code of the current 30 s window, everywhere it shows (digits, screen-reader label, lock mock).
  // Derived from Date.now(), so it is right whenever it is computed, however long the timers slept.
  const syncCode = () => {
    const w = Math.floor(Date.now() / 30000);
    if (w === win) return;
    const first = win < 0;
    win = w;
    const c = demoCode(w);
    setCode(c, !first && !motion.still && visible);
    tico.setDigits(c);
    if (!first && !motion.paused) {
      tico.play('hop');
      if (visible) S.say('tico', 'bubble.features.tico_new', 1800);
    }
  };
  const tick = () => {
    syncCode();
    const sec = (Date.now() / 1000) % 30;
    tico.setProgress(sec / 30);
    const s = Math.max(1, Math.ceil(30 - sec));
    const h = s <= 5;
    if (h !== hurry) {
      hurry = h;
      tico.hurry(h);
      cell.classList.toggle('is-hurry', h);
      if (h && visible) S.say('tico', 'bubble.features.tico_hurry', 1700);
    }
    if (s !== lastS) { lastS = s; left.textContent = t('features.totp.left', { s }); }
    const e = Math.min(29, Math.floor(sec));
    if (e !== lastTick) { lastTick = e; paintTicks(e); }
  };
  const loop = () => { tick(); raf = requestAnimationFrame(loop); };
  // Nothing runs while the cell is far away. Near the viewport: a 1 s tick, plus the ring per frame
  // while Tico is on screen (not under reduced motion). Pause freezes the ring and the seconds; only
  // the digits move on at each new 30 s window, so the code stays right (also for the lock mock,
  // which gets the same window timer while it is near).
  const schedule = () => {
    cancelAnimationFrame(raf); raf = 0;
    clearInterval(iv); iv = 0;
    clearTimeout(wt); wt = 0;
    if (near && !motion.paused) {
      tick();
      iv = setInterval(tick, 1000);
      if (visible && !motion.still) raf = requestAnimationFrame(loop);
    } else if (near || lockNear) {
      if (lastS < 0) tick(); else syncCode();   // paint once (paused at load), then digits only
      wt = setTimeout(schedule, 30000 - (Date.now() % 30000) + 40);
    }
  };
  ui.onVisible(cell, (v) => { visible = v; schedule(); });
  ui.onVisible(cell, (v) => { near = v; schedule(); }, { rootMargin: '50% 0px' });
  if (lockCell) ui.onVisible(lockCell, (v) => { lockNear = v; schedule(); }, { rootMargin: '50% 0px' });
  motion.on('change', schedule);
  tick();

  // Hide the "·" before the countdown when it wraps onto its own line (narrow cells, longer PT text).
  const leftText = left?.previousElementSibling;
  const fitMeta = () => {
    if (!meta || !left || !leftText || !left.offsetParent) return;
    meta.classList.toggle('is-wrap', left.offsetTop - leftText.offsetTop > 8);
  };
  if (meta && 'ResizeObserver' in window) new ResizeObserver(fitMeta).observe(meta);

  copy?.addEventListener('click', () => {
    syncCode();
    S.emit('copy', { code: S.code });
    copy.classList.add('is-sent');
    setKey(copyLabel, 'features.totp.copied');
    clearTimeout(revert);
    revert = setTimeout(() => { copy.classList.remove('is-sent'); setKey(copyLabel, 'features.totp.copy'); }, 1500);
  });
  tico.el?.addEventListener('click', () => tico.play('hop'));
  // Re-render the countdown in the new language with the value it shows now (frozen under Pause).
  S.onLang(() => { if (lastS > 0) left.textContent = t('features.totp.left', { s: lastS }); fitMeta(); });
}

// ---- 3 · the clipboard that forgets -------------------------------------------------------------------
export function initClip(S) {
  const { q, t, chars } = S;
  const btn = q('[data-clip-copy]');
  const counter = q('[data-clip-counter]');
  const fish = chars.bubbles;
  const SECONDS = 45;
  let token = 0, endAt = 0, iv = 0;

  const secondsLeft = () => Math.max(0, Math.ceil((endAt - Date.now()) / 1000));
  const render = () => {
    const s = secondsLeft();
    counter.textContent = s > 0 ? t('features.clip.counter', { s }) : '';
    return s;
  };
  const cleared = (my) => {
    if (my !== token) return;
    clearInterval(iv);
    endAt = 0;
    fish.pop();
    render();
    S.say('bubbles', 'features.clip.after', 2600);
    S.announce(t('features.clip.live_cleared'));
  };
  const hold = (text, liveKey) => {
    const my = ++token;
    endAt = Date.now() + SECONDS * 1000;
    fish.hold(text, SECONDS);
    S.say('bubbles', 'bubble.features.bubbles_hold', 2200);
    S.announce(t(liveKey));
    clearInterval(iv);
    render();
    iv = setInterval(() => { if (render() <= 0) cleared(my); }, 250);
  };
  btn?.addEventListener('click', () => hold('••••••', 'features.clip.live_copied'));
  S.on('copy', ({ code }) => hold(code || '••••••', 'features.clip.live_code'));
  fish.el?.addEventListener('click', () => fish.play('squash'));
  S.onLang(render);
}

// ---- 4 · search as you type ------------------------------------------------------------------------
export function initSearch(S) {
  const { q, t, i18n } = S;
  const cell = q('.fx-search');
  const input = q('#features-search-q');
  const list = q('[data-search-results]');
  const meta = q('[data-search-meta]');
  const kbd = q('[data-search-kbd]');
  if (!input || !list) return;
  const TOTAL = 5000;
  const norm1 = (ch) => { const n = ch.normalize('NFD').replace(/[̀-ͯ]/g, '').toLowerCase(); return n.length === 1 ? n : ch.toLowerCase(); };
  let data = [];
  let annT = 0;

  if (S.isMac) setKey(kbd, 'features.search.kbd_mac');
  input.setAttribute('aria-keyshortcuts', S.isMac ? 'Meta+K' : 'Control+K');

  // 5,000 entries from the localized lists: every folder × name, then "-2", "-3"… suffixes.
  const build = () => {
    const folders = t('features.search.folders').split(',').map((s) => s.trim()).filter(Boolean);
    const names = t('features.search.names').split(',').map((s) => s.trim()).filter(Boolean);
    data = [];
    for (let k = 1; data.length < TOTAL; k++) {
      for (let fi = 0; fi < folders.length && data.length < TOTAL; fi++) {
        for (const n of names) {
          if (data.length >= TOTAL) break;
          const name = k === 1 ? n : `${n}-${k}`;
          const disp = `${folders[fi]} / ${name}`;
          data.push({ disp, cut: folders[fi].length, norm: [...disp].map(norm1).join(''), init: n[0] });
        }
      }
    }
  };

  const filter = (qn) => {
    if (!qn) return data;
    const out = [];
    for (const e of data) if (e.norm.includes(qn)) out.push(e);
    return out;
  };

  const row = (e, qn) => {
    const li = document.createElement('li');
    const av = document.createElement('span');
    av.className = 'av';
    av.setAttribute('aria-hidden', 'true');
    av.textContent = e.init;
    const tx = document.createElement('span');
    tx.className = 'tx';
    const at = qn ? e.norm.indexOf(qn) : -1;
    const parts = at < 0 ? [[e.disp, false]] : [[e.disp.slice(0, at), false], [e.disp.slice(at, at + qn.length), true], [e.disp.slice(at + qn.length), false]];
    for (const [txt, hit] of parts) {
      if (!txt) continue;
      const node = document.createElement(hit ? 'mark' : 'span');
      node.textContent = txt;
      tx.append(node);
    }
    li.append(av, tx);
    return li;
  };

  // The meta line: only the entry count until something is searched, then the last measured time.
  let lastMs = -1;
  const renderMeta = () => {
    const tag = document.createElement('span');
    tag.className = 'demo-tag';
    tag.setAttribute('data-i18n', 'features.demo');
    tag.textContent = t('features.demo');
    const txt = document.createElement('span');
    const count = i18n.fmtNumber(data.length);
    if (lastMs < 0) txt.textContent = t('features.search.meta_idle', { count });
    else {
      const two = { minimumFractionDigits: 2, maximumFractionDigits: 2 };
      const ms = lastMs < 0.01 ? `< ${i18n.fmtNumber(0.01, two)}` : i18n.fmtNumber(lastMs, two);
      txt.textContent = t('features.search.meta', { count, ms });
    }
    meta.replaceChildren(tag, txt);
  };

  // retime=false (language switch): rebuild the list in the new language, keep the measured time.
  const run = (announce, retime = true) => {
    const raw = input.value.trim();
    const qn = [...raw].map(norm1).join('');
    let hits = data;
    if (!qn) { hits = data; lastMs = -1; }
    else if (!retime) hits = filter(qn);
    else {
      // Timed in your browser: the same filter is repeated until 1 ms has passed (max 50 runs) and
      // averaged, because some browsers round performance.now() to 0.1 ms or coarser.
      let runs = 0;
      const t0 = performance.now();
      let t1 = t0;
      do { hits = filter(qn); runs++; t1 = performance.now(); } while (t1 - t0 < 1 && runs < 50);
      lastMs = (t1 - t0) / runs;
    }
    const frag = document.createDocumentFragment();
    if (!hits.length) {
      const li = document.createElement('li');
      li.className = 'empty';
      li.textContent = t('features.search.empty');
      frag.append(li);
    } else hits.slice(0, 5).forEach((e) => frag.append(row(e, qn)));
    list.replaceChildren(frag);
    renderMeta();
    if (announce) {
      clearTimeout(annT);
      annT = setTimeout(() => {
        const n = hits.length;
        S.announce(!n ? t('features.search.empty') : n === 1 ? t('features.search.results_one') : t('features.search.results_other', { n: i18n.fmtNumber(n) }));
      }, 450);
    }
  };

  input.addEventListener('input', () => run(true));
  input.addEventListener('keydown', (e) => { if (e.key === 'Escape' && input.value) { input.value = ''; run(true); e.stopPropagation(); } });

  // Ctrl/⌘ K focuses the search only while this cell is at least half on screen and no other field has focus.
  let half = false;
  if ('IntersectionObserver' in window) {
    new IntersectionObserver((es) => { for (const en of es) half = en.intersectionRatio >= 0.5; }, { threshold: [0, 0.5, 1] }).observe(cell);
  }
  document.addEventListener('keydown', (e) => {
    if (!(e.ctrlKey || e.metaKey) || e.altKey || e.shiftKey || (e.key || '').toLowerCase() !== 'k' || !half) return;
    const a = document.activeElement;
    if (a && a !== input && (a.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(a.tagName))) return;
    e.preventDefault();
    input.focus();
    input.select();
  });

  // One throwaway pass after each build, so the first timed search doesn't measure a cold filter.
  const warm = () => { filter('a'); filter('zz'); };
  build();
  warm();
  run(false);
  S.onLang(() => { build(); warm(); run(false, false); });
}

// ---- 6 · instant start --------------------------------------------------------------------------------
export function initSpeed(S) {
  const { q, t, ui, motion } = S;
  const cell = q('.fx-speed');
  const grid = q('[data-speed-grid]');
  const status = q('[data-speed-status]');
  const one = q('[data-speed-one]');
  if (!grid) return;
  // 8 rows of as many columns (6–12) as fit at a 25px pitch, so every file is a ≥24px target.
  const ROWS = 8, PITCH = 25, GAP = 1;
  let COLS = 0, N = 0;
  let btns = [];
  let open = -1, rove = 0;

  const label = (i) => btns[i].setAttribute('aria-label', t(i === open ? 'features.speed.item_open' : 'features.speed.item_locked', { i: i + 1 }));
  const build = () => {
    const avail = grid.parentElement.clientWidth;
    const cols = Math.max(6, Math.min(12, Math.floor((avail + GAP) / PITCH)));
    if (!avail || cols === COLS) return;
    const hadFocus = grid.contains(document.activeElement);
    COLS = cols; N = COLS * ROWS;
    grid.style.setProperty('--cols', String(COLS));
    if (open >= N) open = -1;
    if (rove >= N) rove = 0;
    btns = [];
    const frag = document.createDocumentFragment();
    for (let i = 0; i < N; i++) {
      const b = document.createElement('button');
      b.type = 'button';
      b.className = 'fx-file' + (i === open ? ' is-open' : '');
      b.tabIndex = i === rove ? 0 : -1;
      b.innerHTML = `<svg viewBox="0 0 16 16" aria-hidden="true" focusable="false"><use href="${i === open ? '#features-file-open' : '#features-file'}"/></svg>`;
      b.style.setProperty('--sw', String(Math.round(((Math.floor(i / COLS) + (i % COLS)) / (COLS + ROWS - 2)) * 60)));
      btns.push(b);
      frag.append(b);
    }
    grid.replaceChildren(frag);
    btns.forEach((_, i) => label(i));
    if (open < 0) { cell.classList.remove('has-open'); setKey(status, 'features.speed.hint'); }
    if (hadFocus) btns[rove].focus({ preventScroll: true });
  };
  build();
  if ('ResizeObserver' in window) new ResizeObserver(build).observe(grid.parentElement);

  const setOpen = (i) => {
    if (i === open) return;
    const prev = open;
    open = i;
    if (prev >= 0) { btns[prev].classList.remove('is-open'); btns[prev].querySelector('use').setAttribute('href', '#features-file'); label(prev); }
    if (i >= 0) { btns[i].classList.add('is-open'); btns[i].querySelector('use').setAttribute('href', '#features-file-open'); label(i); }
    cell.classList.toggle('has-open', i >= 0);
    setKey(status, i >= 0 ? 'features.speed.result' : 'features.speed.hint');
  };
  const setRove = (i) => { btns[rove].tabIndex = -1; rove = i; btns[i].tabIndex = 0; };
  const idx = (e) => { const b = e.target.closest && e.target.closest('.fx-file'); return b ? btns.indexOf(b) : -1; };

  grid.addEventListener('click', (e) => { const i = idx(e); if (i >= 0) { setRove(i); setOpen(i); } });
  grid.addEventListener('pointerover', (e) => { if (e.pointerType !== 'mouse') return; const i = idx(e); if (i >= 0) setOpen(i); });
  grid.addEventListener('focusin', (e) => { const i = idx(e); if (i >= 0) { setRove(i); setOpen(i); } });
  grid.addEventListener('keydown', (e) => {
    const i = idx(e);
    if (i < 0) return;
    const r = Math.floor(i / COLS), c = i % COLS;
    let n = -1;
    switch (e.key) {
      case 'ArrowRight': n = i + 1 < N ? i + 1 : i; break;
      case 'ArrowLeft': n = i - 1 >= 0 ? i - 1 : i; break;
      case 'ArrowDown': n = r + 1 < ROWS ? i + COLS : i; break;
      case 'ArrowUp': n = r - 1 >= 0 ? i - COLS : i; break;
      case 'Home': n = e.ctrlKey ? 0 : r * COLS; break;
      case 'End': n = e.ctrlKey ? N - 1 : r * COLS + COLS - 1; break;
      default: return;
    }
    e.preventDefault();
    void c;
    setRove(n);
    setOpen(n);
    btns[n].focus();
  });
  one?.addEventListener('click', () => {
    if (N < 2) return;
    let i;
    do { i = randInt(N); } while (i === open);
    setRove(i);
    setOpen(i);
  });

  if (!motion.reduced) {
    grid.classList.add('is-armed');
    ui.onVisible(grid, () => { grid.classList.add('is-in'); }, { once: true, threshold: 0.35 });
    grid.addEventListener('focusin', () => grid.classList.add('is-shown'), { once: true });
  }
  S.on('lock', ({ locked }) => { if (locked) setOpen(-1); });
  S.onLang(() => btns.forEach((_, i) => label(i)));
}

// ---- 7 · the tray --------------------------------------------------------------------------------------
export function initTray(S) {
  const { q, chars } = S;
  const cell = q('.fx-tray');
  const btn = q('[data-tray-peek]');
  const body = q('[data-tray-body]');
  const pidge = chars.pidge;
  if (S.isMac) setKey(body, 'features.tray.body_mac');
  if (!btn) return;
  let open = false, nap = 0;
  const set = (o) => {
    if (o === open) return;
    open = o;
    clearTimeout(nap);
    btn.setAttribute('aria-expanded', String(o));
    cell.classList.toggle('is-open', o);
    if (o) { pidge.wake(); S.say('pidge', 'bubble.features.pidge_wake', 2200); }
    else { S.hush('pidge'); pidge.sleep(true); }
  };
  btn.addEventListener('click', () => set(!open));
  cell.addEventListener('keydown', (e) => { if (e.key === 'Escape' && open) { set(false); btn.focus(); } });
  document.addEventListener('pointerdown', (e) => { if (open && !cell.contains(e.target)) set(false); });
  pidge.el?.addEventListener('click', () => {
    if (open) { pidge.play('hop'); return; }
    pidge.wake();
    S.say('pidge', 'bubble.features.pidge_wake', 2000);
    clearTimeout(nap);
    nap = setTimeout(() => { if (!open) pidge.sleep(true); }, 2600);
  });
}

// ---- 8 · entry types ------------------------------------------------------------------------------------
export function initTypes(S) {
  const { q, qa, t } = S;
  const chips = qa('[data-types-chips] .chip');
  const card = q('[data-types-card]');
  const kind = q('[data-types-kind]');
  if (!card || !chips.length) return;
  let cur = 'login';
  const render = (animate) => {
    setKey(kind, `features.types.c_${cur}`);
    const body = document.createElement('div');
    body.className = 'fx-entry__body';
    const text = t(`features.types.ex_${cur}`);
    if (cur === 'raw') {
      const pre = document.createElement('pre');
      pre.className = 'fx-entry__raw secret';
      pre.textContent = text;
      body.append(pre);
    } else {
      const dl = document.createElement('dl');
      dl.className = 'fx-entry__rows';
      for (const part of text.split(' · ')) {
        const at = part.indexOf(': ');
        const wrap = document.createElement('div');
        const dt = document.createElement('dt');
        const dd = document.createElement('dd');
        dt.textContent = at > 0 ? part.slice(0, at) : '';
        dd.textContent = at > 0 ? part.slice(at + 2) : part;
        dd.className = 'secret';
        if (dd.textContent.length > 34) wrap.className = 'wide';
        wrap.append(dt, dd);
        dl.append(wrap);
      }
      body.append(dl);
    }
    const old = card.querySelector('.fx-entry__body, [data-types-rows]');
    if (old) old.replaceWith(body); else card.append(body);
    if (animate) { card.classList.remove('is-swap'); void card.offsetWidth; card.classList.add('is-swap'); }
  };
  for (const c of chips) {
    c.addEventListener('click', () => {
      cur = c.dataset.type;
      chips.forEach((x) => x.setAttribute('aria-pressed', String(x === c)));
      render(true);
    });
  }
  render(false);
  S.onLang(() => render(false));
}

// ---- 9 · light or dark ------------------------------------------------------------------------------------
export function initTheme(S) {
  const { q } = S;
  const cell = q('.fx-theme');
  const sw = q('[data-theme-switch]');
  const frame = q('[data-theme-frame]');
  const knob = q('[data-theme-knob]');
  const dark = q('.fx-shot__img--dark');
  const light = q('.fx-shot__img--light');
  if (!sw || !frame) return;
  let on = false;
  // The other theme grows from the switch knob as a circle (clip-path), over 600 ms.
  const geom = () => {
    // the circle is in the (zoomed, offset) image's own box; its radius covers the visible frame
    const fr = frame.getBoundingClientRect(), kr = knob.getBoundingClientRect(), dr = dark.getBoundingClientRect();
    const kx = kr.left + kr.width / 2, ky = kr.top + kr.height / 2;
    frame.style.setProperty('--cx', `${(kx - dr.left).toFixed(1)}px`);
    frame.style.setProperty('--cy', `${(ky - dr.top).toFixed(1)}px`);
    return Math.hypot(Math.max(kx - fr.left, fr.right - kx), Math.max(ky - fr.top, fr.bottom - ky)) + 2;
  };
  const set = (o, instant) => {
    on = o;
    const R = geom();
    if (instant) { dark.style.transition = 'none'; }
    frame.style.setProperty('--r', o ? `${R.toFixed(1)}px` : '0px');
    if (instant) { void dark.offsetWidth; dark.style.transition = ''; }
    sw.setAttribute('aria-checked', String(o));
    cell.classList.toggle('is-dark', o);
    dark.setAttribute('aria-hidden', String(!o));
    light.setAttribute('aria-hidden', String(o));
  };
  sw.addEventListener('click', () => set(!on, false));
  addEventListener('resize', () => { if (on) frame.style.setProperty('--r', `${geom().toFixed(1)}px`); }, { passive: true });
  // It follows your desktop to start with, like the app.
  if (matchMedia('(prefers-color-scheme: dark)').matches) set(true, true);
}

// ---- 10 · the page proves it --------------------------------------------------------------------------
export function initZero(S) {
  const { q, t, ui, i18n } = S;
  const cell = q('.fx-zero');
  const num = q('[data-zero-num]');
  const unit = q('[data-zero-unit]');
  const body = q('[data-zero-body]');
  const oops = q('[data-zero-oops]');
  if (!cell || !num) return;
  const seen = new Set();
  // A request to another site: an http(s)/ws(s) URL whose origin is not this page's origin.
  // (data: and blob: URLs are not requests to anyone.)
  const external = (name) => {
    try { const u = new URL(name, location.href); return /^(https?|wss?):$/.test(u.protocol) && u.origin !== location.origin; } catch { return false; }
  };
  const scan = (entries) => { for (const e of entries) if (external(e.name)) seen.add(e.name); };
  let lastN = -1, lastC = -1;
  const render = (force) => {
    scan(performance.getEntriesByType('resource'));
    const n = seen.size;
    const c = document.cookie ? document.cookie.split(';').filter((s) => s.trim()).length : 0;
    if (n !== lastN || force) {
      const changed = lastN >= 0 && n !== lastN;
      lastN = n;
      num.textContent = i18n.fmtNumber(n);
      if (changed) { num.classList.remove('is-bump'); void num.offsetWidth; num.classList.add('is-bump'); }
      setKey(unit, n === 1 ? 'features.zero.unit_one' : 'features.zero.unit_other');
      cell.classList.toggle('is-nonzero', n > 0);
      if (oops) oops.hidden = n === 0;
    }
    if (c !== lastC || force) {
      lastC = c;
      if (!c) setKey(body, 'features.zero.body');
      else {
        // "Counted live, right now, on this page." + the real cookie count instead of "No cookies either."
        body.removeAttribute('data-i18n');
        body.textContent = `${t('features.zero.body').split(/(?<=\.)\s+/)[0]} ${t('features.zero.cookies', { n: i18n.fmtNumber(c) })}`;
      }
    }
  };
  try {
    new PerformanceObserver((l) => { scan(l.getEntries()); render(); }).observe({ type: 'resource', buffered: true });
  } catch { /* no PerformanceObserver: the 5 s re-check still runs */ }
  let iv = 0;
  ui.onVisible(cell, (v) => { clearInterval(iv); if (v) { render(); iv = setInterval(render, 5000); } });
  render(true);
  S.onLang(() => render(true));
}

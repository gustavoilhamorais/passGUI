// features: "The Reading Room", a bento of working toys (spec §7.4). Owner: features.
// This module wires the shared bits (characters, speech bubbles, the polite live region, a tiny
// event bus on the <section>: features:copy, features:lock), the cell entry, the lock toy and the
// exit shutter. The toys live in ./features/*.js. Nothing here talks to the network.
import { initGen } from './features/gen.js';
import { useT, initTotp, initClip, initSearch, initSpeed, initTray, initTypes, initTheme, initZero } from './features/toys.js';

const smMQ = matchMedia('(max-width: 767.98px)');
const clamp01 = (v) => (v < 0 ? 0 : v > 1 ? 1 : v);
const inOut = (x) => (x < 0.5 ? 4 * x * x * x : 1 - Math.pow(-2 * x + 2, 3) / 2);
const seg = (v, a, b) => clamp01((v - a) / (b - a));

// A controller that does nothing, for when characters.js is a stub or a mount fails.
const self = function () { return this; };
const done = () => Promise.resolve();
const stubChar = () => ({
  el: null, stub: true, pose: self, expression: self, prop: self, play: done, lookAt: self, track: self, label: self,
  setProgress: self, setDigits: self, hurry: self, roll: done, excellent: self, hold: done, pop: done, sip: done, sleep: self, wake: done,
});

export async function init(section, ctx) {
  const { t, motion, scenes, os } = ctx;
  const q = (sel, root = section) => root.querySelector(sel);
  const qa = (sel, root = section) => [...root.querySelectorAll(sel)];
  const live = q('[data-fx-live]');
  const langFns = new Set();
  const sayTimers = new Map();
  let liveTimer = 0;

  // Keeps a speech bubble inside its cell (narrow cells, longer PT lines): first it wraps toward its
  // character (max-width), then, if it still crosses an edge, it slides back in (the `translate`
  // property, which leaves the show/hide `transform` alone). offsetLeft ignores both, so we measure
  // the untransformed box.
  const fitSay = (el) => {
    el.style.maxWidth = '';
    el.style.translate = '';
    const cellEl = el.closest('.cell');
    const host = el.offsetParent;
    if (!cellEl || !host) return;
    const c = cellEl.getBoundingClientRect(), h = host.getBoundingClientRect();
    const lo = c.left + 10, hi = c.right - 10;
    const box = () => { const l = h.left + el.offsetLeft; return [l, l + el.offsetWidth]; };
    let [left, right] = box();
    if (left < lo) el.style.maxWidth = `${Math.max(96, Math.floor(right - lo))}px`;
    else if (right > hi) el.style.maxWidth = `${Math.max(96, Math.floor(hi - left))}px`;
    else return;
    [left, right] = box();
    if (left < lo) el.style.translate = `${Math.ceil(lo - left)}px 0`;
    else if (right > hi) el.style.translate = `${Math.floor(hi - right)}px 0`;
  };

  const S = {
    section, ctx, t, motion, ui: ctx.ui, i18n: ctx.i18n, q, qa,
    isMac: os?.current === 'mac' || !!os?.isMac,
    chars: {},
    code: '312091',
    onLang(fn) { langFns.add(fn); },
    emit(type, detail) { section.dispatchEvent(new CustomEvent('features:' + type, { detail })); },
    on(type, fn) { section.addEventListener('features:' + type, (e) => fn(e.detail || {})); },
    /** Polite announcement of a user-triggered result. */
    announce(msg) {
      if (!live) return;
      clearTimeout(liveTimer);
      live.textContent = '';
      liveTimer = setTimeout(() => { live.textContent = msg; }, 60);
    },
    /** A decorative speech bubble next to a character (aria-hidden; it repeats what the page says). */
    say(name, key, ms = 2200) {
      const el = q(`[data-char="${name}"] .fx-say`);
      if (!el) return;
      clearTimeout(sayTimers.get(name));
      el.dataset.key = key;
      el.textContent = t(key);
      fitSay(el);
      void el.offsetWidth;
      el.classList.add('is-on');
      sayTimers.set(name, setTimeout(() => S.hush(name), ms));
    },
    hush(name) {
      const el = q(`[data-char="${name}"] .fx-say`);
      if (!el) return;
      clearTimeout(sayTimers.get(name));
      el.classList.remove('is-on');
      sayTimers.set(name, setTimeout(() => { if (!el.classList.contains('is-on')) { el.textContent = ''; delete el.dataset.key; } }, 320));
    },
  };

  // ---- characters (sizes are refined by CSS per breakpoint) --------------------------------------
  const sm = smMQ.matches;
  const mount = async (name, opts) => {
    const host = q(`[data-char="${name}"]`);
    let c = null;
    if (host && ctx.chars && typeof ctx.chars.mount === 'function') {
      try { c = await ctx.chars.mount(host, name, opts); } catch (e) { console.info('[passgui] features: could not mount', name, e && e.message); }
    }
    if (!c || !c.el) c = stubChar();
    else host.dataset.poke = '';
    S.chars[name] = c;
    return c;
  };
  await Promise.all([
    mount('tico', { size: sm ? 128 : 168 }),
    mount('dado', { size: sm ? 88 : 104 }),
    mount('bubbles', { size: sm ? 120 : 140 }),
    mount('pip', { size: sm ? 56 : 64, pose: 'sit' }),
    mount('pidge', { size: sm ? 48 : 56, pose: 'sleep' }),
  ]);

  // ---- toys ------------------------------------------------------------------------------------------
  useT(t);
  const toys = [initTotp, initClip, initSearch, initGen, initSpeed, initTray, initTypes, initTheme, initZero];
  for (const fn of toys) {
    try { fn(S); } catch (e) { console.info('[passgui] features: a toy failed to start', fn.name, e); }
  }
  initLock(S);

  document.addEventListener('langchange', () => {
    // An old announcement would linger in the previous language: clear it, don't re-announce.
    clearTimeout(liveTimer);
    if (live) live.textContent = '';
    for (const fn of langFns) { try { fn(); } catch (e) { console.info('[passgui] features: langchange', e); } }
    for (const el of qa('.fx-say.is-on')) if (el.dataset.key) { el.textContent = t(el.dataset.key); fitSay(el); }
  });

  armEntry(S);
  initShutter(section, scenes, motion);
}

// ---- lock: blurs every .secret, closes the mini shutter, Pip shuts his eyes ---------------------------
function initLock(S) {
  const { q, t, section, chars } = S;
  const btn = q('[data-lock-btn]');
  const label = q('[data-lock-label]');
  const ico = q('[data-lock-ico]');
  const hint = q('[data-lock-hint]');
  if (S.isMac && hint) { hint.setAttribute('data-i18n-html', 'features.lock.hint_mac_html'); S.i18n.apply(hint); }
  if (!btn) return;
  let locked = false;
  const set = (on) => {
    locked = on;
    section.classList.toggle('is-locked', on);
    btn.classList.toggle('is-on', on);
    const key = on ? 'features.lock.btn_unlock' : 'features.lock.btn_lock';
    label.setAttribute('data-i18n', key);
    label.textContent = t(key);
    ico?.setAttribute('href', on ? '#i-lock-open' : '#i-lock');
    chars.pip.expression(on ? 'closed' : 'happy');
    if (!on) chars.pip.play('hop');
    S.emit('lock', { locked: on });
    S.announce(t(on ? 'features.lock.live_locked' : 'features.lock.live_unlocked'));
  };
  btn.addEventListener('click', () => set(!locked));
  chars.pip.el?.addEventListener('click', () => chars.pip.play('squash'));
}

// ---- entry: cells rise 24px and fade in once, staggered row×80ms + col×40ms --------------------------
function armEntry(S) {
  const { section, q, qa, motion } = S;
  if (motion.reduced || !('IntersectionObserver' in window)) return;
  const grid = q('.fx-grid');
  const cells = qa('.cell');
  const V = innerHeight;
  const already = cells.filter((c) => c.getBoundingClientRect().top < V * 0.94);
  section.classList.add('fx-armed');
  already.forEach((c) => c.classList.add('is-in'));
  const io = new IntersectionObserver((entries) => {
    const hits = entries.filter((e) => e.isIntersecting).map((e) => e.target);
    if (!hits.length) return;
    const g = grid.getBoundingClientRect();
    const cols = Math.max(1, getComputedStyle(grid).gridTemplateColumns.split(' ').filter(Boolean).length);
    const colW = g.width / cols;
    const rects = hits.map((el) => ({ el, r: el.getBoundingClientRect() }));
    const tops = [...new Set(rects.map((x) => Math.round(x.r.top)))].sort((a, b) => a - b);
    for (const { el, r } of rects) {
      const col = Math.max(0, Math.round((r.left - g.left) / colW));
      const row = tops.indexOf(Math.round(r.top));
      el.style.setProperty('--fx-d', `${row * 80 + col * 40}ms`);
      el.classList.add('is-in');
      io.unobserve(el);
    }
  }, { threshold: 0.12, rootMargin: '0px 0px -4% 0px' });
  cells.filter((c) => !c.classList.contains('is-in')).forEach((c) => io.observe(c));
  // keyboard focus got there first: CSS shows the cell at once (:focus-within); keep it shown after blur
  section.addEventListener('focusin', (e) => {
    const c = e.target.closest?.('.cell');
    if (!c || c.classList.contains('is-in')) return;
    c.style.setProperty('--fx-d', '0ms');
    c.classList.add('is-in');
    io.unobserve(c);
  });
  motion.on('change', ({ reduced }) => { if (reduced) cells.forEach((c) => c.classList.add('is-in')); });
}

// ---- exit: the shutter ------------------------------------------------------------------------------
// .scene__cut is clipped to one rectangle per paper slat; each slat thins toward its top edge, the top
// ones first (a cascade of 32% of the runway), and the gallery shader shows through the gaps. The
// overlay in .scene__exit shades each slat as it tilts, draws a lip on its lower edge and the two
// ladder cords. Pure function of --exit: plays backwards and after a reload in the middle.
function initShutter(section, scenes, motion) {
  const cut = section.querySelector('.scene__cut');
  const louver = section.querySelector('[data-louver]');
  if (!cut || !louver) return;
  const cords = [...louver.querySelectorAll('.fx-cord')];
  const SPREAD = 0.32;
  let n = 0, slatPx = 0, builtV = 0, slats = [], applied = false, W = cut.clientWidth, lastCord = -1;

  if ('ResizeObserver' in window) new ResizeObserver(() => { W = cut.clientWidth; }).observe(cut);

  const build = (V) => {
    const want = smMQ.matches ? 20 : 14;           // 5svh / 7svh slats, a whole number per viewport
    if (want === n && V === builtV) return;
    n = want; builtV = V; slatPx = V / n;
    slats.forEach((s) => s.el.remove());
    slats = [];
    const frag = document.createDocumentFragment();
    for (let i = 0; i < n; i++) {
      const el = document.createElement('i');
      el.className = 'fx-slat';
      el.style.top = (i * slatPx).toFixed(2) + 'px';
      el.style.height = slatPx.toFixed(2) + 'px';
      const sh = document.createElement('b'); sh.className = 'fx-shade';
      const lip = document.createElement('b'); lip.className = 'fx-lip';
      el.append(sh, lip);
      frag.append(el);
      slats.push({ el, sh, lip, k: -1 });
    }
    louver.append(frag);
  };

  const clear = () => {
    if (!applied) return;
    applied = false;
    cut.style.clipPath = '';
    cut.style.removeProperty('-webkit-clip-path');
  };

  const f2 = (v) => Math.round(v * 100) / 100;
  scenes.observe(section, ({ exit, phase, V }) => {
    if (motion.reduced || exit <= 0 || phase === 'pre' || phase === 'hold') { clear(); return; }
    build(V);
    const st = scenes.state(section);
    const off = Math.max(0, (st && st.H ? st.H : cut.offsetHeight) - V);
    const w = W || cut.clientWidth;
    let d = '', runY = -1, runEnd = -1;
    for (let i = 0; i < n; i++) {
      const k = inOut(clamp01((exit - (SPREAD * i) / (n - 1)) / (1 - SPREAD)));
      const h = slatPx * (1 - k);
      const y = off + i * slatPx;
      if (h > 0.05) {
        if (runY >= 0 && Math.abs(y - runEnd) < 0.01) runEnd = y + h;
        else {
          if (runY >= 0) d += `M0 ${f2(runY)}h${f2(w)}v${f2(runEnd - runY)}h${-f2(w)}z`;
          runY = y; runEnd = y + h;
        }
      }
      const s = slats[i];
      const kk = Math.round(k * 1000) / 1000;
      if (kk !== s.k) {
        s.k = kk;
        s.sh.style.transform = `scaleY(${(1 - kk).toFixed(3)})`;
        s.sh.style.opacity = (Math.min(1, kk * 4) * (1 - seg(kk, 0.9, 1))).toFixed(3);
        s.lip.style.transform = `translateY(${(h).toFixed(2)}px)`;
        s.lip.style.opacity = kk > 0.001 ? (Math.min(1, kk * 6) * (1 - seg(kk, 0.82, 1))).toFixed(3) : '0';
      }
    }
    if (runY >= 0) d += `M0 ${f2(runY)}h${f2(w)}v${f2(runEnd - runY)}h${-f2(w)}z`;
    const cp = d ? `path('${d}')` : 'inset(50% 0 50% 0)';
    cut.style.clipPath = cp;
    applied = true;
    const co = Math.round(seg(exit, 0.04, 0.2) * (1 - seg(exit, 0.78, 0.98)) * 1000) / 1000;
    if (co !== lastCord) { lastCord = co; cords.forEach((c) => { c.style.opacity = String(co); }); }
  });
  smMQ.addEventListener?.('change', () => { builtV = 0; scenes.update?.(); });
}

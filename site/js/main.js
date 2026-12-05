// Module entry (spec §4.1). Boots core (links, strings, header, footer, scene engine), then after
// first paint loads shader.js and characters.js, and lazily imports each js/sections/<id>.js
// (with its js/strings/<id>.js) when the section comes within 150% of the viewport.
// Every lazy module is optional: a missing or broken one logs console.info and the page carries on.
import { CONFIG, applyLinks } from './config.js';
import { motion } from './motion.js';
import { i18n, t } from './i18n.js';
import { os } from './os.js';
import { ui } from './ui.js';
import { scenes } from './scenes.js';

const SECTIONS = ['hero', 'why', 'how', 'features', 'look', 'catch', 'yours', 'built-on', 'faq', 'support', 'download'];
const html = document.documentElement;
const info = (...a) => console.info('[passgui]', ...a);
const smMQ = matchMedia('(max-width: 767.98px)');

// ---- characters stub: used when characters.js is missing, so sections never crash ----------
const noop = () => {};
const done = () => Promise.resolve();
const stubController = () => ({
  el: null, stub: true, pose: noop, expression: noop, prop: noop, play: done, lookAt: noop, faceCenter: () => null,
  destroy: noop, setProgress: noop, setDigits: noop, hurry: noop, roll: done, excellent: noop, hold: done, pop: done,
  sip: done, sleep: noop, wake: noop,
});
const charsStub = Object.freeze({ stub: true, mount: async () => stubController() });

// ---- late-bound shader -------------------------------------------------------------------------
// Sections start without waiting for shader.js (spec §4.1: the shader "may be null"), so their exits are
// scripted from the first scroll. Until shader.js resolves, ctx.shader records setFocus/clearFocus calls
// (replayed in order once it is there) and ignores pulses; afterwards it forwards everything.
function lateShader() {
  let real = null, failed = false;
  const queued = [];
  const call = (name, args) => {
    if (real) return typeof real[name] === 'function' ? real[name](...args) : undefined;
    if (!failed && (name === 'setFocus' || name === 'clearFocus')) queued.push([name, args]);
    return undefined;
  };
  let resolveReady;
  const readyP = new Promise((r) => { resolveReady = r; });
  return {
    late: true,
    get mode() { return real ? real.mode : failed ? 'off' : 'pending'; },
    get ready() { return real && real.ready ? real.ready : readyP; },
    get real() { return real; },
    setFocus: (...a) => call('setFocus', a),
    clearFocus: (...a) => call('clearFocus', a),
    pulse: (...a) => call('pulse', a),
    stats: (...a) => call('stats', a) ?? null,
    debug: (...a) => call('debug', a),
    resolve(api) {
      real = api || null;
      failed = !real;
      if (real) for (const [name, args] of queued.splice(0)) { try { real[name]?.(...args); } catch (e) { info('shader replay failed:', e); } }
      queued.length = 0;
      Promise.resolve(real?.ready ?? (real ? real.mode : 'off')).then(resolveReady, () => resolveReady('off'));
    },
  };
}

/** Passed to every section's init(sectionEl, ctx). */
const shaderProxy = lateShader();
const ctx = { config: CONFIG, motion, i18n, t, scenes, chars: charsStub, shader: shaderProxy, ui, os };

// ---- boot ------------------------------------------------------------------------------------
i18n.configure(SECTIONS, (id) => import(`./strings/${id}.js`));
setSupportKind();
applyLinks(document);
ui.init();
initHeader();
initFooterLinks();
scenes.init();
restoreScroll();
// Portuguese: the first apply waits only for core + the sections on screen; the others translate as they load.
const stringsReady = i18n.boot(nearSections()).catch((e) => info('strings failed:', e));
const painted = afterPaint();
const charsReady = painted.then(loadChars);
const shaderReady = painted.then(loadShader);
// ...and the rest right after the first render, not when each section nears the viewport: until its strings
// are in, a section's text is hidden (also from screen readers and find-in-page).
Promise.all([stringsReady, painted]).then(() => { if (i18n.lang !== 'en') i18n.loadAll(); });
initSections();
Promise.all([shaderReady, charsReady]).then(() => { html.setAttribute('data-core-ready', ''); initFooterPip(); });
// QA / DevTools: ?dev=1 or ?qa=1 exposes the section context as window.passgui.
if (/[?&](dev|qa)=1\b/.test(location.search)) window.passgui = ctx;

// ---- scroll restoration (spec §12: reload mid-runway lands where you were) -----------------------
// boot.js sets history.scrollRestoration = 'manual': the browser would restore against a page whose
// runways (and how's journey hold) are not final yet, and scroll anchoring would then push it elsewhere.
// We save the position as (section, fraction of its height) and put it back once the engine has laid
// out, then keep it there while late layout changes the page, until the visitor scrolls.
function scrollRecord() {
  const y = scrollY, list = scenes.list();
  for (const s of list) {
    if (y >= s.top && y < s.bottom) return { id: s.id, f: (y - s.top) / Math.max(1, s.bottom - s.top) };
  }
  if (!list.length || y < list[0].top + 1) return { top: 0 };
  return { end: Math.max(0, html.scrollHeight - innerHeight - y) };
}

function restoreScroll() {
  addEventListener('pagehide', () => {
    try { sessionStorage.setItem('passgui.scroll', JSON.stringify({ ...scrollRecord(), path: location.pathname, mood: scenes.mood() })); } catch { /* storage off */ }
  });
  const done = () => html.classList.remove('restoring');
  let rec = null;
  try {
    const nav = performance.getEntriesByType?.('navigation')?.[0];
    if (nav && (nav.type === 'reload' || nav.type === 'back_forward')) rec = JSON.parse(sessionStorage.getItem('passgui.scroll') || 'null');
  } catch { rec = null; }
  if (!rec || rec.path !== location.pathname || rec.top === 0) { done(); return; }
  const target = () => {
    if (rec.id) {
      const s = scenes.list().find((x) => x.id === rec.id);
      return s ? Math.round(s.top + rec.f * (s.bottom - s.top)) : null;
    }
    return rec.end != null ? Math.max(0, html.scrollHeight - innerHeight - rec.end) : null;
  };
  let stopped = false, lastY = null, lastT = null;
  const go = () => {
    if (stopped) return;
    const y = target();
    if (y == null) return;
    // the page moved but the target did not: the visitor scrolled (e.g. dragged the scrollbar), so let go
    if (lastY != null && Math.abs(scrollY - lastY) > 2 && Math.abs(y - lastT) <= 1) { stop(); return; }
    if (Math.abs(scrollY - y) > 1) scrollTo({ top: y, behavior: 'instant' });
    lastY = scrollY; lastT = y;
  };
  const evs = ['wheel', 'touchstart', 'keydown', 'pointerdown'];
  const stop = () => { stopped = true; off(); evs.forEach((ev) => removeEventListener(ev, stop, true)); };
  evs.forEach((ev) => addEventListener(ev, stop, { capture: true, passive: true }));
  const off = scenes.on('scroll', go);   // every engine frame: fonts, strings, how's setHoldPx, images
  go();
  done();
  setTimeout(stop, 6000);
}

/** Sections on screen now (and just below), whose strings the first Portuguese paint waits for. */
function nearSections() {
  const y = scrollY, V = scenes.V;
  return scenes.list().filter((s) => s.bottom > y - 0.25 * V && s.top < y + 1.25 * V).map((s) => s.id);
}

// ---- lazy modules ------------------------------------------------------------------------------
// Resolves once the first contentful paint has been reported (capped at 2.5 s, e.g. for a
// background tab), then at the next idle moment, so shader.js and characters.js never compete
// with the fonts, CSS and hero image for the first render. Browsers without paint timing wait
// two frames (the second rAF runs after the first frame has been produced).
function afterPaint() {
  const idle = (fn) => ('requestIdleCallback' in window ? requestIdleCallback(fn, { timeout: 600 }) : setTimeout(fn, 0));
  return new Promise((resolve) => {
    let done = false;
    const go = () => { if (!done) { done = true; idle(() => resolve()); } };
    const types = (window.PerformanceObserver && PerformanceObserver.supportedEntryTypes) || [];
    if (!types.includes('paint')) { requestAnimationFrame(() => requestAnimationFrame(go)); return; }
    if (performance.getEntriesByName('first-contentful-paint').length) { go(); return; }
    try {
      const po = new PerformanceObserver((list) => {
        if (list.getEntriesByName('first-contentful-paint').length) { po.disconnect(); go(); }
      });
      po.observe({ type: 'paint', buffered: true });
    } catch { requestAnimationFrame(() => requestAnimationFrame(go)); }
    setTimeout(go, 2500);
  });
}

async function loadShader() {
  let api = null;
  try {
    const mod = await import('./shader.js');
    const sctx = { ...ctx, shader: null };
    if (typeof mod.init === 'function') api = await mod.init(sctx);
    api = api || mod.shader || mod.default || null;
    if (api && typeof api.init === 'function' && !api.mode) api = (await api.init(sctx)) || api;
    if (!api) info('shader.js loaded but exposes no API');
  } catch (e) {
    info('shader.js not available; using the static mood backgrounds.', e && e.message);
    api = null;
    html.classList.add('no-shader', 'no-gl');
  }
  // ctx.shader stays the same object (sections and characters captured it); it now forwards to the real one.
  shaderProxy.resolve(api);
}

async function loadChars() {
  try {
    const mod = await import('./characters.js');
    let api = typeof mod.mount === 'function' ? mod : (mod.default && typeof mod.default.mount === 'function' ? mod.default : null);
    if (typeof mod.init === 'function') {
      const r = await mod.init(ctx);
      if (r && typeof r.mount === 'function') api = r;
    }
    if (!api) throw new Error('characters.js has no mount()');
    ctx.chars = api;
  } catch (e) {
    info('characters.js not available; characters stay hidden.', e && e.message);
    ctx.chars = charsStub;
  }
}

async function initSection(el) {
  const id = el.id;
  let mod = null;
  const [, m] = await Promise.all([
    i18n.load(id),
    import(`./sections/${id}.js`).catch((e) => { info(`sections/${id}.js not available:`, e && e.message); return null; }),
  ]);
  mod = m;
  await Promise.all([stringsReady, charsReady]);
  if (!mod || typeof mod.init !== 'function') { if (mod) info(`sections/${id}.js has no init()`); return; }
  try {
    await mod.init(el, ctx);
    el.setAttribute('data-ready', '');
  } catch (e) {
    info(`section "${id}" failed to start:`, e);
  }
}

function initSections() {
  const els = SECTIONS.map((id) => document.getElementById(id)).filter(Boolean);
  if (!('IntersectionObserver' in window)) { els.forEach(initSection); return; }
  const io = new IntersectionObserver((entries) => {
    for (const en of entries) {
      if (!en.isIntersecting) continue;
      io.unobserve(en.target);
      initSection(en.target);
    }
  }, { rootMargin: '150% 0px' });
  els.forEach((el) => io.observe(el));
}

// ---- header (spec §4.9) ----------------------------------------------------------------------
function initHeader() {
  const header = document.querySelector('.site-header');
  if (!header) return;

  // Language toggles (header, sheet, footer): one delegated listener.
  document.addEventListener('click', (e) => {
    const b = e.target.closest && e.target.closest('[data-lang-set]');
    if (!b) return;
    e.preventDefault();
    i18n.setLang(b.dataset.langSet);
  });

  // Pause / play.
  const syncPause = () => {
    for (const b of document.querySelectorAll('[data-action="pause"]')) {
      b.setAttribute('aria-pressed', String(motion.paused));
      if (motion.paused) b.setAttribute('title', t('core.pause_tip')); else b.removeAttribute('title');
    }
  };
  document.addEventListener('click', (e) => {
    const b = e.target.closest && e.target.closest('[data-action="pause"]');
    if (!b) return;
    motion.togglePaused();
  });
  motion.on('change', syncPause);
  document.addEventListener('langchange', syncPause);
  syncPause();

  // Theme follows the mood under the header; theme-color follows too.
  const themeMeta = document.querySelector('meta[name="theme-color"]');
  scenes.on('mood', (m) => {
    html.dataset.on = m;
    themeMeta?.setAttribute('content', m === 'paper' ? '#FAFBFC' : '#0E121B');
  });

  // Active nav link.
  const navLinks = [...header.querySelectorAll('a[href^="#"][data-nav]')];
  scenes.on('current', (c) => {
    for (const a of navLinks) a.classList.toggle('is-active', a.dataset.nav === c.id);
  });

  // Scroll-progress key.
  const bar = header.querySelector('.hdr-progress__bar');
  const rider = header.querySelector('.hdr-progress__rider');
  let lastP = -1, isDone = false, isStart = header.classList.contains('is-start');
  scenes.on('scroll', ({ progress }) => {
    const p = Math.round(progress * 2000) / 2000;
    if (p === lastP) return;
    lastP = p;
    if (bar) bar.style.transform = `scaleX(${p})`;
    if (rider) rider.style.transform = `translateX(${(p * 100).toFixed(2)}%)`;
    // at the very start the key would sit half outside the viewport: hide it until it has room
    const start = p * (innerWidth - 14) < 8;
    if (start !== isStart) { isStart = start; header.classList.toggle('is-start', start); }
    const d = p >= 0.999;
    if (d !== isDone) { isDone = d; header.classList.toggle('is-done', d); }
  });

  initMenu(header);
}

function initMenu(header) {
  const btn = header.querySelector('.hdr__menu-btn');
  const sheet = header.querySelector('#hdr-menu');
  if (!btn || !sheet) return;
  let open = false;
  const focusables = () => [btn, ...sheet.querySelectorAll('a[href], button:not([disabled])')]
    .filter((el) => el.offsetParent !== null || el === btn);
  const setOpen = (next, { focus = true } = {}) => {
    if (next === open) return;
    open = next;
    btn.setAttribute('aria-expanded', String(open));
    const key = open ? 'core.menu_close' : 'core.menu_open';
    btn.setAttribute('data-i18n-attr', `aria-label:${key}`);
    btn.setAttribute('aria-label', t(key));
    sheet.hidden = !open;
    header.classList.toggle('menu-open', open);
    if (open) sheet.querySelector('a[href], button')?.focus();
    else if (focus) btn.focus();
  };
  btn.addEventListener('click', () => setOpen(!open));
  sheet.addEventListener('click', (e) => { if (e.target.closest('a[href]')) setOpen(false, { focus: false }); });
  document.addEventListener('keydown', (e) => {
    if (!open) return;
    if (e.key === 'Escape') { e.preventDefault(); setOpen(false); return; }
    if (e.key === 'Tab') {   // keep focus inside the button + sheet while open
      const f = focusables();
      if (!f.length) return;
      const i = f.indexOf(document.activeElement);
      if (e.shiftKey && (i <= 0)) { e.preventDefault(); f[f.length - 1].focus(); }
      else if (!e.shiftKey && (i === f.length - 1 || i < 0)) { e.preventDefault(); f[0].focus(); }
    }
  });
  document.addEventListener('pointerdown', (e) => {
    if (open && !header.contains(e.target)) setOpen(false);
  });
  smMQ.addEventListener?.('change', (e) => { if (!e.matches) setOpen(false, { focus: false }); });
}

// ---- footer (spec §4.10) -----------------------------------------------------------------------
function setSupportKind() {
  const donate = CONFIG.SUPPORT_KIND === 'donate';
  for (const el of document.querySelectorAll('[data-support-label]')) {
    el.setAttribute('data-i18n', donate ? 'footer.support_donate' : 'footer.support_star');
  }
}

function initFooterLinks() {
  for (const el of document.querySelectorAll('[data-x-handle]')) el.textContent = CONFIG.X_HANDLE;
}

function initFooterPip() {
  const slot = document.querySelector('[data-footer-pip]');
  if (!slot || !ctx.chars || ctx.chars.stub) return;
  ui.onVisible(slot.closest('.footer__stack') || slot, async () => {
    try {
      await ctx.chars.mount(slot, 'pip', { size: smMQ.matches ? 64 : 72, pose: 'sleep', track: false });
      slot.classList.add('has-pip');
    } catch (e) {
      info('footer Pip failed:', e);
    }
  }, { rootMargin: '50% 0px', once: true });
}

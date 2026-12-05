// download: Take It Home (spec §7.11). The HTML/CSS already show the whole receipt (no-JS, reduced);
// this module adds: the per-OS primary action and the "looks like your system" line, the amounts
// in the visitor's currency format, a stepped paper feed (--feedq), the layout measurements the
// CSS exit needs (--floor-h, --floor-a, --pip-lift0, --rcw, --sk0), and Pip (appear, halo, the tear-off).
// Every scroll effect stays a pure function of the engine's enter/exit; Pip's poses are chosen
// from exit too, so the tear plays backwards and survives a reload mid-runway.
import { CONFIG } from '../config.js';

const ICONS = { download: 'i-download', mac: 'i-apple', where: 'i-share-2', share: 'i-share-2', unknown: 'i-arrow-down' };
const LINE = { linux: 'linux', mac: 'mac', windows: 'windows', ios: 'phones', android: 'phones' };
const STEPS = 40;          // the paper feed advances in 40 printer ticks
const HOP_AT = 0.5;        // exit progress where the stub comes free and Pip hops back (re-armed below)
const BUBBLE_AT = 0.52;

const clamp = (v, a = 0, b = 1) => Math.min(b, Math.max(a, v));
// a fixed per-step jitter in [-.5, .5]: irregular ticks, still monotonic and a pure function of enter
const jit = (k) => { const x = Math.sin(k * 12.9898 + 4.1) * 43758.5453; return x - Math.floor(x) - 0.5; };

export async function init(section, ctx) {
  const { scenes, motion, t, ui, os, i18n } = ctx;
  const $ = (s) => section.querySelector(s);
  const $$ = (s) => [...section.querySelectorAll(s)];
  const sm = matchMedia('(max-width: 767.98px)');
  const low = matchMedia('(max-width: 1079.98px)');   // the bubble sits low at Pip's left (download.css)
  const body = $('.scene__body');
  const rc = $('.rc');
  const paper = $('.rc__paper');
  const slot = $('.dl__slot');
  const pipWrap = $('.dl__pip');
  const pipBox = $('.dl__pipbox');
  const bubble = $('.dl__bubble');

  // ---- primary action (spec §4.8, §7.11) -------------------------------------------------------
  const cta = os.resolveCTA();
  let primary = $('[data-cta-primary]');
  const label = primary.querySelector('[data-i18n]');
  const micro = $('.rc__micro [data-i18n]');
  const arm = $('.rc__arm');
  let labelKey = cta.labelKey;
  if (cta.kind === 'share' || cta.kind === 'where') {
    // phones and Windows: passGUI doesn't run there, so the primary sends the page to a computer
    labelKey = cta.kind === 'where' ? 'download.send_windows' : 'download.send';
    const b = document.createElement('button');
    b.type = 'button';
    b.className = primary.className;
    b.setAttribute('data-cta-primary', '');
    b.append(...primary.childNodes);
    primary.replaceWith(b);
    primary = b;
    b.addEventListener('click', () => { ui.share(); });
  } else if (cta.hrefKey) {
    primary.setAttribute('data-href', cta.hrefKey);
    primary.setAttribute('href', CONFIG[cta.hrefKey] || cta.href);
    primary.setAttribute('rel', 'noopener');
  } else {
    primary.setAttribute('href', '#download-pick');   // unknown OS: the list right below is the choice
  }
  primary.querySelector('use')?.setAttribute('href', '#' + (ICONS[cta.kind] || ICONS.unknown));
  label.setAttribute('data-i18n', labelKey);
  micro.setAttribute('data-i18n', cta.microKey);
  if (cta.altKey) {
    const a = document.createElement('a');
    a.setAttribute('data-href', cta.altHrefKey);
    a.setAttribute('href', CONFIG[cta.altHrefKey] || cta.altHref);
    a.setAttribute('rel', 'noopener');
    a.setAttribute('data-i18n', cta.altKey);
    micro.after(' ', a);
  }
  const mine = LINE[cta.os] && $(`.pl__row[data-line="${LINE[cta.os]}"]`);
  if (mine) {
    mine.classList.add('is-yours');
    mine.querySelector('.pl__tag')?.removeAttribute('hidden');
  }
  section.setAttribute('data-cta', cta.kind);

  let armOn = false;
  const renderArm = () => {
    const note = t('cta.arm_note'), link = t('download.arm_link');
    const i = note.indexOf(link);
    const a = document.createElement('a');
    a.setAttribute('data-href', 'SOURCE_BUILD_URL');
    a.setAttribute('href', CONFIG.SOURCE_BUILD_URL);
    a.setAttribute('rel', 'noopener');
    if (i < 0) { a.textContent = note; arm.replaceChildren(a); }
    else { a.textContent = link; arm.replaceChildren(note.slice(0, i), a, note.slice(i + link.length)); }
    arm.hidden = false;
  };
  if (cta.os === 'linux') os.arch().then((a) => { if (a === 'arm') { armOn = true; renderArm(); } });

  // ---- text built here: amounts, the total, the platform names in bold ------------------------
  // (the textContent never changes, so i18n.apply leaves these nodes alone until the language does)
  let bubbleOn = false;
  const nw = (s) => { const n = document.createElement('span'); n.className = 'dl-nw'; n.textContent = s; return n; };
  const split = (el) => {
    if (el.firstElementChild) return;           // already split
    const s = el.textContent, i = s.indexOf(' · ');
    if (i < 1) return;
    const b = document.createElement('strong');
    b.textContent = s.slice(0, i);
    // "64-bit" stays on one line
    el.replaceChildren(b, ...s.slice(i).split(/(\S+-\S+)/).map((x, j) => (j % 2 ? nw(x) : x)));
  };
  // the stub wraps only after a " · ", never before one
  const segs = (el) => {
    if (el.firstElementChild) return;
    const p = el.textContent.split(' · ');
    if (p.length > 1) el.replaceChildren(...p.flatMap((x, j) => (j < p.length - 1 ? [nw(x + ' ·'), ' '] : [nw(x)])));
  };
  const render = () => {
    const amount = i18n.fmtMoney(0);
    for (const el of $$('[data-amount]')) if (el.textContent !== amount) el.textContent = amount;
    const total = t('download.total_v', { amount });
    const tv = $('[data-total]');
    if (tv.textContent !== total) tv.textContent = total;
    for (const el of $$('[data-split]')) split(el);
    segs($('.rc__stubtext'));
    label.textContent = t(labelKey);
    micro.textContent = t(cta.microKey);
    const alt = $('.rc__micro a[data-i18n]');
    if (alt) alt.textContent = t(alt.getAttribute('data-i18n'));
    if (armOn) renderArm();
    if (bubbleOn) bubble.textContent = t('bubble.download.pip_stub');
  };
  render();
  // i18n sets <html data-lang> and re-applies the strings in the same task; a mutation observer runs
  // before the language View Transition captures the new state, so nothing flashes unformatted.
  new MutationObserver(render).observe(document.documentElement, { attributes: true, attributeFilter: ['data-lang'] });
  document.addEventListener('langchange', render);

  // ---- measurements for the CSS exit ----------------------------------------------------------
  const offTop = (el) => { let y = 0; while (el && el !== body) { y += el.offsetTop; el = el.offsetParent; } return y; };
  const code = $('.rc__code');
  let lastGeo = '';
  let bubbleOff = 2;   // exit value from which the bubble hides (a guard: mobile, if it would reach the barcode row)
  const measure = () => {
    // reads (layout boxes: offsets ignore the feed and tear transforms)
    const H = body.offsetHeight;
    const tips = offTop(paper) + paper.offsetHeight;                 // the tear line's tooth tips
    const feet = offTop(pipWrap) + pipWrap.offsetHeight * 0.93;      // Pip's soles inside his box
    const sw0 = Math.min(innerWidth * 0.6, 520);                     // support's slot: min(60vw, 520px)
    const floorH = Math.max(1, H - tips), lift0 = Math.max(0, H - feet);
    // The floor's top sits floorH * fs above the section bottom, fs = 1 - (1 - fx)^3, fx = (exit - a) / (1 - a)
    // (download.css). Pick a so it meets Pip's soles at the tug pose (download.css: --pip-dy plus --pip-tug)
    // exactly at HOP_AT: he lands on the floor as he hops instead of standing on nothing.
    const cs = getComputedStyle(section);
    const tugY = (parseFloat(cs.getPropertyValue('--pip-dy')) || 0) + paper.offsetWidth * 0.1045 + 16;
    const meet = clamp((lift0 - tugY) / floorH);
    const fxMeet = 1 - Math.cbrt(1 - meet);
    const a = fxMeet > 0.999 ? 0.3 : clamp((HOP_AT - fxMeet) / (1 - fxMeet), 0.3, HOP_AT);
    // Below 1080px the floor carries Pip up to the tear line with his bubble low at his left. download.css
    // keeps it below the barcode row; if a layout ever puts its top (bottom offset - sole offset + ~34px of
    // bubble) above the barcode's bottom, hide it before it gets there.
    if (low.matches && code) {
      const gap = tips - (offTop(code) + code.offsetHeight);
      const bTop = (parseFloat(getComputedStyle(bubble).bottom) || 0) - pipWrap.offsetHeight * 0.07 + 34;
      const fsMax = 1 - (bTop - gap) / floorH;
      bubbleOff = fsMax >= 1 ? 2 : a + (1 - a) * (1 - Math.cbrt(clamp(1 - fsMax)));
    } else bubbleOff = 2;
    const geo = [
      floorH.toFixed(1), lift0.toFixed(1), paper.offsetWidth,
      Math.min(1, sw0 / (slot.offsetWidth || sw0)).toFixed(4), a.toFixed(4),
    ];
    const key = geo.join();
    if (key === lastGeo) return;
    lastGeo = key;
    // writes
    section.style.setProperty('--floor-h', geo[0] + 'px');
    section.style.setProperty('--pip-lift0', geo[1] + 'px');
    section.style.setProperty('--rcw', geo[2] + 'px');
    section.style.setProperty('--sk0', geo[3]);
    section.style.setProperty('--floor-a', geo[4]);
  };
  measure();
  scenes.on('layout', measure);
  if ('ResizeObserver' in window) new ResizeObserver(() => measure()).observe(rc);
  sm.addEventListener?.('change', measure);
  low.addEventListener?.('change', measure);

  // ---- the paper feed: --enter quantised into printer ticks ----------------------------------------
  let lastFeed = '';
  const writeFeed = (enter) => {
    let q = 1;
    if (!motion.reduced) {
      const p = clamp((enter - 0.12) / 0.88);
      if (p < 1) { const k = Math.floor(p * STEPS); q = clamp((k + 0.45 * jit(k)) / STEPS); }
    }
    const v = q.toFixed(4);
    if (v !== lastFeed) { rc.style.setProperty('--feedq', v); lastFeed = v; }
  };

  // keyboard: while the paper is still feeding, the top of the receipt is clipped above the slot, so a
  // control that takes focus there could be invisible. Jump to where the feed is complete, then only as
  // far as needed to show the control between the header and the viewport bottom. Instant, and the
  // paper is settled at once, so the browser's own focus scroll and core's focus guard (scenes.js)
  // measure the final layout instead of a half-run transition. (A smooth scroll here got cut short.)
  const header = document.querySelector('.site-header');
  rc.addEventListener('focusin', (e) => {
    const el = e.target;
    if (motion.reduced || !el || el === rc) return;
    try { if (!el.matches(':focus-visible')) return; } catch { /* old engines: treat as keyboard */ }
    const V = scenes.V || innerHeight;
    const T = section.getBoundingClientRect().top;     // live (the scene state is a frame old here); the section box never sticks
    const dEnter = T - 0.15 * V + 2;                    // scroll this much further and enter = (V - T) / .85V reaches 1
    if (dEnter <= 0) return;                            // fed already: nothing is clipped, core's guard does the rest
    const band = (header ? header.offsetHeight : 64) + 12;
    const top = T + offTop(el);                         // the control's top once fed (the body doesn't pin before enter = 1)
    const h = Math.min(el.offsetHeight, V - band - 12);
    const d = Math.min(Math.max(dEnter, top + h + 12 - V), top - band);
    scrollTo({ top: Math.round(scrollY + d), behavior: 'instant' });
    rc.classList.add('is-jump');
    writeFeed(1);
    const r = el.getBoundingClientRect();               // safety net: the control must end up in the band
    const c = r.top < band - 1 ? r.top - band : r.bottom > V + 1 ? r.bottom - V + 12 : 0;
    if (c) scrollTo({ top: Math.round(scrollY + c), behavior: 'instant' });
    requestAnimationFrame(() => requestAnimationFrame(() => rc.classList.remove('is-jump')));
  });

  // ---- Pip --------------------------------------------------------------------------------------
  const st0 = scenes.state(section);
  const past = !!st0 && (st0.exit > 0 || st0.phase === 'post');
  let pip = null;
  try {
    pip = await ctx.chars.mount(pipBox, 'pip', {
      size: sm.matches ? 72 : 96, pose: motion.reduced ? 'wave' : 'idle', expression: 'happy',
      track: true, hidden: !(motion.reduced || past), shader: ctx.shader,
    });
  } catch (e) {
    console.info('[passgui] download: Pip failed to mount', e);
  }
  const pipOk = !!(pip && pip.el);
  if (!pipOk) pipWrap.classList.add('is-empty');
  const halo = () => ctx.shader?.setFocus?.(pipBox, () => (sm.matches ? 0.22 : 0.28) * innerHeight);
  // he appears once his box is mostly on screen, or at the latest when the exit starts: a jump (anchor,
  // reload, fast fling) can land in the tear before the observer reports, and his bubble must never
  // show without him
  let appeared = !pipOk || motion.reduced || past;
  const appear = () => {
    if (appeared) return;
    appeared = true;
    halo();
    pip.play('appear').then(() => ctx.shader?.pulse?.());
  };
  if (!appeared) ui.onVisible(pipWrap, appear, { once: true, threshold: 0.6 });
  else if (pipOk) halo();

  let pose = '', face = '', expr = '';
  let hopped = !!st0 && st0.exit >= HOP_AT;
  const showBubble = (on) => {
    if (on === bubbleOn) return;
    bubbleOn = on;
    if (on) {
      bubble.textContent = t('bubble.download.pip_stub');
      requestAnimationFrame(() => { if (bubbleOn) bubble.classList.add('is-in'); });
    } else {
      bubble.classList.remove('is-in');
      setTimeout(() => { if (!bubbleOn) bubble.textContent = ''; }, motion.reduced ? 0 : 240);
    }
  };
  // poses as a function of exit: walk to the stub, grab and tug it, then wave it goodbye
  const choreo = (exit) => {
    if (exit > 0) appear();
    let p = 'idle', f = 'right', x = 'happy';
    if (motion.reduced) p = 'wave';
    else if (exit > 0 && exit < 0.17) { p = 'walk'; f = 'left'; }
    else if (exit >= 0.17 && exit < HOP_AT) { p = sm.matches ? 'carry' : 'point'; f = sm.matches ? 'right' : 'left'; x = 'grin'; }
    else if (exit >= HOP_AT) p = 'wave';
    if (p !== pose) { pip.pose(p); pose = p; }
    if (f !== face) { pip.face(f); face = f; }
    if (x !== expr) { pip.expression(x); expr = x; }
    if (exit < HOP_AT) hopped = false;
    else if (!hopped) {
      hopped = true;
      pip.play('hop');
      ctx.shader?.pulse?.();
    }
    showBubble(!motion.reduced && exit >= BUBBLE_AT && exit < bubbleOff);
  };

  scenes.observe(section, ({ enter, exit }) => {
    writeFeed(enter);
    if (pipOk) choreo(exit);
  });
  motion.on('change', () => {
    const s = scenes.state(section);
    writeFeed(s ? s.enter : 1);
    if (pipOk) choreo(s ? s.exit : 0);
  });
}

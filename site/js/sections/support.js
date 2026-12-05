// support: The Donor Wall (spec §7.10). Owner: support.
// The layout, reveals and the exit fade are CSS (pure functions of --exit). This module:
//  - switches the big CTA by CONFIG.SUPPORT_KIND ('star' | 'donate');
//  - builds the "Share on X" intent link from CONFIG.X_URL + the current language;
//  - plays the punch on the help cards, then navigates (or shares);
//  - mounts Pip polishing the DPWAI plaque;
//  - keeps data-shader-origin on the real slot, which grows with the exit (the shader's ink
//    spreads from exactly the opening the visitor sees).
import { CONFIG } from '../config.js';

const clamp = (v, a = 0, b = 1) => Math.min(b, Math.max(a, v));
const pageUrl = () => location.href.split(/[?#]/)[0];

export function init(section, ctx) {
  const { t, i18n, scenes, ui, motion, chars } = ctx;
  const $ = (s) => section.querySelector(s);

  /* ---- CTA by SUPPORT_KIND (the HTML ships the 'star' variant) ---- */
  if (CONFIG.SUPPORT_KIND === 'donate') {
    const btn = $('.sp__btn');
    btn.querySelector('[data-i18n]').dataset.i18n = 'support.cta_donate';
    btn.querySelector('use')?.setAttribute('href', '#i-heart-handshake');
    $('#support-cta-micro').dataset.i18n = 'support.cta_micro_donate';
    $('.sp__honest').hidden = true;
    i18n.apply($('.sp__cta'));
  }

  /* ---- the motto's English gloss: EN only (an empty PT string would read as a missing one) ---- */
  const gloss = $('.dp__gloss');
  const setGloss = () => { if (gloss) { gloss.textContent = t('support.dpwai_gloss'); gloss.hidden = !gloss.textContent; } };
  setGloss();
  document.addEventListener('langchange', setGloss);

  /* ---- "Share on X": navigation only, no X script ---- */
  const xa = $('[data-x-intent]');
  const setIntent = () => {
    if (!xa) return;
    try {
      const u = new URL('/intent/post', CONFIG.X_URL);
      u.searchParams.set('text', t('support.share_text'));
      u.searchParams.set('url', pageUrl());
      xa.href = u.href;
    } catch { /* keep the HTML default */ }
  };
  setIntent();
  document.addEventListener('langchange', setIntent);

  /* keyboard focus never lands on faded content: the site-wide focus guard in scenes.js handles it */

  /* ---- punch cards ---- */
  const punch = (li) => {
    if (!li) return;
    li.classList.add('is-punched');
    if (motion.reduced) return;
    li.classList.remove('is-burst');
    void li.offsetWidth; // restart the keyframes on a second punch
    li.classList.add('is-burst');
    clearTimeout(li._sp);
    li._sp = setTimeout(() => li.classList.remove('is-burst'), 420);
  };
  for (const a of section.querySelectorAll('a[data-punch], a[data-x-intent]')) {
    a.addEventListener('click', (e) => {
      punch(a.closest('.pc'));
      // new tab/window, or reduced motion: let the browser do its default right away
      if (motion.reduced || e.defaultPrevented || e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
      e.preventDefault();
      const to = a.href;
      setTimeout(() => location.assign(to), 250);
    });
  }
  const shareBtn = $('[data-punch="share"]');
  if (shareBtn) {
    shareBtn.disabled = false;
    // the button covers the card and is named by its title and line, so they are read once, through it
    for (const id of ['support-pc-share-title', 'support-pc-share-line']) document.getElementById(id)?.setAttribute('aria-hidden', 'true');
    shareBtn.addEventListener('click', async () => {
      punch(shareBtn.closest('.pc'));
      const r = await ui.share({ text: t('support.share_text'), url: pageUrl() });
      if (r === 'shared') ui.toast(t('support.thanks'));
      else if (r === 'copied') setTimeout(() => ui.toast(t('support.thanks')), 450);
    });
  }

  /* ---- Pip polishes the DPWAI plaque ---- */
  const host = $('.plq__pip');
  if (host && chars?.mount) {
    const small = matchMedia('(max-width: 767px)').matches;
    Promise.resolve(chars.mount(host, 'pip', { size: small ? 72 : 96, pose: 'polish', prop: 'cloth', facing: 'left', hidden: true }))
      .then((pip) => {
        if (!pip?.el) return;
        host.classList.add('has-pip');
        ui.onVisible(host, () => {
          pip.play('appear');
          const m = $('.dp__motto')?.getBoundingClientRect();
          if (m && m.width) pip.lookAt(m.left + m.width * .7, m.top);
        }, { once: true, threshold: .5 });
      })
      .catch(() => {});
  }

  /* ---- the slot drives the shader's dissolve origin (x0, x1, y in viewport fractions, y up) ---- */
  const slot = $('.sp__slot');
  let geo = null, last = section.getAttribute('data-shader-origin') || '';
  const measure = (V) => {
    const bg = document.getElementById('bg');
    const lvh = (bg && bg.clientHeight) || innerHeight;
    V = V || scenes.V || innerHeight;
    geo = {
      V,
      W: innerWidth || 1,                                    // the canvas is 100vw wide
      cx: (document.documentElement.clientWidth || innerWidth) / 2, // the slot is centred in the body
      w: slot ? slot.offsetWidth : Math.min(innerWidth * .6, 520),  // layout width, transform-free
      y: clamp(1 - V / lvh, 0, .5),                          // the slot sits on the 100svh line
    };
  };
  const write = (exit) => {
    if (!geo) measure();
    const s = clamp(exit / .25), u = s - 1;
    const k = Math.max(.03, 1 + 1.8 * u * u * u + .8 * u * u); // same detent as the CSS; never a 0-length segment
    const half = (k * geo.w) / 2;
    const v = `${((geo.cx - half) / geo.W).toFixed(3)},${((geo.cx + half) / geo.W).toFixed(3)},${geo.y.toFixed(3)}`;
    if (v !== last) { section.setAttribute('data-shader-origin', v); last = v; }
  };
  scenes.observe(section, ({ exit, V }) => {
    if (!geo || geo.V !== V) measure(V);
    write(exit);
  });
  scenes.on('layout', () => { measure(); write(scenes.state(section)?.exit || 0); });
}

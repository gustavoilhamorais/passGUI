// Shared UI helpers (spec §2.5, §4.8): toast(), share(), reveal-on-enter, lazy images,
// the brass button sheen, visibility helpers and small easing/maths utilities for scroll scrubs.
import { motion } from './motion.js';
import { t } from './i18n.js';

// ---- maths (anything scroll-driven must be a pure function of --hold / --exit) -------------
export const clamp = (v, a = 0, b = 1) => Math.min(b, Math.max(a, v));
export const lerp = (a, b, k) => a + (b - a) * k;
/** Progress of `t` through [a, b], clamped to 0..1. seg(.3, .2, .4) → .5 */
export const seg = (t, a, b) => clamp((t - a) / (b - a));
export const ease = {
  linear: (x) => x,
  inCubic: (x) => x * x * x,
  outCubic: (x) => 1 - Math.pow(1 - x, 3),
  inOut: (x) => (x < 0.5 ? 4 * x * x * x : 1 - Math.pow(-2 * x + 2, 3) / 2),
  inQuad: (x) => x * x,
  outQuad: (x) => 1 - (1 - x) * (1 - x),
  outBack: (x) => { const c1 = 1.70158, c3 = c1 + 1; return 1 + c3 * Math.pow(x - 1, 3) + c1 * Math.pow(x - 1, 2); },
};

// ---- toast ---------------------------------------------------------------------------------
let region = null;
function toastRegion() {
  if (region && region.isConnected) return region;
  region = document.querySelector('[data-toasts]');
  if (!region) {
    region = document.createElement('div');
    region.className = 'toasts';
    region.setAttribute('role', 'status');
    region.setAttribute('aria-live', 'polite');
    region.dataset.toasts = '';
    document.body.append(region);
  }
  return region;
}
/** Shows a short polite message. Returns a function that removes it early. */
export function toast(message, { timeout = 3200 } = {}) {
  const r = toastRegion();
  const el = document.createElement('div');
  el.className = 'toast';
  el.textContent = message;
  r.append(el);
  requestAnimationFrame(() => el.classList.add('is-in'));
  let gone = false;
  const remove = () => {
    if (gone) return;
    gone = true;
    el.classList.remove('is-in');
    setTimeout(() => el.remove(), motion.reduced ? 0 : 220);
  };
  setTimeout(remove, timeout);
  return remove;
}

// ---- share (spec §4.8) ----------------------------------------------------------------------
function shareUrl() { return location.origin + location.pathname; }

function showUrlField(url, opener = document.activeElement) {
  document.querySelector('.share-field')?.remove();
  const box = document.createElement('div');
  box.className = 'share-field';
  const id = 'share-field-' + Math.random().toString(36).slice(2, 7);
  box.innerHTML = `<label for="${id}"></label><input id="${id}" type="text" readonly><button type="button" class="btn btn--ghost btn--sm"></button>`;
  box.querySelector('label').textContent = t('core.share_field');
  const input = box.querySelector('input');
  input.value = url;
  const close = box.querySelector('button');
  close.textContent = t('core.close');
  // closing hands focus back to the control that opened the field (not <body>)
  const dismiss = () => {
    box.remove();
    if (opener && opener !== document.body && opener.isConnected) opener.focus();
  };
  close.addEventListener('click', dismiss);
  box.addEventListener('keydown', (e) => { if (e.key === 'Escape') { e.preventDefault(); dismiss(); } });
  document.body.append(box);
  input.focus();
  input.select();
}

/**
 * share({title, text, url}) → Promise<'shared'|'copied'|'field'|'cancelled'>.
 * navigator.share when available; else copy the link (user-initiated) and toast core.link_copied;
 * else show a visible, selected URL field.
 */
export async function share({ title, text, url } = {}) {
  const opener = document.activeElement;
  url = url || shareUrl();
  title = title || t('core.share_title');
  text = text || t('core.share_text');
  if (navigator.share) {
    try { await navigator.share({ title, text, url }); return 'shared'; }
    catch (e) { if (e && e.name === 'AbortError') return 'cancelled'; }
  }
  try {
    await navigator.clipboard.writeText(url);
    toast(t('core.link_copied'));
    return 'copied';
  } catch { /* no permission */ }
  showUrlField(url, opener);
  return 'field';
}

// ---- reveal on enter (spec §2.5) --------------------------------------------------------------
let revealIO = null;
function prepReveal(el) {
  if (el.classList.contains('reveal--mask')) {
    el.querySelectorAll('.line').forEach((line, i) => line.style.setProperty('--li', i));
  }
}
/** Starts watching `.reveal` elements under root (call again for content you add later). */
export function observeReveals(root = document) {
  const els = [...(root.querySelectorAll ? root.querySelectorAll('.reveal:not(.is-in)') : [])];
  if (root.classList?.contains('reveal') && !root.classList.contains('is-in')) els.unshift(root);
  if (!els.length) return;
  els.forEach(prepReveal);
  if (!('IntersectionObserver' in window) || motion.reduced) { els.forEach((e) => e.classList.add('is-in')); return; }
  revealIO ||= new IntersectionObserver((entries) => {
    for (const en of entries) {
      if (en.isIntersecting) { en.target.classList.add('is-in'); revealIO.unobserve(en.target); }
    }
  }, { threshold: 0.2 });
  els.forEach((e) => revealIO.observe(e));
}

// ---- lazy images ----------------------------------------------------------------------------
let lazyIO = null;
/** img[data-src] / img[data-srcset] under root get their real sources ~1 viewport before entering. */
export function lazyImages(root = document) {
  const imgs = [...root.querySelectorAll('img[data-src], img[data-srcset], source[data-srcset]')];
  const load = (img) => {
    if (img.dataset.srcset) { img.srcset = img.dataset.srcset; delete img.dataset.srcset; }
    if (img.dataset.src) { img.src = img.dataset.src; delete img.dataset.src; }
  };
  if (!('IntersectionObserver' in window)) { imgs.forEach(load); return; }
  lazyIO ||= new IntersectionObserver((entries) => {
    for (const en of entries) if (en.isIntersecting) { load(en.target); lazyIO.unobserve(en.target); }
  }, { rootMargin: '100% 0px' });
  imgs.forEach((i) => lazyIO.observe(i));
}

// ---- visibility ----------------------------------------------------------------------------
/**
 * onVisible(el, cb, {rootMargin, threshold, once}) → stop(). cb(isVisible, entry) on every change
 * (or once, the first time it becomes visible, with once:true).
 */
export function onVisible(el, cb, { rootMargin = '0px', threshold = 0, once = false } = {}) {
  if (!('IntersectionObserver' in window)) { cb(true); return () => {}; }
  const io = new IntersectionObserver((entries) => {
    for (const en of entries) {
      if (once) { if (en.isIntersecting) { io.disconnect(); cb(true, en); } }
      else cb(en.isIntersecting, en);
    }
  }, { rootMargin, threshold });
  io.observe(el);
  return () => io.disconnect();
}

/** True when the primary pointer can hover precisely (mouse/trackpad). */
export const finePointer = () => matchMedia('(hover: hover) and (pointer: fine)').matches;

// ---- brass sheen on .btn (spec §2.5): --mx/--my follow the pointer --------------------------
function sheen(e) {
  if (motion.reduced || e.pointerType === 'touch') return;
  const b = e.target.closest && e.target.closest('.btn');
  if (!b) return;
  const r = b.getBoundingClientRect();
  b.style.setProperty('--mx', ((e.clientX - r.left) / r.width * 100).toFixed(1) + '%');
  b.style.setProperty('--my', ((e.clientY - r.top) / r.height * 100).toFixed(1) + '%');
}

let started = false;
/** Called once by main.js. */
export function init() {
  if (started) return;
  started = true;
  document.addEventListener('pointermove', sheen, { passive: true });
  // keyboard focus reached a block before it revealed: CSS shows it (:focus-within); keep it shown after blur
  document.addEventListener('focusin', (e) => {
    for (let r = e.target.closest?.('.reveal:not(.is-in)'); r; r = r.parentElement?.closest('.reveal:not(.is-in)')) {
      r.classList.add('is-in');
      revealIO?.unobserve(r);
    }
  });
  observeReveals(document);
  lazyImages(document);
}

export const ui = { toast, share, observeReveals, lazyImages, onVisible, finePointer, clamp, lerp, seg, ease, init };
export default ui;

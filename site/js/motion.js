// Motion state (spec §4.4): `reduced` follows the media query live (or ?reduced=1),
// `paused` is the visitor's header toggle, persisted only when they press it.
// Both are mirrored as classes on <html>: .reduced and .paused.
const html = document.documentElement;
const mq = matchMedia('(prefers-reduced-motion: reduce)');
const forced = html.hasAttribute('data-force-reduced');
const KEY = 'passgui.paused';
const listeners = new Set();
let reduced = forced || mq.matches;
let paused = html.classList.contains('paused');
const pausedSvgs = new Set();

function sync() {
  html.classList.toggle('reduced', reduced);
  html.classList.toggle('paused', paused);
}

// SMIL: freeze every running <svg> while still; on resume, only restart the ones we froze, so
// sections that keep their own SVGs paused (intros waiting for a trigger) are left alone.
function freezeSmil() {
  for (const svg of document.querySelectorAll('svg')) {
    if (typeof svg.pauseAnimations !== 'function' || svg.ownerSVGElement) continue;
    try {
      if (!svg.animationsPaused()) { svg.pauseAnimations(); pausedSvgs.add(svg); }
    } catch { /* not rendered */ }
  }
}
function thawSmil() {
  for (const svg of pausedSvgs) { try { svg.unpauseAnimations(); } catch { /* detached */ } }
  pausedSvgs.clear();
}

function emit() {
  const state = { reduced, paused, still: reduced || paused };
  for (const cb of [...listeners]) {
    try { cb(state); } catch (e) { console.info('[passgui] motion listener failed:', e); }
  }
}

function update(next) {
  const wasStill = reduced || paused;
  if ('reduced' in next) reduced = !!next.reduced;
  if ('paused' in next) paused = !!next.paused;
  sync();
  const still = reduced || paused;
  if (still && !wasStill) freezeSmil();
  else if (!still && wasStill) thawSmil();
  emit();
}

mq.addEventListener?.('change', () => { if (!forced) update({ reduced: mq.matches }); });
sync();

export const motion = {
  /** prefers-reduced-motion (live) or ?reduced=1. */
  get reduced() { return reduced; },
  /** The visitor pressed Pause. */
  get paused() { return paused; },
  /** reduced || paused: no ambient loops, no pointer-follow. Scroll-scrubbed effects keep working. */
  get still() { return reduced || paused; },
  /** on('change', cb) → cb({reduced, paused, still}); returns an unsubscribe function. */
  on(evt, cb) {
    if (evt !== 'change' || typeof cb !== 'function') return () => {};
    listeners.add(cb);
    return () => listeners.delete(cb);
  },
  off(evt, cb) { listeners.delete(cb); },
  /** Sets paused; `persist` (default true) writes localStorage, as only a real press should. */
  setPaused(value, { persist = true } = {}) {
    value = !!value;
    if (persist) { try { localStorage.setItem(KEY, value ? '1' : '0'); } catch { /* private mode */ } }
    if (value !== paused) update({ paused: value });
  },
  togglePaused() { this.setPaused(!paused); return paused; },
  /** Call after inserting SVGs with SMIL while still, so they start frozen too. */
  freeze(root = document) {
    if (!(reduced || paused)) return;
    for (const svg of root.querySelectorAll ? root.querySelectorAll('svg') : []) {
      if (typeof svg.pauseAnimations !== 'function' || svg.ownerSVGElement) continue;
      try { if (!svg.animationsPaused()) { svg.pauseAnimations(); pausedSvgs.add(svg); } } catch { /* */ }
    }
  },
};

// A visitor arriving paused: freeze inline SVG animations once the DOM is there.
if (reduced || paused) {
  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', freezeSmil, { once: true });
  else freezeSmil();
}

export default motion;

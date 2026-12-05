// Scene engine (spec §4.3): pin → hold → exit for every <section class="scene">.
// One passive scroll listener, one rAF per frame: all reads first, then writes, then callbacks.
// Per section it writes --enter, --hold, --exit (4 decimals, only when changed) and data-phase
// (pre | hold | exit | post) on the <section>, --runway-px on .scene__runway and --body-h on
// .scene__body. Anything scroll-driven must be a pure function of these values.
import { motion } from './motion.js';

const html = document.documentElement;
const smMQ = matchMedia('(max-width: 767.98px)');
const DEFAULT_FLIP = 0.85;   // exit progress at which the header switches to the next mood
const SEAM_FROM = 0.3;       // from this exit progress the header is opaque (html[data-seam]): no glass over a mismatched surface
// Cover hand-off onto paper (the next section is paper, this one is not): these covers are complete by
// about exit 0.9 and then only hold blank paper, so the body stops being pinned this fraction of the exit
// early and scrolls away with the finished cover; the paper section arrives as the cover closes instead of
// after a stretch of blank paper. A section sets its own with data-exit-tail or --exit-tail (0 opts out;
// base.css opts the hero out, whose iris only closes at exit 1).
const PAPER_TAIL = 0.1;
const FOCUS_GAP = 12;        // px kept between a focused control and the header (matches scroll-margin-top in base.css)

const items = [];            // internal state, one per section, in page order
const byEl = new Map();
const byBody = new Map();
const on = { current: new Set(), mood: new Set(), scroll: new Set(), layout: new Set() };
let probe = null, footer = null, header = null, ro = null;
let V = innerHeight, headerH = 64;
let started = false, queued = false, firstFrame = true;
let cur = null, curMood = null, curSeam = false;
let scrollInfo = { y: 0, V, max: 0, progress: 0 };

const clamp01 = (v) => (v < 0 ? 0 : v > 1 ? 1 : v);
const r4 = (v) => Math.round(v * 1e4) / 1e4;

function emit(set, arg) {
  for (const cb of [...set]) {
    try { cb(arg); } catch (e) { console.info('[passgui] scenes listener failed:', e); }
  }
}

function numVar(cs, name) {
  const v = parseFloat(cs.getPropertyValue(name));
  return Number.isFinite(v) ? v : null;
}

function readConfig(it) {
  const cs = getComputedStyle(it.el);
  it.cfg = {
    hold: numVar(cs, '--hold-svh') ?? 0, holdSm: numVar(cs, '--hold-svh-sm'),
    exit: numVar(cs, '--exit-svh') ?? 0, exitSm: numVar(cs, '--exit-svh-sm'),
  };
  // data-mood-flip (and data-mood-flip-sm below 768px, like --exit-svh-sm): exit progress at which the header flips
  const flip = parseFloat(it.el.dataset.moodFlip), flipSm = parseFloat(it.el.dataset.moodFlipSm);
  it.flipLg = Number.isFinite(flip) ? clamp01(flip) : DEFAULT_FLIP;
  it.flipSm = Number.isFinite(flipSm) ? clamp01(flipSm) : it.flipLg;
  it.flip = smMQ.matches ? it.flipSm : it.flipLg;
  // data-exit-tail or --exit-tail (0..0.5): the last fraction of the exit during which the body already
  // scrolls away (overrides the PAPER_TAIL default)
  let tail = parseFloat(it.el.dataset.exitTail);
  if (!Number.isFinite(tail)) tail = numVar(cs, '--exit-tail');
  it.tailCfg = Number.isFinite(tail) ? Math.min(0.5, Math.max(0, tail)) : null;
}

/** Default exit tail: only cover exits that hand off onto a paper section (see PAPER_TAIL). */
function tailOf(it) {
  if (it.tailCfg != null) return it.tailCfg;
  const next = items[it.index + 1];
  return next && next.mood === 'paper' && it.mood !== 'paper' ? PAPER_TAIL : 0;
}

function parseOrigin(it) {
  const raw = it.el.getAttribute('data-shader-origin') || '';
  if (raw !== it.originRaw) {
    it.originRaw = raw;
    it.pub.origin = raw ? raw.split(',').map((s) => parseFloat(s)).filter(Number.isFinite) : [];
  }
}

/** Runway lengths from the config, the breakpoint and V. Writes --runway-px. */
function layout() {
  if (probe) V = probe.offsetHeight || innerHeight;
  if (header) headerH = header.offsetHeight || headerH;
  const sm = smMQ.matches, reduced = motion.reduced;
  for (const it of items) {
    const c = it.cfg;
    const holdSvh = sm && c.holdSm != null ? c.holdSm : c.hold;
    const exitSvh = sm && c.exitSm != null ? c.exitSm : c.exit;
    it.holdPx = reduced ? 0 : Math.round(it.holdOverride != null ? it.holdOverride : (holdSvh * V) / 100);
    it.exitPx = reduced ? 0 : Math.round((exitSvh * V) / 100);
    it.flip = sm ? it.flipSm : it.flipLg;
    // The runway ends tailPx early: the body unpins at exit = 1 - tail and scrolls up while the exit finishes.
    it.tailPx = Math.round(tailOf(it) * it.exitPx);
    const run = it.holdPx + it.exitPx - it.tailPx;
    if (run !== it.runPx) {
      it.runPx = run;
      if (it.runway) it.runway.style.setProperty('--runway-px', run + 'px');
    }
    it.pub.holdPx = it.holdPx;
    it.pub.exitPx = it.exitPx;
    it.pub.tailPx = it.tailPx;
  }
  emit(on.layout, api);
  schedule();
}

function schedule() {
  if (queued || !started) return;
  queued = true;
  requestAnimationFrame(frame);
}

function sectionAt(docY) {
  if (!items.length) return null;
  for (const it of items) if (docY >= it.top && docY < it.bottom) return it;
  return docY < items[0].top ? items[0] : items[items.length - 1];
}

function visualMoodAt(docY, footerTop) {
  if (footerTop != null && docY >= footerTop) return 'deep';
  const it = sectionAt(docY);
  if (!it) return 'ink';
  if (motion.reduced || !it.exitPx) return it.mood;
  if (it.phase === 'post' || (it.phase === 'exit' && it.exit >= it.flip)) return items[it.index + 1]?.mood || 'deep';
  return it.mood;
}

function frame() {
  queued = false;
  const reduced = motion.reduced;
  // ---- reads ----
  const y = scrollY;
  for (const it of items) {
    const r = it.el.getBoundingClientRect();
    it.rTop = r.top;
    it.rH = r.height;
  }
  const footerTop = footer ? footer.getBoundingClientRect().top + y : null;
  const max = Math.max(0, html.scrollHeight - innerHeight);

  // ---- compute ----
  for (const it of items) {
    const top = it.rTop, yy = -top;
    it.top = top + y;
    it.bottom = it.top + it.rH;
    const H = it.H || V;
    const pinStart = Math.max(0, H - V);
    let enter, hold, exit, phase;
    if (reduced) { enter = 1; hold = 1; exit = 0; phase = 'post'; }
    else {
      enter = clamp01((V - top) / (0.85 * V));
      hold = it.holdPx ? clamp01((yy - pinStart) / it.holdPx) : (yy >= pinStart ? 1 : 0);
      exit = it.exitPx ? clamp01((yy - pinStart - it.holdPx) / it.exitPx) : 0;
      phase = yy < pinStart ? 'pre'
        : yy < pinStart + it.holdPx ? 'hold'
        : yy < pinStart + it.holdPx + it.exitPx ? 'exit' : 'post';
    }
    it.enter = r4(enter); it.hold = r4(hold); it.exit = r4(exit); it.phase = phase;
    it.pinStart = pinStart;
    const p = it.pub;
    p.top = it.top; p.bottom = it.bottom; p.pinStart = pinStart; p.H = H;
    p.exitStart = it.top + pinStart + it.holdPx; p.exitEnd = p.exitStart + it.exitPx;
    p.enter = it.enter; p.hold = it.hold; p.exit = it.exit; p.phase = phase;
    parseOrigin(it);
  }

  // ---- writes ----
  const changed = [];
  for (const it of items) {
    const w = it.written, s = it.el.style;
    let dirty = false;
    if (w.enter !== it.enter) { s.setProperty('--enter', it.enter.toFixed(4)); w.enter = it.enter; dirty = true; }
    if (w.hold !== it.hold) { s.setProperty('--hold', it.hold.toFixed(4)); w.hold = it.hold; dirty = true; }
    if (w.exit !== it.exit) { s.setProperty('--exit', it.exit.toFixed(4)); w.exit = it.exit; dirty = true; }
    if (w.phase !== it.phase) { it.el.setAttribute('data-phase', it.phase); w.phase = it.phase; dirty = true; }
    if (w.V !== V) { w.V = V; dirty = true; }
    if (dirty && it.cbs.size) changed.push(it);
  }

  // ---- callbacks ----
  for (const it of changed) {
    const st = snapshot(it);
    for (const cb of [...it.cbs]) {
      try { cb(st); } catch (e) { console.info(`[passgui] scene "${it.id}" callback failed:`, e); }
    }
  }

  scrollInfo = { y, V, max, progress: max ? clamp01(y / max) : 0 };
  emit(on.scroll, scrollInfo);

  const c = sectionAt(y + V / 2);
  if (c && c !== cur) { cur = c; emit(on.current, current()); }
  const hy = y + headerH / 2;
  const m = visualMoodAt(hy, footerTop);
  if (m !== curMood || firstFrame) { curMood = m; emit(on.mood, m); }
  // html[data-seam]: the section under the header is deep in its exit, where the surface under the header
  // strip can differ from the header's theme; base.css makes the header opaque then.
  const h = !reduced && (footerTop == null || hy < footerTop) ? sectionAt(hy) : null;
  const seam = !!h && h.phase === 'exit' && h.exit >= SEAM_FROM;
  if (seam !== curSeam) { curSeam = seam; if (seam) html.setAttribute('data-seam', ''); else html.removeAttribute('data-seam'); }
  firstFrame = false;
}

function snapshot(it) {
  return { enter: it.enter, hold: it.hold, exit: it.exit, phase: it.phase, V, el: it.el, index: it.index, id: it.id };
}

function onResize() { layout(); }

// ---- keyboard focus (spec §9.4) ----------------------------------------------------------------
// The browser's own focus scroll doesn't know about sticky bodies: it overshoots into exits, where the
// content is covered, cut away or faded. For a control inside a pinned scene this returns the scroll y
// (closest to the current one) at which it sits between the header and the viewport bottom with its
// section before the exit, or null if it is visible already.
function focusTarget(el) {
  const sec = el.closest?.('section.scene');
  const it = sec && byEl.get(sec);
  if (!it || !it.body || !it.body.contains(el) || el.closest('.scene__exit')) return null;
  const er = el.getBoundingClientRect();
  if (!er.width && !er.height) return null;
  const y = scrollY;
  const band = headerH + FOCUS_GAP;
  const T = sec.getBoundingClientRect().top + y;            // the section box is never sticky
  const P = Math.max(0, (it.H || V) - V);                    // pinned from T + P
  const E = T + P + it.holdPx;                               // exit = 0 up to here
  const exiting = it.exitPx > 0 && y > E - 0.5;
  if (!exiting && er.top >= band - 1 && er.bottom <= V + 1) return null;
  const ey = er.top - it.body.getBoundingClientRect().top;  // offset inside the body (unaffected by sticky)
  const eh = Math.min(er.height, V - band);
  let lo, hi;
  if (ey - P >= band) { lo = T + P; hi = E - 1; }            // visible while pinned: land pinned, enter = 1
  else { lo = T + ey + eh - V; hi = Math.min(T + ey - band, E - 1); }   // upper part: only before the pin
  const target = Math.round(lo > hi ? hi : Math.min(hi, Math.max(lo, y)));
  return Math.abs(target - y) >= 2 ? Math.max(0, target) : null;
}

function guardFocus(e) {
  if (motion.reduced || !started) return;
  const el = e.target;
  if (!el || el.nodeType !== 1) return;
  let kb = true;
  try { kb = el.matches(':focus-visible'); } catch { /* old engines: treat as keyboard */ }
  if (!kb) return;
  const fix = () => {
    if (document.activeElement !== el) return;
    const y = focusTarget(el);
    if (y != null) scrollTo({ top: y, behavior: 'instant' });   // html is scroll-behavior:smooth
  };
  // Now, before the browser's focus scroll (it then finds the control visible and leaves it), and again
  // two frames later, once sections have re-rendered for the new position (exit transforms gone).
  fix();
  requestAnimationFrame(() => requestAnimationFrame(fix));
}

/** Builds the scene list and starts listening. Called once by main.js. */
function init(root = document) {
  if (started) return api;
  probe = document.querySelector('.vh-probe');
  if (!probe) {
    probe = document.createElement('div');
    probe.className = 'vh-probe';
    probe.setAttribute('aria-hidden', 'true');
    document.body.append(probe);
  }
  footer = document.querySelector('.site-footer');
  header = document.querySelector('.site-header');
  const sections = [...root.querySelectorAll('.scene')].filter((el) => el.tagName === 'SECTION');
  sections.forEach((el, index) => {
    const body = el.querySelector(':scope > .scene__body');
    const runway = el.querySelector(':scope > .scene__runway');
    const pub = { el, id: el.id, index, mood: el.dataset.mood || 'ink', shape: el.dataset.shaderShape || 'noise', origin: [],
      top: 0, bottom: 0, exitStart: 0, exitEnd: 0, pinStart: 0, H: 0, holdPx: 0, exitPx: 0,
      enter: 0, hold: 0, exit: 0, phase: 'pre' };
    const it = { el, id: el.id, index, mood: pub.mood, body, runway, pub, cbs: new Set(), written: {},
      holdOverride: null, runPx: -1, H: body ? body.offsetHeight : 0, originRaw: null, cfg: null, flip: DEFAULT_FLIP,
      enter: 0, hold: 0, exit: 0, phase: 'pre', top: 0, bottom: 0, holdPx: 0, exitPx: 0 };
    readConfig(it);
    parseOrigin(it);
    if (body) { body.style.setProperty('--body-h', it.H + 'px'); byBody.set(body, it); }
    items.push(it);
    byEl.set(el, it);
  });

  if ('ResizeObserver' in window) {
    ro = new ResizeObserver((entries) => {
      let any = false;
      for (const e of entries) {
        const it = byBody.get(e.target);
        if (!it) continue;
        const h = e.borderBoxSize?.[0]?.blockSize ?? e.target.offsetHeight;
        if (Math.abs(h - it.H) > 0.5) {
          it.H = h;
          e.target.style.setProperty('--body-h', h.toFixed(1) + 'px');
          any = true;
        }
      }
      if (any) schedule();
    });
    for (const b of byBody.keys()) ro.observe(b);
  }

  // data-near on sections within about a viewport: base.css pauses .ambient loops everywhere else.
  if ('IntersectionObserver' in window) {
    const nio = new IntersectionObserver((entries) => {
      for (const en of entries) en.target.toggleAttribute('data-near', en.isIntersecting);
    }, { rootMargin: '100% 0px' });
    for (const it of items) nio.observe(it.el);
  } else {
    for (const it of items) it.el.setAttribute('data-near', '');
  }

  started = true;
  document.addEventListener('focusin', guardFocus, true);
  addEventListener('scroll', schedule, { passive: true });
  addEventListener('resize', onResize, { passive: true });
  smMQ.addEventListener?.('change', layout);
  motion.on('change', layout);
  document.fonts?.ready?.then(schedule);
  layout();
  frame();   // synchronous first pass: every section has data-phase before modules init
  return api;
}

/** observe(sectionEl, cb) → unsubscribe. cb({enter, hold, exit, phase, V, el, index, id}) now and on every change. */
function observe(el, cb) {
  const it = byEl.get(el);
  if (!it || typeof cb !== 'function') return () => {};
  it.cbs.add(cb);
  if (started) { try { cb(snapshot(it)); } catch (e) { console.info(`[passgui] scene "${it.id}" callback failed:`, e); } }
  return () => it.cbs.delete(cb);
}

/** Sets a section's hold in px (e.g. the horizontal journey), or null to go back to --hold-svh. */
function setHoldPx(el, px) {
  const it = byEl.get(el);
  if (!it) return;
  const v = px == null || !Number.isFinite(+px) ? null : Math.max(0, +px);
  if (v === it.holdOverride) return;
  it.holdOverride = v;
  layout();
}

/** { index, el, mood, id } of the section containing scrollY + V/2. */
function current() {
  const it = cur || items[0];
  return it ? { index: it.index, el: it.el, mood: it.mood, id: it.id } : { index: -1, el: null, mood: 'ink', id: null };
}

/** Doc-space ranges and live values per section, in order (read-only; same objects each call). */
function list() {
  for (const it of items) parseOrigin(it);
  return items.map((it) => it.pub);
}

/** subscribe: 'current' (section index changed) | 'mood' (header mood changed: a mood name or 'deep')
 *  | 'scroll' ({y, V, max, progress} every frame) | 'layout'. Returns an unsubscribe function. */
function subscribe(evt, cb) {
  const set = on[evt];
  if (!set || typeof cb !== 'function') return () => {};
  set.add(cb);
  return () => set.delete(cb);
}

/** Re-reads every section's --hold/--exit config (call after changing them) and relayouts. */
function refresh() {
  for (const it of items) readConfig(it);
  layout();
}

export const scenes = {
  init, observe, setHoldPx, current, list, refresh,
  on: subscribe,
  off(evt, cb) { on[evt]?.delete(cb); },
  /** Live state of one section (same object list() returns). */
  state(el) { return byEl.get(el)?.pub || null; },
  /** The mood the header is showing: a section mood or 'deep' (footer). */
  mood() { return curMood; },
  /** {y, V, max, progress} from the last frame. */
  scroll() { return scrollInfo; },
  get V() { return V; },
  get ready() { return started; },
  /** Forces a frame (e.g. after a layout change the observers can't see). */
  update: schedule,
};
const api = scenes;
export default scenes;

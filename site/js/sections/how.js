// how: "The Walk" (spec §7.3). Owner: how.
// journey (pinned, ≥768×560, motion OK): the hold is set in px (scenes.setHoldPx) and the track's
//   position is a pure function of --hold: four stations with a short dwell at each, eased between.
//   Pip stands on the rail at 18% and walks while the track moves.
// row (narrow/short screens): a native swipe row with step dots; Pip walks while it scrolls.
// static (reduced motion; no JS has no module at all): a list, the pictures at their final frame.
// exit (journey + row): 24 confetti bits burst from step 4's check, then 8×5 (4×7) split-flap paper
//   tiles flip down from the check outwards. Everything is a pure function of --exit.
import { renderArt } from '../art.js';

const JOURNEY_Q = '(min-width: 768px) and (min-height: 560px)';
const SM_Q = '(max-width: 767.98px)';
const DWELL = 0.14;           // half-width of each station's rest, in stations
const HOLD_PER_PX = 1;        // scroll px per px of travel
const PAR = 48;               // art parallax per station (px)
const CHECK = [120 / 240, 112 / 240];   // the done check's centre in its picture

const clamp = (v, a = 0, b = 1) => (v < a ? a : v > b ? b : v);
const easeSine = (x) => (1 - Math.cos(Math.PI * x)) / 2;
function rng(seed) {   // mulberry32: same confetti and tile order on every visit
  return () => {
    seed |= 0; seed = (seed + 0x6d2b79f5) | 0;
    let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

export async function init(section, ctx) {
  const { scenes, motion } = ctx;
  const $ = (s) => section.querySelector(s);
  const $$ = (s) => [...section.querySelectorAll(s)];
  const stage = $('.how__stage'), view = $('.how__view'), track = $('.how__track'), ticksEl = $('.how__ticks');
  const panels = $$('.how__panel'), steps = $$('.how__step'), ticks = $$('.how__tick');
  const exitEl = $('.scene__exit'), tilesEl = $('.how__tiles'), confEl = $('.how__confetti');
  const journeyMQ = matchMedia(JOURNEY_Q), smMQ = matchMedia(SM_Q);

  let mode = '', S = 0, holdPx = 0;
  let st = { enter: 0, hold: 0, exit: 0, phase: 'pre' };
  let p = 0, lastP = -1, tx = 0, rowX = 0, lastRowLeft = 0, curStep = -1;
  let pip = null, appeared = false, turnArmed = true, hopArmed = true, lastExit = 0;
  let walking = false, walkTimer = 0, facing = 'right';
  let tiles = [], tileCols = 0, tileRows = 0;
  const tileRand = (() => { const r = rng(0x5ca1ab1e); return Array.from({ length: 64 }, r); })();

  // ---- the pictures ------------------------------------------------------------------------------
  const arts = panels.map((panel) => {
    const box = panel.querySelector('.how__art');
    box.innerHTML = renderArt(panel.dataset.art);
    const svg = box.firstElementChild;
    const a = { panel, box, svg, poster: parseFloat(svg.dataset.poster) || 3, ratio: 0, armed: true };
    still() ? poster(a) : reset(a);
    return a;
  });
  function still() { return motion.still; }
  function smil(a, fn) { try { fn(a.svg); } catch { /* not rendered yet */ } }
  function poster(a) { smil(a, (s) => { s.pauseAnimations(); s.setCurrentTime(a.poster); }); }
  function reset(a) { smil(a, (s) => { s.pauseAnimations(); s.setCurrentTime(0); }); a.armed = true; }
  function play(a) { a.armed = false; smil(a, (s) => { s.setCurrentTime(0); s.unpauseAnimations(); }); }
  // An intro plays when its picture is mostly in view (the stage clips the journey, the row clips
  // the swipe row), once per crossing; fully out of view re-arms it and stops its loops.
  const byBox = new Map(arts.map((a) => [a.box, a]));
  const io = new IntersectionObserver((entries) => {
    for (const e of entries) {
      const a = byBox.get(e.target);
      a.ratio = e.isIntersecting ? e.intersectionRatio : 0;
      if (still()) continue;
      if (a.ratio === 0) reset(a);
      else if (a.ratio >= 0.5 && a.armed) play(a);
    }
  }, { threshold: [0, 0.5] });
  arts.forEach((a) => io.observe(a.box));

  syncRowA11y();   // reads the media queries only, so it need not wait for Pip

  // ---- Pip -------------------------------------------------------------------------------------------
  const pipBox = $('.how__pip');
  const pipSize = () => parseFloat(getComputedStyle(section).getPropertyValue('--pipw')) || 120;
  try {
    const c = await ctx.chars.mount(pipBox, 'pip', { size: pipSize(), pose: 'idle', track: false, hidden: true });
    if (c && c.el) pip = c;
  } catch (e) { console.info('[passgui] how: Pip unavailable', e); }

  function walk(dir) {
    if (!pip) return;
    if (dir !== facing) { facing = dir; pip.face(dir); }
    if (!walking && !still()) { walking = true; pip.pose('walk'); pip.lookAt(null); }
    clearTimeout(walkTimer);
    walkTimer = setTimeout(rest, 160);
  }
  function rest() {
    walking = false;
    if (!pip) return;
    pip.pose('idle');
    const k = mode === 'journey' ? Math.round(p) : mode === 'row' ? Math.round(rowX) : -1;
    const atStation = mode !== 'journey' || Math.abs(p - k) < 0.02;
    if (k >= 0 && atStation) {
      if (facing !== 'right') { facing = 'right'; pip.face('right'); }
      const r = arts[k].box.getBoundingClientRect();
      if (r.right > 0 && r.left < innerWidth) pip.lookAt(r.left + r.width / 2, r.top + r.height * 0.45);
      else pip.lookAt(null);
    } else pip.lookAt(null);
  }
  function arrive(k) {   // the key turn at step 4, once per visit
    if (!pip) return;
    if (k >= 3 && turnArmed) { turnArmed = false; pip.play('turn').then(() => { if (!turnArmed) pip.expression('grin'); }); }
    else if (k < 2 && !turnArmed) { turnArmed = true; pip.expression('happy'); }
  }

  // ---- journey: the track as a function of --hold ----------------------------------------------------
  function stationsAt(h) {
    const u = h * (3 + 2 * DWELL) - DWELL;
    let v = 0;
    for (let k = 0; k < 3; k++) v += easeSine(clamp((u - k - DWELL) / (1 - 2 * DWELL)));
    return v;
  }
  function holdFor(k) { return clamp((k + DWELL) / (3 + 2 * DWELL), 0.07, 0.97); }

  function renderJourney() {
    p = stationsAt(st.hold);
    if (Math.abs(p - lastP) < 1e-4 && tx === p * S) return;
    const moved = lastP >= 0 && Math.abs(p - lastP) > 1e-4 ? Math.sign(p - lastP) : 0;
    lastP = p;
    tx = p * S;
    const tf = `translate3d(${(-tx).toFixed(2)}px,0,0)`;
    track.style.transform = tf;
    ticksEl.style.transform = tf;
    panels.forEach((el, k) => {
      const d = p - k;
      const vis = d > 0 ? clamp(1 - d * 1.45) : 1 - clamp((-d - 0.3) / 0.6) * 0.85;
      el.style.setProperty('--vis', vis.toFixed(3));
      el.style.setProperty('--par', (d * PAR).toFixed(1) + 'px');
    });
    ticks.forEach((el, k) => el.classList.toggle('is-on', p >= k - 0.02));
    renderSteps(p);
    if (moved) walk(moved > 0 ? 'right' : 'left');
    arrive(p >= 2.995 ? 3 : p < 2.5 ? 0 : 2);
  }
  function clearJourney() {
    track.style.transform = ticksEl.style.transform = '';
    panels.forEach((el) => { el.style.removeProperty('--vis'); el.style.removeProperty('--par'); });
    lastP = -1; tx = 0;
  }
  function measure() {
    if (mode !== 'journey') return;
    S = panels[1].offsetLeft - panels[0].offsetLeft;
    const V = scenes.V || innerHeight;
    holdPx = Math.round(Math.max(3 * S * HOLD_PER_PX, 2.2 * V));
    lastP = -1;
    requestAnimationFrame(() => { if (mode === 'journey') scenes.setHoldPx(section, holdPx); });
  }

  // ---- step dots ---------------------------------------------------------------------------------------
  function renderSteps(x) {
    steps.forEach((b, k) => {
      b.style.setProperty('--w', (6 + 22 * clamp(1 - Math.abs(x - k))).toFixed(1) + 'px');
      b.classList.toggle('is-past', x >= k - 0.5);
    });
    const k = Math.round(x);
    if (k !== curStep) {
      curStep = k;
      steps.forEach((b, i) => (i === k ? b.setAttribute('aria-current', 'step') : b.removeAttribute('aria-current')));
    }
  }
  steps.forEach((b) => b.addEventListener('click', () => {
    const k = +b.dataset.step;
    const smooth = motion.reduced ? 'instant' : 'smooth';
    if (mode === 'journey') {
      const s = scenes.state(section);
      if (s) scrollTo({ top: Math.round(s.top + s.pinStart + holdFor(k) * s.holdPx), behavior: smooth });
    } else if (mode === 'row') {
      view.scrollTo({ left: panels[k].offsetLeft - panels[0].offsetLeft, behavior: smooth });
    }
  }));

  // ---- row: native swipe ---------------------------------------------------------------------------------
  function onRowScroll() {
    if (mode !== 'row') return;
    const step = panels[1].offsetLeft - panels[0].offsetLeft || 1;
    const left = view.scrollLeft;
    rowX = clamp(left / step, 0, 3);
    renderSteps(rowX);
    if (Math.abs(left - lastRowLeft) > 0.5) walk(left > lastRowLeft ? 'right' : 'left');
    lastRowLeft = left;
    arrive(rowX > 2.9 ? 3 : rowX < 2 ? 0 : 2);
  }
  view.addEventListener('scroll', onRowScroll, { passive: true });
  // The row scrolls, so it takes keyboard focus (arrow keys then swipe it) as a named region.
  function syncRowA11y() {
    if (!motion.reduced && !journeyMQ.matches) {
      view.tabIndex = 0;
      view.setAttribute('role', 'region');
      view.setAttribute('aria-label', ctx.t('how.steps_label'));
    } else if (view.hasAttribute('role')) {
      for (const a of ['tabindex', 'role', 'aria-label']) view.removeAttribute(a);
    }
  }

  // ---- exit: tiles + confetti ------------------------------------------------------------------------------
  function buildTiles() {
    const sm = smMQ.matches, cols = sm ? 4 : 8, rows = sm ? 7 : 5;
    if (cols === tileCols && rows === tileRows) return;
    tileCols = cols; tileRows = rows;
    tilesEl.style.setProperty('--cols', cols);
    tilesEl.style.setProperty('--rows', rows);
    tilesEl.replaceChildren(...Array.from({ length: cols * rows }, () => {
      const s = document.createElement('span');
      s.className = 'how__tile';
      return s;
    }));
    tiles = [...tilesEl.children];
  }
  const bits = (() => {
    const r = rng(0xc0ffee), out = [];
    for (let i = 0; i < 24; i++) {
      const a = (-170 + 160 * (i / 23)) * (Math.PI / 180) + (r() - 0.5) * 0.25;
      const v = 230 + r() * 330;
      const el = document.createElement('i');
      const kind = r(), dot = r() < 0.35;
      el.className = 'how__bit' + (kind < 0.42 ? ' is-ok' : kind < 0.62 ? ' is-hi' : '') + (dot ? ' is-dot' : '');
      const w = dot ? 6 + r() * 4 : 8 + r() * 6, h = dot ? w : 4 + r() * 4;
      out.push({ el, vx: Math.cos(a) * v * 0.95, vy: Math.sin(a) * v - 130 - r() * 170, g: 380 + r() * 180, rot: (r() - 0.5) * 1300, f: dot ? 0 : 500 + r() * 900, w, h });
      confEl.append(el);
    }
    return out;
  })();
  function layoutExit() {
    const W = exitEl.clientWidth, H = exitEl.clientHeight;
    if (!W || !H) return;
    // Burst origin: step 4's check where it will be at the end of the hold (journey), or where it
    // is now if it is on screen (row), else Pip.
    const er = exitEl.getBoundingClientRect();
    const ar = arts[3].box.getBoundingClientRect();
    let ox, oy;
    if (mode === 'journey') {
      const shift = (tx - 3 * S) - (p - 3) * PAR;
      ox = ar.left + ar.width * CHECK[0] + shift - er.left;
      oy = ar.top + ar.height * CHECK[1] - er.top;
    } else if (ar.width && ar.left >= -ar.width * 0.3 && ar.right <= innerWidth + ar.width * 0.3) {
      ox = ar.left + ar.width * CHECK[0] - er.left;
      oy = ar.top + ar.height * CHECK[1] - er.top;
    } else {
      const f = pip?.el ? pip.faceCenter() : { x: W * 0.3, y: er.top + H * 0.7 };
      ox = f.x - er.left; oy = f.y - er.top;
    }
    ox = clamp(ox, 0, W); oy = clamp(oy, 0, H);
    confEl.style.setProperty('--ox', ox.toFixed(1) + 'px');
    confEl.style.setProperty('--oy', oy.toFixed(1) + 'px');
    const k = clamp(W / 1440, 0.6, 1);
    for (const b of bits) {
      const s = b.el.style;
      s.setProperty('--vx', (b.vx * k).toFixed(1) + 'px');
      s.setProperty('--vy', (b.vy * k).toFixed(1) + 'px');
      s.setProperty('--g', (b.g * k).toFixed(1) + 'px');
      s.setProperty('--r', b.rot.toFixed(0) + 'deg');
      s.setProperty('--f', b.f.toFixed(0) + 'deg');
      s.setProperty('--w', b.w.toFixed(1) + 'px');
      s.setProperty('--h', b.h.toFixed(1) + 'px');
    }
    // Tiles: flip order by distance from the check (70%) plus noise (30%); the grain is anchored at
    // the overlay's bottom-left corner, which is where the next section's paper (and grain) starts.
    const tw = W / tileCols, th = H / tileRows;
    const far = Math.max(Math.hypot(ox, oy), Math.hypot(W - ox, oy), Math.hypot(ox, H - oy), Math.hypot(W - ox, H - oy)) || 1;
    tiles.forEach((tile, i) => {
      const c = i % tileCols, r = (i / tileCols) | 0;
      const dn = Math.min(1, Math.hypot((c + 0.5) * tw - ox, (r + 0.5) * th - oy) / far);
      const s = tile.style;
      s.setProperty('--d', (0.6 * (0.7 * dn + 0.3 * tileRand[i])).toFixed(3));
      s.setProperty('--bx', (-c * tw).toFixed(1) + 'px');
      s.setProperty('--by', (H - r * th).toFixed(1) + 'px');
    });
  }
  function renderExit() {
    const e = st.exit;
    if (e > 0 && lastExit === 0) layoutExit();
    if (e >= 0.03 && hopArmed) { hopArmed = false; pip?.play('hop'); }
    else if (e === 0) hopArmed = true;
    lastExit = e;
  }

  // Pip pops onto the rail as it draws under him (journey), or as the section comes in; scrolling back
  // past the start of the rail hides him again (a little hysteresis so he does not flicker).
  function syncPip() {
    if (!pip) return;
    const late = st.phase === 'exit' || st.phase === 'post';
    const want = mode === 'journey' ? st.hold >= 0.015 || late : st.enter > 0.45;
    const gone = mode === 'journey' && !late && (st.phase === 'pre' || st.hold < 0.006);
    if (want && !appeared) { appeared = true; pip.play('appear').then(() => rest()); }
    else if (appeared && gone) { appeared = false; pip.el.classList.add('is-hidden'); }
  }

  // ---- modes -------------------------------------------------------------------------------------------------
  function applyMode() {
    const m = motion.reduced ? 'static' : journeyMQ.matches ? 'journey' : 'row';
    buildTiles();
    syncRowA11y();
    if (m !== mode) {
      mode = m;
      section.dataset.howMode = m;
      if (m === 'journey') measure();
      else { scenes.setHoldPx(section, 0); clearJourney(); }
      curStep = -1;
      if (m === 'row') { lastRowLeft = view.scrollLeft; onRowScroll(); }
      if (pip?.el) { const z = pipSize(); pip.el.setAttribute('width', z); pip.el.setAttribute('height', z); }
    }
    if (mode === 'journey') renderJourney();
    layoutExit();
    syncPip();
  }
  function onMotion() {
    for (const a of arts) {
      if (still()) poster(a);
      else if (a.ratio >= 0.5) { a.armed = false; smil(a, (s) => s.unpauseAnimations()); }
      else reset(a);
    }
    if (still() && walking) { clearTimeout(walkTimer); rest(); }
    applyMode();
  }
  journeyMQ.addEventListener?.('change', applyMode);
  smMQ.addEventListener?.('change', applyMode);
  motion.on('change', onMotion);
  document.addEventListener('langchange', () => { syncRowA11y(); requestAnimationFrame(layoutExit); });
  let roQueued = false;
  new ResizeObserver(() => {
    if (roQueued) return;
    roQueued = true;
    requestAnimationFrame(() => { roQueued = false; measure(); layoutExit(); });
  }).observe(stage);

  // ---- scroll ---------------------------------------------------------------------------------------------------
  applyMode();
  scenes.observe(section, (s) => {
    st = s;
    if (mode === 'journey') renderJourney();
    renderExit();
    syncPip();
  });
}

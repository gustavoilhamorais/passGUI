// built-on: "The Constellation" (spec §7.8).
// Five tools, drawn as everyday objects, orbit the passGUI tile on three tilted orbits.
//  - enter: orbits draw in, the tile's key turns home (-28° → 5° → 0°), nodes slide onto their orbits;
//  - hold: the constellation turns 25° and a brass spoke connects each tool to the tile, one by one;
//  - ambient: nodes drift 1 revolution / 160 s (paused on hover/focus, under Pause and reduced motion);
//  - exit: nodes fly inward and fade; the outer orbit (a 12-segment cubic path) morphs into a speech
//    bubble with the same command list, fills with paper + grain and grows to cover the viewport.
// Everything scroll-driven is a pure function of the engine's enter/hold/exit.

const DEG = Math.PI / 180;
const RX = [220, 320, 420];          // orbit radii, design units (stage = 960 x 520)
const KY = 0.42;                     // ry = 0.42 rx
const TILT = 12 * DEG;
const CT = Math.cos(TILT), ST = Math.sin(TILT);
const SPIN = 25 * DEG;               // extra turn over the hold
const ARRIVE = 38 * DEG;             // how far a node slides along its orbit while it appears
const NODE_W = (2 * Math.PI) / 160;  // ambient: 1 revolution per 160 s
const KAPPA = 0.5522847;             // cubic Bézier quarter-ellipse constant
const STAGE_W = 960;
const NPTS = 37;                     // M + 12 cubic segments (shared by orbit and bubble)

/** Point on orbit o at parametric angle phi (math convention), tilted -12°. y grows downwards. */
function orbit(o, phi) {
  const rx = RX[o], ry = rx * KY;
  const c = Math.cos(phi), s = Math.sin(phi);
  const x = rx * c, y = -ry * s;
  return { x: x * CT + y * ST, y: -x * ST + y * CT, sn: s };
}

const lerp2 = (a, b, k) => [a[0] + (b[0] - a[0]) * k, a[1] + (b[1] - a[1]) * k];
const line = (a, b) => [lerp2(a, b, 1 / 3), lerp2(a, b, 2 / 3), b];

/** The orbit as the 37-point command list: corners are the quarter arcs, edges and tail collapse. */
function ellipsePts(rx, ry) {
  const kx = rx * KAPPA, ky = ry * KAPPA;
  const T = [0, -ry], R = [rx, 0], B = [0, ry], L = [-rx, 0];
  return [T,
    T, T, T,                      // 1 top edge (right half)
    [kx, -ry], [rx, -ky], R,      // 2 top-right corner
    R, R, R,                      // 3 right edge
    [rx, ky], [kx, ry], B,        // 4 bottom-right corner
    B, B, B,                      // 5 bottom edge (right part)
    B, B, B,                      // 6 tail, way down
    B, B, B,                      // 7 tail, way back
    B, B, B,                      // 8 bottom edge (left part)
    [-kx, ry], [-rx, ky], L,      // 9 bottom-left corner
    L, L, L,                      // 10 left edge
    [-rx, -ky], [-kx, -ry], T,    // 11 top-left corner
    T, T, T];                     // 12 top edge (left half)
}

/** A rounded-rectangle speech bubble (tail at the bottom left), same command list. */
function bubblePts(w, h, r) {
  const a = w / 2, b = h / 2, kr = r * KAPPA;
  const P0 = [0, -b];
  const t1 = [-a + 0.31 * w, b], tip = [-a + 0.085 * w, b + 0.21 * h], t3 = [-a + 0.175 * w, b];
  return [P0,
    ...line(P0, [a - r, -b]),
    [a - r + kr, -b], [a, -b + r - kr], [a, -b + r],
    ...line([a, -b + r], [a, b - r]),
    [a, b - r + kr], [a - r + kr, b], [a - r, b],
    ...line([a - r, b], t1),
    [t1[0] - 0.035 * w, b + 0.06 * h], [tip[0] + 0.075 * w, b + 0.15 * h], tip,
    [tip[0] + 0.04 * w, b + 0.11 * h], [t3[0] - 0.004 * w, b + 0.05 * h], t3,
    ...line(t3, [-a + r, b]),
    [-a + r - kr, b], [-a, b - r + kr], [-a, b - r],
    ...line([-a, b - r], [-a, -b + r]),
    [-a, -b + r - kr], [-a + r - kr, -b], [-a + r, -b],
    ...line([-a + r, -b], P0)];
}

/** Scale at which the rounded bubble (centred) just covers the whole viewport, plus ~6 px at the
 *  corners, so the paper is complete when the cover ends and not before (no blank paper before faq). */
function coverScale(W, V, bw, bh, r) {
  let s = Math.max(W / bw, V / bh);
  for (let i = 0; i < 400; i++) {
    const R = r * s, dx = W / 2 - (bw / 2 * s - R), dy = V / 2 - (bh / 2 * s - R);
    if (dx <= 0 || dy <= 0 || Math.hypot(dx, dy) <= R) break;
    s *= 1.002;
  }
  return s * (1 + 12 / Math.min(bw * s, bh * s));
}
/** Ease for the last growth: starts gently, ends at full speed (slope 1), so the bubble is still
 *  visibly growing until it covers, instead of creeping over the last corners. */
const easeInLin = (x) => x * x * (2 - x);

export function init(section, ctx) {
  const { scenes, motion, ui } = ctx;
  const seg = ui.seg, ease = ui.ease, lerp = ui.lerp;
  const $ = (s, r = section) => r.querySelector(s);
  const $$ = (s, r = section) => [...r.querySelectorAll(s)];

  const body = $('.scene__body');
  const stage = $('.built__stage');
  const exitEl = $('.scene__exit');
  if (!body || !stage || !exitEl) return;
  const ring3 = $('.built__ring--3');
  const tile = $('.built__tile');
  const pulse = $('.built__pulse');
  const morphSvg = $('.built__morph');
  const bubble = $('.built__bubble');
  const rim = $('.built__rim');
  const outline = $('.built__outline');
  const pattern = $('#built-paper');
  const typing = $('.built__typing');
  const spokes = $$('.built__spoke');
  const tips = $$('.built__tip');
  const spokeStatic = spokes.map((l) => [l.getAttribute('x2'), l.getAttribute('y2')]);

  const nodes = $$('.built__node').map((el, i) => ({
    el, i, btn: $('.built__btn', el), card: $('.built__card', el),
    orbit: +el.dataset.orbit || 0, base: (+el.dataset.angle || 0) * DEG,
    x: 0, y: 0, up: el.classList.contains('is-up'), front: null, lit: el.classList.contains('is-lit'),
    f: { hover: false, focus: false, pinned: false, suppress: false }, timer: 0,
  }));
  const sats = $$('.built__sat').map((el) => ({
    el, orbit: +el.dataset.orbit || 0, base: (+el.dataset.angle || 0) * DEG,
    w: (2 * Math.PI) / (+el.dataset.period || 60),
  }));

  const mqDesk = matchMedia('(min-width: 768px)');
  let desk = mqDesk.matches;
  let st = { enter: 1, hold: 1, exit: 0, phase: 'post', V: scenes.V || innerHeight };
  let amb = 0, raf = 0, last = 0, visible = false, open = null, geo = null, morphOn = null, leaving = null;

  section.classList.add('is-live');

  // ---- the one-liner's first sentence is its title ("The lock.") --------------------------------
  function wrapLedes() {
    for (const p of $$('.built__line')) {
      if (p.querySelector('.built__lede')) continue;
      const txt = p.textContent.trim();
      const cut = txt.indexOf('. ');
      if (cut < 0) continue;
      const lede = document.createElement('span');
      lede.className = 'built__lede';
      lede.textContent = txt.slice(0, cut + 1);
      p.replaceChildren(lede, document.createTextNode(' ' + txt.slice(cut + 2)));
    }
  }
  wrapLedes();

  // ---- nodes, spokes, satellites -----------------------------------------------------------------
  function place() {
    if (!desk) return;
    const { enter, hold, exit } = st;
    const k = geo ? geo.k : stage.clientWidth / STAGE_W;
    const spin = hold * SPIN + amb * NODE_W;
    const fly = ease.inOut(seg(exit, 0.02, 0.38));
    const keep = 1 - fly;
    const stay = 1 - seg(exit, 0.06, 0.24);
    for (const n of nodes) {
      const a = seg(enter, 0.62 + 0.05 * n.i, 0.8 + 0.05 * n.i);
      const ae = ease.outCubic(a);
      const p = orbit(n.orbit, n.base + spin - (1 - ae) * ARRIVE);
      n.x = p.x; n.y = p.y;
      const s = n.el.style;
      s.transform = `translate3d(${(p.x * keep * k).toFixed(2)}px,${(p.y * keep * k).toFixed(2)}px,0)`;
      s.opacity = (ae * stay).toFixed(3);
      const ds = (0.5 + 0.5 * ease.outBack(a)) * (0.9 + 0.05 * (1 - p.sn)) * (1 - 0.4 * fly);
      s.setProperty('--ds', ds.toFixed(3));
      const up = p.y < -8 ? true : p.y > 8 ? false : n.up;
      if (up !== n.up) { n.up = up; n.el.classList.toggle('is-up', up); }
      const front = p.sn < 0;
      if (front !== n.front) { n.front = front; n.el.classList.toggle('is-front', front); }
      // spoke k is drawn over hold [.06 + .18k, .22 + .18k]; the node lights up when it arrives
      const sp = seg(hold, 0.06 + 0.18 * n.i, 0.22 + 0.18 * n.i);
      const lit = sp >= 1;
      if (lit !== n.lit) { n.lit = lit; n.el.classList.toggle('is-lit', lit); }
      const L = spokes[n.i], T = tips[n.i];
      const x2 = (p.x * keep * sp).toFixed(2), y2 = (p.y * keep * sp).toFixed(2);
      if (L) { L.setAttribute('x2', x2); L.setAttribute('y2', y2); }
      if (T) {
        const drawing = sp > 0 && sp < 1;
        T.style.opacity = drawing ? '1' : '0';
        if (drawing) { T.setAttribute('cx', x2); T.setAttribute('cy', y2); }
      }
    }
    for (const sat of sats) {
      const p = orbit(sat.orbit, sat.base + hold * SPIN + amb * sat.w);
      sat.el.style.transform = `translate3d(${(p.x * keep * k).toFixed(2)}px,${(p.y * keep * k).toFixed(2)}px,0)`;
      sat.el.style.opacity = (seg(enter, 0.78, 0.98) * stay).toFixed(3);
    }
  }

  function resetStatic() {
    for (const n of nodes) {
      n.el.style.transform = ''; n.el.style.opacity = ''; n.el.style.removeProperty('--ds');
    }
    spokes.forEach((l, i) => { l.setAttribute('x2', spokeStatic[i][0]); l.setAttribute('y2', spokeStatic[i][1]); });
    tips.forEach((tp) => { tp.style.opacity = '0'; });
    for (const sat of sats) { sat.el.style.transform = ''; sat.el.style.opacity = ''; }
  }

  // ---- the tile: key turn and splash ring, scrubbed by enter -------------------------------------
  function tileFx(enter) {
    if (!tile) return;
    const q = seg(enter, 0.6, 1);
    const a = q < 0.75 ? lerp(-28, 5, ease.outCubic(q / 0.75)) : lerp(5, 0, ease.inOut((q - 0.75) / 0.25));
    tile.style.setProperty('--turn', a.toFixed(2) + 'deg');
    if (pulse) {
      const p = seg(enter, 0.86, 1);
      pulse.style.opacity = p > 0 && p < 1 ? (0.75 * (1 - p)).toFixed(3) : '0';
      pulse.style.transform = `scale(${(1 + 0.75 * ease.outCubic(p)).toFixed(3)})`;
    }
  }

  // ---- exit geometry (read on layout only) -------------------------------------------------------
  function measure() {
    desk = mqDesk.matches;
    const V = st.V || scenes.V || innerHeight;
    const W = exitEl.clientWidth || document.documentElement.clientWidth;
    const H = body.offsetHeight;
    let k = 1, ex = W / 2, ey = V / 2, handoff = false, sw = 1.5, dash = 9;
    const sr = stage.getBoundingClientRect(), br = body.getBoundingClientRect();
    if (sr.width > 0) {
      k = sr.width / STAGE_W;
      // the overlay is the bottom 100svh of the body, which is pinned during the exit
      ex = sr.left - br.left + sr.width / 2;
      ey = sr.top - br.top + sr.height / 2 + (V - H);
      // hand off whenever a good part of the outer orbit is on screen (on phones it sits near the top)
      const ry = RX[2] * KY * k;
      handoff = ey + ry > V * 0.12 && ey - ry < V * 0.88 && ex > 0 && ex < W;
    }
    if (ring3) {
      // match the drawn orbit's stroke and dashes (thicker on phones), in px
      const cs = getComputedStyle(ring3);
      sw = parseFloat(cs.strokeWidth) || sw;
      dash = parseFloat(String(cs.strokeDasharray).split(/[\s,]+/)[1]) || dash;
    }
    section.classList.toggle('is-handoff', handoff);
    let rx, bw, bh, bx, by;
    if (handoff) {
      rx = RX[2] * k; bw = 720 * k; bh = 420 * k; bx = ex; by = lerp(ey, V / 2, desk ? 0.4 : 0.7);
    } else {
      // no visible orbit to hand off (a very short window): a fresh orbit fades in at the centre
      ex = W / 2; ey = V / 2; sw = 1.5; dash = 9;
      rx = Math.min(W * 0.44, 300);
      bw = Math.min(W - 40, desk ? 640 : 420); bh = bw * 0.6; bx = W / 2; by = V / 2;
    }
    const r = bw * 0.066;
    // the engine may unpin the body for the last part of the exit (its exit tail) and scroll it away
    // with the finished cover: the bubble then covers exactly when the body starts to move
    const ps = scenes.state ? scenes.state(section) : null;
    const tail = ps && ps.exitPx > 0 && ps.tailPx > 0 ? Math.min(0.3, ps.tailPx / ps.exitPx) : 0;
    geo = {
      W, V, k, ex, ey, bx, by, handoff, tEnd: 1 - tail,
      E: ellipsePts(rx, rx * KY), B: bubblePts(bw, bh, r),
      sCover: coverScale(W, V, bw, bh, r),
      sw: handoff ? sw * k : sw, dash: handoff ? dash * k : dash,  // px; the hand-off matches the drawn orbit
      dot: bw / 720,                  // typing-dot scale (12 px dots at a 720 px bubble)
    };
    // grain tiles line up with faq's paper below: a tile row starts at the overlay's bottom edge
    if (pattern) pattern.setAttribute('patternTransform', `translate(0 ${(V % 200).toFixed(2)})`);
    morphOn = null;
    render();
  }

  function morph(t) {
    const g = geo;
    if (!g || !morphSvg) return;
    const on = t > 0;
    if (ring3) ring3.style.visibility = on && g.handoff ? 'hidden' : '';
    if (!on) {
      if (morphOn !== false) { morphSvg.style.opacity = '0'; typing.style.opacity = '0'; morphOn = false; }
      return;
    }
    morphOn = true;
    const u = ease.inOut(seg(t, 0.1, 0.6));      // orbit → bubble
    const v = easeInLin(seg(t, 0.55, g.tEnd));   // bubble → cover (complete when the body unpins)
    const rot = -TILT * (1 - u), cr = Math.cos(rot), sr = Math.sin(rot);
    const s = 1 + (g.sCover - 1) * v;
    const cx = lerp(lerp(g.ex, g.bx, u), g.W / 2, v);
    const cy = lerp(lerp(g.ey, g.by, u), g.V / 2, v);
    // the paper fill is the same shape, inflating out of the tile until it meets the outline
    const fill = ease.outCubic(seg(t, 0.18, 0.5));
    const path = (f) => {
      let d = '';
      for (let i = 0; i < NPTS; i++) {
        const e = g.E[i], b = g.B[i];
        const x = (e[0] + (b[0] - e[0]) * u) * s * f, y = (e[1] + (b[1] - e[1]) * u) * s * f;
        d += (i === 0 ? 'M' : i % 3 === 1 ? 'C' : ' ') + (cx + x * cr - y * sr).toFixed(1) + ' ' + (cy + x * sr + y * cr).toFixed(1);
      }
      return d + 'Z';
    };
    const d = path(1);
    outline.setAttribute('d', d);
    rim.setAttribute('d', d);
    bubble.style.visibility = fill > 0.002 ? '' : 'hidden';
    if (fill > 0.002) bubble.setAttribute('d', fill >= 1 ? d : path(fill));
    morphSvg.style.opacity = '1';
    const bs = outline.style;
    const gap = g.dash * (1 - seg(t, 0.1, 0.34));
    bs.strokeWidth = g.sw.toFixed(2) + 'px';
    bs.strokeDasharray = gap > 0.05 ? `${g.sw.toFixed(2)}px ${gap.toFixed(2)}px` : 'none';
    bs.strokeOpacity = ((g.handoff ? 1 : seg(t, 0.08, 0.2)) * (1 - seg(t, 0.3, 0.52))).toFixed(3);
    rim.style.strokeOpacity = seg(t, 0.22, 0.5).toFixed(3);
    const dots = seg(t, 0.42, 0.52) * (1 - seg(t, 0.64, 0.8));
    typing.style.opacity = dots.toFixed(3);
    if (dots > 0) {
      typing.style.transform = `translate3d(${cx.toFixed(1)}px,${cy.toFixed(1)}px,0) scale(${(s * g.dot).toFixed(3)}) translate(-50%,-50%)`;
    }
  }

  function render() {
    place();
    morph(st.exit);
    tileFx(st.enter);
  }

  // ---- ambient drift --------------------------------------------------------------------------------
  const anyHover = () => nodes.some((n) => n.f.hover);
  const wantLoop = () => desk && visible && !motion.still && !open && !anyHover() && st.exit <= 0 && st.enter > 0.45;
  function tick(now) {
    raf = 0;
    if (last) amb += Math.min(0.05, (now - last) / 1000);
    last = now;
    place();
    if (wantLoop()) raf = requestAnimationFrame(tick);
  }
  function sync() {
    const want = wantLoop();
    if (want && !raf) { last = 0; raf = requestAnimationFrame(tick); }
    else if (!want && raf) { cancelAnimationFrame(raf); raf = 0; }
  }

  // ---- cards: hover, focus, tap; Esc and outside clicks close ----------------------------------------
  function pickSide(n) {
    const r = n.btn.getBoundingClientRect();
    const cw = Math.min(n.card.offsetWidth || 264, 264);
    const vw = document.documentElement.clientWidth;
    let left = n.x < 0;
    if (!left && r.right + 18 + cw > vw - 12) left = true;
    else if (left && r.left - 18 - cw < 12) left = false;
    n.el.classList.toggle('is-left', left);
  }
  function show(n) {
    if (open === n) return;
    if (open) { const o = open; Object.assign(o.f, { hover: false, pinned: false, suppress: false }); hide(o); }
    open = n;
    pickSide(n);
    n.el.classList.add('is-open');
    n.btn.setAttribute('aria-expanded', 'true');
    spokes[n.i]?.classList.add('is-hot');
    document.addEventListener('keydown', onKey);
    document.addEventListener('pointerdown', onOutside, true);
  }
  function hide(n) {
    n.el.classList.remove('is-open');
    n.btn.setAttribute('aria-expanded', 'false');
    spokes[n.i]?.classList.remove('is-hot');
    if (open === n) {
      open = null;
      document.removeEventListener('keydown', onKey);
      document.removeEventListener('pointerdown', onOutside, true);
    }
  }
  function evaluate(n) {
    const f = n.f;
    const want = desk && !f.suppress && (f.hover || f.focus || f.pinned) && st.exit <= 0;
    if (want) show(n); else if (open === n) hide(n);
    sync();
  }
  function onKey(e) {
    if (e.key !== 'Escape' || !open) return;
    const n = open;
    n.f.pinned = false; n.f.suppress = true;
    hide(n); sync();
  }
  function onOutside(e) {
    if (!open || open.el.contains(e.target)) return;
    const n = open;
    n.f.pinned = false; n.f.hover = false;
    evaluate(n);
  }
  function closeAll() {
    for (const n of nodes) { Object.assign(n.f, { hover: false, pinned: false, suppress: false }); clearTimeout(n.timer); }
    if (open) hide(open);
  }
  for (const n of nodes) {
    n.el.addEventListener('pointerenter', (e) => {
      if (e.pointerType !== 'mouse') return;
      clearTimeout(n.timer); n.f.hover = true; evaluate(n);
    });
    n.el.addEventListener('pointerleave', (e) => {
      if (e.pointerType !== 'mouse') return;
      n.f.hover = false; clearTimeout(n.timer);
      n.timer = setTimeout(() => { if (!n.f.focus) n.f.suppress = false; evaluate(n); }, 160);
    });
    // keyboard focus opens the card; the focus a mouse click leaves behind does not (the click decides)
    n.el.addEventListener('focusin', () => {
      let kb = true;
      try { kb = n.btn.matches(':focus-visible'); } catch { /* old engines: treat as keyboard */ }
      n.f.focus = kb; evaluate(n);
    });
    n.el.addEventListener('focusout', (e) => {
      if (n.el.contains(e.relatedTarget)) return;
      n.f.focus = false;
      if (!n.f.hover) n.f.suppress = false;
      evaluate(n);
    });
    n.btn.addEventListener('click', () => {
      const f = n.f;
      // a click pins a hovered card and closes a pinned one; Enter on a keyboard-opened card closes it
      if (f.pinned || (open === n && f.focus && !f.hover)) { f.pinned = false; f.suppress = true; }
      else { f.pinned = true; f.suppress = false; }
      evaluate(n);
    });
  }

  // ---- wiring ------------------------------------------------------------------------------------------
  let mq = 0;
  const queueMeasure = () => { if (!mq) mq = requestAnimationFrame(() => { mq = 0; measure(); }); };

  scenes.observe(section, (s) => {
    const vChanged = s.V !== st.V;
    st = s;
    if (vChanged || !geo) measure(); else render();
    const isLeaving = s.exit > 0;
    if (isLeaving !== leaving) {
      leaving = isLeaving;
      section.classList.toggle('is-leaving', isLeaving);
      if (isLeaving) closeAll();
    }
    sync();
  });
  scenes.on('layout', queueMeasure);
  if ('ResizeObserver' in window) {
    const ro = new ResizeObserver(queueMeasure);
    ro.observe(stage);
    ro.observe(body);
  }
  const onBreakpoint = () => {
    desk = mqDesk.matches;
    if (!desk) { closeAll(); resetStatic(); }
    queueMeasure();
  };
  if (mqDesk.addEventListener) mqDesk.addEventListener('change', onBreakpoint);
  else mqDesk.addListener?.(onBreakpoint);
  ui.onVisible(stage, (vis) => { visible = vis; sync(); }, { rootMargin: '10% 0px' });
  motion.on('change', sync);
  document.addEventListener('langchange', () => {
    wrapLedes();
    if (open) pickSide(open);
    queueMeasure();
  });
  document.fonts?.ready?.then(queueMeasure);
}

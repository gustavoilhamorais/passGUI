// look: "The Gallery" (spec §7.5). An accessible carousel (WAI-ARIA APG) of real screenshots.
// - No autoplay. Prev/Next scroll by one slide, wrap at the ends and keep focus; a polite live
//   region announces the slide only after a button press.
// - The track is a native scroll-snap row (swipe, trackpad, Shift+wheel, arrow keys when focused);
//   mouse users can also drag it or click a neighbouring frame.
// - Two spotlight cones aim at the active frame and follow it while the row moves (--aim, eased by
//   a CSS transition). --aim0 is the resting aim, which the exit straightens out (look.css).
// - The exit itself is pure CSS on --exit; the shader floods gallery → brass from the apexes.

const RAD = 180 / Math.PI;

export function init(section, ctx) {
  const { t, motion, scenes } = ctx;
  const $ = (s) => section.querySelector(s);
  const content = $('.scene__content');
  const carousel = $('.look__carousel');
  const stage = $('.look__stage');
  const track = $('.look__track');
  const slides = [...track.querySelectorAll('.look__slide')];
  const frames = slides.map((s) => s.querySelector('.look__frame'));
  const imgs = slides.map((s) => s.querySelector('img'));
  const nowEl = $('.look__now'), ofEl = $('.look__of'), srEl = $('.look__sr'), status = $('.look__status');
  const lamps = [...section.querySelectorAll('.look__lamp')];
  const beams = lamps.map((l) => l.querySelector('.look__beam'));
  const n = slides.length;
  if (!n) return;

  let active = -1, target = -1, targetTimer = 0;
  let centers = [], half = 0, geo = null, lastV = 0, lastW = 0, reserve = 0;
  const smMQ = matchMedia('(max-width: 767.98px)');

  // ---- text (re-rendered on langchange) --------------------------------------------------------
  const title = (i) => t(`look.s${i + 1}.title`);
  function renderCount() {
    const i = Math.max(0, active);
    nowEl.textContent = String(i + 1);
    ofEl.textContent = `/ ${n}`;
    srEl.textContent = t('look.count', { i: i + 1, n });
  }
  function renderText() {
    slides.forEach((s, i) => {
      s.setAttribute('aria-label', t('look.slide_label', { i: i + 1, n, title: title(i) }));
      imgs[i].alt = `${title(i)} ${t(`look.s${i + 1}.line`)}`;
    });
    renderCount();
  }

  // ---- geometry --------------------------------------------------------------------------------
  // offset* ignore transforms, so the exit's scale never skews these numbers.
  function measure() {
    const refit = fit();
    half = track.clientWidth / 2;
    centers = slides.map((s) => s.offsetLeft + s.offsetWidth / 2);
    // the frames are sized by the viewport (--wi), not by the HTML's sizes guess: pick the file by
    // the real width (on a 1440×900 screen that is the 800w file, not the 1600w one)
    for (const img of imgs) if (img.offsetWidth) img.sizes = img.offsetWidth + 'px';
    const f = frames[Math.max(0, active)];
    geo = {
      left: content.offsetLeft + stage.offsetLeft,                              // track's left in .scene__cut px
      cy: content.offsetTop + stage.offsetTop + f.offsetTop + f.offsetHeight / 2, // frame centre
      apex: lamps.map((l) => [l.offsetLeft, l.offsetTop]),
    };
    // resting aim: straight at the centred frame
    lamps.forEach((l, k) => l.style.setProperty('--aim0', angle(k, geo.left + half) + 'deg'));
    // the slides changed size: keep the active frame centred (not on other height changes, which
    // would cut short a smooth scroll in progress)
    if (track.clientWidth !== lastW || refit) {
      if (lastW && active >= 0) track.scrollLeft = centers[active] - half;
      lastW = track.clientWidth;
    }
    update();
  }
  // ≥768px: size the screenshots so the whole room (heading, frame, plaque) fits one viewport, which
  // is what stays pinned during the exit. --reserve = everything but the screenshot's height (it
  // changes with the language and the heading's line count). Converges in one pass: the reserve
  // doesn't depend on the screenshot size.
  function fit() {
    let next = 0;
    if (!smMQ.matches) {
      const cs = getComputedStyle(content);
      const natural = parseFloat(cs.paddingTop) + parseFloat(cs.paddingBottom) + carousel.offsetHeight;
      next = Math.ceil(natural - imgs[0].offsetHeight) + 2;
    }
    if (Math.abs(next - reserve) <= 1) return false;
    reserve = next;
    if (next) section.style.setProperty('--reserve', next + 'px');
    else section.style.removeProperty('--reserve');
    return true;
  }
  function angle(k, x) {
    const [ax, ay] = geo.apex[k];
    return (-Math.atan2(x - ax, geo.cy - ay) * RAD).toFixed(2);
  }

  // ---- active slide + spotlight follow (on scroll) -----------------------------------------------
  function nearest() {
    const c = track.scrollLeft + half;
    let idx = 0, best = Infinity;
    for (let i = 0; i < n; i++) {
      const d = Math.abs(centers[i] - c);
      if (d < best) { best = d; idx = i; }
    }
    return idx;
  }
  function update() {
    if (!geo) return;
    const idx = nearest();
    if (idx !== active) setActive(idx);
    // reduced motion: static cones aimed at the centre
    const x = motion.reduced ? geo.left + half : geo.left + centers[idx] - track.scrollLeft;
    beams.forEach((b, k) => b.style.setProperty('--aim', angle(k, x) + 'deg'));
  }

  function setActive(i) {
    if (active >= 0) slides[active].classList.remove('is-active');
    active = i;
    slides[i].classList.add('is-active');
    renderCount();
    if (i === target) announce(i);
  }
  function announce(i) {
    status.textContent = t('look.status', { i: i + 1, n, title: title(i) });
    target = -1;
    clearTimeout(targetTimer);
  }

  // ---- navigation ------------------------------------------------------------------------------
  function goTo(i, { speak = false } = {}) {
    clearTimeout(targetTimer);
    target = speak ? i : -1;
    if (speak) targetTimer = setTimeout(() => { target = -1; }, 2500);
    if (i === active) { if (speak) announce(i); }
    track.scrollTo({ left: centers[i] - half, behavior: motion.reduced ? 'auto' : 'smooth' });
  }
  const base = () => (target >= 0 ? target : Math.max(0, active));

  section.querySelectorAll('.look__btn').forEach((btn) => {
    btn.addEventListener('click', () => {
      const step = Number(btn.dataset.step) || 1;
      goTo((base() + step + n) % n, { speak: true });   // wraps at both ends
    });
  });

  track.addEventListener('keydown', (e) => {
    if (e.altKey || e.ctrlKey || e.metaKey || e.shiftKey) return;
    const k = e.key, b = base();
    const to = k === 'ArrowRight' ? Math.min(n - 1, b + 1) : k === 'ArrowLeft' ? Math.max(0, b - 1)
      : k === 'Home' ? 0 : k === 'End' ? n - 1 : -1;
    if (to < 0) return;
    e.preventDefault();
    goTo(to);
  });

  // scroll events already arrive once per frame: no extra rAF hop, so the state never lags a frame
  track.addEventListener('scroll', update, { passive: true });

  // ---- mouse drag + click a neighbour ------------------------------------------------------------
  let drag = null, swallowClick = false, snapTimer = 0;
  const restoreSnap = () => { clearTimeout(snapTimer); track.classList.remove('is-drag'); };
  track.addEventListener('pointerdown', (e) => {
    if (e.pointerType !== 'mouse' || e.button !== 0) return;
    restoreSnap();
    drag = { id: e.pointerId, x: e.clientX, sl: track.scrollLeft, from: Math.max(0, active), moved: false, v: 0, lx: e.clientX, lt: e.timeStamp };
  });
  track.addEventListener('pointermove', (e) => {
    if (!drag || e.pointerId !== drag.id) return;
    const dx = e.clientX - drag.x;
    if (!drag.moved) {
      if (Math.abs(dx) < 6) return;
      drag.moved = true;
      track.setPointerCapture(e.pointerId);
      track.classList.add('is-drag');
    }
    track.scrollLeft = drag.sl - dx;
    const dt = e.timeStamp - drag.lt;
    if (dt > 0) { drag.v = 0.6 * drag.v + 0.4 * ((e.clientX - drag.lx) / dt); drag.lx = e.clientX; drag.lt = e.timeStamp; }
  });
  const endDrag = (e) => {
    if (!drag || e.pointerId !== drag.id) return;
    const d = drag;
    drag = null;
    if (!d.moved) return;
    swallowClick = true;
    setTimeout(() => { swallowClick = false; }, 0);
    let i = nearest();
    if (i === d.from && Math.abs(d.v) > 0.35) i = Math.min(n - 1, Math.max(0, d.from - Math.sign(d.v)));
    goTo(i);
    // snapping stays off until the glide has landed exactly on the slide
    snapTimer = setTimeout(restoreSnap, motion.reduced ? 0 : 700);
  };
  track.addEventListener('pointerup', endDrag);
  track.addEventListener('pointercancel', endDrag);
  track.addEventListener('lostpointercapture', endDrag);
  track.addEventListener('wheel', restoreSnap, { passive: true });
  slides.forEach((s, i) => s.addEventListener('click', () => {
    if (swallowClick || i === active) return;
    goTo(i);
  }));

  // ---- lifecycle ---------------------------------------------------------------------------------
  const ro = new ResizeObserver(() => measure());
  ro.observe(track);
  ro.observe(carousel);
  // V changes (mobile URL bar, rotation) move the apexes, which sit at -6svh
  scenes.observe(section, ({ V }) => { if (V !== lastV) { lastV = V; if (geo) measure(); } });
  motion.on('change', () => measure());
  document.addEventListener('langchange', () => { renderText(); status.textContent = ''; });

  renderText();
  measure();
  // The section is ~1.5 viewports away when init runs: fetch every screenshot now (after sizes is
  // set), so a button press never lands on an empty frame (lazy loading in a scroller is unreliable).
  for (const img of imgs) img.loading = 'eager';
}

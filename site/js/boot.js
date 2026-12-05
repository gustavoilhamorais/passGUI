/* passGUI boot (classic, synchronous, in <head>; spec §4.1). Runs before first paint:
   html.js, html.reduced, html.paused, html.no-gl (?gl=0), language + <html lang>. */
(function () {
  var d = document.documentElement, c = d.classList, q;
  try { q = new URLSearchParams(location.search); } catch (e) { q = { get: function () { return null; } }; }
  c.remove('no-js');
  c.add('js');

  // Reduced motion: the media query, or ?reduced=1 for QA.
  var forcedReduced = q.get('reduced') === '1';
  if (forcedReduced) d.setAttribute('data-force-reduced', '');
  if (forcedReduced || (window.matchMedia && matchMedia('(prefers-reduced-motion: reduce)').matches)) c.add('reduced');

  // Paused: only ever written when the visitor presses the header button.
  try { if (localStorage.getItem('passgui.paused') === '1') c.add('paused'); } catch (e) {}

  // ?gl=0 forces the CSS underlay instead of WebGL (QA). shader.js must honour html.no-gl.
  if (q.get('gl') === '0') { c.add('no-gl'); d.setAttribute('data-force-no-gl', ''); }

  // Language: ?lang= → stored explicit choice → navigator.languages → en.
  var lang = null, ql = q.get('lang');
  if (ql === 'en' || ql === 'pt') lang = ql;
  if (!lang) { try { var s = localStorage.getItem('passgui.lang'); if (s === 'en' || s === 'pt') lang = s; } catch (e) {} }
  if (!lang) {
    var ls = navigator.languages && navigator.languages.length ? navigator.languages : [navigator.language || ''];
    for (var i = 0; i < ls.length; i++) {
      var l = String(ls[i] || '').toLowerCase();
      if (l.indexOf('pt') === 0) { lang = 'pt'; break; }
      if (l.indexOf('en') === 0) { lang = 'en'; break; }
    }
  }
  lang = lang || 'en';
  d.lang = lang === 'pt' ? 'pt-BR' : 'en';
  d.setAttribute('data-lang', lang);

  // Scroll restoration is done by main.js, once the scene engine has laid out the runways (a reload
  // mid-runway would otherwise land against a page that is still growing). The saved position is read
  // here to hide the page until then (html.restoring) and to preload the strings of that section.
  var saved = null;
  try {
    if ('scrollRestoration' in history) history.scrollRestoration = 'manual';
    var nav = performance.getEntriesByType && performance.getEntriesByType('navigation')[0];
    if (nav && (nav.type === 'reload' || nav.type === 'back_forward')) saved = JSON.parse(sessionStorage.getItem('passgui.scroll') || 'null');
    if (saved && saved.path === location.pathname && saved.top !== 0) {
      // Until main.js has put the page back, show only the surface the visitor left (no flash of the hero).
      c.add('restoring');
      d.setAttribute('data-restore-mood', String(saved.mood || ''));
      setTimeout(function () { c.remove('restoring'); }, 1200);
    }
  } catch (e) {}

  if (lang === 'pt') {
    // Hide English text until the Portuguese strings are applied (max 1.5 s).
    c.add('i18n-pending');
    setTimeout(function () { c.remove('i18n-pending'); }, 1500);
    // The first paint waits for the strings of the section on screen: fetch them now, in parallel with main.js.
    var first = saved && saved.id && /^[a-z-]+$/.test(saved.id) ? saved.id : 'hero';
    try {
      var l = document.createElement('link');
      l.rel = 'modulepreload';
      l.href = 'js/strings/' + first + '.js';
      document.head.appendChild(l);
    } catch (e) {}
  }
})();

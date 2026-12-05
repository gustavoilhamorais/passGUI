// The single place for destinations (spec §4.7). Every link in the HTML carries
// data-href="KEY" plus a literal href with the same default, so the page works without JS;
// main.js rewrites href from here at boot. Bump VERSION, RELEASE_TAG and the three asset URLs
// on every release.
export const CONFIG = {
  VERSION: '0.2.0', RELEASE_TAG: 'v0.2.0',   // GitHub "Latest" is v0.2.0 (published 2026-12-05); FACTS said v0.1.0, now outdated
  REPO_URL: 'https://github.com/gustavoilhamorais/passGUI',
  RELEASES_URL: 'https://github.com/gustavoilhamorais/passGUI/releases/latest',
  DEB_URL: 'https://github.com/gustavoilhamorais/passGUI/releases/download/v0.2.0/passgui_0.2.0_amd64.deb',
  APPIMAGE_URL: 'https://github.com/gustavoilhamorais/passGUI/releases/download/v0.2.0/passGUI-0.2.0-x86_64.AppImage',
  SHA256_URL: 'https://github.com/gustavoilhamorais/passGUI/releases/download/v0.2.0/SHA256SUMS',
  MAC_BUILD_URL: 'https://github.com/gustavoilhamorais/passGUI#macos',
  SOURCE_BUILD_URL: 'https://github.com/gustavoilhamorais/passGUI#building-from-source',
  ISSUES_URL: 'https://github.com/gustavoilhamorais/passGUI/issues/new',
  CONTRIB_URL: 'https://github.com/gustavoilhamorais/passGUI/graphs/contributors',
  TRANSLATE_URL: 'https://github.com/gustavoilhamorais/passGUI/issues/new?title=Translation%20help',
  LICENSE_URL: 'https://github.com/gustavoilhamorais/passGUI/blob/main/LICENSE',
  X_URL: 'https://x.com/ilhamorais', X_HANDLE: '@ilhamorais',
  DPWAI_URL: 'https://dpwai.com.br',
  SUPPORT_URL: 'https://github.com/gustavoilhamorais/passGUI',  // swap to a donation page later
  SUPPORT_KIND: 'star',          // 'star' | 'donate' — switches the support CTA micro-copy
  SPONSOR_CONTACT_URL: 'https://x.com/ilhamorais',
  SITE_ORIGIN: 'https://TODO-domain.example',   // maintainer to set; used for og:url/og:image
};

/** The URL for a CONFIG key, or null. */
export function href(key) {
  const v = CONFIG[key];
  return typeof v === 'string' && v ? v : null;
}

/**
 * Rewrites every a[data-href] under `root` from CONFIG and makes sure external links carry
 * rel="noopener" (no target=_blank anywhere, spec §4.7). Safe to call repeatedly.
 */
export function applyLinks(root = document) {
  const list = root.querySelectorAll ? root.querySelectorAll('a[data-href]') : [];
  for (const a of list) {
    const url = href(a.dataset.href);
    if (url && a.getAttribute('href') !== url) a.setAttribute('href', url);
    if (/^https?:/i.test(a.getAttribute('href') || '')) {
      const rel = (a.getAttribute('rel') || '').split(/\s+/).filter(Boolean);
      if (!rel.includes('noopener')) a.setAttribute('rel', [...rel, 'noopener'].join(' '));
    }
  }
}

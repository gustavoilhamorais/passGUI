// OS detection and the primary call to action (spec §4.8). Strings: cta.* in strings/core.js.
import { CONFIG } from './config.js';

export function detectOS(){
  const d = navigator.userAgentData, ua = navigator.userAgent.toLowerCase();
  const p = (d?.platform || navigator.platform || '').toLowerCase();
  const iPadOS = p === 'macintel' && navigator.maxTouchPoints > 1;
  if (d?.mobile || /android|iphone|ipad|ipod|mobile/.test(ua) || iPadOS) return (/iphone|ipad|ipod/.test(ua) || iPadOS) ? 'ios' : 'android';
  if (/cros/.test(ua)) return 'unknown';
  if (/linux|x11/.test(p) || /linux|x11/.test(ua)) return 'linux';
  if (/mac/.test(p)) return 'mac';
  if (/win/.test(p)) return 'windows';
  return 'unknown';
}

// ?os=linux|mac|windows|ios|android|unknown overrides detection (QA only).
const forced = (() => {
  try {
    const v = new URLSearchParams(location.search).get('os');
    return ['linux', 'mac', 'windows', 'ios', 'android', 'unknown'].includes(v) ? v : null;
  } catch { return null; }
})();

/** The visitor's OS: 'linux' | 'mac' | 'windows' | 'ios' | 'android' | 'unknown'. */
export const current = forced || detectOS();

/**
 * resolveCTA(os) → { os, kind, labelKey, microKey, href?, hrefKey?, action?, altKey?, altHref?, altHrefKey? }
 *   kind:   'download' | 'mac' | 'where' | 'share' | 'unknown'
 *   action: 'share' for phones (render a <button> that calls ui.share()); otherwise use href.
 *   altKey/altHref: Linux only, the "Other Linux? Get the AppImage" link inside the micro-copy.
 */
export function resolveCTA(os = current) {
  switch (os) {
    case 'linux':
      return { os, kind: 'download', labelKey: 'cta.linux.label', microKey: 'cta.linux.micro',
        hrefKey: 'DEB_URL', href: CONFIG.DEB_URL,
        altKey: 'cta.linux.alt', altHrefKey: 'APPIMAGE_URL', altHref: CONFIG.APPIMAGE_URL };
    case 'mac':
      return { os, kind: 'mac', labelKey: 'cta.mac.label', microKey: 'cta.mac.micro',
        hrefKey: 'MAC_BUILD_URL', href: CONFIG.MAC_BUILD_URL };
    case 'windows':
      return { os, kind: 'where', labelKey: 'cta.windows.label', microKey: 'cta.windows.micro', href: '#download' };
    case 'ios':
    case 'android':
      return { os, kind: 'share', labelKey: 'cta.mobile.label', microKey: 'cta.mobile.micro', action: 'share' };
    default:
      return { os: 'unknown', kind: 'unknown', labelKey: 'cta.unknown.label', microKey: 'cta.unknown.micro', href: '#download' };
  }
}

let archP = null;
/**
 * Linux on ARM? Resolves 'arm' | 'x86' | null (unknown). When 'arm', show cta.arm_note
 * (its "compiling it from the code" part links to SOURCE_BUILD_URL).
 */
export function arch() {
  if (archP) return archP;
  archP = (async () => {
    try {
      const v = await navigator.userAgentData?.getHighEntropyValues?.(['architecture']);
      const a = String(v?.architecture || '').toLowerCase();
      if (a.startsWith('arm')) return 'arm';
      if (a === 'x86') return 'x86';
    } catch { /* not allowed */ }
    if (/aarch64|arm64|armv\d/.test(navigator.userAgent.toLowerCase())) return 'arm';
    return null;
  })();
  return archP;
}

export const os = { current, detectOS, resolveCTA, arch,
  get isMobile() { return current === 'ios' || current === 'android'; },
  get isMac() { return current === 'mac'; } };
export default os;

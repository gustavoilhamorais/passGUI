# Third-party licenses

This website is part of passGUI. Everything in it that is not listed below,
including the passGUI logo, the characters, the illustrations and the app
screenshots, is released into the public domain under The Unlicense:
https://github.com/gustavoilhamorais/passGUI/blob/main/LICENSE

The website makes no requests to other sites. Every file listed here is
served from this website.

Contents:

1. Inter (font) - SIL Open Font License 1.1
2. Fraunces (font) - SIL Open Font License 1.1
3. Lucide (icons) - ISC License, with some icons under the MIT License (Feather)
4. Simple Icons (GitHub and X marks) - CC0 1.0
5. BIP-39 word lists (passphrase demo) - MIT License
6. DPWAI logo - not licensed, shown with credit
7. OKLab colour conversion (background shader) - public domain, or MIT


## 1. Inter

- Files: `assets/fonts/inter-var-latin.woff2`
- Source: Inter 4.001, https://github.com/rsms/inter (`InterVariable.woff2`)
- Copyright 2016 The Inter Project Authors (https://github.com/rsms/inter)
- License: SIL Open Font License, Version 1.1. Full text:
  [`fonts/OFL-Inter.txt`](fonts/OFL-Inter.txt)
- Changes: the weight axis is limited to 400-800 and the optical size axis is
  fixed at 14. The font is subset to Basic Latin, Latin-1, general
  punctuation, arrows and a few key symbols, keeps only the kern, calt, tnum
  and case features, has no hinting, and is stored as WOFF2. No Reserved Font
  Name is declared.


## 2. Fraunces

- Files: `assets/fonts/fraunces-soft-latin.woff2`
- Source: Fraunces 1.000, https://github.com/google/fonts/tree/main/ofl/fraunces
  (`Fraunces[SOFT,WONK,opsz,wght].ttf`), designed by Undercase Type
- Copyright 2018 The Fraunces Project Authors (https://github.com/undercasetype/Fraunces)
- License: SIL Open Font License, Version 1.1. Full text:
  [`fonts/OFL-Fraunces.txt`](fonts/OFL-Fraunces.txt)
- Changes: an instance with softness 100, wonky 0 (the regular h, m, n, s and
  & are the default glyphs) and optical size 72, keeping the weight axis from
  400 to 800. It is subset like Inter, keeps only the kern and liga features,
  has no hinting, is stored as WOFF2, and is named "Fraunces Soft" inside the
  file. No Reserved Font Name is declared.


## 3. Lucide

- Used for: the interface icons (the icon sprite in `index.html`), and four
  icon outlines drawn inside the seal medallions of the "So what's the
  catch?" card deck (`user-round-x`, `calendar-x`, `door-open` and `check`)
- Source: https://lucide.dev, https://github.com/lucide-icons/lucide

```
ISC License

Copyright (c) 2026 Lucide Icons and Contributors

Permission to use, copy, modify, and/or distribute this software for any
purpose with or without fee is hereby granted, provided that the above
copyright notice and this permission notice appear in all copies.

THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL WARRANTIES
WITH REGARD TO THIS SOFTWARE INCLUDING ALL IMPLIED WARRANTIES OF
MERCHANTABILITY AND FITNESS. IN NO EVENT SHALL THE AUTHOR BE LIABLE FOR
ANY SPECIAL, DIRECT, INDIRECT, OR CONSEQUENTIAL DAMAGES OR ANY DAMAGES
WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS, WHETHER IN AN
ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS ACTION, ARISING OUT OF
OR IN CONNECTION WITH THE USE OR PERFORMANCE OF THIS SOFTWARE.

---

The following Lucide icons are derived from the Feather project:

airplay, alert-circle, alert-octagon, alert-triangle, aperture, arrow-down-circle, arrow-down-left, arrow-down-right, arrow-down, arrow-left-circle, arrow-left, arrow-right-circle, arrow-right, arrow-up-circle, arrow-up-left, arrow-up-right, arrow-up, at-sign, calendar, cast, check, chevron-down, chevron-left, chevron-right, chevron-up, chevrons-down, chevrons-left, chevrons-right, chevrons-up, circle, clipboard, clock, code, columns, command, compass, corner-down-left, corner-down-right, corner-left-down, corner-left-up, corner-right-down, corner-right-up, corner-up-left, corner-up-right, crosshair, database, divide-circle, divide-square, dollar-sign, download, external-link, feather, frown, hash, headphones, help-circle, info, italic, key, layout, life-buoy, link-2, link, loader, lock, log-in, log-out, maximize, meh, minimize, minimize-2, minus-circle, minus-square, minus, monitor, moon, more-horizontal, more-vertical, move, music, navigation-2, navigation, octagon, pause-circle, percent, plus-circle, plus-square, plus, power, radio, rss, search, server, share, shopping-bag, sidebar, smartphone, smile, square, table-2, tablet, target, terminal, trash-2, trash, triangle, tv, type, upload, x-circle, x-octagon, x-square, x, zoom-in, zoom-out

The MIT License (MIT) (for the icons listed above)

Copyright (c) 2013-present Cole Bemis

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```


## 4. Simple Icons

- Used for: the GitHub and X marks in the header, footer and support section
- Source: https://simpleicons.org, https://github.com/simple-icons/simple-icons
- License: CC0 1.0 Universal (public domain dedication),
  https://creativecommons.org/publicdomain/zero/1.0/
- The marks are trademarks of their owners: GitHub is a trademark of
  GitHub, Inc.; X is a trademark of X Corp. They are used only to link to the
  passGUI pages on those sites and do not mean endorsement.


## 5. BIP-39 word lists

- Files: `js/data/words-en.js` (English) and `js/data/words-pt.js`
  (Portuguese), 2048 words each, used by the passphrase generator demo
- Source: https://github.com/bitcoin/bips/tree/master/bip-0039
  (`english.txt`, `portuguese.txt`)
- BIP-39 authors: Marek Palatinus, Pavol Rusnak, Aaron Voisine, Sean Bowe.
  Portuguese list credits: @alegotardo @bitmover-studio @brenorb @kuthullu
  @ninjastic @sabotag3x @Trimegistus
- License: "This BIP falls under the MIT License." (bip-0039.mediawiki)

```
The MIT License (MIT)

Copyright (c) The BIP-39 authors and word list contributors

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```


## 6. DPWAI logo

- Files: `assets/brand/dpwai.svg`
- The DPWAI logo belongs to DPWAI (https://dpwai.com.br). It is shown to
  credit DPWAI as passGUI's supporter and maintainer. It is not covered by
  The Unlicense or by any license above.


## 7. OKLab colour conversion

- Used in: `js/shader.js` (`oklchToSrgb`), which turns the shader's OKLCH
  palette into sRGB with the OKLab matrices
- Source: Björn Ottosson, "A perceptual color space for image processing"
  (2020), https://bottosson.github.io/posts/oklab/
- License: the author placed this code in the public domain, and also offers
  it under the MIT License for anyone who can't use public domain software
  (https://bottosson.github.io/misc/License.txt). It is used here as public
  domain.


## Nothing else

No other third-party code, fonts, images, data or services are used. There
are no analytics, trackers, embeds or CDN files: the page's Content Security
Policy only allows files from this website. The colour mixing (`in oklab`)
and other effects use the browser's own CSS and WebGL features.

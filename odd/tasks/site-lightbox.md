# Landing image lightbox/zoom (site)

## Specs
- S1 User request (verbatim): "en la landing las imagenes no se pueden expandir me ayudas a que al darle click se hagan mas grande y poder ver mejor"
- S2 Click/tap any main content image on the landing (EN/ES: hero screenshot, web gallery figures, desktop gallery figures, architecture diagram if practical) opens an accessible lightbox overlay showing the image much larger (fit viewport, full-resolution source, caption + alt text), over a dimmed backdrop. Images become keyboard-focusable zoom triggers (Enter/Space) with visible zoom hint/cursor and aria labels; JS progressive enhancement (without JS images still render normally).
- S3 Lightbox UX: dialog role/aria-modal/label, close button (X), Escape/backdrop click closes, Left/Right arrows (and optional swipe) navigate between images in reading order, counter (e.g. 2/8), focus trap + restore focus to trigger, prevent background scroll while open, close on route/hash changes; optional click/zoom-in toggle for extra magnification. Styling with dark tokens; responsive mobile; `prefers-reduced-motion` disables transitions; no external deps/CDNs/fonts. Captions use existing figure captions/alt (EN/ES).
- S4 Scope: landing EN/ES (`site/index.html`, `site/es/index.html`, `site/styles.css`, new `site/assets/lightbox.js`); optionally reuse the same script in docs pages desktop gallery (`site/docs/index.html`, `site/es/docs/index.html`, `site/assets/docs.css`) with correct relative asset paths. Do not alter content/links/search/motion or screenshots.
- S5 Validation: headless Chrome/CDP tests: triggers created for content images (not brand/logo/icons), click opens overlay with matching src/alt/caption, overlay fits at 1280x900 and 390x844, arrows navigate/counter updates, Escape/backdrop/close button close and restore focus, keyboard Enter/Space opens, body scroll locked, no console errors/overflow; existing site checks pass. Parent commits/pushes/Pages.

## Tasks
- T1 Implement lightbox JS/CSS/markup hooks in landing (and docs gallery optional) + validation. Writer.
- T2 Parent commit/push/verify Pages live.

## Log
- L1 User request S1; scope S2-S5; task T1-T2.

- L2 Lightbox deployed: commit c859238 (site/assets/lightbox.js + CSS + script includes); CDP 420 checks 0 failures EN/ES 1280/390; Pages deploy 52144247221 success; live lightbox.js 200 (13904 bytes), landing includes script. Scratch temp outside repo.

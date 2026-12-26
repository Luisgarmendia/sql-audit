# Landing mobile polish + scroll motion (site)

## Specs
- S1 User request (verbatim): "Ok pero la parte mobil no se ve bien y tambien destaca la landing ponle mas animaciones y puedes usar efectos con el scroll o cosas asi"
- S2 Mobile defects observed via headless captures at 390×844: landing header nav wraps/clips and hero copy/buttons overflow horizontally to the right (content cut off); docs page shows the full sidebar TOC occupying the first screen before content and header wraps awkwardly.
- S3 Landing mobile fixes (EN + ES): zero horizontal overflow at 320/360/390/430px; responsive header (compact logo, search trigger, language switch, Docs/GitHub actions; collapsible accessible mobile menu or clean wrap), fluid `clamp()` hero typography, readable paragraph width, full-width stacked CTAs, responsive screenshot/gallery/architecture/quickstart/code/tables, sane section padding; desktop layout preserved/improved. All content/claims/links unchanged; no external assets/CDNs/fonts; dark tokens from `design/system.md`.
- S4 Landing motion/scroll effects (progressive enhancement): top scroll-progress bar; sticky header state on scroll (border/backdrop); animated hero background (subtle gradient/grid/glows), staggered hero entrance; scroll-reveal sections/cards with IntersectionObserver + stagger; subtle scroll parallax on hero screenshot/visuals; card hover lift/glow with pointer highlight; screenshot gallery hover/tilt subtle; micro-interactions on buttons/badges/FAQ; all implemented with CSS transforms/opacity + small vanilla `site/assets/landing.js` (no libraries, no fake stats/testimonials); content remains visible if JS disabled/fails (reveal class added only when JS runs); `prefers-reduced-motion: reduce` disables animations/transforms and shows everything; performant (IntersectionObserver + rAF, no layout thrash); smooth-scroll for anchors; no jank on mobile (reduce/disable parallax under ~760px).
- S5 Docs mobile fixes (EN + ES): collapse/hide sidebar TOC on narrow screens (e.g. accessible `<details>` "Contenido/Contents" accordion or drawer) so content appears immediately; compact wrapping header (logo, back, docs index, GitHub, language, search) without clipping; search input/results full-width; tables/code blocks horizontally scrollable; fluid headings/body padding; no horizontal overflow at 320–430px; desktop sidebar layout preserved.
- S6 Verification: headless Chrome screenshots at 390×844, 768×1024, 1440×900 for landing EN/ES and docs EN/ES; check visible layout/overflow; no console/JS syntax errors; local refs intact; no external scripts/fonts; accessibility basics (focus-visible, aria for mobile menu/search, reduced-motion honored). No commits by writers; parent commits/pushes/Pages.

## Tasks
- T1 (S3, S4) Landing EN/ES CSS/HTML motion + mobile fixes + `site/assets/landing.js`. Writer B.
- T2 (S5) Docs EN/ES mobile layout/TOC fixes + `site/assets/docs.css`/pages. Writer A.
- T3 (S6) Parent verify screenshots, commit, push, Pages deploy.

## Log
- L1 User request verbatim S1; observed defects S2; scope S3-S6 and tasks T1-T3.
- L2 Published: commits eaac08c (docs mobile header + TOC accordion) and 0399795 (landing mobile overhaul + landing.js scroll motion); verified local CDP 320-1440 EN/ES no overflow; Pages deploy 52015838119 success; live verified home 200 (landing.js referenced, 37663 bytes), docs 200 (docs-toc-toggle, 185115 bytes), assets/landing.js 200.

- L3 Header follow-up: commit 7bf20c2 fixes .header-inner padding override + dynamic nav aria-label/dynamic ES/EN labels; CDP 320-430 EN/ES clean margins (12-17.2px), one toggle icon, no overflow; Pages deploy 52017130422 success; live styles.css 200 contains padding-top: 10px fix.

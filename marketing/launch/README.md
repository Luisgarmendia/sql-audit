# SQL Audit — public launch kit (v0.1.69)

This folder is the maintainer's working kit for announcing SQL Audit to DBAs and
SQL Server security/compliance people. Everything here is a draft or a checklist:
**external posting must be done by the repository owner from the owner's own
accounts**, respecting each platform's rules.

## Honesty and scope rules (read first)

- No fabricated metrics, customers, quotes, benchmarks, awards or adoption claims.
  Do not say "used by", "faster than", "saves X hours" or "thousands of DBAs".
- State what the product actually is: self-hosted, centralized SQL Server auditing;
  Rust agent over mTLS gRPC; Go control plane with embedded SQLite; web + native
  desktop + TUI consoles; alarms; signed evidence; encrypted backups; MIT; v1
  targets SQL Server; Windows and Linux.
- Disclose that you are the author/maintainer, especially on Show HN, Reddit and
  Product Hunt.
- The included screenshots are real product captures from a demo instance that has
  no events or online agents yet; captions and alt text in `screenshots.md` say so.
  Do not present them as production customer data.
- No telemetry claim must stay precise: no product telemetry; the control plane
  checks GitHub Releases at startup and hourly for the signed update descriptor.
- This kit contains no automation for posting, voting, upvoting or reviewing.

## Latest release and canonical links (v0.1.69)

- Repository: https://github.com/Luisgarmendia/sql-audit
- Latest release: https://github.com/Luisgarmendia/sql-audit/releases/latest
- v0.1.69 release page (verify tag exists after publishing): https://github.com/Luisgarmendia/sql-audit/releases/tag/v0.1.69
- Landing site / homepage: https://luisgarmendia.github.io/sql-audit/ (Spanish: https://luisgarmendia.github.io/sql-audit/es/)
- README (EN): https://github.com/Luisgarmendia/sql-audit/blob/main/README.md
- README (ES): https://github.com/Luisgarmendia/sql-audit/blob/main/README.es.md
- Documentation: https://github.com/Luisgarmendia/sql-audit/blob/main/docs/README.md
- Security policy: https://github.com/Luisgarmendia/sql-audit/blob/main/SECURITY.md
- License (MIT): https://github.com/Luisgarmendia/sql-audit/blob/main/LICENSE

Expected v0.1.69 release assets (names from the release procedure):

- `sqlaudit-platform-setup-0.1.69.exe` + `.sha256` + `.manifest.json` (Windows installer)
- `sqlaudit-controld-0.1.69-linux-amd64.tar.gz` + `.sha256` (Linux control plane)
- `sqlaudit-agent-0.1.69-linux-amd64.tar.gz` + `.sha256` (Linux agent)
- `latest.json` and `latest.json.sig` (signed update descriptor)

Before publishing posts, open the release page and confirm the assets, checksums
and release notes render correctly. Release bodies come from `CHANGELOG.md`
(Spanish, administrator-facing) per `docs/operations/release.md`.

## Kit contents

| File | Use |
|---|---|
| `../../README.md` / `../../README.es.md` | Commercial landing-style README, English and Spanish, with real screenshots, quick start, architecture and build info. |
| `screenshots.md` | Alt text, captions and where each of the four real screenshots is used. |
| `posts-en.md` | Ready-to-copy English drafts: Show HN, Reddit (r/SQLServer, r/sysadmin, r/selfhosted), LinkedIn, X/Twitter thread, Product Hunt, dev.to/Hashnode blog draft/outline. |
| `posts-es.md` | Spanish drafts: LinkedIn ES, X ES, Spanish DBA/SQL Server community message, short blog, Product Hunt/other adapted copy. |
| `demo-script.md` | 60–90 s screen recording/GIF script, shot-by-shot, with preparation, seeding/hygiene notes, 1440×900 capture size, alt text, captions and tool tips. |
| `github-metadata.md` | Suggested GitHub About description, topics, homepage, social preview, Discussions categories, pinned issues/roadmap and `gh`/web steps. |

Related files outside this folder (written by the landing-site work, do not edit
from this kit unless you are changing the site task):

- `site/` and `site/es/` — landing pages.
- `site/assets/og-image.png` — 1280×640 social/OG card (verified 1280×640 PNG).
- `.github/workflows/pages.yml` — GitHub Pages deployment.

## Pre-launch checklist (owner)

### Repository and release

- [ ] T1 (README EN/ES, screenshots, this kit) and T2 (`site/`, `site/es/`, OG card, Pages workflow) are merged to `main`.
- [ ] `docs/images/screenshots/` contains `dashboard.png`, `alarms.png`, `agents.png`, `integrity.png`; README EN/ES render them correctly on GitHub.
- [ ] README EN/ES links check out (website, docs, releases, SECURITY, LICENSE, build commands).
- [ ] v0.1.69 tag published through the release workflow; release page shows the expected Windows installer and Linux tarballs (plus `.sha256`, manifest, `latest.json`, `latest.json.sig`).
- [ ] `https://github.com/Luisgarmendia/sql-audit/releases/latest` redirects to v0.1.69.
- [ ] GitHub Pages is enabled (Actions source) and `https://luisgarmendia.github.io/sql-audit/` and `/es/` load correctly; no broken images or links; no external CDN requests.
- [ ] Run the site locally or through the published URL and verify the four screenshots and architecture diagram.

### GitHub metadata and community (details in `github-metadata.md`)

- [ ] Set About description and homepage `https://luisgarmendia.github.io/sql-audit/`.
- [ ] Add topics: `sql-server`, `sql-audit`, `database-security`, `compliance`, `audit-log`, `rust`, `golang`, `svelte`, `self-hosted`, `observability`, `security-tools`, `windows`, `linux`.
- [ ] Upload social preview: `site/assets/og-image.png` (1280×640).
- [ ] Pin the repository on the owner's GitHub profile if desired.
- [ ] Enable Discussions with clear categories; redirect vulnerability reports to `SECURITY.md` and GitHub Security Advisories.
- [ ] Verify Issues are enabled and templates/labels are useful (at minimum `bug`, `enhancement`, `question`, `docs`, `roadmap`, `feedback`).
- [ ] Create/pin a roadmap or "feedback wanted" issue with **real** scope and limitations (no invented deadlines). Do not create fake "good first issue" labels without real tasks.
- [ ] Pin the roadmap/feedback issue and link the v0.1.69 release in it.
- [ ] Check the repo README, docs map, and `SECURITY.md` from a logged-out browser session.

### Accounts and community etiquette

- [ ] Confirm access to the owner's accounts: GitHub, Hacker News, Reddit, LinkedIn, X/Twitter, Product Hunt, dev.to/Hashnode, and any Spanish-language DBA/SQL Server community where the owner is already a member.
- [ ] Read each community's current self-promotion and link rules; some require prior participation, minimum account age, or moderator permission.
- [ ] Do not join a community just to drop a link. If the owner is not an established participant, ask a moderator first or skip that channel.
- [ ] Block a 2–3 hour window after the main post to answer comments; do not publish and disappear.
- [ ] Prepare private tracking sheet (stars, clones, release asset downloads, issues, discussions) — never publish unverified numbers.

## Channels, ranked

Ranking is a starting order by audience fit and feedback quality, not a promise of
reach. Every channel gets its own adapted post; do not paste the same copy
everywhere.

| Rank | Channel | Why / angle | Copy | Owner prerequisites / notes |
|---|---|---|---|---|
| 1 | **Show HN** | Technical audience that gives candid product/architecture feedback; strong for a self-hosted dev/ops tool. | `posts-en.md` → Show HN | HN account in good standing. Post as a text post or link + first comment; be active in the thread. HN cultures dislike hype; lead with what it does, architecture and limits. Avoid asking for upvotes. |
| 2 | **Reddit r/SQLServer** | Best domain match: working DBAs who know audit files, audit specs, login failures, DDL/permission changes and compliance evidence. | `posts-en.md` → r/SQLServer | Reddit account with some history; review subreddit self-promotion rules and flair requirements. Ask for technical feedback, not votes. |
| 3 | **LinkedIn (EN, then ES)** | B2B DBA/security/compliance audience; shareable with a short technical narrative and screenshots. | `posts-en.md` → LinkedIn EN; `posts-es.md` → LinkedIn ES | LinkedIn account. Use 3–5 screenshots or a single demo GIF; disclose author. Avoid hashtags spam. |
| 4 | **X/Twitter thread** | Short technical thread with 4 screenshots/GIF and links; good for reach into infosec/self-hosted circles. | `posts-en.md` → X thread; `posts-es.md` → X ES | X account. Thread, not a single link dump; alt text on images. |
| 5 | **Reddit r/sysadmin** | Operators interested in Windows installer, Linux systemd services, backups, no cloud and auth. | `posts-en.md` → r/sysadmin | Read subreddit rules on self-promotion; use a technical "what I built / feedback" framing. |
| 6 | **Reddit r/selfhosted** | Self-hosted/no-cloud audience; embedded SQLite, no external DB, no telemetry, MIT. | `posts-en.md` → r/selfhosted | Self-hosted communities are sensitive to marketing; mention the GitHub update check and any limitations up front. Respect rules. |
| 7 | **Product Hunt** | Product discovery and launch-day visibility; strongest with a complete gallery, tagline and maker first comment. | `posts-en.md` → Product Hunt; `posts-es.md` → adapted Spanish copy if publishing in Spanish | Product Hunt account and launch scheduling. Upload gallery images from `docs/images/screenshots/` and OG card; do not ask for fake upvotes or incentivize votes. Product Hunt is English-first; use English listing copy and share Spanish copy in Spanish communities. |
| 8 | **Spanish-language DBA/SQL Server communities** | Direct fit for LatAm/Spain DBAs; conversation in Spanish, link to `README.es.md` and `/es/` site. | `posts-es.md` → community message, LinkedIn ES, blog ES | Join only where the owner participates. Ask moderators/permissions where required; no unsolicited DMs to groups. Avoid spamming multiple groups with identical text in one day. |
| 9 | **dev.to / Hashnode blog** | Long-form technical explanation ("what I built and why") for search and for people who want architecture detail. | `posts-en.md` → blog draft/outline; `posts-es.md` → short Spanish blog | Author account; publish with canonical link to the site/repo if cross-posting. Use the draft as a starting point, not a wall of marketing copy. |

## Sequencing (1–2 weeks)

Use a Tuesday–Thursday window for the main English technical posts if possible.
Leave at least one day between Reddit posts and keep replies going.

| Day | Action | Channel / asset | Notes |
|---|---|---|---|
| Day -3 to -1 | Finish prep checklist: site live, release v0.1.69 live, GitHub About/topics/social preview/Discussions, README EN/ES reviewed, screenshots verified. | Repo, site, `github-metadata.md` | No public posting yet. Fix any broken links. |
| Day 0 (Mon) | Soft technical publish: blog post on dev.to/Hashnode with full architecture outline; share on LinkedIn EN and X thread. | Blog, LinkedIn EN, X EN | Gives people something detailed to read before Show HN. Respond to comments. |
| Day 1 (Tue) | Show HN. Stay in the thread for several hours; answer technical questions with links to docs. | Show HN | Do not cross-post to Reddit the same hour. Collect questions/gaps. |
| Day 2 (Wed) | r/SQLServer post, adapted with DBA angle; answer questions; convert real feedback into issues. | Reddit r/SQLServer | Mention v1 targets SQL Server honestly. Follow subreddit rules. |
| Day 3 (Thu) | Reddit r/sysadmin and/or r/selfhosted (space them by at least a day if possible). | Reddit | Tailor each body; no identical cross-post. |
| Day 4–5 | LinkedIn ES + Spanish DBA/SQL Server community message; share `/es/` site and `README.es.md`. | Spanish channels | Only where the owner is welcome; disclose author. |
| Day 6–7 | Product Hunt launch. Upload 1280×640 OG card + 4 real screenshots; post the maker first comment; answer comments all day. | Product Hunt | Do not ask for upvotes or coordinate fake accounts. |
| Week 2 (Day 8–10) | Publish follow-up technical post or short blog: what DBA feedback changed, issues filed, next steps. | Blog / X / LinkedIn | Share only substantive updates. |
| Week 2 (Day 10–14) | Triage issues, ship a patch or docs update if needed, respond to every unanswered technical question, update docs/FAQ, thank contributors. | Repo, channels | Re-share only with a real release or meaningful update. |

If a post does not fit a community's rules or the owner is not an established
participant, skip it rather than risk a ban or spam reputation.

## Engagement rules

- **Disclose the author**: "I'm the maintainer", "I built this", "feedback welcome"
  in Show HN, Reddit, Product Hunt and communities.
- **No spam, no vote manipulation**: never ask friends, colleagues, bots or
  communities to upvote; never create duplicate posts across many subreddits in
  one burst; never DM strangers with the link.
- **Answer technical feedback**: say what is supported, what is not, and link the
  relevant doc (`docs/operations/`, `docs/security/`, `docs/features/`). If you do
  not know, say so and follow up in the issue.
- **Do not overstate**: no cloud/enterprise claims, no invented certifications or
  compliance guarantees. Say "designed to help with audit evidence and integrity"
  not "makes you compliant". Be explicit that v1 targets SQL Server, that MFA is
  optional and directory-only, and that the SQLite file is not encrypted as a
  whole.
- **No vendor bashing**: compare design choices neutrally; avoid naming or
  attacking competitors.
- **Handle security reports privately**: point to `SECURITY.md` and GitHub
  Security Advisories; do not ask for exploit details in public threads.
- **Convert feedback to issues**: link the issue when you have one; do not promise
  dates or features you have not planned.
- **Corrections**: edit posts promptly if you made a factual error and say what
  changed. Keep comments professional and brief.
- **Respect platform rules**: HN, Reddit, Product Hunt, LinkedIn and community
  moderation rules win over this kit.

## What to measure

Track privately in a simple spreadsheet; do not publish numbers unless they are
real and verifiable.

| Metric | Where | Notes |
|---|---|---|
| Stars, forks, watchers | GitHub repo | Snapshot daily during launch week, weekly after. |
| Clones and unique cloners | GitHub repo → Insights → Traffic | Requires owner/write access; traffic data has a short retention window. |
| Release asset downloads | GitHub release page / Releases API | Per asset: Windows installer, Linux control plane, Linux agent. This is the best proxy for trial intent. |
| Issues opened / closed | GitHub Issues | Also classify: bug, install, docs, feature request, question. |
| Discussions/PR activity | GitHub Discussions/PRs | Useful for community health, not vanity. |
| Referrers | GitHub Traffic / platform analytics | Reddit/HN/LinkedIn/X/site referrals. |
| Site visits | Only if the owner adds a privacy-friendly counter or hosting analytics | The current static site has no analytics requirement; do not invent numbers without a source. |
| Qualitative feedback | Comments, issues, replies | Record recurring questions and blockers; these become docs/roadmap input. |

Weekly review questions: which channel brought the most *technical* feedback and
downloads? Which questions repeated? What documentation gap or setup friction did
people hit? What should be fixed before the next announcement?

## Post-launch follow-ups

- Answer open technical questions and triage every issue within the first week;
  label reproducible bugs and link them from the original posts.
- Fix the top install/documentation blocker and, if warranted, cut a patch release
  with real notes (no version bump just for marketing).
- Update README/site FAQ with recurring questions (for example: data directory
  protections, backup passphrase, update check, audit script application, MFA
  behavior, Linux/Windows deployment).
- Write one follow-up post only when there is substance: "What DBA feedback
  changed in SQL Audit" or a concrete feature/security write-up.
- Thank contributors publicly if they report useful issues or send fixes.
- Keep the kit updated: refresh the release links, screenshots and metadata for
  the next release; do not recycle old release links in new posts.

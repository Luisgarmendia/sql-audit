# Public launch pack (v0.1.69 docs/marketing)

## Specs
- S1 User request (verbatim): "no yo decia publicar al mundo que exite este sitema" (after clarifying visibility = publicize the system's existence).
- S2 User choices (ask_user_question): audience = "DBAs y seguridad SQL Server"; first deliverable = "Pack completo de lanzamiento".
- S3 Deliverables: (a) commercial landing-style bilingual `README.md` (EN) + `README.es.md` (ES) for DBAs/security SQL Server, accurate features, real screenshots, quickstart, architecture, docs/links; (b) landing site under `site/` (EN + `site/es/`, responsive, accessible, self-contained, no CDNs/external assets, dark console tokens from `design/system.md`, brand logo, real screenshots, architecture diagram, quickstart, links to GitHub Releases/README/docs) deployed by `.github/workflows/pages.yml`; (c) social/OG card image; (d) launch kit under `marketing/launch/`: checklist/strategy, ready-to-post copy EN/ES (Show HN, Reddit r/SQLServer, r/sysadmin, r/selfhosted, LinkedIn EN/ES, X, Product Hunt, Spanish DBA communities, blog outline), 60–90s demo/video script, GitHub metadata suggestions (description/topics/homepage/social preview/discussions); (e) copy real demo screenshots from `/c/Users/LFERNA~1/AppData/Local/Temp/gpCEBIFG/sql-audit-demo/{shots,shots2}` into repo.
- S4 Constraints: no fabricated metrics/users/quotes; honest claims only (v1 targets SQL Server; self-hosted; Windows/Linux; MIT); no code behavior changes; no CHANGELOG/Makefile bump; no commits by writers; screenshots are real product captures (dashboard/alarms/agents/integrity).
- S5 Parent: verify site locally, commit, push main, enable GitHub Pages (Actions), set homepage/topics/discussions, verify published URL; social posting stays human (drafts only).

## Tasks
- T1 (S3a, S3d, S3d-kit) README EN/ES + screenshots under docs/images/screenshots + marketing/launch kit. Writer A.
- T2 (S3b, S3c) `site/` landing EN/ES + assets + OG image + `.github/workflows/pages.yml`. Writer B.
- T3 (S5) Parent verify, commit, push, enable Pages/metadata, verify.

## Log
- L1 User request/choices S1-S2; scope S3-S4; tasks T1-T3.
- L2 Launch pack done and published: commits 2967b1e (README EN/ES, real screenshots, marketing kit), 34d855f (site/ EN+ES, OG image, pages workflow); GitHub Pages enabled (build_type=workflow), deploy run 52001043433 success; verified https://luisgarmendia.github.io/sql-audit/ (200), /es/ (200), /assets/og-image.png (200, 205791 bytes); repo metadata updated (description, homepage, 13 topics, Discussions enabled). Social preview upload + posts remain owner-account actions (drafts in marketing/launch/).

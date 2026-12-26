# Audit detail: dedupe statement text and scrollable SQL (v0.1.68)

## Specs
- S1 User report (verbatim): "muy bien, 2 cosas la sentencia esta dublicada nose porque pero bueno mejor deja un campo asi como el de dato sin procesar que es escroleable esque crese demaciado el dato revisa bien porfa"
- S2 Diagnosis (repo exploration): Desktop detail renders primary SQL (complete/joined) with whitespace_normal and no max-height/scroll (`desktop/src/app.rs:12401-12415`), while raw payload ("DATOS SIN PROCESAR") is already bounded to max_h 260 + overflow_y_scroll + track_scroll (`app.rs:12855-12868`). SQL statement is duplicated in web (`EventDrawer.svelte:317-365` primary, `367-402` part bodies, `404-456` group base) and desktop (`statement_section` parts at 12464-12498, `group_section` base at 12572-12606): when complete/joined SQL is primary, each part text repeats it; when group base SQL equals primary (parent group or same normalized text), it renders again. Web `.statement` already has max-height 196 + overflow auto, but duplicates remain; desktop SQL has no height bound/scroll so long SQL makes the detail grow huge.
- S3 Requirement: (a) **No duplicate SQL**: event detail (web + desktop) renders the statement text once. When primary full/joined SQL is displayed, split parts show only metadata/numbering/spans/badges (no full part text repeated); group base SQL is not rendered again when it is the same as the primary statement or when the group role is parent (child detail may still show parent group base since it differs); keep children list, warnings, parts numbering/offsets and copy-SQL behavior. (b) **Scrollable SQL field**: primary SQL (and any secondary SQL block that can grow, e.g. group base/child SQL) uses a bounded max-height scrollable box styled like the raw "Datos sin procesar" block, so long statements scroll inside the field instead of expanding the detail. Raw JSON section stays bounded/scrollable as it is. Both web and desktop.
- S4 Scope: web `EventDrawer.svelte`/`app.css` + tests; desktop `app.rs` detail + helpers/tests; docs minimal if needed; release notes v0.1.68. No backend/API changes.

## Tasks
- T1 (S3) Web: dedupe parts/group base SQL, bounded scrollable SQL blocks, tests. Commit separately.
- T2 (S3) Desktop: dedupe parts/group base SQL, bounded scrollable SQL blocks like raw, tests. Commit separately.
- T3 (S1, S4) Notes/bump v0.1.68, bundle, closure suites and publish. Parent.

## Log
- L1 User report verbatim (S1); diagnosis S2; requirements S3-S4 and tasks T1-T3.
- L2 T1 web done f482a56 + bundle 3b7c085 (505 web tests); T2 desktop done cb? latest commit (lib 393, bin 403); notes/bump/publish pending.

- L3 v0.1.68 published: commits deda81d (spec), f482a56 + 3b7c085 (web fix + bundle), 3cd3194 (desktop fix), c0900ec (tracking), fd4679d/d113993/b4953e5 (notes/bump/docs); ci-linux green on b4953e5; tag v0.1.68; Release success 12m34s; gh release v0.1.68 9 assets verified.

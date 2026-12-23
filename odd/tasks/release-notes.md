# Release notes users can read
Published releases show no improvements: `--generate-notes` only lists pull requests and recent versions went straight to main.

## Specs
- **S1 Source**: `CHANGELOG.md` at the repo root, in Spanish, one section per version (`## [0.1.43] - YYYY-MM-DD`) grouped as Novedades, Mejoras, Correcciones, Antes de actualizar. Written for the people who use the product, not commit messages. Backfilled for 0.1.39 to 0.1.42.
- **S2 GitHub release**: the workflow publishes that version's section as the release body, plus the compare link. A tag whose section is missing or empty fails early, before building anything. Re-running a release updates the body.
- **S3 In the app**: the signed `latest.json` carries the notes of recent versions, so an installation that skipped versions sees everything it will get. Installed older versions must keep accepting the manifest and updating.
- **S4 Consoles**: the update notice on web and desktop has "Ver novedades" with the notes of every version newer than the installed one, before updating, and after updating the notes of the installed version stay reachable from the version number. Notes render as text and simple lists, never as raw HTML.
- **S5 Habit**: the release instructions and skill say to add the section in the same change that bumps the version.

## Tasks
- [x] T1 S1, S2, S3, S5 changelog, workflow, manifest and API - worker + verifier - commit:
- [x] T2 S4 web - worker - commit:
- [x] T3 S4 desktop - worker - commit:

## Log
- L1 User request: "lo que veo que en las release no se ven los cambios al momento de publicar o las mejoras como podemos mejorar eso"

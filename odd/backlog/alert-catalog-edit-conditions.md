# Alert catalog: edit the conditions of an active rule

Requested by the user, for after 0.1.45. Covers web, desktop and server.

- Add an "editar" button to the active entries of Recomendadas.
- Make `after_failures`, `outside_schedule`, `first_seen` and `rows_over` editable
  in the rule without deleting it. Today they are read-only text in
  `web/src/lib/RuleForm.svelte`.
- Desktop counterpart: `desktop/src/app/recommended_view.rs`.
- Deleting the `newhost` rule also deletes `alarm_first_seen`; editing must keep it.

## CI maintenance (separate work)

- Move GitHub actions off Node.js 20, on its own branch, with the release dry run.

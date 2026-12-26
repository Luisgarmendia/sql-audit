pub static ES: &[(&str, &str)] = &[
    (
        "integrity_view.seals_load_failed",
        "No se pudieron cargar los sellos: {message}",
    ),
    (
        "integrity_view.reconciliation_load_failed",
        "No se pudo cargar la reconciliación: {message}",
    ),
    (
        "integrity_view.empty_instances_title",
        "Sin instancias registradas",
    ),
    (
        "integrity_view.empty_instances_detail",
        "Agrega una instancia para listar sellos, verificar y sellar horas cerradas.",
    ),
    ("integrity_view.empty_seals", "Sin sellos aún."),
    (
        "integrity_view.empty_reconciliation",
        "Sin reconciliación aún.",
    ),
    ("integrity_view.seals_none", "Sellos: —"),
    (
        "integrity_view.seals_zero",
        "Sellos: 0 · último sello: —",
    ),
    (
        "integrity_view.seals_summary",
        "Sellos: {count} · último sello: {last}",
    ),
    (
        "integrity_view.seal_success",
        "Periodos sellados: {count}.",
    ),
    (
        "integrity_view.verify_valid",
        "Válida: {count} periodos sellados verificados.",
    ),
    (
        "integrity_view.verify_mismatch",
        "Discrepancias encontradas: {count}",
    ),
    (
        "integrity_view.mismatch_event_count",
        "cantidad de eventos distinta (eventos agregados o eliminados)",
    ),
    (
        "integrity_view.mismatch_hash",
        "hash distinto (evento modificado)",
    ),
    (
        "integrity_view.mismatch_prev_hash",
        "hash anterior distinto (cadena discontinua)",
    ),
    ("integrity_view.mismatch_unknown", "motivo desconocido"),
    ("integrity_view.sealing", "Sellando…"),
    ("integrity_view.seal_now", "Sellar ahora"),
    ("integrity_view.reconciliation_ok", "ok"),
    ("integrity_view.reconciliation_missing", "falta"),
    ("integrity_view.reconciliation_surplus", "sobra"),
    ("integrity_view.summary_ok", "ok (sin diferencias)"),
    ("integrity_view.summary_differences", "con diferencias"),
    (
        "integrity_view.summary_line",
        "{files} archivos · {delivered} entregadas · {stored} guardadas · {state}",
    ),
    (
        "integrity_view.started",
        "Arranque del agente: {time}",
    ),
    (
        "integrity_view.seal_error",
        "No se pudo sellar: {message}",
    ),
    (
        "integrity_view.verify_error",
        "No se pudieron verificar los sellos: {message}",
    ),
    (
        "integrity_view.status_line",
        "vista: integridad · instancia: {instance} · sellos: {seals}",
    ),
    (
        "integrity_view.subtitle_instance",
        "instancia {id} · zona {zone}",
    ),
    (
        "integrity_view.subtitle_none",
        "sin instancias registradas",
    ),
    ("integrity_view.title", "INTEGRIDAD"),
    (
        "integrity_view.hint",
        "i instancia · s sellar (admin) · e exportar JSON · v verificar · r actualizar · j/k fila · F2 tema",
    ),
    ("integrity_view.filter_instance", "instancia"),
    ("integrity_view.no_instances", "sin instancias"),
    ("integrity_view.export_json", "Exportar JSON"),
    ("integrity_view.exporting", "Exportando…"),
    ("integrity_view.exported", "Sellos exportados: {name}"),
    (
        "integrity_view.export_error",
        "No se pudieron exportar los sellos: {message}",
    ),
    ("integrity_view.verifying", "Verificando…"),
    ("integrity_view.verify", "Verificar"),
    ("integrity_view.refresh_loading", "↻ Cargando…"),
    ("integrity_view.refresh", "↻ Actualizar (r)"),
    (
        "integrity_view.missing_hours",
        "Horas cerradas sin sello: {count}",
    ),
    ("integrity_view.head_period", "PERIODO"),
    ("integrity_view.head_events", "EVENTOS"),
    ("integrity_view.retry", "↻ Reintentar"),
    ("integrity_view.loading_seals", "Cargando sellos…"),
    (
        "integrity_view.seals_title",
        "SELLOS · periodo ({zone})",
    ),
    (
        "integrity_view.reconciliation_title",
        "RECONCILIACIÓN",
    ),
    (
        "integrity_view.loading_reconciliation",
        "Cargando reconciliación…",
    ),
    ("integrity_view.head_file", "ARCHIVO"),
    ("integrity_view.head_delivered", "ENTREGADAS"),
    ("integrity_view.head_stored", "GUARDADAS"),
    ("integrity_view.head_difference", "DIFERENCIA"),
    ("integrity_view.head_status", "ESTADO"),
];

pub static EN: &[(&str, &str)] = &[
    (
        "integrity_view.seals_load_failed",
        "Could not load seals: {message}",
    ),
    (
        "integrity_view.reconciliation_load_failed",
        "Could not load reconciliation: {message}",
    ),
    (
        "integrity_view.empty_instances_title",
        "No registered instances",
    ),
    (
        "integrity_view.empty_instances_detail",
        "Add an instance to list seals, verify and seal closed hours.",
    ),
    ("integrity_view.empty_seals", "No seals yet."),
    ("integrity_view.empty_reconciliation", "No reconciliation yet."),
    ("integrity_view.seals_none", "Seals: —"),
    (
        "integrity_view.seals_zero",
        "Seals: 0 · last seal: —",
    ),
    (
        "integrity_view.seals_summary",
        "Seals: {count} · last seal: {last}",
    ),
    (
        "integrity_view.seal_success",
        "Periods sealed: {count}.",
    ),
    (
        "integrity_view.verify_valid",
        "Valid: {count} sealed periods verified.",
    ),
    (
        "integrity_view.verify_mismatch",
        "Mismatches found: {count}",
    ),
    (
        "integrity_view.mismatch_event_count",
        "different event count (events added or removed)",
    ),
    (
        "integrity_view.mismatch_hash",
        "different hash (event modified)",
    ),
    (
        "integrity_view.mismatch_prev_hash",
        "different previous hash (broken chain)",
    ),
    ("integrity_view.mismatch_unknown", "unknown reason"),
    ("integrity_view.sealing", "Sealing…"),
    ("integrity_view.seal_now", "Seal now"),
    ("integrity_view.reconciliation_ok", "ok"),
    ("integrity_view.reconciliation_missing", "missing"),
    ("integrity_view.reconciliation_surplus", "surplus"),
    ("integrity_view.summary_ok", "ok (no differences)"),
    ("integrity_view.summary_differences", "with differences"),
    (
        "integrity_view.summary_line",
        "{files} files · {delivered} delivered · {stored} stored · {state}",
    ),
    (
        "integrity_view.started",
        "Agent start: {time}",
    ),
    (
        "integrity_view.seal_error",
        "Could not seal: {message}",
    ),
    (
        "integrity_view.verify_error",
        "Could not verify seals: {message}",
    ),
    (
        "integrity_view.status_line",
        "view: integrity · instance: {instance} · seals: {seals}",
    ),
    (
        "integrity_view.subtitle_instance",
        "instance {id} · zone {zone}",
    ),
    (
        "integrity_view.subtitle_none",
        "no registered instances",
    ),
    ("integrity_view.title", "INTEGRITY"),
    (
        "integrity_view.hint",
        "i instance · s seal (admin) · e export JSON · v verify · r refresh · j/k row · F2 theme",
    ),
    ("integrity_view.filter_instance", "instance"),
    ("integrity_view.no_instances", "no instances"),
    ("integrity_view.export_json", "Export JSON"),
    ("integrity_view.exporting", "Exporting…"),
    ("integrity_view.exported", "Seals exported: {name}"),
    (
        "integrity_view.export_error",
        "Could not export seals: {message}",
    ),
    ("integrity_view.verifying", "Verifying…"),
    ("integrity_view.verify", "Verify"),
    ("integrity_view.refresh_loading", "↻ Loading…"),
    ("integrity_view.refresh", "↻ Refresh (r)"),
    (
        "integrity_view.missing_hours",
        "Closed hours without a seal: {count}",
    ),
    ("integrity_view.head_period", "PERIOD"),
    ("integrity_view.head_events", "EVENTS"),
    ("integrity_view.retry", "↻ Retry"),
    ("integrity_view.loading_seals", "Loading seals…"),
    (
        "integrity_view.seals_title",
        "SEALS · period ({zone})",
    ),
    ("integrity_view.reconciliation_title", "RECONCILIATION"),
    (
        "integrity_view.loading_reconciliation",
        "Loading reconciliation…",
    ),
    ("integrity_view.head_file", "FILE"),
    ("integrity_view.head_delivered", "DELIVERED"),
    ("integrity_view.head_stored", "STORED"),
    ("integrity_view.head_difference", "DIFFERENCE"),
    ("integrity_view.head_status", "STATUS"),
];

pub static ES: &[(&str, &str)] = &[
    ("archive_model.index_building", "construyendo {percent}%"),
    ("archive_model.index_ready", "listo"),
    (
        "archive_model.index_unavailable",
        "no disponible (búsqueda por subcadena)",
    ),
    ("archive_model.index_no_data", "sin datos"),
    (
        "archive_model.late_rows_one",
        "1 evento de días ya archivados pendiente de segmento tardío",
    ),
    (
        "archive_model.late_rows_many",
        "{count} eventos de días ya archivados pendientes de segmento tardío",
    ),
    (
        "archive_model.key_unavailable",
        "Clave de firma no disponible: {error}",
    ),
    ("archive_model.key_available", "Clave de firma: disponible"),
    (
        "archive_model.destination_required",
        "Indica la carpeta de destino para activar el archivado",
    ),
    ("archive_model.unit_late_segment", "segmento tardío {segment}"),
    ("archive_model.unit_full_day", "día completo"),
    ("archive_model.rows_one", "1 fila"),
    ("archive_model.rows_many", "{count} filas"),
    ("archive_model.status_verified", "verificado"),
    (
        "archive_model.status_archived",
        "archivado (sin verificar)",
    ),
    ("archive_model.status_failed", "fallido"),
    ("archive_model.status_failed_reason", "fallido: {reason}"),
    ("archive_model.verify_file_one", "archivo"),
    ("archive_model.verify_file_many", "archivos"),
    (
        "archive_model.verify_ok",
        "{day}: verificación correcta ({total} {noun})",
    ),
    (
        "archive_model.verify_failed",
        "{day}: la verificación falló",
    ),
    (
        "archive_model.verify_partial",
        "{day}: {failed} de {total} archivos fallaron la verificación",
    ),
    (
        "archive_model.file_skipped",
        "– {unit} · no exportado, nada que verificar",
    ),
    (
        "archive_model.file_ok",
        "✓ {unit} · {rows} · verificado",
    ),
    (
        "archive_model.verify_failed_short",
        "falló la verificación",
    ),
    (
        "archive_model.range_missing_days",
        "Indica los días «Desde» y «Hasta» (AAAA-MM-DD)",
    ),
    (
        "archive_model.range_bad_format",
        "Los días deben tener el formato AAAA-MM-DD",
    ),
    (
        "archive_model.range_order",
        "«Desde» no puede ser posterior a «Hasta»",
    ),
    (
        "archive_model.range_max_days",
        "El rango no puede superar {max} días",
    ),
    ("archive_model.event_one", "evento"),
    ("archive_model.event_many", "eventos"),
    (
        "archive_model.banner",
        "DATOS ARCHIVADOS (solo lectura) · {from} → {to} · {rows} {events}",
    ),
    (
        "archive_model.parse_error",
        "Respuesta de {what} no válida del plano de control: {error}",
    ),
    ("archive_model.what_archive", "archivado"),
    ("archive_model.what_days", "días archivados"),
    ("archive_model.what_verify", "verificación"),
    ("archive_model.what_consult", "consulta de archivo"),
];

pub static EN: &[(&str, &str)] = &[
    ("archive_model.index_building", "building {percent}%"),
    ("archive_model.index_ready", "ready"),
    (
        "archive_model.index_unavailable",
        "unavailable (substring search)",
    ),
    ("archive_model.index_no_data", "no data"),
    (
        "archive_model.late_rows_one",
        "1 event from archived days pending late segment",
    ),
    (
        "archive_model.late_rows_many",
        "{count} events from archived days pending late segment",
    ),
    (
        "archive_model.key_unavailable",
        "Signing key unavailable: {error}",
    ),
    ("archive_model.key_available", "Signing key: available"),
    (
        "archive_model.destination_required",
        "Specify a destination folder to enable archiving",
    ),
    ("archive_model.unit_late_segment", "late segment {segment}"),
    ("archive_model.unit_full_day", "full day"),
    ("archive_model.rows_one", "1 row"),
    ("archive_model.rows_many", "{count} rows"),
    ("archive_model.status_verified", "verified"),
    (
        "archive_model.status_archived",
        "archived (unverified)",
    ),
    ("archive_model.status_failed", "failed"),
    ("archive_model.status_failed_reason", "failed: {reason}"),
    ("archive_model.verify_file_one", "file"),
    ("archive_model.verify_file_many", "files"),
    (
        "archive_model.verify_ok",
        "{day}: verification passed ({total} {noun})",
    ),
    (
        "archive_model.verify_failed",
        "{day}: verification failed",
    ),
    (
        "archive_model.verify_partial",
        "{day}: {failed} of {total} files failed verification",
    ),
    (
        "archive_model.file_skipped",
        "– {unit} · not exported, nothing to verify",
    ),
    (
        "archive_model.file_ok",
        "✓ {unit} · {rows} · verified",
    ),
    (
        "archive_model.verify_failed_short",
        "verification failed",
    ),
    (
        "archive_model.range_missing_days",
        "Specify the «From» and «To» days (YYYY-MM-DD)",
    ),
    (
        "archive_model.range_bad_format",
        "Days must use the YYYY-MM-DD format",
    ),
    (
        "archive_model.range_order",
        "«From» cannot be later than «To»",
    ),
    (
        "archive_model.range_max_days",
        "The range cannot exceed {max} days",
    ),
    ("archive_model.event_one", "event"),
    ("archive_model.event_many", "events"),
    (
        "archive_model.banner",
        "ARCHIVED DATA (read-only) · {from} → {to} · {rows} {events}",
    ),
    (
        "archive_model.parse_error",
        "Invalid {what} response from the control plane: {error}",
    ),
    ("archive_model.what_archive", "archive"),
    ("archive_model.what_days", "archived days"),
    ("archive_model.what_verify", "verification"),
    ("archive_model.what_consult", "archive query"),
];

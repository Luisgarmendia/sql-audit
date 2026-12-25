pub static ES: &[(&str, &str)] = &[
    ("archive_view.field_destination", "Carpeta de destino"),
    ("archive_view.field_from", "Desde (AAAA-MM-DD)"),
    ("archive_view.field_to", "Hasta (AAAA-MM-DD)"),
    (
        "archive_view.saved",
        "Configuración del archivo guardada.",
    ),
    ("archive_view.key_saved", "Clave pública guardada: {path}"),
    (
        "archive_view.close_session_failed",
        "No se pudo cerrar la sesión del archivo; caduca sola a los 30 minutos.",
    ),
    (
        "archive_view.session_expired",
        "La sesión del archivo caducó o se cerró. Se muestran de nuevo los datos en vivo.",
    ),
    (
        "archive_view.banner_note",
        "{banner} · No son eventos en vivo; los filtros aplican solo al archivo.",
    ),
    (
        "archive_view.leave_archived",
        "Salir de la vista archivada",
    ),
    ("archive_view.hint_loading", "actualizando…"),
    (
        "archive_view.hint",
        "días fuera de la ventana en caliente, firmados y fuera de SQLite",
    ),
    ("archive_view.title", "ARCHIVO"),
    (
        "archive_view.load_error",
        "No se pudo cargar la configuración del archivo: {error} · r reintenta",
    ),
    (
        "archive_view.loading",
        "Cargando configuración del archivo…",
    ),
    (
        "archive_view.toggle",
        "{mark} Archivo en frío {state}",
    ),
    ("archive_view.state_enabled", "activado"),
    ("archive_view.state_disabled", "desactivado"),
    ("archive_view.saving", "Guardando…"),
    ("archive_view.save", "Guardar"),
    (
        "archive_view.destination_note",
        "Ruta local absoluta o recurso UNC (D:\\Archivo o \\\\servidor\\recurso\\auditoria). controld la comprueba escribiendo, leyendo y borrando un archivo pequeño con la cuenta del servicio. Los días anteriores a los «días en caliente» se archivan antes de borrarse de SQLite.",
    ),
    ("archive_view.downloading", "Descargando…"),
    ("archive_view.download_key", "Descargar clave pública"),
    (
        "archive_view.key_note",
        "Los auditores verifican las firmas de los manifiestos con esta clave pública Ed25519 (PEM).",
    ),
    (
        "archive_view.key_restore_note",
        "Restaura el archive-signing.key.enc original y la clave maestra; no se puede firmar hasta entonces.",
    ),
    ("archive_view.days_title", "DÍAS ARCHIVADOS (UTC)"),
    (
        "archive_view.days_error",
        "No se pudieron cargar los días archivados: {error}",
    ),
    (
        "archive_view.days_empty",
        "Aún no hay días archivados.",
    ),
    ("archive_view.verifying", "Verificando…"),
    ("archive_view.verify", "Verificar"),
    ("archive_view.location", "ubicación: {location}"),
    ("archive_view.prev", "‹ Anterior"),
    ("archive_view.next", "Siguiente ›"),
    ("archive_view.range_of", "{from}–{to} de {total}"),
    (
        "archive_view.verify_failed",
        "No se pudo verificar {day}: {error}",
    ),
    (
        "archive_view.consult_title",
        "CONSULTAR DÍAS ARCHIVADOS (UTC)",
    ),
    ("archive_view.loading_short", "Cargando…"),
    ("archive_view.consult", "Consultar"),
    (
        "archive_view.open_archived",
        "Abrir registro archivado",
    ),
    ("archive_view.close_session", "Cerrar sesión"),
    (
        "archive_view.consult_note",
        "Carga los días elegidos (máximo 31) en solo lectura en una base temporal y abre el registro de auditoría sobre ellos. Los datos en vivo no cambian; la sesión caduca a los 30 minutos sin uso.",
    ),
    ("archive_view.dest_placeholder", "D:\\ArchivoAuditoria"),
];

pub static EN: &[(&str, &str)] = &[
    ("archive_view.field_destination", "Destination folder"),
    ("archive_view.field_from", "From (YYYY-MM-DD)"),
    ("archive_view.field_to", "To (YYYY-MM-DD)"),
    ("archive_view.saved", "Archive settings saved."),
    ("archive_view.key_saved", "Public key saved: {path}"),
    (
        "archive_view.close_session_failed",
        "Could not close the archive session; it expires on its own after 30 minutes.",
    ),
    (
        "archive_view.session_expired",
        "The archive session expired or was closed. Showing live data again.",
    ),
    (
        "archive_view.banner_note",
        "{banner} · These are not live events; filters apply only to the archive.",
    ),
    ("archive_view.leave_archived", "Leave archived view"),
    ("archive_view.hint_loading", "refreshing…"),
    (
        "archive_view.hint",
        "days outside the hot window, signed and outside SQLite",
    ),
    ("archive_view.title", "ARCHIVE"),
    (
        "archive_view.load_error",
        "Could not load archive settings: {error} · r retries",
    ),
    ("archive_view.loading", "Loading archive settings…"),
    ("archive_view.toggle", "{mark} Cold archive {state}"),
    ("archive_view.state_enabled", "enabled"),
    ("archive_view.state_disabled", "disabled"),
    ("archive_view.saving", "Saving…"),
    ("archive_view.save", "Save"),
    (
        "archive_view.destination_note",
        "Absolute local path or UNC resource (D:\\Archive or \\\\server\\share\\audit). controld checks it by writing, reading and deleting a small file with the service account. Days older than the hot window are archived before being deleted from SQLite.",
    ),
    ("archive_view.downloading", "Downloading…"),
    ("archive_view.download_key", "Download public key"),
    (
        "archive_view.key_note",
        "Auditors verify manifest signatures with this Ed25519 public key (PEM).",
    ),
    (
        "archive_view.key_restore_note",
        "Restore the original archive-signing.key.enc and the master key; signing is not possible until then.",
    ),
    ("archive_view.days_title", "ARCHIVED DAYS (UTC)"),
    (
        "archive_view.days_error",
        "Could not load archived days: {error}",
    ),
    ("archive_view.days_empty", "No archived days yet."),
    ("archive_view.verifying", "Verifying…"),
    ("archive_view.verify", "Verify"),
    ("archive_view.location", "location: {location}"),
    ("archive_view.prev", "‹ Previous"),
    ("archive_view.next", "Next ›"),
    ("archive_view.range_of", "{from}–{to} of {total}"),
    (
        "archive_view.verify_failed",
        "Could not verify {day}: {error}",
    ),
    ("archive_view.consult_title", "QUERY ARCHIVED DAYS (UTC)"),
    ("archive_view.loading_short", "Loading…"),
    ("archive_view.consult", "Query"),
    ("archive_view.open_archived", "Open archived log"),
    ("archive_view.close_session", "Close session"),
    (
        "archive_view.consult_note",
        "Loads the selected days (up to 31) read-only into a temporary database and opens the audit log over them. Live data is unchanged; the session expires after 30 minutes of inactivity.",
    ),
    ("archive_view.dest_placeholder", "D:\\AuditArchive"),
];

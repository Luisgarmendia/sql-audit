pub static ES: &[(&str, &str)] = &[
    (
        "zone_view.preview_time",
        "Hora actual en {zone}: {time} ({offset})",
    ),
    ("zone_view.preview_time_none", "Hora actual en {zone}: —"),
    ("zone_view.saved", "Zona horaria guardada"),
    ("zone_view.save_failed", "No se pudo guardar: {error}"),
    ("zone_view.title", "ZONA HORARIA"),
    (
        "zone_view.subtitle",
        "en la que todas las consolas muestran las horas",
    ),
    ("zone_view.current_zone", "Zona actual"),
    ("zone_view.search_placeholder", "buscar zona (z)…"),
    (
        "zone_view.list_failed",
        "No se pudo cargar la lista: {error}",
    ),
    ("zone_view.retry", "Reintentar (r)"),
    ("zone_view.loading", "Cargando zonas…"),
    ("zone_view.no_matches", "Ninguna zona coincide."),
    ("zone_view.saving", "Guardando…"),
    ("zone_view.save", "Guardar (Enter)"),
    ("zone_view.list_hints", "↑↓ elige · Esc descarta"),
    (
        "zone_view.admin_only",
        "Solo un administrador puede cambiarla.",
    ),
];

pub static EN: &[(&str, &str)] = &[
    (
        "zone_view.preview_time",
        "Current time in {zone}: {time} ({offset})",
    ),
    ("zone_view.preview_time_none", "Current time in {zone}: —"),
    ("zone_view.saved", "Time zone saved"),
    ("zone_view.save_failed", "Could not save: {error}"),
    ("zone_view.title", "TIME ZONE"),
    ("zone_view.subtitle", "used by every console to show times"),
    ("zone_view.current_zone", "Current time zone"),
    ("zone_view.search_placeholder", "search time zone (z)…"),
    ("zone_view.list_failed", "Could not load the list: {error}"),
    ("zone_view.retry", "Retry (r)"),
    ("zone_view.loading", "Loading time zones…"),
    ("zone_view.no_matches", "No time zone matches."),
    ("zone_view.saving", "Saving…"),
    ("zone_view.save", "Save (Enter)"),
    ("zone_view.list_hints", "↑↓ select · Esc discard"),
    ("zone_view.admin_only", "Only an administrator can change it."),
];

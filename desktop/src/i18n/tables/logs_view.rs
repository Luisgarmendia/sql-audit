pub static ES: &[(&str, &str)] = &[
    ("logs_view.level_all", "todos"),
    (
        "logs_view.unsupported_search",
        "Este servidor no admite la búsqueda de registros; actualiza el plano de control.",
    ),
    (
        "logs_view.empty_no_search_title",
        "Ningún registro coincide con la búsqueda",
    ),
    (
        "logs_view.empty_no_search_detail",
        "Pulsa Esc para limpiarla, o cambia la instancia o el nivel.",
    ),
    (
        "logs_view.empty_no_match_title",
        "Ningún registro coincide con los filtros",
    ),
    (
        "logs_view.empty_no_match_detail",
        "Cambia la instancia o el nivel, o limpia los filtros con Esc.",
    ),
    (
        "logs_view.empty_no_data_title",
        "Aún no hay registros de agentes",
    ),
    (
        "logs_view.empty_no_data_detail",
        "Los agentes envían sus líneas de registro al plano de control; aparecerán aquí.",
    ),
    ("logs_view.instance_all", "todas"),
    (
        "logs_view.status_line",
        "vista: registros de agentes · {loaded} de {total} · nivel: {level} · instancia: {instance} · página: {limit}",
    ),
    (
        "logs_view.instance_all_plural",
        "todas las instancias",
    ),
    ("logs_view.title", "REGISTROS DE AGENTES"),
    (
        "logs_view.subtitle",
        "{loaded} cargados de {total} · actualización automática cada 15 s",
    ),
    (
        "logs_view.hint",
        "j/k fila · g/G inicio/fin · RePág/AvPág página · r actualizar · / buscar (Enter aplica) · Esc limpia filtros · F2 tema",
    ),
    (
        "logs_view.search_placeholder",
        "buscar en mensaje o componente…",
    ),
    ("logs_view.filter_instance", "instancia"),
    ("logs_view.filter_level", "nivel"),
    ("logs_view.filter_limit", "por página"),
    (
        "logs_view.selected",
        "seleccionado {pos}/{total} · {target}",
    ),
    ("logs_view.list_title", "REGISTROS"),
    ("logs_view.head_time", "HORA"),
    ("logs_view.head_level", "NIVEL"),
    ("logs_view.head_instance", "INSTANCIA"),
    ("logs_view.head_target", "OBJETIVO"),
    ("logs_view.head_message", "MENSAJE"),
    ("logs_view.loading_title", "Cargando registros…"),
    (
        "logs_view.loading_detail",
        "Consultando los registros de agentes del plano de control.",
    ),
    ("logs_view.load_more", "Cargar más"),
    ("logs_view.loading_more", "cargando más…"),
    ("logs_view.refreshing", "actualizando…"),
    ("logs_view.new_count", "{count} nuevos"),
    ("logs_view.refresh_error", "error de actualización"),
    ("logs_view.retry", "Reintentar (r)"),
];

pub static EN: &[(&str, &str)] = &[
    ("logs_view.level_all", "all"),
    (
        "logs_view.unsupported_search",
        "This server does not support log search; upgrade the control plane.",
    ),
    (
        "logs_view.empty_no_search_title",
        "No logs match the search",
    ),
    (
        "logs_view.empty_no_search_detail",
        "Press Esc to clear it, or change the instance or level.",
    ),
    (
        "logs_view.empty_no_match_title",
        "No logs match the filters",
    ),
    (
        "logs_view.empty_no_match_detail",
        "Change the instance or level, or clear the filters with Esc.",
    ),
    ("logs_view.empty_no_data_title", "No agent logs yet"),
    (
        "logs_view.empty_no_data_detail",
        "Agents send their log lines to the control plane; they will appear here.",
    ),
    ("logs_view.instance_all", "all"),
    (
        "logs_view.status_line",
        "view: agent logs · {loaded} of {total} · level: {level} · instance: {instance} · page: {limit}",
    ),
    ("logs_view.instance_all_plural", "all instances"),
    ("logs_view.title", "AGENT LOGS"),
    (
        "logs_view.subtitle",
        "{loaded} loaded of {total} · auto-refresh every 15 s",
    ),
    (
        "logs_view.hint",
        "j/k row · g/G start/end · PgUp/PgDn page · r refresh · / search (Enter applies) · Esc clears filters · F2 theme",
    ),
    (
        "logs_view.search_placeholder",
        "search message or component…",
    ),
    ("logs_view.filter_instance", "instance"),
    ("logs_view.filter_level", "level"),
    ("logs_view.filter_limit", "per page"),
    (
        "logs_view.selected",
        "selected {pos}/{total} · {target}",
    ),
    ("logs_view.list_title", "LOGS"),
    ("logs_view.head_time", "TIME"),
    ("logs_view.head_level", "LEVEL"),
    ("logs_view.head_instance", "INSTANCE"),
    ("logs_view.head_target", "TARGET"),
    ("logs_view.head_message", "MESSAGE"),
    ("logs_view.loading_title", "Loading logs…"),
    (
        "logs_view.loading_detail",
        "Querying agent logs from the control plane.",
    ),
    ("logs_view.load_more", "Load more"),
    ("logs_view.loading_more", "loading more…"),
    ("logs_view.refreshing", "refreshing…"),
    ("logs_view.new_count", "{count} new"),
    ("logs_view.refresh_error", "refresh error"),
    ("logs_view.retry", "Retry (r)"),
];

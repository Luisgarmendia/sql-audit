pub static ES: &[(&str, &str)] = &[
    ("timeline_view.no_date", "sin fecha"),
    (
        "timeline_view.event_details",
        "base de datos: {database} · objeto: {object}",
    ),
    (
        "timeline_view.scope_required",
        "Indique una cuenta o una IP de cliente para ver la línea de tiempo",
    ),
    ("timeline_view.all_instances", "todas las instancias"),
    ("timeline_view.title", "LÍNEA DE TIEMPO"),
    (
        "timeline_view.subtitle",
        "cuenta: {principal} · IP/host: {host} · {scope} · {range}",
    ),
    (
        "timeline_view.hint",
        "cuenta o IP (al menos una) · Enter buscar · Tab campo · j/k fila · Enter detalle · i instancia · t rango · Av/RePág página · r actualizar",
    ),
    ("timeline_view.account_label", "Cuenta"),
    ("timeline_view.account_placeholder", "principal (p. ej. sa)…"),
    ("timeline_view.host_placeholder", "IP o host cliente…"),
    ("timeline_view.all_scope_short", "todas"),
    ("timeline_view.range_button", "rango: {range}"),
    ("timeline_view.search", "Buscar (Enter)"),
    ("timeline_view.instance_filter", "instancia"),
    ("timeline_view.prev_page", "‹ Anterior"),
    ("timeline_view.next_page", "Siguiente ›"),
    ("timeline_view.page_summary", "{showing} · {count} eventos"),
    (
        "timeline_view.truncated",
        "▲ truncado: hay {count} eventos en total; use Siguiente › o acote el rango",
    ),
    ("timeline_view.loading", "Cargando línea de tiempo…"),
    ("timeline_view.empty_title", "Línea de tiempo"),
    (
        "timeline_view.empty_help",
        "Escriba una cuenta o una IP de cliente, elija instancia y rango, y pulse Enter o Buscar.",
    ),
    ("timeline_view.no_events_title", "Sin eventos en este rango"),
    (
        "timeline_view.no_events_help",
        "Pruebe otro rango o instancia, o verifique la cuenta/IP.",
    ),
    ("timeline_view.day_events", "{count} eventos"),
    ("timeline_view.success", "éxito"),
    ("timeline_view.failed", "fallido"),
];

pub static EN: &[(&str, &str)] = &[
    ("timeline_view.no_date", "no date"),
    (
        "timeline_view.event_details",
        "database: {database} · object: {object}",
    ),
    (
        "timeline_view.scope_required",
        "Enter an account or a client IP to see the timeline",
    ),
    ("timeline_view.all_instances", "all instances"),
    ("timeline_view.title", "TIMELINE"),
    (
        "timeline_view.subtitle",
        "account: {principal} · IP/host: {host} · {scope} · {range}",
    ),
    (
        "timeline_view.hint",
        "account or IP (at least one) · Enter search · Tab field · j/k row · Enter detail · i instance · t range · PgUp/PgDn page · r refresh",
    ),
    ("timeline_view.account_label", "Account"),
    ("timeline_view.account_placeholder", "principal (e.g. sa)…"),
    ("timeline_view.host_placeholder", "client IP or host…"),
    ("timeline_view.all_scope_short", "all"),
    ("timeline_view.range_button", "range: {range}"),
    ("timeline_view.search", "Search (Enter)"),
    ("timeline_view.instance_filter", "instance"),
    ("timeline_view.prev_page", "‹ Previous"),
    ("timeline_view.next_page", "Next ›"),
    ("timeline_view.page_summary", "{showing} · {count} events"),
    (
        "timeline_view.truncated",
        "▲ truncated: there are {count} events in total; use Next › or narrow the range",
    ),
    ("timeline_view.loading", "Loading timeline…"),
    ("timeline_view.empty_title", "Timeline"),
    (
        "timeline_view.empty_help",
        "Type an account or a client IP, choose an instance and range, and press Enter or Search.",
    ),
    ("timeline_view.no_events_title", "No events in this range"),
    (
        "timeline_view.no_events_help",
        "Try another range or instance, or check the account/IP.",
    ),
    ("timeline_view.day_events", "{count} events"),
    ("timeline_view.success", "success"),
    ("timeline_view.failed", "failed"),
];

pub static ES: &[(&str, &str)] = &[
    ("channels_model.no_recipients", "sin destinatarios"),
    ("channels_model.no_url", "sin URL"),
    ("channels_model.configured", "configurada"),
    ("channels_model.configured_host", "configurada · {host}"),
    (
        "channels_model.invalid_channels_response",
        "Respuesta de canales no válida: {err}",
    ),
    ("channels_model.status_sent", "enviado"),
    ("channels_model.status_failed", "fallido"),
    ("channels_model.status_suppressed", "suprimido"),
    ("channels_model.source_alarm", "alarma"),
    ("channels_model.source_health", "salud"),
    ("channels_model.source_test", "prueba"),
    ("channels_model.channel_deleted", "(canal eliminado)"),
    (
        "channels_model.invalid_deliveries_response",
        "Respuesta de envíos no válida: {err}",
    ),
    ("channels_model.no_deliveries", "sin envíos"),
    ("channels_model.test_sent", "«{name}»: enviado"),
    (
        "channels_model.test_failed",
        "«{name}»: falló ({category}){detail}",
    ),
    (
        "channels_model.test_unknown",
        "«{name}»: respuesta desconocida ({other})",
    ),
    (
        "channels_model.invalid_test_response",
        "Respuesta de prueba no válida: {err}",
    ),
    ("channels_model.all", "todos"),
    ("channels_model.channel_deleted_short", "canal eliminado"),
    ("channels_model.page_label", "{from}–{to} de {total}"),
    ("channels_model.field_name", "Nombre"),
    ("channels_model.field_kind", "Tipo"),
    ("channels_model.field_recipients", "Destinatarios"),
    ("channels_model.url_keep_placeholder", "{target} · vacío = conservar"),
    ("channels_model.name_required", "El nombre es obligatorio"),
    (
        "channels_model.name_too_long",
        "El nombre admite como máximo 100 caracteres",
    ),
    (
        "channels_model.kind_change_needs_url",
        "Cambiar el tipo de canal exige indicar la URL nueva",
    ),
    ("channels_model.url_required", "La URL es obligatoria"),
    (
        "channels_model.recipient_required",
        "Indica al menos un destinatario",
    ),
    (
        "channels_model.too_many_recipients",
        "Un canal admite como máximo 50 destinatarios",
    ),
    ("channels_model.invalid_recipient", "Destinatario no válido: {recipient}"),
    (
        "channels_model.url_too_long",
        "La URL admite como máximo 2048 caracteres",
    ),
    (
        "channels_model.url_invalid",
        "La URL debe empezar por http:// o https:// e incluir el servidor",
    ),
    (
        "channels_model.too_many_health_channels",
        "La salud admite como máximo 50 canales",
    ),
    (
        "channels_model.invalid_health_response",
        "Respuesta de salud no válida: {err}",
    ),
];

pub static EN: &[(&str, &str)] = &[
    ("channels_model.no_recipients", "no recipients"),
    ("channels_model.no_url", "no URL"),
    ("channels_model.configured", "configured"),
    ("channels_model.configured_host", "configured · {host}"),
    (
        "channels_model.invalid_channels_response",
        "Invalid channels response: {err}",
    ),
    ("channels_model.status_sent", "sent"),
    ("channels_model.status_failed", "failed"),
    ("channels_model.status_suppressed", "suppressed"),
    ("channels_model.source_alarm", "alarm"),
    ("channels_model.source_health", "health"),
    ("channels_model.source_test", "test"),
    ("channels_model.channel_deleted", "(channel deleted)"),
    (
        "channels_model.invalid_deliveries_response",
        "Invalid deliveries response: {err}",
    ),
    ("channels_model.no_deliveries", "no deliveries"),
    ("channels_model.test_sent", "“{name}”: sent"),
    ("channels_model.test_failed", "“{name}”: failed ({category}){detail}"),
    (
        "channels_model.test_unknown",
        "“{name}”: unknown response ({other})",
    ),
    (
        "channels_model.invalid_test_response",
        "Invalid test response: {err}",
    ),
    ("channels_model.all", "all"),
    ("channels_model.channel_deleted_short", "deleted channel"),
    ("channels_model.page_label", "{from}–{to} of {total}"),
    ("channels_model.field_name", "Name"),
    ("channels_model.field_kind", "Type"),
    ("channels_model.field_recipients", "Recipients"),
    ("channels_model.url_keep_placeholder", "{target} · empty = keep"),
    ("channels_model.name_required", "Name is required"),
    (
        "channels_model.name_too_long",
        "Name allows at most 100 characters",
    ),
    (
        "channels_model.kind_change_needs_url",
        "Changing the channel type requires the new URL",
    ),
    ("channels_model.url_required", "URL is required"),
    (
        "channels_model.recipient_required",
        "Enter at least one recipient",
    ),
    (
        "channels_model.too_many_recipients",
        "A channel allows at most 50 recipients",
    ),
    ("channels_model.invalid_recipient", "Invalid recipient: {recipient}"),
    (
        "channels_model.url_too_long",
        "URL allows at most 2048 characters",
    ),
    (
        "channels_model.url_invalid",
        "URL must start with http:// or https:// and include the server",
    ),
    (
        "channels_model.too_many_health_channels",
        "Health allows at most 50 channels",
    ),
    (
        "channels_model.invalid_health_response",
        "Invalid health response: {err}",
    ),
];
